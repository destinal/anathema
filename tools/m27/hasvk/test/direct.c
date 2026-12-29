/* direct: a library with every Vulkan name that goes straight to one driver, for macOS without a Vulkan loader: DRIVER=/path/driver.dylib PROGRAM.
 * It also counts what the driver hands to the kernel: at the end "EXEC n accepted a refused r lost l other o (last 0x..)", on stderr. No line, or n = 0: the driver never submitted.
 * mac.sh builds it. SPDX-License-Identifier: MIT */
#include <dlfcn.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <IOKit/IOKitLib.h>
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan_core.h>
#include "names.inc"            /* the names, direct_name[], and their count, DIRECT_N */
void *direct_to[DIRECT_N];      /* the jumps in jumps.s use it */
static PFN_vkGetInstanceProcAddr gipa;
static atomic_uint execs, good, refused, lost, other, last;
enum { EXEC = 0x12, REFUSED = 0xe00002c2u, OFFLINE = 0xe00002c0u }; /* bad argument (the checker, but not only: compare with the kext's own count), no device */

static kern_return_t call(mach_port_t c, uint32_t sel, const uint64_t *in, uint32_t nin, const void *si, size_t nsi, uint64_t *out, uint32_t *nout, void *so, size_t *nso)
{
	kern_return_t r = IOConnectCallMethod(c, sel, in, nin, si, nsi, out, nout, so, nso);
	if (sel == EXEC) { execs++; if (!r) good++; else { last = r; if ((uint32_t)r == REFUSED) refused++; else if ((uint32_t)r == OFFLINE) lost++; else other++; } }
	return r;
}
__attribute__((used, section("__DATA,__interpose"))) static const struct { const void *mine, *theirs; } interpose[] = {{(const void *)call, (const void *)IOConnectCallMethod}};
static void sums(void) { fprintf(stderr, "EXEC %u accepted %u refused %u lost %u other %u (last 0x%x)\n", execs, good, refused, lost, other, last); }
static void nothing(void) { fprintf(stderr, "direct: a Vulkan call this driver doesn't have\n"); _exit(9); }
static void fill(VkInstance in) { for (int i = 0; i < DIRECT_N; i++) if (!direct_to[i] || direct_to[i] == (void *)nothing) { void *p = (void *)gipa(in, direct_name[i]); direct_to[i] = p ? p : (void *)nothing; } }
static VkResult create(const VkInstanceCreateInfo *ci, const VkAllocationCallbacks *a, VkInstance *in)
{
	// the loader keeps this extension to itself, and so must this: a driver doesn't know it (vkrun and vkdraw ask for it on macOS)
	VkInstanceCreateInfo c = *ci; const char *x[16]; uint32_t n = 0; for (uint32_t i = 0; i < ci->enabledExtensionCount && n < 16; i++) if (strcmp(ci->ppEnabledExtensionNames[i], "VK_KHR_portability_enumeration")) x[n++] = ci->ppEnabledExtensionNames[i];
	c.enabledExtensionCount = n; c.ppEnabledExtensionNames = x; c.flags &= ~VK_INSTANCE_CREATE_ENUMERATE_PORTABILITY_BIT_KHR;
	VkResult r = ((PFN_vkCreateInstance)gipa(0, "vkCreateInstance"))(&c, a, in);
	if (!r) fill(*in);
	return r;
}
__attribute__((constructor)) static void start(void)
{
	const char *f = getenv("DRIVER"); void *h = f ? dlopen(f, RTLD_NOW) : 0;
	if (!h || !(gipa = (PFN_vkGetInstanceProcAddr)dlsym(h, "vk_icdGetInstanceProcAddr"))) { fprintf(stderr, "direct: DRIVER: %s\n", f ? dlerror() : "not set"); _exit(9); }
	for (int i = 0; i < DIRECT_N; i++) if (!strcmp(direct_name[i], "vkCreateInstance")) direct_to[i] = (void *)create; else if (!strcmp(direct_name[i], "vkGetInstanceProcAddr")) direct_to[i] = (void *)gipa;
	fill(0); atexit(sums);
}
