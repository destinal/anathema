/* rt/aot_abi.c itself, compiled for Linux: arm code gets a native method's IMP and calls it through the pointer, as a
 * method swizzle does. The Objective-C runtime it looks up with dlsym is played by this program (see array_args). */
#include "aot_abi.c"
#include <stdarg.h>

typedef struct { double m[16]; } T;   /* CATransform3D */
typedef struct { double x, y, w, h; } R;
#define TENC "{CATransform3D=dddddddddddddddd}"
#define RENC "{CGRect={CGPoint=dd}{CGSize=dd}}"

static int failed;
static void check(const char *what, int ok) { printf("%s %s\n", ok ? "ok  " : "FAIL", what); failed |= !ok; }

/* ---- native methods */
static T got;
static u64 got_self, got_sel;
static void set_transform(u64 self, u64 sel, T t) { got = t; got_self = self; got_sel = sel; }
static R rect(u64 self, u64 sel, double k) { return (R){k, 2 * k, 3 * k, 4 * k}; }
static u64 is_on(u64 self, u64 sel) { return 0xabcdef00; } /* a BOOL: only al counts */
static u64 plain(u64 self, u64 sel, u64 a) { return a + 1; }
static void former(u64 self, u64 sel, T t) { got = t; got.m[0] += 100; }

/* ---- the Objective-C runtime: a method is one of these, a class any number, a selector its name */
typedef struct { const char *sel, *enc; void *imp; } method;
static method methods[] = {
    { "setTransform:", "v144@0:8" TENC "16", set_transform },
    { "rect:", RENC "24@0:8d16", rect },
    { "isOn", "B16@0:8", is_on },
    { "plain:", "Q24@0:8Q16", plain },
    { "methodForSelector:", "^?24@0:8:16", 0 },
    { "former:", "v144@0:8" TENC "16", former },
};
static int in_msgforward;
void m_forward(void) __asm__("_objc_msgForward"); void m_forward(void) { in_msgforward = 1; }
u64 object_getClass(u64 o) { return o; }
u64 class_getSuperclass(u64 c) { return c; }
method *class_getInstanceMethod(u64 c, const char *sel) {
    aot_cpu()->x[0] = 0xbad; /* +resolveInstanceMethod: was arm code */
    for (unsigned i = 0; i < sizeof methods / sizeof *methods; i++) if (!strcmp(methods[i].sel, sel)) return &methods[i];
    return NULL;
}
const char *method_getTypeEncoding(method *m) { return m->enc; }
const char *method_getName(method *m) { return m->sel; }
const char *sel_getName(const char *sel) { return sel; }
static void *get_imp(u64 cls, const char *sel) { method *m = class_getInstanceMethod(cls, sel); return m && m->imp ? m->imp : m_forward; }
static void *of_method(method *m) { return m->imp; }
static void *set_imp(method *m, void *n) { void *o = m->imp; m->imp = n; return o; }
static void *replace(u64 cls, const char *sel, void *n, const char *t) { return set_imp(class_getInstanceMethod(cls, sel), n); }
static void *method_for(u64 self, u64 cmd, const char *sel) { return get_imp(self, sel); }
static u64 block[4], tramp;
u64 imp_getBlock(u64 imp) { return imp == tramp ? (u64)block : 0; }

/* ---- the rest of the runtime */
char __aot_img[1];
void *_NSConcreteGlobalBlock[32];
static u8 mem[CPU_PRE + sizeof(cpu_t)] __attribute__((aligned(64)));
static u64 armstack[4096] __attribute__((aligned(16)));
cpu_t *aot_cpu(void) { return (cpu_t *)(mem + CPU_PRE); }
void aot_err(const char *f, ...) { va_list a; va_start(a, f); vprintf(f, a); va_end(a); }
static int lifted_ok;
static void lifted_block(cpu_t *c, u32 e) { lifted_ok = c->x[0] == (u64)block && c->x[1] == 0x5e1f && ((T *)c->x[2])->m[0] == 1; }
int aot_find_fn(u64 pc, void (**fn)(cpu_t *, u32), u32 *entry) { if (pc != 0xa000) return 0; *fn = lifted_block; *entry = 0; return 1; }
int aot_is_entry(u64 t) { return 0; }
int aot_is_go(void) { return 0; }
void aot_go_leave(cpu_t *c) {}
void aot_call_vaint(cpu_t *c, u64 t, u32 n) { abort(); }
mach_port_t mach_task_self(void) { return 0; }
int mach_vm_read_overwrite(mach_port_t t, mach_vm_address_t a, mach_vm_size_t n, mach_vm_address_t d, mach_vm_size_t *g) { memcpy((void *)d, (void *)a, n); *g = n; return 0; }
void *_Block_copy(const void *b) { return (void *)b; }
/* referenced by aot_x86.s only */
void m_resume(void *e) __asm__("__Unwind_Resume"); void m_resume(void *e) { abort(); }
void m_enter(eframe *f) __asm__("_aot_enter_c"); void m_enter(eframe *f) { abort(); }
void m_setjmp(void) __asm__("_aot_setjmp_c"); void m_setjmp(void) { abort(); }
void m_typed(eframe *f) __asm__("_aot_enter_typed_c"); void m_typed(eframe *f) { abort(); }
void m_xcall(xframe *f) __asm__("_aot_xcall"); void aot_xcall(xframe *f) { m_xcall(f); }
void aot_call_generic(cpu_t *c, u64 target) {
    xframe f = { .target = target };
    memcpy(f.gpr, c->x, sizeof f.gpr);
    aot_xcall(&f);
    c->x[0] = f.orax;
}

