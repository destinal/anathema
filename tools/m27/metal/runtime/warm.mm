// SPDX-License-Identifier: MIT
// warm.mm: WindowServer's pipelines, made before anybody waits for them. The first login after an install or a new driver found
// none compiled: 30 to 36 were compiled on WindowServer's main thread, 1.2 to 3.5 s in all, the worst (the glass) up to 1.9 s,
// while the desktop stood still (rtx 3050 ti in a vm). warmlist.h says what WindowServer makes in a login: the names of two
// functions of its own libraries and the state of the descriptor. A thread in the background makes them all while the login screen
// is up; what counts is that the driver's compiler ran, its result is then in the pipeline cache and on disk (vk.mm).
// Two first logins each, rtx 3050 ti: 2.9 and 3.7 s on the main thread without, 0.7 and 0.5 with, the longest 1.1 and 1.8 s
// without, 0.09 and 0.06 with.
// Making the list: plist PipelineRecipes = true, a login, then /private/var/tmp/anametal-recipes.txt, sorted, each line once.
#import "encoders.h"
#import "texture.h"
#include <fcntl.h>
#include <map>
#include <mutex>
#include <objc/runtime.h>
#include <pthread.h>
#include <set>
#include <sstream>
#include <thread>
#include "warmlist.h"

static NSArray<NSString *> *libraries()
{
	return @[ @"/System/Library/Frameworks/QuartzCore.framework/Resources/default.metallib",
	          @"/System/Library/PrivateFrameworks/SkyLight.framework/Resources/SkyLightShaders.air64.metallib",
	          @"/System/Library/Frameworks/CoreDisplay.framework/Resources/default.metallib" ];
}

static bool recording() // plist PipelineRecipes = true: WindowServer; a string: the program with that name (tests/warmtest.m)
{
	static const bool on = [] {
		id v = [NSDictionary dictionaryWithContentsOfFile:@"/Library/Preferences/net.summyt.anathema.metal.plist"][@"PipelineRecipes"];
		if ([v isKindOfClass:[NSString class]]) return !strcmp(getprogname(), [v UTF8String]);
		return [v isKindOfClass:[NSNumber class]] && [v boolValue] && !strcmp(getprogname(), "WindowServer");
	}();
	return on;
}

// CoreAnimation makes most of its shaders from a few functions with up to 70 constants and gives each a name of its own
// (TimgXc_Isrc), under which the library has nothing. In the list such a function is NAME[constants], see noteFunction. The values can
// be set but not read, so while a list is made they are noted as they are set, and kept with the function made from them.
static char kConstants, kMadeFrom;

static size_t constantSize(NSUInteger type)
{
	const struct { NSUInteger first; size_t size; } kinds[] = { { MTLDataTypeFloat, 4 }, { MTLDataTypeHalf, 2 }, { MTLDataTypeInt, 4 }, { MTLDataTypeUInt, 4 }, { MTLDataTypeShort, 2 },
		{ MTLDataTypeUShort, 2 }, { MTLDataTypeChar, 1 }, { MTLDataTypeUChar, 1 }, { MTLDataTypeBool, 1 } };
	for (const auto &k : kinds)
		if (type >= k.first && type < k.first + 4) return k.size * (type - k.first == 2 ? 4 : type - k.first + 1); // three take the room of four
	return 0;
}

static void noteConstant(id values, NSString *key, const void *p, NSUInteger type)
{
	const size_t n = constantSize(type);
	NSMutableDictionary *d = objc_getAssociatedObject(values, &kConstants);
	if (!d) objc_setAssociatedObject(values, &kConstants, d = [NSMutableDictionary dictionary], OBJC_ASSOCIATION_RETAIN);
	NSMutableString *v = [NSMutableString stringWithFormat:@"%lu:", (unsigned long)type];
	for (size_t i = 0; i < n; i++) [v appendFormat:@"%02x", ((const uint8_t *)p)[i]];
	@synchronized (d) { d[key] = v; }
}

