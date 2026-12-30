/* rt/aot_abi.c itself, compiled for Linux: the bridges that allocate or free memory of their own around a native call, in a
 * program whose malloc and free are lifted code (zone.h). The native side is played by this program. */
#include "aot_abi.c"
#include <stdarg.h>
#include <sys/wait.h>
#include <unistd.h>
#include "zone.h"

char __aot_img[1];
void *_NSConcreteGlobalBlock[32];
static u8 mem[CPU_PRE + sizeof(cpu_t)] __attribute__((aligned(64)));
static u64 armstack[4096] __attribute__((aligned(16)));
cpu_t *aot_cpu(void) { return (cpu_t *)(mem + CPU_PRE); }
void aot_err(const char *f, ...) { va_list a; va_start(a, f); vprintf(f, a); va_end(a); }
const char *aot_env(const char *n) { return getenv(n); }
int aot_find_fn(u64 pc, void (**fn)(cpu_t *, u32), u32 *entry) { return 0; }
int aot_is_entry(u64 t) { return 0; }
int aot_is_go(void) { return 0; }
void aot_go_leave(cpu_t *c) {}
void aot_call_vaint(cpu_t *c, u64 t, u32 n) { abort(); }
mach_port_t mach_task_self(void) { return 0; }
int mach_vm_read_overwrite(mach_port_t t, mach_vm_address_t a, mach_vm_size_t n, mach_vm_address_t d, mach_vm_size_t *g) { memcpy((void *)d, (void *)a, n); *g = n; return 0; }
void *_Block_copy(const void *b) { zone(NULL); return (void *)b; } /* it allocates */
void m_resume(void *e) __asm__("__Unwind_Resume"); void m_resume(void *e) { abort(); }
void m_enter(eframe *f) __asm__("_aot_enter_c"); void m_enter(eframe *f) { abort(); }
void m_setjmp(void) __asm__("_aot_setjmp_c"); void m_setjmp(void) { abort(); }
void m_typed(eframe *f) __asm__("_aot_enter_typed_c"); void m_typed(eframe *f) { aot_enter_typed_c(f); }
void m_xcall(xframe *f) __asm__("_aot_xcall"); void aot_xcall(xframe *f) { m_xcall(f); }

/* the native call: what arrived, two results, and an exception if the callee throws */
static u64 in[9], words, thrown;
void aot_call_generic(cpu_t *c, u64 target) {
    memcpy(in, c->x, sizeof in), words = c->xwords, c->xwords = 0;
    if (thrown) { CEXC(c) = thrown; return; }
    u64 r = ((u64 (*)(u64, u64, u64, u64, u64, u64))target)(in[0], in[1], in[2], in[3], in[4], in[5]);
    c->x[0] = r, c->x[1] = 0x1111, c->v[0].d[0] = 0x2222;
}
static int same(cpu_t *c, u64 r) { return KEPT && c->x[0] == r && c->x[1] == 0x1111 && c->v[0].d[0] == 0x2222; }

static cpu_t *arm(u64 a, u64 b, u64 d, u64 e) {
    cpu_t *c = aot_cpu();
    memset(mem, 0, sizeof mem);
    c->sp = (u64)&armstack[1024], c->stack_lo = (u64)armstack, c->stack_hi = (u64)&armstack[4096];
    c->x[0] = a, c->x[1] = b, c->x[2] = d, c->x[3] = e, c->x[4] = 44, c->x[5] = 55, c->x[6] = 66, c->x[7] = 77, c->x[8] = 88;
    memset(armstack, 0, sizeof armstack), thrown = 0;
    return c;
}

/* ---- the Objective-C runtime: one method */
static const char types[] = "v48@0:8{CGRect=dddd}16";
static void method(void) {}
u64 object_getClass(u64 o) { return o; }
u64 class_getSuperclass(u64 c) { return 0; }
void *class_getInstanceMethod(u64 c, u64 sel) { return (void *)types; }
const char *method_getTypeEncoding(void *m) { return types; }
u64 method_getName(void *m) { return (u64)"setFrame:"; }
u64 method_getImplementation(void *m) { return (u64)method; }
const char *sel_getName(u64 sel) { return (const char *)sel; }

/* ---- C callees */
static u64 ciphers(u64 ctx, uint32_t *o, size_t *n) { for (size_t i = 0; i < *n; i++) o[i] = 0x1300 + i; return ctx == 7 ? 5 : 6; }
static u64 set_ciphers(u64 ctx, const uint32_t *o, size_t n) { return ctx * 100 + o[0] * 10 + o[n - 1]; }
static u64 oid_len(u64 minor, const void *oid, u64 d) { u32 n; memcpy(&n, oid, 4); return n * 100 + minor * 10 + d; }
static u64 send_list(u64 port, u64 to, const void *list) { u32 n; memcpy(&n, list, 4); return port * 100 + to * 10 + n; }
static u64 make_port(u64 client, u64 name, u64 proc, u64 refcon, u64 port) { return client * 1000 + name * 100 + port; }
static u64 five(void) { return 5; }
static wchar_t wide[5000];
static int wprint(u64 f, u64 n, const wchar_t *fmt, int a, double d) { return f * 1000 + n * 100 + a * 10 + (int)d; }

