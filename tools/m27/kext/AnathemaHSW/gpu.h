// SPDX-License-Identifier: MIT
#pragma once
#include <IOKit/IOService.h>
IOService *hswGpuPublish(IOService *owner);             // gpu.cpp; nullptr without anhswclient=1
void hswGpuGone(IOService *g);
