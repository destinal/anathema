// Where Swift values cross between a translated program and native x86_64 code, they change layout (aot_swlayout.h says why).
//
// Native code reaches the program's Swift values through functions of the program: the value witnesses of its types, and its
// witnesses for protocols of native libraries (View.body, ==). m27aot finds those in the Swift metadata (swiftdoors.rs) and
// marks their entries; a native call of one comes here (aot_enter_c). Values are turned into the arm64 layout on the way in
// and back on the way out, so that native memory holds x86_64 layouts only. Calls within the program don't pass here.
//
// The other direction, a call from the program into native code, is swiftxi.rs's where the function's name tells the type of
// its values. For the next element of a sequence only the metadata at the call does: next_call below.
//
// Only linked into programs that have such functions or calls. M27AOT_SWIFT_LAYOUT=0 or the boot argument m27aot_swift=0 turns it off.
#include "aot.h"
#include "aot_swlayout.h"
#include "aot_swtypes.h"
#include <dlfcn.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

typedef struct { u32 off, conf; u64 op; } aot_swdoor; // image offsets of the function and of its conformance; see swiftdoors.rs
extern const aot_swdoor aot_swdoors[];
extern const char aot_name[];
extern const u8 aot_stubs_hi[];
void aot_enter_arm(cpu_t *c, eframe *f);
int sysctlbyname(const char *, void *, size_t *, void *, size_t);
u32 notify_register_check(const char *, int *);
u32 notify_set_state(int, u64);

enum { D_IB, D_DE, D_IC, D_AC, D_IT, D_AT, D_GS, D_SS, D_GT, D_PJ, D_IN, D_COPIES, D_NOTHING, D_NVW, D_SIG = 16 };
typedef struct { const char *req, *proto; char self; const char *args; char result; const char *assoc; } swsig;
static const swsig sigs[] = {
#define S(...) {__VA_ARGS__},
#include "aot_swsigs.h"
#undef S
};

// ---- counters, for `notifyutil -g` from outside ----
enum { N_CONVERTED, N_SKIPPED, N_REFUSED, N_ODD, N_COUNT };
static const char *const count_name[N_COUNT] = {"converted", "skipped", "refused", "odd"};
static u64 counts[N_COUNT];
static swl_env env;

// net.summyt.m27aot.swift.PID.converted ..., at most once a second (setting a state is a message to notifyd)
static void publish(void) {
    static u64 last;
    static int tokens[N_COUNT], ready;
    static pthread_mutex_t mu = PTHREAD_MUTEX_INITIALIZER;
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    u64 now = (u64)ts.tv_sec + 1, old = __atomic_load_n(&last, __ATOMIC_RELAXED);
    if (now <= old || !__atomic_compare_exchange_n(&last, &old, now, 0, __ATOMIC_RELAXED, __ATOMIC_RELAXED)) return;
    if (pthread_mutex_trylock(&mu)) return;
    if (!ready) {
        ready = 1;
        for (int i = 0; i < N_COUNT; i++) {
            char n[80];
            snprintf(n, sizeof n, "net.summyt.m27aot.swift.%d.%s", (int)getpid(), count_name[i]);
            if (notify_register_check(n, &tokens[i])) ready = -1;
        }
    }
    if (ready > 0) for (int i = 0; i < N_COUNT; i++) notify_set_state(tokens[i], __atomic_load_n(&counts[i], __ATOMIC_RELAXED));
    pthread_mutex_unlock(&mu);
}
static void count(int k) {
    __atomic_fetch_add(&counts[k], 1, __ATOMIC_RELAXED);
    if (k != N_SKIPPED) publish();
}

// ---- the runtime behind the converter ----
typedef struct { const void *md; u64 state; } md_resp;
typedef struct { const char *s; size_t n; } name_t;
static md_resp (*assoc_type)(size_t req, const void *wt, const void *self, const void *base, const void *which);
static name_t (*type_name)(const void *md, _Bool qualified);
static int verbose; // M27AOT_SWIFT_LAYOUT=v: each refused type once; vv: every conversion; a c after it: on the console too
static int console = -1;
static void say(const char *what, const void *md, int n) {
    static const void *said[1024];
    if (verbose < 2) {
        const void **s = &said[((uintptr_t)md >> 4 ^ (uintptr_t)md >> 14) & 1023];
        if (__atomic_exchange_n(s, md, __ATOMIC_RELAXED) == md) return;
    }
    char b[1024];
    name_t t = {"a class", 7}; // the runtime can't name one that isn't set up yet
    if (*(const u64 *)md < 0x800) t = type_name(md, 1);
    int k = snprintf(b, sizeof b, "m27aot swift[%s:%d]: %s (%d) %.*s\n", aot_name, (int)getpid(), what, n, (int)(t.n > 800 ? 800 : t.n), t.s);
    if (k > (int)sizeof b - 1) k = sizeof b - 1;
    write(2, b, (size_t)k);
    if (console >= 0) write(console, b, (size_t)k);
}

