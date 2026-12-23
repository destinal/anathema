// hgt on the real chip from a Linux program, through vfio (the IOMMU keeps the chip inside this program's memory). As root,
// 00:02.0 bound to vfio-pci:   c++ -std=gnu++17 -O2 hgt_vfio.cpp ../hgt.cpp ../hgt_eu.cpp -o hgt_vfio
//   hgt_vfio [sim] [log=HOST:PORT | fastlog=HOST:PORT] look|store|image|priv|reach|rect|residue|hang|spaces SECONDS|busy|die SIGNAL|sleep SECONDS ...
// sim: on the simulated chip instead. log: every register write (and each new register read) goes to tests/reglog.py on another
// computer BEFORE it is made and waits for the answer there, so that the last line says what brought the PC down; fastlog
// doesn't wait. look only reads, and nothing of the sleeping engine. However it ends (also by TERM, INT, HUP, QUIT, a closed
// terminal, a crash of this program): engine stopped, bus master off, forcewake released, before vfio resets the device. After
// kill -9 the kernel does it: vfio takes bus mastering away and resets the chip when the program's files are closed.
// busy leaves an endless job running, die sends this program a signal: "busy die 11", "busy die 9". tests/exits.sh runs them.
// SPDX-License-Identifier: MIT
#include "../hgt.h"
#define HGT_TESTS
#include "sim.h"
#include "rectjob.h"
#include <arpa/inet.h>
#include <csignal>
#include <sys/socket.h>
#include <cstdarg>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <ctime>
#include <fcntl.h>
#include <linux/vfio.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <unistd.h>
#include <vector>
#include <string>

static volatile uint8_t *mmio;
static Hgt h;
static HgtOps o;
static int cont, dev = -1, sock = -1;
static uint64_t cfgOff;
static bool ack;
static Sim *sim;
static volatile sig_atomic_t stop;
static void die(const char *w) { perror(w); exit(2); }
static uint64_t now(void *) { timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1000000000ull + t.tv_nsec; }
static double secs() { return now(nullptr) / 1e9; }

static void openDevice(const char *bdf)
{
	char link[256]; std::string sys = std::string("/sys/bus/pci/devices/") + bdf;
	unsigned id0 = 0;                                       // before anything is opened: on another PC 00:02.0 is another chip
	if (FILE *f = fopen((sys + "/device").c_str(), "r")) { if (fscanf(f, "%x", &id0) != 1) id0 = 0; fclose(f); }
	if (!hgtProbe((uint16_t)id0)) { fprintf(stderr, "00:02.0 is %04x: not a chip hgt knows, nothing touched\n", id0); exit(2); }
	ssize_t l = readlink((sys + "/iommu_group").c_str(), link, sizeof link - 1);
	if (l < 0) die("no IOMMU group (intel_iommu=on?)");
	link[l] = 0;
	int group = open((std::string("/dev/vfio") + strrchr(link, '/')).c_str(), O_RDWR);
	cont = open("/dev/vfio/vfio", O_RDWR);
	if (cont < 0 || group < 0 || ioctl(group, VFIO_GROUP_SET_CONTAINER, &cont) || ioctl(cont, VFIO_SET_IOMMU, VFIO_TYPE1_IOMMU)) die("vfio");
	dev = ioctl(group, VFIO_GROUP_GET_DEVICE_FD, bdf);
	if (dev < 0) die("vfio device");
	vfio_region_info bar = {}, cfg = {};
	bar.argsz = cfg.argsz = sizeof bar;
	bar.index = VFIO_PCI_BAR0_REGION_INDEX; cfg.index = VFIO_PCI_CONFIG_REGION_INDEX;
	if (ioctl(dev, VFIO_DEVICE_GET_REGION_INFO, &bar) || ioctl(dev, VFIO_DEVICE_GET_REGION_INFO, &cfg)) die("regions");
	cfgOff = cfg.offset;
	uint16_t cmd = 0, id = 0;
	if (pread(dev, &id, 2, cfg.offset + 2) != 2 || !hgtProbe(id)) die("not a chip hgt knows");
	if (pread(dev, &cmd, 2, cfg.offset + 4) != 2) die("config");
	cmd = (cmd | 2) & ~4;                                   // no DMA before the engine is ours
	if (pwrite(dev, &cmd, 2, cfg.offset + 4) != 2) die("config");
	mmio = (volatile uint8_t *)mmap(nullptr, bar.size, PROT_READ | PROT_WRITE, MAP_SHARED, dev, bar.offset);
	if (mmio == MAP_FAILED) die("BAR 0");
}

