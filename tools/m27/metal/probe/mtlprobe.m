// mtlprobe: the test program of the Metal stub device probe. Runs the phases whose device calls we want to see,
// each marked in the log, and can write what the Objective-C runtime says about Metal's device protocols and
// IOGPU's classes (method names and type encodings, from the runtime's metadata; no code is read).
//
//   mtlprobe [phases]          phases: comma list of all,devices,default,props,buffer,queue,source,url,pipeline,
//                              dispatch (default: all). lib=PATH names a metallib for "url".
//   mtlprobe dump [FILE]       the runtime's view of the MTL* device protocols and IOGPU's classes
//   mtlprobe dumpclass NAME... the same for named classes or protocols, to stdout
//   mtlprobe setclass NAME     sets MetalPluginClassName on the AnathemaMetalProbe service (root; "" removes it)
//   mtlprobe setplugin NAME    sets MetalPluginName the same way
//   mtlprobe setprop KEY VAL   ProbeAnswer (error|zero) and ProbeAnswerProcess the same way
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#import <IOKit/IOKitLib.h>
#import <mach-o/dyld.h>
#import <objc/runtime.h>
#define PLOG_TAG "test"
#include "plog.h"

static void imageAdded(const struct mach_header *mh, intptr_t slide)
{
	Dl_info info;
	if (dladdr(mh, &info) && info.dli_fname && (strstr(info.dli_fname, "Metal") || strstr(info.dli_fname, "GPU") ||
	                                            strstr(info.dli_fname, "Bundle") || strstr(info.dli_fname, ".bundle") ||
	                                            strstr(info.dli_fname, "MTL") || strstr(info.dli_fname, "AGX")))
		plog("image loaded: %s", info.dli_fname);
}

// ---- dump --------------------------------------------------------------------------------------------

static FILE *out;

static void dumpMethods(Protocol *p, BOOL req, BOOL inst)
{
	unsigned n = 0;
	struct objc_method_description *d = protocol_copyMethodDescriptionList(p, req, inst, &n);
	for (unsigned i = 0; i < n; i++)
		fprintf(out, "    %s %c%s  %s\n", req ? "req" : "opt", inst ? '-' : '+', sel_getName(d[i].name), d[i].types);
	free(d);
}

static void dumpProtocol(Protocol *p, NSMutableSet *seen)
{
	NSString *name = @(protocol_getName(p));
	if ([seen containsObject:name]) return;
	[seen addObject:name];
	unsigned n = 0;
	Protocol *__unsafe_unretained *adopted = protocol_copyProtocolList(p, &n);
	fprintf(out, "protocol %s", name.UTF8String);
	for (unsigned i = 0; i < n; i++) fprintf(out, "%s%s", i ? ", " : " : ", protocol_getName(adopted[i]));
	fprintf(out, "\n");
	dumpMethods(p, YES, YES);
	dumpMethods(p, YES, NO);
	dumpMethods(p, NO, YES);
	dumpMethods(p, NO, NO);
	for (unsigned i = 0; i < n; i++)
		if (strcmp(protocol_getName(adopted[i]), "NSObject")) dumpProtocol(adopted[i], seen);
	free(adopted);
}

static void dumpClass(Class c)
{
	fprintf(out, "class %s : %s  (image %s, instance size %zu)\n", class_getName(c),
	        class_getSuperclass(c) ? class_getName(class_getSuperclass(c)) : "-", class_getImageName(c) ?: "?",
	        class_getInstanceSize(c));
	unsigned n = 0;
	Protocol *__unsafe_unretained *ps = class_copyProtocolList(c, &n);
	for (unsigned i = 0; i < n; i++) fprintf(out, "    conforms %s\n", protocol_getName(ps[i]));
	free(ps);
	Ivar *iv = class_copyIvarList(c, &n);
	for (unsigned i = 0; i < n; i++)
		fprintf(out, "    ivar %s %s @%td\n", ivar_getName(iv[i]), ivar_getTypeEncoding(iv[i]) ?: "?", ivar_getOffset(iv[i]));
	free(iv);
	objc_property_t *pr = class_copyPropertyList(c, &n);
	for (unsigned i = 0; i < n; i++) fprintf(out, "    property %s %s\n", property_getName(pr[i]), property_getAttributes(pr[i]));
	free(pr);
	for (int meta = 0; meta < 2; meta++) {
		Method *m = class_copyMethodList(meta ? object_getClass((id)c) : c, &n);
		for (unsigned i = 0; i < n; i++)
			fprintf(out, "    %c%s  %s\n", meta ? '+' : '-', sel_getName(method_getName(m[i])), method_getTypeEncoding(m[i]));
		free(m);
	}
}

