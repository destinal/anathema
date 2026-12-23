// anathema-first-app: gives a restored app the front when, after a login, no app has it. Once per login, then it ends.
//
// loginwindow names the first restored app as the one that is to come to the front. WindowServer brings it there when the
// first app sets its menus, but only while loginwindow is still in front. AccessibilityUIServer takes the front a few seconds
// after every login. When that comes first, no app ever gets it: no menu bar and grey windows until the user clicks one.
// A real Mac with 27.3 does the same in that order (its apps held for 15 s: 2 of 2 logins). Its apps are just faster.
//
// Public AppKit and CoreGraphics only, no entitlement, no grant. When it may act: decide.h. No SDK is needed (build.sh).
#include "decide.h"
#include <stdint.h>

typedef const void *CFTypeRef;
typedef void *id, *SEL, *Class;
extern id objc_msgSend(void);
extern Class objc_getClass(const char *);
extern SEL sel_registerName(const char *);
extern void *objc_autoreleasePoolPush(void);
extern void objc_autoreleasePoolPop(void *);
extern void NSLog(CFTypeRef, ...);
extern double CFAbsoluteTimeGetCurrent(void);
extern int CFRunLoopRunInMode(CFTypeRef, double, unsigned char);
extern long CFArrayGetCount(CFTypeRef);
extern CFTypeRef CFArrayGetValueAtIndex(CFTypeRef, long), CFDictionaryGetValue(CFTypeRef, CFTypeRef);
extern unsigned char CFNumberGetValue(CFTypeRef, long, void *), CFBooleanGetValue(CFTypeRef), CFEqual(CFTypeRef, CFTypeRef);
extern void CFRelease(CFTypeRef);
extern CFTypeRef CGWindowListCopyWindowInfo(uint32_t, uint32_t), CGSessionCopyCurrentDictionary(void);
extern const CFTypeRef kCFRunLoopDefaultMode, kCGWindowLayer, kCGWindowOwnerPID, kCGWindowOwnerName, kCGWindowAlpha;

#define S(s) ((CFTypeRef)__builtin___CFStringMakeConstantString(s))
static id get(id o, const char *sel) { return ((id (*)(id, SEL))objc_msgSend)(o, sel_registerName(sel)); }
static long num(id o, const char *sel) { return ((long (*)(id, SEL))objc_msgSend)(o, sel_registerName(sel)); }
static bool yes(id o, const char *sel) { return ((signed char (*)(id, SEL))objc_msgSend)(o, sel_registerName(sel)); }
static bool normal(id app) { return app && num(app, "activationPolicy") == 0 && yes(app, "isFinishedLaunching"); }

static double field(CFTypeRef d, CFTypeRef key)
{
	double v = 0;
	CFTypeRef n = CFDictionaryGetValue(d, key);
	if (n)
		CFNumberGetValue(n, 13 /* kCFNumberDoubleType */, &v);
	return v;
}

// one look at the windows on the screen: is the menu bar there, and which normal app has the topmost window (else Finder).
// NSWorkspace's menuBarOwningApplication is no help: it names the first restored app although the bar isn't there.
static id top_app(bool *bar)
{
	id cls = objc_getClass("NSRunningApplication"), app = 0;
	CFTypeRef list = CGWindowListCopyWindowInfo(1 | 16 /* on screen, without the desktop */, 0);
	*bar = false;
	for (long i = 0, n = list ? CFArrayGetCount(list) : 0; i < n; i++) {
		CFTypeRef w = CFArrayGetValueAtIndex(list, i), who = CFDictionaryGetValue(w, kCGWindowOwnerName);
		double layer = field(w, kCGWindowLayer);
		if (layer == 24 /* the main menu's */ && who && CFEqual(who, S("Window Server")))
			*bar = true;
		if (app || layer != 0 || field(w, kCGWindowAlpha) == 0)
			continue;
		id a = ((id (*)(id, SEL, int))objc_msgSend)(cls, sel_registerName("runningApplicationWithProcessIdentifier:"), (int)field(w, kCGWindowOwnerPID));
		if (normal(a))
			app = a;
	}
	if (list)
		CFRelease(list);
	if (!app) {
		id f = ((id (*)(id, SEL, CFTypeRef))objc_msgSend)(cls, sel_registerName("runningApplicationsWithBundleIdentifier:"), S("com.apple.finder"));
		app = get(f, "firstObject");
	}
	return normal(app) ? app : 0;
}

static bool on_console(void)
{
	CFTypeRef d = CGSessionCopyCurrentDictionary(), v = d ? CFDictionaryGetValue(d, S("kCGSSessionOnConsoleKey")) : 0;
	bool on = v && CFBooleanGetValue(v);
	if (d)
		CFRelease(d);
	return on;
}

int main(void)
{
	struct state st = {0};
	double start = CFAbsoluteTimeGetCurrent();
	for (;;) {
		void *pool = objc_autoreleasePoolPush();
		CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.5, 0);
		bool bar;
		id ws = get(objc_getClass("NSWorkspace"), "sharedWorkspace"), app = top_app(&bar), front = get(ws, "frontmostApplication");
		id fid = front ? get(front, "bundleIdentifier") : 0;
		struct look l = {
			.t = CFAbsoluteTimeGetCurrent() - start, .bar = bar,
			.front = fid && CFEqual(fid, S("com.apple.AccessibilityUIServer")) ? FRONT_AXUI : FRONT_OTHER,
			.console = on_console(), .app = app != 0,
		};
		enum verdict v = decide(&st, l);
		if (v == ACT) {
			bool ok = ((signed char (*)(id, SEL, unsigned long))objc_msgSend)(app, sel_registerName("activateWithOptions:"), 0);
			NSLog(S("no app had the front after login, AccessibilityUIServer was there first: activated %@ (%s)"), get(app, "bundleIdentifier"), ok ? "ok" : "refused");
			CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.5, 0);      // the request is on its way before this program goes
		}
		objc_autoreleasePoolPop(pool);
		if (v != WAIT)
			return 0;
	}
}