// "NAME[*,constant:type:bytes,...]", by name; * = all others the function has are zero. Without * the others are not set at all.
static void noteFunction(id<MTLLibrary> l, id<MTLFunction> f, NSString *base, MTLFunctionConstantValues *values)
{
	NSDictionary *d = f && values ? objc_getAssociatedObject(values, &kConstants) : nil;
	if (!d) return;
	NSDictionary<NSString *, MTLFunctionConstant *> *all = [l newFunctionWithName:base].functionConstantsDictionary;
	NSMutableArray *set = [NSMutableArray array], *notZero = [NSMutableArray arrayWithObject:@"*"];
	bool whole = true;
	@synchronized (d) {
		for (NSString *k in [all.allKeys sortedArrayUsingSelector:@selector(compare:)]) {
			NSString *v = d[k] ?: d[@(all[k].index).stringValue];
			if (!v) {
				whole = false;
				continue;
			}
			NSString *one = [NSString stringWithFormat:@"%@:%@", k, v];
			[set addObject:one];
			if ([[v componentsSeparatedByString:@":"][1] stringByTrimmingCharactersInSet:[NSCharacterSet characterSetWithCharactersInString:@"0"]].length) [notZero addObject:one];
		}
	}
	objc_setAssociatedObject(f, &kMadeFrom, [NSString stringWithFormat:@"%@[%@]", base, [whole ? notZero : set componentsJoinedByString:@","]], OBJC_ASSOCIATION_RETAIN);
}

template <typename F> static void hook(Class c, SEL s, F block(IMP)) // block(old) gives the new method
{
	Method m = class_getInstanceMethod(c, s);
	if (!m) return;
	IMP now = imp_implementationWithBlock(block(method_getImplementation(m)));
	if (!class_addMethod(c, s, now, method_getTypeEncoding(m))) method_setImplementation(m, now);
}

@interface NSObject (AnaLibraryPrivate)
- (id)newFunctionWithName:(NSString *)n constantValues:(id)k functionCache:(id)c specializedName:(NSString *)s error:(NSError **)e;
- (void)newFunctionWithName:(NSString *)n constantValues:(id)k functionCache:(id)c specializedName:(NSString *)s completionHandler:(id)h;
- (id)newSpecializedFunctionWithDescriptorInternal:(id)d destinationArchive:(id)a functionCache:(id)c error:(NSError **)e;
- (void)newFunctionWithDescriptor:(id)d destinationArchive:(id)a functionCache:(id)c completionHandler:(id)h;
@end

