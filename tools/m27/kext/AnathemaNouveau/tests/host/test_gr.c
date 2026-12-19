/* SPDX-License-Identifier: MIT */
/*
 * gr with secure boot against the fake GM204 and the stand-in firmware (fw_standin.c, fakefalcon.c), each on its own
 * fake GPU and device:
 *   - the files nvkm asks for, with the sizes served; the stand-ins' headers as nvkm parsed them (its debug dumps);
 *   - the WPR image nvkm built (its read-back dump: one header per LS falcon, the LSB headers' sizes from the
 *     stand-ins) and the ACR descriptor it handed the PMU;
 *   - the ACR load sequence on the PMU falcon in the BAR0 log, in order, then FECS/GPCCS started and FECS's ready bit;
 *   - gr up (the first GPU connection references it): GRAPH_UNITS, the class list;
 *   - fini boots the ACR unload image; destroy gives every DMA byte back;
 *   - the debug-fused PMU gets the debug signature; a failing ACR, a malformed signature file and missing firmware
 *     leave gr off (copy still there) without a crash.
 * What only a card (or the GM204 mock) can show is listed in the README's status; the fake's limits in fakefalcon.c.
 */
#include <stdio.h>
#include <string.h>
#include <stdlib.h>
#include "anv.h"
#include "anv_gpu.h"
#include "host.h"
#include "tests.h"
#include "fw_standin.h"

static char lines[4096][200];
static int nlines;

static void capture(const char *line)
{
	if (nlines < 4096)
		snprintf(lines[nlines++], sizeof(lines[0]), "%s", line);
}

/* the first captured line at or after *from containing all of a, b (b may be NULL); its index, -1 */
static int find(int from, const char *a, const char *b)
{
	for (int i = from < 0 ? 0 : from; i < nlines; i++)
		if (strstr(lines[i], a) && (!b || strstr(lines[i], b)))
			return i;
	return -1;
}

static void desc_for(struct anv_pci_desc *d, struct fake_gpu *g)
{
	memset(d, 0, sizeof(*d));
	d->pci = fake_gpu_pci(g);
	d->bus = 1;
	d->bar[0].phys = FAKE_BAR0_PHYS;
	d->bar[0].size = FAKE_BAR0_SIZE;
	d->bar[1].phys = FAKE_BAR1_PHYS;
	d->bar[1].size = FAKE_BAR1_SIZE;
	d->bar[1].is64 = d->bar[1].prefetch = 1;
	d->bar[3].phys = FAKE_BAR3_PHYS;
	d->bar[3].size = FAKE_BAR3_SIZE;
	d->bar[3].is64 = d->bar[3].prefetch = 1;
	d->msi = 1;
	d->cfg = "NvBios=anv-synthetic-vbios.rom";
	d->dbg = getenv("ANV_GR_DBG") ? getenv("ANV_GR_DBG") : "debug";
}

struct run {
	struct fake_gpu *g;
	struct anv_device *dev;
	anv_gpu_conn *c;
	int create, init, open;
	uint64_t units;
	int units_ret;
	uint32_t cls[8], ncls;
	struct fake_falcon_stats after;	/* the fake's counters after fini and destroy */
};

/* create, init, open a GPU connection (gr comes up there), read GRAPH_UNITS and the class list */
static void bring_up(struct run *r)
{
	struct anv_pci_desc d;
	int loud = getenv("ANV_GR_LOG") != NULL;	/* ANV_GR_LOG=1: show nvkm's log of these runs */
	memset(r, 0, sizeof(*r));
	r->g = fake_gpu_new(FAKE_BOOT0_GM204);
	desc_for(&d, r->g);
	nlines = 0;
	host_log_set_hook(capture);
	host_log_quiet(!loud);
	r->init = r->open = r->units_ret = -1;
	r->create = anv_device_create(&d, &r->dev);
	if (!r->create)
		r->init = anv_device_init(r->dev);
	if (!r->init)
		r->open = anv_gpu_open(r->dev, &r->c);
	if (!r->open) {
		r->units_ret = anv_gpu_getparam(r->c, AGPU_PARAM_GRAPH_UNITS, &r->units);
		anv_gpu_class_list(r->c, AGPU_ENGINE_COPY | AGPU_ENGINE_3D | AGPU_ENGINE_COMPUTE, r->cls, 8, &r->ncls);
	}
	host_log_quiet(0);
}

