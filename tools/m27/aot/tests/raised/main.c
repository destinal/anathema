/* rt/aot_rt.c itself, compiled for Linux: what it takes from the environment, once as an ordinary program and once as a
 * set-id one (-DISSETUGID=1, tests/linux_rt/mach/mach.h). Its constructors have run when main starts, as on macOS. */
#include <pthread.h>
#include <signal.h>
#include "aot_rt.c"

int pthread_main_np(void) { return 1; }
pthread_introspection_hook_t pthread_introspection_hook_install(pthread_introspection_hook_t h) { return 0; }
/* the owner of the machine asked for crash details in the boot arguments: BOOTARG=1 at compile time */
int sysctlbyname(const char *n, void *o, size_t *ol, void *nw, size_t nl) {
#ifdef BOOTARG
    strcpy(o, "-v m27aot_crash_detail=1");
    *ol = strlen(o) + 1;
    return 0;
#endif
    return -1;
}
void aot_eh_init(void) {}
void *pthread_get_stackaddr_np(pthread_t t) { return __builtin_frame_address(0); }
size_t pthread_get_stacksize_np(pthread_t t) { return 65536; }
char __aot_img[16] = {[12] = 2}; /* a program (MH_EXECUTE), no library */
const char aot_name[] = "raised";
const aot_fent aot_ftab[1];
const u64 aot_nftab, aot_code_lo, aot_code_hi, aot_v8_lo, aot_v8_hi, aot_tlv_sect[2];

static char **args;
static int nargs;
char ***_NSGetArgv(void) { return &args; }
int *_NSGetArgc(void) { return &nargs; }

int main(int argc, char **argv, char **envp) {
    /* argv, the environment and one apple string in one block, as the macOS kernel lays them out */
    static char *block[16];
    int n = 0;
    block[n++] = "raised";
    block[n++] = 0;
    block[n++] = "GODEBUG=asyncpreemptoff=0";
    block[n++] = 0;
    block[n++] = "executable_path=/x";
    args = block, nargs = 1;
    static cpu_t c;
    c.x[0] = 1, c.x[1] = (u64)block;
    go_env(&c);
    trace_init();
    printf("env %d detail %d log %d trace %d narrow %d go %s\n", aot_env("M27AOT_ANY") != 0, aot_crash_detail, aot_log_open() >= 0,
           trace_hi != 0, narrow_on, ((char **)c.x[1])[2]);
    return 0;
}