static void noteConstants(AnaDevice *dev)
{
	typedef id (*Kept1)(id, SEL, NSZone *) NS_RETURNS_RETAINED;
	typedef id (*Kept2)(id, SEL, NSString *, MTLFunctionConstantValues *, NSError **) NS_RETURNS_RETAINED;
	typedef id (*Kept3)(id, SEL, MTLFunctionDescriptor *, NSError **) NS_RETURNS_RETAINED;
	const Class v = object_getClass([MTLFunctionConstantValues new]); // a private subclass
	typedef void (^One)(id, const void *, NSUInteger, NSUInteger);
	hook<One>(v, @selector(setConstantValue:type:atIndex:), [](IMP old) -> One { return ^(id o, const void *p, NSUInteger type, NSUInteger i) {
		noteConstant(o, @(i).stringValue, p, type);
		((void (*)(id, SEL, const void *, NSUInteger, NSUInteger))old)(o, @selector(setConstantValue:type:atIndex:), p, type, i);
	}; });
	typedef void (^Many)(id, const void *, NSUInteger, NSRange);
	hook<Many>(v, @selector(setConstantValues:type:withRange:), [](IMP old) -> Many { return ^(id o, const void *p, NSUInteger type, NSRange r) {
		for (NSUInteger i = 0; i < r.length; i++) noteConstant(o, @(r.location + i).stringValue, (const uint8_t *)p + i * constantSize(type), type);
		((void (*)(id, SEL, const void *, NSUInteger, NSRange))old)(o, @selector(setConstantValues:type:withRange:), p, type, r);
	}; });
	typedef void (^Named)(id, const void *, NSUInteger, NSString *);
	hook<Named>(v, @selector(setConstantValue:type:withName:), [](IMP old) -> Named { return ^(id o, const void *p, NSUInteger type, NSString *n) {
		noteConstant(o, n, p, type);
		((void (*)(id, SEL, const void *, NSUInteger, NSString *))old)(o, @selector(setConstantValue:type:withName:), p, type, n);
	}; });
	typedef void (^Reset)(id);
	hook<Reset>(v, @selector(reset), [](IMP old) -> Reset { return ^(id o) {
		objc_setAssociatedObject(o, &kConstants, nil, OBJC_ASSOCIATION_RETAIN);
		((void (*)(id, SEL))old)(o, @selector(reset));
	}; });
	typedef id (^Copy)(id, NSZone *) NS_RETURNS_RETAINED;
	hook<Copy>(v, @selector(copyWithZone:), [](IMP old) -> Copy { return ^id(id o, NSZone *z) NS_RETURNS_RETAINED {
		id n = ((Kept1)old)(o, @selector(copyWithZone:), z);
		if (NSDictionary *d = n == o ? nil : objc_getAssociatedObject(o, &kConstants)) objc_setAssociatedObject(n, &kConstants, [d mutableCopy], OBJC_ASSOCIATION_RETAIN);
		return n;
	}; });
	id<MTLLibrary> l = [dev newLibraryWithURL:[NSURL fileURLWithPath:libraries()[0]] error:nil];
	if (!l) return;
	const Class c = object_getClass(l);
	// every way to a function with constants. A name and values, or a descriptor, which has both
	typedef id (^ByName)(id, NSString *, MTLFunctionConstantValues *, NSError **) NS_RETURNS_RETAINED;
	hook<ByName>(c, @selector(newFunctionWithName:constantValues:error:), [](IMP old) -> ByName { return ^id(id o, NSString *n, MTLFunctionConstantValues *k, NSError **e) NS_RETURNS_RETAINED {
		id f = ((Kept2)old)(o, @selector(newFunctionWithName:constantValues:error:), n, k, e);
		noteFunction(o, f, n, k);
		return f;
	}; });
	typedef id (^ByNameCached)(id, NSString *, MTLFunctionConstantValues *, id, NSString *, NSError **) NS_RETURNS_RETAINED;
	typedef id (*ByNameCachedF)(id, SEL, NSString *, MTLFunctionConstantValues *, id, NSString *, NSError **) NS_RETURNS_RETAINED;
	hook<ByNameCached>(c, @selector(newFunctionWithName:constantValues:functionCache:specializedName:error:), [](IMP old) -> ByNameCached { return ^id(id o, NSString *n, MTLFunctionConstantValues *k, id cache, NSString *as, NSError **e) NS_RETURNS_RETAINED {
		id f = ((ByNameCachedF)old)(o, @selector(newFunctionWithName:constantValues:functionCache:specializedName:error:), n, k, cache, as, e);
		noteFunction(o, f, n, k);
		return f;
	}; });
	typedef id (^ByDescriptor)(id, MTLFunctionDescriptor *, NSError **) NS_RETURNS_RETAINED;
	hook<ByDescriptor>(c, @selector(newFunctionWithDescriptor:error:), [](IMP old) -> ByDescriptor { return ^id(id o, MTLFunctionDescriptor *d, NSError **e) NS_RETURNS_RETAINED {
		id f = ((Kept3)old)(o, @selector(newFunctionWithDescriptor:error:), d, e);
		noteFunction(o, f, d.name, d.constantValues);
		return f;
	}; });
	typedef id (^ByDescriptorCached)(id, MTLFunctionDescriptor *, id, id, NSError **) NS_RETURNS_RETAINED;
	typedef id (*ByDescriptorCachedF)(id, SEL, MTLFunctionDescriptor *, id, id, NSError **) NS_RETURNS_RETAINED;
	hook<ByDescriptorCached>(c, @selector(newSpecializedFunctionWithDescriptorInternal:destinationArchive:functionCache:error:), [](IMP old) -> ByDescriptorCached { return ^id(id o, MTLFunctionDescriptor *d, id archive, id cache, NSError **e) NS_RETURNS_RETAINED {
		id f = ((ByDescriptorCachedF)old)(o, @selector(newSpecializedFunctionWithDescriptorInternal:destinationArchive:functionCache:error:), d, archive, cache, e);
		noteFunction(o, f, d.name, d.constantValues);
		return f;
	}; });
	typedef void (^Done)(id<MTLFunction>, NSError *);
	typedef void (^ByNameLater)(id, NSString *, MTLFunctionConstantValues *, Done);
	hook<ByNameLater>(c, @selector(newFunctionWithName:constantValues:completionHandler:), [](IMP old) -> ByNameLater { return ^(id o, NSString *n, MTLFunctionConstantValues *k, Done done) {
		MTLFunctionConstantValues *mine = [k copy];
		((void (*)(id, SEL, NSString *, MTLFunctionConstantValues *, Done))old)(o, @selector(newFunctionWithName:constantValues:completionHandler:), n, k, ^(id<MTLFunction> f, NSError *e) { noteFunction(o, f, n, mine); done(f, e); });
	}; });
	typedef void (^ByNameCachedLater)(id, NSString *, MTLFunctionConstantValues *, id, NSString *, Done);
	hook<ByNameCachedLater>(c, @selector(newFunctionWithName:constantValues:functionCache:specializedName:completionHandler:), [](IMP old) -> ByNameCachedLater { return ^(id o, NSString *n, MTLFunctionConstantValues *k, id cache, NSString *as, Done done) {
		MTLFunctionConstantValues *mine = [k copy];
		((void (*)(id, SEL, NSString *, MTLFunctionConstantValues *, id, NSString *, Done))old)(o, @selector(newFunctionWithName:constantValues:functionCache:specializedName:completionHandler:), n, k, cache, as, ^(id<MTLFunction> f, NSError *e) { noteFunction(o, f, n, mine); done(f, e); });
	}; });
	typedef void (^ByDescriptorLater)(id, MTLFunctionDescriptor *, id, id, Done);
	hook<ByDescriptorLater>(c, @selector(newFunctionWithDescriptor:destinationArchive:functionCache:completionHandler:), [](IMP old) -> ByDescriptorLater { return ^(id o, MTLFunctionDescriptor *d, id archive, id cache, Done done) {
		MTLFunctionDescriptor *mine = [d copy];
		((void (*)(id, SEL, MTLFunctionDescriptor *, id, id, Done))old)(o, @selector(newFunctionWithDescriptor:destinationArchive:functionCache:completionHandler:), d, archive, cache, ^(id<MTLFunction> f, NSError *e) { noteFunction(o, f, mine.name, mine.constantValues); done(f, e); });
	}; });
	typedef void (^ByDescriptorPublic)(id, MTLFunctionDescriptor *, Done);
	hook<ByDescriptorPublic>(c, @selector(newFunctionWithDescriptor:completionHandler:), [](IMP old) -> ByDescriptorPublic { return ^(id o, MTLFunctionDescriptor *d, Done done) {
		MTLFunctionDescriptor *mine = [d copy];
		((void (*)(id, SEL, MTLFunctionDescriptor *, Done))old)(o, @selector(newFunctionWithDescriptor:completionHandler:), d, ^(id<MTLFunction> f, NSError *e) { noteFunction(o, f, mine.name, mine.constantValues); done(f, e); });
	}; });
}