static int dump(const char *path)
{
	dlopen("/System/Library/PrivateFrameworks/IOGPU.framework/IOGPU", RTLD_NOW);
	out = fopen(path, "w");
	if (!out) { perror(path); return 1; }
	NSMutableSet *seen = [NSMutableSet set];
	unsigned n = 0;
	Protocol *__unsafe_unretained *all = objc_copyProtocolList(&n);
	NSMutableArray *names = [NSMutableArray array];
	for (unsigned i = 0; i < n; i++) [names addObject:@(protocol_getName(all[i]))];
	free(all);
	[names sortUsingSelector:@selector(compare:)];
	fprintf(out, "== MTL* and IOGPU* protocols loaded (names)\n");
	for (NSString *s in names)
		if ([s hasPrefix:@"MTL"] || [s hasPrefix:@"_MTL"] || [s hasPrefix:@"IOGPU"]) fprintf(out, "  %s\n", s.UTF8String);
	fprintf(out, "\n== device protocols, with what they adopt\n");
	for (NSString *s in names)
		if ([s hasPrefix:@"MTLDevice"] || [s hasPrefix:@"_MTLDevice"] || [s hasPrefix:@"MTLGPUDevice"])
			dumpProtocol(objc_getProtocol(s.UTF8String), seen);
	fprintf(out, "\n== IOGPUMetalDevice and its superclasses\n");
	for (Class c = objc_getClass("IOGPUMetalDevice"); c; c = class_getSuperclass(c)) dumpClass(c);
	fprintf(out, "\n== protocols the device chain conforms to\n");
	for (Class c = objc_getClass("IOGPUMetalDevice"); c; c = class_getSuperclass(c)) {
		Protocol *__unsafe_unretained *ps = class_copyProtocolList(c, &n);
		for (unsigned i = 0; i < n; i++) dumpProtocol(ps[i], seen);
		free(ps);
	}
	fprintf(out, "\n== classes of IOGPU.framework (name : superclass)\n");
	Class dev = objc_getClass("IOGPUMetalDevice");
	const char *img = dev ? class_getImageName(dev) : NULL;
	if (img) {
		const char **cn = objc_copyClassNamesForImage(img, &n);
		NSMutableArray *cs = [NSMutableArray array];
		for (unsigned i = 0; i < n; i++) [cs addObject:@(cn[i])];
		free(cn);
		[cs sortUsingSelector:@selector(compare:)];
		for (NSString *s in cs) {
			Class c = objc_getClass(s.UTF8String);
			unsigned mi = 0;
			free(class_copyMethodList(c, &mi));
			fprintf(out, "  %s : %s  (%u methods)\n", s.UTF8String, class_getSuperclass(c) ? class_getName(class_getSuperclass(c)) : "-", mi);
		}
	}
	fprintf(out, "\n== Metal.framework classes with Device in the name (name : superclass)\n");
	const char *mimg = class_getImageName(objc_getClass("MTLCompileOptions"));
	if (mimg) {
		const char **cn = objc_copyClassNamesForImage(mimg, &n);
		for (unsigned i = 0; i < n; i++)
			if (strstr(cn[i], "Device")) {
				Class c = objc_getClass(cn[i]);
				fprintf(out, "  %s : %s\n", cn[i], class_getSuperclass(c) ? class_getName(class_getSuperclass(c)) : "-");
			}
		free(cn);
	}
	fprintf(out, "\n== base classes of the other IOGPU objects (method lists)\n");
	static const char *const more[] = {"_MTLDevice", "IOGPUMetalCommandQueue", "IOGPUMetalCommandBuffer", "IOGPUMetalBuffer",
		"IOGPUMetalResource", "IOGPUMetalComputeCommandEncoder", "IOGPUMetalCommandEncoder", "_MTLCommandQueue",
		"_MTLCommandBuffer", "_MTLLibrary", "_MTLComputePipelineState"};
	for (size_t i = 0; i < sizeof more / sizeof *more; i++)
		if (objc_getClass(more[i])) dumpClass(objc_getClass(more[i]));
	fclose(out);
	printf("wrote %s\n", path);
	return 0;
}

// ---- the registry switch -------------------------------------------------------------------------------

static int setProbe(const char *key, const char *value)
{
	io_service_t s = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching("AnathemaMetalProbe"));
	if (!s) { fprintf(stderr, "no AnathemaMetalProbe service (boot with anaprobe=N)\n"); return 1; }
	NSDictionary *d = @{@(key) : @(value)};
	kern_return_t r = IORegistryEntrySetCFProperties(s, (__bridge CFTypeRef)d);
	printf("%s = '%s': 0x%x\n", key, value, r);
	IOObjectRelease(s);
	return r != 0;
}

