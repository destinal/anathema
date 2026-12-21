/* The real rt/aot_rt.c on Linux: an async function returns through aot_enter_c and the bytes to pop cannot be told
 * (aot_pop.h). The process ends with SIGABRT, and the reason is on the console exactly once, whatever stderr is and
 * however many threads get there. Crash details are off. */
#include <errno.h>
#include <fcntl.h>
#include <string.h>
#include <sys/prctl.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>
/* /dev/console is a file in memory here */
static int console = -1, pid1;
static int t_open(const char *p, int fl, ...) { return strcmp(p, "/dev/console") ? (errno = ENOENT, -1) : fcntl(console, F_DUPFD_CLOEXEC, 3); }
static int t_fcntl(int fd, int cmd, ...) {
    __builtin_va_list ap;
    __builtin_va_start(ap, cmd);
    void *a = __builtin_va_arg(ap, void *);
    __builtin_va_end(ap);
    if (cmd != 50 /* F_GETPATH */) return fcntl(fd, cmd, a);
    struct stat x, c;
    if (fstat(fd, &x)) return -1;
    fstat(console, &c);
    strcpy(a, x.st_ino == c.st_ino && x.st_dev == c.st_dev ? "/dev/console" : "/elsewhere");
    return 0;
}
static int t_getpid(void) { return pid1 ? 1 : 4711; }
#define open t_open
#define fcntl t_fcntl
#define getpid t_getpid
#include "aot_rt.c"
#undef open
#undef fcntl
#undef getpid
#undef sigset_t
#include <sys/mman.h>

int pthread_main_np(void) { return 0; }
pthread_introspection_hook_t pthread_introspection_hook_install(pthread_introspection_hook_t h) { return 0; }
void aot_eh_init(void) {}
int sysctlbyname(const char *n, void *o, size_t *ol, void *nw, size_t nl) { return -1; }
static void stack_of(pthread_t t, void **lo, size_t *n) {
    pthread_attr_t a;
    pthread_getattr_np(t, &a);
    pthread_attr_getstack(&a, lo, n);
    pthread_attr_destroy(&a);
}
void *pthread_get_stackaddr_np(pthread_t t) { void *lo; size_t n; stack_of(t, &lo, &n); return (char *)lo + n; }
size_t pthread_get_stacksize_np(pthread_t t) { void *lo; size_t n; stack_of(t, &lo, &n); return n; }
/* what m27aot writes for each program */
char __aot_img[1];
const char aot_name[] = "async_stop";
const aot_fent aot_ftab[1];
const u64 aot_nftab, aot_code_lo, aot_code_hi, aot_tlv_sect[2];

static const u8 job_loop[] = {0x48, 0x83, 0xec, 0x08}; /* sub rsp, 8: what follows the call of an async function */
static void callee(cpu_t *c, u32 a) {}
/* one async function called from job_loop, whose frame pointer is `frame` + 8 bytes above the return slot */
static u64 enter(u64 frame) {
    u64 stack[64] = {0};
    eframe f = {0};
    f.fn = callee;
    f.entry = 1ull << 40; /* at least one word */
    f.rsp = stack + 4;
    stack[4] = (u64)job_loop;
    stack[3] = (u64)(stack + 4) + 8 + frame;
    aot_enter_c(&f);
    return f.pop;
}

static pthread_barrier_t together;
static void *thread(void *a) {
    aot_cpu();
    pthread_barrier_wait(&together);
    enter(0x90);
    return 0;
}

enum { FINE, LAUNCHD, ON_CONSOLE, PID1, THREADS };
static int failed;
static void run(const char *what, int how, int lines) {
    ftruncate(console, 0);
    lseek(console, 0, SEEK_SET);
    fflush(stdout);
    pid_t p = fork();
    if (!p) {
        prctl(PR_SET_DUMPABLE, 0); /* no core files */
        signal(SIGABRT, SIG_DFL); /* the crash report is not the subject, and reads a macOS context */
        int null = open("/dev/null", O_WRONLY);
        dup2(how == ON_CONSOLE ? console : null, 2);
        pid1 = how == PID1;
        aot_cpu();
        aot_key_ready = 0; /* no %gs slots on Linux */
        if (enter(0x88) != 8) _exit(1); /* the first entry of a site sets its constant */
        if (how == FINE) _exit(enter(0x98) == 24 ? 0 : 1);
        if (how != THREADS) enter(0x90); /* 16 bytes: no argument area has that size */
        pthread_t t[16];
        pthread_barrier_init(&together, 0, 16);
        for (int i = 0; i < 16; i++) pthread_create(&t[i], 0, thread, 0);
        for (int i = 0; i < 16; i++) pthread_join(t[i], 0);
        _exit(2);
    }
    int st, n = 0;
    char b[4096] = {0};
    waitpid(p, &st, 0);
    pread(console, b, sizeof b - 1, 0);
    for (char *q = b; *q; q++) n += *q == '\n';
    int ok = n == lines && (how == FINE ? WIFEXITED(st) && !WEXITSTATUS(st) : WIFSIGNALED(st) && WTERMSIG(st) == SIGABRT);
    char want[200];
    snprintf(want, sizeof want, "m27aot[async_stop]: async return to 0x%llx: cannot tell how many bytes to pop (frame 144, at least 8)\n",
             (unsigned long long)(u64)job_loop);
    if (lines) ok &= !strcmp(b, want);
    printf("%s %s: status %x, %d line(s) on the console\n%s", ok ? "ok  " : "FAIL", what, st, n, ok ? "" : b);
    failed |= !ok;
}

int main(void) {
    console = memfd_create("console", MFD_CLOEXEC);
    run("sizes that can be told", FINE, 0);
    run("no stderr, like a launchd job", LAUNCHD, 1);
    run("stderr is the console", ON_CONSOLE, 1);
    run("pid 1", PID1, 1);
    for (int i = 0; i < 20; i++) run("16 threads at once", THREADS, 1);
    return failed;
}
