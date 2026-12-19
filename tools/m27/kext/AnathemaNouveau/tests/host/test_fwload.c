/* SPDX-License-Identifier: MIT */
/*
 * The kext's firmware store (src/kext/firmware.c), host side: the same code the kext runs, on libc file calls against a
 * temporary directory laid out as the runtime path (ANV_FW_ROOT), with a pinned table of our own stand-in files
 * (fw_standin.c; the tests carry no NVIDIA bytes):
 *   - SHA-256 vectors; the generated pinned table (tools/firmware.list -> tools/gen-fwpins.sh);
 *   - every file present and correct, one missing, one with the wrong hash, one larger than pinned, bad permissions
 *     (group/other-writable file or directory, a link for a file or a directory, another owner), embedded beating
 *     the runtime path (whole, partly, a bad embedded copy), no firmware at all (ANV_NO_FIRMWARE, nothing installed);
 *     a set that failed is not read again;
 *   - with nvkm on the fake GM204, served through the store as the kext wires it: gr up with the full set; with one
 *     file missing or refused, or none at all, the device and the display come up, gr is not constructed, the class
 *     list has copy only, GRAPH_UNITS is unsupported and a GR channel is refused (AGPU_ENOSYS, kIOReturnUnsupported in
 *     the user client), with one line saying which file and where it belongs.
 */
#define _GNU_SOURCE
#include <stdio.h>
#include <string.h>
#include <stdlib.h>
#include <stdint.h>
#include <errno.h>
#include <fcntl.h>
#include <ftw.h>
#include <unistd.h>
#include <sys/stat.h>
#include "host.h"
#include "tests.h"
#include "anv.h"
#include "anv_gpu.h"
#include "anv_disp.h"
#include "fw_standin.h"
#include "firmware.h"

#define NF 15
static const char *const leaf[NF] = {
	"acr/bl.bin", "acr/ucode_load.bin", "acr/ucode_unload.bin",
	"gr/fecs_bl.bin", "gr/fecs_inst.bin", "gr/fecs_data.bin", "gr/fecs_sig.bin",
	"gr/gpccs_bl.bin", "gr/gpccs_inst.bin", "gr/gpccs_data.bin", "gr/gpccs_sig.bin",
	"gr/sw_nonctx.bin", "gr/sw_ctx.bin", "gr/sw_bundle_init.bin", "gr/sw_method_init.bin" };
static char names[NF][64];
static const void *bytes[NF];
static uint64_t sizes[NF];
static struct anv_fw_pin pins[NF + 1];
static struct anv_fw_file embedded[NF + 1];
static const struct anv_fw_file no_files[] = { { 0 } };
static char top[512], base[600];

/* ---- libc file calls, counted ---- */
static int n_stat, n_open, n_read;

static void describe(const struct stat *sb, struct anv_fw_stat *st)
{
	st->uid = sb->st_uid;
	st->mode = sb->st_mode & 07777;
	st->size = (uint64_t)sb->st_size;
	st->type = S_ISREG(sb->st_mode) ? ANV_FW_REG : S_ISDIR(sb->st_mode) ? ANV_FW_DIR : ANV_FW_OTHER;
}
static int px_stat(void *ctx, const char *path, struct anv_fw_stat *st)
{
	struct stat sb;
	(void)ctx;
	n_stat++;
	if (lstat(path, &sb))
		return errno;
	describe(&sb, st);
	return 0;
}
static int px_open(void *ctx, const char *path, void **file, struct anv_fw_stat *st)
{
	struct stat sb;
	int fd;
	(void)ctx;
	n_open++;
	if ((fd = open(path, O_RDONLY | O_NOFOLLOW | O_CLOEXEC)) < 0)
		return errno;
	if (fstat(fd, &sb)) {
		int e = errno;
		close(fd);
		return e;
	}
	describe(&sb, st);
	*file = (void *)(intptr_t)(fd + 1);
	return 0;
}
static int px_read(void *ctx, void *file, void *buf, uint64_t len, uint64_t *got)
{
	int fd = (int)(intptr_t)file - 1;
	(void)ctx;
	n_read++;
	*got = 0;
	while (*got < len) {
		ssize_t k = pread(fd, (char *)buf + *got, len - *got, (off_t)*got);
		if (k < 0)
			return errno;
		if (!k)
			break;
		*got += (uint64_t)k;
	}
	return 0;
}
static void px_close(void *ctx, void *file)
{
	(void)ctx;
	close((int)(intptr_t)file - 1);
}
static const struct anv_fw_ops px_ops = { px_stat, px_open, px_read, px_close, NULL };

