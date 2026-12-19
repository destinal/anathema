/* SPDX-License-Identifier: MIT */
/*
 * anv_cta.c: see anv_cta.h. No libc: built into anv-nvkm.o (freestanding) and the host tests alike.
 */
#include "anv_cta.h"

static void zero(void *p, uint32_t n) { uint8_t *b = p; while (n--) *b++ = 0; }

/* ---- the VIC table (CTA-861: the progressive formats a GM20x head can show; interlaced and pixel-repeated
 * formats are left out). Front porch, sync width and back porch per axis; "pos": both syncs positive. */
struct vic_t {
	uint8_t vic, aspect;
	uint32_t khz;
	uint16_t ha, hfp, hs, hbp, va, vfp, vs, vbp;
	uint8_t pos;
};
static const struct vic_t vics[] = {
	{ 1, ANV_ASPECT_4_3, 25200, 640, 16, 96, 48, 480, 10, 2, 33, 0 },
	{ 2, ANV_ASPECT_4_3, 27027, 720, 16, 62, 60, 480, 9, 6, 30, 0 },
	{ 3, ANV_ASPECT_16_9, 27027, 720, 16, 62, 60, 480, 9, 6, 30, 0 },
	{ 4, ANV_ASPECT_16_9, 74250, 1280, 110, 40, 220, 720, 5, 5, 20, 1 },
	{ 16, ANV_ASPECT_16_9, 148500, 1920, 88, 44, 148, 1080, 4, 5, 36, 1 },
	{ 17, ANV_ASPECT_4_3, 27000, 720, 12, 64, 68, 576, 5, 5, 39, 0 },
	{ 18, ANV_ASPECT_16_9, 27000, 720, 12, 64, 68, 576, 5, 5, 39, 0 },
	{ 19, ANV_ASPECT_16_9, 74250, 1280, 440, 40, 220, 720, 5, 5, 20, 1 },
	{ 31, ANV_ASPECT_16_9, 148500, 1920, 528, 44, 148, 1080, 4, 5, 36, 1 },
	{ 32, ANV_ASPECT_16_9, 74250, 1920, 638, 44, 148, 1080, 4, 5, 36, 1 },
	{ 33, ANV_ASPECT_16_9, 74250, 1920, 528, 44, 148, 1080, 4, 5, 36, 1 },
	{ 34, ANV_ASPECT_16_9, 74250, 1920, 88, 44, 148, 1080, 4, 5, 36, 1 },
	{ 60, ANV_ASPECT_16_9, 59400, 1280, 1760, 40, 220, 720, 5, 5, 20, 1 },
	{ 61, ANV_ASPECT_16_9, 74250, 1280, 2420, 40, 220, 720, 5, 5, 20, 1 },
	{ 62, ANV_ASPECT_16_9, 74250, 1280, 1760, 40, 220, 720, 5, 5, 20, 1 },
	{ 63, ANV_ASPECT_16_9, 297000, 1920, 88, 44, 148, 1080, 4, 5, 36, 1 },
	{ 64, ANV_ASPECT_16_9, 297000, 1920, 528, 44, 148, 1080, 4, 5, 36, 1 },
	{ 93, ANV_ASPECT_16_9, 297000, 3840, 1276, 88, 296, 2160, 8, 10, 72, 1 },
	{ 94, ANV_ASPECT_16_9, 297000, 3840, 1056, 88, 296, 2160, 8, 10, 72, 1 },
	{ 95, ANV_ASPECT_16_9, 297000, 3840, 176, 88, 296, 2160, 8, 10, 72, 1 },
	{ 96, ANV_ASPECT_16_9, 594000, 3840, 1056, 88, 296, 2160, 8, 10, 72, 1 },
	{ 97, ANV_ASPECT_16_9, 594000, 3840, 176, 88, 296, 2160, 8, 10, 72, 1 },
	{ 98, ANV_ASPECT_256_135, 297000, 4096, 1020, 88, 296, 2160, 8, 10, 72, 1 },
	{ 99, ANV_ASPECT_256_135, 297000, 4096, 968, 88, 128, 2160, 8, 10, 72, 1 },
	{ 100, ANV_ASPECT_256_135, 297000, 4096, 88, 88, 128, 2160, 8, 10, 72, 1 },
	{ 101, ANV_ASPECT_256_135, 594000, 4096, 968, 88, 128, 2160, 8, 10, 72, 1 },
	{ 102, ANV_ASPECT_256_135, 594000, 4096, 88, 88, 128, 2160, 8, 10, 72, 1 },
	{ 103, ANV_ASPECT_64_27, 297000, 3840, 1276, 88, 296, 2160, 8, 10, 72, 1 },
	{ 104, ANV_ASPECT_64_27, 297000, 3840, 1056, 88, 296, 2160, 8, 10, 72, 1 },
	{ 105, ANV_ASPECT_64_27, 297000, 3840, 176, 88, 296, 2160, 8, 10, 72, 1 },
	{ 106, ANV_ASPECT_64_27, 594000, 3840, 1056, 88, 296, 2160, 8, 10, 72, 1 },
	{ 107, ANV_ASPECT_64_27, 594000, 3840, 176, 88, 296, 2160, 8, 10, 72, 1 },
};
#define NVICS (sizeof(vics) / sizeof(vics[0]))

