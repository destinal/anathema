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
#include <fcntl.h>
#include <signal.h>
#include <sys/mman.h>
#include <sys/wait.h>
#include <unistd.h>
static int owner(const void *desc) { // the program's own types are those its image describes
    Dl_info i;
    return dladdr(desc, &i) && i.dli_fbase == (void *)_dyld_get_image_header(0) ? SWL_PROGRAM : SWL_FROZEN;
}
void swl_test_live(int through_program) { swl_test_env(); env.owner = owner, env.through_program = through_program; }
// Reading a value by the wrong rules may crash, so a child does it and leaves what it saw in out.
static void died(int s) { _exit(s); }
int swl_test_guard(void (*f)(void *), void *arg, char **out, size_t cap) {
    static char *shared;
    static char stack[1 << 16];
    if (!shared) shared = mmap(NULL, cap, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANON, -1, 0);
    *out = shared, *shared = 0;
    int status = 0;
    pid_t pid = fork();
    if (!pid) {
        int sigs[] = {SIGSEGV, SIGBUS, SIGILL, SIGTRAP, SIGABRT};
        stack_t ss = {.ss_sp = stack, .ss_size = sizeof stack};
        struct sigaction a = {.sa_handler = died, .sa_flags = SA_ONSTACK};
        sigaltstack(&ss, NULL);
        for (int i = 0; i < 5; i++) sigaction(sigs[i], &a, NULL);
        dup2(open("/dev/null", O_WRONLY), 2);
        alarm(10), signal(SIGALRM, died);
        f(arg);
        _exit(0);
    }
    if (pid < 0 || waitpid(pid, &status, 0) != pid) return -1;
    return WIFEXITED(status) ? WEXITSTATUS(status) : WTERMSIG(status);
}
