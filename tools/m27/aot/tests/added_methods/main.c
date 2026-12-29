/* rt/aot_addm.c with rt/aot_abi.c, compiled for Linux: a lifted function is given to a played class_addMethod, then called
 * through what that got, as native code calls a method. */
#include "aot_abi.c"
#include <stdarg.h>
#include <sys/wait.h>
#include <unistd.h>
extern int (*aot_addm_fn)(u64 a, void (**fn)(cpu_t *, u32), u32 *entry);

typedef struct { double x, y, w, h; } R;
typedef struct { float a, b; } F2;
#define RENC "{CGRect={CGPoint=dd}{CGSize=dd}}"

static int failed;
static void check(const char *what, int ok) { printf("%s %s\n", ok ? "ok  " : "FAIL", what); fflush(stdout); failed |= !ok; }

/* ---- the lifted functions: each has a plain entry `lea r11; mov r10d, n` at code[n] */
static u8 code[8][16];
static void rect(cpu_t *c, u32 e) { double k = c->x[0] == 0x5e1f ? c->v[0].df[0] : -1; for (int i = 0; i < 4; i++) c->v[i].df[0] = k * (i + 1); }
static void pair(cpu_t *c, u32 e) { memset(c->v, 0, 32); float a = 1.5, b = c->x[0] == 0x5e1f ? 2.5 : -1; memcpy(&c->v[0], &a, 4); memcpy(&c->v[1], &b, 4); }
static void plain(cpu_t *c, u32 e) { c->x[0] = c->x[2] + 1; }
static void (*lifted[])(cpu_t *, u32) = { rect, pair, plain };
enum { RECT, PAIR, PLAIN };
int aot_find_fn(u64 a, void (**fn)(cpu_t *, u32), u32 *entry) {
    if (a < (u64)code || a >= (u64)(code + 3)) return aot_addm_fn(a, fn, entry);
    *fn = lifted[(a - (u64)code) / 16], *entry = 0;
    return 1;
}
int aot_is_entry(u64 a) { const u8 *p = (const u8 *)a; return p[0] == 0x4c && p[1] == 0x8d && p[2] == 0x1d; }

/* ---- the Objective-C runtime: class 2 is class 1's subclass, a selector is its name */
static struct { u64 imp; const char *types; } added;
static u64 add(u64 cls, const char *sel, u64 imp, const char *types) { added.imp = imp, added.types = types; return 0xabcdef01; /* YES in al */ }
static u64 replace(u64 cls, const char *sel, u64 imp, const char *types) { u64 o = added.imp; added.imp = imp; return o; }
static u64 bulk_imp[2];
static u64 bulk(u64 cls, const char **sel, const u64 *imp, const char **types, u32 n, u32 *no) { memcpy(bulk_imp, imp, n * 8); return 0; }
u64 class_getSuperclass(u64 c) { return c - 1; }
void *class_getInstanceMethod(u64 c, const char *sel) { aot_cpu()->x[2] = 0xbad; return c == 1 && !strcmp(sel, "frame:") ? (void *)RENC "24@0:8d16" : NULL; }
void **class_copyMethodList(u64 c, u32 *n) { *n = 0; return NULL; }
u64 method_getName(void *m) { return (u64)"frame:"; }
const char *method_getTypeEncoding(const char *m) { return m; }
const char *sel_getName(const char *s) { return s; }
const char *class_getName(u64 c) { return "Window"; }

/* ---- the rest of the runtime */
const char aot_name[] = "test";
char __aot_img[1];
void *_NSConcreteGlobalBlock[32];
static u8 mem[CPU_PRE + sizeof(cpu_t)] __attribute__((aligned(64)));
static u64 armstack[4096] __attribute__((aligned(16)));
cpu_t *aot_cpu(void) { return (cpu_t *)(mem + CPU_PRE); }
static char said[1024];
void aot_err(const char *f, ...) { va_list a; va_start(a, f); vsnprintf(said, sizeof said, f, a); va_end(a); fputs(said, stderr); }
const char *aot_env(const char *n) { return getenv(n); }
int aot_is_go(void) { return 0; }
void aot_go_leave(cpu_t *c) {}
void aot_icall(cpu_t *c, u64 target) { abort(); }
void m_resume(void *e) __asm__("__Unwind_Resume"); void m_resume(void *e) { abort(); }
void m_enter(eframe *f) __asm__("_aot_enter_c"); void m_enter(eframe *f) { abort(); }
void m_setjmp(void) __asm__("_aot_setjmp_c"); void m_setjmp(void) { abort(); }
void m_typed(eframe *f) __asm__("_aot_enter_typed_c"); void m_typed(eframe *f) { aot_enter_typed_c(f); }
void m_xcall(xframe *f) __asm__("_aot_xcall"); void aot_xcall(xframe *f) { m_xcall(f); }
void aot_call_generic(cpu_t *c, u64 target) {
    xframe f = { .target = target };
    memcpy(f.gpr, c->x, sizeof f.gpr);
    aot_xcall(&f);
    c->x[0] = f.orax;
}