static const struct vic_t *vic_find(int vic)
{
	for (uint32_t i = 0; i < NVICS; i++)
		if (vics[i].vic == vic)
			return &vics[i];
	return 0;
}

static void vic_to_mode(const struct vic_t *v, struct anv_mode *m)
{
	uint64_t t;
	zero(m, sizeof(*m));
	m->pclk_khz = v->khz;
	m->h_active = v->ha;
	m->h_sync_start = v->ha + v->hfp;
	m->h_sync_end = m->h_sync_start + v->hs;
	m->h_total = m->h_sync_end + v->hbp;
	m->v_active = v->va;
	m->v_sync_start = v->va + v->vfp;
	m->v_sync_end = m->v_sync_start + v->vs;
	m->v_total = m->v_sync_end + v->vbp;
	m->h_sync_pos = m->v_sync_pos = v->pos;
	t = (uint64_t)m->h_total * m->v_total;
	m->refresh_mhz = t ? (uint32_t)((uint64_t)m->pclk_khz * 1000000ULL / t) : 0;
}

int anv_cta_vic_mode(int vic, struct anv_mode *m)
{
	const struct vic_t *v = vic_find(vic);
	if (!v)
		return -1;
	vic_to_mode(v, m);
	return 0;
}

int anv_cta_hdmi_vic(int vic)
{
	switch (vic) {
	case 95: return 1;		/* 3840x2160 30 Hz */
	case 94: return 2;		/* 25 Hz */
	case 93: return 3;		/* 24 Hz */
	case 98: return 4;		/* 4096x2160 24 Hz */
	default: return 0;
	}
}

static int sink_lists(const struct anv_cta_sink *s, int vic)
{
	for (uint32_t i = 0; s && i < s->nvic; i++)
		if (s->vic[i] == vic)
			return 1;
	return 0;
}

static int timing_is(const struct vic_t *v, const struct anv_mode *m)
{
	struct anv_mode t;
	uint64_t lo, hi;
	vic_to_mode(v, &t);
	if (m->h_active != t.h_active || m->h_sync_start != t.h_sync_start || m->h_sync_end != t.h_sync_end ||
	    m->h_total != t.h_total || m->v_active != t.v_active || m->v_sync_start != t.v_sync_start ||
	    m->v_sync_end != t.v_sync_end || m->v_total != t.v_total || m->interlaced)
		return 0;
	lo = (uint64_t)t.pclk_khz * 995 / 1000;
	hi = (uint64_t)t.pclk_khz * 1005 / 1000;
	return m->pclk_khz >= lo && m->pclk_khz <= hi;
}

int anv_cta_vic(const struct anv_cta_sink *s, const struct anv_mode *m, int *aspect)
{
	const struct vic_t *first = 0, *listed = 0;
	for (uint32_t i = 0; i < NVICS; i++) {
		if (!timing_is(&vics[i], m))
			continue;
		if (!first)
			first = &vics[i];
		if (!listed && sink_lists(s, vics[i].vic))
			listed = &vics[i];
	}
	if (listed)
		first = listed;
	if (aspect)
		*aspect = first ? first->aspect : ANV_ASPECT_NONE;
	return first ? first->vic : 0;
}