/* ---- the log ---- */
static char lines[256][600];
static int nlines;
static void capture(const char *line)
{
	if (nlines < 256)
		snprintf(lines[nlines++], sizeof(lines[0]), "%s", line);
}
static int logged(const char *a, const char *b)
{
	for (int i = 0; i < nlines; i++)
		if (strstr(lines[i], a) && (!b || strstr(lines[i], b)))
			return 1;
	return 0;
}
static int count_logged(const char *a)
{
	int n = 0;
	for (int i = 0; i < nlines; i++)
		n += strstr(lines[i], a) != NULL;
	return n;
}

/* ---- the runtime path in a temporary directory ---- */
static int rm_one(const char *p, const struct stat *sb, int flag, struct FTW *f)
{
	(void)sb; (void)flag; (void)f;
	return remove(p);
}
static void rm_tree(const char *p)
{
	nftw(p, rm_one, 16, FTW_DEPTH | FTW_PHYS);
}
static void path_of(char *out, size_t n, int i)
{
	snprintf(out, n, "%s/firmware/%s", base, names[i]);
}
static void mkdir_p(const char *dir)
{
	char p[700];
	snprintf(p, sizeof(p), "%s", dir);
	for (char *s = p + strlen(top) + 1; *s; s++) {
		if (*s != '/')
			continue;
		*s = 0;
		mkdir(p, 0755);
		chmod(p, 0755);
		*s = '/';
	}
	mkdir(p, 0755);
	chmod(p, 0755);
}
static void write_file(const char *path, const void *data, uint64_t size, mode_t mode)
{
	FILE *f;
	unlink(path);
	if (!(f = fopen(path, "wb")) || fwrite(data, 1, size, f) != size) {
		fprintf(stderr, "fwload: cannot write %s\n", path);
		abort();
	}
	fclose(f);
	chmod(path, mode);
}
/* the installer's layout: every file, root's (here: ours), 0644 in 0755 directories */
static void install(void)
{
	char p[700];
	rm_tree(base);
	for (int i = 0; i < NF; i++) {
		path_of(p, sizeof(p), i);
		*strrchr(p, '/') = 0;
		mkdir_p(p);
		path_of(p, sizeof(p), i);
		write_file(p, bytes[i], sizes[i], 0644);
	}
}

static int idx(const char *l)
{
	for (int i = 0; i < NF; i++)
		if (!strcmp(leaf[i], l))
			return i;
	abort();
}

/* a fresh store, its gm204 set loaded; counters and log from here */
static int load(struct anv_fw_store *s, const struct anv_fw_file *emb, const struct anv_fw_ops *ops, uint32_t owner)
{
	int r;
	anv_fw_store_init(s, pins, emb, ops, base, owner);
	n_stat = n_open = n_read = 0;
	nlines = 0;
	host_log_set_hook(capture);
	host_log_quiet(1);
	r = anv_fw_load_chip(s, "gm204");
	host_log_quiet(0);
	host_log_set_hook(NULL);
	return r;
}

/* every name served, with the stand-in's bytes (from where: 1 the stand-in's own memory, i.e. embedded) */
static int all_served(struct anv_fw_store *s, int *same_memory)
{
	int ok = 1;
	*same_memory = 0;
	for (int i = 0; i < NF; i++) {
		uint64_t n = 0;
		const void *d = anv_fw_get(s, names[i], &n);
		ok &= d && n == sizes[i] && !memcmp(d, bytes[i], n);
		*same_memory += d == bytes[i];
	}
	return ok;
}
static int none_served(struct anv_fw_store *s)
{
	int none = 1;
	for (int i = 0; i < NF; i++) {
		uint64_t n = 1;
		none &= !anv_fw_get(s, names[i], &n) && !n;
	}
	return none;
}

