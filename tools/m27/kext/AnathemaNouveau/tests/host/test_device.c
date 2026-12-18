/* SPDX-License-Identifier: MIT */
/*
 * nvkm against the fake GM204, through the kext's API (glue/anv.h):
 *   - chip identification from PMC_BOOT_0 and the milestone-1 constructors;
 *   - without any VBIOS (nvkm finds no image in PRAMIN, PROM or the PCI ROM of the fake), create fails cleanly;
 *   - with the synthetic VBIOS (tests/host/vbios_synth.c) and the fake's board registers, anv_device_init runs every
 *     subdev's init, including fb (memory size and type), ltc, mmu and bar; then the display tests (test_disp.c);
 *   - the interrupt handler nvkm attached;
 *   - fini and destroy, and that the DMA memory nvkm took is given back.
 * The full BAR0 access log goes to a file (for comparison with a VFIO trace of a real card); its start is printed.
 */
#include <stdio.h>
#include <string.h>
#include <stdlib.h>
#include "anv.h"
#include "host.h"
#include "tests.h"

static char lines[256][256];
static int nlines;

static void capture(const char *line)
{
	if (nlines < 256 && (strstr(line, "rror") || strstr(line, "fail") || strstr(line, "unable") ||
			     strstr(line, "NVIDIA") || strstr(line, "not found") || strstr(line, "matched") ||
			     strstr(line, "fb: ")))
		snprintf(lines[nlines++], sizeof(lines[0]), "%s", line);
}

static const char *find_line(const char *needle)
{
	for (int i = 0; i < nlines; i++)
		if (strstr(lines[i], needle))
			return lines[i];
	return NULL;
}

static void print_units(const struct anv_info *info)
{
	printf("#   units (constructed, * = one-time init ran):");
	for (unsigned i = 0; i < info->units; i++)
		printf(" %s%s", info->unit[i].name, info->unit[i].oneinit_done ? "*" : "");
	printf("\n");
}

static int has_unit(const struct anv_info *info, const char *name)
{
	for (unsigned i = 0; i < info->units; i++)
		if (!strcmp(info->unit[i].name, name))
			return 1;
	return 0;
}

static void fill_desc(struct anv_pci_desc *d, struct fake_gpu *g, const char *cfg)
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
	d->cfg = cfg;
	d->dbg = getenv("ANV_DBG") ? getenv("ANV_DBG") : "debug";
}

/* create must fail cleanly when nvkm finds no VBIOS: its bios constructor runs first and shadows the image */
static void no_vbios(void)
{
	struct fake_gpu *g = fake_gpu_new(FAKE_BOOT0_GM204);
	struct anv_pci_desc d;
	struct anv_device *dev = NULL;
	uint64_t dma_before = host_dma_bytes;
	char what[200];
	int ret;

	nlines = 0;
	printf("# --- anv_device_create, fake GM204 without any VBIOS ---\n");
	fill_desc(&d, g, NULL);
	ret = anv_device_create(&d, &dev);
	snprintf(what, sizeof(what), "without a VBIOS, create fails in the bios constructor (%d, \"%s\") and cleans up",
		 ret, find_line("unable to locate") ? "unable to locate usable image" : "?");
	t_result(ret == -22 && !dev && find_line("unable to locate usable image") && find_line("NVIDIA GM204") &&
		 !fake_gpu_irq_attached(g) && host_dma_bytes == dma_before, what, NULL);
	fake_gpu_free(g);
}

