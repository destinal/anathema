// SPDX-License-Identifier: MIT
// idisp on the real chip from a Linux program, without macOS.
//   c++ -std=gnu++17 -O2 -I.. idisp_vfio.cpp ../idisp.cpp ../idisp_edid.cpp -o idisp_vfio
//   idisp_vfio read 0000:00:02.0              any driver may stay loaded: only reads registers (a write ends the program),
//                                             and compares what idisp would program for the running mode with what is there
//   idisp_vfio set 0000:00:02.0 [WxH@HZ]...   device bound to vfio-pci: sets each mode (default: all) with a test
//                                             picture for 5 s, counts vblank interrupts, tries off and on, and ends off
#include "../idisp.h"
#include <errno.h>
#include <fcntl.h>
#include <linux/vfio.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <string>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <unistd.h>
#include <x86intrin.h>

static volatile uint8_t *mmio;
static bool readOnly;

[[noreturn]] static void die(const char *what) { fprintf(stderr, "%s: %s\n", what, strerror(errno)); exit(1); }
static uint32_t ioRd(void *, uint32_t r) { return *(volatile uint32_t *)(mmio + r); }
static void ioWr(void *, uint32_t r, uint32_t v)
{
	if (readOnly) { fprintf(stderr, "write of %08x to %06x in read mode\n", v, r); exit(1); }
	*(volatile uint32_t *)(mmio + r) = v;
}
static void ioDelay(void *, uint32_t us) { usleep(us); }
static void __attribute__((format(printf, 2, 3))) ioLog(void *, const char *f, ...)
{
	va_list ap;
	va_start(ap, f);
	vprintf(f, ap);
	va_end(ap);
	puts("");
	fflush(stdout);
}

static int readMode(const std::string &sys)
{
	readOnly = true;
	int fd = open((sys + "/resource0").c_str(), O_RDONLY | O_SYNC);
	if (fd < 0) die("resource0");
	mmio = (volatile uint8_t *)mmap(nullptr, 0x200000, PROT_READ, MAP_SHARED, fd, 0);
	if (mmio == MAP_FAILED) die("mmap");
	IDisp d = {};
	d.io = IDIO{nullptr, ioRd, ioWr, ioDelay, ioLog};
	if (!idProbe(&d)) { puts("no pipe is running"); return 1; }
	const FBMode &m = d.fwMode;
	uint32_t hz = 0;
	bool run = idRunning(&d, &hz);
	printf("pipe %c, port %c, link %d: %ux%u, %u kHz, %u mHz by the frame counter, running %d, can set modes %d\n", 'A' + d.pipe,
	       'A' + d.ddi, d.link, m.hActive, m.vActive, m.pclkKHz, hz, run, idCanSetModes(&d));
	d.sink.hdmi = d.link == kIDHDMI;
	d.sink.maxTMDSkHz = 300000;
	IDState s;
	if (!idCompute(&d, m, IDSurface{d.fw.planeSurf, d.fw.planeStride}, &s)) { puts("idisp refuses the running mode"); return 1; }
	int bad = 0;
#define SAME(f) do { bool ok = s.f == d.fw.f; bad += !ok; printf("%-12s chip %08x  idisp %08x%s\n", #f, d.fw.f, s.f, ok ? "" : "  DIFFERENT"); } while (0)
	s.funcCtl |= 1u << 31;
	SAME(pll); SAME(clkSel); SAME(htotal); SAME(hblank); SAME(hsync); SAME(vtotal); SAME(vblank); SAME(vsync); SAME(pipesrc);
	SAME(mult); SAME(funcCtl); SAME(conf); SAME(bufCtl); SAME(trans[18]); SAME(trans[19]); SAME(planeCtl); SAME(planeStride);
	SAME(pfCtl); SAME(wmPipe); SAME(wmLP[0]); SAME(wmLP[1]); SAME(wmLP[2]); SAME(linetime); SAME(dipCtl);
	printf("%d of 24 different\n", bad);
	return bad != 0;
}

