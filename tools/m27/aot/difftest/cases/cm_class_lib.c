/* Native code with a CoreMedia class of its own, and native code that calls the methods of any such object. */
#include "cm_class.h"
#include <stdio.h>

typedef struct { int n; } Store;
static Store *st(CMBaseObjectRef o) { return CMBaseObjectGetDerivedStorage(o); }
__attribute__((noinline)) static int mix(int a, int b) { return a * 256 + b; }
/* leaves more than the low byte in eax on x86_64, as Apple's functions do */
static Boolean n_equal(CMBaseObjectRef a, CMBaseObjectRef b) { return (Boolean)mix(st(a)->n + 1, a == b); }
static OSStatus n_invalidate(CMBaseObjectRef o) { return -100 - st(o)->n; }
static void n_finalize(CMBaseObjectRef o) { printf("native finalize %d\n", st(o)->n); }
static CFStringRef n_desc(CMBaseObjectRef o) { return CFStringCreateWithFormat(NULL, NULL, CFSTR("native %d"), st(o)->n); }
static OSStatus n_copy(CMBaseObjectRef o, CFStringRef k, CFAllocatorRef a, void *out) {
    if (!CFEqual(k, CFSTR("n"))) return -12783;
    *(CFNumberRef *)out = CFNumberCreate(a, kCFNumberIntType, &st(o)->n);
    return 0;
}
static OSStatus n_set(CMBaseObjectRef o, CFStringRef k, CFTypeRef v) {
    if (!CFEqual(k, CFSTR("n"))) return -12783;
    CFNumberGetValue(v, kCFNumberIntType, &st(o)->n);
    return 0;
}
static OSStatus n_barrier(CMBaseObjectRef o) { return st(o)->n * 3; }
static int n_work(CMBaseObjectRef o, int x) { return st(o)->n * x; }

CMBaseObjectRef nat_make(int n) {
    static CMBaseClass c; /* filled here: the linker refuses pointers that aren't 8-byte aligned, and on x86_64 they aren't */
    static const WorkClass w = {1, n_work};
    static const WorkVTable vt = {{NULL, &c}, &w};
    CMBaseClass k = {3, sizeof(Store), n_equal, n_invalidate, n_finalize, n_desc, n_copy, n_set, n_barrier, NULL};
    c = k;
    CMBaseObjectRef o = NULL;
    OSStatus e = CMDerivedObjectCreate(NULL, &vt.base, MTPluginTrackReaderGetClassID(), &o);
    if (e) { printf("native create %d\n", (int)e); return NULL; }
    st(o)->n = n;
    return o;
}

void nat_use(const char *who, CMBaseObjectRef o, CMBaseObjectRef other) {
    const CMBaseClass *c = CMBaseObjectGetVTable(o)->baseClass;
    int n = 41;
    CFNumberRef v = CFNumberCreate(NULL, kCFNumberIntType, &n), r = NULL;
    printf("native calls %s: version %d storage %d", who, (int)c->version, (int)c->derivedStorageSize);
    printf(" equal %d %d", c->equal(o, o), c->equal(o, other));
    printf(" set %d", (int)c->setProperty(o, CFSTR("n"), v));
    printf(" copy %d", (int)c->copyProperty(o, CFSTR("n"), NULL, &r));
    n = 0;
    if (r) CFNumberGetValue(r, kCFNumberIntType, &n), CFRelease(r);
    printf(" = %d other %d", n, (int)c->copyProperty(o, CFSTR("x"), NULL, &r));
    printf(" barrier %d", (int)c->notificationBarrier(o));
    printf(" work %d", ((const WorkVTable *)CMBaseObjectGetVTable(o))->work->work(o, 5));
    printf(" invalidate %d\n", (int)c->invalidate(o));
    CFRelease(v);
}