static int listed(const uint32_t *l, size_t n, u32 h) {
    size_t lo = 0;
    while (lo < n) { size_t m = (lo + n) / 2; if (l[m] < h) lo = m + 1; else n = m; }
    return l[lo] == h; // lo < the full length: the caller checks the last entry
}
#define LISTED(l, h) ((h) <= (l)[sizeof(l) / 4 - 1] && listed(l, sizeof(l) / 4, h))

static int translated(const void *p) { // is p in an image that m27aot made?
    Dl_info i;
    if (!dladdr(p, &i) || !i.dli_fbase) return 0;
    const u8 *h = i.dli_fbase, *lc = h + 32;
    if (h == (const u8 *)IMG(0)) return 1;
    u32 n;
    for (memcpy(&n, h + 16, 4); n; n--) {
        u32 cmd[2];
        memcpy(cmd, lc, 8);
        if (cmd[0] == 0x19 && !strncmp((const char *)lc + 8, "__XTEXT", 16)) return 1;
        lc += cmd[1];
    }
    return 0;
}

static int owner(const void *desc, const void *md) {
    if (translated(desc)) return SWL_PROGRAM;
    if (*(const u64 *)md > 0x7ff) return SWL_FROZEN; // a class: only a reference to it matters
    name_t nm = type_name(md, 1);
    u32 h = 0x811c9dc5, depth = 0;
    size_t i = 0;
    if (nm.n > 14 && !memcmp(nm.s, "(extension in ", 14)) while (i < nm.n && nm.s[i++] != ':') {}
    const char *own = nm.s + i;
    for (; i < nm.n; i++) { // without the type arguments
        char ch = nm.s[i];
        if (ch == '>' && depth) { if (nm.s[i - 1] != '-') depth--; continue; }
        if (ch == '<') depth++;
        if (!depth) h = (h ^ (u8)ch) * 0x01000193;
    }
    if (nm.n > 4 && !memcmp(own, "__C.", 4)) return SWL_FROZEN;
    // A type the SDK doesn't list is internal to its library, or of a private one: the program asks that for its layout, as it
    // does for resilient types. (A private library built without library evolution would be the exception.)
    return LISTED(swt_frozen, h) ? SWL_FROZEN : SWL_RESILIENT;
}

static const aot_swdoor *door_at(const void *fn) { // the door a witness table's function pointer leads to
    const u8 *p = fn;
    u64 w;
    if (!aot_is_entry((u64)p)) return NULL;
    if (p[0] == 0xeb) p += 2 + (i8)p[1];
    if (p[0] == 0xe9) { i32 d; memcpy(&d, p + 1, 4); p += 5 + d; }
    if (p[7] != 0x49 || p[8] != 0xba) return NULL; // lea r11, [rip + U]; movabs r10, word
    memcpy(&w, p + 9, 8);
    const aot_swdoor *d = &aot_swdoors[w >> 48];
    return w >> 33 & 1 && (IMG(d->off) == (u64)fn || p == fn) ? d : NULL;
}
#define NOT_BITWISE_TAKABLE 0x100000u
static int is_cvw(const void *fn);
// A type of ours can only be given another form if every one of its witnesses comes here (some tables name native functions).
static int can_wrap(const void *md) {
    const u8 *vwt = ((const u8 *const *)md)[-1];
    u32 flags;
    memcpy(&flags, vwt + 80, 4);
    for (int i = 0; i < (flags & 0x200000 ? D_COPIES : D_GT); i++) {
        const void *fn;
        memcpy(&fn, vwt + (i < 8 ? 8 * i : 88 + 8 * (i - 8)), 8);
        const aot_swdoor *d = door_at(fn);
        // The runtime's own functions for generic types do for either form: the move of one that can be moved bitwise, and
        // the inhabitants of an enum with several payloads, which are in a tag byte.
        if (!d && (i == D_IT ? !(flags & NOT_BITWISE_TAKABLE) : i == D_GS || i == D_SS) && !is_cvw(fn) && !translated(fn)) continue;
        if ((!d || d->op >= D_NVW) && !is_cvw(fn)) { if (verbose) say("native code has a witness of ours that doesn't convert, slot", md, i); return 0; }
    }
    return 1;
}

