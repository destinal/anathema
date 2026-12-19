/* SPDX-License-Identifier: MIT */
/*
 * The display half of the kext interface (glue/anv_disp.h) against the fake GM204, after anv_device_init:
 *   - heads and outputs from the synthetic VBIOS's DCB (one DP, one HDMI connector);
 *   - hot-plug detect and the hot-plug callback (fake HPD GPIO lines and their interrupt);
 *   - EDID over DP AUX (I2C-over-AUX) and over the HDMI connector's bit-banged DDC bus, read from a fake sink
 *     holding a synthetic 1920x1080 EDID (our own bytes, built here to the VESA EDID 1.4 structure);
 *   - mode validation, a VRAM scan-out surface with its BAR1 mapping;
 *   - a 1920x1080@60 mode set on the DP output: the output is acquired and its link trained through nvkm (the
 *     fake sink's DPCD shows the link configuration nvkm wrote), and the core and base channel method streams
 *     (decoded by the fake from the push buffers) carry the expected methods, checked field by field with the
 *     class headers' definitions; a flip and its completion; vblank delivery; turning the head off;
 *   - the hardware cursor (image in VRAM and its core methods, position through the cursor PIO channel, visibility)
 *     and the output LUT (identity by default, an IOFramebuffer table resampled to 1025 entries, re-sent with every
 *     mode set), checked against the method streams and the LUT/cursor memory;
 *   - failure paths: link training that fails, and a core channel that never completes an update, both leave
 *     the head off and the output released.
 * The fake cannot run a display engine: nothing here shows that a picture would appear on a real card.
 */
#include <stdio.h>
#include <string.h>
#include <stdlib.h>
#include <unistd.h>
#include "anv.h"
#include "anv_disp.h"
#include "host.h"
#include "tests.h"
#include <nvhw/drf.h>
#include <nvhw/class/cl507a.h>
#include <nvhw/class/cl507c.h>
#include <nvhw/class/cl507d.h>
#include <nvhw/class/cl907c.h>
#include <nvhw/class/cl907d.h>
#include <nvhw/class/cl917d.h>

/* ---- a synthetic EDID: a 1920x1080 60 Hz panel ("ANV", our own vendor id) ---- */
static void edid_dtd_1080p(uint8_t *d)
{
	/* 148.5 MHz; 1920 + 88 + 44 + 148 = 2200; 1080 + 4 + 5 + 36 = 1125; 531 x 298 mm; +h +v sync */
	static const uint8_t dtd[18] = { 0x02, 0x3a, 0x80, 0x18, 0x71, 0x38, 0x2d, 0x40, 0x58, 0x2c,
					 0x45, 0x00, 0x13, 0x2a, 0x21, 0x00, 0x00, 0x1e };
	memcpy(d, dtd, 18);
}

static void edid_text(uint8_t *d, uint8_t tag, const char *s)
{
	size_t n = strlen(s);
	memset(d, 0, 18);
	d[3] = tag;
	memset(d + 5, ' ', 13);
	memcpy(d + 5, s, n > 13 ? 13 : n);
	if (n < 13)
		d[5 + n] = '\n';
}

static void edid_checksum(uint8_t *b)
{
	uint8_t sum = 0;
	for (int i = 0; i < 127; i++)
		sum += b[i];
	b[127] = (uint8_t)-sum;
}

/* blocks: 1, or 2 with an (empty) CEA-861 extension; dp: video input DisplayPort, else HDMI-a */
static unsigned edid_synth(uint8_t *e, int blocks, int dp, const char *name)
{
	static const uint8_t header[8] = { 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00 };
	uint16_t vendor = (('A' - '@') << 10) | (('N' - '@') << 5) | ('V' - '@');
	uint8_t *b = e;

	memset(e, 0, 128 * blocks);
	memcpy(b, header, 8);
	b[8] = vendor >> 8;
	b[9] = vendor & 0xff;
	b[10] = 0x70; b[11] = 0x09;		/* product 0x0970 */
	b[12] = 1;				/* serial */
	b[16] = 1; b[17] = 2026 - 1990;		/* week 1, 2026 */
	b[18] = 1; b[19] = 4;			/* EDID 1.4 */
	b[20] = dp ? 0xa5 : 0xa2;		/* digital, 8 bits per colour, DisplayPort / HDMI-a */
	b[21] = 53; b[22] = 30;			/* cm */
	b[23] = 120;				/* gamma 2.2 */
	b[24] = 0x06;				/* RGB 4:4:4, preferred timing is native, continuous */
	/* chromaticity: sRGB-like primaries, white D65 (10-bit fractions) */
	b[25] = 0xee; b[26] = 0x91; b[27] = 0xa3; b[28] = 0x54; b[29] = 0x4c;
	b[30] = 0x99; b[31] = 0x26; b[32] = 0x0f; b[33] = 0x50; b[34] = 0x54;
	for (int i = 38; i < 54; i++)
		b[i] = 0x01;			/* standard timings unused */
	edid_dtd_1080p(b + 54);
	edid_text(b + 72, 0xfc, name);		/* monitor name */
	memset(b + 90, 0, 18);			/* range limits: 50-75 Hz, 30-83 kHz, 170 MHz */
	b[93] = 0xfd; b[95] = 50; b[96] = 75; b[97] = 30; b[98] = 83; b[99] = 17;
	b[100] = 0x00; b[101] = 0x0a; memset(b + 102, ' ', 6);
	edid_text(b + 108, 0x10, "");		/* dummy */
	b[108 + 5] = 0;
	b[126] = blocks - 1;
	edid_checksum(b);
	if (blocks > 1) {
		uint8_t *x = e + 128;
		x[0] = 0x02;			/* CEA-861 extension */
		x[1] = 0x03;
		x[2] = 4;			/* no data blocks, no DTDs */
		x[3] = 0x00;
		edid_checksum(x);
	}
	return 128 * blocks;
}

/* a DP 1.2 sink: 4 lanes at up to 5.4 Gb/s, enhanced framing, downspread */
static const uint8_t dpcd_sink[15] = { 0x12, 0x14, 0x84, 0x01, 0x01, 0x00, 0x01 };

static const struct anv_mode mode_1080p = {
	.pclk_khz = 148500,
	.h_active = 1920, .h_sync_start = 2008, .h_sync_end = 2052, .h_total = 2200,
	.v_active = 1080, .v_sync_start = 1084, .v_sync_end = 1089, .v_total = 1125,
	.h_sync_pos = 1, .v_sync_pos = 1,
};

/* ---- callbacks ---- */
static volatile int vblanks, vblank_head = -1, hotplugs, hotplug_output = -1;
static void on_vblank(void *arg, uint32_t head, uint64_t t) { (void)arg; (void)t; vblank_head = head; vblanks++; }
static void on_hotplug(void *arg, uint32_t output) { (void)arg; hotplug_output = output; hotplugs++; }