static void sha_and_table(void)
{
	static const uint8_t abc_sha[32] = { 0xba,0x78,0x16,0xbf,0x8f,0x01,0xcf,0xea,0x41,0x41,0x40,0xde,0x5d,0xae,0x22,0x23,
					     0xb0,0x03,0x61,0xa3,0x96,0x17,0x7a,0x9c,0xb4,0x10,0xff,0x61,0xf2,0x00,0x15,0xad };
	uint8_t sum[32], big[1000];
	int vec, two, n = 0, per[3] = { 0 }, shape = 1;
	char what[300];

	anv_fw_sha256((const uint8_t *)"abc", 3, sum);
	vec = !memcmp(sum, abc_sha, 32);
	/* a two-block message (the padding spills into a second block) */
	memset(big, 'a', sizeof(big));
	anv_fw_sha256(big, 56, sum);
	two = sum[0] == 0xb3 && sum[1] == 0x54;
	for (; anv_fw_pins[n].name; n++) {
		const struct anv_fw_pin *p = &anv_fw_pins[n];
		int zero = 1;
		for (int k = 0; k < 32; k++)
			zero &= !p->sha256[k];
		shape &= !strncmp(p->name, "nvidia/gm20", 11) && p->size && !zero;
		per[0] += !strncmp(p->name, "nvidia/gm200/", 13);
		per[1] += !strncmp(p->name, "nvidia/gm204/", 13);
		per[2] += !strncmp(p->name, "nvidia/gm206/", 13);
	}
	snprintf(what, sizeof(what), "SHA-256 (FIPS 180-2 \"abc\", a two-block message); the pinned table generated from "
		 "tools/firmware.list: %d names (%d GM200, %d GM204, %d GM206), all nvidia/, sizes and hashes set, no "
		 "licence entry; source \"%s\"", n, per[0], per[1], per[2], anv_fw_source);
	t_result(vec && two && n == 45 && per[0] == 15 && per[1] == 15 && per[2] == 15 && shape &&
		 !anv_fw_pin_find(anv_fw_pins, "LICENCE.nvidia") && anv_fw_pin_find(anv_fw_pins, "nvidia/gm204/gr/fecs_inst.bin") &&
		 !strncmp(anv_fw_source, "linux-firmware c46910a4cbd8332ac45205424c5383dfbcb99ac5", 55), what, NULL);
}