static const char *nameOf(id<MTLFunction> f)
{
	NSString *made = objc_getAssociatedObject(f, &kMadeFrom);
	return (made ?: f.name).UTF8String;
}

// NAME or NAME[constants] as noteFunction writes them
static id<MTLFunction> functionOf(id<MTLLibrary> l, const std::string &s)
{
	const size_t b = s.find('[');
	if (b == std::string::npos) return [l newFunctionWithName:@(s.c_str())];
	if (s.back() != ']') return nil;
	NSString *base = @(s.substr(0, b).c_str());
	id<MTLFunction> plain = [l newFunctionWithName:base];
	if (!plain) return nil;
	MTLFunctionConstantValues *v = [MTLFunctionConstantValues new];
	std::istringstream in(s.substr(b + 1, s.size() - b - 2));
	for (std::string one; std::getline(in, one, ',');) {
		uint8_t bytes[16] = {};
		if (one == "*") { // comes first
			for (MTLFunctionConstant *c in plain.functionConstantsDictionary.allValues) [v setConstantValue:bytes type:c.type withName:c.name];
			continue;
		}
		const size_t c1 = one.find(':'), c2 = c1 == std::string::npos ? c1 : one.find(':', c1 + 1);
		if (c2 == std::string::npos) return nil;
		const std::string hex = one.substr(c2 + 1);
		const NSUInteger type = strtoul(one.c_str() + c1 + 1, nullptr, 10);
		if (!constantSize(type) || hex.size() != 2 * constantSize(type)) return nil;
		for (size_t i = 0; i < hex.size() / 2; i++) bytes[i] = (uint8_t)strtoul(hex.substr(2 * i, 2).c_str(), nullptr, 16);
		[v setConstantValue:bytes type:(MTLDataType)type withName:@(one.substr(0, c1).c_str())];
	}
	return [l newFunctionWithName:base constantValues:v error:nil];
}

