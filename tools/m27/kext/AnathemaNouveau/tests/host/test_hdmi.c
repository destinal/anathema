/* SPDX-License-Identifier: MIT */
/*
 * HDMI and audio (glue/anv_cta.c, glue/anv_disp.c) against the fake GM204, after the display tests:
 *   - what the EDIDs say (an HDMI 2.0 TV with SCDC and audio, an HDMI 1.4 one, a DVI monitor, a DP monitor with
 *     audio), the VIC lookup, and the packets byte for byte, against values worked out by hand from CTA-861 and HDMI
 *     1.4b/2.0 (in the comments): the AVI InfoFrame for 1920x1080 60 Hz and 3840x2160 60 Hz, the HDMI VSI for 3840x2160
 *     30 Hz to an HDMI 1.4 sink, the ELD;
 *   - mode sets on the HDMI connector: the InfoFrame registers (gk104_sor_hdmi_infoframe_avi/vsi), HDMI_CTRL with its
 *     audio/control packet budget, the SCDC writes over the DDC bus and gm200's SOR scrambling bits (none at 148.5 MHz,
 *     scrambling and the 1/40 clock ratio at 594 MHz), the ELD in the HDA registers (gf119_sor_hda_eld/hpd) and the
 *     limited-range LUT for a sink without QS;
 *   - a DVI sink on the HDMI connector stays DVI (no InfoFrame, no audio, 165 MHz), a 4K60 mode is refused to an
 *     HDMI 1.4 sink; hot-plug takes the ELD away and gives it back; DP audio.
 * The fake has no HDMI encoder: that a TV shows the picture, takes the InfoFrames and plays the sound is the card's.
 */
#include <stdio.h>
#include <string.h>
#include "anv.h"
#include "anv_disp.h"
#include "anv_cta.h"
#include "host.h"
#include "tests.h"
#include "edid_synth.h"

static char what[600];
#define CHECK(ok, ...) do { snprintf(what, sizeof(what), __VA_ARGS__); t_result((ok), what, NULL); } while (0)

static const struct anv_mode m1080 = { 148500, 1920, 2008, 2052, 2200, 1080, 1084, 1089, 1125, 1, 1, 0, 60000 };
static const uint8_t dpcd[15] = { 0x12, 0x14, 0x84, 0x01, 0x01, 0x00, 0x01 };

/* hand-made from CTA-861: 82 02 0D = AVI v2, 13 bytes; PB1 0x10: RGB, active format present; PB2 0x28: 16:9, same as
 * picture; PB3 0x88: IT content, full range (the sink sets QS); PB4 VIC; checksum makes the 17 bytes sum to 0 */
static const uint8_t avi_1080p60[17] = { 0x82, 0x02, 0x0d, 0x9f, 0x10, 0x28, 0x88, 0x10 };
static const uint8_t avi_2160p60[17] = { 0x82, 0x02, 0x0d, 0x4e, 0x10, 0x28, 0x88, 0x61 };	/* VIC 97 */
static const uint8_t avi_2160p30_14[17] = { 0x82, 0x02, 0x0d, 0xaf, 0x10, 0x28, 0x88, 0x00 };	/* VIC 0: in the VSI */
/* HDMI 1.4b VSI: 81 01 05, checksum, OUI 03 0C 00, HDMI_Video_Format 001 << 5, HDMI_VIC 1 (3840x2160 30 Hz) */
static const uint8_t vsi_2160p30[9] = { 0x81, 0x01, 0x05, 0x49, 0x03, 0x0c, 0x00, 0x20, 0x01 };
/* ELD v2 for "ANV TV" (vendor 05 D6, product 70 09) on HDMI, port 2 (the output's index + 1): baseline 7 dwords; MNL 6,
 * CEA_EDID_Ver 3; one SAD, HDMI, S_AI; Aud_Synch_Delay 10 (latencies 40 - 20 ms = 20 ms in 2 ms units); FL/FR;
 * the SAD 09 07 07 (LPCM, 2 ch, 32/44.1/48 kHz, 16/20/24 bit) */
