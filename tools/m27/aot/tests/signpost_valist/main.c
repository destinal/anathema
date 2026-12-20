/* The bridge m27aot writes for __swift_os_signpost_with_format (bridge.c, from the unit test in src/bridge.rs) with the
 * real rt/aot_rt.c and rt/aot_x86.s on Linux: the callee is native and prints its va_list. */
#include "aot_rt.c"
#include <stdarg.h>

void B_0(cpu_t *c); /* bridge.c */

int pthread_main_np(void) { return 1; }
pthread_introspection_hook_t pthread_introspection_hook_install(pthread_introspection_hook_t h) { return 0; }
int sysctlbyname(const char *n, void *o, size_t *ol, void *nw, size_t nl) { return -1; }
void aot_eh_init(void) {}
/* what m27aot writes for each program; nothing here gets to them */
char __aot_img[1];
const char aot_name[] = "signpost_valist";
const aot_fent aot_ftab[1];
const u64 aot_nftab, aot_code_lo, aot_code_hi, aot_tlv_sect[2];
void m_xcall(xframe *f) __asm__("_aot_xcall"); void aot_xcall(xframe *f) { m_xcall(f); }
void m_enter(eframe *f) __asm__("_aot_enter_c"); void m_enter(eframe *f) { abort(); }
void m_typed(eframe *f) __asm__("_aot_enter_typed_c"); void m_typed(eframe *f) { abort(); }
void m_setjmp(void) __asm__("_aot_setjmp_c"); void m_setjmp(void) { abort(); }
void m_resume(void) __asm__("__Unwind_Resume"); void m_resume(void) { abort(); }

static char said[200];
void callee(void *dso, void *ra, void *log, unsigned char type, const char *name, u64 id, const char *format, va_list args)
    __asm__("__swift_os_signpost_with_format");
void callee(void *dso, void *ra, void *log, unsigned char type, const char *name, u64 id, const char *format, va_list args) {
    int n = snprintf(said, sizeof said, "%s %d %llx ", name, type, (unsigned long long)id);
    vsnprintf(said + n, sizeof said - n, format, args);
}

int main(void) {
    cpu_t *c = aot_cpu();
    /* an arm64 va_list: a pointer to the caller's 8-byte argument slots */
    static u64 slots[] = {42, (u64)"window", 0x4002000000000000 /* 2.25 */, 7};
    c->x[3] = 2;
    c->x[4] = (u64)"Dock";
    c->x[5] = 0xabc;
    c->x[6] = (u64)"%d %s %.2f %ld";
    c->x[7] = (u64)slots;
    B_0(c);
    printf("%s\n", said);
    return strcmp(said, "Dock 2 abc 42 window 2.25 7") != 0;
}