/* ---- the method log ---- */
/* the value of the last mthd at or after from; -1 if absent */
static long long mval(int chid, size_t from, uint32_t mthd)
{
	size_t n;
	const struct fake_disp_mthd *l = fake_disp_methods(chid, &n);
	long long v = -1;
	for (size_t i = from; i < n; i++)
		if (l[i].mthd == mthd)
			v = l[i].data;
	return v;
}

static size_t mcount(int chid) { size_t n; fake_disp_methods(chid, &n); return n; }

static const char *core_name(uint32_t m, char *buf)
{
	static const struct { uint32_t m; const char *n; } names[] = {
		{ 0x080, "UPDATE" }, { 0x084, "SET_NOTIFIER_CONTROL" }, { 0x088, "SET_CONTEXT_DMA_NOTIFIER" },
		{ 0x404, "HEAD_SET_CONTROL_OUTPUT_RESOURCE" }, { 0x408, "HEAD_SET_CONTROL" },
		{ 0x414, "HEAD_SET_RASTER_SIZE" }, { 0x418, "HEAD_SET_RASTER_SYNC_END" },
		{ 0x41c, "HEAD_SET_RASTER_BLANK_END" }, { 0x420, "HEAD_SET_RASTER_BLANK_START" },
		{ 0x424, "HEAD_SET_RASTER_VERT_BLANK2" }, { 0x448, "HEAD_SET_OUTPUT_LUT_LO" },
		{ 0x450, "HEAD_SET_PIXEL_CLOCK_FREQUENCY" }, { 0x454, "HEAD_SET_PIXEL_CLOCK_CONFIGURATION" },
		{ 0x458, "HEAD_SET_PIXEL_CLOCK_FREQUENCY_MAX" }, { 0x460, "HEAD_SET_OFFSET" },
		{ 0x468, "HEAD_SET_SIZE" }, { 0x46c, "HEAD_SET_STORAGE" }, { 0x470, "HEAD_SET_PARAMS" },
		{ 0x474, "HEAD_SET_CONTEXT_DMAS_ISO" }, { 0x480, "HEAD_SET_CONTROL_CURSOR" },
		{ 0x4a0, "HEAD_SET_DITHER_CONTROL (917d)" }, { 0x44c, "HEAD_SET_OUTPUT_LUT_HI" },
		{ 0x45c, "HEAD_SET_CONTEXT_DMA_LUT" }, { 0x484, "HEAD_SET_OFFSET_CURSOR" },
		{ 0x48c, "HEAD_SET_CONTEXT_DMA_CURSOR" }, { 0x4b0, "HEAD_SET_VIEWPORT_POINT_IN" },
		{ 0x4b8, "HEAD_SET_VIEWPORT_SIZE_IN" }, { 0x4c0, "HEAD_SET_VIEWPORT_SIZE_OUT" },
		{ 0x4c4, "HEAD_SET_VIEWPORT_SIZE_OUT_MIN" }, { 0x4c8, "HEAD_SET_VIEWPORT_SIZE_OUT_MAX" },
		{ 0x4d0, "HEAD_SET_BASE_CHANNEL_USAGE_BOUNDS" }, { 0x4d4, "HEAD_SET_OVERLAY_USAGE_BOUNDS" },
	};
	if (m >= 0x200 && m < 0x300) {
		sprintf(buf, "SOR_SET_CONTROL(%u)", (m - 0x200) / 0x20);
		return buf;
	}
	for (size_t i = 0; i < sizeof(names) / sizeof(names[0]); i++) {
		uint32_t hm = m >= 0x400 ? 0x400 + (m - 0x400) % 0x300 : m;
		if (names[i].m == hm) {
			if (m >= 0x400)
				sprintf(buf, "%s(%u)", names[i].n, (m - 0x400) / 0x300);
			else
				sprintf(buf, "%s", names[i].n);
			return buf;
		}
	}
	sprintf(buf, "0x%03x", m);
	return buf;
}

static void print_stream(int chid, size_t from, const char *what)
{
	size_t n;
	const struct fake_disp_mthd *l = fake_disp_methods(chid, &n);
	char buf[64];
	printf("#   %s (%zu methods):\n", what, n - from);
	for (size_t i = from; i < n; i++)
		printf("#     %-44s %08x\n", chid == 0 ? core_name(l[i].mthd, buf) : (sprintf(buf, "0x%03x", l[i].mthd), buf),
		       l[i].data);
}

/* entry i of a live output LUT (CPU view through BAR1): { R, G, B, 0 } 16-bit */
static void lut_at(const void *lut, int i, uint16_t *r, uint16_t *g, uint16_t *b, uint16_t *z)
{
	const volatile uint16_t *e = (const volatile uint16_t *)lut + i * 4;
	*r = e[0]; *g = e[1]; *b = e[2]; *z = e[3];
}

/* the EVO 1025-entry unity-range value of a 16-bit level (black 0x6000, white 0x9ff8) */
static uint16_t evo(uint32_t v16) { return (uint16_t)(((v16 >> 2) & ~7u) + 0x6000); }