static void store_tests(void)
{
	struct anv_fw_store s;
	char p[700], q[700], what[600];
	int r, same, st0, op0;
	uid_t me = getuid();

	/* all there */
	install();
	r = load(&s, no_files, &px_ops, me);
	snprintf(what, sizeof(what), "runtime path, every file present and correct: the GM204 set is loaded (%d), all 15 "
		 "served with their bytes, read into kernel memory (not the caller's); \"%.90s\"", r, s.status);
	t_result(r == ANV_FW_LOADED && all_served(&s, &same) && !same && n_read == NF &&
		 strstr(s.status, "15 files (0 embedded, 15 from"), what, NULL);
	anv_fw_store_free(&s);

	/* one missing */
	install();
	path_of(p, sizeof(p), idx("gr/fecs_inst.bin"));
	unlink(p);
	r = load(&s, no_files, &px_ops, me);
	st0 = n_stat; op0 = n_open;
	{
		int none = none_served(&s), again = anv_fw_load_chip(&s, "gm204");
		none &= none_served(&s);
		snprintf(what, sizeof(what), "one file missing (gr/fecs_inst.bin): the set is absent (%d), no file of it is "
			 "served (also those present), one line names the file and where it belongs and says the installer "
			 "puts it there; asked again, nothing is looked up or read again (%d lookups, %d opens after)", r,
			 n_stat - st0, n_open - op0);
		t_result(r == ANV_FW_ABSENT && again == ANV_FW_ABSENT && none && n_stat == st0 && n_open == op0 &&
			 count_logged("no 3D or compute on this GM204") == 1 &&
			 logged("nvidia/gm204/gr/fecs_inst.bin is missing", "the Anathema installer puts it there") &&
			 logged("belongs in", "/firmware/nvidia/gm204/") && strstr(s.status, "absent: "), what, NULL);
	}
	anv_fw_store_free(&s);

	/* wrong hash, right size */
	install();
	{
		int i = idx("gr/gpccs_data.bin");
		uint8_t *bad = malloc(sizes[i]), got[32];
		char a[65], b[65];
		memcpy(bad, bytes[i], sizes[i]);
		bad[7] ^= 1;
		path_of(p, sizeof(p), i);
		write_file(p, bad, sizes[i], 0644);
		anv_fw_sha256(bad, sizes[i], got);
		for (int k = 0; k < 32; k++) {
			sprintf(a + 2 * k, "%02x", got[k]);
			sprintf(b + 2 * k, "%02x", pins[i].sha256[k]);
		}
		free(bad);
		r = load(&s, no_files, &px_ops, me);
		snprintf(what, sizeof(what), "one file with the wrong SHA-256 (gr/gpccs_data.bin, one bit): refused, logged "
			 "with its path and both hashes, the set absent (%d)", r);
		t_result(r == ANV_FW_ABSENT && none_served(&s) && logged(p, a) && logged(a, b) &&
			 logged("does not match the pinned", NULL) && logged("no 3D or compute", "wrong SHA-256"), what, NULL);
	}
	anv_fw_store_free(&s);

	/* larger than pinned: not read at all */
	install();
	{
		int i = idx("gr/sw_ctx.bin");
		uint8_t *big = calloc(1, sizes[i] + 4096);
		memcpy(big, bytes[i], sizes[i]);
		path_of(p, sizeof(p), i);
		write_file(p, big, sizes[i] + 4096, 0644);
		free(big);
		r = load(&s, no_files, &px_ops, me);
		snprintf(what, sizeof(what), "a file larger than its pinned size (gr/sw_ctx.bin + 4 KiB): refused before "
			 "reading (%d reads, the %d files before it), the set absent (%d)", n_read, i, r);
		t_result(r == ANV_FW_ABSENT && n_read == i && none_served(&s) && logged("larger than the pinned", "not read"),
			 what, NULL);
	}
	anv_fw_store_free(&s);

	/* permissions */
	{
		static const struct { const char *what; const char *expect; } kind[] = {
			{ "a group-writable file (gr/fecs_sig.bin 0664)", "writable by group or others (mode 664)" },
			{ "an other-writable directory (nvidia/gm204/gr 0757)", "writable by group or others (mode 757)" },
			{ "a group-writable base directory (anathema-nouveau 0775)", "writable by group or others (mode 775)" },
			{ "a symbolic link for a file (gr/fecs_bl.bin -> a correct copy elsewhere)", "a link?" },
			{ "a symbolic link for a directory (nvidia/gm204/acr -> a correct copy elsewhere)", "is not a directory" },
			{ "files and directories of another owner (the store wants uid+1)", "not root" },
		};
		for (unsigned k = 0; k < sizeof(kind) / sizeof(kind[0]); k++) {
			uint32_t owner = me;
			install();
			switch (k) {
			case 0: path_of(p, sizeof(p), idx("gr/fecs_sig.bin")); chmod(p, 0664); break;
			case 1: snprintf(p, sizeof(p), "%s/firmware/nvidia/gm204/gr", base); chmod(p, 0757); break;
			case 2: chmod(base, 0775); break;
			case 3:
				path_of(p, sizeof(p), idx("gr/fecs_bl.bin"));
				snprintf(q, sizeof(q), "%s/elsewhere.bin", top);
				write_file(q, bytes[idx("gr/fecs_bl.bin")], sizes[idx("gr/fecs_bl.bin")], 0644);
				unlink(p);
				if (symlink(q, p)) abort();
				break;
			case 4:
				snprintf(p, sizeof(p), "%s/firmware/nvidia/gm204/acr", base);
				snprintf(q, sizeof(q), "%s/acr-elsewhere", top);
				rm_tree(q);
				if (rename(p, q) || symlink(q, p)) abort();
				break;
			case 5: owner = me + 1; break;
			}
			r = load(&s, no_files, &px_ops, owner);
			snprintf(what, sizeof(what), "%s: refused, the set absent (%d); \"%.120s\"", kind[k].what, r, s.status);
			t_result(r == ANV_FW_ABSENT && none_served(&s) && logged("no 3D or compute", kind[k].expect), what, NULL);
			anv_fw_store_free(&s);
			chmod(base, 0755);
		}
		snprintf(q, sizeof(q), "%s/elsewhere.bin", top);
		unlink(q);
		snprintf(q, sizeof(q), "%s/acr-elsewhere", top);
		rm_tree(q);
	}

	/* embedded beats the runtime path: whole, partly, and a bad embedded copy */
	install();
	path_of(p, sizeof(p), idx("gr/fecs_data.bin"));
	write_file(p, "corrupt", 7, 0644);
	r = load(&s, embedded, &px_ops, me);
	snprintf(what, sizeof(what), "embedded beats the runtime path: with every file embedded the set is served from the "
		 "kext's own bytes (%d of 15) and the runtime path (one file corrupt there) is not opened (%d opens)",
		 s.chip[0].embedded, n_open);
	t_result(r == ANV_FW_LOADED && all_served(&s, &same) && same == NF && n_open == 0, what, NULL);
	anv_fw_store_free(&s);
	{
		struct anv_fw_file part[NF + 1];
		static uint8_t wrong[4096];
		install();
		memset(part, 0, sizeof(part));
		memcpy(part, embedded, 5 * sizeof(part[0]));
		r = load(&s, part, &px_ops, me);
		snprintf(what, sizeof(what), "five files embedded, the rest from the runtime path: loaded (%d), %u embedded, "
			 "%u read", r, s.chip[0].embedded, s.chip[0].runtime);
		t_result(r == ANV_FW_LOADED && all_served(&s, &same) && same == 5 && s.chip[0].embedded == 5 &&
			 s.chip[0].runtime == 10, what, NULL);
		anv_fw_store_free(&s);

		memcpy(part, embedded, sizeof(embedded));
		part[idx("gr/gpccs_inst.bin")].data = wrong;
		r = load(&s, part, &px_ops, me);
		snprintf(what, sizeof(what), "an embedded copy that does not check (gr/gpccs_inst.bin) is refused and that file "
			 "comes from the runtime path instead: loaded (%d), %u embedded, %u read", r, s.chip[0].embedded,
			 s.chip[0].runtime);
		t_result(r == ANV_FW_LOADED && all_served(&s, &same) && same == NF - 1 && s.chip[0].runtime == 1 &&
			 logged("gr/gpccs_inst.bin in the kext", "trying the runtime path"), what, NULL);
		anv_fw_store_free(&s);
	}

	/* no firmware at all: an ANV_NO_FIRMWARE kext (nothing embedded), nothing installed */
	rm_tree(base);
	r = load(&s, no_files, &px_ops, me);
	snprintf(what, sizeof(what), "ANV_NO_FIRMWARE (nothing embedded) and nothing installed: absent (%d), one line: "
		 "\"%.160s\"", r, nlines ? strstr(lines[0], "no 3D") ? strstr(lines[0], "no 3D") : lines[0] : "-");
	snprintf(q, sizeof(q), "%s is not there", base);
	t_result(r == ANV_FW_ABSENT && none_served(&s) && count_logged("no 3D or compute") == 1 && logged(q, NULL), what,
		 NULL);
	anv_fw_store_free(&s);
	r = load(&s, no_files, NULL, me);
	t_result(r == ANV_FW_ABSENT && none_served(&s) && logged("reads no runtime path", NULL),
		 "no embedded files and no runtime path: absent, and said so", NULL);
	anv_fw_store_free(&s);
}

