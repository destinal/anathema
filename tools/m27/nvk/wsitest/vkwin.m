/* vkwin: a whole Vulkan program in macOS windows through VK_EXT_metal_surface, on a driver loaded without a loader. SPDX-License-Identifier: MIT
 *   vkwin DRIVER.dylib SHOTDIR [SOAK_SECONDS [PART...]]      PART: plain start resize minimise modes two close main soak (all of them without a PART)
 * Every picture has coloured squares in its corners and its own number as 24 black and white bars, so that a picture of the screen tells
 * which frame was there (winpix.py). "AT name window x y w h frame background" comes before every "SHOT name"; then the program waits for
 * SHOTDIR/name.ok. Rendering goes on meanwhile, on one thread per window, as in a game. Exit status: 0 all right, 1 something failed. */
#define VK_NO_PROTOTYPES
#define VK_USE_PLATFORM_METAL_EXT
#import <AppKit/AppKit.h>
#import <QuartzCore/QuartzCore.h>
#include <dlfcn.h>
#include <mach/mach.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>
#include <time.h>
#include <unistd.h>
#include <vulkan/vulkan.h>
static int failed; static const char *shots; static unsigned soak = 600;
#define SAY(...) do { printf(__VA_ARGS__); printf("\n"); fflush(stdout); } while (0)
#define CHECK(c, ...) do { if (!(c)) failed++; printf("%s ", (c) ? "ok  " : "FAIL"); SAY(__VA_ARGS__); } while (0)
static double now(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW) / 1e6; }
static void onMain(void (^b)(void)) { dispatch_sync(dispatch_get_main_queue(), b); }

#define INST(X) X(vkDestroyInstance) X(vkEnumeratePhysicalDevices) X(vkGetPhysicalDeviceProperties) X(vkGetPhysicalDeviceQueueFamilyProperties) X(vkCreateDevice) X(vkGetDeviceProcAddr) \
    X(vkCreateMetalSurfaceEXT) X(vkDestroySurfaceKHR) X(vkGetPhysicalDeviceSurfaceSupportKHR) X(vkGetPhysicalDeviceSurfaceCapabilitiesKHR) X(vkGetPhysicalDeviceSurfaceFormatsKHR) X(vkGetPhysicalDeviceSurfacePresentModesKHR)
#define DEV(X) X(vkDestroyDevice) X(vkDeviceWaitIdle) X(vkGetDeviceQueue) X(vkQueueSubmit) X(vkQueuePresentKHR) X(vkCreateSwapchainKHR) X(vkDestroySwapchainKHR) X(vkGetSwapchainImagesKHR) X(vkAcquireNextImageKHR) \
    X(vkCreateImageView) X(vkDestroyImageView) X(vkCreateSemaphore) X(vkDestroySemaphore) X(vkCreateFence) X(vkDestroyFence) X(vkWaitForFences) X(vkResetFences) X(vkCreateCommandPool) X(vkDestroyCommandPool) \
    X(vkAllocateCommandBuffers) X(vkBeginCommandBuffer) X(vkEndCommandBuffer) X(vkCmdPipelineBarrier) X(vkCmdBeginRendering) X(vkCmdEndRendering) X(vkCmdClearAttachments)
#define DECL(n) static PFN_##n n;
INST(DECL) DEV(DECL)
static VkInstance inst; static VkPhysicalDevice pd; static VkDevice dev; static VkQueue queue; static pthread_mutex_t qlock = PTHREAD_MUTEX_INITIALIZER;

