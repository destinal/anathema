// SPDX-License-Identifier: MIT
// softicons.m: libanasofticons.dylib, a Metal device on the processor for one program, iconservicesagent.
// macOS 27 draws its layered app icons with RenderBox and CoreImage. Without a Metal device RenderBox falls back to a
// reference path that works through every icon pixel by pixel, layer by layer (RB::CGContext::apply_distance_filter):
// about 9 s of processor time for one picture, 15 to 18 minutes for the first login's, and System Settings and Finder show grey
// placeholders meanwhile. Every Mac has a GPU, so Apple's own systems never run it. The same shaders on lavapipe
// (Mesa's Vulkan driver for the processor, in the Vulkan package every build ships) take a fraction of that.
//
// iconservicesagent names this library in a weak load command (m27aot --weak-dylib), so a system without the Metal
// layer starts it as before. It stands in for the methods with which RenderBox and CoreImage come to their device: the
// system's own answer first (a GPU, through gate.m), and only when there is none, the runtime on lavapipe. Nothing goes
// to a GPU here, no other program gets a device, and the kernel is not involved: a crash or a hang stays in the agent,
// which launchd starts again. (dyld's __interpose is not for programs signed as part of the system, and calls inside
// the shared cache do not go through the import tables.)
// Off: ANATHEMA_METAL=0 in its environment, or "iconservicesagent" under Never in net.summyt.anathema.metal.plist.
#import <Foundation/Foundation.h>
#import <CoreImage/CoreImage.h>
#import <Metal/Metal.h>
#include <dlfcn.h>
#include <fts.h>
#include <objc/message.h>
#include <objc/runtime.h>
#include <os/log.h>
#include <stdlib.h>
#include <string.h>
#include <sys/acl.h>
#include <sys/stat.h>
#include <unistd.h>

@interface _MTLDevice : NSObject <MTLDevice>
- (instancetype)initWithAcceleratorPort:(unsigned int)port;
@end

static os_log_t softLog(void)
{
	static os_log_t l;
	static dispatch_once_t once;
	dispatch_once(&once, ^{ l = os_log_create("net.summyt.anathema", "metal"); });
	return l;
}

static BOOL turnedOff(void)
{
	const char *e = getenv("ANATHEMA_METAL");
	if (e && !strcmp(e, "0"))
		return YES;
	NSDictionary *d = [NSDictionary dictionaryWithContentsOfFile:@"/Library/Preferences/net.summyt.anathema.metal.plist"];
	NSArray *never = [d[@"Never"] isKindOfClass:[NSArray class]] ? d[@"Never"] : nil;
	return [never containsObject:@(getprogname())];
}

// Compiling is most of the work of the first icons. The machine code llvmpipe makes is kept in kShaders, which only root
// can write: root's own agent fills "new" while iconshaders (runtime/iconshaders.m) lets it draw, and every user's agent
// reads "current" and never writes. So no account can change what another account's agent runs.
#define kShaders "/Library/Anathema/Shaders"

static BOOL onlyRootWrites(const char *path)
{
	struct stat st;
	if (lstat(path, &st) || st.st_uid != 0 || (st.st_mode & (S_IWGRP | S_IWOTH)) || !(S_ISDIR(st.st_mode) || S_ISREG(st.st_mode)))
		return NO;
	acl_t acl = acl_get_link_np(path, ACL_TYPE_EXTENDED);
	BOOL ok = YES;
	acl_entry_t e; // macOS puts "everyone may not delete it" on folders of its own; only a permission counts here
	for (int i = ACL_FIRST_ENTRY; acl && ok && !acl_get_entry(acl, i, &e); i = ACL_NEXT_ENTRY) {
		acl_tag_t tag;
		ok = !acl_get_tag_type(e, &tag) && tag == ACL_EXTENDED_DENY;
	}
	if (acl)
		acl_free(acl);
	return ok;
}

static BOOL treeOnlyRootWrites(const char *top)
{
	for (const char *const *p = (const char *const[]){"/", "/Library", "/Library/Anathema", kShaders, NULL}; *p; p++)
		if (!onlyRootWrites(*p))
			return NO;
	FTS *f = fts_open((char *const[]){(char *)top, NULL}, FTS_PHYSICAL | FTS_NOCHDIR, NULL);
	BOOL ok = f != NULL;
	for (FTSENT *e; ok && (e = fts_read(f));)
		if (e->fts_info != FTS_DP)
			ok = e->fts_info != FTS_ERR && e->fts_info != FTS_DNR && e->fts_info != FTS_NS && onlyRootWrites(e->fts_path);
	if (f)
		fts_close(f);
	return ok;
}