/* ---- with nvkm on the fake GM204, served through the store ---- */
static struct anv_fw_store *serving;
static const void *provide(const char *name, uint64_t *size)
{
	if (!anv_fw_pin_find(serving->pins, name))
		return host_firmware_lookup(name, size);	/* the synthetic VBIOS (NvBios=) */
	return anv_fw_get(serving, name, size);
}

struct run {
	struct fake_gpu *g;
	struct anv_device *dev;
	anv_gpu_conn *c;
	int create, init, open, units_ret, heads_ret, chan_gr, chan_ce, has_gr;
	uint32_t heads, cls[8], ncls;
	uint64_t units, features;
};

static void bring_up(struct run *r, struct anv_fw_store *s)
{
	struct anv_pci_desc d;
	struct anv_info info;
	memset(r, 0, sizeof(*r));
	memset(&d, 0, sizeof(d));
	r->g = fake_gpu_new(FAKE_BOOT0_GM204);
	d.pci = fake_gpu_pci(r->g);
	d.bus = 1;
	d.bar[0].phys = FAKE_BAR0_PHYS;
	d.bar[0].size = FAKE_BAR0_SIZE;
	d.bar[1].phys = FAKE_BAR1_PHYS;
	d.bar[1].size = FAKE_BAR1_SIZE;
	d.bar[1].is64 = d.bar[1].prefetch = 1;
	d.bar[3].phys = FAKE_BAR3_PHYS;
	d.bar[3].size = FAKE_BAR3_SIZE;
	d.bar[3].is64 = d.bar[3].prefetch = 1;
	d.msi = 1;
	d.cfg = "NvBios=anv-synthetic-vbios.rom";
	serving = s;
	host_firmware_set_provider(provide);
	nlines = 0;
	n_stat = n_open = n_read = 0;
	host_log_set_hook(capture);
	host_log_quiet(1);
	r->init = r->open = r->units_ret = r->heads_ret = r->chan_gr = r->chan_ce = -1;
	if (!(r->create = anv_device_create(&d, &r->dev)))
		r->init = anv_device_init(r->dev);
	if (!r->init) {
		anv_device_info(r->dev, &info);
		for (unsigned i = 0; i < info.units; i++)
			r->has_gr |= !strcmp(info.unit[i].name, "gr");
		r->heads_ret = anv_disp_heads(r->dev, &r->heads);
		r->open = anv_gpu_open(r->dev, &r->c);
	}
	if (!r->open) {
		static const uint32_t gr_cls[1] = { 0xb197 }, ce_cls[1] = { 0xb0b5 }, sub[1] = { 0 };
		anv_gpu_chan *ch = NULL;
		r->units_ret = anv_gpu_getparam(r->c, AGPU_PARAM_GRAPH_UNITS, &r->units);
		anv_gpu_class_list(r->c, AGPU_ENGINE_COPY | AGPU_ENGINE_3D | AGPU_ENGINE_COMPUTE, r->cls, 8, &r->ncls);
		r->features = anv_gpu_features(r->dev);
		if (!anv_gpu_vm_init(r->c, 1ull << 39, 1ull << 39)) {
			r->chan_gr = anv_gpu_chan_alloc(r->c, AGPU_ENGINE_RUNLIST_GR, gr_cls, sub, 1, &ch);
			if (ch)
				anv_gpu_chan_free(r->c, ch);
			ch = NULL;
			r->chan_ce = anv_gpu_chan_alloc(r->c, AGPU_ENGINE_RUNLIST_CE, ce_cls, sub, 1, &ch);
			if (ch)
				anv_gpu_chan_free(r->c, ch);
		}
	}
	host_log_quiet(0);
	host_log_set_hook(NULL);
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
	fake_gpu_free(r->g);
	host_firmware_set_provider(NULL);
}

