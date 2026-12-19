/* layertest: what macOS does with IOSurfaces as layer contents when there is no Metal device. Public calls only.
 * It opens a window of its own at the top left and prints one line per finding. At "SHOT name" the host takes a picture of the screen and then makes the
 * file SHOTDIR/name.ok (at most 15 s are waited). Every commit comes from a thread without a run loop.
 *   layertest [SHOTDIR [more|size|order|single]]
 * The last part runs Mesa's wsi_iosurface_presenter.c, as NVK would, with pictures made by the CPU. */
#import <AppKit/AppKit.h>
#import <CoreVideo/CVDisplayLink.h>
#import <IOSurface/IOSurfaceRef.h>
#import <QuartzCore/QuartzCore.h>
#include "wsi_iosurface_layer.h"
#include "wsi_iosurface_presenter.h"
#include <pthread.h>
#include <unistd.h>
enum { W = 400, H = 300 };
static NSWindow *win; static NSView *view; static const char *shots = "/tmp/layertest";
static double now(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW) / 1e6; }
#define SAY(...) do { printf(__VA_ARGS__); printf("\n"); fflush(stdout); } while (0)
static void onMain(void (^b)(void)) { dispatch_sync(dispatch_get_main_queue(), b); }
static void shot(const char *n) { char f[600]; snprintf(f, sizeof f, "%s/%s.ok", shots, n); usleep(400000); SAY("SHOT %s", n); for (int i = 0; i < 150 && access(f, F_OK); i++) usleep(100000); if (access(f, F_OK)) SAY("note: no picture of %s", n); }
/* one colour, or (corners) red, green, blue and white from the top left clockwise, the rest the colour; argb */
static void fill(IOSurfaceRef s, uint32_t c, int corners)
{
    IOSurfaceLock(s, 0, 0); uint8_t *p = IOSurfaceGetBaseAddress(s); size_t pitch = IOSurfaceGetBytesPerRow(s), w = IOSurfaceGetWidth(s), h = IOSurfaceGetHeight(s);
    for (size_t y = 0; y < h; y++) for (size_t x = 0; x < w; x++) { int l = x < w / 4, r = x >= w - w / 4, t = y < h / 4, b = y >= h - h / 4;
        ((uint32_t *)(p + y * pitch))[x] = !corners ? c : t && l ? 0xffff0000 : t && r ? 0xff00ff00 : b && r ? 0xff0000ff : b && l ? 0xffffffff : c; }
    IOSurfaceUnlock(s, 0, 0);
}
static IOSurfaceRef surface(uint32_t c, int corners) { IOSurfaceRef s = wsi_iosurface_create(W, H); if (!s) { SAY("FAIL no surface"); exit(1); } fill(s, c, corners); return s; }
static double show(CALayer *l, id contents)
{
    @autoreleasepool { double t = now(); [CATransaction begin]; [CATransaction setDisableActions:YES]; l.contents = contents; [CATransaction commit]; [CATransaction flush]; return now() - t; }
}
/* a fresh CAMetalLayer without a device as the layer of the view, as an app has it */
static CAMetalLayer *metalLayer(void)
{
    __block CAMetalLayer *m; onMain(^{ m = [[CAMetalLayer alloc] init]; m.frame = NSMakeRect(0, 0, W, H); view.layer = m; view.wantsLayer = YES; }); usleep(200000); return m;
}
static CALayer *sublayer(CAMetalLayer *m)
{
    __block CALayer *l; onMain(^{ l = [[CALayer alloc] init]; l.frame = m.bounds; l.opaque = YES; l.actions = @{ @"contents" : [NSNull null] }; [m addSublayer:l]; }); usleep(200000); return l;
}
static int cmp(const void *a, const void *b) { double x = *(const double *)a, y = *(const double *)b; return (x > y) - (x < y); }
static void dist(const char *what, double *v, int n) { if (!n) { SAY("%s: never", what); return; } qsort(v, n, sizeof *v, cmp); SAY("%s: %d times, ms: least %.2f, median %.2f, most %.2f", what, n, v[0], v[n / 2], v[n - 1]); }
/* alternates two surfaces n times; after each commit, when does the new one become "in use", when is the old one let go? */
static void useCounts(CALayer *l, const char *where, int n)
{
    IOSurfaceRef s[2] = { surface(0xff804020, 0), surface(0xff208040, 0) }; static double taken[300], gone[300], com[300]; int nt = 0, ng = 0, early = 0, i, k;
    show(l, (id)s[1]); usleep(300000);
    for (i = 0; i < n; i++) {
        IOSurfaceRef new = s[i & 1], old = s[!(i & 1)]; com[i] = show(l, (id)new); double t = now(); int at = 0, ag = 0; if (!IOSurfaceIsInUse(new)) early++;
        for (k = 0; k < 2000 && !(at && ag); k++) { if (!at && IOSurfaceIsInUse(new)) { at = 1; taken[nt++] = now() - t; } if (!ag && !IOSurfaceIsInUse(old)) { ag = 1; gone[ng++] = now() - t; } usleep(100); }
        usleep(20000);
    }
    SAY("use counts, %s: %d commits, right after %d of them the new surface was not in use", where, n, early); dist("  commit took", com, n); dist("  new one in use after", taken, nt); dist("  old one let go after", gone, ng);
    show(l, nil); CFRelease(s[0]); CFRelease(s[1]);
}
/* 120 commits a second for five seconds with four surfaces, without asking whether they are free */
static void commits120(CALayer *l)
{
    IOSurfaceRef s[4]; static double d[600], late = 0; int i, k, used[5] = { 0 }; for (i = 0; i < 4; i++) s[i] = surface(0xff000000 | 0x303030 * (i + 1), 0);
    double t0 = now(); for (i = 0; i < 600; i++) { double t = t0 + i * 1000.0 / 120; while (now() < t) usleep(200); if (now() - t > late) late = now() - t; d[i] = show(l, (id)s[i % 4]); int n = 0; for (k = 0; k < 4; k++) n += IOSurfaceIsInUse(s[k]); used[n]++; }
    SAY("120 commits a second: %.0f ms for 600, at most %.1f ms behind", now() - t0, late); dist("  commit took", d, 600); SAY("  surfaces in use after a commit, 0 to 4: %d %d %d %d %d", used[0], used[1], used[2], used[3], used[4]);
    show(l, nil); for (i = 0; i < 4; i++) CFRelease(s[i]);
}
struct engine { pthread_mutex_t m; pthread_cond_t c; int busy[3]; uint64_t id; };
static void copied(void *d, uint32_t i) { struct engine *e = d; pthread_mutex_lock(&e->m); e->busy[i] = 0; pthread_cond_broadcast(&e->c); pthread_mutex_unlock(&e->m); }
static void presented(void *d, uint64_t id) { struct engine *e = d; pthread_mutex_lock(&e->m); e->id = id; pthread_cond_broadcast(&e->c); pthread_mutex_unlock(&e->m); }
static struct wsi_iosurface_presenter *engine(CAMetalLayer *m, struct engine *e, enum wsi_iosurface_pace pace, const char *name, int frames)
{
    static uint32_t *px[3]; static uint32_t w0, h0; uint32_t w, h; wsi_iosurface_layer_size(m, &w, &h); memset(e, 0, sizeof *e); pthread_mutex_init(&e->m, 0); pthread_cond_init(&e->c, 0);
    if (w != w0 || h != h0) for (int i = 0; i < 3; i++) px[i] = realloc(px[i], w * h * 4ul); w0 = w; h0 = h;
    struct wsi_iosurface_presenter_info in = { m, w, h, true, pace, 3, copied, presented, e }; struct wsi_iosurface_presenter *p = wsi_iosurface_presenter_create(&in); if (!p) { SAY("FAIL engine %s: not created", name); return 0; }
    double t = now(); for (int k = 0; k < frames; k++) { int i = k % 3; pthread_mutex_lock(&e->m); while (e->busy[i]) pthread_cond_wait(&e->c, &e->m); e->busy[i] = 1; pthread_mutex_unlock(&e->m);
        for (uint32_t y = 0; y < h; y++) for (uint32_t x = 0; x < w; x++) px[i][y * w + x] = x < w / 4 && y < h / 4 ? 0xffff0000 : x >= w - w / 4 && y >= h - h / 4 ? 0xff0000ff : (x + (uint32_t)k * 4) % w < 8 ? 0xffffffff : 0xff206020;
        wsi_iosurface_presenter_submit(p, px[i], w * 4, i, k + 1); }
    pthread_mutex_lock(&e->m); while (e->id < (uint64_t)frames) pthread_cond_wait(&e->c, &e->m); pthread_mutex_unlock(&e->m); t = now() - t; struct wsi_iosurface_presenter_stats s; wsi_iosurface_presenter_get_stats(p, &s);
    SAY("engine %s, %ux%u: %d pictures in %.0f ms, %.1f a second; %llu shown, %llu replaced, %llu dropped, %u surfaces", name, w, h, frames, t, frames * 1000.0 / t, s.shown, s.replaced, s.dropped, s.surfaces); return p;
}

