// barcheck.h: BARs of a GPU and whether the host bridge decodes them (barcheck.cpp).
// SPDX-License-Identifier: MIT
#pragma once
#include <IOKit/pci/IOPCIDevice.h>
struct gpu_bar { const char *name; uint8_t reg; uint64_t phys, size; };
bool bar_read(IOPCIDevice *pci, uint8_t reg, const char *name, gpu_bar *b);
bool bar_usable(const gpu_bar *b);
// loads the host bridge's _CRS windows and the MCFG ranges, then checks each BAR; false if any is unusable
bool bars_check(IOPCIDevice *pci, gpu_bar *bars, unsigned n);