static int setMode(const std::string &sys, const char *bdf, int n, char **want)
{
	char link[256];
	ssize_t l = readlink((sys + "/iommu_group").c_str(), link, sizeof link - 1);
	if (l < 0) die("no IOMMU group (intel_iommu=on?)");
	link[l] = 0;
	int cont = open("/dev/vfio/vfio", O_RDWR), group = open((std::string("/dev/vfio") + strrchr(link, '/')).c_str(), O_RDWR);
	if (cont < 0 || group < 0) die("vfio");
	if (ioctl(group, VFIO_GROUP_SET_CONTAINER, &cont) || ioctl(cont, VFIO_SET_IOMMU, VFIO_TYPE1_IOMMU)) die("vfio container");
	int dev = ioctl(group, VFIO_GROUP_GET_DEVICE_FD, bdf);
	if (dev < 0) die("vfio device");
	vfio_region_info bar = {}, cfg = {};
	bar.argsz = cfg.argsz = sizeof bar;
	bar.index = VFIO_PCI_BAR0_REGION_INDEX;
	cfg.index = VFIO_PCI_CONFIG_REGION_INDEX;
	if (ioctl(dev, VFIO_DEVICE_GET_REGION_INFO, &bar) || ioctl(dev, VFIO_DEVICE_GET_REGION_INFO, &cfg)) die("regions");
	uint16_t cmd = 0;
	if (pread(dev, &cmd, 2, (off_t)cfg.offset + 4) != 2) die("config");
	cmd |= 6;                                     // memory, bus master
	if (pwrite(dev, &cmd, 2, (off_t)cfg.offset + 4) != 2) die("config");
	mmio = (volatile uint8_t *)mmap(nullptr, bar.size, PROT_READ | PROT_WRITE, MAP_SHARED, dev, (off_t)bar.offset);
	if (mmio == MAP_FAILED) die("BAR 0");

	IDisp d = {};
	d.io = IDIO{nullptr, ioRd, ioWr, ioDelay, ioLog};
	if (idProbe(&d) ? !idReadSink(&d) : !idColdStart(&d)) { puts("no monitor found"); return 1; }
	d.cursor = true;
	FBMode m[FB_MAX_MODES];
	uint32_t count = idEdidModes(d.sink.edid, d.sink.edidLen, m, FB_MAX_MODES);

	// one screen for the largest mode, in the GGTT at 128 MB
	const uint32_t ggtt = 0x8000000;
	const uint64_t iova = 0x10000000;
	size_t bytes = ((size_t)((m[0].hActive * 4 + 63) & ~63) * m[0].vActive + 4095) & ~(size_t)4095;
	uint8_t *fb = (uint8_t *)mmap(nullptr, bytes, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_POPULATE, -1, 0);
	vfio_iommu_type1_dma_map map = {};
	map.argsz = sizeof map;
	map.flags = VFIO_DMA_MAP_FLAG_READ;           // the chip only reads it
	map.vaddr = (uintptr_t)fb;
	map.iova = iova;
	map.size = bytes;
	if (fb == MAP_FAILED || ioctl(cont, VFIO_IOMMU_MAP_DMA, &map)) die("screen memory");
	for (size_t i = 0; i < bytes / 4096; i++) ioWr(nullptr, 0x200000 + (ggtt / 4096 + (uint32_t)i) * 4, (uint32_t)(iova + i * 4096) | 1);
	(void)ioRd(nullptr, 0x200000 + ggtt / 1024);
	ioWr(nullptr, 0x101008, 1);

	int bad = 0, tried = 0;
	for (uint32_t i = 0; i < count; i++) {
		char name[32];
		snprintf(name, sizeof name, "%ux%u@%u", m[i].hActive, m[i].vActive, (m[i].refreshMilliHz() + 500) / 1000);
		bool wanted = n == 0;
		for (int k = 0; k < n; k++) wanted = wanted || !strcmp(want[k], name);
		if (!wanted) continue;
		if (!idModeOK(&d, m[i])) { printf("%s: over the limits\n", name); continue; }
		uint32_t w = m[i].hActive, h = m[i].vActive, stride = (w * 4 + 63) & ~63u;
		for (uint32_t y = 0; y < h; y++)          // frame, colour bars, grey ramp
			for (uint32_t x = 0; x < w; x++) {
				static const uint32_t bars[8] = {0xffffff, 0xffff00, 0x00ffff, 0x00ff00, 0xff00ff, 0xff0000, 0x0000ff, 0};
				uint32_t g = x * 255 / (w - 1), c = y < h * 3 / 4 ? bars[x * 8 / w] : g * 0x010101;
				if (!x || !y || x == w - 1 || y == h - 1) c = 0xffffff;
				memcpy(fb + (size_t)y * stride + x * 4, &c, 4);
			}
		for (size_t o = 0; o < bytes; o += 64) _mm_clflush(fb + o);
		_mm_mfence();
		tried++;
		IDState s;
		bool ok = idCompute(&d, m[i], IDSurface{ggtt, stride}, &s) && idSetMode(&d, &s);
		uint32_t vbl = 0;
		if (ok) {                                 // the interrupt's status bits, polled: masked at the CPU, seen in DEIIR
			idIrqEnable(&d, true, true);
			for (int t = 0; t < 5000; t++) { if (idIrq(&d) & kIDEvVblank) vbl++; usleep(1000); }
			idIrqDisable(&d);
			idSetPower(&d, false);
			usleep(1000000);
			ok = idSetPower(&d, true) && idRunning(&d, nullptr);
			sleep(2);
		}
		printf("%s: %s, %u vblanks in about 5 s\n", name, ok ? "ok, also after off and on" : "FAILED", vbl);
		bad += !ok || vbl < 200;
	}
	idSetPower(&d, false);
	printf("%d modes tried, %d bad\n", tried, bad);
	return bad || !tried;
}

int main(int c, char **v)
{
	if (c < 3) { fprintf(stderr, "usage: idisp_vfio read|set BDF [WxH@HZ]...\n"); return 2; }
	std::string sys = std::string("/sys/bus/pci/devices/") + v[2];
	return !strcmp(v[1], "read") ? readMode(sys) : setMode(sys, v[2], c - 3, v + 3);
}