/* ---- "more": what the first run left open ---- */
static _Atomic int ticks; static double tickAt[2000];
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
static CVReturn tick(CVDisplayLinkRef l, const CVTimeStamp *n, const CVTimeStamp *o, CVOptionFlags i, CVOptionFlags *f, void *d) { (void)l; (void)n; (void)o; (void)i; (void)f; (void)d; int k = ticks; if (k < 2000) tickAt[k] = now(); ticks = k + 1; return 0; }
static void rate(const char *what)
{
    static double gap[2000]; int n, i; usleep(50000); ticks = 0; double t = now(); usleep(3000000); n = ticks; t = now() - t; if (n > 2000) n = 2000;
    for (i = 1; i < n; i++) gap[i - 1] = tickAt[i] - tickAt[i - 1]; SAY("display link, %s: %.1f calls a second", what, n * 1000.0 / t); dist("  between two calls", gap, n > 1 ? n - 1 : 0);
}
/* four surfaces, one commit every period; how long after the commit that replaced it is a surface let go? */
static void steady(CALayer *l, int hz, int n)
{
    IOSurfaceRef s[4]; double since[4] = { 0 }; int wait[4] = { 0 }, i, k, g = 0, skip = 0, cur = -1; static double gone[1000]; for (i = 0; i < 4; i++) s[i] = surface(0xff000000 | 0x202830 * (i + 1), 0);
    double t0 = now(); for (i = 0; i < n; i++) { double t = t0 + i * 1000.0 / hz;
        do { for (k = 0; k < 4; k++) if (wait[k] && !IOSurfaceIsInUse(s[k])) { wait[k] = 0; gone[g++] = now() - since[k]; } usleep(100); } while (now() < t);
        for (k = 0; k < 4 && (k == cur || wait[k]); k++) { } if (k == 4) { skip++; continue; }
        show(l, (id)s[k]); if (cur >= 0) { wait[cur] = 1; since[cur] = now(); } cur = k; }
    qsort(gone, g, sizeof *gone, cmp); SAY("%d commits a second for %d: %d times no surface was free; a replaced one is let go after ms: 10%% %.1f, half %.1f, 90%% %.1f, 99%% %.1f, most %.1f (%d)", hz, n, skip, gone[g / 10], gone[g / 2], gone[g * 9 / 10], gone[g * 99 / 100], gone[g - 1], g);
    show(l, nil); for (i = 0; i < 4; i++) CFRelease(s[i]);
}
static void more(void)
{
    CAMetalLayer *m; CALayer *l; IOSurfaceRef a = surface(0xff404040, 1), b = surface(0xffff0000, 0), c = surface(0xff00ffff, 0); struct engine e; struct wsi_iosurface_presenter *p;
    CGDisplayModeRef mode = CGDisplayCopyDisplayMode(CGMainDisplayID()); CVDisplayLinkRef link = 0; CVDisplayLinkCreateWithActiveCGDisplays(&link); CVTime per = CVDisplayLinkGetNominalOutputVideoRefreshPeriod(link);
    SAY("display mode: %.2f Hz; display link: nominal %.2f Hz", CGDisplayModeGetRefreshRate(mode), per.timeValue ? (double)per.timeScale / per.timeValue : 0); CVDisplayLinkSetOutputCallback(link, tick, 0); CVDisplayLinkStart(link); rate("nothing drawn");
    m = metalLayer(); show(m, (id)c); shot("more-direct-1"); show(m, (id)a); shot("more-direct-2"); show(m, (id)b); shot("more-direct-3");
    m = metalLayer(); l = sublayer(m); show(l, (id)b); usleep(300000); fill(b, 0xff0000ff, 0); shot("more-no-commit");
    __block NSWindow *o; onMain(^{ o = [[NSWindow alloc] initWithContentRect:NSMakeRect(win.frame.origin.x + 100, win.frame.origin.y + 75, 200, 150) styleMask:NSWindowStyleMaskBorderless backing:NSBackingStoreBuffered defer:NO]; o.releasedWhenClosed = NO; o.backgroundColor = NSColor.whiteColor; o.level = win.level + 1; [o orderFrontRegardless]; }); shot("more-covered"); onMain(^{ [o orderOut:nil]; }); shot("more-uncovered");
    /* what the display's own space would show for P3 c8 64 32 */
    uint8_t px[2][4] = { { 0 } }; CGColorSpaceRef d = win.screen.colorSpace.CGColorSpace, from[2] = { CGColorSpaceCreateWithName(kCGColorSpaceSRGB), CGColorSpaceCreateWithName(kCGColorSpaceDisplayP3) }; CGFloat v[4] = { 200 / 255.0, 100 / 255.0, 50 / 255.0, 1 };
    for (int i = 0; i < 2; i++) { CGContextRef x = CGBitmapContextCreate(px[i], 1, 1, 8, 4, d, (CGBitmapInfo)kCGImageAlphaPremultipliedLast); CGColorRef q = CGColorCreate(from[i], v); CGContextSetFillColorWithColor(x, q); CGContextFillRect(x, CGRectMake(0, 0, 1, 1)); CGContextRelease(x); }
    SAY("c8 64 32 converted to the display's space: from sRGB %02x %02x %02x, from Display P3 %02x %02x %02x", px[0][0], px[0][1], px[0][2], px[1][0], px[1][1], px[1][2]);
    steady(l, 30, 150); steady(l, 60, 300); CVDisplayLinkStop(link);
    m = metalLayer(); p = engine(m, &e, WSI_IOSURFACE_FIFO, "fifo", 200); CVDisplayLinkStart(link); rate("after drawing"); onMain(^{ [win setContentSize:NSMakeSize(W + 100, H + 60)]; }); usleep(300000); shot("more-stretched"); if (p) wsi_iosurface_presenter_destroy(p);
    SAY("layertest: done"); exit(0);
}
#pragma clang diagnostic pop
/* ---- "size": what drawableSize and pixelFormat do to contents, directly and on a sublayer ---- */
static void size(void)
{
    IOSurfaceRef a = surface(0xff404040, 1), b = surface(0xffff0000, 0), c = surface(0xff00ffff, 0); CAMetalLayer *m; CALayer *l; struct engine e; struct wsi_iosurface_presenter *p;
    m = metalLayer(); onMain(^{ m.drawableSize = CGSizeMake(W, H); }); show(m, (id)c); shot("size-direct-1-cyan"); show(m, (id)b); shot("size-direct-2-red");
    m = metalLayer(); show(m, (id)c); usleep(300000); onMain(^{ m.pixelFormat = MTLPixelFormatBGRA8Unorm_sRGB; }); show(m, (id)b); shot("format-direct-red");
    m = metalLayer(); onMain(^{ m.drawableSize = CGSizeMake(W, H); }); l = sublayer(m); show(l, (id)c); shot("size-sub-1-cyan"); show(l, (id)b); shot("size-sub-2-red");
    onMain(^{ m.drawableSize = CGSizeMake(W * 2, H * 2); m.pixelFormat = MTLPixelFormatBGRA8Unorm_sRGB; m.opaque = NO; m.framebufferOnly = NO; }); shot("size-sub-3-still-red"); show(l, (id)a); shot("size-sub-4-corners"); show(l, (id)c); shot("size-sub-5-cyan");
    m = metalLayer(); onMain(^{ m.drawableSize = CGSizeMake(W, H); }); p = engine(m, &e, WSI_IOSURFACE_FIFO, "fifo after drawableSize", 60); shot("size-engine"); onMain(^{ m.drawableSize = CGSizeMake(W * 2, H * 2); }); if (p) wsi_iosurface_presenter_destroy(p);
    p = engine(m, &e, WSI_IOSURFACE_MAILBOX, "mailbox after another drawableSize", 60); shot("size-engine-2"); if (p) wsi_iosurface_presenter_destroy(p); SAY("layertest: done"); exit(0);
}
/* ---- "order": contents, then drawableSize, then other contents: three times with it, once without ---- */
static void order(void)
{
    IOSurfaceRef a = surface(0xff404040, 1), b = surface(0xffff0000, 0), c = surface(0xff00ffff, 0); char n[40];
    for (int i = 0; i < 4; i++) { CAMetalLayer *m = metalLayer(); show(m, (id)b); usleep(500000); if (i < 3) onMain(^{ m.drawableSize = CGSizeMake(W + i * 100, H + i * 75); }); usleep(500000);
        show(m, (id)a); snprintf(n, sizeof n, "order-%d-corners%s", i + 1, i < 3 ? "" : "-control"); shot(n); show(m, (id)c); snprintf(n, sizeof n, "order-%d-then-cyan", i + 1); shot(n); SAY("  the layer says: contents is the last one set %d", m.contents == (id)c); }
    SAY("layertest: done"); exit(0);
}
/* ---- "single": one picture, then nothing for a while: does the last one always get to the screen? After 400 ms ("early") and, 1.5 s later, again ("late") ---- */
static uint32_t colourOf(int i) { return 0xff000000u | (uint32_t)(i * 37 + 20 & 255) << 16 | (uint32_t)(i * 91 + 60 & 255) << 8 | (uint32_t)(250 - i * 2 & 255); }
static void want(const char *kind, int i) { char n[60]; snprintf(n, sizeof n, "%s-%03d-early", kind, i); SAY("WANT %s %06x", n, colourOf(i) & 0xffffff); shot(n); usleep(1500000); snprintf(n, sizeof n, "%s-%03d-late", kind, i); SAY("WANT %s %06x", n, colourOf(i) & 0xffffff); shot(n); }
static void single(void)
{
    static uint32_t px[W * H]; struct engine e; memset(&e, 0, sizeof e); pthread_mutex_init(&e.m, 0); pthread_cond_init(&e.c, 0); CAMetalLayer *m = metalLayer(); onMain(^{ m.drawableSize = CGSizeMake(W, H); });
    struct wsi_iosurface_presenter_info in = { m, W, H, true, WSI_IOSURFACE_FIFO, 3, copied, presented, &e }; struct wsi_iosurface_presenter *p = wsi_iosurface_presenter_create(&in); int i;
    for (i = 0; i < 40; i++) { for (int k = 0; k < W * H; k++) px[k] = colourOf(i); wsi_iosurface_presenter_submit(p, px, W * 4, 0, i + 1); want("engine", i); } wsi_iosurface_presenter_destroy(p);
    for (i = 0; i < 20; i++) { m = metalLayer(); show(m, (id)surface(0xff808080, 0)); usleep(400000); onMain(^{ m.drawableSize = CGSizeMake(W, H); }); show(m, (id)surface(colourOf(i), 0)); want("direct", i); }
    SAY("layertest: done"); exit(0);
}
static int wantMore, wantSize, wantOrder, wantSingle;
static void *test(void *arg)
{
    if (wantMore) more();
    if (wantSize) size();
    if (wantOrder) order();
    if (wantSingle) single();
    (void)arg; CAMetalLayer *m; CALayer *l; NSRect f = win.frame; struct engine e; struct wsi_iosurface_presenter *p, *q; IOSurfaceRef a = surface(0xff404040, 1), b = surface(0xffff0000, 0), c = surface(0xff00ffff, 0);
    SAY("window at %.0f,%.0f from the top left, %dx%d, scale %.1f, screen %.0fx%.0f", f.origin.x, NSMaxY(win.screen.frame) - NSMaxY(f), W, H, win.backingScaleFactor, win.screen.frame.size.width, win.screen.frame.size.height);
    m = metalLayer(); SAY("CAMetalLayer without a device: opaque %d, has contents %d, device %d, contentsScale %.1f, geometryFlipped %d", m.opaque, m.contents != nil, m.device != nil, m.contentsScale, m.geometryFlipped);
    shot("empty"); show(m, (id)b); shot("direct-red"); onMain(^{ m.drawableSize = CGSizeMake(W, H); }); shot("direct-red-resized"); show(m, (id)a); shot("direct-corners");
    m = metalLayer(); l = sublayer(m); shot("sub-empty"); show(l, (id)a); shot("sub-corners"); show(l, (id)b); shot("sub-red");
    fill(b, 0xff0000ff, 0); shot("pixels-no-commit"); show(l, (id)b); shot("pixels-same-object");
    @autoreleasepool { [CATransaction begin]; [CATransaction setDisableActions:YES]; l.contents = nil; l.contents = (id)b; [CATransaction commit]; [CATransaction flush]; } shot("pixels-nil-then-same"); show(l, (id)c); shot("pixels-other-object");
    useCounts(l, "window visible", 200); commits120(l); onMain(^{ [win orderOut:nil]; }); usleep(500000); useCounts(l, "window ordered out", 20); onMain(^{ [win makeKeyAndOrderFront:nil]; }); usleep(500000); show(l, (id)a); shot("back-again");
    /* the same numbers in sRGB (left) and Display P3 (right): on an sRGB display a compositor that converts shows them differently */
    IOSurfaceRef srgb = surface(0xffc86432, 0), p3 = surface(0xffc86432, 0); CGColorSpaceRef cs = CGColorSpaceCreateWithName(kCGColorSpaceDisplayP3); CFPropertyListRef pl = CGColorSpaceCopyPropertyList(cs); IOSurfaceSetValue(p3, kIOSurfaceColorSpace, pl);
    CALayer *r = sublayer(m); onMain(^{ l.frame = NSMakeRect(0, 0, W / 2, H); r.frame = NSMakeRect(W / 2, 0, W / 2, H); }); show(l, (id)srgb); show(r, (id)p3); NSString *name = win.screen.colorSpace.localizedName; SAY("display's color space: %s; left sRGB, right Display P3, both c8 64 32", name.UTF8String ?: "none"); shot("colour");
    m = metalLayer(); p = engine(m, &e, WSI_IOSURFACE_FIFO, "fifo", 300); if (!p) return 0; shot("engine-fifo");
    /* the next one takes over as a new swapchain does: created first, then the old one goes; there must be no gap */
    onMain(^{ [win setContentSize:NSMakeSize(W + 100, H + 60)]; }); usleep(300000); shot("engine-stretched"); struct engine e2; q = engine(m, &e2, WSI_IOSURFACE_MAILBOX, "mailbox after a resize", 1000); wsi_iosurface_presenter_destroy(p); shot("engine-mailbox");
    p = engine(m, &e, WSI_IOSURFACE_IMMEDIATE, "immediate", 300); if (q) wsi_iosurface_presenter_destroy(q); onMain(^{ [win orderOut:nil]; }); usleep(300000); q = engine(m, &e2, WSI_IOSURFACE_FIFO, "fifo, hidden window", 60); onMain(^{ [win makeKeyAndOrderFront:nil]; }); usleep(300000);
    if (q) wsi_iosurface_presenter_destroy(q); q = engine(m, &e2, WSI_IOSURFACE_FIFO, "fifo, shown again", 120); shot("engine-again"); if (p) wsi_iosurface_presenter_destroy(p);
    /* apps destroy a swapchain on the main thread */
    if (q) onMain(^{ double t = now(); wsi_iosurface_presenter_destroy(q); SAY("engine destroyed on the main thread in %.1f ms", now() - t); }); shot("engine-gone");
    SAY("layertest: done"); exit(0);
}
int main(int argc, char **argv)
{
    @autoreleasepool {
        if (argc > 1) shots = argv[1]; wantMore = argc > 2 && !strcmp(argv[2], "more"); wantSize = argc > 2 && !strcmp(argv[2], "size"); wantOrder = argc > 2 && !strcmp(argv[2], "order"); wantSingle = argc > 2 && !strcmp(argv[2], "single"); setbuf(stdout, 0); [NSApplication sharedApplication]; [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory]; NSScreen *s = NSScreen.mainScreen; if (!s) { SAY("layertest: no screen, so no window server to ask"); return 2; }
        NSRect r = NSMakeRect(40, NSMaxY(s.frame) - 60 - H, W, H); win = [[NSWindow alloc] initWithContentRect:r styleMask:NSWindowStyleMaskBorderless backing:NSBackingStoreBuffered defer:NO]; win.level = NSScreenSaverWindowLevel; win.backgroundColor = [NSColor colorWithSRGBRed:1 green:0 blue:1 alpha:1]; win.releasedWhenClosed = NO;
        view = win.contentView; [win orderFrontRegardless]; pthread_t t; dispatch_async(dispatch_get_main_queue(), ^{}); pthread_create(&t, 0, test, 0); [NSApp run];
    }
    return 0;
}