static void imp(void) {
    cpu_t *c = arm((u64)types, 0, 0, 0);
    ZONED(aot_get_imp(c, (u64)method_getImplementation, 1));
    check("method_getImplementation: x0 is the method's code", KEPT && c->x[0] == (u64)method);
}
static void ssl(void) {
    uint16_t s[4] = {0};
    size_t n = 3;
    cpu_t *c = arm(7, (u64)s, (u64)&n, 0);
    ZONED(aot_ssl_cipher(c, (u64)ciphers, 0));
    check("SSLGetEnabledCiphers: context, count and result", same(c, 5) && s[0] == 0x1300 && s[2] == 0x1302);
    uint16_t t[2] = {3, 4};
    c = arm(7, (u64)t, 2, 0);
    ZONED(aot_ssl_cipher(c, (u64)set_ciphers, 1));
    check("SSLSetEnabledCiphers: context, count and result", same(c, 734));
    c = arm(7, (u64)t, 2, 0), thrown = 0x7707;
    ZONED(aot_ssl_cipher(c, (u64)set_ciphers, 1));
    check("an exception on its way waits until free is done", KEPT && CEXC(c) == 0x7707);
}
static void gss(void) {
    struct { u32 len, pad; const char *el; } oid = {9, 0, "123456789"};
    cpu_t *c = arm(4, (u64)&oid, 3, 0);
    ZONED(aot_gss(c, (u64)oid_len, GSS_OID_IN << 4));
    check("a GSS call with a name's type", same(c, 943));
}
static void midi(void) {
    u8 list[32] = {1};
    list[12] = 3;
    cpu_t *c = arm(2, 3, (u64)list, 0);
    ZONED(aot_midi(c, (u64)send_list, 0));
    check("MIDISend: port, destination and result", same(c, 231));
    c = arm(2, 3, (u64)method, 9);
    ZONED(aot_midi(c, (u64)make_port, 3));
    check("MIDIInputPortCreate: client, name and port", KEPT && c->x[0] == 2344 && ((midiwrap *)in[3])->refcon == (void *)9);
    u64 block[4] = {0};
    c = arm(2, 3, 4, (u64)block);
    ZONED(aot_midi(c, (u64)make_port, 5));
    check("MIDIInputPortCreateWithBlock: client, name and port", KEPT && c->x[0] == 2344 && ((midiblk *)in[3])->arm == (u64)block);
}
static void async(void) {
    /* two calls with one context: the first never came back, its record is freed by the second */
    static u64 ctx[4];
    cpu_t *c = arm(1, 2, 3, 4);
    c->x[22] = (u64)ctx, c->xwords = 22;
    ZONED((aot_when_back(c, NULL, NULL), aot_when_back(c, NULL, NULL), aot_call_generic(c, (u64)five)));
    check("an async Swift call: arguments and the count of its stack words",
          KEPT && in[0] == 1 && in[1] == 2 && in[3] == 4 && in[7] == 77 && in[8] == 88 && words == 22);
}
/* free(NULL) is a call of the program's free as well */
static int nprint(void *a, void *b, const char *f, ...) {
    va_list ap;
    va_start(ap, f);
    int i = va_arg(ap, int);
    double d = va_arg(ap, double);
    va_end(ap);
    return a == (void *)2 && b == (void *)3 && !strcmp(f, "%d %f") && i == 6 && d == 4 ? 2364 : -1;
}
static void plain_format(void) {
    cpu_t *c = arm(2, 3, (u64)"%d %f", 0);
    double d = 4;
    ((u64 *)c->sp)[0] = 6, memcpy(&((u64 *)c->sp)[1], &d, 8);
    ZONED(aot_call_fmt(c, (u64)nprint, 3, 2, 0));
    check("a format that needs no buffer", KEPT && c->x[0] == 2364);
}
static void wide_format(void) {
    for (int i = 0; i < 4999; i++) wide[i] = 'x';
    memcpy(wide + 4000, L"%d %f", 5 * sizeof(wchar_t));
    cpu_t *c = arm(2, 3, (u64)wide, 0);
    double d = 4;
    ((u64 *)c->sp)[0] = 6, memcpy(&((u64 *)c->sp)[1], &d, 8);
    ZONED(aot_call_fmt(c, (u64)wprint, 3, 2, F_WPRINTF));
    check("a wide format longer than the buffer for it", KEPT && c->x[0] == 2364);
}

/* each in a process of its own: a lost argument can crash the callee */
int main(void) {
    static void (*const cases[])(void) = { imp, ssl, gss, midi, async, plain_format, wide_format };
    for (int i = 0; i < sizeof cases / sizeof *cases; i++) {
        fflush(stdout);
        int st = 0, pid = fork();
        if (!pid) cases[i](), fflush(stdout), _exit(failed);
        waitpid(pid, &st, 0);
        if (WIFSIGNALED(st)) printf("FAIL case %d ends with signal %d\n", i, WTERMSIG(st));
        failed |= st != 0;
    }
    return failed;
}