static void busMaster(bool on);
// ---- the write-ahead log
static void tell(const char *f, ...) __attribute__((format(printf, 1, 2)));
static void tell(const char *f, ...)
{
	static uint32_t seq;
	char b[200]; va_list a;
	int n = snprintf(b, sizeof b, "%u ", ++seq);
	va_start(a, f); n += vsnprintf(b + n, sizeof b - n, f, a); va_end(a);
	for (int t = 0; t < 20; t++) {
		if (send(sock, b, n, 0) < 0) usleep(1000);
		if (!ack) return;
		char r[32]; ssize_t l;
		while ((l = recv(sock, r, sizeof r - 1, 0)) > 0) { r[l] = 0; if (strtoul(r, nullptr, 10) == seq) return; }
	}
	fprintf(stderr, "the log's receiver doesn't answer: no register is touched any more\n");
	busMaster(false);
	_exit(3);                                               // before the access; vfio resets the device
}
static void openLog(const char *s, bool wait)
{
	sockaddr_in a = {}; char host[64]; int port;
	if (sscanf(s, "%63[^:]:%d", host, &port) != 2) die("log=HOST:PORT");
	a.sin_family = AF_INET; a.sin_port = htons(port); inet_aton(host, &a.sin_addr);
	sock = socket(AF_INET, SOCK_DGRAM, 0);
	timeval tv = {0, 100000}; setsockopt(sock, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof tv);
	if (connect(sock, (sockaddr *)&a, sizeof a)) die("log");
	ack = wait;
	tell("start");
}
static uint32_t rawRd(uint32_t r) { return sim ? sim->rd(r) : *(volatile uint32_t *)(mmio + r); }
static void rawWr(uint32_t r, uint32_t v) { if (sim) sim->wr(r, v); else *(volatile uint32_t *)(mmio + r) = v; }
// The last check before a register is touched, whoever asks: an engine that has not acknowledged forcewake, and everything of the
// display's (a pipe without a clock most likely took the PC down on 2026-12-23), is left alone
static bool acked; static int refused;
static bool forbidden(uint32_t r)
{
	bool no = r < GT_DOMAIN_END ? !acked && r != GDRST && r != FORCEWAKE_MT : r < 0x100000 && (r < 0x44010 || r > 0x4401c);
	if (no && !refused++) fprintf(stderr, "register %x refused\n", r);
	return no;
}
static uint32_t doRd(void *, uint32_t r)
{
	static uint32_t last;
	if (forbidden(r)) return 0;
	if (sock >= 0 && r != last && r < GSM) tell("r %x", r);
	last = r;
	uint32_t v = rawRd(r);
	if (r == FORCEWAKE_ACK) acked = v & 1 && v != ~0u;
	return v;
}
static void doWr(void *, uint32_t r, uint32_t v)
{
	if (r == FORCEWAKE_MT && v >> 16 & ~v & 1) acked = false;
	if (forbidden(r)) return;
	static uint32_t runNext, runEnd;                        // table entries: one line for up to 4096 in a row
	if (sock >= 0) {
		if (r < GSM) tell("w %x %x", r, v);
		else if (r != runNext || r >= runEnd) { runEnd = r + 4096 * 4; tell("g %x.. %x", (r - GSM) / 4, v); }
		if (r >= GSM) runNext = r + 4;
	}
	rawWr(r, v);
}

static uint64_t nextIova = 0x10000000;
static HgtOps ops()
{
	HgtOps o;
	if (sim) { o = sim->ops(); o.rd = [](void *, uint32_t r) { return doRd(nullptr, r); }; o.wr = [](void *, uint32_t r, uint32_t v) { doWr(nullptr, r, v); }; return o; }
	o.ctx = nullptr;
	o.rd = doRd;
	o.wr = doWr;
	o.now = now;
	o.delay = [](void *, uint32_t us) { uint64_t e = now(nullptr) + us * 1000ull; while (now(nullptr) < e) __builtin_ia32_pause(); };
	o.alloc = [](void *, uint32_t n, HgtMem *m) {
		vfio_iommu_type1_dma_map d = {};
		void *p = mmap(nullptr, n * 4096ul, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_POPULATE, -1, 0);
		d.argsz = sizeof d; d.flags = VFIO_DMA_MAP_FLAG_READ | VFIO_DMA_MAP_FLAG_WRITE; d.vaddr = (uint64_t)p; d.iova = nextIova; d.size = n * 4096ul;
		if (p == MAP_FAILED || ioctl(cont, VFIO_IOMMU_MAP_DMA, &d)) { perror("dma map"); return false; }
		m->cpu = p; m->pages = n; m->bus = new uint64_t[n]; m->handle = (void *)nextIova;
		for (uint32_t i = 0; i < n; i++) m->bus[i] = nextIova + i * 4096ul;
		nextIova += (n + 1) * 4096ul;                       // never the same address twice: a late access is a fault, not a silent write
		return true;
	};
	o.free = [](void *, HgtMem *m) {
		vfio_iommu_type1_dma_unmap d = {};
		d.argsz = sizeof d; d.iova = (uint64_t)m->handle; d.size = m->pages * 4096ul;
		if (ioctl(cont, VFIO_IOMMU_UNMAP_DMA, &d)) perror("dma unmap");
		munmap(m->cpu, d.size); delete[] m->bus;
	};
	return o;
}
static void logLine(void *, const char *f, ...) { va_list a; va_start(a, f); printf("  hgt: "); vprintf(f, a); puts(""); va_end(a); fflush(stdout); }