static void take_down(struct run *r)
{
	host_log_quiet(1);
	if (r->c)
		anv_gpu_close(r->c);
	if (r->dev) {
		anv_device_fini(r->dev, 0);
		anv_device_destroy(&r->dev);
	}
	host_log_quiet(0);
	host_log_set_hook(NULL);
	r->after = *fake_falcon_stats();
	fake_gpu_free(r->g);
}

static int has_class(const struct run *r, uint32_t cls)
{
	for (uint32_t i = 0; i < r->ncls; i++)
		if (r->cls[i] == cls)
			return 1;
	return 0;
}

static void requests(void)
{
	static const struct { const char *leaf; int64_t size; } want[] = {
		{ "acr/ucode_load.bin", ANV_SI_HS_SIZE }, { "acr/bl.bin", ANV_SI_BL_SIZE },
		{ "acr/ucode_unload.bin", ANV_SI_HS_SIZE },
		{ "gr/fecs_bl.bin", ANV_SI_BL_SIZE }, { "gr/fecs_inst.bin", ANV_SI_FECS_INST },
		{ "gr/fecs_data.bin", ANV_SI_FECS_DATA }, { "gr/fecs_sig.bin", 76 },
		{ "gr/gpccs_bl.bin", ANV_SI_BL_SIZE }, { "gr/gpccs_inst.bin", ANV_SI_GPCCS_INST },
		{ "gr/gpccs_data.bin", ANV_SI_GPCCS_DATA }, { "gr/gpccs_sig.bin", 76 },
		{ "gr/sw_nonctx.bin", 24 }, { "gr/sw_ctx.bin", 24 }, { "gr/sw_bundle_init.bin", 16 },
		{ "gr/sw_method_init.bin", 16 },
	};
	const struct host_fw_request *req;
	int n, bad = 0, other = 0;
	char what[300];

	req = host_firmware_requests(&n, 0);
	for (unsigned k = 0; k < sizeof(want) / sizeof(want[0]); k++) {
		char name[64];
		int seen = 0;
		snprintf(name, sizeof(name), "nvidia/gm204/%s", want[k].leaf);
		for (int i = 0; i < n; i++)
			if (!strcmp(req[i].name, name))
				seen += req[i].size == want[k].size;
		if (!seen) {
			printf("#   not requested (or not with %lld bytes): %s\n", (long long)want[k].size, name);
			bad++;
		}
	}
	for (int i = 0; i < n; i++)
		if (strncmp(req[i].name, "nvidia/gm204/", 13) && strcmp(req[i].name, "anv-synthetic-vbios.rom")) {
			printf("#   unexpected request: %s\n", req[i].name);
			other++;
		}
	snprintf(what, sizeof(what), "firmware: nvkm asked for the 15 GM204 files (acr bl/ucode_load/ucode_unload, gr "
		 "fecs/gpccs bl/inst/data/sig, sw_*) by their linux-firmware paths and got the stand-ins' sizes (%d requests, "
		 "%d missing, %d unexpected)", n, bad, other);
	t_result(!bad && !other, what, NULL);
}

