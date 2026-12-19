/* SPDX-License-Identifier: MIT */
/*
 * anv_cta.h: what an HDMI (or DisplayPort) sink's EDID says about HDMI signalling, quantization and audio, and the
 * packets made from it: the AVI InfoFrame, the HDMI vendor-specific InfoFrame (4K formats to HDMI 1.4 sinks), the HDA
 * ELD, and the TMDS limits (scrambling above 340 MHz only with SCDC). Plain C with no Linux, nvkm or Apple header:
 * glue/anv_disp.c uses it for mode sets, the kext (edid.cpp) for the modes a sink lists only by VIC, the host tests
 * directly. Part of the kext interface (glue/anv.exports).
 *
 * Written from the public layouts of CTA-861 (extension block, data blocks, Short Video/Audio Descriptors, Video
 * Capability and Colorimetry Data Blocks, the AVI InfoFrame and the VIC timing table), HDMI 1.4b (the HDMI
 * Vendor-Specific Data Block and InfoFrame, HDMI_VIC), HDMI 2.0 (the HDMI Forum VSDB) and the Intel HDA ELD; no DRM or
 * other GPL code was read. Where a choice is ours (what is sent when the specification leaves it open), it says so.
 */
#ifndef ANV_CTA_H
#define ANV_CTA_H
#include <stdint.h>
#include "anv_disp.h"

