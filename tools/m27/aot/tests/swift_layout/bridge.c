// The converter with the real Swift runtime behind it.
#include "bridge.h"
#include <dlfcn.h>
#include <string.h>
#include <time.h>
extern const void *swift_getTypeByMangledNameInContext(const char *, size_t, const void *, const void *const *);
static swl_env env;
swl_env *swl_test_env(void) {
    if (env.type_by_name) return &env;
    env.native_object = dlsym(RTLD_DEFAULT, "$sBoN"), env.unknown_object = dlsym(RTLD_DEFAULT, "$sBON");
    env.bridge_object = dlsym(RTLD_DEFAULT, "$sBbN"), env.raw_pointer = dlsym(RTLD_DEFAULT, "$sBpN");
    env.type_by_name = swift_getTypeByMangledNameInContext;
    return &env;
}
void swl_test_convert(const void *md, void *v, int from, int to, int *result, int *reason) {
    const swl_type *t = swl_type_of(swl_test_env(), md);
    *result = swl_convert(&env, t, v, from, to), *reason = swl_reason(t);
}
void swl_test_print(const void *md, char *out, size_t cap) { swl_print(swl_type_of(swl_test_env(), md), out, cap); }
static double now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1e9 + t.tv_nsec; }
// what a hook would do for every value: look the type up, copy, convert if it must
double swl_test_ns(const void *md, const void *v, int from, long loops) {
    char tmp[4096];
    swl_env *e = swl_test_env();
    double t0 = now();
    for (long i = 0; i < loops; i++) {
        const swl_type *t = swl_type_of(e, md);
        if (!swl_is_same(t)) swl_convert_copy(e, t, tmp, v, from, !from);
        __asm__ volatile("" : : "r"(tmp) : "memory");
    }
    return (now() - t0) / loops;
}
double swl_test_build_ns(const void *md) { double t = now(); swl_type_of(swl_test_env(), md); return now() - t; }

// ---- for live.sh: this file is native x86_64 code in a library, the program is translated arm64 ----
#include <mach-o/dyld.h>
static int owner(const void *desc) { // the program's own types are those its image describes
    Dl_info i;
    return dladdr(desc, &i) && i.dli_fbase == (void *)_dyld_get_image_header(0) ? SWL_PROGRAM : SWL_FROZEN;
}
void swl_test_live(int through_program) { swl_test_env(); env.owner = owner, env.through_program = through_program; }