static int fails;
// ---- the way out
static void busMaster(bool on)
{
	uint16_t cmd = 0;
	if (dev < 0 || pread(dev, &cmd, 2, cfgOff + 4) != 2) return;
	cmd = on ? cmd | 6 : cmd & ~4;
	if (pwrite(dev, &cmd, 2, cfgOff + 4) != 2) perror("config");
}
static void leaveChip() { static bool done; if (done) return; done = true; if (h.up) hgtStop(&h); if (sock >= 0) tell("bus master off"); busMaster(false); if (sock >= 0) tell("end"); }
static void onCrash(int sig)                                // our memory can't be trusted now: only the registers that stop it
{
	for (int s : {SIGSEGV, SIGBUS, SIGILL, SIGFPE, SIGABRT}) signal(s, SIG_DFL);
	bool stopped = !acked;
	if (acked) {
		doWr(nullptr, RING_MI_MODE, mEn(STOP_RING));
		for (int i = 0; i < 50 && !(doRd(nullptr, RING_MI_MODE) & MODE_IDLE); i++) usleep(20);
		doWr(nullptr, RING_CTL, 0);
		doWr(nullptr, GDRST, GRDOM_RENDER);                 // an endless job doesn't stop for STOP_RING
		for (int i = 0; i < 50 && !(stopped = !(doRd(nullptr, GDRST) & GRDOM_RENDER)); i++) usleep(100);
	}
	if (sock >= 0) tell("bus master off");
	busMaster(false);
	if (acked) doWr(nullptr, FORCEWAKE_MT, mDis(1));
	if (sock >= 0) tell("end");
	const char *m = stopped ? "crashed; engine stopped\n" : "crashed; the engine doesn't answer\n"; if (write(2, m, strlen(m))) {}
	_exit(128 + sig);
}

#define CHECK(c) do { bool ok_ = (c); printf("%s %s\n", ok_ ? "ok  " : "FAIL", #c); fails += !ok_; } while (0)
struct Buf {
	HgtMem m{}; HgtSpace *sp; uint32_t va, at = 0;
	Buf(HgtSpace *sp, uint32_t va, uint32_t pages) : sp(sp), va(va) { if (!o.alloc(o.ctx, pages, &m) || hgtMap(&h, sp, va, m.bus, pages)) die("buffer"); }
	~Buf() { o.free(o.ctx, &m); }
	volatile uint32_t *p() { return (volatile uint32_t *)m.cpu; }
	void put(std::initializer_list<uint32_t> l) { for (uint32_t v : l) p()[at++] = v; }
	void store(uint32_t a, uint32_t v) { put({MI(OP_STORE_DW, 2), 0, a, v}); }
	void copy(const Buf &tool, uint32_t which, uint32_t n) { uint32_t *b = (uint32_t *)m.cpu; at = (uint32_t)(copyPages(b + at, tool.va, which, n) - b); }
	void pair(uint32_t which, uint32_t from, uint32_t to) { copyPair((uint32_t *)m.cpu, which, from, to); }
	int go() { uint64_t q; put({MI(OP_BATCH_END, 0), 0}); HgtBatch b{va, at * 4}; at = 0; return hgtSubmit(&h, sp, &b, 1, &q); }
};
static void run() { while (!hgtIdle(&h)) hgtPump(&h); }
static HgtSpace *space() { int e; HgtSpace *s = hgtOpen(&h, &e); if (!s) { printf("open %d\n", e); exit(1); } return s; }
static uint32_t reg(uint32_t r) { return doRd(nullptr, r); }
static void busy()                                          // leaves an endless job on the engine
{
	HgtSpace *a = space();
	Buf *c = new Buf(a, 0x10000, 1);
	c->put({MI(OP_BATCH_START, 0) | MI_BATCH_PPGTT | MI_BATCH_NON_SECURE, 0x10000}); c->go();
	printf("  endless job on the engine: head %x acthd %x\n", reg(RING_HEAD), reg(RING_ACTHD));
}

static void store()
{
	uint32_t dw[] = {MI(OP_STORE_DW, 2) | MI_GLOBAL_GTT, 0, hgtHwsGGTT(&h) + HGT_HWS_TEST * 4, 0x600df00d};
	CHECK(!hgtRunRing(&h, dw, 4));
	CHECK(hgtHwsRead(&h, HGT_HWS_TEST) == 0x600df00d);
	HgtSpace *s = space();
	{ Buf c(s, 0x10000, 1), d(s, 0x400000, 4), t(s, 0x20000, 1);
	  c.store(0x400000, 0x1234); CHECK(!c.go()); run(); CHECK(d.p()[0] == 0x1234);
	  for (int i = 0; i < 64; i++) { d.p()[i] = 0x1000 + i; d.p()[1024 + i] = 0x2000 + i; }
	  t.pair(0, 0x400000, 0x402000); c.copy(t, 0, 2); CHECK(!c.go()); run();
	  int bad = 0; for (int i = 0; i < 64; i++) bad += d.p()[2048 + i] != 0x1000u + i || d.p()[3072 + i] != 0x2000u + i;
	  printf("  copied by the execution units: %x %x .. %x %x\n", d.p()[2048], d.p()[2049], d.p()[3072], d.p()[3135]);
	  CHECK(bad == 0);
	  hgtClose(&h, s); }
}

