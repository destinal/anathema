// One call across the boundary per operation, for every kind of call the translator treats in its own way. The other side does as little as possible,
// so the number is mostly the price of getting there and back.
#include "bench.h"
#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#include <dlfcn.h>
#include <setjmp.h>
#include <signal.h>
#include <stdarg.h>
#include <stdlib.h>
long lib_int(long a, long b);
CGRect lib_rect(CGRect r, double d);
long lib_cb(long (*f)(long), long x);

@interface Obj : NSObject { @public CGRect _r; long _v; }
- (long)add:(long)x;
- (void)setRect:(CGRect)r;
- (CGRect)rect;
@end
@implementation Obj
- (long)add:(long)x { return _v += x; }
- (void)setRect:(CGRect)r { _r = r; }
- (CGRect)rect { return _r; }
- (NSUInteger)hash { return 42; }
- (BOOL)isEqual:(id)o { return self == o; }
@end
static NSArray *arr; static Obj *obj; static CFArrayRef cfa; static NSValue *val; static NSString *str; static NSIndexSet *idx;
static volatile long sink;

// the program's own calls: nothing crosses
static NI long own(long a) { KEEP(a); return a + 1; }
static u64 b_own(u64 n) { long s = 0; for (u64 i = 0; i < n; i++) s = own(s); return s; }
static long (*volatile fp)(long) = own;
static u64 b_ownptr(u64 n) { long s = 0; for (u64 i = 0; i < n; i++) s = fp(s); return s; }
static u64 b_ownmsg(u64 n) { obj->_v = 0; for (u64 i = 0; i < n; i++) [obj add:1]; return obj->_v; }
static u64 b_ownmsgrect(u64 n) { for (u64 i = 0; i < n; i++) [obj setRect:CGRectMake(i, 2, 3, 4)]; return (u64)obj->_r.origin.x; }
static u64 b_ownimp(u64 n) {
    IMP im = [obj methodForSelector:@selector(setRect:)];
    for (u64 i = 0; i < n; i++) ((void (*)(id, SEL, CGRect))im)(obj, @selector(setRect:), CGRectMake(i, 2, 3, 4));
    return (u64)obj->_r.origin.x;
}
// functions of system libraries
static u64 b_cint(u64 n) { u64 s = 0; for (u64 i = 0; i < n; i++) s += CFArrayGetCount(cfa); return s; }
static u64 b_cptr(u64 n) { CFIndex (*volatile f)(CFArrayRef) = CFArrayGetCount; u64 s = 0; for (u64 i = 0; i < n; i++) s += f(cfa); return s; }
static u64 b_cdlsym(u64 n) { CFIndex (*volatile f)(CFArrayRef) = dlsym(RTLD_DEFAULT, "CFArrayGetCount"); u64 s = 0; for (u64 i = 0; i < n; i++) s += f(cfa); return s; }
static u64 b_cdouble(u64 n) { double (*volatile f)(double, double) = fdim; double s = 0; for (u64 i = 0; i < n; i++) s += f(i, 1); return (u64)s; }
static u64 b_crect(u64 n) { u64 s = 0; for (u64 i = 0; i < n; i++) s += CGRectContainsPoint(CGRectMake(0, 0, 100, 100), CGPointMake(i & 127, 5)); return s; }
static u64 b_crectret(u64 n) { CGRect r = {{0, 0}, {5, 5}}; for (u64 i = 0; i < n; i++) r = CGRectOffset(r, 1, 1); return (u64)r.origin.x; }
static u64 b_csret(u64 n) { double s = 0; CGAffineTransform t = CGAffineTransformIdentity; for (u64 i = 0; i < n; i++) { t = CGAffineTransformTranslate(t, 1, 0); } s = t.tx; return (u64)s; }
static u64 b_malloc(u64 n) { for (u64 i = 0; i < n; i++) { void *p = malloc(32); KEEP(p); free(p); } return n; }
// variadic
static u64 b_snprintf(u64 n) { char b[64]; u64 s = 0; for (u64 i = 0; i < n; i++) s += snprintf(b, sizeof b, "%d %s", (int)i & 255, "abc"); return s; }
static u64 b_nsformat(u64 n) { u64 s = 0; for (u64 i = 0; i < n; i++) @autoreleasepool { s += [[NSString stringWithFormat:@"%d %@", (int)i & 255, str] length]; } return s; }
static NI int myv(const char *f, ...) { char b[64]; va_list a; va_start(a, f); int r = vsnprintf(b, sizeof b, f, a); va_end(a); return r; }
static u64 b_vsnprintf(u64 n) { u64 s = 0; for (u64 i = 0; i < n; i++) s += myv("%d %s", (int)i & 255, "abc"); return s; }
// objective-c messages to system classes
static u64 b_msg(u64 n) { u64 s = 0; for (u64 i = 0; i < n; i++) s += [arr count]; return s; }
static u64 b_msgobj(u64 n) { u64 s = 0; for (u64 i = 0; i < n; i++) s += [arr objectAtIndex:i & 7] == obj; return s; }
static u64 b_msgrect(u64 n) { u64 s = 0; for (u64 i = 0; i < n; i++) { CGRect r; [val getValue:&r size:sizeof r]; s += (u64)r.size.width; } return s; }
static u64 b_msgsret(u64 n) { u64 s = 0; for (u64 i = 0; i < n; i++) s += (u64)[val rectValue].size.width; return s; }
static u64 b_msgrange(u64 n) { u64 s = 0; for (u64 i = 0; i < n; i++) s += [str rangeOfString:@"b"].location; return s; }
static u64 b_retain(u64 n) { for (u64 i = 0; i < n; i++) { [obj retain]; [obj release]; } return n; }
static u64 b_alloc(u64 n) { for (u64 i = 0; i < n; i++) [[Obj alloc] release]; return n; }
// system code calling the program
static void apply(const void *v, void *c) { *(long *)c += 1; }
static u64 b_cbfn(u64 n) { long s = 0; CFRange r = {0, CFArrayGetCount(cfa)}; for (u64 i = 0; i < n / r.length; i++) CFArrayApplyFunction(cfa, r, apply, &s); return s; }
static u64 b_cbblock(u64 n) { __block long s = 0; for (u64 i = 0; i < n / 1024; i++) [arr enumerateObjectsUsingBlock:^(id o, NSUInteger k, BOOL *st) { s += k & 1; }]; return s; }
static u64 b_cbrange(u64 n) { __block long s = 0; for (u64 i = 0; i < n / 512; i++) [idx enumerateRangesUsingBlock:^(NSRange r, BOOL *st) { s += r.length; }]; return s; }
static u64 b_cbmsg(u64 n) { u64 s = 0; NSArray *a = arr; for (u64 i = 0; i < n / 1024; i++) s += [a indexOfObject:str] & 1; return s; }
static u64 b_dispatch(u64 n) { static dispatch_queue_t q; if (!q) q = dispatch_queue_create("b", 0); __block long s = 0; for (u64 i = 0; i < n; i++) dispatch_sync(q, ^{ s++; }); return s; }
static u64 b_kvc(u64 n) { u64 s = 0; for (u64 i = 0; i < n; i++) @autoreleasepool { s += [[obj valueForKey:@"rect"] objCType][0]; } return s; }
// another translated image
static u64 b_libint(u64 n) { long s = 0; for (u64 i = 0; i < n; i++) s = lib_int(s & 255, i); return s; }
static u64 b_librect(u64 n) { CGRect r = {{0, 0}, {5, 5}}; for (u64 i = 0; i < n; i++) r = lib_rect(r, 1); return (u64)r.origin.x; }
static u64 b_libcb(u64 n) { long s = 0; for (u64 i = 0; i < n; i++) s = lib_cb(own, s); return s; }
// signals, jumps, thread variables
static void on(int s) { sink++; }
static u64 b_signal(u64 n) { signal(SIGUSR1, on); sink = 0; for (u64 i = 0; i < n; i++) raise(SIGUSR1); return sink; }
static u64 b_setjmp(u64 n) { u64 volatile s = 0; for (u64 volatile i = 0; i < n; i++) { jmp_buf j; if (!_setjmp(j)) _longjmp(j, 1); s++; } return s; }
static _Thread_local long tv;
static NI long tvinc(void) { return ++tv; }
static u64 b_tls(u64 n) { tv = 0; for (u64 i = 0; i < n; i++) tvinc(); return tv; }