static int has_class(const struct run *r, uint32_t cls)
{
	for (uint32_t i = 0; i < r->ncls; i++)
		if (r->cls[i] == cls)
			return 1;
	return 0;
}

static void degraded(const char *how, struct anv_fw_store *s, const char *expect)
{
	struct run r;
	char what[700];
	bring_up(&r, s);
	snprintf(what, sizeof(what), "nvkm, %s: create %d, init %d, display heads %d (%u), GPU connection %d; no gr "
		 "unit, classes {%#x} (%u), GRAPH_UNITS %d, GR channel %d (AGPU_ENOSYS: kIOReturnUnsupported), copy channel "
		 "%d; one line names the file: %s; the store was read once (%d opens)", how, r.create, r.init, r.heads_ret,
		 r.heads, r.open, r.ncls ? r.cls[0] : 0, r.ncls, r.units_ret, r.chan_gr, r.chan_ce,
		 logged("no 3D or compute", expect) ? "yes" : "no", n_open);
	t_result(!r.create && !r.init && !r.heads_ret && r.heads > 0 && !r.open && !r.has_gr && r.ncls == 1 &&
		 r.cls[0] == 0xb0b5 && r.units_ret == AGPU_ENOSYS && r.chan_gr == AGPU_ENOSYS && r.chan_ce == AGPU_OK &&
		 (r.features & AGPU_FEATURE_COPY_QUEUE) && !(r.features & AGPU_FEATURE_ZCULL) &&
		 count_logged("no 3D or compute on this GM204") == 1 && logged("no 3D or compute", expect), what, NULL);
	take_down(&r);
}

