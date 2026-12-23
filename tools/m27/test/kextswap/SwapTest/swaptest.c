/* AnathemaSwapTest: does nothing but say which build it is. Test collections only (see ../README.md). */
#include <libkern/libkern.h>
#include <mach/mach_types.h>
#ifndef BUILD
#define BUILD "one"
#endif
extern kern_return_t _start(kmod_info_t *, void *);
extern kern_return_t _stop(kmod_info_t *, void *);
__attribute__((visibility("default"))) KMOD_EXPLICIT_DECL(net.summyt.anathema.swaptest, "1.0.0", _start, _stop)
static int starts = 0; /* 1 at every start as long as the kernel puts __DATA back */
static const char *volatile build = BUILD;

static kern_return_t swaptest_start(kmod_info_t *ki, void *d) {
    printf("AnathemaSwapTest: start, build %s, text %s, starts %d\n", build, BUILD, ++starts);
    return KERN_SUCCESS;
}
static kern_return_t swaptest_stop(kmod_info_t *ki, void *d) {
    printf("AnathemaSwapTest: stop, build %s\n", build);
    return KERN_SUCCESS;
}
__private_extern__ kmod_start_func_t *_realmain = swaptest_start;
__private_extern__ kmod_stop_func_t *_antimain = swaptest_stop;
__private_extern__ int _kext_apple_cc = __APPLE_CC__;
