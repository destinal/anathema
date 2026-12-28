// anathema-brightness: keeps the brightness a laptop's owner chose over a restart. macOS stores it nowhere, and our NVRAM
// lives in memory only. launchd starts this (root) once AnathemaPlatform's AnathemaBacklight is there, so never on a PC
// without a panel; it stays, asleep until the driver says that the level was changed.
// macOS also keeps the slider's own place beside the panel's level and starts it at 100 % whatever the panel shows; then
// "brighter" does nothing. So once the display is there the slider is set to the level the driver reports (the panel stays).
// The driver decides what is given back: never too dark for the login window, never over a level chosen since the start.
#include <CoreFoundation/CoreFoundation.h>
#include <IOKit/IOKitLib.h>
#include <IOKit/IOMessage.h>
#include <dispatch/dispatch.h>
#include <dlfcn.h>
#include <fcntl.h>
#include <signal.h>
#include <spawn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>

#include "level.h"

#define KEY CFSTR("AnathemaBrightnessLevel")
static io_service_t light;
static dispatch_source_t later;
static int seen = -1;
static int tries;                  // how often the slider may still be asked for, one a second
static const char *self;

// Says whether the level is one we knew. macOS also dims the panel before it goes dark while the slider stays: so the
// slider is only moved for news that is no level, a display that has come.
static int look(void) {
    int v = -1;
    CFTypeRef p = IORegistryEntryCreateCFProperty(light, KEY, NULL, 0);
    if (p && CFGetTypeID(p) == CFNumberGetTypeID()) CFNumberGetValue(p, kCFNumberIntType, &v);
    if (p) CFRelease(p);
    const int same = v == seen;
    seen = v;
    if (v >= 0 && v <= kTop && v != stored) save(v);
    return same;
}
// "slider": 0 = it stands where the panel is (now), 1 = no built-in display yet. In a process of its own: these libraries
// remember a WindowServer that was not there yet, and may wait for it.
static int slider(void) {
    alarm(10);
    void *cg = dlopen("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics", RTLD_LAZY);
    void *ds = dlopen("/System/Library/PrivateFrameworks/DisplayServices.framework/DisplayServices", RTLD_LAZY);
    if (!cg || !ds) return 2;
    int (*list)(uint32_t, uint32_t *, uint32_t *) = (int (*)(uint32_t, uint32_t *, uint32_t *))dlsym(cg, "CGGetOnlineDisplayList");
    int (*builtin)(uint32_t) = (int (*)(uint32_t))dlsym(cg, "CGDisplayIsBuiltin");
    int (*can)(uint32_t) = (int (*)(uint32_t))dlsym(ds, "DisplayServicesCanChangeBrightness");
    int (*get)(uint32_t, float *) = (int (*)(uint32_t, float *))dlsym(ds, "DisplayServicesGetBrightness");
    int (*panel)(uint32_t, float *) = (int (*)(uint32_t, float *))dlsym(ds, "DisplayServicesGetLinearBrightness");
    int (*set)(uint32_t, float) = (int (*)(uint32_t, float))dlsym(ds, "DisplayServicesSetBrightness");
    if (!list || !builtin || !can || !get || !panel || !set) return 2;
    uint32_t d[16], n = 0;
    if (list(16, d, &n)) return 1;
    for (uint32_t i = 0; i < n && i < 16; i++) {
        float at = -1, is = -1;
        if (!builtin(d[i])) continue;
        if (!can(d[i]) || get(d[i], &at) || panel(d[i], &is) || !(is >= 0 && is <= 1)) return 1;
        if (at - is < 0.01f && is - at < 0.01f) return 0;
        int r = set(d[i], is);
        printf("anathema-brightness: slider %.3f, panel %.3f: slider set: %d\n", at, is, r);
        return r != 0;
    }
    return 1;
}
static void ask(void *none) {
    char *v[] = {(char *)self, "slider", NULL}, *e[] = {NULL};
    pid_t p; int st = 0;
    (void)none;
    if (posix_spawn(&p, self, NULL, NULL, v, e) || waitpid(p, &st, 0) != p) return;
    if ((!WIFEXITED(st) || WEXITSTATUS(st) == 1) && --tries > 0)
        dispatch_after_f(dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC), dispatch_get_main_queue(), NULL, ask);
    else tries = 0;
}
static void match(int times) {          // one row of tries at a time
    const int idle = tries == 0;
    if (times > tries) tries = times;
    if (idle) ask(NULL);
}
static void changed(void *ref, io_service_t s, natural_t type, void *arg) {
    (void)ref; (void)s; (void)arg;          // a slider being drawn is a hundred changes: write once it rests
    if (type == kIOMessageServicePropertyChange)
        dispatch_source_set_timer(later, dispatch_time(DISPATCH_TIME_NOW, 2 * NSEC_PER_SEC), DISPATCH_TIME_FOREVER, NSEC_PER_SEC / 2);
}
int main(int argc, char **argv) {
    self = "/Library/Anathema/anathema-brightness";
    if (argc == 2 && !strcmp(argv[1], "slider")) return slider();
    light = IOServiceGetMatchingService(0, IOServiceMatching("AnathemaBacklight"));
    if (!light) return 0;
    dispatch_queue_t q = dispatch_get_main_queue();
    later = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, q);
    dispatch_source_set_event_handler(later, ^{ if (look()) match(5); });
    dispatch_source_set_timer(later, DISPATCH_TIME_FOREVER, DISPATCH_TIME_FOREVER, 0);
    dispatch_resume(later);
    signal(SIGTERM, SIG_IGN);               // the shutdown: what was chosen in the last two seconds counts too
    dispatch_source_t end = dispatch_source_create(DISPATCH_SOURCE_TYPE_SIGNAL, SIGTERM, 0, q);
    dispatch_source_set_event_handler(end, ^{ look(); exit(0); });
    dispatch_resume(end);
    IONotificationPortRef port = IONotificationPortCreate(0);
    io_object_t note;
    IONotificationPortSetDispatchQueue(port, q);
    kern_return_t r = IOServiceAddInterestNotification(port, light, kIOGeneralInterest, changed, NULL, &note);
    if ((stored = load()) >= 0) {
        CFNumberRef n = CFNumberCreate(NULL, kCFNumberIntType, &stored);
        kern_return_t g = IORegistryEntrySetCFProperty(light, KEY, n);
        printf("anathema-brightness: %d of %d given back: %x\n", stored, kTop, g);
        CFRelease(n);
    }
    printf("anathema-brightness: listening: %x\n", r);
    fflush(stdout);
    look();
    match(120);
    dispatch_main();
}