static void nvkm_tests(void)
{
	struct anv_fw_store s;
	struct run r;
	char what[600];
	uid_t me = getuid();

	install();
	anv_fw_store_init(&s, pins, no_files, &px_ops, base, me);
	bring_up(&r, &s);
	snprintf(what, sizeof(what), "nvkm with the full set from the runtime path: create %d, init %d, display heads %d "
		 "(%u), GPU connection %d; gr up (GRAPH_UNITS %d, %#llx), MAXWELL_B and MAXWELL_COMPUTE_B offered (%u "
		 "classes), a GR channel %d; \"%.80s\"", r.create, r.init, r.heads_ret, r.heads, r.open, r.units_ret,
		 (unsigned long long)r.units, r.ncls, r.chan_gr, s.status);
	t_result(!r.create && !r.init && !r.heads_ret && r.heads > 0 && !r.open && r.has_gr && !r.units_ret &&
		 has_class(&r, 0xb197) && has_class(&r, 0xb1c0) && r.chan_gr == AGPU_OK && s.chip[0].runtime == NF, what,
		 NULL);
	take_down(&r);
	anv_fw_store_free(&s);

	install();
	{
		char p[700];
		path_of(p, sizeof(p), idx("acr/ucode_load.bin"));
		unlink(p);
	}
	anv_fw_store_init(&s, pins, no_files, &px_ops, base, me);
	degraded("acr/ucode_load.bin missing", &s, "acr/ucode_load.bin is missing");
	anv_fw_store_free(&s);

	install();
	{
		char p[700];
		int i = idx("gr/fecs_sig.bin");
		uint8_t sig[76];
		memcpy(sig, bytes[i], sizeof(sig));
		sig[70] ^= 0x80;
		path_of(p, sizeof(p), i);
		write_file(p, sig, sizeof(sig), 0644);
	}
	anv_fw_store_init(&s, pins, no_files, &px_ops, base, me);
	degraded("gr/fecs_sig.bin with the wrong SHA-256", &s, "wrong SHA-256");
	anv_fw_store_free(&s);

	rm_tree(base);
	anv_fw_store_init(&s, pins, no_files, &px_ops, base, me);
	degraded("no firmware at all (ANV_NO_FIRMWARE, nothing installed)", &s, "is not there");
	anv_fw_store_free(&s);
}

/* ANV_FW_INSTALLED=<root>/private/var/db/anathema-nouveau: a tree tools/install-firmware.sh wrote (with --no-chown,
 * so owned by this user): the real pinned table must load every chip's set from it, as the kext would */
static void installed_tree(void)
{
	const char *at = getenv("ANV_FW_INSTALLED");
	static const char *const chips[3] = { "gm200", "gm204", "gm206" };
	struct anv_fw_store s;
	char what[400];
	int good = 1;
	unsigned files = 0;
	if (!at) {
		t_result(1, "the installer's tree against the kext's pinned table", "SKIP set ANV_FW_INSTALLED to a tree "
			 "tools/install-firmware.sh --no-chown wrote");
		return;
	}
	anv_fw_store_init(&s, anv_fw_pins, no_files, &px_ops, at, getuid());
	host_log_quiet(1);
	for (int k = 0; k < 3; k++) {
		good &= anv_fw_load_chip(&s, chips[k]) == ANV_FW_LOADED;
		files += s.chip[k].runtime;
	}
	host_log_quiet(0);
	snprintf(what, sizeof(what), "the installer's tree (tools/install-firmware.sh) against the kext's pinned table: "
		 "GM200, GM204 and GM206 sets loaded, %u files read and SHA-256 checked; \"%.60s\"", files, s.status);
	t_result(good && files == 45, what, NULL);
	anv_fw_store_free(&s);
}

void fwload_tests(void)
{
	char tmpl[] = "fwload.XXXXXX";
	printf("# --- the kext's firmware store: pinned table, runtime path, embedded files, degrade ---\n");
	if (!mkdtemp(tmpl) || !realpath(tmpl, top)) {
		t_result(0, "fwload: no temporary directory", NULL);
		return;
	}
	snprintf(base, sizeof(base), "%s/anathema-nouveau", top);
	fw_standin_register("gm204");
	for (int i = 0; i < NF; i++) {
		snprintf(names[i], sizeof(names[i]), "nvidia/gm204/%s", leaf[i]);
		bytes[i] = host_firmware_lookup(names[i], &sizes[i]);
		if (!bytes[i])
			abort();
		pins[i].name = names[i];
		pins[i].size = (uint32_t)sizes[i];
		anv_fw_sha256(bytes[i], sizes[i], pins[i].sha256);
		embedded[i].name = names[i];
		embedded[i].data = bytes[i];
		embedded[i].size = (uint32_t)sizes[i];
	}
	fw_standin_unregister("gm204");	/* from here only the store serves them */

	sha_and_table();
	store_tests();
	nvkm_tests();
	installed_tree();

	rm_tree(top);
	fw_standin_register("gm204");
}