#define MAXI 8
struct win {
    NSWindow *w; CAMetalLayer *layer; VkSurfaceKHR surface; VkSwapchainKHR sc; VkImage img[MAXI]; VkImageView view[MAXI]; VkSemaphore done[MAXI], got[2]; VkFence fence[2]; VkCommandPool pool; VkCommandBuffer cb[2];
    uint32_t n, width, height; VkPresentModeKHR mode; uint32_t bg; int id; pthread_t thread;
    _Atomic int stop, remake, left; _Atomic unsigned long frames; _Atomic unsigned made, suboptimal, outofdate, timeouts; _Atomic int error; _Atomic uint64_t last, longest;      /* last, longest: in us */
};
static void offLayer(struct win *w)
{
    pthread_mutex_lock(&qlock); vkDeviceWaitIdle(dev); pthread_mutex_unlock(&qlock);
    for (uint32_t i = 0; i < w->n; i++) { vkDestroyImageView(dev, w->view[i], 0); vkDestroySemaphore(dev, w->done[i], 0); } w->n = 0;
}
static int make(struct win *w)
{
    VkSurfaceCapabilitiesKHR c; VkResult r = vkGetPhysicalDeviceSurfaceCapabilitiesKHR(pd, w->surface, &c); if (r) return r; if (!c.currentExtent.width || !c.currentExtent.height) return VK_NOT_READY;
    uint32_t n = c.minImageCount < 3 ? 3 : c.minImageCount; if (c.maxImageCount && n > c.maxImageCount) n = c.maxImageCount; VkSwapchainKHR old = w->sc; offLayer(w);
    VkSwapchainCreateInfoKHR ci = { VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR, 0, 0, w->surface, n, VK_FORMAT_B8G8R8A8_UNORM, VK_COLOR_SPACE_SRGB_NONLINEAR_KHR, c.currentExtent, 1, VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT, VK_SHARING_MODE_EXCLUSIVE, 0, 0, c.currentTransform, VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR, w->mode, VK_TRUE, old };
    r = vkCreateSwapchainKHR(dev, &ci, 0, &w->sc); if (old) vkDestroySwapchainKHR(dev, old, 0); if (r) { w->sc = 0; return r; }
    w->n = MAXI; r = vkGetSwapchainImagesKHR(dev, w->sc, &w->n, w->img); if (r) return r; w->width = c.currentExtent.width; w->height = c.currentExtent.height; w->made++;
    for (uint32_t i = 0; i < w->n; i++) { VkImageViewCreateInfo vi = { VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO, 0, 0, w->img[i], VK_IMAGE_VIEW_TYPE_2D, VK_FORMAT_B8G8R8A8_UNORM, { 0 }, { VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1 } }; VkSemaphoreCreateInfo si = { VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO };
        if ((r = vkCreateImageView(dev, &vi, 0, &w->view[i])) || (r = vkCreateSemaphore(dev, &si, 0, &w->done[i]))) return r; }
    return 0;
}
static void rect(VkCommandBuffer b, struct win *w, uint32_t rgb, int x, int y, int cx, int cy)
{
    if (x < 0) { cx += x; x = 0; } if (y < 0) { cy += y; y = 0; } if (x + cx > (int)w->width) cx = (int)w->width - x; if (y + cy > (int)w->height) cy = (int)w->height - y; if (cx <= 0 || cy <= 0) return;
    VkClearAttachment a = { VK_IMAGE_ASPECT_COLOR_BIT, 0, { { { (rgb >> 16 & 255) / 255.f, (rgb >> 8 & 255) / 255.f, (rgb & 255) / 255.f, 1 } } } }; VkClearRect r = { { { x, y }, { (uint32_t)cx, (uint32_t)cy } }, 0, 1 }; vkCmdClearAttachments(b, 1, &a, 1, &r);
}
static int record(struct win *w, VkCommandBuffer b, uint32_t i, unsigned long no)
{
    VkCommandBufferBeginInfo bi = { VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO, 0, VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT, 0 }; VkResult r = vkBeginCommandBuffer(b, &bi); if (r) return r; int W = w->width, H = w->height;
    VkImageMemoryBarrier m = { VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER, 0, 0, VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT, VK_IMAGE_LAYOUT_UNDEFINED, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL, VK_QUEUE_FAMILY_IGNORED, VK_QUEUE_FAMILY_IGNORED, w->img[i], { VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1 } };
    vkCmdPipelineBarrier(b, VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT, VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT, 0, 0, 0, 0, 0, 1, &m);
    VkRenderingAttachmentInfo a = { VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO, 0, w->view[i], VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL, 0, 0, 0, VK_ATTACHMENT_LOAD_OP_CLEAR, VK_ATTACHMENT_STORE_OP_STORE, { { { (w->bg >> 16 & 255) / 255.f, (w->bg >> 8 & 255) / 255.f, (w->bg & 255) / 255.f, 1 } } } };
    VkRenderingInfo ri = { VK_STRUCTURE_TYPE_RENDERING_INFO, 0, 0, { { 0, 0 }, { w->width, w->height } }, 1, 0, 1, &a, 0, 0 }; vkCmdBeginRendering(b, &ri);
    rect(b, w, 0xff0000, 0, 0, 64, 64); rect(b, w, 0xffff00, W - 64, 0, 64, 64); rect(b, w, 0xffffff, 0, H - 64, 64, 64); rect(b, w, 0x0000ff, W - 64, H - 64, 64, 64);
    for (int k = 0; k < 24; k++) rect(b, w, no >> (23 - k) & 1 ? 0xffffff : 0, W / 2 - 96 + k * 8, H / 2 - 12, 8, 24);
    vkCmdEndRendering(b); m.srcAccessMask = VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT; m.dstAccessMask = 0; m.oldLayout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL; m.newLayout = VK_IMAGE_LAYOUT_PRESENT_SRC_KHR;
    vkCmdPipelineBarrier(b, VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, 0, 0, 0, 0, 0, 1, &m); return vkEndCommandBuffer(b);
}
static void *render(void *p)
{
    struct win *w = p; unsigned k = 0; int again = 1; VkResult r; w->last = now() * 1000;
    while (!w->stop) {
        if (again || atomic_exchange(&w->remake, 0)) { r = make(w); if (r == VK_NOT_READY) { usleep(5000); continue; } if (r) { w->error = r; break; } again = 0; }
        if ((r = vkWaitForFences(dev, 1, &w->fence[k], VK_TRUE, 5000000000ull))) { w->error = r; break; }
        uint32_t i; r = vkAcquireNextImageKHR(dev, w->sc, 2000000000ull, w->got[k], 0, &i); if (r == VK_TIMEOUT || r == VK_NOT_READY) { w->timeouts++; continue; }
        if (r == VK_ERROR_OUT_OF_DATE_KHR) { w->outofdate++; again = 1; continue; } if (r && r != VK_SUBOPTIMAL_KHR) { w->error = r; break; }
        unsigned long no = w->frames + 1; vkResetFences(dev, 1, &w->fence[k]); if ((r = record(w, w->cb[k], i, no))) { w->error = r; break; }
        VkPipelineStageFlags st = VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT; VkSubmitInfo si = { VK_STRUCTURE_TYPE_SUBMIT_INFO, 0, 1, &w->got[k], &st, 1, &w->cb[k], 1, &w->done[i] }; VkPresentInfoKHR pi = { VK_STRUCTURE_TYPE_PRESENT_INFO_KHR, 0, 1, &w->done[i], 1, &w->sc, &i, 0 };
        pthread_mutex_lock(&qlock); r = vkQueueSubmit(queue, 1, &si, w->fence[k]); VkResult r2 = r ? r : vkQueuePresentKHR(queue, &pi); pthread_mutex_unlock(&qlock); if (r) { w->error = r; break; }
        if (r2 == VK_SUBOPTIMAL_KHR) { w->suboptimal++; again = 1; } else if (r2 == VK_ERROR_OUT_OF_DATE_KHR) { w->outofdate++; again = 1; } else if (r2) { w->error = r2; break; }
        uint64_t t = now() * 1000; if (t - w->last > w->longest) w->longest = t - w->last; w->last = t; w->frames = no; k ^= 1;
    }
    w->left = 1; return 0;
}
static struct win *openWin(int id, int x, int y, int cx, int cy, uint32_t bg, VkPresentModeKHR mode)
{
    struct win *w = calloc(1, sizeof *w); w->id = id; w->bg = bg; w->mode = mode;
    onMain(^{ CGFloat top = NSScreen.mainScreen.frame.size.height; w->w = [[NSWindow alloc] initWithContentRect:NSMakeRect(x, top - y - cy, cx, cy) styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable | NSWindowStyleMaskMiniaturizable | NSWindowStyleMaskResizable backing:NSBackingStoreBuffered defer:NO];
        w->w.releasedWhenClosed = NO; w->w.title = [NSString stringWithFormat:@"vkwin %d", id]; w->layer = [[CAMetalLayer alloc] init]; w->layer.contentsScale = w->w.backingScaleFactor; NSView *v = w->w.contentView; v.layer = w->layer; v.wantsLayer = YES; [w->w makeKeyAndOrderFront:nil]; });
    VkMetalSurfaceCreateInfoEXT si = { VK_STRUCTURE_TYPE_METAL_SURFACE_CREATE_INFO_EXT, 0, 0, w->layer }; VkResult r = vkCreateMetalSurfaceEXT(inst, &si, 0, &w->surface); if (r) { SAY("FAIL surface %d", r); exit(1); }
    VkSemaphoreCreateInfo se = { VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO }; VkFenceCreateInfo fe = { VK_STRUCTURE_TYPE_FENCE_CREATE_INFO, 0, VK_FENCE_CREATE_SIGNALED_BIT }; VkCommandPoolCreateInfo pi = { VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO, 0, VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT, 0 }; vkCreateCommandPool(dev, &pi, 0, &w->pool);
    VkCommandBufferAllocateInfo ai = { VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, 0, w->pool, VK_COMMAND_BUFFER_LEVEL_PRIMARY, 2 }; vkAllocateCommandBuffers(dev, &ai, w->cb); for (int i = 0; i < 2; i++) { vkCreateSemaphore(dev, &se, 0, &w->got[i]); vkCreateFence(dev, &fe, 0, &w->fence[i]); }
    pthread_create(&w->thread, 0, render, w); return w;
}
static void endThread(struct win *w) { w->stop = 1; pthread_join(w->thread, 0); }
static void destroySwapchain(struct win *w) { offLayer(w); if (w->sc) vkDestroySwapchainKHR(dev, w->sc, 0); w->sc = 0; }
static void closeWin(struct win *w)
{
    endThread(w); destroySwapchain(w); for (int i = 0; i < 2; i++) { vkDestroySemaphore(dev, w->got[i], 0); vkDestroyFence(dev, w->fence[i], 0); } vkDestroyCommandPool(dev, w->pool, 0); vkDestroySurfaceKHR(inst, w->surface, 0);
    onMain(^{ [w->w close]; w->w.contentView.layer = nil; [w->w release]; [w->layer release]; }); free(w);
}
static const char *modeName(VkPresentModeKHR m) { return m == VK_PRESENT_MODE_FIFO_KHR ? "FIFO" : m == VK_PRESENT_MODE_MAILBOX_KHR ? "MAILBOX" : m == VK_PRESENT_MODE_IMMEDIATE_KHR ? "IMMEDIATE" : "FIFO_RELAXED"; }
static void at(const char *n, struct win *w)
{
    __block NSRect f; onMain(^{ f = [w->w convertRectToScreen:w->w.contentView.frame]; }); CGFloat top = NSScreen.screens[0].frame.size.height; unsigned long n0 = w->frames; double t = now(); usleep(250000); SAY("AT %s %d %.0f %.0f %.0f %.0f %lu %06x %.1f", n, w->id, f.origin.x, top - NSMaxY(f), f.size.width, f.size.height, (unsigned long)w->frames, w->bg, (w->frames - n0) * 1000.0 / (now() - t));
}
static void shot(const char *n, struct win *a, struct win *b)
{
    char f[600]; snprintf(f, sizeof f, "%s/%s.ok", shots, n); usleep(700000); if (a) at(n, a); if (b) at(n, b); SAY("SHOT %s", n); for (int i = 0; i < 200 && access(f, F_OK); i++) usleep(50000); if (access(f, F_OK)) CHECK(0, "no picture of %s was taken", n); if (a) SAY("AFTER %s %d %lu", n, a->id, (unsigned long)a->frames); if (b) SAY("AFTER %s %d %lu", n, b->id, (unsigned long)b->frames);
}
/* so many seconds of pictures: a rate and the longest time between two; must go on, without an error */
static double run(struct win *w, double seconds, const char *what, int least)
{
    unsigned long f = w->frames; w->longest = 0; double t = now(); usleep(seconds * 1e6); t = now() - t; f = w->frames - f; double silent = now() - w->last / 1000.0;
    CHECK(!w->error && (int)f >= least && !w->left, "%s: %.1f pictures a second, longest pause %.0f ms, last one %.0f ms ago, %ux%u, swapchains %u, suboptimal %u, out of date %u, acquire timeouts %u, error %d", what, f * 1000.0 / t, w->longest / 1000.0, silent, w->width, w->height, w->made, w->suboptimal, w->outofdate, w->timeouts, w->error); return f * 1000.0 / t;
}
static double footprint(void) { task_vm_info_data_t v; mach_msg_type_number_t n = TASK_VM_INFO_COUNT; return task_info(mach_task_self(), TASK_VM_INFO, (task_info_t)&v, &n) ? 0 : v.phys_footprint / 1048576.0; }
static unsigned ports(void) { mach_port_name_array_t a; mach_port_type_array_t t; mach_msg_type_number_t n = 0, m = 0; if (mach_port_names(mach_task_self(), &a, &n, &t, &m)) return 0; vm_deallocate(mach_task_self(), (vm_address_t)a, n * sizeof *a); vm_deallocate(mach_task_self(), (vm_address_t)t, m * sizeof *t); return n; }
static unsigned threads(void) { thread_act_array_t a; mach_msg_type_number_t n = 0; if (task_threads(mach_task_self(), &a, &n)) return 0; for (unsigned i = 0; i < n; i++) mach_port_deallocate(mach_task_self(), a[i]); vm_deallocate(mach_task_self(), (vm_address_t)a, n * sizeof *a); return n; }
static void size(struct win *w, int cx, int cy) { onMain(^{ NSRect f = [w->w frameRectForContentRect:NSMakeRect(0, 0, cx, cy)], o = w->w.frame; [w->w setFrame:NSMakeRect(o.origin.x, NSMaxY(o) - f.size.height, f.size.width, f.size.height) display:YES]; }); }