/* ---- the EDID ---- */
static int block_ok(const uint8_t *b)
{
	uint8_t sum = 0;
	for (int i = 0; i < 128; i++)
		sum += b[i];
	return sum == 0;
}

static void parse_vsdb_hdmi(struct anv_cta_sink *s, const uint8_t *p, uint32_t len)
{
	uint32_t i = 9;
	s->hdmi = 1;
	if (len >= 5)
		s->phys_addr = (uint16_t)(p[4] << 8 | p[5]);
	if (len >= 6)
		s->supports_ai = (p[6] >> 7) & 1;
	if (len >= 7)
		s->vsdb_max_tmds_khz = (uint32_t)p[7] * 5000;
	if (len < 8)
		return;
	if (p[8] & 0x80) {			/* Latency_Fields_Present */
		if (len >= 10) {
			s->latency = 1;
			s->video_latency = p[9];
			s->audio_latency = p[10];
		}
		i = 11;
		if (p[8] & 0x40)		/* I_Latency_Fields_Present */
			i += 2;
	}
	if ((p[8] & 0x20) && i + 1 <= len) {	/* HDMI_Video_present: flags, then HDMI_VIC_LEN 7:5 | HDMI_3D_LEN */
		uint32_t n = p[i + 1] >> 5;
		for (uint32_t k = 0; k < n && i + 2 + k <= len && s->nhdmi_vic < 8; k++)
			s->hdmi_vic[s->nhdmi_vic++] = p[i + 2 + k];
	}
}

static void parse_hf(struct anv_cta_sink *s, const uint8_t *p, uint32_t len)
{
	/* p[4] version, p[5] Max_TMDS_Character_Rate (5 MHz units, 0: 340 MHz at most), p[6] flags */
	s->hf = 1;
	if (len >= 5)
		s->hf_max_tmds_khz = (uint32_t)p[5] * 5000;
	if (len >= 6) {
		s->scdc = (p[6] >> 7) & 1;
		s->rr = (p[6] >> 6) & 1;
		s->lte_340_scramble = (p[6] >> 3) & 1;
	}
}

static void parse_cta(struct anv_cta_sink *s, const uint8_t *x)
{
	uint32_t d = x[2], i;
	s->cta = 1;
	if (x[1] >= 2) {
		s->underscan |= (x[3] >> 7) & 1;
		s->basic_audio |= (x[3] >> 6) & 1;
		s->ycbcr444 |= (x[3] >> 5) & 1;
		s->ycbcr422 |= (x[3] >> 4) & 1;
	}
	if (d < 4 || d > 127)
		d = 4;				/* no data blocks */
	for (i = 4; i < d;) {
		const uint8_t *p = x + i;
		uint32_t tag = p[0] >> 5, len = p[0] & 0x1f, k;
		if (i + 1 + len > d)
			break;
		switch (tag) {
		case 1:				/* audio: Short Audio Descriptors */
			for (k = 0; k + 3 <= len && s->nsad < ANV_CTA_MAX_SADS; k += 3) {
				s->sad[s->nsad][0] = p[1 + k];
				s->sad[s->nsad][1] = p[2 + k];
				s->sad[s->nsad][2] = p[3 + k];
				s->nsad++;
			}
			break;
		case 2:				/* video: Short Video Descriptors */
			for (k = 1; k <= len && s->nvic < ANV_CTA_MAX_VICS; k++) {
				uint8_t b = p[k], vic = b;
				if (b >= 129 && b <= 192)
					vic = b & 0x7f;		/* a native VIC 1-64 */
				if (vic && b != 128 && b < 254)
					s->vic[s->nvic++] = vic;
			}
			break;
		case 3:				/* vendor-specific: by IEEE OUI, little-endian */
			if (len >= 3 && p[1] == 0x03 && p[2] == 0x0c && p[3] == 0x00)
				parse_vsdb_hdmi(s, p, len);
			else if (len >= 3 && p[1] == 0xd8 && p[2] == 0x5d && p[3] == 0xc4)
				parse_hf(s, p, len);
			break;
		case 4:				/* speaker allocation */
			if (len >= 1)
				s->speaker = p[1];
			break;
		case 7:				/* extended tag */
			if (len >= 2 && p[1] == 0x00) {		/* Video Capability */
				s->vcdb = 1;
				s->qy = (p[2] >> 7) & 1;
				s->qs = (p[2] >> 6) & 1;
			} else if (len >= 2 && p[1] == 0x05) {	/* Colorimetry */
				s->colorimetry = p[2];
			} else if (len >= 4 && p[1] == 0x79) {	/* HDMI Forum SCDB: the HF-VSDB's fields at the same offsets */
				parse_hf(s, p, len);
			}
			break;
		}
		i += 1 + len;
	}
}

