// SPDX-License-Identifier: MIT
// twin.h: a display's IOSurface whose picture stays in video memory (AnathemaGPU's SURFACE_TWIN). Only in WindowServer,
// only with a driver that has the call (NVClean with nvc_pipecopy=1).
#pragma once
#include <stdint.h>
enum { kTwinShown = 1, kTwinSet = 2 };
bool anaTwinUsable();                  // asked once per process
uint32_t anaTwinState(uint32_t sid);   // kTwin*: what the display driver says now
uint32_t anaTwinSet(uint32_t sid, uint64_t va, uint64_t size, uint32_t pitch);
void anaTwinClear(uint32_t sid);
