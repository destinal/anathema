// anathema-sharp-default: on a small panel with many dots macOS starts at 1x, and everything is tiny; it picks 2x by itself
// only from 3840x2160 (and 2880x1800 built in). Our drivers offer the panel's own size at 2x; this chooses it once, when
// such a display is first seen. A launch agent starts it at the login window and in every account (net.summyt.anathema
// .sharp-default). A display it chose for, or found somebody's own choice on, is never touched again: its identity (the
// UUID macOS makes for it, nothing else) goes into Library/Application Support/Anathema/sharp-default of the account.
// To undo: pick another size in System Settings > Displays.
#include <ApplicationServices/ApplicationServices.h>
#include <objc/message.h>
#include <objc/runtime.h>
#include <dispatch/dispatch.h>
#include <fcntl.h>
#include <pwd.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#include "when.h"

static char memory[1024];
static dispatch_source_t later;

static int known(const char *uuid) {
    char line[64];
    FILE *f = fopen(memory, "r");
    int found = 0;
    while (f && !found && fgets(line, sizeof line, f)) found = !strncmp(line, uuid, strlen(uuid));
    if (f) fclose(f);
    return found;
}

static int remember(const char *uuid) {
    FILE *f = fopen(memory, "a");
    if (!f) return 0;
    const int wrote = fprintf(f, "%s\n", uuid) > 0;
    return (!fclose(f)) && wrote;
}

static Shape shapeOf(CGDisplayModeRef m) {
    const Shape s = {(unsigned)CGDisplayModeGetWidth(m), (unsigned)CGDisplayModeGetHeight(m),
        (unsigned)CGDisplayModeGetPixelWidth(m), (unsigned)CGDisplayModeGetPixelHeight(m),
        !!(CGDisplayModeGetIOFlags(m) & 4 /* kDisplayModeDefaultFlag */)};
    return s;
}

static void display(CGDirectDisplayID d) {
    // asleep or a mirror: the next change of the displays brings us back
    if (CGDisplayIsAsleep(d) || CGDisplayIsInMirrorSet(d)) return;
    char uuid[64] = "";
    CFUUIDRef u = CGDisplayCreateUUIDFromDisplayID(d);
    CFStringRef s = u ? CFUUIDCreateString(NULL, u) : NULL;
    if (s) CFStringGetCString(s, uuid, sizeof uuid, kCFStringEncodingUTF8);
    if (s) CFRelease(s);
    if (u) CFRelease(u);
    if (!uuid[0] || known(uuid)) return;
    CGDisplayModeRef current = CGDisplayCopyDisplayMode(d);
    if (!current) return;
    const Shape now = shapeOf(current);
    const double hz = CGDisplayModeGetRefreshRate(current);
    CFStringRef key = kCGDisplayShowDuplicateLowResolutionModes;
    CFTypeRef yes = kCFBooleanTrue;
    CFDictionaryRef options = CFDictionaryCreate(NULL, (const void **)&key, &yes, 1,
        &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
    CFArrayRef modes = CGDisplayCopyAllDisplayModes(d, options);
    CGDisplayModeRef sharp = NULL; // of several the one whose refresh rate is nearest the present one
    double off = 1e9;
    for (CFIndex i = 0; modes && i < CFArrayGetCount(modes); i++) {
        CGDisplayModeRef m = (CGDisplayModeRef)CFArrayGetValueAtIndex(modes, i);
        const Shape other = shapeOf(m);
        double by = CGDisplayModeGetRefreshRate(m) - hz;
        if (by < 0) by = -by;
        if (sharpOf(&now, &other) && CGDisplayModeIsUsableForDesktopGUI(m) && by < off) sharp = m, off = by;
    }
    const int todo = what(&now, CGDisplayScreenSize(d).width, sharp != NULL);
    // remembered first: whatever happens to the switch, it is not tried again
    if (todo != kLeave && remember(uuid) && todo != kRemember) {
        CGDisplayConfigRef c;
        CGError e = CGBeginDisplayConfiguration(&c);
        if (!e) {
            e = CGConfigureDisplayWithDisplayMode(c, d, todo == kKeep ? current : sharp, NULL);
            if (e) CGCancelDisplayConfiguration(c);
            else e = CGCompleteDisplayConfiguration(c, kCGConfigurePermanently);
        }
        fprintf(stderr, "anathema-sharp-default: %ux%u at 2x: %d\n", now.pixelsWide, now.pixelsHigh, e);
    }
    if (modes) CFRelease(modes);
    CFRelease(options);
    CGDisplayModeRelease(current);
}

static void look(void *unused) {
    (void)unused;
    CGDirectDisplayID list[16];
    uint32_t n = 0;
    if (CGGetOnlineDisplayList(16, list, &n)) return;
    for (uint32_t i = 0; i < n && i < 16; i++) display(list[i]);
}

// once the displays have been quiet for some seconds: not while one is plugged in or wakes
static void soon(void) {
    dispatch_source_set_timer(later, dispatch_time(DISPATCH_TIME_NOW, 3 * NSEC_PER_SEC), DISPATCH_TIME_FOREVER, NSEC_PER_SEC / 10);
}

static void changed(CGDirectDisplayID d, CGDisplayChangeSummaryFlags flags, void *unused) {
    (void)d, (void)flags, (void)unused;
    soon();
}

int main(void) {
    // the login window runs us as root, without HOME
    const struct passwd *me = getpwuid(getuid());
    if (!me) return 0;
    const char *const parts[] = {"/Library", "/Application Support", "/Anathema"};
    int at = snprintf(memory, sizeof memory, "%s", me->pw_dir);
    for (int i = 0; i < 3; i++) {
        at += snprintf(memory + at, sizeof memory - at, "%s", parts[i]);
        if (at >= (int)sizeof memory - 16) return 0;
        mkdir(memory, 0700);
    }
    snprintf(memory + at, sizeof memory - at, "/sharp-default");
    later = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, dispatch_get_main_queue());
    dispatch_source_set_event_handler_f(later, look);
    CGDisplayRegisterReconfigurationCallback(changed, NULL);
    soon();
    dispatch_resume(later);
    // AppKit's event loop, without a Dock icon or a menu: a plain run loop is told of our own changes only, never of a
    // display that is plugged in
    id app = ((id (*)(Class, SEL))objc_msgSend)(objc_getClass("NSApplication"), sel_registerName("sharedApplication"));
    ((BOOL (*)(id, SEL, long))objc_msgSend)(app, sel_registerName("setActivationPolicy:"), 2 /* prohibited */);
    ((void (*)(id, SEL))objc_msgSend)(app, sel_registerName("run"));
    return 0;
}