int main(int argc, char **argv) {
    obj = [Obj new]; str = [[NSString stringWithUTF8String:"abcabcabc-not-tagged-\xc3\xa9"] retain];
    id v[1024]; for (int i = 0; i < 1024; i++) v[i] = obj;
    arr = [[NSArray alloc] initWithObjects:v count:1024]; cfa = (CFArrayRef)arr; val = [[NSValue valueWithRect:NSMakeRect(1, 2, 3, 4)] retain];
    NSMutableIndexSet *m = [NSMutableIndexSet new]; for (int i = 0; i < 512; i++) [m addIndex:i * 3]; idx = m;
    static const bcase c[] = {
        {"own.call", b_own, 1 << 19}, {"own.pointer", b_ownptr, 1 << 19}, {"own.message", b_ownmsg, 1 << 17}, {"own.message-rect", b_ownmsgrect, 1 << 16},
        {"own.imp-rect", b_ownimp, 1 << 16}, {"own.threadvar", b_tls, 1 << 18},
        {"c.int", b_cint, 1 << 17}, {"c.int-pointer", b_cptr, 1 << 17}, {"c.int-dlsym", b_cdlsym, 1 << 17}, {"c.double", b_cdouble, 1 << 17},
        {"c.rect-in", b_crect, 1 << 16}, {"c.rect-inout", b_crectret, 1 << 16}, {"c.transform", b_csret, 1 << 16}, {"c.malloc-free", b_malloc, 1 << 16},
        {"var.snprintf", b_snprintf, 1 << 14}, {"var.vsnprintf", b_vsnprintf, 1 << 14}, {"var.nsstring", b_nsformat, 1 << 12},
        {"objc.count", b_msg, 1 << 17}, {"objc.object", b_msgobj, 1 << 16}, {"objc.rect-out", b_msgrect, 1 << 15}, {"objc.rect-return", b_msgsret, 1 << 15},
        {"objc.range-return", b_msgrange, 1 << 14}, {"objc.retain-release", b_retain, 1 << 16}, {"objc.alloc", b_alloc, 1 << 15},
        {"cb.function", b_cbfn, 1 << 17}, {"cb.block", b_cbblock, 1 << 17}, {"cb.block-range", b_cbrange, 1 << 16}, {"cb.method", b_cbmsg, 1 << 17},
        {"cb.dispatch-sync", b_dispatch, 1 << 15}, {"cb.kvc-rect", b_kvc, 1 << 13},
        {"image.int", b_libint, 1 << 16}, {"image.rect", b_librect, 1 << 16}, {"image.callback", b_libcb, 1 << 16},
        {"sys.signal", b_signal, 1 << 10}, {"sys.setjmp", b_setjmp, 1 << 14},
    };
    return bench_main(c, sizeof c / sizeof *c, argc, argv, 8);
}
