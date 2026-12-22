// difftest: flags="-O1 -Wno-everything"
// The signals of brk, udf, a call through NULL, abort and a bad load, each caught and left with siglongjmp.
#include <setjmp.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
static sigjmp_buf jb; static volatile int code;
static void h(int s, siginfo_t *i, void *u) { code = i->si_code; siglongjmp(jb, s); }
__attribute__((noinline)) static void go(int k) { void (*volatile f)(void) = 0; volatile int *volatile p = (int *)8; double d = k * 1.5;
  switch (k) { case 0: __asm__ volatile("brk #1"); break; case 1: __builtin_debugtrap(); break; case 2: __asm__ volatile("udf #7"); break; case 3: f(); break; case 4: abort(); case 5: *p = 1; break; case 6: raise(SIGTRAP); break; }
  printf("came back %g\n", d); }
int main(void) { setvbuf(stdout, 0, _IOLBF, 0); int all[] = {SIGTRAP, SIGILL, SIGSEGV, SIGBUS, SIGABRT}; struct sigaction sa = {.sa_sigaction = h, .sa_flags = SA_SIGINFO}; for (int i = 0; i < 5; i++) sigaction(all[i], &sa, 0);
  for (volatile int k = 0; k < 7; k++) { int s = sigsetjmp(jb, 1); if (s) printf("%d: signal %d\n", k, s); else go(k); } return 0; }