static cpu_t *arm(u64 x0, const void *x1, const void *x2, const void *x3) {
    cpu_t *c = aot_cpu();
    memset(mem, 0, sizeof mem);
    c->sp = (u64)&armstack[2048];
    c->x[0] = x0, c->x[1] = (u64)x1, c->x[2] = (u64)x2, c->x[3] = (u64)x3;
    return c;
}
/* what aot_icall does with a target it knows nothing else about */
static int through_pointer(cpu_t *c, u64 imp) { int n = aot_call_imp(c, imp); if (!n) aot_call_generic(c, imp); return n; }
static const T id = {{1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, -.25, .25, 0, 1}};
static int moved(const void *sel) { return !memcmp(&got, &id, sizeof got) && got_self == 0x5e1f && got_sel == (u64)sel; }

int main(void) {
    const char *st = "setTransform:";
    cpu_t *c = arm(7, st, 0, 0);
    aot_get_imp(c, (u64)get_imp, 0);
    u64 imp = c->x[0];
    check("class_getMethodImplementation gives the IMP itself", imp == (u64)set_transform);
    c = arm(0x5e1f, st, &id, 0);
    through_pointer(c, imp);
    check("a CATransform3D reaches the former implementation of a swizzled method", moved(st));

    c = arm(7, "rect:", 0, 0);
    aot_get_imp(c, (u64)get_imp, 0);
    imp = c->x[0];
    c = arm(0x5e1f, "rect:", 0, 0);
    c->v[0].df[0] = 3;
    through_pointer(c, imp);
    check("a CGRect comes back in d0..d3", c->v[0].df[0] == 3 && c->v[1].df[0] == 6 && c->v[2].df[0] == 9 && c->v[3].df[0] == 12);

    c = arm((u64)&methods[2], 0, 0, 0);
    aot_get_imp(c, (u64)of_method, 1);
    imp = c->x[0];
    c = arm(0x5e1f, "isOn", 0, 0);
    through_pointer(c, imp);
    check("method_getImplementation: a BOOL is extended", imp == (u64)is_on && c->x[0] == 0);

    c = arm(7, "plain:", 0, 0);
    aot_get_imp(c, (u64)get_imp, 0);
    imp = c->x[0];
    c = arm(0x5e1f, "plain:", (void *)41, 0);
    check("a method of plain arguments keeps the plain call", !through_pointer(c, imp) && c->x[0] == 42);

    c = arm((u64)&methods[5], (void *)set_transform, 0, 0);
    aot_get_imp(c, (u64)set_imp, 2);
    imp = c->x[0];
    c = arm(0x5e1f, "former:", &id, 0);
    through_pointer(c, imp);
    check("method_setImplementation: the former one is known", imp == (u64)former && got.m[0] == 101 && got.m[13] == .25);

    /* no entry yet for this one: known through methodForSelector: alone */
    methods[0].imp = former;
    imps[imp_slot((u64)former)] = NULL;
    c = arm(7, st, (void *)set_transform, "types");
    aot_get_imp(c, (u64)replace, 3);
    imp = c->x[0];
    c = arm(0x5e1f, st, &id, 0);
    check("class_replaceMethod: the former one is known", imp == (u64)former && through_pointer(c, imp) && got.m[0] == 101);

    imps[imp_slot((u64)set_transform)] = NULL;
    c = arm(0x5e1f, "methodForSelector:", st, 0);
    aot_msgsend(c, (u64)method_for, (u64)method_for, 0);
    imp = c->x[0];
    memset(&got, 0, sizeof got);
    c = arm(0x5e1f, st, &id, 0);
    check("methodForSelector: the IMP is known", imp == (u64)set_transform && through_pointer(c, imp) && moved(st));

    methods[0].imp = NULL;
    c = arm(7, st, 0, 0);
    aot_get_imp(c, (u64)get_imp, 0);
    imp = c->x[0];
    c = arm(0x5e1f, st, &id, 0);
    check("the forwarder has no type of its own", imp == (u64)m_forward && !through_pointer(c, imp) && in_msgforward);

    /* the former implementation was a block of this image, behind libobjc's x86 trampoline */
    methods[0].imp = former;
    tramp = (u64)former;
    block[2] = 0xa000;
    c = arm(7, st, 0, 0);
    aot_get_imp(c, (u64)get_imp, 0);
    c = arm(0x5e1f, st, &id, 0);
    through_pointer(c, tramp);
    check("a block of this image is called straight", lifted_ok);
    return failed;
}