static void shaderCache(void)
{
	BOOL fill = geteuid() == 0 && treeOnlyRootWrites(kShaders "/new");
	if (!fill && !treeOnlyRootWrites(kShaders "/current")) {
		setenv("MESA_SHADER_CACHE_DISABLE", "true", 1);
		return;
	}
	setenv("MESA_DISK_CACHE_SINGLE_FILE", "true", 1);
	setenv("MESA_SHADER_CACHE_DIR", fill ? kShaders "/new" : kShaders "/current", 1);
	if (!fill)
		setenv("MESA_DISK_CACHE_READ_ONLY", "true", 1);
	os_log(softLog(), "compiled shaders: %{public}s", fill ? "filling " kShaders "/new" : "from " kShaders "/current");
}

static id<MTLDevice> softwareDevice(void)
{
	static id<MTLDevice> dev;
	static dispatch_once_t once;
	dispatch_once(&once, ^{
		if (turnedOff())
			return;
		Dl_info me;
		if (!dladdr((void *)&softwareDevice, &me) || !me.dli_fname)
			return;
		// libanametal.dylib lies beside this library
		NSString *lib = [[@(me.dli_fname) stringByDeletingLastPathComponent] stringByAppendingPathComponent:@"libanametal.dylib"];
		shaderCache();
		// the runtime would take a GPU first; one that gate.m has turned this process away from must stay out
		setenv("ANATHEMA_METAL_VK", "llvmpipe", 1);
		if (!dlopen(lib.fileSystemRepresentation, RTLD_NOW | RTLD_LOCAL)) {
			os_log_error(softLog(), "no software Metal device: %{public}s", dlerror());
			return;
		}
		dev = [[NSClassFromString(@"AnaDevice") alloc] initWithAcceleratorPort:0];
		os_log(softLog(), "%{public}s draws with Metal on the processor: %{public}s", getprogname(), dev ? dev.name.UTF8String : "no device");
	});
	return dev;
}

// RenderBox: its class RBDevice hands out the device it draws with, nil on a system without one
@interface NSObject (AnathemaRBDevice)
+ (id)sharedDevice:(id<MTLDevice>)device;
@end

static id (*defaultRB)(Class, SEL), (*lowPowerRB)(Class, SEL);
static id softRB(Class c)
{
	id<MTLDevice> d = softwareDevice();
	return d ? [c sharedDevice:d] : nil;
}
static id sharedDefaultDevice(Class c, SEL s) { return defaultRB(c, s) ?: softRB(c); }
static id sharedLowPowerDevice(Class c, SEL s) { return lowPowerRB(c, s) ?: softRB(c); }
static BOOL (*supportedRB)(Class, SEL);
static BOOL isSupported(Class c, SEL s) { return supportedRB(c, s) || softwareDevice() != nil; }

// CoreImage: a context made without naming a device takes the system's; without one it compiles its filters with OpenCL
// for the processor, one after the other. Every way to a context without a device ends in -initWithOptions:.
static id (*initCI)(id, SEL, NSDictionary *) NS_RETURNS_RETAINED;
static id initWithOptions(__attribute__((ns_consumed)) id self, SEL s, NSDictionary *o) NS_RETURNS_RETAINED;
static id initWithOptions(__attribute__((ns_consumed)) id self, SEL s, NSDictionary *o)
{
	static BOOL system;
	static dispatch_once_t once;
	dispatch_once(&once, ^{ system = MTLCreateSystemDefaultDevice() != nil; });
	id<MTLDevice> d = system || [o[kCIContextUseSoftwareRenderer] boolValue] ? nil : softwareDevice();
	typedef id (*WithDevice)(id, SEL, id<MTLDevice>, NSDictionary *) NS_RETURNS_RETAINED;
	// the pointers are plain calls to ARC: self goes over to whichever initializer runs
	void *me = (__bridge_retained void *)self;
	if (d)
		return ((WithDevice)objc_msgSend)((__bridge id)me, @selector(initWithMTLDevice:options:), d, o);
	return initCI((__bridge id)me, s, o);
}

static void replace(Class c, SEL sel, IMP mine, void *old)
{
	Method m = c ? class_getInstanceMethod(c, sel) : NULL;
	if (!m) {
		os_log_error(softLog(), "%{public}s of %{public}s is not there; icons are drawn without Metal", sel_getName(sel), c ? class_getName(c) : "?");
		return;
	}
	*(IMP *)old = method_setImplementation(m, mine);
}

__attribute__((constructor)) static void start(void)
{
	// the agent draws with both in any case; RenderBox may not be loaded yet, and a callback for later images is no way:
	// the ObjC runtime holds its lock there
	if (dlopen("/System/Library/PrivateFrameworks/RenderBox.framework/RenderBox", RTLD_NOW)) {
		Class rb = object_getClass(objc_getClass("RBDevice")); // class methods
		replace(rb, @selector(sharedDefaultDevice), (IMP)sharedDefaultDevice, &defaultRB);
		replace(rb, @selector(sharedLowPowerDevice), (IMP)sharedLowPowerDevice, &lowPowerRB);
		replace(rb, @selector(isSupported), (IMP)isSupported, &supportedRB);
	}
	replace([CIContext class], @selector(initWithOptions:), (IMP)initWithOptions, &initCI);
}
