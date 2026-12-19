/* SPDX-License-Identifier: MIT */
/* Synthetic EDIDs for the host tests (edid_synth.c). */
#ifndef ANV_TEST_EDID_SYNTH_H
#define ANV_TEST_EDID_SYNTH_H
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif
void edid_dtd_1080p(uint8_t *d);
void edid_text(uint8_t *d, uint8_t tag, const char *s);
void edid_checksum(uint8_t *b);
/* a 1920x1080 60 Hz panel ("ANV"); blocks: 1, or 2 with an (empty) CEA-861 extension; dp: DisplayPort input, else
 * HDMI-a */
unsigned edid_synth(uint8_t *e, int blocks, int dp, const char *name);
/* a sink with a CTA-861 extension: Video Data Block (VIC 16 native, 4, 93, 95; 97 too with hf), with audio an Audio
 * Data Block (LPCM 2 channels, 32/44.1/48 kHz, 16/20/24 bits) and a Speaker Allocation Data Block (FL/FR); with hdmi
 * the HDMI VSDB (physical address 1.0.0.0, Supports_AI, Max_TMDS_Clock 340 MHz, latencies 40/20 ms, HDMI_VIC 1); with
 * hf the HDMI Forum VSDB (version 1, 600 MHz, SCDC_Present); a Video Capability Data Block (QS as given), a
 * Colorimetry Data Block (BT2020RGB); a 1920x1080 DTD. */
struct edid_cta_opts { int dp, hdmi, hf, qs, audio; const char *name; };
unsigned edid_synth_cta(uint8_t *e, const struct edid_cta_opts *o);
#ifdef __cplusplus
}
#endif
#endif
