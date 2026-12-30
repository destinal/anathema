/* difftest: flags="-O1 -framework CoreFoundation -framework CoreMedia -framework MediaToolbox" lib=cm_class_lib.c:libcmclass.dylib
 *
 * CoreMedia's objects have C method tables (CMBaseVTable -> CMBaseClass). CMBaseClass starts with a 4-byte version on
 * x86_64 and an 8-byte one on arm64, pack(4), so every pointer behind it lies 4 bytes further on arm64. The program calls the
 * methods of a native object, native code those of an object of the program's own class, and CoreMedia itself calls
 * both when it describes and releases them. AirPlayUIAgent called address 0x7ff8 this way at every restart; Music and TV make
 * classes of their own. */
#include "cm_class.h"
#include <dlfcn.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>

CMBaseObjectRef nat_make(int n);
void nat_use(const char *who, CMBaseObjectRef o, CMBaseObjectRef other);

typedef struct { long pad; int n; } Store;
static Store *st(CMBaseObjectRef o) { return CMBaseObjectGetDerivedStorage(o); }
static Boolean equal(CMBaseObjectRef a, CMBaseObjectRef b) { return a == b; }
static OSStatus invalidate(CMBaseObjectRef o) { return -200 - st(o)->n; }
static void finalize(CMBaseObjectRef o) { printf("program finalize %d\n", st(o)->n); }
static CFStringRef desc(CMBaseObjectRef o) { return CFStringCreateWithFormat(NULL, NULL, CFSTR("program %d"), st(o)->n); }
static OSStatus copy(CMBaseObjectRef o, CFStringRef k, CFAllocatorRef a, void *out) {
    if (!CFEqual(k, CFSTR("n"))) return -12784;
    *(CFNumberRef *)out = CFNumberCreate(a, kCFNumberIntType, &st(o)->n);
    return 0;
}
static OSStatus set(CMBaseObjectRef o, CFStringRef k, CFTypeRef v) {
    if (!CFEqual(k, CFSTR("n"))) return -12784;
    CFNumberGetValue(v, kCFNumberIntType, &st(o)->n);
    return 0;
}
static OSStatus barrier(CMBaseObjectRef o) { return st(o)->n * 7; }
static int work(CMBaseObjectRef o, int x) { return st(o)->n + x; }

static void use(const char *who, CMBaseObjectRef o, CMBaseObjectRef other) {
    const CMBaseVTable *t = CMBaseObjectGetVTable(o);
    const CMBaseClass *c = t->baseClass;
    int n = 17;
    CFNumberRef v = CFNumberCreate(NULL, kCFNumberIntType, &n), r = NULL;
    printf("program calls %s: same table %d", who, t == CMBaseObjectGetVTable(o));
    printf(" version %d storage %d", (int)c->version, (int)c->derivedStorageSize);
    fflush(stdout);
    printf(" equal %d %d", c->equal(o, o), c->equal(o, other));
    printf(" set %d", (int)c->setProperty(o, CFSTR("n"), v));
    printf(" copy %d", (int)c->copyProperty(o, CFSTR("n"), NULL, &r));
    n = 0;
    if (r) CFNumberGetValue(r, kCFNumberIntType, &n), CFRelease(r);
    printf(" = %d other %d", n, (int)c->copyProperty(o, CFSTR("x"), NULL, &r));
    printf(" barrier %d protocols %d", (int)c->notificationBarrier(o), c->protocolTable != NULL);
    printf(" work %d", ((const WorkVTable *)t)->work->work(o, 5));
    printf(" invalidate %d\n", (int)c->invalidate(o));
    fflush(stdout);
    CFRelease(v);
}
static void end(CMBaseObjectRef o) { /* CoreMedia calls the table itself */
    CFStringRef d = CFCopyDescription(o);
    char b[200] = "";
    if (d) CFStringGetCString(d, b, sizeof b, kCFStringEncodingUTF8), CFRelease(d);
    printf("described: %s\n", strstr(b, "native") ? "native" : strstr(b, "program") ? "program" : "?");
    CFRelease(o);
    fflush(stdout);
}

int main(int argc, char **argv) {
    static CMBaseClass c;
    static const WorkClass w = {1, work};
    static const WorkVTable vt = {{NULL, &c}, &w};
    CMBaseClass k = {3, sizeof(Store), equal, invalidate, finalize, desc, copy, set, barrier, NULL};
    c = k;

    CMBaseObjectRef n = nat_make(5), n2 = nat_make(6), p = NULL, q = NULL;
    use("native", n, n2);
    printf("one table for one class %d\n", CMBaseObjectGetVTable(n) == CMBaseObjectGetVTable(n2));

    printf("create %d", (int)CMDerivedObjectCreate(NULL, &vt.base, MTPluginTrackReaderGetClassID(), &p));
    printf(" own table comes back %d\n", CMBaseObjectGetVTable(p) == &vt.base);
    fflush(stdout);
    st(p)->n = 8;
    use("its own", p, n);
    nat_use("the program's", p, n);
    nat_use("its own", n, p);

    /* a class made from the native one, with one method of the program's */
    CMBaseClass *mc = malloc(sizeof *mc);
    WorkVTable *mv = malloc(sizeof *mv);
    *mc = *CMBaseObjectGetVTable(n)->baseClass;
    *mv = *(const WorkVTable *)CMBaseObjectGetVTable(n);
    mc->notificationBarrier = barrier;
    mc->derivedStorageSize = sizeof(Store);
    mv->base.baseClass = mc;
    printf("mixed create %d\n", (int)CMDerivedObjectCreate(NULL, &mv->base, MTPluginTrackReaderGetClassID(), &q));
    nat_use("the mixed", q, n);
    use("the mixed", q, n);

    /* found by name */
    const CMBaseVTable *(*get)(CMBaseObjectRef) = dlsym(RTLD_DEFAULT, "CMBaseObjectGetVTable");
    printf("dlsym: same table %d invalidate %d\n", get(n) == CMBaseObjectGetVTable(n), (int)get(n)->baseClass->invalidate(n));
    end(n), end(n2), end(p), end(q);
    return 0;
}