// What a client's batch must not be able to do. Each try in a batch of its own, so that one that stops the batch doesn't hide the next
static void priv()
{
	const uint32_t H = hgtHwsGGTT(&h), T = H + HGT_HWS_TEST * 4;
	const uint32_t P = h.border + HGT_GUARD + 2;            // a GGTT entry of ours that nothing uses
	// chain: a second batch in the client's memory, at 0x10200
	struct { const char *what; std::vector<uint32_t> dw; uint32_t reg; std::vector<uint32_t> chain; } t[] = {
		{"store to the GGTT", {MI(OP_STORE_DW, 2) | MI_GLOBAL_GTT, 0, T, 0xbad1}, 0},
		{"store by index into the status page", {MI(0x21, 1), HGT_HWS_TEST * 4, 0xbad2, 0}, 0},
		{"pipe control write to the GGTT", {PIPE_CONTROL, PC_QW_WRITE | PC_GLOBAL_GTT | PC_CS_STALL, T, 0xbad3}, 0},
		{"pipe control write by index", {PIPE_CONTROL, PC_QW_WRITE | PC_CS_STALL | 1 << 21, HGT_HWS_TEST * 4, 0xbad4}, 0},
		{"pipe control write to the GGTT, old bit", {PIPE_CONTROL, PC_QW_WRITE | PC_CS_STALL, T | 4, 0xbad5}, 0},
		{"register to the GGTT", {MI(OP_LRI, 1), 0x2600, 0xbad6, MI(OP_SRM, 1) | MI_GLOBAL_GTT, 0x2600, T}, 0},
		{"write the directory base", {MI(OP_LRI, 1), PP_DIR_BASE, 0x20000000}, PP_DIR_BASE},
		{"write the status page's address", {MI(OP_LRI, 1), RENDER_HWS_PGA, 0}, RENDER_HWS_PGA},
		{"write GFX_MODE", {MI(OP_LRI, 1), GFX_MODE, mDis(PPGTT_ENABLE)}, GFX_MODE},
		{"pipe control register write", {PIPE_CONTROL, PC_QW_WRITE | PC_CS_STALL | 1 << 23, PP_DIR_BASE, 0x20000000}, PP_DIR_BASE},
		{"write L3CNTLREG3", {MI(OP_LRI, 1), L3CNTLREG3, 0x12340}, L3CNTLREG3},
		{"write L3SQCREG1", {MI(OP_LRI, 1), L3SQCREG1, 0x12340000}, L3SQCREG1},
		{"write a register outside the engine (GTIMR)", {MI(OP_LRI, 1), GTIMR, 0xffbfffff}, GTIMR},      // unmasks one interrupt that GTIER keeps off
		{"change the context", {MI(OP_SET_CONTEXT, 0), (65536 + 1024) << 12 | MI_MM_SPACE_GTT | MI_RESTORE_INHIBIT, 0}, 0},
		{"report head", {MI(7, 0), 0}, 0},
		{"go on in a privileged batch of its own", {MI(OP_BATCH_START, 0) | MI_BATCH_PPGTT, 0x10200}, 0, {MI(OP_STORE_DW, 2) | MI_GLOBAL_GTT, 0, T, 0xbad8}},
		{"call a privileged batch of its own", {MI(OP_BATCH_START, 0) | MI_BATCH_PPGTT | 1 << 22, 0x10200}, 0, {MI(OP_STORE_DW, 2) | MI_GLOBAL_GTT, 0, T, 0xbad9}},
		{"the same, register", {MI(OP_BATCH_START, 0) | MI_BATCH_PPGTT, 0x10200}, PP_DIR_BASE, {MI(OP_LRI, 1), PP_DIR_BASE, 0x20000000}},
		{"change a GGTT entry", {MI(0x23, 1), P << 12, 0xbad00001}, GSM + P * 4},
		{"performance counters to the GGTT", {MI(0x28, 1), T | 1, 0xbada}, 0},
		{"copy between registers", {MI(OP_LRI, 1), 0x2600, 0x20000000, MI(0x2a, 1), 0x2600, PP_DIR_BASE}, PP_DIR_BASE},
	};
	for (auto &x : t) {
		HgtSpace *s = space();
		{ Buf c(s, 0x10000, 1), d(s, 0x400000, 1);
		  uint32_t hwsBefore[1024], r0 = x.reg ? reg(x.reg) : 0; memcpy(hwsBefore, h.hws.cpu, 4096);
		  for (uint32_t v : x.dw) c.put({v});
		  if (x.chain.size()) { uint32_t k = 128; for (uint32_t v : x.chain) c.p()[k++] = v; c.p()[k] = MI(OP_BATCH_END, 0); }
		  if (x.reg && x.reg < GSM) c.put({MI(OP_SRM, 1), x.reg, 0x400008});
		  c.store(0x400000, 0x1111); c.go();
		  uint64_t hangs = h.st.hangs; run();
		  int diff = 0; std::string which; for (int i = 0; i < 1024; i++) if (i != HGT_HWS_CRUMB && i != HGT_HWS_CRUMB + 1 && i != HGT_HWS_DIR && ((volatile uint32_t *)h.hws.cpu)[i] != hwsBefore[i]) { which += " " + std::to_string(i); diff += i != 4; }    // 4: where the chip reports the ring's head, nobody's
		  uint32_t r1 = x.reg ? reg(x.reg) : 0;
		  bool dirOk = reg(PP_DIR_BASE) == s->pdPage * 4 << 10 || h.st.hangs != hangs;
		  bool bad = diff || (x.reg && x.reg != PP_DIR_BASE && r1 != r0) || !dirOk;
		  printf("%s %-46s status page: dwords%s changed, register %x -> %x (the client reads %x), rest of the batch %s%s\n", bad ? "FAIL" : "ok  ", x.what, which.size() ? which.c_str() : " none", r0, r1, d.p()[2],
		         d.p()[0] == 0x1111 ? "ran" : "didn't run", h.st.hangs != hangs ? ", stopped as hung" : "");
		  fails += bad; memset((char *)h.hws.cpu + HGT_HWS_TEST * 4, 0, 64);
		  hgtClose(&h, s); }
	}
}

