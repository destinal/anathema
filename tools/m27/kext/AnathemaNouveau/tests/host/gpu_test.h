// gpu_test.h: what test_gpu.cpp shares with test_power.cpp: calling the user client, the fake playing the GPU for a
// channel, the display-pipe copies' OS side.
// SPDX-License-Identifier: MIT
#ifndef ANV_TEST_GPU_TEST_H
#define ANV_TEST_GPU_TEST_H
#include <initializer_list>
#include "gpuconn.h"
#include "flipcopy.h"

IOReturn call(AGPUConn *c, uint32_t sel, std::initializer_list<uint64_t> in, const void *sin, uint32_t sinLen,
              uint64_t *out, uint32_t nout, void *sout, uint32_t *soutLen);
IOReturn getparam(AGPUConn *c, uint64_t p, uint64_t *v);
uint32_t syncNew(AGPUConn *c, uint64_t init);
uint64_t syncValue(AGPUConn *c, uint32_t h);
IOReturn syncSignal(AGPUConn *c, uint32_t h, uint64_t v);
IOReturn syncWait(AGPUConn *c, const agpu_sync_point *p, uint32_t n, uint32_t flags, uint64_t timeout, uint64_t *first);
IOReturn boNew(AGPUConn *c, uint32_t domain, uint64_t size, uint32_t kind, agpu_bo_new *o);
IOReturn bind(AGPUConn *c, const agpu_vm_bind_op *ops, uint32_t n, uint32_t flags = 0, const agpu_sync *w = nullptr,
              uint32_t nw = 0, const agpu_sync *s = nullptr, uint32_t ns = 0);
agpu_vm_bind_op mapOp(uint32_t bo, uint64_t va, uint64_t off, uint64_t range, uint32_t flags = 0);
agpu_vm_bind_op unmapOp(uint64_t va, uint64_t range, uint32_t flags = 0);
IOReturn exec(AGPUConn *c, uint32_t ch, const agpu_exec_push *p, uint32_t n, const agpu_sync *s = nullptr,
              uint32_t ns = 0, const agpu_sync *w = nullptr, uint32_t nw = 0);

// the fake plays the GPU: GPFIFO entries from GP_GET to GP_PUT (the kernel's semaphore releases and non-stall
// interrupts are executed; user pushes are not modelled)
struct GpuRun {
    int entries;
    uint64_t va[16]; uint32_t len[16]; bool sync[16]; bool kernel[16];
    int setObjects; uint32_t setObjSubch[8], setObjClass[8];
    int releases; uint64_t relAddr; uint32_t relPayload, relOp;
    int nonstall;
};
GpuRun runGpu(anv_gpu_chan *ch, bool interrupt = true);
uint64_t nowMs(void);

// the display-pipe copies: an "IOSurface" is a run of DMA-arena pages (f.md), ctx its page count
IOReturn fcWire(void *ctx, const AnaScanoutFrame &f, FcWired *out);
void fcUnwire(void *, FcWired *w);
// the fake GPU on its own thread for one channel: once it has work, waits delayMs, then runs it
struct FcGpu {
    anv_gpu_chan *ch;
    uint32_t delayMs;
    volatile bool stop;
    volatile int runs;
    volatile uint64_t ranAtMs;
    GpuRun last;
};
void *fcGpuThread(void *x);
#endif
