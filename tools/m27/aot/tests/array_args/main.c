/* rt/aot_abi.c itself, compiled for Linux, between a made-up arm caller and native x86_64 methods (and the other way
 * round): methods that take C arrays. The Objective-C runtime it looks up with dlsym is played by this program. */
#include "aot_abi.c"
#include <stdarg.h>

#define RECTS "[4{CGRect={CGPoint=dd}{CGSize=dd}}]"
typedef struct { double x, y, w, h; } R;
typedef struct { u64 q[2]; } S2;   /* {S=[2Q]}: the array is in the struct, so this is a value */

static const char *enc;
static int failed;
static void check(const char *what, int ok) { printf("%s %s\n", ok ? "ok  " : "FAIL", what); failed |= !ok; }

/* ---- the Objective-C runtime */
u64 object_getClass(u64 o) { return o; }
u64 class_getSuperclass(u64 c) { return c; }
void *class_getInstanceMethod(u64 c, u64 sel) { return (void *)sel; }
const char *method_getTypeEncoding(void *m) { return enc; }
const char *sel_getName(u64 sel) { return (const char *)sel; }

/* ---- the rest of the runtime */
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
void aot_call_swiftpk(cpu_t *c, u64 t, const unsigned short *p, u32 n) { abort(); }
mach_port_t mach_task_self(void) { return 0; }
int mach_vm_read_overwrite(mach_port_t t, mach_vm_address_t a, mach_vm_size_t n, mach_vm_address_t d, mach_vm_size_t *g) { memcpy((void *)d, (void *)a, n); *g = n; return 0; }
void *_Block_copy(const void *b) { return (void *)b; }
/* referenced by aot_x86.s only */
void m_resume(void *e) __asm__("__Unwind_Resume"); void m_resume(void *e) { abort(); }
void m_enter(eframe *f) __asm__("_aot_enter_c"); void m_enter(eframe *f) { abort(); }
void m_setjmp(void) __asm__("_aot_setjmp_c"); void m_setjmp(void) { abort(); }
/* Mach-O names for the two calls between the asm and C */
void m_typed(eframe *f) __asm__("_aot_enter_typed_c"); void m_typed(eframe *f) { aot_enter_typed_c(f); }
void m_xcall(xframe *f) __asm__("_aot_xcall"); void aot_xcall(xframe *f) { m_xcall(f); }
static u64 generic[8];   /* what the plain bridge was handed */
void aot_call_generic(cpu_t *c, u64 target) {
    memcpy(generic, c->x, sizeof generic);
    if (target == 1) return; /* only looked at */
    xframe f = { .target = target };
    memcpy(f.gpr, c->x, sizeof f.gpr);
    aot_xcall(&f);
}

static cpu_t *arm_call(const char *sel, const char *e) {
    cpu_t *c = aot_cpu();
    memset(mem, 0, sizeof mem);
    c->sp = (u64)&armstack[2048];
    c->x[0] = 0x5e1f;
    c->x[1] = (u64)sel;
    enc = e;
    return c;
}

/* ---- native methods */
static int hit;
static void fill(u64 self, u64 sel, R r[4], long *n) { for (int i = 0; i < 4; i++) r[i] = (R){i, i + .5, 10 * i, 7}; *n = 4; hit = self == 0x5e1f; }
static double mixed(u64 self, u64 sel, const int v[3], S2 s, double d, int k) { return v[0] + v[1] + v[2] + s.q[0] + s.q[1] + d + k; }

/* ---- lifted methods */
static void lifted_fill(cpu_t *c, u32 e) {
    R *r = (R *)c->x[2];
    for (int i = 0; i < 4; i++) r[i] = (R){i + 20, 1, 2, 3 * i};
    *(long *)c->x[3] = 3;
    hit = c->x[0] == 0x5e1f;
}
__attribute__((used)) static tentry t_fill = { lifted_fill, 0, "v32@0:8" RECTS "16^q24", NULL };
void n_fill(u64, u64, R *, long *);
__asm__(".intel_syntax noprefix\nn_fill: lea r11, [rip + t_fill]\n jmp _aot_enter_typed\n.att_syntax prefix\n");

int main(void) {
    R r[4] = {{0}};
    long n = -1;
    cpu_t *c = arm_call("getRectsExposedDuringLiveResize:count:", "v32@0:8" RECTS "16^q24");
    c->x[2] = (u64)r;
    c->x[3] = (u64)&n;
    aot_msgsend(c, (u64)fill, (u64)fill, 0);
    check("arm caller: NSRect[4] is an address, the count after it is in place", hit && n == 4 && r[3].x == 3 && r[3].w == 30);

    c = arm_call("sum:", "d60@0:8r[3i]16{S=[2Q]}24d40i48");
    int v[3] = {1, 2, 3};
    c->x[2] = (u64)v;
    c->x[3] = 10, c->x[4] = 20;
    c->v[0].df[0] = 0.5;
    c->x[5] = 100;
    aot_msgsend(c, (u64)mixed, (u64)mixed, 0);
    check("arm caller: const int[3], a struct that is an array, a double, an int", c->v[0].df[0] == 136.5);

    /* every argument in a register and none a struct: no marshalling by type */
    c = arm_call("tile:", "v32@0:8[3i]16q24");
    c->x[2] = (u64)v;
    c->x[3] = 77;
    aot_msgsend(c, 1, 1, 0);
    check("arm caller: int[3] goes through the plain bridge", generic[2] == (u64)v && generic[3] == 77);

    /* a va_list after an array */
    c = arm_call("pick:arguments:", "v32@0:8[3i]16[1{__va_list_tag=II^v^v}]24");
    c->x[2] = (u64)v;
    c->x[3] = (u64)&armstack[2048];
    aot_msgsend(c, 1, 1, 0);
    check("arm caller: a va_list after an array is found", generic[3] != (u64)&armstack[2048] && generic[2] == (u64)v);

    aot_cpu()->sp = (u64)&armstack[2048];
    memset(r, 0, sizeof r);
    n = -1, hit = 0;
    n_fill(0x5e1f, 0, r, &n);
    check("x86 caller: the lifted method gets the address and the count", hit && n == 3 && r[3].x == 23 && r[3].h == 9);
    return failed;
}
