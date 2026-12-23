// hsw-client race SECONDS      one thread submits a batch while two others rewrite it, unmap it and free it
// hsw-client edge              batches at the end of the address space, without an end, at bad addresses, bad pointers
// hsw-client kill TIMES how    programs that are killed (how = kill) or exit without freeing anything (exit) while their shader runs without an end
// hsw-client leave             programs that end in five ways while their call waits for room, which they or others have taken: how long it takes them
// hsw-client spin TURNS GROUPS TIMES   shaders that only turn; TURNS 0: without an end
// hsw-client wait              one thread waits for what another signals after mapping a buffer; a connection closed under a waiting thread
// hsw-client frames SECONDS    60 small jobs a second, as a desktop would send them: how many came late, and the longest wait
// hsw-client many              how many connections one process gets
// hsw-client usermem           memory of the program's own (BO_FROM_USER): the chip writes it, also after the program unmapped it; what must be refused
// hsw-client on NAME wait      the same with another driver's service, as NVCleanGPU, also one with a mock card, which has no memory
// hsw-client as UID ...        the same as another real user (still privileged)
// hsw-client [CLIENTS [SECONDS]]: AnathemaHSW's user client from a program in macOS, as root, booted with anhsw=1 anhswclient=1.
// Each client is a process of its own with the same addresses: adds up 4096 numbers with the execution units (4096, 256, 16, 1) and
// checks the sum, over and over, and that addresses only the others use hold nothing of theirs. build: build_client.sh. MIT licence.
#define HGT_TESTS
#include <stdint.h>
#include "../tests/rectjob.h"
#include "../../NVClean/src/uapi/AnathemaGPU.h"
extern "C" {
#include <mach/mach.h>
#include <mach/mach_time.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <fcntl.h>
#include <sys/mman.h>
typedef mach_port_t io_object_t;
void *IOServiceMatching(const char *name);
io_object_t IOServiceGetMatchingService(mach_port_t, void *);
kern_return_t IOServiceOpen(io_object_t, mach_port_t, uint32_t, io_object_t *);
kern_return_t IOServiceClose(io_object_t);
kern_return_t IOConnectCallMethod(mach_port_t, uint32_t, const uint64_t *, uint32_t, const void *, size_t, uint64_t *, uint32_t *, void *, size_t *);
kern_return_t IOConnectMapMemory64(io_object_t, uint32_t, mach_port_t, uint64_t *, uint64_t *, uint32_t);
pid_t fork(void); pid_t waitpid(pid_t, int *, int);
int mkstemp(char *); int ftruncate(int, long long); int unlink(const char *);
int kill(pid_t, int); int setreuid(uid_t, uid_t); int pipe(int *); int usleep(unsigned);
int pthread_create(void **, const void *, void *(*)(void *), void *); int pthread_join(void *, void **);
}
static io_object_t C;
static int me;
static uint32_t call(uint32_t sel, const void *si, size_t sil, void *so = nullptr, size_t sol = 0, const uint64_t *in = nullptr, uint32_t nin = 0, uint64_t *out = nullptr, uint32_t nout = 0)
{
	uint32_t n = nout; size_t l = sol;
	return (uint32_t)IOConnectCallMethod(C, sel, in, nin, si, sil, out, out ? &n : nullptr, so, so ? &l : nullptr);
}
#define MUST(x) do { uint32_t e_ = (x); if (e_) { printf("client %d: line %d: 0x%x\n", me, __LINE__, e_); return 1; } } while (0)
static uint32_t lastBo;
static uint32_t bindAt(uint32_t op, uint32_t handle, uint64_t va, uint64_t size)
{
	agpu_vm_bind_op o = {op, 0, handle, 0, va, 0, size};
	agpu_vm_bind b; memset(&b, 0, sizeof b); b.op_count = 1; b.op_ptr = (uint64_t)&o;
	return call(AGPU_VM_BIND, &b, sizeof b);
}
static uint32_t *bo(uint64_t size, uint64_t va)
{
	agpu_bo_new n; memset(&n, 0, sizeof n); n.info.domain = AGPU_BO_DOMAIN_GART | AGPU_BO_DOMAIN_MAPPABLE; n.info.size = size;
	uint64_t a = 0, l = 0;
	if (uint32_t e = call(AGPU_BO_NEW, &n, sizeof n, &n, sizeof n)) { printf("client %d: BO_NEW 0x%x\n", me, e); return nullptr; }
	if (int e = IOConnectMapMemory64(C, (uint32_t)n.info.map_handle, mach_task_self(), &a, &l, 1)) { printf("client %d: map 0x%x\n", me, e); return nullptr; }
	lastBo = n.info.handle;
	if (uint32_t e = bindAt(AGPU_VM_BIND_OP_MAP, n.info.handle, va, size)) { printf("client %d: VM_BIND 0x%x\n", me, e); return nullptr; }
	return (uint32_t *)a;
}
static uint32_t channel; static uint64_t sync1, point; static const char *service = "AnathemaHSWGPU";
static int begin()
{
	io_object_t s = IOServiceGetMatchingService(0, IOServiceMatching(service)); uint64_t zero = 0;
	if (!s) { printf("no %s\n", service); return 2; }
	if (uint32_t e = (uint32_t)IOServiceOpen(s, mach_task_self(), AGPU_CLIENT_TYPE, &C)) { printf("open: 0x%x%s\n", e, e == 0xe00002e2 ? ": refused, as too many jobs of this program or user were stopped" : ""); return 3; }
	if (service[0] == 'A') {
	agpu_vm_init vi = {1ull << 30, 1 << 20}; MUST(call(AGPU_VM_INIT, &vi, sizeof vi));
	agpu_channel_alloc ca; memset(&ca, 0, sizeof ca); ca.tt_ctxdma_handle = AGPU_ENGINE_RUNLIST_GR; MUST(call(AGPU_CHANNEL_ALLOC, &ca, sizeof ca, &ca, sizeof ca));
	channel = (uint32_t)ca.channel;
	}
	MUST(call(AGPU_SYNC_CREATE, nullptr, 0, nullptr, 0, &zero, 1, &sync1, 1));
	return 0;
}
static uint32_t exec(uint64_t va, uint32_t bytes, uint64_t pushAt = 0, uint64_t sigAt = 0)
{
	agpu_exec_push push = {va, bytes, 0}; agpu_sync sig = {AGPU_SYNC_TIMELINE, (uint32_t)sync1, point + 1};
	agpu_exec e; memset(&e, 0, sizeof e); e.channel = channel; e.push_count = 1; e.push_ptr = pushAt ? pushAt : (uint64_t)&push; e.sig_count = 1; e.sig_ptr = sigAt ? sigAt : (uint64_t)&sig;
	uint32_t r = call(AGPU_EXEC, &e, sizeof e); if (!r) point++; return r;
}
static uint32_t wait(double s)
{
	uint64_t first = 0; struct { agpu_sync_wait w; agpu_sync_point p; } w = {{(uint64_t)(s * 1e9), AGPU_SYNC_WAIT_ALL, 1}, {(uint32_t)sync1, 0, point}};
	return call(AGPU_SYNC_WAIT, &w, sizeof w, nullptr, 0, nullptr, 0, &first, 1);
}
static double now() { return (double)mach_absolute_time() / 1e9; }
static uint32_t *store(uint32_t *p, uint32_t va, uint32_t v) { const uint32_t t[] = {MI(OP_STORE_DW, 2), 0, va, v}; for (uint32_t x : t) *p++ = x; return p; }

