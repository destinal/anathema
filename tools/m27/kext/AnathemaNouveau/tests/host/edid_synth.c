/* SPDX-License-Identifier: MIT */
/* Synthetic EDIDs for the host tests (our own bytes, built to the VESA E-EDID 1.4 structure and, for the CTA-861
 * extension, to the CTA-861 data block layout): see edid_synth.h. */
#include <string.h>
#include <stdint.h>
#include "edid_synth.h"

/* ---- a synthetic EDID: a 1920x1080 60 Hz panel ("ANV", our own vendor id) ---- */
void edid_dtd_1080p(uint8_t *d)
{
	/* 148.5 MHz; 1920 + 88 + 44 + 148 = 2200; 1080 + 4 + 5 + 36 = 1125; 531 x 298 mm; +h +v sync */
	static const uint8_t dtd[18] = { 0x02, 0x3a, 0x80, 0x18, 0x71, 0x38, 0x2d, 0x40, 0x58, 0x2c,
					 0x45, 0x00, 0x13, 0x2a, 0x21, 0x00, 0x00, 0x1e };
	memcpy(d, dtd, 18);
}

void edid_text(uint8_t *d, uint8_t tag, const char *s)
{
	size_t n = strlen(s);
	memset(d, 0, 18);
	d[3] = tag;
	memset(d + 5, ' ', 13);
	memcpy(d + 5, s, n > 13 ? 13 : n);
	if (n < 13)
		d[5 + n] = '\n';
}

void edid_checksum(uint8_t *b)
{
	uint8_t sum = 0;
	for (int i = 0; i < 127; i++)
		sum += b[i];
	b[127] = (uint8_t)-sum;
}

/* blocks: 1, or 2 with an (empty) CEA-861 extension; dp: video input DisplayPort, else HDMI-a */
unsigned edid_synth(uint8_t *e, int blocks, int dp, const char *name)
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


unsigned edid_synth_cta(uint8_t *e, const struct edid_cta_opts *o)
{
	uint8_t *x = e + 128;
	unsigned i = 4;
	edid_synth(e, 2, o->dp, o->name);
	memset(x, 0, 128);
	x[0] = 0x02;				/* CTA-861 extension, revision 3 */
	x[1] = 0x03;
	x[3] = (o->audio ? 0x40 : 0x00) | 0x01;	/* basic audio; one native DTD */
	x[i++] = 2 << 5 | (o->hf ? 5 : 4);	/* Video Data Block */
	x[i++] = 0x80 | 16;			/* VIC 16, native */
	x[i++] = 4;
	x[i++] = 93;
	x[i++] = 95;
	if (o->hf)
		x[i++] = 97;
	if (o->audio) {
		static const uint8_t ab[] = { 1 << 5 | 3, 0x09, 0x07, 0x07, 4 << 5 | 3, 0x01, 0x00, 0x00 };
		memcpy(x + i, ab, sizeof(ab));
		i += sizeof(ab);
	}
	if (o->hdmi) {
		static const uint8_t v[] = { 3 << 5 | 13, 0x03, 0x0c, 0x00, 0x10, 0x00, 0x80, 0x44, 0xa0, 0x15, 0x0b,
					     0x00, 0x20, 0x01 };
		memcpy(x + i, v, sizeof(v));
		i += sizeof(v);
	}
	if (o->hf) {
		static const uint8_t v[] = { 3 << 5 | 7, 0xd8, 0x5d, 0xc4, 0x01, 0x78, 0x80, 0x00 };
		memcpy(x + i, v, sizeof(v));
		i += sizeof(v);
	}
	x[i++] = 7 << 5 | 2;			/* Video Capability */
	x[i++] = 0x00;
	x[i++] = o->qs ? 0x40 : 0x00;
	x[i++] = 7 << 5 | 3;			/* Colorimetry */
	x[i++] = 0x05;
	x[i++] = 0x80;
	x[i++] = 0x00;
	x[2] = (uint8_t)i;
	edid_dtd_1080p(x + i);
	edid_checksum(x);
	return 256;
}