static void cursor_lut_tests(struct anv_device *dev, const struct anv_surface *s0)
{
	char what[512];
	struct anv_disp_head_debug dbg;
	size_t c0, k0;
	int ret, ok;

	printf("# --- display: output LUT and hardware cursor (head 0 lit) ---\n");
	/* the mode set just sent the identity LUT */
	anv_disp_debug_head(dev, 0, &dbg);
	{
		uint16_t r, g, b, z, r1, g1, b1, z1, rm, gm, bm, zm, re, ge, be, ze;
		c0 = 0;
		lut_at(dbg.lut, 0, &r, &g, &b, &z);
		lut_at(dbg.lut, 512, &rm, &gm, &bm, &zm);
		lut_at(dbg.lut, 1023, &r1, &g1, &b1, &z1);
		lut_at(dbg.lut, 1024, &re, &ge, &be, &ze);
		ok = dbg.lut && r == 0x6000 && g == 0x6000 && b == 0x6000 && !z && r1 == evo(0xffff) && g1 == r1 &&
		     b1 == r1 && !z1 && re == r1 && rm == evo((512 * 65535 + 511) / 1023) && !(rm & 7) && !(dbg.lut_vram & 0xff);
		snprintf(what, sizeof(what), "identity output LUT by default: 1025 entries {R,G,B,0}, black 0x%04x, entry 512 "
			 "0x%04x, white 0x%04x (low 3 bits clear), entry 1024 = 1023; at VRAM %#llx (256-byte aligned)", r, rm, r1,
			 (unsigned long long)dbg.lut_vram);
		t_result(ok, what, NULL);
	}
	{
		/* the mode set's core methods for it: find them in the whole log of this mode set */
		size_t n;
		const struct fake_disp_mthd *l = fake_disp_methods(0, &n);
		long long lo = -1, hi = -1, ctx = -1, ub = -1;
		for (size_t i = 0; i < n; i++) {
			if (l[i].mthd == NV907D_HEAD_SET_OUTPUT_LUT_LO(0)) lo = l[i].data;
			if (l[i].mthd == NV907D_HEAD_SET_OUTPUT_LUT_HI(0)) hi = l[i].data;
			if (l[i].mthd == NV907D_HEAD_SET_CONTEXT_DMA_LUT(0)) ctx = l[i].data;
			if (l[i].mthd == NV917D_HEAD_SET_BASE_CHANNEL_USAGE_BOUNDS(0) && l[i].data & 1) ub = l[i].data;
		}
		ok = lo >= 0 && NVVAL_GET((uint32_t)lo, NV907D, HEAD_SET_OUTPUT_LUT_LO, ENABLE) == 1 &&
		     NVVAL_GET((uint32_t)lo, NV907D, HEAD_SET_OUTPUT_LUT_LO, MODE) ==
				NV907D_HEAD_SET_OUTPUT_LUT_LO_MODE_INTERPOLATE_1025_UNITY_RANGE &&
		     hi == (long long)(dbg.lut_vram >> 8) && ctx > 0 &&
		     NVVAL_GET((uint32_t)ub, NV917D, HEAD_SET_BASE_CHANNEL_USAGE_BOUNDS, OUTPUT_LUT) ==
				NV917D_HEAD_SET_BASE_CHANNEL_USAGE_BOUNDS_OUTPUT_LUT_USAGE_1025 &&
		     NVVAL_GET((uint32_t)mval(1, 0, NV907C_SET_OUTPUT_LUT_LO), NV907C, SET_OUTPUT_LUT_LO, ENABLE) ==
				NV907C_SET_OUTPUT_LUT_LO_ENABLE_USE_CORE_LUT;
		snprintf(what, sizeof(what), "mode set: core OUTPUT_LUT_LO %#llx (enabled, INTERPOLATE_1025_UNITY_RANGE), "
			 "OUTPUT_LUT_HI = VRAM >> 8, the LUT context DMA, usage bounds OUTPUT_LUT 1025; the base channel uses "
			 "the core's LUT", lo);
		t_result(ok, what, NULL);
	}

	/* an IOFramebuffer table: 3 x 256 16-bit entries, red inverted, green a 2.0 power, blue identity */
	{
		static uint16_t tab[3 * 256];
		uint64_t old = dbg.lut_vram;
		for (int i = 0; i < 256; i++) {
			tab[i] = (uint16_t)((255 - i) * 0x101);
			tab[256 + i] = (uint16_t)((uint32_t)i * i * 65535 / (255 * 255));
			tab[512 + i] = (uint16_t)(i * 0x101);
		}
		c0 = mcount(0);
		ret = anv_disp_gamma(dev, 0, 3, 256, 16, tab);
		anv_disp_debug_head(dev, 0, &dbg);
		uint16_t r0, g0, b0, z0, r4, g4, b4, z4, r9, g9, b9, z9;
		lut_at(dbg.lut, 0, &r0, &g0, &b0, &z0);
		lut_at(dbg.lut, 4, &r4, &g4, &b4, &z4);	/* table entry 1 lands on LUT entry 4 (1023 / 255 = 4.01) */
		lut_at(dbg.lut, 1023, &r9, &g9, &b9, &z9);
		ok = ret == 0 && dbg.lut_vram != old && r0 == evo(0xffff) && g0 == 0x6000 && b0 == 0x6000 &&
		     r9 == 0x6000 && g9 == evo(0xffff) && b9 == evo(0xffff) &&
		     abs((int)r4 - (int)evo(254 * 0x101)) <= 8 && abs((int)b4 - (int)evo(0x101)) <= 8 &&
		     mval(0, c0, NV907D_HEAD_SET_OUTPUT_LUT_HI(0)) == (long long)(dbg.lut_vram >> 8) &&
		     mval(0, c0, NV507D_UPDATE) == 0;
		snprintf(what, sizeof(what), "setGammaTable-style table (3 x 256 x 16 bits) on the lit head: %d; written into "
			 "the other LUT buffer (VRAM %#llx), one core update switching OUTPUT_LUT_HI to it; red inverted "
			 "(0: %#06x, 1023: %#06x), green squared, blue identity (entry 4 %#06x)", ret,
			 (unsigned long long)dbg.lut_vram, r0, r9, b4);
		t_result(ok, what, NULL);
		static uint8_t t8[2] = { 0, 255 };
		ret = anv_disp_gamma(dev, 0, 1, 2, 8, t8);
		anv_disp_debug_head(dev, 0, &dbg);
		uint16_t rr, gg, bb, zz;
		lut_at(dbg.lut, 512, &rr, &gg, &bb, &zz);
		t_result(ret == 0 && rr == gg && gg == bb && abs((int)rr - (int)evo(0x8000)) <= 8 &&
			 anv_disp_gamma(dev, 0, 2, 256, 16, tab) == -22 && anv_disp_gamma(dev, 0, 3, 1, 16, tab) == -22,
			 "a one-channel 8-bit table of 2 entries is interpolated to 1024 for all three channels; 2 channels or "
			 "1 entry are refused", NULL);
		anv_disp_gamma(dev, 0, 3, 256, 16, tab);	/* kept for the mode set below */
	}

	/* the cursor: a 40x24 premultiplied image -> the 64x64 size, padded transparent */
	{
		static uint32_t img[24 * 48];
		for (int y = 0; y < 24; y++)
			for (int x = 0; x < 48; x++)
				img[y * 48 + x] = x < 40 ? 0xff000000u | (uint32_t)(y << 8) | (uint32_t)x : 0xdeadbeefu;
		c0 = mcount(0);
		ret = anv_disp_cursor_image(dev, 0, img, 40, 24, 48 * 4, 1);
		anv_disp_debug_head(dev, 0, &dbg);
		const volatile uint32_t *ci = dbg.cursor;
		ok = ret == 0 && dbg.cursor_size == 64 && ci && ci[0] == 0xff000000u && ci[5 * 64 + 39] == (0xff000000u | 5 << 8 | 39) &&
		     ci[5 * 64 + 40] == 0 && ci[24 * 64] == 0 && ci[63 * 64 + 63] == 0 && mcount(0) == c0 && !dbg.cursor_shown;
		snprintf(what, sizeof(what), "cursor image 40x24 (rows of 48 pixels): %d; in VRAM as 64x64 A8R8G8B8 (pitch 256), "
			 "the rest transparent; not visible yet: no core methods", ret);
		t_result(ok, what, NULL);
	}
	{
		c0 = mcount(0);
		ret = anv_disp_cursor_set(dev, 0, 100, -7, 1);
		anv_disp_debug_head(dev, 0, &dbg);
		k0 = dbg.cursor_chid >= 0 ? mcount(dbg.cursor_chid) : 0;
		long long pos = dbg.cursor_chid >= 0 ? mval(dbg.cursor_chid, 0, NV507A_SET_CURSOR_HOT_SPOT_POINT_OUT) : -1;
		long long upd = dbg.cursor_chid >= 0 ? mval(dbg.cursor_chid, 0, NV507A_UPDATE) : -1;
		long long cc = mval(0, c0, NV917D_HEAD_SET_CONTROL_CURSOR(0)), off = mval(0, c0, NV917D_HEAD_SET_OFFSET_CURSOR(0));
		ok = ret == 0 && dbg.cursor_chid == 13 && pos == (long long)(0xfff9u << 16 | 100) && upd == 0 && k0 == 2 && dbg.cursor_shown &&
		     NVVAL_GET((uint32_t)cc, NV917D, HEAD_SET_CONTROL_CURSOR, ENABLE) == 1 &&
		     NVVAL_GET((uint32_t)cc, NV917D, HEAD_SET_CONTROL_CURSOR, FORMAT) == NV917D_HEAD_SET_CONTROL_CURSOR_FORMAT_A8R8G8B8 &&
		     NVVAL_GET((uint32_t)cc, NV917D, HEAD_SET_CONTROL_CURSOR, SIZE) == NV917D_HEAD_SET_CONTROL_CURSOR_SIZE_W64_H64 &&
		     NVVAL_GET((uint32_t)cc, NV917D, HEAD_SET_CONTROL_CURSOR, HOT_SPOT_X) == 0 &&
		     NVVAL_GET((uint32_t)cc, NV917D, HEAD_SET_CONTROL_CURSOR, COMPOSITION) ==
				NV917D_HEAD_SET_CONTROL_CURSOR_COMPOSITION_PREMULT_ALPHA_BLEND &&
		     off == (long long)(dbg.cursor_vram >> 8) && mval(0, c0, NV917D_HEAD_SET_CONTEXT_DMA_CURSOR(0)) > 0 &&
		     mval(0, c0, NV507D_UPDATE) == 0;
		snprintf(what, sizeof(what), "cursor shown at (100, -7): the cursor channel (GK104_DISP_CURSOR, PIO chid %d) "
			 "gets SET_CURSOR_HOT_SPOT_POINT_OUT %#llx (signed 16-bit X, Y) and UPDATE; one core update enables it "
			 "(CONTROL_CURSOR %#llx: A8R8G8B8 64x64, hot spot 0, premultiplied blend; OFFSET_CURSOR = VRAM >> 8)",
			 dbg.cursor_chid, pos, cc);
		t_result(ok, what, NULL);
	}
	{
		c0 = mcount(0);
		k0 = mcount(13);
		for (int i = 0; i < 50; i++)
			anv_disp_cursor_set(dev, 0, 200 + i, 300, 1);
		long long pos = mval(13, k0, NV507A_SET_CURSOR_HOT_SPOT_POINT_OUT);
		ok = mcount(0) == c0 && mcount(13) == k0 + 100 && pos == (long long)(300u << 16 | 249);
		snprintf(what, sizeof(what), "50 moves: 50 position writes + UPDATEs on the cursor channel only (last %#llx), "
			 "no core method", pos);
		t_result(ok, what, NULL);
		ret = anv_disp_cursor_set(dev, 0, 249, 300, 0);
		long long cc = mval(0, c0, NV917D_HEAD_SET_CONTROL_CURSOR(0));
		anv_disp_debug_head(dev, 0, &dbg);
		t_result(ret == 0 && NVVAL_GET((uint32_t)cc, NV917D, HEAD_SET_CONTROL_CURSOR, ENABLE) == 0 && !dbg.cursor_shown,
			 "hidden: one core update disabling CONTROL_CURSOR", NULL);
		static uint32_t big[256 * 256];
		for (int i = 0; i < 256 * 256; i++)
			big[i] = 0x80808080u;
		anv_disp_cursor_set(dev, 0, 10, 10, 1);
		c0 = mcount(0);
		uint64_t before = dbg.cursor_vram;
		ret = anv_disp_cursor_image(dev, 0, big, 200, 130, 256 * 4, 0);
		anv_disp_debug_head(dev, 0, &dbg);
		cc = mval(0, c0, NV917D_HEAD_SET_CONTROL_CURSOR(0));
		ok = ret == 0 && dbg.cursor_size == 256 && dbg.cursor_vram != before &&
		     mval(0, c0, NV917D_HEAD_SET_OFFSET_CURSOR(0)) == (long long)(dbg.cursor_vram >> 8) &&
		     NVVAL_GET((uint32_t)cc, NV917D, HEAD_SET_CONTROL_CURSOR, SIZE) == NV917D_HEAD_SET_CONTROL_CURSOR_SIZE_W256_H256 &&
		     NVVAL_GET((uint32_t)cc, NV917D, HEAD_SET_CONTROL_CURSOR, COMPOSITION) ==
				NV917D_HEAD_SET_CONTROL_CURSOR_COMPOSITION_ALPHA_BLEND &&
		     anv_disp_cursor_image(dev, 0, big, 257, 10, 257 * 4, 0) == -22;
		snprintf(what, sizeof(what), "a new image while shown (200x130, straight alpha): written into the other image "
			 "buffer, one core update to it (256x256, alpha blend); 257 wide is refused");
		t_result(ok, what, NULL);
	}
	/* a mode set brings both back: the LUT table (re-sent from the kept table) and the visible cursor */
	c0 = mcount(0);
	ret = anv_disp_modeset(dev, 0, 0, &mode_1080p, s0);
	anv_disp_debug_head(dev, 0, &dbg);
	{
		uint16_t r0, g0, b0, z0;
		lut_at(dbg.lut, 0, &r0, &g0, &b0, &z0);
		long long cc = mval(0, c0, NV917D_HEAD_SET_CONTROL_CURSOR(0));
		ok = ret == 0 && r0 == evo(0xffff) && g0 == 0x6000 &&
		     mval(0, c0, NV907D_HEAD_SET_OUTPUT_LUT_HI(0)) == (long long)(dbg.lut_vram >> 8) &&
		     NVVAL_GET((uint32_t)cc, NV917D, HEAD_SET_CONTROL_CURSOR, ENABLE) == 1 &&
		     mval(0, c0, NV917D_HEAD_SET_OFFSET_CURSOR(0)) == (long long)(dbg.cursor_vram >> 8);
		snprintf(what, sizeof(what), "mode set again: the kept gamma table (red inverted) and the shown cursor are in "
			 "the same core update as the mode: %d", ret);
		t_result(ok, what, NULL);
	}
	anv_disp_gamma(dev, 0, 0, 0, 0, NULL);
	anv_disp_debug_head(dev, 0, &dbg);
	{
		uint16_t r0, g0, b0, z0;
		lut_at(dbg.lut, 0, &r0, &g0, &b0, &z0);
		t_result(r0 == 0x6000 && g0 == 0x6000, "a NULL table puts the identity back", NULL);
	}
	anv_disp_cursor_set(dev, 0, 0, 0, 0);
}

