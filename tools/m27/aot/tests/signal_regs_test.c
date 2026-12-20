// A signal can interrupt translated code anywhere, with live values in every arm64 register. Its handler is arm64 code
// too and may change x0-x18, the flags and v0-v31: all of them have to be back when the interrupted code goes on
// (sshd-session: explicit_bzero got the signal number, 20, as its address).
// A handler that leaves with siglongjmp never returns to the runtime: the registers and the stack pointer then come
// from the jmp_buf, also out of a second handler on top of the first.
// Build: clang -target arm64-apple-macos14 -O1 tests/signal_regs_test.c -o srt
//        (Linux: -isysroot $SDK -fuse-ld=lld -w)
// Expected output: tests/signal_regs_test.expected
#include <setjmp.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/time.h>

static volatile int signals;

static void handler(int sig) {
    signals++;
    __asm__ volatile("mov x1, %0\n mov x2, %0\n mov x3, %0\n mov x4, %0\n mov x5, %0\n mov x6, %0\n mov x7, %0\n"
                     "mov x8, %0\n mov x9, %0\n mov x10, %0\n mov x11, %0\n mov x12, %0\n mov x13, %0\n mov x14, %0\n"
                     "mov x15, %0\n mov x16, %0\n mov x17, %0\n cmp x1, x1\n"
                     "dup v0.2d, x1\n dup v1.2d, x1\n dup v2.2d, x1\n dup v3.2d, x1\n dup v16.2d, x1\n dup v17.2d, x1\n"
                     : : "r"((uint64_t)sig)
                     : "x1", "x2", "x3", "x4", "x5", "x6", "x7", "x8", "x9", "x10", "x11", "x12", "x13", "x14", "x15", "x16",
                       "x17", "cc", "v0", "v1", "v2", "v3", "v16", "v17");
}

__attribute__((noinline)) static uint64_t inner(uint64_t a, uint64_t b, uint64_t c, uint64_t d, double x, double y) {
    __asm__ volatile("");
    return a + 3 * b + 5 * c + 7 * d + (uint64_t)(x * 2 + y);
}

__attribute__((noinline)) static uint64_t outer(uint64_t a, uint64_t b, uint64_t c, uint64_t d, double x, double y) {
    __asm__ volatile("");
    return inner(d, c, b, a, y, x) ^ inner(a, b, c, d, x, y);
}

static uint64_t want(uint64_t k) {
    uint64_t p = 7 * k + 5 * (k + 1) + 3 * (k + 2) + (k + 3) + (uint64_t)(2 * (double)(k + 5) + (double)(k + 4));
    uint64_t q = k + 3 * (k + 1) + 5 * (k + 2) + 7 * (k + 3) + (uint64_t)(2 * (double)(k + 4) + (double)(k + 5));
    return p ^ q;
}

static uint64_t got(uint64_t k) { return outer(k, k + 1, k + 2, k + 3, (double)(k + 4), (double)(k + 5)); }

static sigjmp_buf env;
static volatile int armed, nested;

static void jump(int sig) {
    handler(sig);
    if (!armed) return;
    if (sig == SIGALRM && (nested ^= 1)) raise(SIGUSR1); // jumps out of both handlers
    armed = 0;
    siglongjmp(env, sig);
}

#define JUMPS 5000
__attribute__((noinline)) static int jumps(uint64_t keep, double fkeep) {
    static volatile unsigned long n[2], wrong, moved;
    static uint64_t sp0;
    uint64_t sp;
    while (n[0] + n[1] < JUMPS) {
        int sig = sigsetjmp(env, 1);
        __asm__ volatile("mov %0, sp" : "=r"(sp));
        if (!sp0) sp0 = sp;
        if (sp != sp0) moved++;
        if (keep != 0x123456789abcdefull || fkeep != 2.5) wrong++;
        if (sig) {
            n[sig == SIGUSR1]++;
            if (got(n[0]) != want(n[0])) wrong++;
            continue;
        }
        armed = 1;
        for (uint64_t i = 1;; i++)
            if (got(i & 0xffff) != want(i & 0xffff)) wrong++;
    }
    printf("jumps out of one handler: %s, out of two: %s\n", n[0] > JUMPS / 3 ? "yes" : "no", n[1] > JUMPS / 3 ? "yes" : "no");
    printf("wrong after a jump: %lu, stack pointer moved: %lu\n", wrong, moved);
    return wrong || moved;
}

int main(void) {
    signal(SIGALRM, handler);
    struct itimerval t = {{0, 100}, {0, 100}};
    setitimer(ITIMER_REAL, &t, NULL);
    unsigned long wrong = 0;
    char buf[64];
    for (uint64_t i = 1; signals < 20000; i++) {
        uint64_t k = i & 0xffff;
        if (got(k) != want(k)) wrong++;
        memset(buf, (int)(k & 0x7f), sizeof buf); // a library call, where sshd-session crashed
        if (buf[0] != (char)(k & 0x7f) || buf[63] != buf[0]) wrong++;
    }
    printf("wrong results: %lu\n", wrong);
    signal(SIGUSR1, jump);
    signal(SIGALRM, jump);
    int bad = jumps(0x123456789abcdefull, 2.5);
    memset(&t, 0, sizeof t);
    setitimer(ITIMER_REAL, &t, NULL);
    return wrong || bad;
}
