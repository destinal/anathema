/*
 * modepick.h: which of the monitor's modes is lit. Plain C with NVIDIA's integer types only, so that the host check
 * (tools/hostcheck.c) runs it without NVIDIA's headers.
 *
 * The mode the monitor marks as preferred, else the largest picture (the first one listed of that size). For a fast
 * monitor that is often 60 Hz: the preferred mode is the EDID's first detailed timing, whatever its rate. nvc_hz=N asks
 * for another rate of the same size. Interlaced and doublescan modes are never taken.
 *
 * SPDX-License-Identifier: MIT
 */
#ifndef NVCLEAN_MODEPICK_H
#define NVCLEAN_MODEPICK_H

typedef struct nvc_listed_mode {
    NvU32 w, h, mhz;            /* mhz: thousandths of a Hz */
    NvU32 index;                /* the modesetting core's number for it */
    int preferred, laced;       /* laced: interlaced or doublescan */
} nvc_listed_mode;

/* the entry to light, -1 without any. want_hz 0: no wish; *missed: there was one, and no mode is within 1 Hz of it
 * (monitors' "240 Hz" may be 239.76) */
static int nvc_mode_pick(const nvc_listed_mode *m, int n, NvU32 want_hz, int *missed)
{
    int i, base = -1, best = -1;
    NvU32 off = 1001;
    *missed = 0;
    for (i = 0; i < n; i++) {
        if (m[i].laced) continue;
        if (m[i].preferred) { base = i; break; }
        if (base < 0 || (NvU64)m[i].w * m[i].h > (NvU64)m[base].w * m[base].h) base = i;
    }
    if (base < 0 || !want_hz) return base;
    for (i = 0; i < n; i++) {
        NvU64 want = (NvU64)want_hz * 1000, d = m[i].mhz > want ? m[i].mhz - want : want - m[i].mhz;
        if (m[i].laced || m[i].w != m[base].w || m[i].h != m[base].h || d >= off) continue;
        off = (NvU32)d; best = i;
    }
    if (best < 0) { *missed = 1; return base; }
    return best;
}

#endif