void device_tests(const char *trace_path)
{
	static const char *const m1[] = { "top", "pci", "bios", "devinit", "privring", "gpio", "i2c", "fuse", "mc",
					  "bus", "timer", "imem", "fb", "ltc", "mmu", "bar", "ce0", "ce1", "ce2", "disp",
					  "dma", "fifo" };
	struct fake_gpu *g;
	struct anv_pci_desc d;
	struct anv_device *dev = NULL;
	struct anv_info info;
	uint64_t dma_before = host_dma_bytes, vsize;
	const void *vbios;
	int ret, missing = 0, first;
	char what[512];

	host_log_set_hook(capture);
	no_vbios();

	vbios = vbios_synth(&vsize);
	host_firmware_add("anv-synthetic-vbios.rom", vbios, vsize);
	g = fake_gpu_new(FAKE_BOOT0_GM204);
	fill_desc(&d, g, "NvBios=anv-synthetic-vbios.rom");
	nlines = 0;

	printf("# --- anv_device_create, fake GM204 (PMC_BOOT_0 %#010x) with the synthetic VBIOS (NvBios=) ---\n",
	       FAKE_BOOT0_GM204);
	ret = anv_device_create(&d, &dev);
	snprintf(what, sizeof(what), "anv_device_create succeeds (returned %d)", ret);
	t_result(ret == 0, what, NULL);
	if (ret) {
		fake_gpu_free(g);
		host_log_set_hook(NULL);
		return;
	}
	anv_device_info(dev, &info);
	snprintf(what, sizeof(what), "identified chipset %#x rev %#x as %s, crystal %u kHz", info.chipset, info.chiprev,
		 info.chip_name ? info.chip_name : "?", info.crystal_khz);
	t_result(info.chipset == 0x124 && info.chiprev == 0xa1 && info.chip_name && !strcmp(info.chip_name, "GM204") &&
		 info.crystal_khz == 27000, what, NULL);
	print_units(&info);
	for (unsigned i = 0; i < sizeof(m1) / sizeof(m1[0]); i++) {
		if (!has_unit(&info, m1[i])) {
			printf("#   missing unit: %s\n", m1[i]);
			missing++;
		}
	}
	snprintf(what, sizeof(what), "the %zu subdevs and engines of milestone 1 and the GPU user client (copy engines, "
		 "fifo) were constructed, nothing else (%u)",
		 sizeof(m1) / sizeof(m1[0]), info.units);
	t_result(missing == 0 && info.units == sizeof(m1) / sizeof(m1[0]), what, NULL);
	first = fake_log_find(g, 0, 0x000000);
	t_result(fake_log_find(g, 0, 0x000004) == 0 && first > 0,
		 "the first BAR0 accesses are the endianness check (PMC_BOOT_1) and then PMC_BOOT_0", NULL);
	t_result(fake_gpu_irq_attached(g), "nvkm attached its interrupt handler (request_irq -> mk_irq_attach)", NULL);
	printf("#   %llu BAR0 accesses during create (%zu log lines)\n",
	       (unsigned long long)fake_log_accesses(g), fake_log_lines(g));

	printf("# --- anv_device_init ---\n");
	nlines = 0;
	ret = anv_device_init(dev);
	anv_device_info(dev, &info);
	print_units(&info);
	if (ret == 0) {
		int all = 1;
		static const char *const once[] = { "pci", "imem", "fb", "ltc", "mmu", "bar" };
		for (unsigned i = 0; i < sizeof(once) / sizeof(once[0]); i++)
			for (unsigned j = 0; j < info.units; j++)
				if (!strcmp(info.unit[j].name, once[i]) && !info.unit[j].oneinit_done)
					all = 0;
		snprintf(what, sizeof(what), "anv_device_init succeeds against the fake: fb (%llu MiB, RAM type %d = "
			 "GDDR5, from the synthetic M0203 table and the FBPA registers), ltc, mmu and bar one-time inits ran",
			 (unsigned long long)(info.vram_size >> 20), info.vram_type);
		t_result(info.vram_size == 4096ull << 20 && info.vram_type == 10 && all, what, NULL);

		disp_tests(dev, g);
		anv_device_info(dev, &info);
		print_units(&info);
		{
			int disp_once = 0;
			for (unsigned j = 0; j < info.units; j++)
				if (!strcmp(info.unit[j].name, "disp"))
					disp_once = info.unit[j].oneinit_done;
			t_result(info.units == sizeof(m1) / sizeof(m1[0]) && disp_once,
				 "the display engine's one-time init ran when the display client first used it", NULL);
		}
		gpu_tests(dev, g);
	} else {
		printf("#   anv_device_init returned %d; the log lines that tell why (repeats left out):\n", ret);
		for (int i = 0; i < nlines; i++) {
			int dup = 0;
			for (int j = 0; j < i; j++)
				dup |= !strcmp(lines[i], lines[j]);
			if (!dup)
				printf("#     %s\n", lines[i]);
		}
		snprintf(what, sizeof(what), "anv_device_init against the fake (returned %d)", ret);
		t_result(0, what, NULL);
	}

	ret = fake_gpu_raise_irq(g);
	snprintf(what, sizeof(what), "interrupt with nothing pending: nvkm says not ours (handler returned %d)", ret);
	t_result(ret == 0, what, NULL);
	t_result(anv_irq(dev) == 0, "anv_irq dispatches to the same handler", NULL);

	printf("# --- fini, destroy ---\n");
	anv_device_fini(dev, 0);
	anv_device_destroy(&dev);
	t_result(dev == NULL && !fake_gpu_irq_attached(g), "destroy frees the device and detaches the interrupt", NULL);
	snprintf(what, sizeof(what), "DMA memory given back (%llu bytes still held)",
		 (unsigned long long)(host_dma_bytes - dma_before));
	t_result(host_dma_bytes == dma_before, what, NULL);

	{
		FILE *f = fopen(trace_path, "w");
		if (f) {
			fprintf(f, "# BAR0 access log of the host test run against the fake GM204 (PMC_BOOT_0 %#010x) with "
				   "the synthetic VBIOS: create, init, an interrupt, fini, destroy\n"
				   "# index, R/W + width, offset, value; xN: the access repeated N times (a repeat of any of "
				   "the last four entries folds into it)\n", FAKE_BOOT0_GM204);
			fake_log_print(g, f, (size_t)-1);
			fclose(f);
		}
		printf("# --- BAR0 access log: %llu accesses, %zu lines; full log in %s; the first 120 lines: ---\n",
		       (unsigned long long)fake_log_accesses(g), fake_log_lines(g), trace_path);
		fake_log_print(g, stdout, 120);
	}
	host_log_set_hook(NULL);
	fake_gpu_free(g);
}