static void parsing(void)
{
	int i, wpr, ok;
	char what[300];

	/* nvfw/fw.c and hs.c dump what they parse: the ACR load image's headers as fw_standin.c wrote them */
	i = find(0, "firmware \"nvidia/gm204/acr/ucode_load.bin\" loaded", NULL);
	ok = i >= 0 && find(i, "binMagic", "0x000010de") > i && find(i, "dataOffset", "0x400") > i &&
	     find(i, "dataSize", "0x600") > i && find(i, "sigProdOffset", "0x220") > i &&
	     find(i, "patchLoc", "0x180") > i && find(i, "dataDmaBase", "0x300") > i &&
	     find(i, "App[0]", "offset 0x100 size 0x200") > i;
	t_result(ok, "HS image parsing: the ACR load stand-in's bin header (magic 0x10de, data at 0x400, 0x600 bytes), "
		 "HS header (signatures, indirect patch location) and load header (data base 0x300, one app at 0x100 of "
		 "0x200) read back from nvkm's dumps", NULL);
	i = find(0, "firmware \"nvidia/gm204/acr/bl.bin\" loaded", NULL);
	t_result(i >= 0 && find(i, "startTag", "0xfd") > i && find(i, "codeSize", "0x100") > i,
		 "boot loader parsing: acr/bl.bin's descriptor (start tag 0xfd, 0x100 bytes of code)", NULL);

	/* gm200_acr_wpr_patch reads the WPR image back and dumps it: FECS (2) and GPCCS (3), then the end marker */
	wpr = find(0, "WPR region is from", NULL);
	{
		int f = find(wpr, "falconID", ": 2"), gp = find(wpr, "falconID", ": 3");
		int lf = find(f, "ucodeSize", NULL), lg = find(gp, "ucodeSize", NULL);
		/* lsfw.c: ucode = ALIGN(app_resident_data_offset, 256) + bootloader = ALIGN(inst, 256) + 0x100 */
		snprintf(what, sizeof(what), "WPR image (read back by nvkm): %s; FECS LSB %s; GPCCS LSB %s",
			 wpr >= 0 ? lines[wpr] + 30 : "-", lf >= 0 ? lines[lf] + 30 : "-", lg >= 0 ? lines[lg] + 30 : "-");
		t_result(wpr >= 0 && f > wpr && gp > wpr && lf > f && lg > gp &&
			 strstr(lines[lf], "0x500") && strstr(lines[lg], "0x400") &&
			 find(wpr, "bootstrapOwner", ": 0") > wpr && find(wpr, "status", ": 1") > wpr, what, NULL);
	}
	/* the descriptor gm200_acr_load_setup filled, as it dumped it */
	i = find(0, "acrDesc", NULL);
	t_result(i >= 0 && find(i, "wprRegionId", ": 1") > i && find(i, "noRegions", ": 2") > i &&
		 find(i, "readMask", "0xf") > i && find(i, "writeMask", "0xc") > i && find(i, "clientMask", "0x2") > i,
		 "ACR descriptor: WPR region 1 of 2, read mask 0xf, write mask 0xc, client mask 0x2", NULL);
}

static void sequence(struct fake_gpu *g)
{
	/* gm200_flcn_fw_load/_boot on the PMU (0x10a000), gm200_acr_wpr_check, then gf100_gr_init_ctxctl_ext */
	static const struct { int w; uint32_t addr, val, mask; const char *what; } step[] = {
		{ 1, 0x10a480, 0x40000000, 0x40000000, "bind the ACR instance block" },
		{ 0, 0x10a20c, 0x5000, 0x7000, "bind status 5" },
		{ 1, 0x10a058, 2, 2, "acknowledge" },
		{ 1, 0x10a180, 0x0100ff00, 0xffffffff, "IMEM write at the top (0xff00)" },
		{ 1, 0x10a188, 0xfd, 0xffff, "boot loader tag 0xfd" },
		{ 1, 0x10a1c0, 0x01000000, 0xffffffff, "DMEM write at 0: the boot loader's descriptor" },
		{ 1, 0x10a040, 0xcafebeef, 0xffffffff, "MAILBOX0 = 0xcafebeef" },
		{ 1, 0x10a104, 0xfd00, 0xffffffff, "boot vector" },
		{ 1, 0x10a100, 2, 2, "start" },
		{ 0, 0x10a100, 0x10, 0x10, "halted" },
		{ 0, 0x10a040, 0, 0xffffffff, "MAILBOX0 = 0 (success)" },
		{ 1, 0x100cd4, 2, 0xffffffff, "WPR start" },
		{ 1, 0x100cd4, 3, 0xffffffff, "WPR end" },
		{ 1, 0x41a130, 2, 2, "GPCCS started (CPUCTL alias)" },
		{ 1, 0x409130, 2, 2, "FECS started (CPUCTL alias)" },
		{ 0, 0x409800, 1, 1, "FECS ready" },
		{ 1, 0x409504, 0x21, 0xffffffff, "FECS: watchdog" },
		{ 1, 0x409504, 0x10, 0xffffffff, "FECS: context image size" },
	};
	int at = 0, missing = -1;
	char what[300];
	for (unsigned i = 0; i < sizeof(step) / sizeof(step[0]); i++) {
		int k = fake_log_find_val(g, at, step[i].w, step[i].addr, step[i].val, step[i].mask);
		if (k < 0) {
			missing = (int)i;
			break;
		}
		at = k;
	}
	snprintf(what, sizeof(what), "ACR load sequence in the BAR0 log, in order (%zu steps: bind, boot loader PIO to IMEM "
		 "top, descriptor to DMEM, mailbox, boot vector, start, halt, mailbox 0, WPR check, GPCCS and FECS started, "
		 "FECS ready and asked for its sizes)%s%s", sizeof(step) / sizeof(step[0]),
		 missing >= 0 ? "; missing from there on: " : "", missing >= 0 ? step[missing].what : "");
	t_result(missing < 0, what, NULL);
}

