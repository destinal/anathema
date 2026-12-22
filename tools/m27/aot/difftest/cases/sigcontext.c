// difftest: flags=-O1
// E5: what a SA_SIGINFO handler sees and changes in ucontext_t: the arm64 registers at the fault, a pc moved past the
// faulting instruction, results put into registers, on the normal and on the alternate stack.
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/ucontext.h>
#include <unistd.h>
static volatile int calls;
static char *bad;
static struct { unsigned long x1, x19, off, sp, lr; int sig, code, addr, size; unsigned insn; } seen;
static unsigned long pc0;
static void skip(int sig, siginfo_t *si, void *v) {
  ucontext_t *u = v;
  _STRUCT_ARM_THREAD_STATE64 *s = &u->uc_mcontext->__ss;
  calls++;
  seen.sig = sig, seen.code = si->si_code, seen.addr = (char *)si->si_addr == bad;
  seen.x1 = s->__x[1], seen.x19 = s->__x[19], seen.size = u->uc_mcsize == sizeof(*u->uc_mcontext);
  seen.off = __darwin_arm_thread_state64_get_pc(*s) - pc0, seen.sp = __darwin_arm_thread_state64_get_sp(*s) & 15;
  seen.insn = *(unsigned *)__darwin_arm_thread_state64_get_pc(*s);
  s->__x[0] = 0x1234;
  __darwin_arm_thread_state64_set_pc_fptr(*s, (void *)(__darwin_arm_thread_state64_get_pc(*s) + 4));
}
__attribute__((noinline)) static unsigned long load(char *p) {
  register unsigned long r __asm("x0") = 7;
  register char *a __asm("x1") = p;
  register unsigned long k __asm("x19") = 0x1919;
  __asm__ volatile("adr x9, 1f\n str x9, %3\n1: ldr x0, [x1]\n" : "+r"(r), "+r"(a), "+r"(k), "=m"(pc0) : : "x9", "memory");
  return r + (k - 0x1919);
}
static void show(const char *w, unsigned long r) {
  printf("%s: got %#lx, calls %d, sig %d code %d addr %d x1 %d x19 %#lx pc+%ld sp&15 %ld insn %#x size %d\n", w, r, calls,
         seen.sig, seen.code, seen.addr, seen.x1 == (unsigned long)bad, seen.x19, seen.off, seen.sp, seen.insn, seen.size);
  memset(&seen, 0, sizeof seen);
}
static void neon(int sig, siginfo_t *si, void *v) {
  ucontext_t *u = v;
  calls++;
  seen.x1 = (unsigned long)u->uc_mcontext->__ns.__v[17];
  u->uc_mcontext->__ns.__v[17] = 0x77;
}
__attribute__((noinline)) static unsigned long vec(void) {
  unsigned long r, x0;
  __asm__ volatile("mov x9, #0x99\n fmov d17, x9\n mov x0, %1\n mov x1, %2\n mov x16, #37\n svc #0x80\n fmov %0, d17"
                   : "=r"(r) : "r"((long)getpid()), "r"((long)SIGUSR1) : "x0", "x1", "x9", "x16", "x17", "v17", "memory", "cc");
  return r;
}
int main(void) {
  setvbuf(stdout, 0, _IOLBF, 0);
  bad = mmap(0, 16384, PROT_NONE, MAP_ANON | MAP_PRIVATE, -1, 0);
  struct sigaction sa = {.sa_sigaction = skip, .sa_flags = SA_SIGINFO};
  sigaction(SIGBUS, &sa, 0), sigaction(SIGSEGV, &sa, 0);
  show("load", load(bad));
  show("again", load(bad));
  stack_t ss = {.ss_sp = malloc(65536), .ss_size = 65536};
  sigaltstack(&ss, 0);
  sa.sa_flags |= SA_ONSTACK;
  sigaction(SIGBUS, &sa, 0), sigaction(SIGSEGV, &sa, 0);
  show("on the signal stack", load(bad));
  signal(SIGSEGV, SIG_DFL), signal(SIGBUS, SIG_DFL);
  (void)neon, (void)vec;
  return 0;
}