// ---- phases --------------------------------------------------------------------------------------------

static NSString *const kSource = @"#include <metal_stdlib>\nusing namespace metal;\n"
	"kernel void add(device const float *a [[buffer(0)]], device const float *b [[buffer(1)]],\n"
	"                device float *c [[buffer(2)]], uint i [[thread_position_in_grid]]) { c[i] = a[i] + b[i]; }\n";

static BOOL want(NSSet *phases, NSString *p) { return [phases containsObject:@"all"] || [phases containsObject:p]; }

static void phase(const char *name)
{
	plog("======== phase %s", name);
	printf("== %s\n", name);
	fflush(stdout);
}

static void err(const char *what, NSError *e)
{
	plog("%s: error %s", what, e ? e.description.UTF8String : "(none)");
	printf("  %s: %s\n", what, e ? e.description.UTF8String : "nil, no error");
}

static void run(NSSet *phases, NSString *lib)
{
	id<MTLDevice> dev = nil;
	if (want(phases, @"devices")) {
		phase("MTLCopyAllDevices");
		@try {
			NSArray *all = MTLCopyAllDevices();
			printf("  %lu devices\n", (unsigned long)all.count);
			for (id<MTLDevice> d in all) printf("  %s (registry 0x%llx, %s)\n", d.name.UTF8String, d.registryID, class_getName(object_getClass(d)));
			plog("MTLCopyAllDevices -> %lu", (unsigned long)all.count);
			[all release];
		} @catch (NSException *e) { plog("exception %s", e.description.UTF8String); }
	}
	if (want(phases, @"default") || want(phases, @"props") || want(phases, @"buffer") || want(phases, @"queue") ||
	    want(phases, @"source") || want(phases, @"url")) {
		phase("MTLCreateSystemDefaultDevice");
		@try { dev = MTLCreateSystemDefaultDevice(); } @catch (NSException *e) { plog("exception %s", e.description.UTF8String); }
		printf("  device %p %s\n", dev, dev ? class_getName(object_getClass(dev)) : "-");
		plog("MTLCreateSystemDefaultDevice -> %p %s", dev, dev ? class_getName(object_getClass(dev)) : "-");
	}
	if (!dev) { printf("no device: the later phases need one\n"); return; }
	if (want(phases, @"props")) {
		phase("properties");
		@try {
			printf("  name %s registryID 0x%llx\n", dev.name.UTF8String, dev.registryID);
			printf("  unified %d maxBuffer %lu workingSet %llu lowPower %d headless %d removable %d\n", dev.hasUnifiedMemory,
			       (unsigned long)dev.maxBufferLength, dev.recommendedMaxWorkingSetSize, dev.isLowPower, dev.isHeadless, dev.isRemovable);
			MTLSize t = dev.maxThreadsPerThreadgroup;
			printf("  maxThreadsPerThreadgroup %lu %lu %lu, Mac2 %d Metal3 %d Apple7 %d\n", (unsigned long)t.width,
			       (unsigned long)t.height, (unsigned long)t.depth, [dev supportsFamily:MTLGPUFamilyMac2],
			       [dev supportsFamily:MTLGPUFamilyMetal3], [dev supportsFamily:MTLGPUFamilyApple7]);
			printf("  architecture %s\n", dev.architecture.name.UTF8String ?: "(nil)");
		} @catch (NSException *e) { plog("exception %s", e.description.UTF8String); }
	}
	id<MTLBuffer> buf = nil;
	if (want(phases, @"buffer")) {
		phase("newBufferWithLength");
		@try {
			buf = [dev newBufferWithLength:4096 options:MTLResourceStorageModeShared];
			printf("  buffer %p %s contents %p length %lu\n", buf, buf ? class_getName(object_getClass(buf)) : "-",
			       buf ? buf.contents : NULL, buf ? (unsigned long)buf.length : 0);
			if (buf.contents) memset(buf.contents, 0x5a, 16);
		} @catch (NSException *e) { plog("exception %s", e.description.UTF8String); }
	}
	id<MTLCommandQueue> q = nil;
	if (want(phases, @"queue")) {
		phase("newCommandQueue");
		@try {
			q = [dev newCommandQueue];
			printf("  queue %p %s\n", q, q ? class_getName(object_getClass(q)) : "-");
		} @catch (NSException *e) { plog("exception %s", e.description.UTF8String); }
	}
	id<MTLLibrary> library = nil;
	if (want(phases, @"source")) {
		phase("newLibraryWithSource");
		@try {
			NSError *e = nil;
			library = [dev newLibraryWithSource:kSource options:[[MTLCompileOptions new] autorelease] error:&e];
			printf("  library %p %s\n", library, library ? class_getName(object_getClass(library)) : "-");
			if (!library) err("newLibraryWithSource", e);
		} @catch (NSException *e) { plog("exception %s", e.description.UTF8String); }
	}
	if (want(phases, @"url") && lib) {
		phase("newLibraryWithURL");
		@try {
			NSError *e = nil;
			id<MTLLibrary> l = [dev newLibraryWithURL:[NSURL fileURLWithPath:lib] error:&e];
			printf("  library %p %s, %lu functions\n", l, l ? class_getName(object_getClass(l)) : "-", l ? (unsigned long)l.functionNames.count : 0);
			if (!l) err("newLibraryWithURL", e);
			if (!library) library = l;
		} @catch (NSException *e) { plog("exception %s", e.description.UTF8String); }
	}
	id<MTLComputePipelineState> pso = nil;
	if (want(phases, @"pipeline") && library) {
		phase("newComputePipelineState");
		@try {
			NSString *fn = [library.functionNames containsObject:@"add"] ? @"add" : library.functionNames.firstObject;
			id<MTLFunction> f = fn ? [library newFunctionWithName:fn] : nil;
			printf("  function %s %p %s\n", fn.UTF8String ?: "(none)", f, f ? class_getName(object_getClass(f)) : "-");
			NSError *e = nil;
			pso = f ? [dev newComputePipelineStateWithFunction:f error:&e] : nil;
			printf("  pipeline %p %s\n", pso, pso ? class_getName(object_getClass(pso)) : "-");
			if (!pso) err("newComputePipelineState", e);
		} @catch (NSException *e) { plog("exception %s", e.description.UTF8String); }
	}
	if (want(phases, @"dispatch") && q && pso && buf) {
		phase("dispatch");
		@try {
			id<MTLCommandBuffer> cb = [q commandBuffer];
			id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
			[enc setComputePipelineState:pso];
			[enc setBuffer:buf offset:0 atIndex:0];
			[enc setBuffer:buf offset:0 atIndex:1];
			[enc setBuffer:buf offset:0 atIndex:2];
			[enc dispatchThreads:MTLSizeMake(16, 1, 1) threadsPerThreadgroup:MTLSizeMake(16, 1, 1)];
			[enc endEncoding];
			[cb commit];
			[cb waitUntilCompleted];
			printf("  status %ld error %s\n", (long)cb.status, cb.error.description.UTF8String ?: "-");
		} @catch (NSException *e) { plog("exception %s", e.description.UTF8String); }
	}
	phase("end");
}