static void trial(int on) { CTRY(aot_cpu()) = (u64)on; }

static int off(void) {
    const char *e = getenv("M27AOT_SWIFT_LAYOUT");
    if (e) { verbose = e[0] == 'v' ? 1 + (e[1] == 'v') : 0; if (strchr(e, 'c')) console = open("/dev/console", O_WRONLY | O_NOCTTY | O_CLOEXEC); return e[0] == '0'; }
    char b[1024];
    size_t n = sizeof b - 1;
    if (sysctlbyname("kern.bootargs", b, &n, NULL, 0)) return 0;
    b[n < sizeof b ? n : sizeof b - 1] = 0;
    return strstr(b, "m27aot_swift=0") != NULL;
}
static void odd(const void *md, const swl_type *t);
static int state; // 0 not looked yet, 1 on, -1 off
static void start(void) {
    env.native_object = dlsym(RTLD_DEFAULT, "$sBoN"), env.unknown_object = dlsym(RTLD_DEFAULT, "$sBON");
    env.bridge_object = dlsym(RTLD_DEFAULT, "$sBbN"), env.raw_pointer = dlsym(RTLD_DEFAULT, "$sBpN");
    *(void **)&env.type_by_name = dlsym(RTLD_DEFAULT, "swift_getTypeByMangledNameInContext");
    *(void **)&assoc_type = dlsym(RTLD_DEFAULT, "swift_getAssociatedTypeWitness");
    *(void **)&type_name = dlsym(RTLD_DEFAULT, "swift_getTypeName");
    env.owner = owner, env.can_wrap = can_wrap, env.trial = trial, env.odd = odd, env.wrap = 1;
    int ok = env.native_object && env.unknown_object && env.bridge_object && env.type_by_name && assoc_type && type_name;
    __atomic_store_n(&state, !ok || off() ? -1 : 1, __ATOMIC_RELEASE);
}

static void odd(const void *md, const swl_type *t) {
    char b[1200];
    if (!verbose) return;
    size_t n = swl_print(t, b, sizeof b - 2);
    say("contradicts its witness table, extra inhabitants", md, (int)*(const u32 *)(((const u8 *const *)md)[-1] + 84));
    b[n++] = '\n';
    write(2, b, n);
}
static void refused(const void *md, int why) {
    count(N_REFUSED);
    if (verbose) say("refused", md, 100 * swl_where(swl_type_of(&env, md)) + why); // the line, then the reason's two digits
}
// v from one layout to the other, in place; own: to or from the form for the type's own witnesses
static void convert_as(const void *md, void *v, int from, int own) {
    const swl_type *t = swl_type_of(&env, md);
    if (swl_is_same(t)) { count(N_SKIPPED); return; }
    if ((own ? swl_convert_own : swl_convert)(&env, t, v, from, !from) == SWL_REFUSED) refused(md, swl_reason(t));
    else {
        count(N_CONVERTED);
        if (verbose > 1) say(from ? "converted to arm64" : "converted to x86_64", md, 0);
    }
}

static void convert(const void *md, void *v, int from) { convert_as(md, v, from, 0); }

// ---- one call through a door ----
static u32 md_flags(const void *md) { u32 f; memcpy(&f, ((const u8 *const *)md)[-1] + 80, 4); return f; }
#define NONINLINE 0x20000u
#define NARGS 6

// The arm64 form of a value that the callee only reads or consumes, in a temporary: its owner may be reading it meanwhile. A
// value that can't be moved (weak references: their address is registered) is changed where it is and put back (undo).
typedef struct { void *v; const void *md; int undo, own; void *at; } view;
#define VIEW(w, m, a) VIEW_AS(w, m, a, 0)
#define VIEW_AS(w, m, a, o) do { \
        const swl_type *t_ = swl_type_of(&env, m); \
        view *w_ = &(w); \
        w_->v = (void *)*(a), w_->md = (m), w_->undo = 0, w_->own = (o), w_->at = w_->v; \
        if (swl_is_same(t_)) count(N_SKIPPED); \
        else if (md_flags(m) & NOT_BITWISE_TAKABLE) convert_as(m, w_->v, SWL_X86, o), w_->undo = 1; \
        else { \
            size_t n_ = swl_size(t_); \
            void *p_ = n_ <= 4096 ? __builtin_alloca_with_align(n_ + 16, 128) : (w_->undo = 2, malloc(n_ + 16)); \
            if (!p_) abort(); \
            memcpy(p_, w_->v, n_), convert_as(m, p_, SWL_X86, o), w_->at = p_, *(a) = (u64)p_; \
        } \
    } while (0)