static volatile uint32_t *raceCmd; static volatile bool raceEnd; static uint64_t swaps, rebinds;
static void *rewrite(void *)                            // allowed, forbidden and senseless commands in turn, in the middle of the batch
{
	for (uint32_t i = 0; !raceEnd; i++) { static const uint32_t w[] = {0, 0x11000001, 0x18800100, 0xffffffff, 0x7a000002, 0x05000000}; raceCmd[600 + i * 7 % 400] = w[i % 6]; if (i % 64 == 0) for (int k = 600; k < 1000; k++) raceCmd[k] = 0; swaps++; }
	return nullptr;
}
static uint32_t raceBo;
static void *rebind(void *)                             // takes the batch's page away and puts another one there, and frees the first
{
	while (!raceEnd) {
		bindAt(AGPU_VM_BIND_OP_UNMAP, 0, 0x11000, 4096); usleep(50);
		agpu_bo_new n; memset(&n, 0, sizeof n); n.info.domain = AGPU_BO_DOMAIN_GART | AGPU_BO_DOMAIN_MAPPABLE; n.info.size = 4096;
		if (call(AGPU_BO_NEW, &n, sizeof n, &n, sizeof n)) continue;
		bindAt(AGPU_VM_BIND_OP_MAP, n.info.handle, 0x11000, 4096); usleep(200);
		uint64_t h = raceBo; raceBo = n.info.handle; call(AGPU_BO_CLOSE, nullptr, 0, nullptr, 0, &h, 1); rebinds++;
	}
	return nullptr;
}
static int race(double seconds)
{
	if (int e = begin()) return e;
	uint32_t *cmd = bo(4096, 0x10000), *data = bo(4096, 0x400000), *more = bo(4096, 0x11000);
	if (!cmd || !data || !more) return 1;
	raceBo = lastBo;
	uint32_t *p = store(cmd, 0x400000, 1); (void)p; raceCmd = cmd;       // no end: the batch goes on into the page that comes and goes
	void *t[2]; pthread_create(&t[0], nullptr, rewrite, nullptr); pthread_create(&t[1], nullptr, rebind, nullptr);
	uint64_t ok = 0, refused = 0, other = 0; uint32_t code = 0; double end = now() + seconds;
	while (now() < end) { uint32_t e = exec(0x10000, 8192); if (!e) ok++; else if (++refused && e != 0xe00002c2) { other++; code = e; } if (ok % 16 == 15) wait(5); }
	raceEnd = true; for (void *x : t) pthread_join(x, nullptr);
	uint32_t w = wait(5);
	for (int k = 4; k < 1024; k++) cmd[k] = 0;
	p = store(cmd, 0x400004, 0x600d); *p++ = MI(OP_BATCH_END, 0); *p++ = 0;
	uint32_t e = exec(0x10000, 64), w2 = wait(5);
	printf("race: %llu accepted, %llu refused (%llu with another code, last 0x%x), %llu words changed, %llu times another page; last wait 0x%x; then a good one: 0x%x 0x%x %x\n", (unsigned long long)ok, (unsigned long long)refused, (unsigned long long)other, code,
	       (unsigned long long)swaps, (unsigned long long)rebinds, w, e, w2, ((volatile uint32_t *)data)[1]);
	return !(refused && !e && !w2 && ((volatile uint32_t *)data)[1] == 0x600d);
}
static const uint32_t nothing = 0;
static int usermem()
{
	if (int e = begin()) return e;
	int bad = 0; auto want = [&](const char *what, bool ok, const uint32_t &v = nothing) { bad += !ok; printf("%s %-60s 0x%x\n", ok ? "ok  " : "FAIL", what, v); };
	const uint64_t size = 2 << 20, at = 0x20000000; agpu_bo_info i; uint32_t e;
	auto import = [&](const void *p, uint64_t n) { agpu_bo_from_user u = {(uint64_t)p, n}; memset(&i, 0, sizeof i); return call(AGPU_BO_FROM_USER, &u, sizeof u, &i, sizeof i); };
	uint32_t *c = bo(4096, 0x10000); if (!c) return 1;
	auto stores = [&](uint32_t v) { uint32_t *p = c; for (uint32_t k = 0; k < 8; k++) p = store(p, (uint32_t)(at + k * (size / 8) + 4 * k), v + k); *p++ = MI(OP_BATCH_END, 0); *p++ = 0; uint32_t r = exec(0x10000, (uint32_t)((p - c) * 4)); return r ? r : wait(5); };
	uint8_t *m = (uint8_t *)mmap(nullptr, size + 4096, 3, MAP_ANON | MAP_PRIVATE, -1, 0); if (m == (uint8_t *)-1) return 1;
	munmap(m + size, 4096); memset(m, 0x11, size);
	want("a range that isn't on a page", (e = import(m + 8, 4096)) == 0xe00002c2, e);
	want("a length that isn't whole pages", (e = import(m, 100)) == 0xe00002c2, e);
	want("one page past the end of what is mapped", (e = import(m, size + 4096)) == 0xe00002e2, e);
	mprotect(m, size, 1); want("memory it may only read", (e = import(m, size)) == 0xe00002e2, e); mprotect(m, size, 3);
	int f = open("/usr/lib/dyld", 0); void *ro = mmap(nullptr, 4096, 1, 1 /* shared */, f, 0); want("a file it may only read", ro != (void *)-1 && (e = import(ro, 4096)) == 0xe00002e2, e);
	char name[] = "/tmp/hsw-usermem.XXXXXX"; int w = mkstemp(name); ftruncate(w, size); void *file = mmap(nullptr, size, 3, 1 /* shared */, w, 0);
	want("a file that it may write, shared", w >= 0 && file != (void *)-1 && (e = import(file, size)) == 0xe00002e2, e); munmap(file, size);
	file = mmap(nullptr, size, 3, MAP_PRIVATE, w, 0); want("the same file, private", (e = import(file, size)) == 0xe00002e2, e); munmap(file, size);
	want("  and it can be deleted", !unlink(name)); close(w);
	want("an address where nothing is", (e = import((void *)0x7000000000ull, 4096)) == 0xe00002e2, e);
	want("its own memory", !(e = import(m, size)) && i.handle && !i.map_handle && i.size == size, e); const uint64_t h = i.handle;
	want("  bound", !(e = bindAt(AGPU_VM_BIND_OP_MAP, (uint32_t)h, at, size)), e);
	want("  the chip writes it", !(e = stores(0x600d0000)), e);
	bool all = true; uint64_t others = 0; for (uint64_t k = 0; k < size / 4; k++) { uint32_t v = ((volatile uint32_t *)m)[k]; uint64_t s = k * 4 / (size / 8); if (k * 4 == s * (size / 8) + 4 * s) all = all && v == 0x600d0000 + s; else others += v != 0x11111111; }
	want("  every word where it belongs, no other changed", all && !others, (uint32_t)others);
	munmap(m, size); want("  the program unmapped it: the chip still writes it", !(e = stores(0x600d1000)), e);
	uint8_t *n = (uint8_t *)mmap(nullptr, size, 3, MAP_ANON | MAP_PRIVATE, -1, 0); memset(n, 0x22, size); others = 0; e = stores(0x600d2000); for (uint64_t k = 0; k < size / 4; k++) others += ((volatile uint32_t *)n)[k] != 0x22222222;
	want("  and none of that is in the program's new memory", !e && !others, (uint32_t)others);
	want("  closed while bound", !(e = call(AGPU_BO_CLOSE, nullptr, 0, nullptr, 0, &h, 1)), e); want("  the chip still writes it", !(e = stores(0x600d3000)), e);
	want("  unbound", !(e = bindAt(AGPU_VM_BIND_OP_UNMAP, 0, at, size)), e);
	for (int k = 0; k < 200 && !bad; k++) { if ((e = import(n, size)) || (e = bindAt(AGPU_VM_BIND_OP_MAP, i.handle, at, size)) || (e = stores(k)) || (e = bindAt(AGPU_VM_BIND_OP_UNMAP, 0, at, size))) bad++; uint64_t x = i.handle; call(AGPU_BO_CLOSE, nullptr, 0, nullptr, 0, &x, 1); }
	want("200 times more", !bad, e);
	return bad;
}
static int edge()
{
	if (int e = begin()) return e;
	uint32_t *data = bo(4096, 0x400000), *last = bo(4096, 0x7ffff000), *c = bo(4096, 0x10000); int bad = 0;
	if (!data || !last || !c) return 1;
	auto want = [&](const char *what, uint32_t e, bool ok) { bool right = (e == 0) == ok; bad += !right; printf("%s %-52s 0x%x\n", right ? "ok  " : "FAIL", what, e); };
	uint32_t *p = store(last + 1016, 0x400000, 0x1a57); *p++ = MI(OP_BATCH_END, 0); *p++ = 0;
	want("a batch at the last page, its end near the last word", exec(0x7ffffFe0, 24), true); want("  runs", wait(5), true); want("  and has stored", ((volatile uint32_t *)data)[0] != 0x1a57, true);
	last[1023] = 0; p = store(last + 1019, 0x400000, 1); want("a batch that runs off the end of the space", exec(0x7fffffe0, 32), false);
	want("a batch longer than the space", exec(0x7ffff000, 8192), false);
	want("a batch where nothing is mapped", exec(0x30000000, 64), false);
	want("a batch above 2 GB", exec(0x80000000ull, 64), false); want("a batch above 4 GB", exec(0x100010000ull, 64), false); want("an odd address", exec(0x10004, 64), false); want("no length", exec(0x10000, 0), false);
	for (int k = 0; k < 1024; k++) c[k] = 0;
	want("a batch without an end, then nothing mapped", exec(0x10000, 65536), false);
	c[0] = MI(OP_BATCH_START, 0) | MI_BATCH_PPGTT; c[1] = 0x10000; want("a loop", exec(0x10000, 64), false);
	c[1] = 0x50000000; want("goes on where nothing is mapped", exec(0x10000, 64), false);
	c[0] = MI(OP_BATCH_END, 0); c[1] = 0;
	want("the list of batches at a bad pointer", exec(0x10000, 64, 0x1000), false); want("  at a kernel address", exec(0x10000, 64, 0xffffff8000200000ull), false); want("the syncs at a bad pointer", exec(0x10000, 64, 0, 0x1000), false);
	uint64_t h = 0; want("bind of nothing", bindAt(AGPU_VM_BIND_OP_MAP, 0, 0x20000, 4096), false); want("bind over the end", bindAt(AGPU_VM_BIND_OP_MAP, lastBo, 0x7ffff000, 8192), false); (void)h;
	p = store(c, 0x400000, 0x600d); *p++ = MI(OP_BATCH_END, 0); *p++ = 0; want("a good one afterwards", exec(0x10000, 64), true); want("  runs", wait(5), true); want("  and has stored", ((volatile uint32_t *)data)[0] != 0x600d, true);
	return bad;
}
static int spinJob(uint32_t turns, uint32_t groups)
{
	static uint32_t *cmd, *page; if (!cmd) { cmd = bo(4096, 0x10000); page = bo(4096, 0x20000); if (!cmd || !page) return 1; }
	spinPage(page, turns); uint32_t *q = copyGroups(cmd, 0x20000, 0, groups); *q++ = MI(OP_BATCH_END, 0); *q++ = 0;
	return (int)exec(0x10000, (uint32_t)((char *)q - (char *)cmd));
}
static int spin(uint32_t turns, uint32_t groups, int times)
{
	if (int e = begin()) return e;
	double t = now(); int e = 0; for (int i = 0; i < times && !e; i++) e = spinJob(turns, groups);
	uint32_t w = e ? 0 : wait(30); printf("spin %u turns, %u groups, %d times: submit 0x%x, wait 0x%x after %.0f ms\n", turns, groups, times, e, w, (now() - t) * 1e3);
	return w || e;
}
// Programs that end while EXEC waits for room. own: it has all of its 64 jobs itself; else two others have what is left for it of the user's
static int leaves()
{
	static const char *how[] = {"SIGTERM", "SIGKILL", "exit() of another thread", "a crash of another thread", "SIGABRT"}; int bad = 0;
	for (int own = 1; own >= 0; own--) {
		pid_t other[2] = {}; int p[2]; char c;
		for (int i = 0; i < 2 && !own; i++) { if (pipe(p)) return 1; if (!(other[i] = fork())) { if (begin()) _exit(1); for (int k = 0; k < 64; k++) if (spinJob(100000, 80000)) _exit(1); c = 1; if (write(p[1], &c, 1)) {} usleep(500000000); _exit(0); } close(p[1]); if (read(p[0], &c, 1) != 1) { printf("the others didn't start\n"); bad++; } close(p[0]); }
		for (int h = 0; h < 5; h++) {
			int said[2], order[2]; if (pipe(said) || pipe(order)) return 1;
			static int listen; listen = order[0];
			pid_t v = fork();
			if (!v) {
				void *t; close(said[0]); close(order[1]); static int kind; kind = h;
				if (h == 2 || h == 3) pthread_create(&t, nullptr, [](void *) -> void * { char x; if (read(listen, &x, 1)) {} if (kind == 2) _exit(0); *(volatile int *)8 = 1; return nullptr; }, nullptr);
				if (begin()) _exit(1);
				for (;;) { c = 1; if (write(said[1], &c, 1) != 1 || spinJob(100000, 80000)) _exit(1); }
			}
			close(said[1]); close(order[0]);
			static volatile int jobs; jobs = 0; static int from; from = said[0]; void *t; pthread_create(&t, nullptr, [](void *) -> void * { char x; while (read(from, &x, 1) == 1) jobs = jobs + 1; return nullptr; }, nullptr);
			int last = -1; for (int i = 0; i < 100 && !(jobs && jobs == last); i++) { last = jobs; usleep(400000); }       // no further call for 0.4 s: it waits
			double t0 = now(); if (h == 2 || h == 3) { if (write(order[1], &c, 1)) {} } else kill(v, h == 0 ? 15 : h == 1 ? 9 : 6);
			int st; waitpid(v, &st, 0); double took = now() - t0; close(order[1]); pthread_join(t, nullptr); close(said[0]);
			bool ok = took < 0.8 && last > (own ? 60 : 10); bad += !ok;
			printf("%s %s, waiting for room that %s: gone after %.0f ms (call %d, status 0x%x)\n", ok ? "ok  " : "FAIL", how[h], own ? "its own jobs have" : "others have", took * 1e3, last, st);
		}
		for (pid_t o : other) if (o) { int st; kill(o, 9); waitpid(o, &st, 0); }
	}
	return bad;
}
static int frames(double seconds)
{
	if (int e = begin()) return e;
	const double t0 = now(); double worst = 0, sum = 0; int n = 0, late = 0, over100 = 0;
	for (;; n++) {
		const double due = t0 + n / 60.0; double t = now(); if (t - t0 > seconds) break;
		if (t < due) usleep((unsigned)((due - t) * 1e6));
		t = now(); if (spinJob(100, 1400) || wait(30)) { printf("frame %d failed\n", n); return 1; }
		t = now() - t; sum += t; if (t > worst) worst = t; late += t > 1 / 60.0; over100 += t > 0.1;
		while (now() > t0 + (n + 1) / 60.0 + 1 / 60.0) n++;                 // those it has missed
	}
	printf("frames: %d due in %.0f s, mean %.2f ms, %d later than 16.7 ms, %d later than 100 ms, longest %.0f ms\n", n, seconds, sum / (n + !n) * 1e3, late, over100, worst * 1e3);
	return 0;
}
static int killed(int times, bool byKill)
{
	int bad = 0; double t0 = now(), worst = 0;
	for (int i = 0; i < times; i++) {
		int p[2]; if (pipe(p)) return 1;
		pid_t c = fork();
		if (!c) { char ok = !begin() && bo(1 << 20, 0x1000000) && !spinJob(0, i & 1 ? 100000 : 140); if (write(p[1], &ok, 1)) {} usleep(byKill ? 100000000 : 2000); _exit(0); }
		char ok = 0; if (read(p[0], &ok, 1) != 1 || !ok) bad++; close(p[0]); close(p[1]);
		usleep(1000 + (i * 7919) % 30000); double t = now(); if (byKill) kill(c, 9); int st; waitpid(c, &st, 0); t = now() - t; if (t > worst) worst = t;
	}
	printf("%d programs %s with a shader running: %d didn't start right, the longest took %.0f ms to go, %.1f s in all\n", times, byKill ? "killed" : "that just left", bad, worst * 1e3, now() - t0);
	return bad;
}
static uint32_t waitFor(uint64_t value, double s)
{
	uint64_t first = 0; struct { agpu_sync_wait w; agpu_sync_point p; } w = {{(uint64_t)(s * 1e9), AGPU_SYNC_WAIT_ALL, 1}, {(uint32_t)sync1, 0, value}};
	return call(AGPU_SYNC_WAIT, &w, sizeof w, nullptr, 0, nullptr, 0, &first, 1);
}
static uint32_t waitResult; static double waitTook;
static void *waiter(void *s) { double t = now(); waitResult = waitFor(1, *(double *)s); waitTook = now() - t; return nullptr; }
static int waits()
{
	double limit = 5; void *t; int bad = 0;
	if (int e = begin()) return e;
	pthread_create(&t, nullptr, waiter, &limit); usleep(100000);
	double t0 = now(); uint64_t none1 = 0, none2 = 0; bool mapped = service[0] == 'A' ? bo(4096, 0x10000) != nullptr : IOConnectMapMemory64(C, 0x7777, mach_task_self(), &none1, &none2, 1) != 0; double took = now() - t0;
	agpu_sync_point p = {(uint32_t)sync1, 0, 1}; uint32_t e = call(AGPU_SYNC_SIGNAL, &p, sizeof p); pthread_join(t, nullptr);
	bool ok = mapped && !e && !waitResult && took < 1 && waitTook < 1; bad += !ok;
	printf("%s the call that maps a buffer took %.1f ms while another thread waits, whose wait ended with 0x%x after %.1f ms\n", ok ? "ok  " : "FAIL", took * 1e3, waitResult, waitTook * 1e3);
	double worst = 0; int none = 0; limit = 20;
	for (int i = 0; i < 100; i++) {                         // closed while one thread waits and another maps
		if (i && begin()) return 1;
		static volatile bool go; go = true;
		void *m; pthread_create(&t, nullptr, waiter, &limit); if (!i) { p.value = 0; call(AGPU_SYNC_RESET, &p.handle, 4); }
		pthread_create(&m, nullptr, [](void *) -> void * { while (go) { agpu_bo_new n; memset(&n, 0, sizeof n); n.info.domain = AGPU_BO_DOMAIN_GART | AGPU_BO_DOMAIN_MAPPABLE; n.info.size = 4096; uint64_t a = 0, l = 0;
			if (call(AGPU_BO_NEW, &n, sizeof n, &n, sizeof n)) break; if (IOConnectMapMemory64(C, (uint32_t)n.info.map_handle, mach_task_self(), &a, &l, 1)) break; } return nullptr; }, nullptr);
		usleep(500 + (unsigned)(i * 7919) % 5000); t0 = now(); IOServiceClose(C); took = now() - t0; go = false;
		pthread_join(t, nullptr); pthread_join(m, nullptr); if (took > worst) worst = took; none += waitResult == 0;
	}
	ok = worst < 1 && !none; bad += !ok;
	printf("%s 100 connections closed under a waiting and a mapping thread: at most %.1f ms, %d waits said all was well, the last 0x%x\n", ok ? "ok  " : "FAIL", worst * 1e3, none, waitResult);
	return bad;
}
static int client(double seconds)
{
	io_object_t s = IOServiceGetMatchingService(0, IOServiceMatching("AnathemaHSWGPU"));
	if (!s) { printf("no AnathemaHSWGPU\n"); return 2; }
	if (uint32_t e = (uint32_t)IOServiceOpen(s, mach_task_self(), AGPU_CLIENT_TYPE, &C)) { printf("client %d: open: 0x%x%s\n", me, e, e == 0xe00002e2 ? ": refused, as too many jobs of this program or user were stopped" : ""); return 3; }
	uint64_t p = AGPU_PARAM_PCI_DEVICE, dev = 0, sync = 0, zero = 0;
	MUST(call(AGPU_GETPARAM, nullptr, 0, nullptr, 0, &p, 1, &dev, 1));
	agpu_vm_init vi = {1ull << 30, 1 << 20}; MUST(call(AGPU_VM_INIT, &vi, sizeof vi));
	agpu_channel_alloc ca; memset(&ca, 0, sizeof ca); ca.tt_ctxdma_handle = AGPU_ENGINE_RUNLIST_GR; MUST(call(AGPU_CHANNEL_ALLOC, &ca, sizeof ca, &ca, sizeof ca));
	MUST(call(AGPU_SYNC_CREATE, nullptr, 0, nullptr, 0, &zero, 1, &sync, 1));
	// everybody's numbers at the same address, and a page at one that only this client has
	uint32_t *cmd = bo(4096, 0x10000), *tool = bo(4096, 0x20000), *num = bo(32768, 0x400000), *own = bo(4096, 0x500000 + (uint32_t)me * 4096), *seen = bo(65536, 0x600000);
	if (!cmd || !tool || !num || !own || !seen) return 1;
	for (int i = 0; i < 1024; i++) own[i] = 0x5ec20000u + (uint32_t)me;
	copyPair(tool, 0, 0x400000, 0x404000, true); copyPair(tool, 1, 0x404000, 0x405000, true); copyPair(tool, 2, 0x405000, 0x406000, true); copyPair(tool, 3, 0x500000, 0x600000);
	uint32_t *px = bo(1 << 20, 0x800000), *state = bo(4096, 0x30000);
	if (!px || !state) return 1;
	const uint32_t colour = 0xff000000u | (uint32_t)(me & 1 ? 0xff0000 : 0) | (uint32_t)(me & 2 ? 0xff00 : 0) | (uint32_t)(me & 4 ? 0 : 0xff);
	const RectJob rj = {0x800000, 640, 400, 2560, 10 + (uint32_t)me, 20, 600, 380, me & 1 ? 1.f : 0.f, me & 2 ? 1.f : 0.f, me & 4 ? 0.f : 1.f, 1};
	uint64_t rounds = 0, bad = 0, foreign = 0, t0 = mach_absolute_time(), worst = 0;
	while ((double)(mach_absolute_time() - t0) / 1e9 < seconds && !bad && !foreign) {
		rounds++;
		uint32_t want = 0;
		for (uint32_t i = 0; i < 4096; i++) want += num[i] = i * (uint32_t)rounds + (uint32_t)me;
		num[0x6000 / 4] = 0;
		uint32_t *q = copyGroups(cmd, 0x20000, 0, 256); q = copyGroups(q, 0x20000, 1, 16); q = copyGroups(q, 0x20000, 2, 1); q = copyPages(q, 0x20000, 3, 16);
		if (rounds % 16 == 1) { memset(px, 0, 1 << 20); q = rectJob(q, state, 0x30000, rj); }
		*q++ = MI(OP_BATCH_END, 0); *q++ = 0;
		agpu_exec_push push = {0x10000, (uint32_t)((char *)q - (char *)cmd), 0};
		agpu_sync sig = {AGPU_SYNC_TIMELINE, (uint32_t)sync, rounds};
		agpu_exec e; memset(&e, 0, sizeof e); e.channel = (uint32_t)ca.channel; e.push_count = 1; e.push_ptr = (uint64_t)&push; e.sig_count = 1; e.sig_ptr = (uint64_t)&sig;
		uint64_t t = mach_absolute_time(), first = 0;
		MUST(call(AGPU_EXEC, &e, sizeof e));
		struct { agpu_sync_wait w; agpu_sync_point p; } w = {{20000000000ull, AGPU_SYNC_WAIT_ALL, 1}, {(uint32_t)sync, 0, rounds}};
		MUST(call(AGPU_SYNC_WAIT, &w, sizeof w, nullptr, 0, nullptr, 0, &first, 1));
		t = mach_absolute_time() - t; if (t > worst) worst = t;
		if (((volatile uint32_t *)num)[0x6000 / 4] != want) { bad++; printf("client %d round %llu: sum %u, not %u\n", me, (unsigned long long)rounds, num[0x6000 / 4], want); }
		if (rounds % 16 == 1) if (uint32_t w = rectWrong(px, rj, colour)) { bad++; printf("client %d round %llu: %u pixels wrong\n", me, (unsigned long long)rounds, w); }
		for (int i = 0; i < 16; i++) { uint32_t v = ((volatile uint32_t *)seen)[i * 1024]; if (v != (i == me ? 0x5ec20000u + (uint32_t)me : 0)) { foreign++; printf("client %d reads %x at page %d\n", me, v, i); } }
	}
	printf("client %d on 8086:%04x: %llu sums (a filled rectangle with every 16th), %llu wrong, %llu words of others, mean %.0f us, worst %.0f us\n", me, (unsigned)dev, (unsigned long long)rounds, (unsigned long long)bad, (unsigned long long)foreign,
	       (double)(mach_absolute_time() - t0) / 1e3 / (double)rounds, (double)worst / 1e3);
	return bad || foreign || !rounds;
}
int main(int argc, char **argv)
{
	setvbuf(stdout, nullptr, 1 /* _IOLBF */, 0);             // each line at once: a program that hangs and is killed has said what it knew
	auto arg = [&](int i, int def) { return argc > i ? atoi(argv[i]) : def; };
	if (argc > 2 && !strcmp(argv[1], "on")) { service = argv[2]; argc -= 2; argv += 2; }
	if (argc > 2 && !strcmp(argv[1], "as")) { if (setreuid((uid_t)atoi(argv[2]), 0)) { printf("setreuid failed\n"); return 1; } argc -= 2; argv += 2; }
	if (argc > 1 && !strcmp(argv[1], "usermem")) { int r = usermem(); printf("%s\n", r ? "FAILED" : "PASSED"); return r; }
	if (argc > 1 && !strcmp(argv[1], "wait")) { int r = waits(); printf("%s\n", r ? "FAILED" : "PASSED"); return r; }
	if (argc > 1 && !strcmp(argv[1], "leave")) { int r = leaves(); printf("%s\n", r ? "FAILED" : "PASSED"); return r; }
	if (argc > 1 && !strcmp(argv[1], "frames")) return frames(arg(2, 20));
	if (argc > 1 && !strcmp(argv[1], "many")) { int n = 0; while (n < 200 && !begin()) n++; printf("%d connections\n%s\n", n, n == 8 ? "PASSED" : "FAILED"); return n != 8; }
	if (argc > 1 && !strcmp(argv[1], "race")) { int r = race(arg(2, 5)); printf("%s\n", r ? "FAILED" : "PASSED"); return r; }
	if (argc > 1 && !strcmp(argv[1], "edge")) { int r = edge(); printf("%s\n", r ? "FAILED" : "PASSED"); return r; }
	if (argc > 1 && !strcmp(argv[1], "spin")) return spin((uint32_t)arg(2, 0), (uint32_t)arg(3, 140), arg(4, 1));
	if (argc > 1 && !strcmp(argv[1], "kill")) { int r = killed(arg(2, 50), argc < 4 || strcmp(argv[3], "exit")); printf("%s\n", r ? "FAILED" : "PASSED"); return r; }
	int n = argc > 1 ? atoi(argv[1]) : 1, bad = 0; double s = argc > 2 ? atof(argv[2]) : 2;
	for (me = 0; me < n && me < 16; me++) if (!fork()) { int r = client(s); fflush(stdout); _exit(r); }
	for (int st; waitpid(-1, &st, 0) > 0;) bad += st != 0;
	printf("%s\n", bad ? "FAILED" : "PASSED");
	return bad != 0;
}
