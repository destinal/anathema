// SPDX-License-Identifier: MIT
// shrink.cpp's mergeCalls: a large function called several times. merge_same: only one copy pays. merge_modes: each
// call's constant leaves a few instructions of it, one copy for all would have to keep everything (tests/merge.py)
#include <metal_stdlib>
using namespace metal;

#define STEP(n) x = x * k[n] + k[n + 1]; if (x > k[n + 2]) x -= k[n + 3] * float(n + 1); else x += k[n + 4];
#define STEPS8(n) STEP(n) STEP(n + 1) STEP(n + 2) STEP(n + 3) STEP(n + 4) STEP(n + 5) STEP(n + 6) STEP(n + 7)

__attribute__((noinline)) static float large(float x, uint mode, constant float *k)
{
    if (mode == 1) return x * 2;
    if (mode == 2) return x + 3;
    if (mode == 3) return x * x;
    STEPS8(0) STEPS8(8) STEPS8(16)
    return x;
}

__attribute__((noinline)) static float large2(float x, constant float *k)
{
    STEPS8(24) STEPS8(4) STEPS8(12)
    return x * 0.25;
}

kernel void merge_same(device const float *a [[buffer(0)]], constant float *k [[buffer(1)]], constant uint &mode [[buffer(2)]], device float *out [[buffer(3)]], uint i [[thread_position_in_grid]])
{
    float x = a[i];
    if (i & 1) x = large(x, mode, k);
    if (i & 2) x = large(x + 1, mode, k);
    if (i & 4) x = large(x * 0.5, mode, k);
    out[i] = x;
}

kernel void merge_modes(device const float *a [[buffer(0)]], constant float *k [[buffer(1)]], device float *out [[buffer(2)]], uint i [[thread_position_in_grid]])
{
    float x = a[i];
    if (i & 1) x = large(x, 1, k);
    if (i & 2) x = large(x, 2, k);
    if (i & 4) x = large(x, 3, k);
    out[i] = x;
}

// two large functions: which is joined first must not depend on where they lie in memory
kernel void merge_two(device const float *a [[buffer(0)]], constant float *k [[buffer(1)]], device float *out [[buffer(2)]], uint i [[thread_position_in_grid]])
{
    float x = a[i];
    if (i & 1) x = large(x, 0, k);
    if (i & 2) x = large2(x, k);
    if (i & 4) x = large(x + 1, 0, k);
    if (i & 8) x = large2(x + 1, k);
    if (i & 16) x = large(x * 0.5, 0, k);
    if (i & 32) x = large2(x * 0.5, k);
    out[i] = x;
}