static void unview(view *w) {
    if (w->undo == 1) convert_as(w->md, w->v, SWL_ARM, w->own);
    if (w->undo == 2) free(w->at);
}

// A native call of one of a type's value witnesses: its arguments, and how to go on to the witness itself.
typedef struct vcall { u64 *a, ret; void (*go)(struct vcall *); cpu_t *c; eframe *f; const void *fn; } vcall;

static const u8 md_at[D_NVW] = {2, 1, 2, 2, 2, 2, 2, 3, 1, 1, 2, 2, 1};

// Most calls are for types with nothing to convert, over and over. The pairs of door and type found to be so, each one word:
// metadata is never freed and stays below 1 << 47, and what the converter says about a type never changes.
static u64 nothing[512];
static u64 *nothing_at(u64 dn, u64 md) { return &nothing[(md >> 4 ^ dn * 37) % (sizeof nothing / sizeof *nothing)]; }
static int is_nothing(u64 dn, u64 md) { return __atomic_load_n(nothing_at(dn, md), __ATOMIC_RELAXED) == (md ^ dn << 48); }
static void set_nothing(u64 dn, u64 md) { __atomic_store_n(nothing_at(dn, md), md ^ dn << 48, __ATOMIC_RELAXED); }

static void value_witness(vcall *k, int op) {
    const void *md = (const void *)k->a[md_at[op]];
    if (op == D_NOTHING) { k->go(k); return; }
    const swl_type *t = swl_type_of(&env, md);
    if (!swl_wrapped(t)) {
        if (swl_reason(t)) refused(md, swl_reason(t));
        else if (k->f) set_nothing(k->f->entry >> 48, (u64)md); // f: through a door
        k->go(k);
        return;
    }
    count(N_CONVERTED);
    if (op == D_COPIES) // which of the type's witnesses is it?
        for (int i = D_IB; i <= D_AT; i++) {
            const void *fn;
            memcpy(&fn, ((const u8 *const *)md)[-1] + 8 * i, 8);
            const aot_swdoor *d = door_at(fn);
            if (d == &aot_swdoors[k->f->entry >> 48]) op = i;
        }
    void *v = (void *)k->a[0];
    u32 flags = md_flags(md);
    switch (op) {
    case D_GS: k->ret = swl_get_single(t, v, (u32)k->a[1]); return;
    case D_SS: swl_store_single(t, v, (u32)k->a[1], (u32)k->a[2]); return;
    case D_GT: k->ret = swl_case(t, v); return;
    case D_PJ: swl_project(t, v); return;
    case D_IN: swl_inject(t, v, (u32)k->a[1]); return;
    case D_IT:
        if (flags & NOT_BITWISE_TAKABLE) break;
        memmove(v, (void *)k->a[1], swl_size(t));
        k->ret = (u64)v;
        return;
    case D_IB:
        if (flags & NONINLINE) { k->go(k); return; } // the buffer holds a box
    }
    view w;
    if (op == D_DE) {
        VIEW_AS(w, md, &k->a[0], 1);
        k->go(k);
        if (w.undo == 2) unview(&w); // a destroyed value isn't put back
        return;
    }
    if (op == D_AC || op == D_AT) convert_as(md, v, SWL_X86, 1);
    VIEW_AS(w, md, &k->a[1], 1);
    k->go(k);
    if (w.undo == 2 || op == D_IB || op == D_IC || op == D_AC) unview(&w); // a taken value isn't put back
    convert_as(md, v, SWL_ARM, 1);
}

static void go_arm(vcall *k) { aot_enter_arm(k->c, k->f), k->ret = k->f->orax; }
static void own_witness(cpu_t *c, eframe *f, int op) {
    vcall k = {f->gpr, 0, go_arm, c, f, NULL};
    f->exc = 0, f->pop = 0, f->or12 = f->r12, f->or13 = f->r13, f->or14 = f->r14; // for those answered without going on
    value_witness(&k, op);
    f->orax = k.ret;
}