static int wait_for(volatile int *v, int want)
{
	for (int i = 0; i < 2000 && *v < want; i++)
		usleep(1000);
	return *v >= want;
}

void disp_tests(struct anv_device *dev, struct fake_gpu *g)
{
	uint8_t edid_dp[128], edid_hdmi[256], buf[512];
	struct anv_output outs[8];
	struct anv_surface s0, s1, s2;
	uint32_t heads = 0, nout = 0, len = 0, i;
	uint64_t seq = 0, seq2 = 0;
	char what[512];
	size_t c0, b0;
	int ret, ok;

	edid_synth(edid_dp, 1, 1, "ANV DP 1080");
	edid_synth(edid_hdmi, 2, 0, "ANV HDMI 1080");
	fake_disp_sink(0, 1, edid_dp, sizeof(edid_dp), dpcd_sink, sizeof(dpcd_sink));
	fake_disp_sink(1, 0, edid_hdmi, sizeof(edid_hdmi), NULL, 0);

	printf("# --- display: heads, outputs, hot-plug, EDID ---\n");
	ret = anv_disp_heads(dev, &heads);
	snprintf(what, sizeof(what), "anv_disp_heads: %u heads (returned %d; creating the display object ran disp's "
		 "one-time init)", heads, ret);
	t_result(ret == 0 && heads == 4, what, NULL);

	ret = anv_disp_outputs(dev, outs, 8, &nout);
	for (i = 0; i < nout && i < 8; i++)
		printf("#   output %u: %-16s type %u heads %#x connector %u\n", outs[i].index, outs[i].name, outs[i].type,
		       outs[i].heads, outs[i].connector);
	t_result(ret == 0 && nout == 2 && outs[0].index == 0 && outs[0].type == ANV_OUT_DP && outs[0].heads == 0xf &&
		 outs[0].connector == 0 && outs[1].index == 1 && outs[1].type == ANV_OUT_HDMI && outs[1].connector == 1 &&
		 !strcmp(outs[0].name, "DP-0 (SOR0)") && !strcmp(outs[1].name, "HDMI-1 (SOR1)"),
		 "anv_disp_outputs: the DCB's DisplayPort (SOR0) and HDMI (SOR1) outputs with their connectors", NULL);

	t_result(anv_disp_detect(dev, 0) == 1 && anv_disp_detect(dev, 1) == 0,
		 "anv_disp_detect: DP sink present (HPD line 0 high), HDMI absent (HPD line 1 low)", NULL);

	anv_disp_set_callbacks(dev, on_vblank, on_hotplug, NULL);
	fake_disp_hotplug(1, 1);
	ok = wait_for(&hotplugs, 1);
	snprintf(what, sizeof(what), "plugging HDMI raises the GPIO interrupt -> hot-plug callback for output %d, and "
		 "detect then says present", hotplug_output);
	t_result(ok && hotplug_output == 1 && anv_disp_detect(dev, 1) == 1, what, NULL);

	memset(buf, 0, sizeof(buf));
	ret = anv_disp_edid(dev, 0, buf, sizeof(buf), &len);
	snprintf(what, sizeof(what), "EDID over DP AUX (I2C-over-AUX, 16-byte transfers): %d, %u bytes, %s", ret, len,
		 len == 128 && !memcmp(buf, edid_dp, 128) ? "identical to the sink's, checksum good" : "WRONG");
	t_result(ret == 0 && len == 128 && !memcmp(buf, edid_dp, 128), what, NULL);

	memset(buf, 0, sizeof(buf));
	ret = anv_disp_edid(dev, 1, buf, sizeof(buf), &len);
	snprintf(what, sizeof(what), "EDID over the HDMI DDC bus (bit-banged I2C): %d, %u bytes (base + CEA extension), "
		 "%s", ret, len, len == 256 && !memcmp(buf, edid_hdmi, 256) ? "identical" : "WRONG");
	t_result(ret == 0 && len == 256 && !memcmp(buf, edid_hdmi, 256), what, NULL);

	ret = anv_disp_edid(dev, 1, buf, 128, &len);
	t_result(ret == 0 && len == 128, "EDID into a 128-byte buffer: the base block only", NULL);

	fake_disp_hotplug(1, 0);
	wait_for(&hotplugs, 2);
	ret = anv_disp_edid(dev, 1, buf, sizeof(buf), &len);
	snprintf(what, sizeof(what), "unplugged: no ACK on DDC -> EDID -ENODEV (%d), hot-plug callback again (%d)", ret,
		 hotplugs);
	t_result(ret == -19 && len == 0 && hotplugs == 2, what, NULL);
	fake_disp_hotplug(1, 1);
	wait_for(&hotplugs, 3);

	printf("# --- display: modes and surfaces ---\n");
	{
		struct anv_mode bad = mode_1080p, fast = mode_1080p;
		bad.h_sync_start = 1900;
		fast.pclk_khz = 700000;
		t_result(anv_disp_mode_valid(dev, 0, &mode_1080p) == 0 && anv_disp_mode_valid(dev, 1, &mode_1080p) == 0 &&
			 anv_disp_mode_valid(dev, 1, &fast) == -34 && anv_disp_mode_valid(dev, 0, &bad) == -22,
			 "mode_valid: 1080p60 fits DP and HDMI; 700 MHz is beyond HDMI without scrambling; overlapping "
			 "sync is refused", NULL);
	}

	ret = anv_disp_surface_alloc(dev, 1920, 1080, 0, &s0);
	if (ret == 0) {
		memset(s0.cpu, 0x5a, 4096);
		((volatile uint32_t *)s0.cpu)[100] = 0x00ff8000;
	}
	snprintf(what, sizeof(what), "surface 1920x1080 XRGB8888: %d, pitch %u, %llu bytes at VRAM %#llx, BAR1 %#llx, "
		 "CPU-writable", ret, s0.pitch, (unsigned long long)s0.size, (unsigned long long)s0.vram,
		 (unsigned long long)s0.cpu_phys);
	t_result(ret == 0 && s0.pitch == 7680 && s0.size >= 7680ull * 1080 && !(s0.vram & 0xff) &&
		 s0.cpu_phys >= FAKE_BAR1_PHYS && s0.cpu_phys + s0.size <= FAKE_BAR1_PHYS + FAKE_BAR1_SIZE &&
		 ((volatile uint32_t *)s0.cpu)[100] == 0x00ff8000, what, NULL);
	ret = anv_disp_surface_alloc(dev, 1920, 1080, 0, &s1);
	t_result(ret == 0 && s1.vram != s0.vram && s1.cpu_phys != s0.cpu_phys, "a second surface, elsewhere", NULL);

	printf("# --- display: 1920x1080@60 on DP-0, head 0 ---\n");
	c0 = mcount(0);
	b0 = mcount(1);
	ret = anv_disp_modeset(dev, 0, 0, &mode_1080p, &s0);
	snprintf(what, sizeof(what), "anv_disp_modeset(head 0, DP-0, 1080p60): %d", ret);
	t_result(ret == 0, what, NULL);
	print_stream(0, c0, "core channel");
	print_stream(1, b0, "base channel 0");
	{
		const uint8_t *dpcd = fake_disp_dpcd(0);
		snprintf(what, sizeof(what), "DP link trained through nvkm: SOR0 routed to the output (0x612308 = %#x), "
			 "sink powered (SET_POWER %#x), LINK_BW_SET %#x (1.62 Gb/s carries 1080p60 on 4 lanes), "
			 "LANE_COUNT_SET %#x, training pattern off (%#x)",
			 fake_reg_get(g, 0x612308) & 0x1f, dpcd[0x600], dpcd[0x100], dpcd[0x101], dpcd[0x102] & 3);
		t_result((fake_reg_get(g, 0x612308) & 0x1f) == 1 && dpcd[0x600] == 1 && dpcd[0x100] == 0x06 &&
			 dpcd[0x101] == 0x84 && (dpcd[0x102] & 3) == 0, what, NULL);
	}
	{
		long long sor = mval(0, c0, NV907D_SOR_SET_CONTROL(0)), res = mval(0, c0, NV907D_HEAD_SET_CONTROL_OUTPUT_RESOURCE(0));
		long long rs = mval(0, c0, NV907D_HEAD_SET_RASTER_SIZE(0)), se = mval(0, c0, NV907D_HEAD_SET_RASTER_SYNC_END(0));
		long long be = mval(0, c0, NV907D_HEAD_SET_RASTER_BLANK_END(0)), bs = mval(0, c0, NV907D_HEAD_SET_RASTER_BLANK_START(0));
		long long pc = mval(0, c0, NV907D_HEAD_SET_PIXEL_CLOCK_FREQUENCY(0));
		long long pcc = mval(0, c0, NV907D_HEAD_SET_PIXEL_CLOCK_CONFIGURATION(0));
		uint32_t S = (uint32_t)sor, R = (uint32_t)res;
		ok = sor >= 0 && NVVAL_GET(S, NV907D, SOR_SET_CONTROL, OWNER_MASK) == 1 &&
		     NVVAL_GET(S, NV907D, SOR_SET_CONTROL, PROTOCOL) == NV907D_SOR_SET_CONTROL_PROTOCOL_DP_A &&
		     res >= 0 && NVVAL_GET(R, NV907D, HEAD_SET_CONTROL_OUTPUT_RESOURCE, PIXEL_DEPTH) ==
				 NV907D_HEAD_SET_CONTROL_OUTPUT_RESOURCE_PIXEL_DEPTH_BPP_24_444 &&
		     NVVAL_GET(R, NV907D, HEAD_SET_CONTROL_OUTPUT_RESOURCE, HSYNC_POLARITY) ==
				 NV907D_HEAD_SET_CONTROL_OUTPUT_RESOURCE_HSYNC_POLARITY_POSITIVE_TRUE;
		snprintf(what, sizeof(what), "core: SOR_SET_CONTROL(0) owner head 0, protocol DP_A; output resource 24 bpp "
			 "4:4:4, positive syncs");
		t_result(ok, what, NULL);
		ok = NVVAL_GET((uint32_t)rs, NV907D, HEAD_SET_RASTER_SIZE, WIDTH) == 2200 &&
		     NVVAL_GET((uint32_t)rs, NV907D, HEAD_SET_RASTER_SIZE, HEIGHT) == 1125 &&
		     NVVAL_GET((uint32_t)se, NV907D, HEAD_SET_RASTER_SYNC_END, X) == 43 &&
		     NVVAL_GET((uint32_t)se, NV907D, HEAD_SET_RASTER_SYNC_END, Y) == 4 &&
		     NVVAL_GET((uint32_t)be, NV907D, HEAD_SET_RASTER_BLANK_END, X) == 191 &&
		     NVVAL_GET((uint32_t)be, NV907D, HEAD_SET_RASTER_BLANK_END, Y) == 40 &&
		     NVVAL_GET((uint32_t)bs, NV907D, HEAD_SET_RASTER_BLANK_START, X) == 2111 &&
		     NVVAL_GET((uint32_t)bs, NV907D, HEAD_SET_RASTER_BLANK_START, Y) == 1120;
		snprintf(what, sizeof(what), "core: raster 2200x1125, sync end 43/4, blank end 191/40, blank start "
			 "2111/1120 (origin at sync start, inclusive ends)");
		t_result(ok, what, NULL);
		ok = NVVAL_GET((uint32_t)pc, NV907D, HEAD_SET_PIXEL_CLOCK_FREQUENCY, HERTZ) == 148500000 &&
		     NVVAL_GET((uint32_t)pcc, NV907D, HEAD_SET_PIXEL_CLOCK_CONFIGURATION, MODE) ==
				NV907D_HEAD_SET_PIXEL_CLOCK_CONFIGURATION_MODE_CLK_CUSTOM &&
		     mval(0, c0, NV907D_HEAD_SET_PIXEL_CLOCK_FREQUENCY_MAX(0)) == 148500000;
		t_result(ok, "core: pixel clock 148500000 Hz, custom clock mode, same maximum", NULL);
	}
	{
		long long iso = mval(0, c0, NV907D_HEAD_SET_CONTEXT_DMAS_ISO(0)), off = mval(0, c0, NV907D_HEAD_SET_OFFSET(0));
		long long sz = mval(0, c0, NV907D_HEAD_SET_SIZE(0)), st = mval(0, c0, NV907D_HEAD_SET_STORAGE(0));
		long long pa = mval(0, c0, NV907D_HEAD_SET_PARAMS(0)), vin = mval(0, c0, NV907D_HEAD_SET_VIEWPORT_SIZE_IN(0));
		long long vout = mval(0, c0, NV907D_HEAD_SET_VIEWPORT_SIZE_OUT(0));
		long long ub = mval(0, c0, NV917D_HEAD_SET_BASE_CHANNEL_USAGE_BOUNDS(0));
		ok = iso != 0 && iso != -1 && off == (long long)(s0.vram >> 8) &&
		     NVVAL_GET((uint32_t)sz, NV907D, HEAD_SET_SIZE, WIDTH) == 1920 &&
		     NVVAL_GET((uint32_t)sz, NV907D, HEAD_SET_SIZE, HEIGHT) == 1080 &&
		     NVVAL_GET((uint32_t)st, NV907D, HEAD_SET_STORAGE, PITCH) == 7680 / 256 &&
		     NVVAL_GET((uint32_t)st, NV907D, HEAD_SET_STORAGE, MEMORY_LAYOUT) == NV907D_HEAD_SET_STORAGE_MEMORY_LAYOUT_PITCH &&
		     NVVAL_GET((uint32_t)pa, NV907D, HEAD_SET_PARAMS, FORMAT) == NV907D_HEAD_SET_PARAMS_FORMAT_A8R8G8B8 &&
		     vin == (1080 << 16 | 1920) && vout == vin &&
		     NVVAL_GET((uint32_t)ub, NV917D, HEAD_SET_BASE_CHANNEL_USAGE_BOUNDS, USABLE) == 1 &&
		     NVVAL_GET((uint32_t)ub, NV917D, HEAD_SET_BASE_CHANNEL_USAGE_BOUNDS, PIXEL_DEPTH) ==
				NV917D_HEAD_SET_BASE_CHANNEL_USAGE_BOUNDS_PIXEL_DEPTH_BPP_32;
		t_result(ok, "core: surface (ISO context DMA, offset = VRAM >> 8, 1920x1080, pitch 30 x 256 linear, "
			 "A8R8G8B8), 1:1 viewport, base channel usable at 32 bpp", NULL);
	}
	{
		size_t n;
		const struct fake_disp_mthd *l = fake_disp_methods(0, &n);
		long long nc = mval(0, c0, NV507D_SET_NOTIFIER_CONTROL);
		ok = n > c0 && l[n - 1].mthd == NV507D_UPDATE &&
		     NVVAL_GET((uint32_t)nc, NV507D, SET_NOTIFIER_CONTROL, MODE) == NV507D_SET_NOTIFIER_CONTROL_MODE_WRITE_AWAKEN &&
		     NVVAL_GET((uint32_t)nc, NV507D, SET_NOTIFIER_CONTROL, NOTIFY) == NV507D_SET_NOTIFIER_CONTROL_NOTIFY_ENABLE &&
		     mval(0, c0, NV507D_SET_CONTEXT_DMA_NOTIFIER) > 0;
		t_result(ok, "core: notifier in write+awaken mode with its context DMA, the UPDATE last; GET followed PUT "
			 "and the awaken interrupt ended the wait", NULL);
	}
	{
		size_t n;
		const struct fake_disp_mthd *l = fake_disp_methods(1, &n);
		long long st = mval(1, b0, NV907C_SURFACE_SET_STORAGE(0)), pa = mval(1, b0, NV907C_SURFACE_SET_PARAMS(0));
		long long pr = mval(1, b0, NV907C_SET_PRESENT_CONTROL);
		ok = n > b0 && l[n - 1].mthd == NV507C_UPDATE && mval(1, b0, NV907C_SET_CONTEXT_DMAS_ISO(0)) > 0 &&
		     mval(1, b0, NV907C_SURFACE_SET_OFFSET(0, 0)) == (long long)(s0.vram >> 8) &&
		     mval(1, b0, NV907C_SURFACE_SET_SIZE(0)) == (1080 << 16 | 1920) &&
		     NVVAL_GET((uint32_t)st, NV907C, SURFACE_SET_STORAGE, PITCH) == 30 &&
		     NVVAL_GET((uint32_t)pa, NV907C, SURFACE_SET_PARAMS, FORMAT) == NV907C_SURFACE_SET_PARAMS_FORMAT_A8R8G8B8 &&
		     NVVAL_GET((uint32_t)pr, NV907C, SET_PRESENT_CONTROL, BEGIN_MODE) == NV907C_SET_PRESENT_CONTROL_BEGIN_MODE_NON_TEARING &&
		     NVVAL_GET((uint32_t)mval(1, b0, NV507C_SET_NOTIFIER_CONTROL), NV507C, SET_NOTIFIER_CONTROL, MODE) ==
				NV507C_SET_NOTIFIER_CONTROL_MODE_WRITE_AWAKEN;
		t_result(ok, "base 0: the same surface (ISO, offset, size, pitch, A8R8G8B8), non-tearing presents, "
			 "notifier write+awaken, UPDATE", NULL);
	}

	printf("# --- display: flip, vblank ---\n");
	b0 = mcount(1);
	ret = anv_disp_flip(dev, 0, &s1, &seq);
	snprintf(what, sizeof(what), "flip head 0 to the second surface: %d, seq %llu, base offset %#llx, done %d",
		 ret, (unsigned long long)seq, mval(1, b0, NV907C_SURFACE_SET_OFFSET(0, 0)), anv_disp_flip_done(dev, 0, seq));
	t_result(ret == 0 && mval(1, b0, NV907C_SURFACE_SET_OFFSET(0, 0)) == (long long)(s1.vram >> 8) &&
		 anv_disp_flip_done(dev, 0, seq) == 1, what, NULL);

	fake_disp_stall(1, 1);
	ret = anv_disp_flip(dev, 0, &s0, &seq);
	{
		int d1 = anv_disp_flip_done(dev, 0, seq), busy = anv_disp_flip(dev, 0, &s1, &seq2);
		fake_disp_stall(1, 0);			/* the engine catches up */
		snprintf(what, sizeof(what), "a flip the engine has not latched: done %d, a second flip -EBUSY (%d); "
			 "latched after the engine catches up: done %d", d1, busy, anv_disp_flip_done(dev, 0, seq));
		t_result(ret == 0 && d1 == 0 && busy == -16 && anv_disp_flip_done(dev, 0, seq) == 1, what, NULL);
	}
	ret = anv_disp_flip(dev, 0, &s1, &seq);
	t_result(ret == 0 && anv_disp_flip_done(dev, 0, seq) == 1, "and flips go on", NULL);
	ret = anv_disp_surface_alloc(dev, 1280, 720, 0, &s2);
	t_result(ret == 0 && anv_disp_flip(dev, 0, &s2, &seq) == -22, "a flip to a surface of another size is refused",
		 NULL);
	anv_disp_surface_free(dev, &s2);

	anv_disp_vblank_enable(dev, 0, 1);
	vblanks = 0;
	ret = fake_disp_vblank(0);
	snprintf(what, sizeof(what), "vblank enabled: the head's vblank interrupt reaches the callback (%d call(s), "
		 "head %d)", vblanks, vblank_head);
	t_result(ret == 1 && vblanks == 1 && vblank_head == 0, what, NULL);
	anv_disp_vblank_enable(dev, 0, 0);
	ret = fake_disp_vblank(0);
	t_result(ret == -1 && vblanks == 1, "vblank disabled: nvkm masked the interrupt, no callback", NULL);

	cursor_lut_tests(dev, &s1);

	printf("# --- display: off, failure paths ---\n");
	c0 = mcount(0);
	ret = anv_disp_off(dev, 0);
	snprintf(what, sizeof(what), "anv_disp_off(head 0): %d; core SOR_SET_CONTROL(0) %#llx, ISO %#llx, UPDATE; SOR "
		 "released (route %#x)", ret, mval(0, c0, NV907D_SOR_SET_CONTROL(0)),
		 mval(0, c0, NV907D_HEAD_SET_CONTEXT_DMAS_ISO(0)), fake_reg_get(g, 0x612308) & 0x1f);
	t_result(ret == 0 && mval(0, c0, NV907D_SOR_SET_CONTROL(0)) == 0 &&
		 mval(0, c0, NV907D_HEAD_SET_CONTEXT_DMAS_ISO(0)) == 0 && mval(0, c0, NV507D_UPDATE) == 0 &&
		 anv_disp_flip(dev, 0, &s0, &seq) == -22, what, NULL);

	fake_disp_lt_fail(1);
	c0 = mcount(0);
	ret = anv_disp_modeset(dev, 0, 0, &mode_1080p, &s0);
	snprintf(what, sizeof(what), "DP link training fails (sink never reports clock recovery): modeset %d, no core "
		 "methods sent (%zu), head off, SOR released (route %#x)", ret, mcount(0) - c0,
		 fake_reg_get(g, 0x612308) & 0x1f);
	t_result(ret == -5 && mcount(0) == c0 && (fake_reg_get(g, 0x612308) & 0x1f) == 0 &&
		 anv_disp_flip(dev, 0, &s1, &seq) == -22, what, NULL);
	fake_disp_lt_fail(0);

	fake_disp_stall(0, 1);
	ret = anv_disp_modeset(dev, 1, 1, &mode_1080p, &s1);
	fake_disp_stall(0, 0);
	snprintf(what, sizeof(what), "core channel never completes (GET stuck): modeset head 1 / HDMI %d, head left "
		 "off (flip %d)", ret, anv_disp_flip(dev, 1, &s0, &seq));
	t_result(ret == -110 && anv_disp_flip(dev, 1, &s0, &seq) == -22, what, NULL);

	/* a cursor asked for on a dark head, before it has an image: recorded only */
	{
		struct anv_disp_head_debug dbg;
		ret = anv_disp_cursor_set(dev, 1, 5, 6, 1);
		anv_disp_debug_head(dev, 1, &dbg);
		t_result(ret == 0 && dbg.cursor_chid < 0 && !dbg.cursor_shown,
			 "cursor shown on dark head 1 before any image: recorded (no cursor channel, nothing sent)", NULL);
	}
	c0 = mcount(0);
	ret = anv_disp_modeset(dev, 1, 1, &mode_1080p, &s1);
	{
		struct anv_disp_head_debug dbg;
		static uint32_t img[32 * 32];
		size_t k1 = mcount(0);
		for (int i = 0; i < 32 * 32; i++)
			img[i] = 0xff00ff00u;
		anv_disp_debug_head(dev, 1, &dbg);
		long long pos = dbg.cursor_chid >= 0 ? mval(dbg.cursor_chid, 0, NV507A_SET_CURSOR_HOT_SPOT_POINT_OUT) : -1;
		int chid = dbg.cursor_chid, shown0 = dbg.cursor_shown;
		int r2 = anv_disp_cursor_image(dev, 1, img, 32, 32, 128, 1);
		anv_disp_debug_head(dev, 1, &dbg);
		long long cc = mval(0, k1, NV917D_HEAD_SET_CONTROL_CURSOR(1));
		snprintf(what, sizeof(what), "its mode set makes head 1's cursor channel (chid %d) and sends the recorded "
			 "position (%#llx), nothing shown without an image; the first image (32x32) then shows it with one core "
			 "update (CONTROL_CURSOR(1) %#llx)", chid, pos, cc);
		t_result(ret == 0 && chid == 14 && pos == (6 << 16 | 5) && !shown0 && r2 == 0 && dbg.cursor_shown &&
			 dbg.cursor_size == 32 && NVVAL_GET((uint32_t)cc, NV917D, HEAD_SET_CONTROL_CURSOR, ENABLE) == 1 &&
			 NVVAL_GET((uint32_t)cc, NV917D, HEAD_SET_CONTROL_CURSOR, SIZE) ==
				NV917D_HEAD_SET_CONTROL_CURSOR_SIZE_W32_H32, what, NULL);
		anv_disp_cursor_set(dev, 1, 0, 0, 0);
	}
	{
		/* GM20x routes any SOR to any output (DCB 4.1 crossbar): nvkm picked the first free one and wrote the
		 * route for the HDMI output's pad (0x612308 + 0x100 per DCB OR bit, low nibble = SOR + 1) */
		int sor = (int)(fake_reg_get(g, 0x612408) & 0xf) - 1;
		long long v = sor >= 0 ? mval(0, c0, NV907D_SOR_SET_CONTROL(sor)) : -1;
		snprintf(what, sizeof(what), "and then HDMI on head 1 works: %d; nvkm routed SOR%d to it; "
			 "SOR_SET_CONTROL(%d) %#llx (owner head 1, single TMDS A)", ret, sor, sor, v);
		t_result(ret == 0 && v == (NVVAL(NV907D, SOR_SET_CONTROL, OWNER_MASK, 2) |
					   NVDEF(NV907D, SOR_SET_CONTROL, PROTOCOL, SINGLE_TMDS_A)), what, NULL);
	}
	ret = anv_disp_modeset(dev, 0, 0, &mode_1080p, &s0);
	snprintf(what, sizeof(what), "DP on head 0 again, alongside, on another SOR (route %#x): %d",
		 fake_reg_get(g, 0x612308) & 0xf, ret);
	t_result(ret == 0 && (fake_reg_get(g, 0x612308) & 0xf) != (fake_reg_get(g, 0x612408) & 0xf), what, NULL);

	anv_disp_off(dev, 1);
	c0 = mcount(0);
	ret = anv_device_fini(dev, 1);
	snprintf(what, sizeof(what), "anv_device_fini (suspend) with head 0 lit: %d; the display client took the head "
		 "down first (core SOR/ISO cleared: %s)", ret,
		 mval(0, c0, NV907D_HEAD_SET_CONTEXT_DMAS_ISO(0)) == 0 ? "yes" : "no");
	t_result(ret == 0 && mval(0, c0, NV907D_HEAD_SET_CONTEXT_DMAS_ISO(0)) == 0, what, NULL);
	ret = anv_device_init(dev);
	heads = 0;
	if (ret == 0)
		ret = anv_disp_heads(dev, &heads);
	if (ret == 0)
		ret = anv_disp_modeset(dev, 0, 0, &mode_1080p, &s0);
	snprintf(what, sizeof(what), "anv_device_init again: the display client is rebuilt on next use (%u heads) and "
		 "a mode set works on the surviving surfaces (%d)", heads, ret);
	t_result(ret == 0 && heads == 4, what, NULL);
	anv_disp_off(dev, 0);
	anv_disp_surface_free(dev, &s0);
	anv_disp_surface_free(dev, &s1);
	anv_disp_set_callbacks(dev, NULL, NULL, NULL);
}
