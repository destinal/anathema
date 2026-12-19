// pipe_test.h: the host tests of the display pipe's lifetime rules (src/kext/pipestate.cpp) and the surface fence
// registry (src/kext/surffence.cpp, and SURFACE_WRITE_FENCE in gpuconn.cpp). Built by build/pipe-test.mk on its own,
// with stand-ins for the few OS and nvkm calls those files make (pipe_host.cpp); no nvkm, no fake GPU.
// SPDX-License-Identifier: MIT
#ifndef PIPE_TEST_H
#define PIPE_TEST_H
#include <stdio.h>
#include <stdint.h>

extern int g_checks, g_failed;
#define CHECK(c, ...)                                                                                              \
    do {                                                                                                           \
        g_checks++;                                                                                                \
        if (!(c)) {                                                                                                \
            g_failed++;                                                                                            \
            fprintf(stderr, "%s:%d: CHECK(%s) failed: ", __FILE__, __LINE__, #c);                                  \
            fprintf(stderr, __VA_ARGS__);                                                                          \
            fputc('\n', stderr);                                                                                   \
        }                                                                                                          \
    } while (0)

// the host clock the stand-ins use (CLOCK_MONOTONIC ns) and a sleep
uint64_t host_now_ns(void);
void host_sleep_us(uint64_t us);

// the fake nvkm channel of the stand-in anv_gpu_*: the GPU finishes a channel's work up to seq
struct anv_gpu_chan;
void fake_chan_complete(uint32_t index, uint64_t seq);  // index: channels in creation order, from 0
uint64_t fake_chan_submitted(uint32_t index);
void fake_gpu_notify(void);

int run_pipestate_tests(void);
int run_surffence_tests(void);
#endif