// The runtime's compact value witnesses, with x86_64 values around the arm64 compiler's layout strings. Translated code that
// calls one through a table has arm64 values already; its calls come from aot_xcall.
static int started(void);
extern const u8 aot_xcall_end[];
static void go_native(vcall *k) { k->ret = ((u64 (*)(u64, u64, u64, u64))k->fn)(k->a[0], k->a[1], k->a[2], k->a[3]); }
static u64 cvw(const void **real, const char *name, int op, u64 *a, const u8 *from) {
    if (!*real && !(*real = dlsym(RTLD_DEFAULT, name))) abort();
    vcall k = {a, 0, go_native, NULL, NULL, *real};
    if ((from >= (const u8 *)aot_xcall && from < aot_xcall_end) || !started()) go_native(&k);
    else value_witness(&k, op);
    return k.ret;
}
#define CVWS CVW(initializeBufferWithCopyOfBuffer, D_IB) CVW(destroy, D_DE) CVW(initWithCopy, D_IC) CVW(assignWithCopy, D_AC) \
    CVW(initWithTake, D_IT) CVW(assignWithTake, D_AT) CVW(enumFn_getEnumTag, D_GT) CVW(enumSimple_getEnumTag, D_GT) \
    CVW(enumSimple_destructiveInjectEnumTag, D_IN) CVW(singlePayloadEnumGeneric_getEnumTag, D_GT) \
    CVW(singlePayloadEnumGeneric_destructiveInjectEnumTag, D_IN) CVW(multiPayloadEnumGeneric_getEnumTag, D_GT) \
    CVW(multiPayloadEnumGeneric_destructiveInjectEnumTag, D_IN)
#define CVW(n, op) \
    __attribute__((visibility("hidden"))) u64 aot_cvw_##n(u64 a, u64 b, u64 c, u64 d) { \
        static const void *real; \
        u64 v[4] = {a, b, c, d}; \
        return cvw(&real, "swift_cvw_" #n, op, v, __builtin_return_address(0)); \
    }
CVWS
#undef CVW
static int is_cvw(const void *fn) {
#define CVW(n, op) if (fn == (const void *)aot_cvw_##n) return 1;
    CVWS
#undef CVW
    return 0;
}

static const void *symbol(const char *a, const char *b, const char *z) {
    char n[256];
    snprintf(n, sizeof n, "$s%s%s%s", a, b, z);
    return dlsym(RTLD_DEFAULT, n);
}

static void witness(cpu_t *c, eframe *f, const aot_swdoor *d) {
    const swsig *s = &sigs[d->op - D_SIG];
    static struct { const void *base, *which; } syms[sizeof sigs / sizeof *sigs];
    u32 n = (u32)strlen(s->args), i = (u32)(s - sigs);
    const void *self = (const void *)f->gpr[n], *wt = (const void *)f->gpr[n + 1], *assoc = NULL;
    // the table must be the one of the conformance this function is for: then the registers are what we think they are
    // (conf 0: of one of several)
    if (((u64)wt & 7) || (u64)wt < 0x100000000ull || (d->conf ? *(u64 *)wt != IMG(d->conf) : *(u64 *)wt - IMG(0) >= (u64)aot_stubs_hi - IMG(0))) { count(N_ODD); aot_enter_arm(c, f); return; }
    if (s->assoc[0]) {
        if (!__atomic_load_n(&syms[i].which, __ATOMIC_ACQUIRE)) {
            syms[i].base = symbol("", s->proto, "TL");
            __atomic_store_n(&syms[i].which, symbol(s->assoc, s->proto, "PTl"), __ATOMIC_RELEASE);
        }
        if (syms[i].base && syms[i].which) assoc = assoc_type(0, wt, self, syms[i].base, syms[i].which).md;
        if (!assoc) { count(N_ODD); aot_enter_arm(c, f); return; }
    }
    // same for all of them: a conformance and its type settle the associated type
    if (swl_is_same(swl_type_of(&env, self)) && (!assoc || (d->conf && swl_is_same(swl_type_of(&env, assoc))))) {
        set_nothing(f->entry >> 48, (u64)self);
        aot_enter_arm(c, f);
        return;
    }
    view w[NARGS + 1];
    u32 nw = 0;
    for (u32 k = 0; k < n; k++) {
        if (s->args[k] == 'S') { VIEW(w[nw], self, &f->gpr[k]); nw++; }
        if (s->args[k] == 'A') { VIEW(w[nw], assoc, &f->gpr[k]); nw++; }
        if (s->args[k] == 'I') convert(assoc, (void *)f->gpr[k], SWL_X86);
    }
    void *me = (void *)f->r13, *out = (void *)f->rax;
    if (s->self == 'b') { VIEW(w[nw], self, &f->r13); nw++; }
    if (s->self == 'm') convert(self, me, SWL_X86);
    u64 inout[NARGS];
    memcpy(inout, f->gpr, sizeof inout);
    aot_enter_arm(c, f);
    if (s->self == 'm') convert(self, me, SWL_ARM);
    if (s->self == 'b') f->or13 = (u64)me; // the caller expects its register back, not our temporary
    for (u32 k = 0; k < n; k++) if (s->args[k] == 'I') convert(assoc, (void *)inout[k], SWL_ARM);
    while (nw--) unview(&w[nw]);
    if (s->result != '-' && !(s->result == 'S' && f->or12)) convert(s->result == 'S' ? self : assoc, out, SWL_ARM); // r12: it threw
}

