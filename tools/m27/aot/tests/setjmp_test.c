// setjmp/longjmp in translated code: an x86 setjmp would save the bridge's frame, not the lifted caller's, and not the
// arm registers. Covers the six names, values kept in callee-saved registers across setjmp, the signal mask, a longjmp
// through an x86 qsort and out of a signal handler, nested and repeated jumps.
#include <setjmp.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static jmp_buf jb;
static sigjmp_buf sjb;

__attribute__((noinline)) static void deep(int n, int val) {
  if (n == 0) {
    // what longjmp finds in the callee-saved registers is not what setjmp's caller had there
    __asm__ volatile("mov x19, #1\n mov x20, #2\n mov x21, #3\n mov x22, #4\n mov x23, #5\n mov x24, #6\n"
                     "mov x25, #7\n mov x26, #8\n mov x27, #9\n mov x28, #10\n fmov d8, #1.0\n fmov d9, #3.0\n"
                     "fmov d10, #5.0\n fmov d15, #7.0" ::: "x19", "x20", "x21", "x22", "x23", "x24", "x25", "x26",
                     "x27", "x28", "d8", "d9", "d10", "d15");
    longjmp(jb, val);
  }
  deep(n - 1, val);
  __asm__ volatile("" ::: "memory");
}

__attribute__((noinline)) static long opaque(long x) {
  __asm__ volatile("" : "+r"(x));
  return x;
}

__attribute__((noinline)) static double opaqued(double x) {
  __asm__ volatile("" : "+w"(x));
  return x;
}

static int blocked(int sig) {
  sigset_t m;
  sigprocmask(SIG_BLOCK, NULL, &m);
  return sigismember(&m, sig);
}

static jmp_buf cmpjb;
static int cmp_calls;
static int cmp(const void *a, const void *b) {
  if (++cmp_calls == 5) longjmp(cmpjb, 9);
  return *(const int *)a - *(const int *)b;
}

static void on_usr1(int sig) {
  (void)sig;
  siglongjmp(sjb, 7);
}

// a chain of protected calls, as an interpreter makes them: each level has its own jmp_buf, and the innermost error
// travels out one level at a time
static int unwound;
static jmp_buf *outer[64];
__attribute__((noinline)) static void prot(int n) {
  jmp_buf here;
  volatile int mine = n * 7;
  outer[n] = &here;
  if (setjmp(here) == 0) {
    if (n == 40) longjmp(here, 1);
    prot(n + 1);
  } else {
    if (mine != n * 7) printf("prot %d: local lost\n", n);
    unwound++;
    if (n > 0) longjmp(*outer[n - 1], 1);
  }
}

int main(void) {
  // the plain case, and a value kept in a callee-saved register across the call
  long keep = opaque(0x1234567890ll);
  double keepd = opaqued(2.5);
  int r = setjmp(jb);
  if (r == 0) deep(10, 42);
  printf("setjmp: %d, kept %s %s\n", r, keep == 0x1234567890ll ? "ok" : "LOST", keepd == 2.5 ? "ok" : "LOST");

  r = setjmp(jb);
  if (r == 0) deep(3, 0);
  printf("longjmp 0 gives %d\n", r);

  volatile int count = 0;
  r = setjmp(jb);
  count++;
  if (count < 3) longjmp(jb, count);
  printf("again: %d, count %d\n", r, count);

  // _setjmp/_longjmp leave the mask alone, setjmp/longjmp take it back
  r = _setjmp(jb);
  if (r == 0) {
    sigset_t m;
    sigemptyset(&m);
    sigaddset(&m, SIGUSR2);
    sigprocmask(SIG_BLOCK, &m, NULL);
    _longjmp(jb, 5);
  }
  printf("_longjmp: %d, SIGUSR2 blocked %d\n", r, blocked(SIGUSR2));
  sigset_t none;
  sigemptyset(&none);
  sigprocmask(SIG_SETMASK, &none, NULL);
  r = setjmp(jb);
  if (r == 0) {
    sigset_t m;
    sigemptyset(&m);
    sigaddset(&m, SIGUSR2);
    sigprocmask(SIG_BLOCK, &m, NULL);
    longjmp(jb, 6);
  }
  printf("longjmp: %d, SIGUSR2 blocked %d\n", r, blocked(SIGUSR2));

  // sigsetjmp with and without the mask
  r = sigsetjmp(sjb, 0);
  if (r == 0) {
    sigset_t m;
    sigemptyset(&m);
    sigaddset(&m, SIGUSR2);
    sigprocmask(SIG_BLOCK, &m, NULL);
    siglongjmp(sjb, 3);
  }
  printf("siglongjmp, mask not saved: %d, SIGUSR2 blocked %d\n", r, blocked(SIGUSR2));
  sigprocmask(SIG_SETMASK, &none, NULL);

  // out of a signal handler: the handler runs with SIGUSR1 blocked, the jump takes the saved mask back
  signal(SIGUSR1, on_usr1);
  r = sigsetjmp(sjb, 1);
  if (r == 0) {
    raise(SIGUSR1);
    printf("handler returned\n");
  }
  printf("from a signal handler: %d, SIGUSR1 blocked %d\n", r, blocked(SIGUSR1));

  // out of a callback of x86 code
  int v[] = {5, 3, 9, 1, 7, 2, 8, 6, 4, 0};
  r = setjmp(cmpjb);
  if (r == 0) qsort(v, 10, sizeof v[0], cmp);
  printf("from a qsort callback: %d after %d calls\n", r, cmp_calls);
  cmp_calls = 100;
  qsort(v, 10, sizeof v[0], cmp);
  printf("qsort afterwards: %d %d %d\n", v[0], v[5], v[9]);

  // nested buffers, each jumped to in turn
  unwound = 0;
  prot(0);
  printf("chain: %d levels\n", unwound);

  // many jumps from varying depths
  long sum = 0;
  for (int i = 0; i < 100000; i++) {
    volatile int got = setjmp(jb);
    if (got == 0) deep(i % 17, i % 5 + 1);
    sum += got;
  }
  printf("loop: %ld\n", sum);
  return 0;
}
