// SPDX-License-Identifier: MIT
// closedenv.h: which variables count for nothing in a protected program (drivers.h, anaCloseEnvironment): all that the drivers in the
// layer's bundle and the layer itself read. A new driver brings names of its own: add them here and to tests/closedenv.cpp.
#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <string.h>

// (Khronos' VK_ variables stay: a program that brings a Vulkan of its own may have set them itself, and all a driver of ours reads of
// that name is VK_ENABLE_PIPELINE_CACHE, which can only make the program slower)
static const char *const anaClosedNames[] = {
	"MESA_", "NIR_", "LIBGL_", "VN_", "VTEST_",
	"GALLIVM_", "GALLIUM_", "LP_", "LVP_", "TGSI_", "DRAW_", "ZINK_", "JIT_SYMBOL_MAP_DIR", "PERF_BUILDID_DIR", "LLVM_", // lavapipe
	"NVK_", "NAK_", "NV50_", "NOUVEAU_",
	"ANV_", "INTEL_", "ISL_", "JAY_", "HASVK_",
	"RADV_", "ACO_", "AMD_", "AMDGPU_", "ANDRM_", // RADV, its compiler, libdrm inside it
	"SVGA_", "ANASVGA_", // VMware's card
	"ANATHEMA_METAL_",
};

// entry: NAME=VALUE, as the environment holds it
static inline bool anaClosedName(const char *entry)
{
	if (!strchr(entry, '='))
		return false;
	for (size_t i = 0; i < sizeof anaClosedNames / sizeof *anaClosedNames; i++)
		if (!strncmp(entry, anaClosedNames[i], strlen(anaClosedNames[i])))
			return true;
	return false;
}