int anv_cta_parse(const uint8_t *e, uint32_t len, struct anv_cta_sink *s)
{
	static const uint8_t hdr[8] = { 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00 };
	zero(s, sizeof(*s));
	if (!e || len < 128 || !block_ok(e))
		return -1;
	for (int i = 0; i < 8; i++)
		if (e[i] != hdr[i])
			return -1;
	s->edid = 1;
	s->vendor[0] = e[8];
	s->vendor[1] = e[9];
	s->product[0] = e[10];
	s->product[1] = e[11];
	for (int i = 0; i < 4; i++) {
		const uint8_t *dsc = e + 54 + 18 * i;
		if (dsc[0] || dsc[1] || dsc[3] != 0xfc)
			continue;
		int k = 0;
		for (; k < 13 && dsc[5 + k] != 0x0a; k++)
			s->name[k] = (char)dsc[5 + k];
		while (k && s->name[k - 1] == ' ')
			k--;
		s->name[k] = 0;
	}
	for (uint32_t b = 128; b + 128 <= len; b += 128)
		if (e[b] == 0x02 && block_ok(e + b))
			parse_cta(s, e + b);
	return 0;
}

/* ---- InfoFrames ---- */
static void checksum(uint8_t *f, uint32_t n)
{
	uint8_t sum = 0;
	f[3] = 0;
	for (uint32_t i = 0; i < n; i++)
		sum += f[i];
	f[3] = (uint8_t)(0x100 - sum);
}

int anv_cta_limited(const struct anv_cta_sink *s, const struct anv_mode *m)
{
	int vic;
	if (!s || !s->hdmi || s->qs)
		return 0;
	vic = anv_cta_vic(s, m, 0);
	return vic > 1;				/* a CE format: limited range by default; VIC 1 and IT formats: full */
}

/* the HDMI_VIC m is sent as to s, 0 none (a CTA VIC in the AVI InfoFrame instead) */
static int hdmi_vic_for(const struct anv_cta_sink *s, const struct anv_mode *m)
{
	int vic = anv_cta_vic(s, m, 0);
	return s && s->hdmi && !s->hf ? anv_cta_hdmi_vic(vic) : 0;
}

int anv_cta_avi(const struct anv_cta_sink *s, const struct anv_mode *m, uint8_t out[17])
{
	int aspect = ANV_ASPECT_NONE, vic = anv_cta_vic(s, m, &aspect), pa = 0;
	zero(out, 17);
	out[0] = 0x82;				/* AVI InfoFrame, version 2, 13 bytes */
	out[1] = 0x02;
	out[2] = 0x0d;
	if (hdmi_vic_for(s, m))
		vic = 0;			/* the format goes in the HDMI VSI */
	if (aspect == ANV_ASPECT_4_3)
		pa = 1;
	else if (aspect == ANV_ASPECT_16_9)
		pa = 2;
	else if (!vic && m->h_active * 9 == m->v_active * 16)
		pa = 2;
	else if (!vic && m->h_active * 3 == m->v_active * 4)
		pa = 1;
	/* PB1: Y = RGB (6:5), A0 = active format present (4) when an aspect is given, no bar/scan data */
	out[4] = pa ? 0x10 : 0x00;
	/* PB2: C = no data (RGB), M = picture aspect (5:4), R = same as the picture (8) */
	out[5] = (uint8_t)(pa << 4 | (pa ? 0x08 : 0x00));
	/* PB3: ITC = IT content (7), EC = 0, Q (3:2) = full if the sink takes a choice, else default; no scaling */
	out[6] = (uint8_t)(0x80 | (s && s->qs ? 0x08 : 0x00));
	/* PB4: VIC */
	out[7] = (uint8_t)(vic & 0x7f);
	/* PB5: YQ = limited (unused for RGB), CN = graphics, PR = no repetition */
	out[8] = 0x00;
	checksum(out, 17);
	return 17;
}