static const uint8_t eld_tv[32] = {
	0x10, 0x00, 0x07, 0x00, 0x66, 0x12, 0x0a, 0x01, 0x02, 0, 0, 0, 0, 0, 0, 0,
	0x05, 0xd6, 0x70, 0x09, 'A', 'N', 'V', ' ', 'T', 'V', 0x09, 0x07, 0x07, 0, 0, 0,
};

static void pack(const uint8_t *src, uint32_t len, uint32_t *w)	/* pack_hdmi_infoframe's layout */
{
	uint8_t f[17] = { 0 };
	memcpy(f, src, len);
	w[0] = f[0] | f[1] << 8 | f[2] << 16;
	w[1] = f[3] | f[4] << 8 | f[5] << 16 | (uint32_t)f[6] << 24;
	w[2] = f[7] | f[8] << 8 | f[9] << 16;
	w[3] = f[10] | f[11] << 8 | f[12] << 16 | (uint32_t)f[13] << 24;
	w[4] = f[14] | f[15] << 8 | f[16] << 16;
}

static int avi_regs_are(struct fake_gpu *g, int head, const uint8_t *f)
{
	uint32_t w[5], b = 0x690000 + head * 0x400;
	pack(f, 17, w);
	return (fake_reg_get(g, b) & 1) && fake_reg_get(g, b + 0x08) == w[0] && fake_reg_get(g, b + 0x0c) == w[1] &&
	       fake_reg_get(g, b + 0x10) == w[2] && fake_reg_get(g, b + 0x14) == w[3] && fake_reg_get(g, b + 0x18) == w[4];
}

static int vsi_regs_are(struct fake_gpu *g, int head, const uint8_t *f)
{
	uint32_t w[5], b = 0x690100 + head * 0x400;
	pack(f, 9, w);
	return (fake_reg_get(g, b) & 1) && fake_reg_get(g, b + 0x08) == w[0] && fake_reg_get(g, b + 0x0c) == w[1] &&
	       fake_reg_get(g, b + 0x10) == w[2];
}

static uint32_t hdmi_ctrl(struct fake_gpu *g, int head) { return fake_reg_get(g, 0x616798 + head * 0x800) & 0x401f007f; }
static uint32_t hda_ctl(struct fake_gpu *g, int sor, int head) { return fake_reg_get(g, 0x10ec10 + sor * 0x30 + head * 4); }

/* light head on output with a fresh surface; the surface is returned for freeing */
static int light(struct anv_device *dev, uint32_t head, uint32_t out, const struct anv_mode *m, struct anv_surface *s)
{
	int r = anv_disp_surface_alloc(dev, m->h_active, m->v_active, 0, s);
	return r ? r : anv_disp_modeset(dev, head, out, m, s);
}

static void unlight(struct anv_device *dev, uint32_t head, struct anv_surface *s)
{
	anv_disp_off(dev, head);
	if (s->priv)
		anv_disp_surface_free(dev, s);
}