static int started(void) { // is it on?
    static pthread_once_t once = PTHREAD_ONCE_INIT;
    int s = __atomic_load_n(&state, __ATOMIC_ACQUIRE);
    if (!s) pthread_once(&once, start), s = state;
    return s > 0;
}
static void door(cpu_t *c, eframe *f) {
    if (!started() || CTRY(c)) { aot_enter_arm(c, f); return; }
    // where a witness of each signature has its type: after its arguments
    static const u8 self_at[] = {
#define S(req, proto, self, args, result, assoc) sizeof(args) - 1,
#include "aot_swsigs.h"
#undef S
    };
    const aot_swdoor *d = &aot_swdoors[f->entry >> 48];
    u64 md = f->gpr[d->op < D_NVW ? md_at[d->op] : self_at[d->op - D_SIG]];
    if (is_nothing(f->entry >> 48, md)) { aot_enter_arm(c, f); return; } // a table that isn't this conformance's: nothing to do either
    if (d->op < D_NVW) own_witness(c, f, (int)d->op);
    else witness(c, f, d);
}

// for aot_enter_c. Not from a constructor: that takes another section header, and small libraries have no room for it
__attribute__((visibility("hidden"))) void (*aot_sw_door)(cpu_t *c, eframe *f) = door;

// ---- the next element of a sequence, from native code ----
void aot_call_generic(cpu_t *c, u64 target);
#ifdef __APPLE__
#define AOT_CSYM(n) "_" #n
#else
#define AOT_CSYM(n) #n
#endif
enum { NX_ASYNC = 1, NX_THROWS = 2 }; // `how`, see swiftxi.rs NEXT
enum { NX_ASYNC_ITERATOR, NX_ITERATOR, NX_ARGUMENT, NX_PUBLISHER, NX_BOX };

static const void *assoc_of(const void *wt, const void *self, const char *base, const char *which) {
    const void *b = dlsym(RTLD_DEFAULT, base), *w = dlsym(RTLD_DEFAULT, which);
    return b && w ? assoc_type(0, wt, self, b, w).md : NULL;
}
static const void *element_of(int kind, const void *const *md, const void *wt) {
    u32 flags;
    switch (kind) {
    case NX_ASYNC_ITERATOR: case NX_ITERATOR:
        if (translated(*(const void *const *)wt)) return NULL; // the program's own iterator writes the arm64 form
        return kind == NX_ITERATOR ? assoc_of(wt, md, "$sStTL", "$s7ElementStTl") : assoc_of(wt, md, "$sScITL", "$s7ElementScITl");
    case NX_BOX: return md[10]; // the first word after what every Swift class's metadata has
    }
    if ((u64)md[0] != 0x200) return NULL; // a struct, a generic one: its arguments follow
    memcpy(&flags, md[1], 4);
    if (!(flags & 0x80)) return NULL;
    return kind == NX_PUBLISHER ? assoc_of(md[3], md[2], "$s7Combine9PublisherTL", "$s6Output7Combine9PublisherPTl") : md[2];
}

