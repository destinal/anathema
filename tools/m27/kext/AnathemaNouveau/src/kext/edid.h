// edid.h: display modes from an EDID (edid.cpp).
// SPDX-License-Identifier: MIT
#pragma once
#include <stdint.h>
#include "../../glue/anv_disp.h"

struct EdidInfo {
    uint32_t widthMM, heightMM;     // image size: the preferred timing's, else the base block's (cm * 10); 0 unknown
    int preferred;                  // index of the preferred mode in the list, -1 none
    char name[14];                  // monitor name descriptor, "" if none
};

// The first 128-byte block has the EDID header and a good checksum.
bool edid_valid(const uint8_t *e, uint32_t len);
// Detailed timings of the base block and of CTA-861 extension blocks, progressive only, then the CTA-861 timings of
// the VICs the Video Data Blocks list (the formats glue/anv_cta.h has), duplicates dropped, in EDID order (the first is
// the preferred timing). Returns how many were written to out (at most max).
uint32_t edid_modes(const uint8_t *e, uint32_t len, anv_mode *out, uint32_t max, EdidInfo *info);
// A few standard timings (VESA DMT 640x480, 800x600, 1024x768 at 60 Hz; CTA-861 1280x720 and 1920x1080 at 60 Hz)
// for a connected display that gives no usable EDID.
uint32_t edid_fallback_modes(anv_mode *out, uint32_t max);
uint32_t mode_refresh_mhz(const anv_mode *m);