void hdmi_tests(struct anv_device *dev, struct fake_gpu *g)
{
	static uint8_t tv[256], tv14[256], dvi[128], dpm[256];
	struct edid_cta_opts otv = { 0, 1, 1, 1, 1, "ANV TV" }, o14 = { 0, 1, 0, 1, 1, "ANV TV14" };
	struct edid_cta_opts odp = { 1, 0, 0, 1, 1, "ANV DP" };
	struct anv_cta_sink s, s14, sdvi, sdp;
	struct anv_mode m2160p60, m2160p30, m720;
	struct anv_output outs[8];
	struct anv_disp_head_debug hd;
	struct anv_surface sf = {};
	uint32_t nout = 0, hdmiOut = 0, dpOut = 0, n;
	uint8_t f[17], v[9], eld[0x60];
	int aspect, r, w0;

	printf("# --- HDMI: InfoFrames, SCDC, audio (anv_cta.c, anv_disp.c) ---\n");
	edid_tests();
	edid_synth_cta(tv, &otv);
	edid_synth_cta(tv14, &o14);
	edid_synth(dvi, 1, 0, "ANV DVI");
	edid_synth_cta(dpm, &odp);
	anv_cta_vic_mode(97, &m2160p60);
	anv_cta_vic_mode(95, &m2160p30);
	anv_cta_vic_mode(4, &m720);

	/* ---- the EDIDs and the packets ---- */
	r = anv_cta_parse(tv, sizeof(tv), &s);
	anv_cta_parse(tv14, sizeof(tv14), &s14);
	anv_cta_parse(dvi, sizeof(dvi), &sdvi);
	anv_cta_parse(dpm, sizeof(dpm), &sdp);
	CHECK(!r && s.hdmi && s.hf && s.scdc && s.hf_max_tmds_khz == 600000 && s.vsdb_max_tmds_khz == 340000 && s.qs &&
	      s.supports_ai && s.latency && s.video_latency == 21 && s.audio_latency == 11 && s.nhdmi_vic == 1 &&
	      s.hdmi_vic[0] == 1 && s.phys_addr == 0x1000 && s.nvic == 5 && s.vic[0] == 16 && s.nsad == 1 &&
	      s.speaker == 1 && s.basic_audio && s.colorimetry == 0x80 && !strcmp(s.name, "ANV TV") &&
	      s14.hdmi && !s14.hf && !sdvi.hdmi && !sdvi.cta && sdvi.edid && !sdp.hdmi && sdp.nsad == 1,
	      "EDIDs: the HDMI 2.0 TV (HDMI VSDB: physical address 1.0.0.0, AI, 340 MHz, latencies 21/11, HDMI_VIC 1; HF-VSDB: "
	      "600 MHz, SCDC; QS; 5 VICs, one LPCM SAD, FL/FR, BT2020RGB; \"%s\"), the HDMI 1.4 one (no HF-VSDB), a DVI monitor "
	      "(no CTA block), a DP monitor with audio (no HDMI VSDB)", s.name);
	CHECK(anv_cta_vic(&s, &m1080, &aspect) == 16 && aspect == ANV_ASPECT_16_9 && anv_cta_vic(&s, &m2160p60, 0) == 97 &&
	      anv_cta_vic(&s, &m2160p30, 0) == 95 && anv_cta_hdmi_vic(95) == 1 && anv_cta_vic(&s, &m720, 0) == 4 &&
	      m2160p60.pclk_khz == 594000 && m2160p60.h_total == 4400 && m2160p60.v_total == 2250,
	      "VICs from the modes: 1920x1080 60 Hz = 16 (16:9), 3840x2160 60 Hz = 97 (594 MHz, 4400 x 2250), 30 Hz = 95 "
	      "(HDMI_VIC 1), 1280x720 60 Hz = 4");
	n = anv_cta_avi(&s, &m1080, f);
	CHECK(n == 17 && !memcmp(f, avi_1080p60, 17),
	      "AVI InfoFrame, 1920x1080 60 Hz: 82 02 0D 9F 10 28 88 10 00... (RGB, 16:9, IT content, full range, VIC 16)");
	anv_cta_avi(&s, &m2160p60, f);
	r = anv_cta_vsi(&s, &m2160p60, v);
	CHECK(!memcmp(f, avi_2160p60, 17) && r == 0,
	      "AVI InfoFrame, 3840x2160 60 Hz to the HDMI 2.0 sink: 82 02 0D 4E 10 28 88 61 (VIC 97), no HDMI VSI");
	anv_cta_avi(&s14, &m2160p30, f);
	r = anv_cta_vsi(&s14, &m2160p30, v);
	CHECK(!memcmp(f, avi_2160p30_14, 17) && r == 9 && !memcmp(v, vsi_2160p30, 9) && !anv_cta_vsi(&s, &m2160p30, v),
	      "3840x2160 30 Hz to the HDMI 1.4 sink: AVI VIC 0 and the HDMI VSI 81 01 05 49 03 0C 00 20 01 (HDMI_VIC 1); to the "
	      "HDMI 2.0 sink no VSI (VIC 95 in the AVI)");
	n = anv_cta_eld(&s, 0, 2, eld, sizeof(eld));
	CHECK(n == 32 && !memcmp(eld, eld_tv, 32) && !anv_cta_eld(&sdvi, 0, 2, eld, sizeof(eld)),
	      "ELD for the TV: version 2, 7 baseline dwords, \"ANV TV\", one LPCM SAD, HDMI, S_AI, audio delay 20 ms, FL/FR "
	      "(32 bytes); none for the DVI monitor");
	CHECK(anv_cta_tmds_max_khz(&s, 600000) == 600000 && anv_cta_tmds_max_khz(&s14, 600000) == 340000 &&
	      anv_cta_tmds_max_khz(&sdvi, 600000) == 165000 && !anv_cta_limited(&s, &m1080),
	      "TMDS limits: HDMI 2.0 with SCDC 600 MHz, HDMI 1.4 340 MHz, DVI 165 MHz; full range to a sink with QS");

	/* ---- on the fake: the HDMI connector ---- */
	for (int h = 0; h < 4; h++)
		anv_disp_off(dev, h);
	anv_disp_outputs(dev, outs, 8, &nout);
	for (uint32_t i = 0; i < nout; i++) {
		if (outs[i].type == ANV_OUT_HDMI)
			hdmiOut = outs[i].index;
		if (outs[i].type == ANV_OUT_DP)
			dpOut = outs[i].index;
	}
	fake_disp_sink(1, 1, tv, sizeof(tv), NULL, 0);
	fake_disp_scdc(1, 1);
	{
		uint8_t buf[512];
		uint32_t len = 0;
		anv_disp_detect(dev, hdmiOut);
		anv_disp_edid(dev, hdmiOut, buf, sizeof(buf), &len);
	}
	r = light(dev, 1, hdmiOut, &m1080, &sf);
	anv_disp_debug_head(dev, 1, &hd);
	{
		const uint8_t *sc = fake_disp_scdc_regs(1, &w0);
		const uint8_t *el = hd.sor >= 0 ? fake_disp_eld(hd.sor, 1) : NULL;
		uint32_t scr = hd.sor >= 0 ? fake_reg_get(g, 0x61c5bc + hd.sor * 0x800) & 3 : 9;
		CHECK(!r && hd.hdmi && hd.audio && !hd.scrambled && !hd.limited && avi_regs_are(g, 1, avi_1080p60) &&
		      !(fake_reg_get(g, 0x690100 + 0x400) & 1) && hdmi_ctrl(g, 1) == (0x40000000u | 6u << 16 | 56u) &&
		      sc[0x20] == 0 && sc[0x02] == 1 && scr == 0 && el && !memcmp(el, eld_tv, 32) &&
		      (hda_ctl(g, hd.sor, 1) & 0x80000003u) == 0x80000003u,
		      "1920x1080 60 Hz on the HDMI connector (SOR%d): the AVI InfoFrame registers hold 82 02 0D 9F 10 28 88 10 and are "
		      "on, no VSI; HDMI_CTRL on with 6 audio/control packets per line and rekey 56; SCDC: Source_Version 1, "
		      "TMDS_Config 0 (no scrambling at 148.5 MHz), the SOR's scrambling bits 0; the ELD in the HDA registers, the "
		      "pin present and the ELD valid (%#x)", hd.sor, hda_ctl(g, hd.sor, 1));
	}
	unlight(dev, 1, &sf);
	anv_disp_debug_head(dev, 1, &hd);
	r = anv_disp_mode_valid(dev, hdmiOut, &m2160p60);
	{
		int rl = light(dev, 1, hdmiOut, &m2160p60, &sf);
		struct anv_disp_head_debug hd4;
		anv_disp_debug_head(dev, 1, &hd4);
		const uint8_t *sc = fake_disp_scdc_regs(1, NULL);
		uint32_t scr = hd4.sor >= 0 ? fake_reg_get(g, 0x61c5bc + hd4.sor * 0x800) & 3 : 9;
		CHECK(!r && !rl && hd4.scrambled && sc[0x20] == 0x03 && sc[0x21] == 1 && scr == 3 &&
		      avi_regs_are(g, 1, avi_2160p60) && hdmi_ctrl(g, 1) == (0x40000000u | 15u << 16 | 56u),
		      "3840x2160 60 Hz (594 MHz) to the HDMI 2.0 sink: allowed (its HF-VSDB says 600 MHz and SCDC); SCDC "
		      "TMDS_Config = 3 (scrambling, 1/40 clock ratio) before the link comes up, the sink reports the scrambled "
		      "link; gm200's SOR scrambling bits 3; AVI VIC 97; 15 packets per line");
		unlight(dev, 1, &sf);
		CHECK(fake_disp_scdc_regs(1, NULL)[0x20] == 0 && !(hdmi_ctrl(g, 1) & 0x40000000u) &&
		      !(fake_reg_get(g, 0x690000 + 0x400) & 1) && !(hda_ctl(g, hd4.sor, 1) & 3),
		      "the head off: the ELD withdrawn (pin not present, ELD not valid), HDMI_CTRL and the AVI InfoFrame off, the "
		      "sink told the link is not scrambled any more");
	}

	/* the HDMI 1.4 sink: 4K60 refused, 4K30 with the VSI */
	fake_disp_sink(1, 1, tv14, sizeof(tv14), NULL, 0);
	fake_disp_scdc(1, 0);
	{
		uint8_t buf[512];
		uint32_t len = 0;
		anv_disp_edid(dev, hdmiOut, buf, sizeof(buf), &len);
	}
	r = anv_disp_mode_valid(dev, hdmiOut, &m2160p60);
	{
		int rl = light(dev, 1, hdmiOut, &m2160p30, &sf);
		CHECK(r == -34 && !rl && avi_regs_are(g, 1, avi_2160p30_14) && vsi_regs_are(g, 1, vsi_2160p30),
		      "the HDMI 1.4 sink: 3840x2160 60 Hz refused (594 MHz above its 340, %d); 3840x2160 30 Hz lit with AVI VIC 0 "
		      "and the HDMI VSI (HDMI_VIC 1) in the vendor InfoFrame registers", r);
		unlight(dev, 1, &sf);
	}

	/* a DVI monitor on the HDMI connector */
	fake_disp_sink(1, 1, dvi, sizeof(dvi), NULL, 0);
	{
		uint8_t buf[512];
		uint32_t len = 0;
		anv_disp_edid(dev, hdmiOut, buf, sizeof(buf), &len);
	}
	r = light(dev, 1, hdmiOut, &m1080, &sf);
	anv_disp_debug_head(dev, 1, &hd);
	CHECK(!r && !hd.hdmi && !hd.audio && !(hdmi_ctrl(g, 1) & 0x40000000u) && !(fake_reg_get(g, 0x690000 + 0x400) & 1) &&
	      (hd.sor < 0 || !(hda_ctl(g, hd.sor, 1) & 1)) && anv_disp_mode_valid(dev, hdmiOut, &m2160p30) == -34,
	      "a DVI monitor on the HDMI connector stays DVI: lit at 1920x1080 without HDMI_CTRL, InfoFrames or an ELD; "
	      "3840x2160 30 Hz (297 MHz) refused (single-link DVI: 165 MHz)");
	unlight(dev, 1, &sf);

	/* limited range: the TV without QS at a CE format */
	{
		struct edid_cta_opts onq = otv;
		uint8_t tvnq[256], buf[512];
		uint32_t len = 0, e0 = 0, e1023 = 0;
		onq.qs = 0;
		edid_synth_cta(tvnq, &onq);
		fake_disp_sink(1, 1, tvnq, sizeof(tvnq), NULL, 0);
		fake_disp_scdc(1, 1);
		anv_disp_edid(dev, hdmiOut, buf, sizeof(buf), &len);
		anv_disp_gamma(dev, 1, 0, 0, 0, NULL);		/* identity */
		r = light(dev, 1, hdmiOut, &m1080, &sf);
		anv_disp_debug_head(dev, 1, &hd);
		if (hd.lut) {
			memcpy(&e0, hd.lut, 4);
			memcpy(&e1023, (const uint8_t *)hd.lut + 1023 * 8, 4);
		}
		CHECK(!r && hd.limited && e0 == 0x64006400u && e1023 == 0x9af89af8u &&
		      (fake_reg_get(g, 0x69000c + 0x400) >> 24) == 0x80,
		      "the TV without QS at VIC 16: limited-range RGB, the output LUT compresses black to 16 (%#x) and white to 235 "
		      "(%#x) of 255; the AVI InfoFrame says the default range (PB3 0x80)", e0, e1023);
		unlight(dev, 1, &sf);
	}

	/* hot-plug: the ELD goes with the display and comes back with it */
	{
		uint8_t buf[512];
		uint32_t len = 0;
		int sor;
		fake_disp_sink(1, 1, tv, sizeof(tv), NULL, 0);
		fake_disp_scdc(1, 1);
		anv_disp_edid(dev, hdmiOut, buf, sizeof(buf), &len);
		light(dev, 1, hdmiOut, &m1080, &sf);
		anv_disp_debug_head(dev, 1, &hd);
		sor = hd.sor;
		int before = sor >= 0 && (hda_ctl(g, sor, 1) & 3) == 3;
		fake_disp_hotplug(1, 0);
		int gone = anv_disp_detect(dev, hdmiOut);
		unlight(dev, 1, &sf);				/* what the kext does for a display that went away */
		int off = sor >= 0 && !(hda_ctl(g, sor, 1) & 3);
		fake_disp_hotplug(1, 1);
		int back = anv_disp_detect(dev, hdmiOut);
		anv_disp_edid(dev, hdmiOut, buf, sizeof(buf), &len);
		light(dev, 1, hdmiOut, &m1080, &sf);
		anv_disp_debug_head(dev, 1, &hd);
		int again = hd.sor >= 0 && (hda_ctl(g, hd.sor, 1) & 3) == 3 && hd.audio;
		CHECK(before && gone == 0 && off && back == 1 && again,
		      "hot-plug: lit with audio (pin present, ELD valid); unplugged and taken offline: the pin not present, the "
		      "ELD not valid; plugged again and lit: the ELD back");
		unlight(dev, 1, &sf);
	}

	/* DP audio */
	{
		uint8_t buf[512];
		uint32_t len = 0;
		fake_disp_sink(0, 1, dpm, sizeof(dpm), dpcd, sizeof(dpcd));
		anv_disp_edid(dev, dpOut, buf, sizeof(buf), &len);
		r = light(dev, 0, dpOut, &m1080, &sf);
		anv_disp_debug_head(dev, 0, &hd);
		const uint8_t *el = hd.sor >= 0 ? fake_disp_eld(hd.sor, 0) : NULL;
		CHECK(!r && hd.audio && !hd.hdmi && el && el[5] == (1 << 4 | 1 << 2) && el[6] == 0 &&
		      (fake_reg_get(g, 0x616618) & 1) && (hda_ctl(g, hd.sor, 0) & 3) == 3,
		      "a DP monitor with audio: its ELD (connection type DP) in the HDA registers, DP audio enabled on the head, the "
		      "pin present");
		unlight(dev, 0, &sf);
		CHECK(!(fake_reg_get(g, 0x616618) & 1) && !(hda_ctl(g, hd.sor, 0) & 3),
		      "and turned off with the head: DP audio off, the pin not present");
	}
	fake_disp_sink(0, 1, dvi, 128, dpcd, sizeof(dpcd));
	fake_disp_sink(1, 1, dvi, 128, NULL, 0);
	fake_disp_scdc(1, 0);
}