void gr_tests(void)
{
	struct run r;
	uint64_t dma_before;
	const struct fake_falcon_stats *st;
	char what[400];
	int n;

	printf("# --- gr with secure boot: stand-in firmware, fake falcons ---\n");
	fw_standin_register("gm204");
	host_firmware_requests(&n, 1);
	dma_before = host_dma_bytes;
	bring_up(&r);
	st = fake_falcon_stats();
	snprintf(what, sizeof(what), "create %d, init %d, first GPU connection %d: the ACR load image ran on the PMU (%d "
		 "load(s), error %#x), WPR %#llx-%#llx, FECS and GPCCS loaded and running; \"%.60s\"", r.create, r.init, r.open,
		 st->acr_loads, st->acr_error, (unsigned long long)st->wpr_start, (unsigned long long)st->wpr_end,
		 find(0, "anv: gr up", NULL) >= 0 ? strstr(lines[find(0, "anv: gr up", NULL)], "anv: gr up") : "no gr");
	/* exactly one secure boot: the device object of the connection must not re-run the device's init (anv.c) */
	t_result(!r.create && !r.init && !r.open && st->acr_loads == 1 && !st->acr_failures && st->wpr_start &&
		 st->wpr_end > st->wpr_start && st->fecs_running && st->gpccs_running && find(0, "anv: gr up", NULL) >= 0,
		 what, NULL);
	requests();
	parsing();
	sequence(r.g);
	snprintf(what, sizeof(what), "gr up: GRAPH_UNITS %d, %#llx; classes include MAXWELL_B 0xb197 and "
		 "MAXWELL_COMPUTE_B 0xb1c0 (%u classes)", r.units_ret, (unsigned long long)r.units, r.ncls);
	t_result(!r.units_ret && (r.units & 0xff) == 4 && ((r.units >> 8) & 0xffff) == 13 && has_class(&r, 0xb197) &&
		 has_class(&r, 0xb1c0), what, NULL);
	take_down(&r);
	snprintf(what, sizeof(what), "fini runs the ACR unload image (%d unload(s), WPR cleared: %s); destroy gives every DMA "
		 "byte back (%lld held)", r.after.acr_unloads, r.after.wpr_end ? "no" : "yes",
		 (long long)(host_dma_bytes - dma_before));
	t_result(r.after.acr_unloads == 1 && !r.after.wpr_end && host_dma_bytes == dma_before, what, NULL);

	/* a debug-fused PMU: nvkm must patch the debug signature (the fake's ACR refuses the production one there) */
	{
		struct anv_pci_desc d;
		memset(&r, 0, sizeof(r));
		r.g = fake_gpu_new(FAKE_BOOT0_GM204);
		fake_falcon_set_debug_fuse(1);
		desc_for(&d, r.g);
		nlines = 0;
		host_log_set_hook(capture);
		host_log_quiet(1);
		r.init = r.open = -1;
		if (!(r.create = anv_device_create(&d, &r.dev)) && !(r.init = anv_device_init(r.dev)))
			r.open = anv_gpu_open(r.dev, &r.c);
		host_log_quiet(0);
		snprintf(what, sizeof(what), "debug-fused PMU (0x10ac08 bit 20): nvkm patched the debug signature and the ACR "
			 "took it (%d load(s), error %#x)", fake_falcon_stats()->acr_loads, fake_falcon_stats()->acr_error);
		t_result(!r.open && fake_falcon_stats()->acr_loads == 1 && !fake_falcon_stats()->acr_failures, what, NULL);
		take_down(&r);
	}

	/* the ACR fails (as when NVIDIA's image refuses a WPR or a signature): gr stays off, copy works */
	fake_falcon_fail_acr(0x77);
	bring_up(&r);
	fake_falcon_fail_acr(0);
	snprintf(what, sizeof(what), "ACR fails (mailbox 0xfa110077): open %d, gr not up (GRAPH_UNITS %d), classes {%#x} "
		 "(%u), nvkm said why: \"%.70s\"", r.open, r.units_ret, r.ncls ? r.cls[0] : 0, r.ncls,
		 find(0, "mbox", NULL) >= 0 ? strstr(lines[find(0, "mbox", NULL)], "pmu") : "-");
	t_result(!r.open && r.units_ret == AGPU_ENOSYS && r.ncls == 1 && r.cls[0] == 0xb0b5 &&
		 find(0, "mbox fa110077", NULL) >= 0 && find(0, "gr did not come up", NULL) >= 0, what, NULL);
	take_down(&r);

	/* a malformed LS signature (75 bytes instead of 76). gm200_acr_wpr_build_lsb refuses it with a WARN and
	 * -EINVAL, but nvkm_acr_oneinit ignores wpr_build's result: the WPR goes out without FECS's LSB header. On a card
	 * NVIDIA's ACR then has no valid FECS image to load and gr fails at FECS's ready bit; the fake's "ACR" does not
	 * read the WPR (it is in VRAM), so here it only shows that nothing worse happens and that nvkm said so. */
	{
		static uint8_t short_sig[75];
		host_firmware_add("nvidia/gm204/gr/fecs_sig.bin", short_sig, sizeof(short_sig));
		bring_up(&r);
		snprintf(what, sizeof(what), "a 75-byte fecs_sig.bin: create %d, init %d, open %d, no crash; nvkm warned (%s) "
			 "and went on (its wpr_build result is not checked: the fake cannot show the ACR's refusal)",
			 r.create, r.init, r.open, find(0, "WARN", NULL) >= 0 ? "WARN_ON" : "no warning");
		t_result(!r.create && !r.init && find(0, "WARN", NULL) >= 0, what, NULL);
		take_down(&r);
		fw_standin_register("gm204");
	}

	/* no firmware at all: gr is not constructed (gm200_gr_nofw), acr warns and has nothing to boot */
	fw_standin_unregister("gm204");
	bring_up(&r);
	{
		struct anv_info info;
		int has_gr = 0;
		if (r.dev) {
			anv_device_info(r.dev, &info);
			for (unsigned i = 0; i < info.units; i++)
				has_gr |= !strcmp(info.unit[i].name, "gr");
		}
		snprintf(what, sizeof(what), "without the firmware: create %d, init %d, open %d; no gr unit, acr says \"%s\", "
			 "copy only (%u classes)", r.create, r.init, r.open,
			 find(0, "acr: firmware unavailable", NULL) >= 0 ? "firmware unavailable" : "?", r.ncls);
		t_result(!r.create && !r.init && !r.open && !has_gr && find(0, "acr: firmware unavailable", NULL) >= 0 &&
			 r.ncls == 1 && r.cls[0] == 0xb0b5, what, NULL);
	}
	take_down(&r);
	fw_standin_register("gm204");
}
