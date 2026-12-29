// SPDX-License-Identifier: MIT
// fits.h: which of the installed Vulkan drivers have a card to drive in this computer, for gate.m and vk.mm.
// Opening a driver is not free: dyld binds it against every library of the program, in every program that asks for a Metal
// device, and WebKit ends its GPU process when that takes 3 s on a loaded computer. A driver whose kernel side is not
// there could only answer "no device". This only ever leaves drivers out; which files may be opened at all is drivers.h.
#pragma once
#include <CoreFoundation/CoreFoundation.h>
#include <IOKit/IOKitLib.h>
#include <string.h>
#include "agpu.h"
#include "anvgpu.h"

static inline bool anaService(CFMutableDictionaryRef match) // takes the reference
{
	io_service_t s = match ? IOServiceGetMatchingService(kIOMainPortDefault, match) : IO_OBJECT_NULL;
	if (s)
		IOObjectRelease(s);
	return s != IO_OBJECT_NULL;
}

// The same questions the drivers themselves ask the kernel first. A driver this list doesn't know is always opened.
static inline bool anaDriverFits(const char *path)
{
	const char *name = strrchr(path, '/');
	name = name ? name + 1 : path;
	if (!strcmp(name, "libvulkan_virtio.dylib")) // vn_renderer_anathema.c
		return anaService(IOServiceMatching(ANVGPU_SERVICE));
	if (!strcmp(name, "libvulkan_nouveau.dylib") || !strcmp(name, "libvulkan_intel_hasvk.dylib")) { // NVK's anathema_gpu_enumerate, hasvk's the same
		const int major = AGPU_ABI_MAJOR;
		const void *key = CFSTR(AGPU_SERVICE_PROPERTY);
		const void *value = CFNumberCreate(NULL, kCFNumberIntType, &major);
		CFDictionaryRef props = value ? CFDictionaryCreate(NULL, &key, &value, 1, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks) : NULL;
		CFMutableDictionaryRef match = props ? IOServiceMatching("IOService") : NULL;
		if (match)
			CFDictionarySetValue(match, CFSTR(kIOPropertyMatchKey), props);
		if (props)
			CFRelease(props);
		if (value)
			CFRelease(value);
		return !match || anaService(match); // out of memory: let the driver ask
	}
	if (!strcmp(name, "libvulkan_radeon.dylib")) // andrm_iokit.c
		return anaService(IOServiceMatching("AnathemaRadeon"));
	if (!strcmp(name, "libvulkan_svga3d.dylib")) // anasvga_iokit.c; the service is there only with the boot argument ansvga3d=1
		return anaService(IOServiceMatching("AnathemaSVGA3D"));
	return true;
}