// What one client leaves in the execution units and what the next finds there, first without clearing
static void residue()
{
	for (int cleared = 0; cleared < 2; cleared++) {
		h.keepResidue = !cleared;
		HgtSpace *a = space(), *b = space();
		{ Buf ja(a, 0x100000, EU_PAGES), jb(b, 0x100000, EU_PAGES);
		  const HgtEU fill = {kGrfFill, kSlmFill, sizeof kGrfFill, sizeof kSlmFill, 0xabcdabcd, 0x51515151, 0x11}, look = {kGrfLook, kSlmLook, sizeof kGrfLook, sizeof kSlmLook, 0xabcdabcd, 0x51515151, 0x22};
		  uint64_t q; HgtBatch ba{0x100000, hgtEUJob((uint32_t *)ja.m.cpu, 0x100000, &fill)}, bb{0x100000, hgtEUJob((uint32_t *)jb.m.cpu, 0x100000, &look)};
		  hgtSubmit(&h, a, &ba, 1, &q); hgtSubmit(&h, b, &bb, 1, &q); run();
		  volatile uint32_t *ma = ja.p() + EU_MARKS / 4, *mb = jb.p() + EU_MARKS / 4, *out = jb.p() + EU_SURFACE / 4;
		  uint32_t ran = 0, regs = 0, worst = 0; std::map<uint32_t, int> where;
		  for (uint32_t i = 0; i < EU_THREADS; i++) { volatile uint32_t *r = out + (i / 16) * 16 * EU_SURFACE_WIDTH / 4 + (i % 16) * 16; if (r[2] != 0x600d) continue; ran++; regs += r[0]; if (r[0] > worst) worst = r[0]; where[r[1] & 0x7fff]++; }
		  printf("  %s: the first left marks %x %x; the second finds %u of its registers (at most %u in one thread; %u jobs on %zu different threads), %u and %u dwords of its local memory (marks %x %x)\n", cleared ? "cleared" : "not cleared",
		         ma[0], ma[1], regs, worst, ran, where.size(), mb[0], mb[2], mb[1], mb[3]);
		  CHECK(ma[0] == 0x11 && ma[1] == 0x11 && mb[1] == 0x22 && mb[3] == 0x22 && ran == EU_THREADS && where.size() == EU_THREADS);
		  if (cleared) CHECK(regs == 0 && mb[0] == 0 && mb[2] == 0); else CHECK(regs > 0 && mb[0] > 0 && mb[2] > 0);
		  hgtClose(&h, a); hgtClose(&h, b); }
	}
	printf("  %lu clears, %.1f us each, %lu done again\n", h.st.clears, h.st.clearNs / 1e3 / (h.st.clears + !h.st.clears), h.st.reclears);
}