static cpu_t *give(u64 fn, u32 how, u64 cls, const char *sel, const void *imp, const char *types) {
    cpu_t *c = aot_cpu();
    memset(mem, 0, sizeof mem);
    c->sp = (u64)&armstack[2048];
    c->x[0] = cls, c->x[1] = (u64)sel, c->x[2] = (u64)imp, c->x[3] = (u64)types;
    said[0] = 0;
    aot_get_imp(c, fn, how);
    return c;
}
static int is_rect(u64 imp) { R r = ((R (*)(u64, const char *, double))imp)(0x5e1f, "r:", 3); return r.x == 3 && r.y == 6 && r.w == 9 && r.h == 12; }
/* what a call of the method says before it ends the program */
static int refused(const char *sel) {
    int fd[2];
    if (pipe(fd)) return 0;
    fflush(0);
    pid_t p = fork();
    if (!p) { dup2(fd[1], 2); said[0] = 0; ((void (*)(u64, const char *))added.imp)(0x5e1f, sel); _exit(0); }
    close(fd[1]);
    char s[1024] = "";
    int st, n = 0, k;
    while ((k = read(fd[0], s + n, sizeof s - 1 - n)) > 0) n += k;
    close(fd[0]);
    waitpid(p, &st, 0);
    return WIFSIGNALED(st) && WTERMSIG(st) == SIGABRT && strstr(s, "native code calls -[Window ") && strstr(s, sel);
}

int main(void) {
    for (u8 i = 0; i < 3; i++) memcpy(code[i], (u8[]){ 0x4c, 0x8d, 0x1d, 0, 0, 0, 0, 0x41, 0xba, i }, 10);
    void (*fn)(cpu_t *, u32);
    u32 e;

    cpu_t *c = give((u64)add, IMP_ADD, 2, "r:", code[RECT], RENC "@:d");
    u64 stub = added.imp;
    const u8 *p = (const u8 *)stub;
    check("the answer is a bool", c->x[0] == 1);
    check("native code gets a typed entry, of the shape other images know", stub != (u64)code[RECT] && aot_is_entry(stub) && p[7] == 0xe9);
    check("a CGRect is returned in memory, and self is self", stub != (u64)code[RECT] && is_rect(stub));
    check("translated code goes straight to the function", aot_find_fn(stub, &fn, &e) && fn == rect);
    give((u64)add, IMP_ADD, 1, "other:", code[RECT], RENC "@:d");
    check("the same function with the same types again: one entry", added.imp == stub);
    give((u64)add, IMP_ADD, 1, "other:", (void *)stub, RENC "@:d");
    check("an entry handed on to another class", added.imp == stub);
    c = give((u64)replace, IMP_REPLACE, 1, "r:", code[PLAIN], "Q@:Q");
    check("the program gets the address it gave", c->x[0] == (u64)code[RECT]);
    check("a method of integers keeps its plain entry", added.imp == (u64)code[PLAIN]);

    give((u64)add, IMP_ADD, 2, "pair", code[PAIR], "{F=ff}@:");
    F2 f = {0};
    if (added.imp != (u64)code[PAIR]) f = ((F2 (*)(u64, const char *))added.imp)(0x5e1f, "pair");
    check("two floats come back", f.a == 1.5 && f.b == 2.5);

    const char *sels[] = { "r:", "p:" }, *types[] = { RENC "@:d", "Q@:Q" };
    u64 imps[] = { (u64)code[RECT], (u64)code[PLAIN] };
    c = aot_cpu();
    c->x[0] = 2, c->x[1] = (u64)sels, c->x[2] = (u64)imps, c->x[3] = (u64)types, c->x[4] = 2;
    aot_get_imp(c, (u64)bulk, IMP_ADD_BULK);
    check("class_addMethodsBulk: each by its types, the program's array is left alone", bulk_imp[0] == stub && bulk_imp[1] == (u64)code[PLAIN] && imps[0] == (u64)code[RECT]);

    /* types that don't tell */
    give((u64)add, IMP_ADD, 2, "frame:", code[RECT], NULL);
    check("no types: those of the method it overrides", added.imp != (u64)code[RECT] && is_rect(added.imp));
    give((u64)add, IMP_ADD, 2, "act:", code[PLAIN], "v@:");
    check("\"v@:\" for a method with an argument stays plain", added.imp == (u64)code[PLAIN] && !said[0]);
    static const struct { const char *what, *types; } bad[] = {
        { "no types", NULL }, { "empty types", "" }, { "a struct without its members", "{CGRect}@:d" },
        { "a CGRect result and an argument the types don't name", RENC "@:" },
    };
    for (unsigned i = 0; i < sizeof bad / sizeof *bad; i++) {
        char w[200];
        snprintf(w, sizeof w, "%s: said when added, refused by name when native code calls it", bad[i].what);
        give((u64)add, IMP_ADD, 2, "unknown:", code[RECT], bad[i].types);
        check(w, added.imp != (u64)code[RECT] && strstr(said, "unknown:") && refused("unknown:"));
        snprintf(w, sizeof w, "%s: translated code can still call it", bad[i].what);
        check(w, aot_find_fn(added.imp, &fn, &e) && fn == rect);
    }
    return failed;
}