#ifdef __cplusplus
extern "C" {
#endif

#define ANV_CTA_MAX_VICS 64
#define ANV_CTA_MAX_SADS 16

struct anv_cta_sink {
	int edid;			/* the base block was valid */
	int cta;			/* a CTA-861 extension block was found */
	/* HDMI Vendor-Specific Data Block (IEEE OUI 00-0C-03): an HDMI sink; without it a DVI sink, sent no InfoFrame */
	int hdmi;
	uint16_t phys_addr;		/* its CEC physical address */
	int supports_ai;		/* ACP, ISRC1/2 (the ELD's S_AI) */
	uint32_t vsdb_max_tmds_khz;	/* Max_TMDS_Clock, 0: not given */
	int latency;			/* video/audio latency fields present */
	uint8_t video_latency, audio_latency;	/* as coded: (ms / 2) + 1, 0 unknown, 255 none */
	uint8_t hdmi_vic[8];		/* the HDMI_VICs it lists */
	uint32_t nhdmi_vic;
	/* HDMI Forum VSDB (OUI C4-5D-D8) or SCDB: an HDMI 2.0 sink */
	int hf;
	uint32_t hf_max_tmds_khz;	/* Max_TMDS_Character_Rate, 0: not above 340 MHz */
	int scdc;			/* SCDC_Present */
	int rr;				/* RR_Capable (read requests) */
	int lte_340_scramble;		/* scrambling below 340 Mcsc too */
	/* Video Capability Data Block */
	int vcdb, qs, qy;		/* RGB / YCC quantization range selectable */
	uint8_t colorimetry;		/* Colorimetry Data Block flags (xvYCC601 bit 0 ... BT2020RGB bit 7), 0: none */
	int ycbcr444, ycbcr422, underscan;
	int basic_audio;
	uint8_t vic[ANV_CTA_MAX_VICS];	/* Video Data Block (native flag stripped) */
	uint32_t nvic;
	uint8_t sad[ANV_CTA_MAX_SADS][3];	/* Audio Data Block Short Audio Descriptors */
	uint32_t nsad;
	uint8_t speaker;		/* Speaker Allocation Data Block, byte 1 */
	uint8_t vendor[2], product[2];	/* EDID bytes 8-9 and 10-11, as stored */
	char name[14];			/* monitor name descriptor, "" none */
};

/* 0: s describes the EDID (whatever it contains); -1: not a valid EDID base block (s is zeroed) */
int anv_cta_parse(const uint8_t *edid, uint32_t len, struct anv_cta_sink *s);

enum { ANV_ASPECT_NONE = 0, ANV_ASPECT_4_3 = 1, ANV_ASPECT_16_9 = 2, ANV_ASPECT_64_27 = 3, ANV_ASPECT_256_135 = 4 };
/* The CTA-861 VIC whose timing m has (pixel clock within 0.5%, so the 1000/1001 rates match too); where two VICs share
 * a timing and differ in aspect, the one the sink lists, else the 4:3 / 16:9 one. 0: none. s may be NULL. */
int anv_cta_vic(const struct anv_cta_sink *s, const struct anv_mode *m, int *aspect);
/* The timing of a VIC from the table (the progressive formats up to VIC 107 this driver can scan out). -1: not in it. */
int anv_cta_vic_mode(int vic, struct anv_mode *m);
/* The HDMI_VIC (1-4) of the four HDMI 1.4b extended-resolution formats (VIC 95, 94, 93, 98), 0 none */
int anv_cta_hdmi_vic(int vic);

/* The RGB quantization range the sink expects at m: 1 limited (a CE format, VIC > 1, to a sink that cannot be told
 * otherwise: no QS), 0 full. The display then compresses its output to 16-235 (glue: the output LUT). */
int anv_cta_limited(const struct anv_cta_sink *s, const struct anv_mode *m);
/* The AVI InfoFrame for RGB 4:4:4 at m: header (type 0x82, version 2, length 13), checksum, 13 bytes; 17 returned.
 * Quantization range full when QS says the sink takes it, else the default (Q = 0); the VIC (0 when the HDMI VSI
 * carries the format instead); picture aspect from the VIC (else from the active size); active format = picture;
 * IT content, graphics (our choice: a desktop); no scan, bar or colorimetry data (RGB in the default colour space). */
int anv_cta_avi(const struct anv_cta_sink *s, const struct anv_mode *m, uint8_t out[17]);
/* The HDMI Vendor-Specific InfoFrame when m needs one for s: one of the four HDMI 1.4b 4K formats to a sink without
 * the HDMI Forum VSDB (which knows those formats only by HDMI_VIC); header (0x81, 1, 5), checksum, OUI, HDMI_VIC.
 * Returns its length (9) or 0 (none needed). */
int anv_cta_vsi(const struct anv_cta_sink *s, const struct anv_mode *m, uint8_t out[9]);
/* The highest TMDS character rate (kHz, 8 bits per colour: the pixel clock) to send s: DVI 165 MHz (single link);
 * HDMI 340 MHz or its VSDB's Max_TMDS_Clock if lower; an HDMI 2.0 sink with SCDC its Max_TMDS_Character_Rate (above
 * 340 MHz the link is scrambled at a 1/40 clock ratio, set over SCDC), at most hw_max_khz. */
uint32_t anv_cta_tmds_max_khz(const struct anv_cta_sink *s, uint32_t hw_max_khz);
/* whether s has audio (basic audio or a Short Audio Descriptor) */
int anv_cta_audio(const struct anv_cta_sink *s);
/* The HDA ELD (version 2, CEA-861 baseline) for s on a connection of type dp (else HDMI): header, monitor name, the
 * SADs that fit, speaker allocation, manufacturer and product, port_id, audio sync delay from the HDMI VSDB's
 * latencies. Returns its length (a multiple of 4, at most max) or 0 (no audio). */
int anv_cta_eld(const struct anv_cta_sink *s, int dp, uint64_t port_id, uint8_t *out, uint32_t max);

/* SCDC (HDMI 2.0) over the sink's DDC: I2C address and the registers used */
#define ANV_SCDC_ADDR		0x54
#define ANV_SCDC_SINK_VERSION	0x01
#define ANV_SCDC_SOURCE_VERSION	0x02
#define ANV_SCDC_TMDS_CONFIG	0x20	/* bit 0 Scrambling_Enable, bit 1 TMDS_Bit_Clock_Ratio (1/40) */
#define ANV_SCDC_SCRAMBLER_STATUS 0x21	/* bit 0 Scrambling_Status */

#ifdef __cplusplus
}
#endif
#endif
