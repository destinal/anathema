// SPDX-License-Identifier: MIT
// The kext's EDID mode list (src/kext/edid.cpp): a TV's EDID that lists its 3840x2160 formats only by VIC.
#include <stdio.h>
#include <string.h>
extern "C" {
#include "tests.h"
#include "edid_synth.h"
}
#include "edid.h"
#include "../../glue/anv_cta.h"

extern "C" void edid_tests(void)
{
    static uint8_t tv[256];
    edid_cta_opts o = { 0, 1, 1, 1, 1, "ANV TV" };
    edid_synth_cta(tv, &o);
    anv_mode m[32];
    EdidInfo info;
    uint32_t n = edid_modes(tv, sizeof(tv), m, 32, &info);
    anv_mode v93, v95, v97, v4;
    anv_cta_vic_mode(93, &v93);
    anv_cta_vic_mode(95, &v95);
    anv_cta_vic_mode(97, &v97);
    anv_cta_vic_mode(4, &v4);
    auto has = [&](const anv_mode &x) {
        for (uint32_t i = 0; i < n; i++)
            if (m[i].h_active == x.h_active && m[i].v_active == x.v_active && m[i].h_total == x.h_total &&
                m[i].pclk_khz == x.pclk_khz) return true;
        return false;
    };
    char what[300];
    snprintf(what, sizeof(what), "the kext's mode list from a TV's EDID: the 1920x1080 DTD first (preferred), then the "
             "formats it lists only by VIC: 1280x720 60 Hz, 3840x2160 24, 30 and 60 Hz (%u modes; VIC 16 = the DTD, once)", n);
    t_result(n == 5 && info.preferred == 0 && m[0].h_active == 1920 && has(v4) && has(v93) && has(v95) && has(v97) &&
             !strcmp(info.name, "ANV TV"), what, nullptr);
}