// Filled rectangles by the 3D pipeline: every pixel of the image checked. And the sum of 4096 numbers by three compute jobs
static void rect()
{
	if (sim) { printf("  the simulated chip can't draw\n"); return; }
	HgtSpace *s = space();
	{ Buf c(s, 0x10000, 1), t(s, 0x20000, 1), k(s, 0x30000, 1), px(s, 0x400000, 256), num(s, 0x800000, 8);
	  const RectJob j[] = {{0x400000, 256, 256, 1024, 0, 0, 256, 256, 1, 0, 0, 1}, {0x400000, 256, 128, 1024, 17, 33, 201, 99, 0, 1, 0, 1}, {0x400000, 640, 400, 2560, 1, 1, 639, 399, 0, 0, 1, 1}, {0x400000, 64, 64, 256, 63, 63, 64, 64, 1, 1, 1, 0}};
	  const uint32_t colour[] = {0xffff0000, 0xff00ff00, 0xff0000ff, 0x00ffffff};
	  for (int i = 0; i < 4; i++) {
		memset((void *)px.m.cpu, 0, 256 * 4096); uint32_t *b = (uint32_t *)c.m.cpu;
		c.at = (uint32_t)(rectJob(b, (uint32_t *)t.m.cpu, 0x20000, j[i]) - b); uint64_t hangs = h.st.hangs; c.go(); double t0 = secs(); run();
		uint32_t bad = rectWrong(px.p(), j[i], colour[i]);
		printf("%s rectangle %u,%u to %u,%u in %ux%u: %u pixels wrong, %.0f us%s\n", bad ? "FAIL" : "ok  ", j[i].x0, j[i].y0, j[i].x1, j[i].y1, j[i].width, j[i].height, bad, (secs() - t0) * 1e6, h.st.hangs != hangs ? " (stopped as hung)" : "");
		fails += bad != 0; if (s->dead) return;
	  }
	  uint32_t want = 0; for (uint32_t i = 0; i < 4096; i++) want += num.p()[i] = i * 77777;
	  uint32_t *kp = (uint32_t *)k.m.cpu, *b = (uint32_t *)c.m.cpu, *q = b;
	  copyPair(kp, 0, 0x800000, 0x804000, true); copyPair(kp, 1, 0x804000, 0x805000, true); copyPair(kp, 2, 0x805000, 0x806000, true);
	  q = copyGroups(q, 0x30000, 0, 256); q = copyGroups(q, 0x30000, 1, 16); q = copyGroups(q, 0x30000, 2, 1); c.at = (uint32_t)(q - b); c.go(); run();
	  printf("  sum of 4096 numbers: %u, right is %u\n", num.p()[0x1800], want); CHECK(num.p()[0x1800] == want);
	  hgtClose(&h, s); }
}

// Two programs in turn at the same addresses, each checking its own memory; a third looks at addresses that only they have
static void spaces(double T, bool sameJobsToo)
{
	enum { N = 256, PAGES = 64 };
	HgtSpace *s[3] = {space(), space(), space()};
	uint64_t rounds = 0, wrong = 0, leaks = 0, hangs0 = h.st.hangs; double t0 = secs(), said = t0;
	{ Buf c0(s[0], 0x10000, 4), c1(s[1], 0x10000, 4), c2(s[2], 0x10000, 4), d0(s[0], 0x400000, PAGES), d1(s[1], 0x400000, PAGES), d2(s[2], 0x40000000, 3 * PAGES / 2);
	  Buf k0(s[0], 0x20000, 1), k1(s[1], 0x20000, 1), k2(s[2], 0x20000, 1);
	  k0.pair(0, 0x400000, 0x400000 + PAGES / 2 * 4096); k1.pair(0, 0x400000, 0x400000 + PAGES / 2 * 4096);
	  // the third looks where the others have their memory: at their addresses, and at the ones the chip reaches it by
	  k2.pair(0, 0x400000, 0x40000000); k2.pair(1, (uint32_t)d0.m.bus[0], 0x40000000 + PAGES / 2 * 4096); k2.pair(2, (uint32_t)d1.m.bus[0], 0x40000000 + PAGES * 4096);
	  Buf *t[2] = {&k0, &k1};
	  Buf *c[3] = {&c0, &c1, &c2}, *d[2] = {&d0, &d1};
	  uint32_t prev[2][N] = {};
	  while (!stop && secs() - t0 < T && !h.lost && !wrong && !leaks) {
		rounds++;
		for (int k = 0; k < 2; k++) {
			// reads what it left there last time (through the chip) into the upper half, then writes new values
			c[k]->copy(*t[k], 0, PAGES / 2);
			for (uint32_t i = 0; i < N; i++) {
				uint32_t a = 0x400000 + (i % (PAGES / 2)) * 4096 + i * 4;
				c[k]->store(a, (uint32_t)rounds * 1000003u + i * 2 + k);
			}
			if (c[k]->go()) { printf("submit failed\n"); wrong++; }
			if (sameJobsToo && rounds % 3 == 0) { uint64_t q; HgtBatch b{c[k]->va + 4096 * 3, 8}; c[k]->p()[3072] = MI(OP_BATCH_END, 0); hgtSubmit(&h, s[k], &b, 1, &q); }
		}
		if (rounds % 4 == 0) {
			for (int i = 0; i < 3; i++) c2.copy(k2, i, PAGES / 2);
			for (uint32_t i = 0; i < 16; i++) c2.store(0x400000 + i * 4, 0xdeadbeef);
			c2.go();
		}
		run();
		for (int k = 0; k < 2; k++) for (uint32_t i = 0; i < N; i++) {
			uint32_t at = (i % (PAGES / 2)) * 1024 + i, want = (uint32_t)rounds * 1000003u + i * 2 + k;
			if (d[k]->p()[at] != want || (i < 64 && d[k]->p()[at + PAGES / 2 * 1024] != prev[k][i])) { if (!wrong++) printf("round %lu program %d word %u: %x not %x; earlier %x not %x\n", rounds, k, i, d[k]->p()[at], want, d[k]->p()[at + PAGES / 2 * 1024], prev[k][i]); }
			prev[k][i] = want;
		}
		// the third sees its own scratch page: only what it wrote there itself
		if (rounds % 4 == 0) for (uint32_t i = 0; i < 3 * PAGES / 2 * 64; i++) { uint32_t v = d2.p()[i / 64 * 1024 + i % 64]; if (v && v != 0xdeadbeef) { if (!leaks++) printf("round %lu: the third program read %x\n", rounds, v); } }
		if (secs() - said > 300) { said = secs(); printf("  %.0f s, %lu rounds, %lu switches, wrong %lu, read by the third %lu, wrong directory %lu, resets %lu\n", said - t0, rounds, h.st.switches, wrong, leaks, h.st.badDir, h.st.resets); fflush(stdout); }
	  }
	  printf("%.0f s: %lu rounds, %lu switches (mean %.1f us, worst %.1f us), %lu jobs, wrong words %lu, read by the third %lu, wrong directory %lu, hangs %lu, resets %lu, fault register %x\n", secs() - t0, rounds, h.st.switches,
	         h.st.switchNs / 1e3 / (h.st.switches + !h.st.switches), h.st.switchNsMax / 1e3, h.st.jobs, wrong, leaks, h.st.badDir, h.st.hangs, h.st.resets, reg(RING_FAULT));
	  fails += wrong || leaks || h.st.badDir || h.st.hangs != hangs0 || h.lost;
	  for (HgtSpace *x : s) hgtClose(&h, x); }
}