// V F samples topology rasterized alphaToCoverage alphaToOne depth stencil [c i format blend op opA src dst srcA dstA mask].. [a i format offset buffer].. [l i stride step rate]..
static std::string recipe(MTLRenderPipelineDescriptor *d)
{
	std::ostringstream o;
	o << nameOf(d.vertexFunction) << ' ' << (d.fragmentFunction ? nameOf(d.fragmentFunction) : "-") << ' ' << d.rasterSampleCount << ' '
	  << d.inputPrimitiveTopology << ' ' << (int)d.rasterizationEnabled << ' ' << (int)d.alphaToCoverageEnabled << ' ' << (int)d.alphaToOneEnabled << ' '
	  << d.depthAttachmentPixelFormat << ' ' << d.stencilAttachmentPixelFormat;
	for (NSUInteger i = 0; i < 8; i++) {
		MTLRenderPipelineColorAttachmentDescriptor *c = d.colorAttachments[i];
		if (c.pixelFormat == MTLPixelFormatInvalid) continue;
		o << " c " << i << ' ' << c.pixelFormat << ' ' << (int)c.blendingEnabled << ' ' << c.rgbBlendOperation << ' ' << c.alphaBlendOperation << ' '
		  << c.sourceRGBBlendFactor << ' ' << c.destinationRGBBlendFactor << ' ' << c.sourceAlphaBlendFactor << ' ' << c.destinationAlphaBlendFactor << ' '
		  << c.writeMask;
	}
	if (MTLVertexDescriptor *v = d.vertexDescriptor)
		for (NSUInteger i = 0; i < 31; i++) {
			MTLVertexAttributeDescriptor *a = v.attributes[i];
			MTLVertexBufferLayoutDescriptor *l = v.layouts[i];
			if (a.format != MTLVertexFormatInvalid) o << " a " << i << ' ' << a.format << ' ' << a.offset << ' ' << a.bufferIndex;
			if (l.stride) o << " l " << i << ' ' << l.stride << ' ' << l.stepFunction << ' ' << l.stepRate;
		}
	return o.str();
}

void anaNoteRecipe(MTLRenderPipelineDescriptor *d)
{
	// functions with linked ones say more than their name: not in the list
	if (!recording() || d.vertexLinkedFunctions.functions.count || d.fragmentLinkedFunctions.functions.count || d.vertexLinkedFunctions.privateFunctions.count ||
	    d.fragmentLinkedFunctions.privateFunctions.count)
		return;
	static std::mutex lock;
	static std::set<std::string> seen;
	const std::string line = recipe(d) + "\n";
	std::lock_guard<std::mutex> l(lock);
	if (!seen.insert(line).second) return;
	static const int fd = open("/private/var/tmp/anametal-recipes.txt", O_WRONLY | O_CREAT | O_APPEND | O_NOFOLLOW | O_CLOEXEC, 0600); // a log line is too short for one
	if (fd < 0 || write(fd, line.data(), line.size()) != (ssize_t)line.size()) anaLog("a pipeline could not be noted: %s", strerror(errno));
}

