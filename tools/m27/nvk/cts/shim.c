/* shim.c: the conformance suite loads a library with vkGetInstanceProcAddr; a driver alone has only the loader's entry point
 * (vk_icdGetInstanceProcAddr). This passes one on to the other. VKSHIM_DRIVER: the driver's path. SPDX-License-Identifier: MIT */
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
typedef void (*fn)(void);
__attribute__((visibility("default"))) fn vkGetInstanceProcAddr(void *instance, const char *name)
{
    static fn (*get)(void *, const char *);
    if (!get) {
        const char *p = getenv("VKSHIM_DRIVER"); void *h = p ? dlopen(p, RTLD_NOW | RTLD_LOCAL) : 0;
        int (*agree)(unsigned *) = 0; unsigned version = 5;       /* what a loader does first; from 5 on a driver takes any API version it knows */
        if (h) *(void **)&agree = dlsym(h, "vk_icdNegotiateLoaderICDInterfaceVersion");
        if (agree && agree(&version)) { fprintf(stderr, "vkshim: no common interface version\n"); exit(3); }
        if (h) *(void **)&get = dlsym(h, "vk_icdGetInstanceProcAddr");
        if (!get) { fprintf(stderr, "vkshim: %s\n", p ? dlerror() : "VKSHIM_DRIVER is not set"); exit(3); }
    }
    return get(instance, name);
}