/* "plain": the same picture drawn by AppKit without Vulkan, 30 times a second: how late does the screen show a window here anyway? */
@interface Bars : NSView
@end
static unsigned long plainNo;
@implementation Bars
- (BOOL)isFlipped { return YES; }
- (void)drawRect:(NSRect)d
{
    (void)d; CGFloat W = self.bounds.size.width, H = self.bounds.size.height; unsigned long no = ++plainNo; [[NSColor colorWithSRGBRed:0x40 / 255. green:0x40 / 255. blue:0x40 / 255. alpha:1] set]; NSRectFill(self.bounds);
    NSColor *c[4] = { [NSColor colorWithSRGBRed:1 green:0 blue:0 alpha:1], [NSColor colorWithSRGBRed:1 green:1 blue:0 alpha:1], [NSColor colorWithSRGBRed:1 green:1 blue:1 alpha:1], [NSColor colorWithSRGBRed:0 green:0 blue:1 alpha:1] };
    for (int i = 0; i < 4; i++) { [c[i] set]; NSRectFill(NSMakeRect(i & 1 ? W - 64 : 0, i & 2 ? H - 64 : 0, 64, 64)); } for (int k = 0; k < 24; k++) { [(no >> (23 - k) & 1 ? c[2] : [NSColor colorWithSRGBRed:0 green:0 blue:0 alpha:1]) set]; NSRectFill(NSMakeRect(W / 2 - 96 + k * 8, H / 2 - 12, 8, 24)); }
}
@end
static void plain(void)
{
    struct win *w = calloc(1, sizeof *w); w->id = 99; w->bg = 0x404040; __block NSTimer *t; onMain(^{ CGFloat top = NSScreen.mainScreen.frame.size.height; w->w = [[NSWindow alloc] initWithContentRect:NSMakeRect(60, top - 80 - 360, 480, 360) styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskMiniaturizable backing:NSBackingStoreBuffered defer:NO]; w->w.releasedWhenClosed = NO; Bars *b = [[Bars alloc] initWithFrame:NSMakeRect(0, 0, 480, 360)]; w->w.contentView = b; [w->w makeKeyAndOrderFront:nil];
        t = [[NSTimer scheduledTimerWithTimeInterval:1 / 30. repeats:YES block:^(NSTimer *x) { (void)x; b.needsDisplay = YES; [b displayIfNeeded]; w->frames = plainNo; }] retain]; });
    usleep(2000000); for (int i = 1; i < 4; i++) { char n[20]; snprintf(n, sizeof n, "plain-%d", i); shot(n, w, 0); }
    __block int is = 0; double t0 = now(); onMain(^{ [w->w miniaturize:nil]; }); while (!is && now() - t0 < 8000) { usleep(100000); onMain(^{ is = w->w.miniaturized; }); } SAY("     without Vulkan: minimised %d after %.0f ms; this program is active %d, the window can be key %d", is, now() - t0, NSApp.active, w->w.canBecomeKeyWindow); onMain(^{ [t invalidate]; [w->w close]; });
}
static struct win *one; static int wants(int argc, char **argv, const char *p) { if (argc < 5) return 1; for (int i = 4; i < argc; i++) if (!strcmp(argv[i], p)) return 1; return 0; }
static char **av; static int ac;
static int argc_has_plain(void) { return wants(ac, av, "plain"); }
static void *test(void *arg)
{
    (void)arg; const VkPresentModeKHR F = VK_PRESENT_MODE_FIFO_KHR, M = VK_PRESENT_MODE_MAILBOX_KHR, I = VK_PRESENT_MODE_IMMEDIATE_KHR; const int X = 60, Y = 80, W = 480, H = 360; if (argc_has_plain()) plain(); one = openWin(1, X, Y, W, H, 0x206020, F); usleep(500000);
    { VkBool32 yes = 0; vkGetPhysicalDeviceSurfaceSupportKHR(pd, 0, one->surface, &yes); VkSurfaceFormatKHR f[16]; uint32_t n = 16, m = 8; vkGetPhysicalDeviceSurfaceFormatsKHR(pd, one->surface, &n, f); VkPresentModeKHR pm[8]; vkGetPhysicalDeviceSurfacePresentModesKHR(pd, one->surface, &m, pm); CHECK(yes && n && m, "surface: can present %d, %u formats, %u present modes", yes, n, m); for (uint32_t i = 0; i < m; i++) SAY("     %s", modeName(pm[i])); }
    if (wants(ac, av, "start")) { run(one, 5, "start, FIFO", 100); shot("start", one, 0); }
    if (wants(ac, av, "resize")) {
        size(one, 700, 500); run(one, 1.5, "larger", 20); shot("larger", one, 0); size(one, 320, 240); run(one, 1.5, "smaller", 20); shot("smaller", one, 0);
        unsigned m = one->made; double t = now(); for (int i = 0; i < 90; i++) { size(one, 320 + i * 4, 240 + i * 3); usleep(16000); } t = now() - t; run(one, 1, "90 sizes in a row", 10); SAY("     %u swapchains for 90 sizes in %.0f ms", one->made - m, t); shot("after-90-sizes", one, 0); size(one, W, H); usleep(300000); shot("first-size-again", one, 0); }
    if (wants(ac, av, "minimise")) {
        __block int is = 0; double t = now(); onMain(^{ [one->w miniaturize:nil]; }); while (!is && now() - t < 15000) { usleep(100000); onMain(^{ is = one->w.miniaturized; }); } CHECK(is, "the window is minimised, after %.0f ms", now() - t); run(one, 3, "minimised", 1); shot("minimised", 0, 0); onMain(^{ [one->w deminiaturize:nil]; }); usleep(1500000); onMain(^{ is = one->w.miniaturized; }); CHECK(!is, "the window is back"); run(one, 2, "restored", 30); shot("restored", one, 0);
        onMain(^{ [one->w orderOut:nil]; }); run(one, 3, "ordered out", 1); onMain(^{ [one->w makeKeyAndOrderFront:nil]; }); run(one, 2, "in front again", 30); shot("in-front-again", one, 0); }
    if (wants(ac, av, "modes")) { const VkPresentModeKHR ms[] = { M, I, F }; for (int i = 0; i < 3; i++) { char n[40]; one->mode = ms[i]; one->remake = 1; usleep(300000); run(one, 5, modeName(ms[i]), 100); snprintf(n, sizeof n, "mode-%s", modeName(ms[i])); shot(n, one, 0); } }
    if (wants(ac, av, "two")) { struct win *b = openWin(2, 640, 200, 400, 300, 0x602060, M); run(one, 5, "two windows, the first (FIFO)", 60); run(b, 5, "two windows, the second (MAILBOX)", 60); shot("two", one, b); size(b, 520, 380); run(b, 1.5, "two windows, the second larger", 20); shot("two-second-larger", one, b); closeWin(b); run(one, 1, "the second closed", 10); shot("second-closed", one, 0); }
    if (wants(ac, av, "close")) {
        struct win *b = openWin(3, 640, 200, 400, 300, 0x602020, F); run(b, 2, "a window to be closed", 20); onMain(^{ [b->w close]; }); run(b, 2, "closed while presenting", 1); double t = now(); closeWin(b); CHECK(now() - t < 1000, "swapchain, surface and window gone after %.0f ms", now() - t); shot("closed", one, 0);
        b = openWin(4, 640, 200, 400, 300, 0x206060, I); run(b, 1, "IMMEDIATE, to lose its layer", 20); onMain(^{ b->w.contentView.layer = [CALayer layer]; }); run(b, 1, "layer taken out of the window", 1); closeWin(b);
        for (int i = 0; i < 20; i++) { b = openWin(10 + i, 640, 200, 300, 200, 0x404080, i & 1 ? F : M); usleep(i * 7000); closeWin(b); } run(one, 1, "20 windows opened and closed at once", 10); shot("after-20-windows", one, 0); }
    if (wants(ac, av, "main")) { struct win *b = openWin(5, 640, 200, 400, 300, 0x604020, F); run(b, 1, "for the main thread", 20); endThread(b); __block double t; onMain(^{ t = now(); destroySwapchain(b); t = now() - t; }); CHECK(t < 500, "swapchain destroyed on the main thread in %.1f ms", t); closeWin(b); }
    if (wants(ac, av, "soak")) {
        struct win *b = openWin(6, 640, 200, 400, 300, 0x602060, M); usleep(3000000); one->longest = b->longest = 0; unsigned long f1 = one->frames, f2 = b->frames; double t0 = now(), m0 = 0, m1 = 0, gap = 0; unsigned p0 = 0, n = 0, stuck = 0;
        for (unsigned s = 0; s <= soak; s += 10) { double m = footprint(); if (s == 30) { m0 = m; p0 = ports(); } m1 = m; if (s % 60 == 0) SAY("     %4u s: %lu and %lu pictures, %.1f MB, %u ports, %u threads, longest pause %.0f and %.0f ms, swapchains %u and %u", s, one->frames - f1, b->frames - f2, m, ports(), threads(), one->longest / 1000.0, b->longest / 1000.0, one->made, b->made);
            if (s == soak / 2) shot("soak-half", one, b); gap = now() - one->last / 1000.0; if (gap > 1000 || now() - b->last / 1000.0 > 1000) stuck++; if (s % 60 == 30 && s < soak) { n++; size(b, 400 + n % 4 * 40, 300 + n % 4 * 30); } if (s < soak) while (now() < t0 + (s + 10) * 1000.0) usleep(20000); }
        CHECK(!one->error && !b->error && !stuck && one->longest < 1000000 && b->longest < 1000000, "%u s: %.1f and %.1f pictures a second, longest pause %.0f and %.0f ms, stuck %u, errors %d %d, acquire timeouts %u %u", soak, (one->frames - f1) * 1000.0 / (now() - t0), (b->frames - f2) * 1000.0 / (now() - t0), one->longest / 1000.0, b->longest / 1000.0, stuck, one->error, b->error, one->timeouts, b->timeouts);
        CHECK(soak < 120 || m1 - m0 < 8, "memory from %.1f to %.1f MB", m0, m1); CHECK(soak < 120 || ports() < p0 + 10, "ports from %u to %u", p0, ports()); shot("soak-end", one, b); closeWin(b); }
    closeWin(one); shot("end", 0, 0); pthread_mutex_lock(&qlock); vkDeviceWaitIdle(dev); vkDestroyDevice(dev, 0); vkDestroyInstance(inst, 0); SAY("vkwin: %d failed", failed); exit(failed ? 1 : 0);
}
int main(int argc, char **argv)
{
    @autoreleasepool {
        if (argc < 3) { puts("vkwin DRIVER.dylib SHOTDIR [SOAK_SECONDS [PART...]]"); return 2; } ac = argc; av = argv; shots = argv[2]; if (argc > 3) soak = atoi(argv[3]); setbuf(stdout, 0);
        void *h = dlopen(argv[1], RTLD_NOW | RTLD_LOCAL); if (!h) { SAY("FAIL %s", dlerror()); return 2; } PFN_vkGetInstanceProcAddr gipa = (PFN_vkGetInstanceProcAddr)dlsym(h, "vk_icdGetInstanceProcAddr"); VkResult (*neg)(uint32_t *) = (VkResult (*)(uint32_t *))dlsym(h, "vk_icdNegotiateLoaderICDInterfaceVersion"); uint32_t v = 5, n = 1; if (neg) neg(&v); if (!gipa) return 2;
        PFN_vkCreateInstance ci = (PFN_vkCreateInstance)gipa(0, "vkCreateInstance"); const char *ie[] = { "VK_KHR_surface", "VK_EXT_metal_surface" }, *de[] = { "VK_KHR_swapchain" }; VkApplicationInfo app = { VK_STRUCTURE_TYPE_APPLICATION_INFO, 0, "vkwin", 1, 0, 0, VK_API_VERSION_1_3 }; VkInstanceCreateInfo ii = { VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, 0, 0, &app, 0, 0, 2, ie }; VkResult r = ci(&ii, 0, &inst); if (r) { SAY("FAIL instance %d", r); return 2; }
#define GI(f) if (!(f = (PFN_##f)gipa(inst, #f))) { SAY("FAIL no " #f); return 2; }
#define GD(f) if (!(f = (PFN_##f)vkGetDeviceProcAddr(dev, #f))) { SAY("FAIL no " #f); return 2; }
        INST(GI) r = vkEnumeratePhysicalDevices(inst, &n, &pd); if (r < 0 || !n) { SAY("FAIL no device (%d)", r); return 2; } VkPhysicalDeviceProperties pp; vkGetPhysicalDeviceProperties(pd, &pp); SAY("device: %s, Vulkan %u.%u", pp.deviceName, VK_API_VERSION_MAJOR(pp.apiVersion), VK_API_VERSION_MINOR(pp.apiVersion));
        float pr = 1; VkDeviceQueueCreateInfo qi = { VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, 0, 0, 0, 1, &pr }; VkPhysicalDeviceVulkan13Features f13 = { VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES, .dynamicRendering = VK_TRUE }; VkDeviceCreateInfo di = { VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, &f13, 0, 1, &qi, 0, 0, 1, de, 0 }; r = vkCreateDevice(pd, &di, 0, &dev); if (r) { SAY("FAIL device %d", r); return 2; }
        DEV(GD) vkGetDeviceQueue(dev, 0, 0, &queue);
        [NSApplication sharedApplication]; [NSApp setActivationPolicy:NSApplicationActivationPolicyRegular]; [NSApp finishLaunching]; [NSApp activateIgnoringOtherApps:YES]; pthread_t t; pthread_create(&t, 0, test, 0); [NSApp run];
    }
    return 0;
}
