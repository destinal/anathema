// edid.cpp: EDID 1.3/1.4 detailed timings (VESA E-EDID, CTA-861 extension blocks) as anv_mode.
// The descriptor decoding is AnathemaFB's (tools/m27/kext/AnathemaFB/edid.cpp on destinal/anathema
// agent/gpu-display-pipe, MIT, Anathema contributors), with nvkm's mode struct in place of FBMode; the fallback
// timings are the published VESA DMT and CTA-861 ones.
// SPDX-License-Identifier: MIT
#include <string.h>
#include "edid.h"
#include "../../glue/anv_cta.h"

bool edid_valid(const uint8_t *e, uint32_t len)
{
    static const uint8_t hdr[8] = { 0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0 };
    if (!e || len < 128 || memcmp(e, hdr, 8)) return false;
    uint8_t sum = 0;
    for (int i = 0; i < 128; i++) sum += e[i];
    return sum == 0;
}

uint32_t mode_refresh_mhz(const anv_mode *m)
{
    uint64_t t = (uint64_t)m->h_total * m->v_total;
    return t ? (uint32_t)((uint64_t)m->pclk_khz * 1000000ULL / t) : 0;
}

// One 18-byte detailed timing descriptor; mm: the image size it carries.
static bool dtd(const uint8_t *d, anv_mode *m, uint32_t *wmm, uint32_t *hmm)
{
    uint32_t pclk10k = d[0] | (d[1] << 8);
    if (!pclk10k) return false;          // a display descriptor, not a timing
    if (d[17] & 0x80) return false;      // interlaced: not offered
    uint32_t hA = d[2] | ((d[4] >> 4) << 8), hB = d[3] | ((d[4] & 0xf) << 8);
    uint32_t vA = d[5] | ((d[7] >> 4) << 8), vB = d[6] | ((d[7] & 0xf) << 8);
    uint32_t hSO = d[8] | (((d[11] >> 6) & 3) << 8), hSW = d[9] | (((d[11] >> 4) & 3) << 8);
    uint32_t vSO = (d[10] >> 4) | (((d[11] >> 2) & 3) << 4), vSW = (d[10] & 0xf) | ((d[11] & 3) << 4);
    if (!hA || !vA || !hB || !vB || hSO + hSW > hB || vSO + vSW > vB) return false;
    anv_mode t = {};
    t.pclk_khz = pclk10k * 10;
    t.h_active = (uint16_t)hA;
    t.h_sync_start = (uint16_t)(hA + hSO);
    t.h_sync_end = (uint16_t)(hA + hSO + hSW);
    t.h_total = (uint16_t)(hA + hB);
    t.v_active = (uint16_t)vA;
    t.v_sync_start = (uint16_t)(vA + vSO);
    t.v_sync_end = (uint16_t)(vA + vSO + vSW);
    t.v_total = (uint16_t)(vA + vB);
    if (((d[17] >> 3) & 3) == 3) {       // digital separate sync
        t.v_sync_pos = (d[17] >> 2) & 1;
        t.h_sync_pos = (d[17] >> 1) & 1;
    }
    t.refresh_mhz = mode_refresh_mhz(&t);
    *m = t;
    if (wmm) *wmm = d[12] | ((d[14] >> 4) << 8);
    if (hmm) *hmm = d[13] | ((d[14] & 0xf) << 8);
    return true;
}

static bool same(const anv_mode &a, const anv_mode &b)
{
    return a.h_active == b.h_active && a.v_active == b.v_active && a.h_total == b.h_total && a.v_total == b.v_total &&
           a.pclk_khz == b.pclk_khz;
}

static uint32_t add(anv_mode *out, uint32_t n, uint32_t max, const anv_mode &m)
{
    for (uint32_t i = 0; i < n; i++)
        if (same(out[i], m)) return n;
    if (n < max) out[n++] = m;
    return n;
}

uint32_t edid_modes(const uint8_t *e, uint32_t len, anv_mode *out, uint32_t max, EdidInfo *info)
{
    EdidInfo in = {};
    in.preferred = -1;
    uint32_t n = 0;
    if (!edid_valid(e, len)) { if (info) *info = in; return 0; }
    for (int i = 0; i < 4; i++) {
        const uint8_t *d = e + 54 + 18 * i;
        anv_mode m;
        uint32_t w = 0, h = 0;
        if (dtd(d, &m, &w, &h)) {
            if (in.preferred < 0) {
                in.preferred = (int)n;
                in.widthMM = w;
                in.heightMM = h;
            }
            n = add(out, n, max, m);
        } else if (d[0] == 0 && d[1] == 0 && d[3] == 0xfc) {        // monitor name
            int k = 0;
            for (; k < 13 && d[5 + k] != 0x0a; k++) in.name[k] = (char)d[5 + k];
            in.name[k] = 0;
        }
    }
    // a DTD size of a few mm is an aspect ratio placeholder; the base block's size in cm is better then
    if ((in.widthMM < 50 || in.heightMM < 50) && e[21] && e[22]) {
        in.widthMM = e[21] * 10u;
        in.heightMM = e[22] * 10u;
    }
    for (uint32_t b = 128; b + 128 <= len; b += 128) {
        const uint8_t *x = e + b;
        if (x[0] != 0x02) continue;          // CTA-861 extension
        uint8_t off = x[2];
        if (off < 4 || off > 127) continue;
        for (uint32_t p = off; p + 18 <= 127; p += 18) {
            anv_mode m;
            if (dtd(x + p, &m, nullptr, nullptr)) n = add(out, n, max, m);
        }
    }
    // formats the sink lists only by VIC (a TV's 3840x2160 modes are often nowhere else): the CTA-861 timing of each
    // one in the Video Data Blocks (glue/anv_cta.h), after the detailed timings
    anv_cta_sink sink;
    if (anv_cta_parse(e, len, &sink) == 0)
        for (uint32_t i = 0; i < sink.nvic; i++) {
            anv_mode m;
            if (anv_cta_vic_mode(sink.vic[i], &m) == 0) n = add(out, n, max, m);
        }
    if (info) *info = in;
    return n;
}

uint32_t edid_fallback_modes(anv_mode *out, uint32_t max)
{
    //                pclk    hA    hSS   hSE   hT    vA    vSS   vSE   vT  h+ v+
    static const anv_mode std[] = {
        { 148500, 1920, 2008, 2052, 2200, 1080, 1084, 1089, 1125, 1, 1, 0, 0 },     // CTA-861 VIC 16
        { 74250, 1280, 1390, 1430, 1650, 720, 725, 730, 750, 1, 1, 0, 0 },          // CTA-861 VIC 4
        { 65000, 1024, 1048, 1184, 1344, 768, 771, 777, 806, 0, 0, 0, 0 },          // DMT 0x10
        { 40000, 800, 840, 968, 1056, 600, 601, 605, 628, 1, 1, 0, 0 },             // DMT 0x09
        { 25175, 640, 656, 752, 800, 480, 490, 492, 525, 0, 0, 0, 0 },              // DMT 0x04
    };
    uint32_t n = 0;
    // the safest first: with no EDID the display's limits are unknown
    for (int i = (int)(sizeof(std) / sizeof(std[0])) - 1; i >= 0 && n < max; i--) {
        out[n] = std[i];
        out[n].refresh_mhz = mode_refresh_mhz(&out[n]);
        n++;
    }
    return n;
}