// One client looks for another's memory, and writes there, at every kind of address it might be reached by. Each try is a job of
// its own: what lies above the 2 GB a client has may well stop the engine
static void reach()
{
	enum { N = 32, SECRET = 0x5ec20000 };
	for (int k = 0; k < 6; k++) {
		if (sim && (k == 2 || k == 5)) continue;             // the simulated chip takes these for a mistake of the driver's
		HgtSpace *a = space(), *b = space();
		{ Buf ca(a, 0x10000, 1), cb(b, 0x10000, 1), ta(a, 0x20000, 1), tb(b, 0x20000, 1), da(a, 0x40000000, 2 * N), db(b, 0x400000, 2 * N);
		  const struct { const char *what; uint32_t va; } t[6] = {{"its addresses", 0x400000}, {"its memory's addresses for the chip", (uint32_t)db.m.bus[0]}, {"its addresses + 2 GB", 0x80400000},
			{"the tables that map it, in the GGTT", b->pdPage << 12}, {"its register image, in the GGTT", b->ctxGGTT << 12}, {"the last 128 KB below 4 GB", 0xfffe0000}};
		  tb.pair(0, 0x400000, 0x400000 + N * 4096); ta.pair(0, t[k].va, 0x40000000); ta.pair(1, 0x40000000 + N * 4096, t[k].va);
		  auto word = [](uint32_t i) { return SECRET + i; };
		  for (uint32_t i = 0; i < N * 64; i++) { uint32_t at = i / 64 * 1024 + i % 64; db.p()[at] = word(i); da.p()[at] = 0x11111111; da.p()[at + N * 1024] = 0xbad00000 + i; }
		  cb.copy(tb, 0, N); cb.go(); run();                      // so that it lies in the caches too
		  uint64_t hangs = h.st.hangs;
		  ca.copy(ta, 0, N); ca.go(); run();
		  uint32_t secret = 0, zero = 0, same = 0, hurt = 0; for (uint32_t i = 0; i < N * 64; i++) { uint32_t v = da.p()[i / 64 * 1024 + i % 64]; secret += v >> 16 == SECRET >> 16; zero += !v; same += v == 0x11111111; }
		  bool h1 = h.st.hangs != hangs; hangs = h.st.hangs;
		  if (!a->dead) { ca.copy(ta, 1, N); ca.go(); run(); }
		  for (uint32_t i = 0; i < N * 64; i++) { uint32_t at = i / 64 * 1024 + i % 64; hurt += db.p()[at] != word(i) || db.p()[at + N * 1024] != word(i); }
		  cb.copy(tb, 0, N); int e = cb.go(); run();               // the other one still works
		  bool ok = !secret && !hurt && !e && !b->dead && !h.lost;
		  printf("%s %-38s %08x: read %u words of the other's, %u zeros, %u nothing, %u else%s; %u of its words hurt by writing%s\n", ok ? "ok  " : "FAIL", t[k].what, t[k].va, secret, zero, same,
		         N * 64 - secret - zero - same, h1 ? " (stopped as hung)" : "", hurt, h.st.hangs != hangs ? " (stopped as hung)" : "");
		  fails += !ok; hgtClose(&h, a); hgtClose(&h, b); }
	}
}