int anv_cta_vsi(const struct anv_cta_sink *s, const struct anv_mode *m, uint8_t out[9])
{
	int hv = hdmi_vic_for(s, m);
	zero(out, 9);
	if (!hv)
		return 0;
	out[0] = 0x81;				/* vendor-specific, version 1, 5 bytes */
	out[1] = 0x01;
	out[2] = 0x05;
	out[4] = 0x03;				/* IEEE OUI 00-0C-03, little-endian */
	out[5] = 0x0c;
	out[6] = 0x00;
	out[7] = 0x20;				/* HDMI_Video_Format 001: an extended resolution format follows */
	out[8] = (uint8_t)hv;
	checksum(out, 9);
	return 9;
}

uint32_t anv_cta_tmds_max_khz(const struct anv_cta_sink *s, uint32_t hw)
{
	uint32_t max;
	if (!s || !s->hdmi)
		return hw < 165000 ? hw : 165000;
	max = 340000;
	if (s->vsdb_max_tmds_khz && s->vsdb_max_tmds_khz < max)
		max = s->vsdb_max_tmds_khz;
	if (s->hf && s->scdc && s->hf_max_tmds_khz > 340000)
		max = s->hf_max_tmds_khz;
	return max < hw ? max : hw;
}

int anv_cta_audio(const struct anv_cta_sink *s) { return s && (s->basic_audio || s->nsad); }

int anv_cta_eld(const struct anv_cta_sink *s, int dp, uint64_t port_id, uint8_t *out, uint32_t max)
{
	uint32_t mnl = 0, nsad, base, total;
	if (!anv_cta_audio(s) || max < 20)
		return 0;
	while (s->name[mnl] && mnl < 13)
		mnl++;
	nsad = s->nsad;
	/* what fits: 4 header bytes, 16 fixed baseline bytes, the name, 3 per SAD */
	while (nsad && 20 + mnl + 3 * nsad > max)
		nsad--;
	if (20 + mnl > max)
		mnl = 0;
	base = 16 + mnl + 3 * nsad;		/* the baseline block, from byte 4 */
	total = 4 + ((base + 3) & ~3u);
	if (total > max)
		return 0;
	zero(out, total);
	out[0] = 2 << 3;			/* ELD_Ver 2 */
	out[2] = (uint8_t)((base + 3) / 4);	/* Baseline_ELD_Len, dwords */
	out[4] = (uint8_t)(3 << 5 | mnl);	/* CEA_EDID_Ver 3 (CEA-861-B or later), MNL */
	out[5] = (uint8_t)(nsad << 4 | (dp ? 1 : 0) << 2 | (s->supports_ai ? 1 : 0) << 1);
	if (!dp && s->latency && s->video_latency && s->audio_latency && s->video_latency != 255 &&
	    s->audio_latency != 255 && s->video_latency > s->audio_latency) {
		/* Aud_Synch_Delay, 2 ms units, up to 500 ms: how much later the picture comes out than the sound */
		uint32_t ms = (uint32_t)(s->video_latency - s->audio_latency) * 2;
		out[6] = (uint8_t)(ms > 500 ? 250 : ms / 2);
	}
	out[7] = s->speaker ? s->speaker : (nsad || s->basic_audio ? 0x01 : 0x00);	/* FL/FR at least */
	for (int i = 0; i < 8; i++)
		out[8 + i] = (uint8_t)(port_id >> (8 * i));
	out[16] = s->vendor[0];
	out[17] = s->vendor[1];
	out[18] = s->product[0];
	out[19] = s->product[1];
	for (uint32_t i = 0; i < mnl; i++)
		out[20 + i] = (uint8_t)s->name[i];
	for (uint32_t i = 0; i < nsad; i++) {
		out[20 + mnl + i * 3 + 0] = s->sad[i][0];
		out[20 + mnl + i * 3 + 1] = s->sad[i][1];
		out[20 + mnl + i * 3 + 2] = s->sad[i][2];
	}
	return (int)total;
}