int main(int argc, char **argv)
{
	@autoreleasepool {
		if (argc > 1 && !strcmp(argv[1], "dump"))
			return dump(argc > 2 ? argv[2] : "/var/tmp/metalprobe/runtime-dump.txt");
		if (argc > 2 && !strcmp(argv[1], "dumpclass")) {
			dlopen("/System/Library/PrivateFrameworks/IOGPU.framework/IOGPU", RTLD_NOW);
			out = stdout;
			for (int i = 2; i < argc; i++) {
				if (objc_getClass(argv[i])) dumpClass(objc_getClass(argv[i]));
				else if (objc_getProtocol(argv[i])) dumpProtocol(objc_getProtocol(argv[i]), [NSMutableSet set]);
				else printf("%s: no such class or protocol\n", argv[i]);
			}
			return 0;
		}
		if (argc > 2 && !strcmp(argv[1], "setclass"))
			return setProbe("MetalPluginClassName", argv[2]);
		if (argc > 3 && !strcmp(argv[1], "setprop"))
			return setProbe(argv[2], argv[3]);
		if (argc > 2 && !strcmp(argv[1], "setplugin"))
			return setProbe("MetalPluginName", argv[2]);
		NSString *lib = nil;
		NSMutableSet *phases = [NSMutableSet set];
		for (int i = 1; i < argc; i++) {
			if (!strncmp(argv[i], "lib=", 4)) lib = @(argv[i] + 4);
			else [phases addObjectsFromArray:[@(argv[i]) componentsSeparatedByString:@","]];
		}
		if (!phases.count) [phases addObject:@"all"];
		plog("mtlprobe start, phases %s", [[phases.allObjects componentsJoinedByString:@","] UTF8String]);
		_dyld_register_func_for_add_image(imageAdded);
		run(phases, lib);
	}
	return 0;
}