// An async function's result is there when it jumps to the continuation in its context, which is the caller's. While such a
// call is on its way, next_back stands there and the real one waits here, found by the context's address.
typedef struct waiting { struct waiting *next; u64 ctx, back, out; const void *md; int throws; } waiting;
static waiting *all_waiting[256];
static pthread_mutex_t waiting_lock = PTHREAD_MUTEX_INITIALIZER;
static waiting **waiting_at(u64 ctx) { return &all_waiting[(ctx >> 4 ^ ctx >> 12) & 255]; }
static waiting *take_waiting(u64 ctx) { // with the lock held
    for (waiting **p = waiting_at(ctx), *w; (w = *p); p = &w->next) if (w->ctx == ctx) { *p = w->next; return w; }
    return NULL;
}
__attribute__((visibility("hidden"), used)) u64 aot_next_back_c(u64 ctx, u64 error) {
    pthread_mutex_lock(&waiting_lock);
    waiting *w = take_waiting(ctx);
    pthread_mutex_unlock(&waiting_lock);
    if (!w) abort();
    u64 back = w->back;
    if (!w->throws || !error) convert(w->md, (void *)w->out, SWL_X86);
    free(w);
    return back;
}
// swifttailcc: the context is in r14, the error of a throwing function in r13
__attribute__((naked)) static void next_back(void) {
    __asm__("pushq %rbp\n movq %rsp, %rbp\n pushq %r13\n pushq %r14\n movq %r14, %rdi\n movq %r13, %rsi\n"
            "callq " AOT_CSYM(aot_next_back_c) "\n popq %r14\n popq %r13\n popq %rbp\n jmpq *%rax");
}

// The metadata of the Optional that the call with these registers returns, or NULL if there is nothing to convert.
static const void *next_type(cpu_t *c, u32 how) {
    typedef struct known { const struct known *next; u64 key; const void *opt; } known;
    static const known *cache[256]; // lists: what was found stays true, so nothing leaves them
    static md_resp (*optional)(size_t, const void *);
    int kind = how >> 4 & 7, reg = how >> 8 & 7;
    const void *md = kind == NX_BOX ? *(const void *const *)c->x[20] : (const void *)c->x[reg];
    u64 key = (u64)md ^ (u64)how << 48;
    const known **at = &cache[((u64)md >> 4 ^ how) & 255];
    for (const known *k = __atomic_load_n(at, __ATOMIC_ACQUIRE); k; k = k->next) if (k->key == key) return k->opt;
    // Making metadata can run code of the program, which takes these registers for its own: the arguments are in them.
    cpu_t regs = *c;
    if (!optional) *(void **)&optional = dlsym(RTLD_DEFAULT, "$sSqMa");
    const void *el = optional ? element_of(kind, md, (const void *)c->x[reg + 1]) : NULL, *opt = el ? optional(0, el).md : NULL;
    const swl_type *t = opt ? swl_type_of(&env, opt) : NULL;
    if (t && swl_reason(t)) refused(opt, swl_reason(t));
    if (!t || swl_is_same(t) || swl_reason(t)) opt = NULL;
    *c = regs;
    known *n = malloc(sizeof *n);
    if (!n) abort();
    *n = (known){__atomic_load_n(at, __ATOMIC_ACQUIRE), key, opt};
    while (!__atomic_compare_exchange_n(at, &n->next, n, 0, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {}
    return opt;
}

static void next_call(cpu_t *c, u64 target, u32 how) {
    const void *opt = started() ? next_type(c, how) : NULL;
    if (!opt) { aot_call_generic(c, target); return; }
    if (!(how & NX_ASYNC)) {
        void *out = (void *)c->x[8];
        aot_call_generic(c, target);
        if (!CEXC(c)) convert(opt, out, SWL_X86);
        return;
    }
    u64 *ctx = (u64 *)c->x[22];
    waiting *w = malloc(sizeof *w), *old;
    if (!w) abort();
    *w = (waiting){NULL, (u64)ctx, ctx[1], c->x[0], opt, how & NX_THROWS};
    ctx[1] = (u64)next_back;
    pthread_mutex_lock(&waiting_lock);
    old = take_waiting((u64)ctx); // of a call that never came back
    w->next = *waiting_at((u64)ctx), *waiting_at((u64)ctx) = w;
    pthread_mutex_unlock(&waiting_lock);
    free(old);
    aot_call_generic(c, target);
}
__attribute__((visibility("hidden"))) void (*aot_sw_next)(cpu_t *c, u64 target, u32 how) = next_call;

// for tests: what a native reader is given, and the counters
swl_env *aot_sw_env(void) { return &env; }
