/* The real rt/aot_rt.c and rt/aot_x86.s on Linux, with a lifted function (src/callsites.rs, call_with) that calls a native
 * one with 22 stack words: has each of them arrived? */
#include "aot_rt.c"

int pthread_main_np(void) { return 1; }
pthread_introspection_hook_t pthread_introspection_hook_install(pthread_introspection_hook_t h) { return 0; }
int sysctlbyname(const char *n, void *o, size_t *ol, void *nw, size_t nl) { return -1; }
void aot_eh_init(void) {}
/* what m27aot writes for each program */
char __aot_img[0x8000]; /* the lifted code loads the GOT slot, though it does not need it */
const char aot_name[] = "stack_words";
const aot_fent aot_ftab[1];
const u64 aot_nftab, aot_code_lo, aot_code_hi, aot_tlv_sect[2];
/* the runtime's names as macOS spells them */
void m_xcall(xframe *f) __asm__("_aot_xcall"); void aot_xcall(xframe *f) { m_xcall(f); }
void m_bridge(cpu_t *c) __asm__("_B_0"); void B_0(cpu_t *c) { m_bridge(c); }
void m_generic(cpu_t *c, u64 t) __asm__("_aot_call_generic"); void m_generic(cpu_t *c, u64 t) { aot_call_generic(c, t); }
void m_enter(eframe *f) __asm__("_aot_enter_c"); void m_enter(eframe *f) { abort(); }
void m_typed(eframe *f) __asm__("_aot_enter_typed_c"); void m_typed(eframe *f) { abort(); }
void m_setjmp(void) __asm__("_aot_setjmp_c"); void m_setjmp(void) { abort(); }
void m_resume(void) __asm__("__Unwind_Resume"); void m_resume(void) { abort(); }

volatile u64 got[24];
/* x6 and x7 come first: the x86_64 convention has only six registers */
__attribute__((naked)) void callee(void) __asm__("_$s4Test4wideyyF");
void callee(void) {
    __asm__("lea 8(%rsp), %rsi\n lea got(%rip), %rdi\n mov $24, %ecx\n cld\n rep movsq\n ret");
}
void U_100000100(cpu_t *c, u32 e);

static cpu_t *cpu;
static u64 left;
static void look(void) { left = cpu->xwords; }

int main(void) {
    cpu_t *c = aot_cpu();
    int bad = 0;
    U_100000100(c, 0);
    for (int i = 0; i < 24; i++) {
        u64 want = i < 2 ? 7 + i : 98 + i;
        if (got[i] != want) bad = 1, printf("word %d: %llu instead of %llu\n", i, (unsigned long long)got[i], (unsigned long long)want);
    }
    if (c->xwords) bad = 1, printf("the count is left for the next call\n");
    /* a wrong count must not read past the end of the stack */
    c->sp = c->stack_hi - 20 * 8;
    c->xwords = 100;
    if (xstack_words(c, (u64)callee) != 20) bad = 1, printf("read past the end of the stack\n");
    /* and a call that nothing is known about gets what every call got */
    c->sp = c->stack_hi - 4096;
    if (xstack_words(c, (u64)callee) != XSTACK_MIN) bad = 1, printf("not %d words\n", XSTACK_MIN);
    /* a count that its own call never asked for (a lifted function, objc_msgSend) reaches the next native call: more words
     * than it takes, but no more than the window, and only that once */
    c->xwords = 100000;
    if (xstack_words(c, (u64)callee) != XSTACK_MAX || xstack_words(c, (u64)callee) != XSTACK_MIN) bad = 1, printf("a left-over count is not limited\n");
    /* it is used up before the callee runs, so a callee that throws leaves nothing behind either */
    cpu = c, c->xwords = 22, left = 1;
    aot_call_generic(c, (u64)look);
    if (left) bad = 1, printf("the callee runs with the count still set\n");
    return bad;
}
