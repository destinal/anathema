// SPDX-License-Identifier: MIT
// gate.m: AnathemaMetal.bundle's only code. Metal loads this bundle into every process that asks for a device once
// the kernel publishes our accelerator (boot-arg anametal=1). Until rendering exists (T2) the device must stay
// invisible to the desktop's processes, so a process gets it only when it opts in: ANATHEMA_METAL=1 in its
// environment, or its name in /Library/Preferences/net.summyt.anathema.metal.plist (array "Processes"); UI processes
// never get it. Opted-in processes load the real implementation (Contents/Frameworks/libanametal.dylib: the
// translator, LLVM's bitcode reader, the Vulkan runtime); everyone else stays as light as before.
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <dlfcn.h>
#include <os/log.h>
#include <string.h>
#include <IOKit/IOKitLib.h>
#include <objc/message.h>

@interface _MTLDevice : NSObject <MTLDevice>
@end

@interface AnathemaMetalDevice : _MTLDevice
@end

static os_log_t gateLog(void)
{
	static os_log_t l;
	if (!l) l = os_log_create("net.summyt.anathema", "metal");
	return l;
}

// the desktop's own Metal users: no device for them before T2, whatever the opt-in says
static const char *const kNever[] = {"WindowServer", "loginwindow", "SecurityAgent", "Dock", "SystemUIServer",
	"ControlCenter", "NotificationCenter", "Finder", "WallpaperAgent", "coreautha", "universalaccessd",
	"UserNotificationCenter", "CoreServicesUIAgent", "Spotlight", "TextInputMenuAgent", "screencaptureui",
	"AXVisualSupportAgent", "talagentd", "chronod", "WindowManager", NULL};

static BOOL optedIn(const char **why)
{
	const char *me = getprogname();
	for (int i = 0; kNever[i]; i++)
		if (!strcmp(me, kNever[i])) {
			*why = "desktop process";
			return NO;
		}
	const char *e = getenv("ANATHEMA_METAL");
	if (e && !strcmp(e, "1")) {
		*why = "ANATHEMA_METAL=1";
		return YES;
	}
	NSDictionary *d = [NSDictionary dictionaryWithContentsOfFile:@"/Library/Preferences/net.summyt.anathema.metal.plist"];
	NSArray *procs = [d[@"Processes"] isKindOfClass:[NSArray class]] ? d[@"Processes"] : nil;
	if ([procs containsObject:@(me)]) {
		*why = "listed in net.summyt.anathema.metal.plist";
		return YES;
	}
	*why = "not opted in";
	return NO;
}

@implementation AnathemaMetalDevice

// Metal makes the device with [[cls alloc] initWithAcceleratorPort:]. The decision is taken here, in +alloc: a
// process that did not opt in gets nil (Metal then has no device, as without the plugin), one that did gets an
// instance of the implementation's class, whose initializer Metal then calls. (Returning another object from -init
// would deallocate this one, and _MTLDevice's -dealloc expects its -init to have run.)
+ (id)allocWithZone:(NSZone *)zone
{
	const char *why = "";
	if (!optedIn(&why)) {
		os_log(gateLog(), "no Metal device for %{public}s: %{public}s", getprogname(), why);
		return nil;
	}
	NSBundle *me = [NSBundle bundleForClass:[AnathemaMetalDevice class]];
	NSString *lib = [me.bundlePath stringByAppendingPathComponent:@"Contents/Frameworks/libanametal.dylib"];
	if (!dlopen(lib.fileSystemRepresentation, RTLD_NOW | RTLD_LOCAL)) {
		os_log_error(gateLog(), "libanametal: %{public}s", dlerror());
		return nil;
	}
	Class impl = NSClassFromString(@"AnaDevice");
	if (!impl)
		return nil;
	os_log(gateLog(), "Metal device for %{public}s (%{public}s)", getprogname(), why);
	return [impl allocWithZone:zone];
}
@end