static MTLRenderPipelineDescriptor *descriptorOf(const char *line, id<MTLFunction> (^find)(const std::string &))
{
	std::istringstream in(line);
	std::string v, f, kind;
	NSUInteger samples, topology, raster, a2c, a2o, depth, stencil;
	if (!(in >> v >> f >> samples >> topology >> raster >> a2c >> a2o >> depth >> stencil)) return nil;
	MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
	d.vertexFunction = find(v);
	if (f != "-") d.fragmentFunction = find(f);
	if (!d.vertexFunction || (f != "-" && !d.fragmentFunction)) return nil;
	d.rasterSampleCount = samples;
	d.inputPrimitiveTopology = (MTLPrimitiveTopologyClass)topology;
	d.rasterizationEnabled = raster != 0;
	d.alphaToCoverageEnabled = a2c != 0;
	d.alphaToOneEnabled = a2o != 0;
	d.depthAttachmentPixelFormat = (MTLPixelFormat)depth;
	d.stencilAttachmentPixelFormat = (MTLPixelFormat)stencil;
	MTLVertexDescriptor *vd = nil;
	while (in >> kind) {
		NSUInteger i, x[9] = {};
		const int n = kind == "c" ? 9 : kind == "a" || kind == "l" ? 3 : -1;
		if (n < 0 || !(in >> i) || i >= (kind == "c" ? 8u : 31u)) return nil;
		for (int k = 0; k < n; k++)
			if (!(in >> x[k])) return nil;
		if (kind == "c") {
			MTLRenderPipelineColorAttachmentDescriptor *c = d.colorAttachments[i];
			c.pixelFormat = (MTLPixelFormat)x[0];
			c.blendingEnabled = x[1] != 0;
			c.rgbBlendOperation = (MTLBlendOperation)x[2];
			c.alphaBlendOperation = (MTLBlendOperation)x[3];
			c.sourceRGBBlendFactor = (MTLBlendFactor)x[4];
			c.destinationRGBBlendFactor = (MTLBlendFactor)x[5];
			c.sourceAlphaBlendFactor = (MTLBlendFactor)x[6];
			c.destinationAlphaBlendFactor = (MTLBlendFactor)x[7];
			c.writeMask = (MTLColorWriteMask)x[8];
			continue;
		}
		if (!vd) vd = [MTLVertexDescriptor vertexDescriptor];
		if (kind == "a") {
			vd.attributes[i].format = (MTLVertexFormat)x[0];
			vd.attributes[i].offset = x[1];
			vd.attributes[i].bufferIndex = x[2];
		} else {
			vd.layouts[i].stride = x[0];
			vd.layouts[i].stepFunction = (MTLVertexStepFunction)x[1];
			vd.layouts[i].stepRate = x[2];
		}
	}
	d.vertexDescriptor = vd;
	return d;
}

uint64_t anaWarmListId() // changes with the list
{
	uint64_t h = 14695981039346656037ull;
	for (const char *l : kWarmList)
		for (; *l; l++) h = (h ^ (uint8_t)*l) * 1099511628211ull;
	return h;
}

void anaWarmPipelines(AnaDevice *dev)
{
	static std::once_flag once;
	std::call_once(once, [dev] {
		if (recording()) return noteConstants(dev); // nothing is made ahead while the list is made
		if (strcmp(getprogname(), "WindowServer") || dev.vk->props.deviceType == VK_PHYSICAL_DEVICE_TYPE_CPU || dev.vk->warmed == anaWarmListId()) return;
		NSDictionary *pl = [NSDictionary dictionaryWithContentsOfFile:@"/Library/Preferences/net.summyt.anathema.metal.plist"];
		if ([pl[@"WarmPipelines"] isKindOfClass:[NSNumber class]] && ![pl[@"WarmPipelines"] boolValue]) return;
		std::thread([dev] {
			pthread_setname_np("anametal warm");
			pthread_set_qos_class_self_np(QOS_CLASS_UTILITY, 0); // the screen comes first
			const uint64_t t0 = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
			NSMutableArray<id<MTLLibrary>> *libs = [NSMutableArray array];
			for (NSString *p in libraries())
				if (id<MTLLibrary> l = [dev newLibraryWithURL:[NSURL fileURLWithPath:p] error:nil]) [libs addObject:l];
			std::map<std::string, id<MTLFunction>> have;
			auto *known = &have;
			auto find = ^id<MTLFunction>(const std::string &name) {
				auto it = known->find(name);
				if (it != known->end()) return it->second;
				id<MTLFunction> f = nil;
				for (id<MTLLibrary> l in libs)
					if ((f = functionOf(l, name))) break;
				return (*known)[name] = f;
			};
			int made = 0, unknown = 0;
			dev.vk->compileHere(true);
			for (const char *line : kWarmList) @autoreleasepool {
				MTLRenderPipelineDescriptor *d = descriptorOf(line, find);
				if (d && [dev newRenderPipelineStateWithDescriptor:d error:nil]) made++;
				else if (unknown++ < 8) anaLog("not made ahead: %s", line);
			}
			dev.vk->compileHere(false);
			dev.vk->warmed = anaWarmListId();
			dev.vk->savePipelineCache();
			anaLog("%d pipelines made ahead in %.1f s, %d not (%lu libraries)", made, (clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - t0) / 1e9, unknown, (unsigned long)libs.count);
		}).detach();
	});
}
