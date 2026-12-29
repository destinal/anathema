// SPDX-License-Identifier: MIT
// closedenv.cpp: the variables that count for nothing in protected programs (runtime/closedenv.h). Runs anywhere:
//   c++ -std=c++17 tests/closedenv.cpp -o closedenv && ./closedenv
// The names are what Mesa 26.3.1, libdrm 2.4.134 and our patches ask for in the drivers we ship (getenv, os_get_option, debug_get_*_option).
#include "../runtime/closedenv.h"
#include <stdio.h>
#include <string>

int main()
{
	static const char *const closed[] = {
		"MESA_DEBUG", "MESA_LOG_FILE", "MESA_SPIRV_READ_PATH", "MESA_SHADER_CACHE_DIR", "MESA_VK_WSI_HEADLESS_DUMP", "NIR_DEBUG", "LIBGL_DEBUG",
		"VN_DEBUG", "GALLIVM_DEBUG", "GALLIUM_DUMP_CPU", "LP_DEBUG", "LVP_DEBUG", "NVK_DEBUG", "NAK_DEBUG", "ANV_DEBUG", "INTEL_DEBUG",
		// RADV
		"RADV_DEBUG", "RADV_PERFTEST", "RADV_EXPERIMENTAL", "RADV_TRAP_HANDLER", "RADV_BVH_STATS_FILE", "RADV_FORCE_VRS_CONFIG_FILE",
		"RADV_SPM_COUNTERS_CONFIG", "RADV_THREAD_TRACE_QUEUE_EVENTS", "RADV_PROFILE_PSTATE", "ACO_DEBUG", "AMD_CU_MASK", "AMD_FORCE_FAMILY",
		"AMD_PARSE_IB", "AMD_PRIORITY", "AMD_USERQ", "ANDRM_DEBUG",
		// VMware's card
		"SVGA_FORCE_COHERENT", "ANASVGA_TRACE", "ANASVGA_RECORD", "ANASVGA_DRIVER", "ANASVGA_STATS",
		"ANATHEMA_METAL_VK", "ANATHEMA_METAL_DUMP", "ANATHEMA_METAL_TRACE",
	};
	// a program's own, macOS's, Khronos' and the switch that only turns the layer on or off
	static const char *const open[] = {"HOME", "PATH", "TMPDIR", "XDG_CACHE_HOME", "VK_DRIVER_FILES", "VK_ICD_FILENAMES", "ANATHEMA_METAL",
	                                   "ANGLE_FEATURE_OVERRIDES_DISABLED", "AMDX", "MESA", "LPATH"};
	int bad = 0;
	for (const char *n : closed)
		if (!anaClosedName((std::string(n) + "=1").c_str())) bad++, printf("FAIL %s stays open\n", n);
	for (const char *n : open)
		if (anaClosedName((std::string(n) + "=1").c_str())) bad++, printf("FAIL %s is closed\n", n);
	if (anaClosedName("RADV_DEBUG")) bad++, printf("FAIL an entry without = counts\n");
	printf("%s\n", bad ? "closedenv: FAILED" : "closedenv: ok");
	return bad != 0;
}
