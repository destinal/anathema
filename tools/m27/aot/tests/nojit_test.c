// Translated code cannot run arm64 code it writes at run time, so m27aot refuses it executable memory and a JIT falls
// back to its interpreter. Probes the ways a macOS JIT gets such memory, then runs PCRE2 with its JIT requested: the
// JIT compile is refused and pcre2_match interprets the pattern (Lite XL died branching into sljit's arm64 code).
// Build: link a PCRE2 (10.x) static library built with SUPPORT_JIT for arm64, -DPCRE2_CODE_UNIT_WIDTH=8 -DPCRE2_STATIC.
#define PCRE2_CODE_UNIT_WIDTH 8
#include <errno.h>
#include <mach/mach.h>
#include <mach/mach_vm.h>
#include <pcre2.h>
#include <pthread.h>
#include <stdio.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <unistd.h>

// the raw system call, as Go and static code make it: carry set means it failed
static int raw_mmap_refused(size_t len) {
  register long x0 __asm__("x0") = 0, x1 __asm__("x1") = (long)len, x2 __asm__("x2") = PROT_READ | PROT_WRITE | PROT_EXEC;
  register long x3 __asm__("x3") = MAP_PRIVATE | MAP_ANON | MAP_JIT, x4 __asm__("x4") = -1, x5 __asm__("x5") = 0;
  register long x16 __asm__("x16") = 197; /* SYS_mmap */
  long carry;
  __asm__ volatile("svc #0x80\n\tcset %1, cs" : "+r"(x0), "=r"(carry) : "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x5), "r"(x16) : "memory", "cc");
  return carry != 0;
}

int main(void) {
  size_t pg = (size_t)getpagesize();
  void *p = mmap(NULL, pg, PROT_READ | PROT_WRITE | PROT_EXEC, MAP_PRIVATE | MAP_ANON | MAP_JIT, -1, 0);
  printf("mmap MAP_JIT: %s\n", p == MAP_FAILED ? (errno == EPERM ? "refused (EPERM)" : "refused") : "GRANTED");
  p = mmap(NULL, pg, PROT_READ | PROT_WRITE | PROT_EXEC, MAP_PRIVATE | MAP_ANON, -1, 0);
  printf("mmap rwx: %s\n", p == MAP_FAILED ? "refused" : "GRANTED");
  // write, then make it executable (W^X JITs)
  char *rw = mmap(NULL, pg, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
  printf("mmap rw: %s\n", rw == MAP_FAILED ? "REFUSED" : "granted");
  rw[0] = 1;
  printf("mprotect to r-x: %s\n", mprotect(rw, pg, PROT_READ | PROT_EXEC) ? "refused" : "GRANTED");
  printf("mprotect to r--: %s\n", mprotect(rw, pg, PROT_READ) ? "REFUSED" : "granted");
  kern_return_t kr = mach_vm_protect(mach_task_self(), (mach_vm_address_t)rw, pg, 0, VM_PROT_READ | VM_PROT_EXECUTE);
  printf("mach_vm_protect to r-x: %s\n", kr == KERN_SUCCESS ? "GRANTED" : "refused");
  printf("pthread_jit_write_protect_supported_np: %d\n", pthread_jit_write_protect_supported_np());
  munmap(rw, pg);
  printf("raw mmap syscall MAP_JIT: %s\n", raw_mmap_refused(pg) ? "refused" : "GRANTED");

  // PCRE2 with the JIT requested
  int err;
  PCRE2_SIZE off;
  pcre2_code *re = pcre2_compile((PCRE2_SPTR) "(\\w+)@(\\w+)\\.com", PCRE2_ZERO_TERMINATED, 0, &err, &off, NULL);
  if (!re) {
    printf("pcre2_compile failed\n");
    return 1;
  }
  int jr = pcre2_jit_compile(re, PCRE2_JIT_COMPLETE);
  printf("pcre2_jit_compile: %s\n", jr == 0 ? "GRANTED" : "refused, interpreting");
  pcre2_match_data *md = pcre2_match_data_create_from_pattern(re, NULL);
  const char *subject = "write to anna@example.com or bob@test.com";
  int found = 0;
  char got[128] = "";
  for (PCRE2_SIZE start = 0;;) {
    int rc = pcre2_match(re, (PCRE2_SPTR)subject, strlen(subject), start, 0, md, NULL);
    if (rc < 0) break;
    PCRE2_SIZE *ov = pcre2_get_ovector_pointer(md);
    char user[32], host[32];
    snprintf(user, sizeof user, "%.*s", (int)(ov[3] - ov[2]), subject + ov[2]);
    snprintf(host, sizeof host, "%.*s", (int)(ov[5] - ov[4]), subject + ov[4]);
    snprintf(got + strlen(got), sizeof got - strlen(got), "%s%s at %s", found ? ", " : "", user, host);
    found++;
    start = ov[1];
  }
  printf("pcre2_match: %d matches: %s\n", found, got);
  pcre2_match_data_free(md);
  pcre2_code_free(re);
  return 0;
}