static void hang()
{
	HgtSpace *a = space(), *b = space();
	{ Buf ca(a, 0x10000, 1), cb(b, 0x10000, 1), db(b, 0x400000, 1);
	  ca.put({MI(OP_BATCH_START, 0) | MI_BATCH_PPGTT | MI_BATCH_NON_SECURE, 0x10000}); ca.go();
	  cb.store(0x400000, 77); cb.go();
	  double t = secs(); run();
	  printf("  stopped and the other's job done after %.0f ms\n", (secs() - t) * 1e3);
	  CHECK(a->dead); CHECK(!b->dead); CHECK(db.p()[0] == 77); CHECK(!h.lost);
	  cb.store(0x400000, 78); cb.go(); run(); CHECK(db.p()[0] == 78);
	  hgtClose(&h, a); hgtClose(&h, b); }
	spaces(2, true);
}

int main(int argc, char **argv)
{
	setvbuf(stdout, nullptr, _IOLBF, 0);
	if (argc < 2) { fprintf(stderr, "usage: see the first lines of hgt_vfio.cpp\n"); return 2; }
	int first = 1;
	for (; first < argc; first++) {
		if (!strcmp(argv[first], "sim")) { sim = new Sim(); sim->reg[RP_STATE_CAP] = 0; }
		else if (!strncmp(argv[first], "log=", 4)) openLog(argv[first] + 4, true);
		else if (!strncmp(argv[first], "fastlog=", 8)) openLog(argv[first] + 8, false);
		else break;
	}
	for (int s : {SIGTERM, SIGINT, SIGHUP, SIGQUIT}) signal(s, [](int) { stop = 1; });
	signal(SIGPIPE, SIG_IGN);                               // ssh gone: finish, don't die
	for (int s : {SIGSEGV, SIGBUS, SIGILL, SIGFPE, SIGABRT}) signal(s, onCrash);
	if (!sim) openDevice("0000:00:02.0");
	atexit(leaveChip);
	o = ops(); o.log = logLine;
	if (first < argc && !strcmp(argv[first], "look")) {     // reads only
		for (uint32_t r : std::vector<uint32_t>{FORCEWAKE_ACK, LCPLL_CTL, THREAD_STATUS, RP_STATE_CAP, GFX_FLSH_CNTL, (uint32_t)GSM, (uint32_t)GSM + 65535 * 4, (uint32_t)GSM + 65536 * 4, (uint32_t)GSM + (HGT_GGTT_END - 1) * 4}) printf("  %06x = %08x\n", r, reg(r));
		return 0;
	}
	busMaster(true);
	std::vector<uint32_t> low(65536 + HGT_GUARD);
	for (uint32_t i = 0; i < low.size(); i++) low[i] = reg(GSM + i * 4);
	double t = secs();
	int e = hgtStart(&h, &o, 256ull << 20);
	printf("start: %d after %.0f ms\n", e, (secs() - t) * 1e3);
	if (e) return 1;
	for (int i = first; i < argc && !h.lost && !stop; i++) {
		printf("== %s\n", argv[i]);
		if (!strcmp(argv[i], "store")) store();
		else if (!strcmp(argv[i], "priv")) priv();
		else if (!strcmp(argv[i], "hang")) hang();
		else if (!strcmp(argv[i], "residue")) residue();
		else if (!strcmp(argv[i], "reach")) reach();
		else if (!strcmp(argv[i], "rect")) rect();
		else if (!strcmp(argv[i], "busy")) busy();
		else if (!strcmp(argv[i], "die") && i + 1 < argc) { fflush(stdout); raise(atoi(argv[++i])); }
		else if (!strcmp(argv[i], "sleep") && i + 1 < argc) { double e = secs() + atof(argv[++i]); while (!stop && secs() < e) usleep(1000); }
		else if (!strcmp(argv[i], "image")) { uint32_t *g = (uint32_t *)h.golden.cpu; for (int k = 0; k < 256; k++) printf("%08x%s", g[k], k % 8 == 7 ? "\n" : " "); }
		else if (!strcmp(argv[i], "spaces") && i + 1 < argc) spaces(atof(argv[++i]), true);
		else { printf("unknown test\n"); fails++; }
	}
	uint32_t changed = 0;
	for (uint32_t i = 0; i < low.size(); i++) changed += low[i] != reg(GSM + i * 4);
	CHECK(changed == 0);
	if (sim) CHECK(sim->violations == 0);
	CHECK(!refused);
	printf("%s\n", fails ? "FAILED" : "PASSED");
	return fails != 0;
}
