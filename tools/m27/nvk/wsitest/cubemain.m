/* cubemain: Khronos' vkcube (Vulkan-Tools, Apache-2.0, cube.c unchanged) in a macOS window made here instead of from its storyboard.
 *   vkcube [vkcube's options]    CUBE_SHOTS=DIR: says "SHOT name" at three moments and waits for DIR/name.ok. SPDX-License-Identifier: MIT */
#import <AppKit/AppKit.h>
#import <QuartzCore/QuartzCore.h>
#include <pthread.h>
#include <stdatomic.h>
#include <unistd.h>
#include "cube.c"
static struct demo cube; static NSWindow *win; static _Atomic int stop, frames, resized; static int ac; static const char **av;
static void *draw(void *p) { (void)p; while (!stop && !cube.quit) { if (resized) { resized = 0; demo_resize(&cube); } demo_run(&cube); frames++; } return 0; }
static void shot(const char *n, int seconds)
{
    const char *d = getenv("CUBE_SHOTS"); char f[600]; int a = frames; sleep(seconds); printf("%s: %.1f pictures a second, %dx%d\n", n, (frames - a) / (double)seconds, cube.width, cube.height); if (!d) return;
    snprintf(f, sizeof f, "%s/%s.ok", d, n); printf("SHOT %s\n", n); for (int i = 0; i < 200 && access(f, F_OK); i++) usleep(50000);
}
static void *steps(void *p)
{
    (void)p; pthread_t t; pthread_create(&t, 0, draw, 0); shot("cube-start", 5); shot("cube-turned", 1);
    dispatch_sync(dispatch_get_main_queue(), ^{ [win setContentSize:NSMakeSize(800, 560)]; }); shot("cube-larger", 4); stop = 1; pthread_join(t, 0); dispatch_sync(dispatch_get_main_queue(), ^{ demo_cleanup(&cube); [win close]; }); printf("vkcube: done, %d pictures\n", frames); exit(0);
}
int main(int argc, const char **argv)
{
    @autoreleasepool {
        ac = argc; av = argv; setbuf(stdout, 0); [NSApplication sharedApplication]; [NSApp setActivationPolicy:NSApplicationActivationPolicyRegular]; [NSApp finishLaunching]; CGFloat top = NSScreen.mainScreen.frame.size.height;
        win = [[NSWindow alloc] initWithContentRect:NSMakeRect(80, top - 90 - 420, 500, 420) styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskResizable backing:NSBackingStoreBuffered defer:NO]; win.releasedWhenClosed = NO; win.title = @"vkcube"; CAMetalLayer *l = [CAMetalLayer layer]; l.contentsScale = win.backingScaleFactor; win.contentView.layer = l; win.contentView.wantsLayer = YES; [win makeKeyAndOrderFront:nil]; [NSApp activateIgnoringOtherApps:YES];
        demo_main(&cube, l, ac, av); pthread_t t; pthread_create(&t, 0, steps, 0); [NSApp run];
    }
    return 0;
}
