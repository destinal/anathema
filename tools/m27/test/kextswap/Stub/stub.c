/* The place holder in a test collection's slot: it loads where the driver would, has none of its classes, so nothing starts and
 * nothing holds the card; the host writes the driver's build over it (../README.md). NAME is the driver's bundle id. */
#include <mach/mach_types.h>
extern kern_return_t _start(kmod_info_t *, void *);
extern kern_return_t _stop(kmod_info_t *, void *);
__attribute__((visibility("default"))) KMOD_EXPLICIT_DECL(NAME, "0.0.0", _start, _stop)
__private_extern__ kmod_start_func_t *_realmain = 0;
__private_extern__ kmod_stop_func_t *_antimain = 0;
__private_extern__ int _kext_apple_cc = __APPLE_CC__;
