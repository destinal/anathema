/* The real rt/aot_rt.c on Linux: what is left of a thread's arm stack after the thread. The main thread ends with
 * pthread_exit, as dispatch_main does it, while another thread still reads a variable of main's frame. */
#include "aot_rt.c"
#undef sigset_t
#include <semaphore.h>

static __thread int is_main;
int pthread_main_np(void) { return is_main; }
pthread_introspection_hook_t pthread_introspection_hook_install(pthread_introspection_hook_t h) { return 0; }
void aot_eh_init(void) {}
int sysctlbyname(const char *n, void *o, size_t *ol, void *nw, size_t nl) { return -1; }
/* what m27aot writes for each program; nothing here gets to them */
char __aot_img[1];
const char aot_name[] = "main_stack";
const aot_fent aot_ftab[1];
const u64 aot_nftab, aot_code_lo, aot_code_hi, aot_tlv_sect[2];

static int mapped(u64 a) {
    int p[2];
    pipe(p);
    int ok = write(p[1], (void *)a, 1) == 1; /* EFAULT instead of a signal */
    close(p[0]), close(p[1]);
    return ok;
}

static u64 *options, below, other_top, other_low;
static pthread_t main_thread;
static int failed;
static void check(const char *what, int ok) { printf("%s %s\n", ok ? "ok  " : "FAIL", what); failed |= !ok; }

static void *other(void *a) {
    cpu_t *c = aot_cpu();
    other_low = c->stack_lo + 8192;
    other_top = c->stack_hi - 8192;
    *(u64 *)other_top = 1;
    return 0;
}

static void *worker(void *a) {
    pthread_join(main_thread, 0); /* the destructors of main's keys have run */
    check("the frames of the main thread are still there", mapped((u64)options) && *options == 0x0b7105);
    check("the unused rest of its stack is freed", !mapped(below));
    pthread_t t;
    pthread_create(&t, 0, other, 0);
    pthread_join(t, 0);
    check("another thread's stack is freed whole", !mapped(other_top) && !mapped(other_low));
    fflush(stdout);
    _exit(failed);
}

int main(void) {
    is_main = 1;
    cpu_t *c = aot_cpu();
    c->sp -= 1232; /* the lifted main's frame */
    options = (u64 *)(c->sp + 192);
    *options = 0x0b7105;
    below = c->stack_lo + 8192;
    *(u64 *)below = 1;
    main_thread = pthread_self();
    pthread_t t;
    pthread_create(&t, 0, worker, 0);
    pthread_exit(0);
}
