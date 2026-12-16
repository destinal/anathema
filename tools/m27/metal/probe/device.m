// AnathemaMetalProbe.bundle: the clean-room "stub device probe". Metal.framework loads it as the plugin our
// AnathemaMetalProbe accelerator names (MetalPluginName), and instantiates the class in MetalPluginClassName:
//
//  - AnathemaProbeDeviceA: an NSObject that conforms to MTLDevice and implements almost nothing. Every selector
//    Metal sends it goes through the forwarding hooks, is logged with its arguments and caller, and gets a zero
//    answer (nil, 0, NO; an object made with new... gets a stub that logs the same way). It shows what Metal
//    needs of a device that is not built on Apple's IOGPU base class.
//  - AnathemaProbeDeviceB: a subclass of IOGPU.framework's IOGPUMetalDevice. Every method of its superclass chain
//    (up to NSObject) is routed through forwarding to a logging wrapper that then runs Apple's implementation, so
//    the log shows what Metal calls and what the base class does with our accelerator.
//
// Only the Objective-C runtime's public API is used to find methods and types (method lists, protocol method
// descriptions); no Apple code is read. Logs: plog.h.
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#import <IOKit/IOKitLib.h>
#import <objc/message.h>
#import <objc/runtime.h>
#define PLOG_TAG "dev"
#include "plog.h"

#define LOG_FIRST 12	// calls of one selector logged in full; later ones only counted

// ---- shared: signatures, argument and return logging, counters -----------------------------------------

static NSMutableDictionary<NSString *, NSNumber *> *gCounts;
static __thread int gDepth;

static unsigned bump(const char *who, SEL s)
{
	NSString *k = [NSString stringWithFormat:@"%s %s", who, sel_getName(s)];
	@synchronized(gCounts) {
		unsigned n = gCounts[k].unsignedIntValue + 1;
		gCounts[k] = @(n);
		return n;
	}
}

static void dumpCounts(const char *why)
{
	@synchronized(gCounts) {
		plog("=== counts (%s): %lu selectors", why, (unsigned long)gCounts.count);
		for (NSString *k in [gCounts.allKeys sortedArrayUsingSelector:@selector(compare:)])
			plog("  %6u  %s", gCounts[k].unsignedIntValue, k.UTF8String);
	}
}

// the type of a selector from any loaded protocol whose name starts with MTL (MTLDevice, MTLDeviceSPI, MTLBuffer,
// ...), so forwarded calls are decoded with the right argument and return types
static NSMutableDictionary<NSString *, NSString *> *gProtoTypes;

static const char *protocolTypes(SEL s, BOOL instance, const char **fromProto)
{
	NSString *key = [NSString stringWithFormat:@"%c%s", instance ? '-' : '+', sel_getName(s)];
	@synchronized(gProtoTypes) {
		NSString *hit = gProtoTypes[key];
		if (hit) {
			NSArray *p = [hit componentsSeparatedByString:@"\t"];
			if (fromProto) *fromProto = [p[1] UTF8String];
			return [p[0] UTF8String];
		}
	}
	unsigned n = 0;
	Protocol *__unsafe_unretained *all = objc_copyProtocolList(&n);
	const char *types = NULL, *pname = NULL;
	for (unsigned i = 0; i < n && !types; i++) {
		const char *name = protocol_getName(all[i]);
		if (strncmp(name, "MTL", 3) && strncmp(name, "_MTL", 4) && strncmp(name, "IOGPU", 5))
			continue;
		for (int req = 1; req >= 0 && !types; req--) {
			struct objc_method_description d = protocol_getMethodDescription(all[i], s, req, instance);
			if (d.types) {
				types = d.types;
				pname = name;
			}
		}
	}
	free(all);
	if (!types)
		return NULL;
	@synchronized(gProtoTypes) {
		gProtoTypes[key] = [NSString stringWithFormat:@"%s\t%s", types, pname];
	}
	if (fromProto) *fromProto = pname;
	return types;
}

// a guess for a selector no protocol knows: word-sized arguments shown as numbers (an argument guessed to be an
// object and described as one crashed the logger: it was a mach port), object result
static NSMethodSignature *guessedSignature(SEL s)
{
	const char *name = sel_getName(s);
	char t[64] = "@@:";
	for (const char *p = name; *p && strlen(t) < sizeof t - 2; p++)
		if (*p == ':') strcat(t, "Q");
	return [NSMethodSignature signatureWithObjCTypes:t];
}

static const char *skipQualifiers(const char *t)
{
	while (*t && strchr("rnNoORV", *t)) t++;
	return t;
}

static void describeObject(id o, char *out, size_t len)
{
	if (!o) { snprintf(out, len, "nil"); return; }
	Class c = object_getClass(o);
	if (class_isMetaClass(c)) { snprintf(out, len, "class %s", class_getName((Class)o)); return; }
	@try {
		if ([o isKindOfClass:[NSString class]])
			snprintf(out, len, "@\"%.100s\"", [(NSString *)o UTF8String]);
		else if ([o isKindOfClass:[NSNumber class]])
			snprintf(out, len, "@%s", [[(NSNumber *)o stringValue] UTF8String]);
		else if ([o isKindOfClass:[NSURL class]])
			snprintf(out, len, "url %.160s", [[(NSURL *)o absoluteString] UTF8String]);
		else if ([o isKindOfClass:[NSDictionary class]])
			snprintf(out, len, "%s{%.200s}", class_getName(c), [[[(NSDictionary *)o allKeys] componentsJoinedByString:@","] UTF8String]);
		else if ([o isKindOfClass:[NSArray class]])
			snprintf(out, len, "%s[%lu]", class_getName(c), (unsigned long)[(NSArray *)o count]);
		else
			snprintf(out, len, "<%s %p>", class_getName(c), o);
	} @catch (id e) {
		snprintf(out, len, "<%s>", class_getName(c));
	}
}

static void describeValue(const char *type, const void *v, NSUInteger size, char *out, size_t len)
{
	const char *t = skipQualifiers(type);
	uint64_t u = 0;
	switch (*t) {
	case '@':
		if (t[1] == '?') snprintf(out, len, "block %p", *(void *const *)v);
		else describeObject(*(__unsafe_unretained id const *)v, out, len);
		return;
	case '#': snprintf(out, len, "class %s", *(Class const *)v ? class_getName(*(Class const *)v) : "nil"); return;
	case ':': snprintf(out, len, "@selector(%s)", *(SEL const *)v ? sel_getName(*(SEL const *)v) : "nil"); return;
	case '*': snprintf(out, len, "\"%.80s\"", *(char *const *)v ? *(char *const *)v : "(null)"); return;
	case 'f': snprintf(out, len, "%g", *(const float *)v); return;
	case 'd': snprintf(out, len, "%g", *(const double *)v); return;
	case '^': snprintf(out, len, "ptr %p", *(void *const *)v); return;
	case 'c': case 'C': case 's': case 'S': case 'i': case 'I': case 'l': case 'L': case 'q': case 'Q': case 'B':
		memcpy(&u, v, size < 8 ? size : 8);
		snprintf(out, len, "%s0x%llx", *t == 'B' ? "bool " : "", (unsigned long long)u);
		return;
	case '{': {
		int w = snprintf(out, len, "struct(%lu)", (unsigned long)size);
		for (NSUInteger i = 0; i + 8 <= size && i < 32 && w > 0 && (size_t)w < len; i += 8) {
			memcpy(&u, (const char *)v + i, 8);
			w += snprintf(out + w, len - w, " %llx", (unsigned long long)u);
		}
		return;
	}
	default: snprintf(out, len, "(%s)", t);
	}
}

static void describeArgs(NSInvocation *inv, char *out, size_t len)
{
	NSMethodSignature *sig = inv.methodSignature;
	size_t used = 0;
	out[0] = 0;
	for (NSUInteger i = 2; i < sig.numberOfArguments && used < len; i++) {
		const char *t = [sig getArgumentTypeAtIndex:i];
		NSUInteger size = 0;
		NSGetSizeAndAlignment(t, &size, NULL);
		char buf[16 * 64];
		char one[400];
		if (size > sizeof buf) { snprintf(one, sizeof one, "(%lu bytes)", (unsigned long)size); }
		else {
			[inv getArgument:buf atIndex:i];
			describeValue(t, buf, size, one, sizeof one);
		}
		used += snprintf(out + used, len - used, "%s%s", i > 2 ? ", " : "", one);
	}
}

static void describeReturn(NSInvocation *inv, char *out, size_t len)
{
	NSMethodSignature *sig = inv.methodSignature;
	NSUInteger size = sig.methodReturnLength;
	const char *t = skipQualifiers(sig.methodReturnType);
	if (*t == 'v' || !size) { snprintf(out, len, "void"); return; }
	char buf[16 * 64];
	if (size > sizeof buf) { snprintf(out, len, "(%lu bytes)", (unsigned long)size); return; }
	[inv getReturnValue:buf];
	describeValue(t, buf, size, out, len);
}

@interface AnathemaProbeStub : NSObject {
@public
	char tag[96];
	void *storage;
	NSUInteger length;
}
@end

// a zero answer of the right type; objects from new...: a logging stub, from init...: the receiver
static void zeroReturn(NSInvocation *inv, id receiver, const char *who)
{
	NSMethodSignature *sig = inv.methodSignature;
	NSUInteger size = sig.methodReturnLength;
	const char *t = skipQualifiers(sig.methodReturnType);
	if (*t == 'v' || !size)
		return;
	const char *name = sel_getName(inv.selector);
	if (*t == '@' && t[1] != '?') {
		id r = nil;
		if (!strncmp(name, "init", 4))
			r = receiver;
		else if (!strncmp(name, "new", 3) || !strncmp(name, "copy", 4)) {
			AnathemaProbeStub *s = [AnathemaProbeStub new];	// +1, as the caller of new... expects
			snprintf(s->tag, sizeof s->tag, "%s.%s", who, name);
			if (!strncmp(name, "newBufferWithLength:", 20) && sig.numberOfArguments > 2) {
				NSUInteger n = 0;
				[inv getArgument:&n atIndex:2];
				s->length = n;
				s->storage = n && n < (1u << 30) ? calloc(1, n) : NULL;
			}
			r = s;
		}
		[inv setReturnValue:&r];
		return;
	}
	void *z = calloc(1, size);
	[inv setReturnValue:z];
	free(z);
}

static NSMethodSignature *probeSignature(id self, SEL s, BOOL instance, NSMethodSignature *fromSuper)
{
	if (fromSuper)
		return fromSuper;
	const char *types = protocolTypes(s, instance, NULL);
	if (types) {
		@try { return [NSMethodSignature signatureWithObjCTypes:types]; } @catch (id e) {}
	}
	plog("%*sNOTYPE %c%s: no protocol has it, guessing word arguments", gDepth * 2, "", instance ? '-' : '+', sel_getName(s));
	return guessedSignature(s);
}

// an unimplemented selector: log it with its arguments and callers, answer zero
static void unimplemented(id self, NSInvocation *inv, const char *who, BOOL instance)
{
	unsigned n = bump(who, inv.selector);
	if (n <= LOG_FIRST) {
		char args[1500], stack[2000];
		describeArgs(inv, args, sizeof args);
		plog_stack(stack, sizeof stack, 1, 8);
		const char *proto = NULL;
		protocolTypes(inv.selector, instance, &proto);
		plog("%*sUNIMPL %s %c%s (%s) [%s] from %s", gDepth * 2, "", who, instance ? '-' : '+', sel_getName(inv.selector), args,
		     proto ?: "no protocol", stack);
	}
	zeroReturn(inv, self, who);
}

@implementation AnathemaProbeStub
- (void)dealloc
{
	free(storage);
	[super dealloc];
}
- (void *)contents { return storage; }
- (NSUInteger)length { return length; }
- (NSMethodSignature *)methodSignatureForSelector:(SEL)s
{
	return probeSignature(self, s, YES, [super methodSignatureForSelector:s]);
}
- (void)forwardInvocation:(NSInvocation *)inv { unimplemented(self, inv, tag, YES); }
- (BOOL)conformsToProtocol:(Protocol *)p
{
	plog("stub %s conformsToProtocol %s -> YES", tag, protocol_getName(p));
	return YES;
}
@end

// class-level questions Metal may ask before it uses the class
#define CLASS_QUESTIONS(V)                                                                               \
	+ (BOOL)isSubclassOfClass:(Class)c                                                               \
	{                                                                                                \
		BOOL r = [super isSubclassOfClass:c];                                                    \
		char st[800]; plog_stack(st, sizeof st, 1, 3);                                           \
		plog(V " +isSubclassOfClass %s -> %d, from %s", class_getName(c), r, st);                 \
		return r;                                                                                \
	}                                                                                                \
	+ (BOOL)conformsToProtocol:(Protocol *)p                                                         \
	{                                                                                                \
		BOOL r = [super conformsToProtocol:p];                                                   \
		char st[800]; plog_stack(st, sizeof st, 1, 3);                                           \
		plog(V " +conformsToProtocol %s -> %d, from %s", protocol_getName(p), r, st);             \
		return r;                                                                                \
	}                                                                                                \
	+ (BOOL)instancesRespondToSelector:(SEL)s                                                        \
	{                                                                                                \
		BOOL r = [super instancesRespondToSelector:s];                                           \
		char st[800]; plog_stack(st, sizeof st, 1, 3);                                           \
		plog(V " +instancesRespondToSelector %s -> %d, from %s", sel_getName(s), r, st);          \
		return r;                                                                                \
	}                                                                                                \
	+ (BOOL)respondsToSelector:(SEL)s                                                                \
	{                                                                                                \
		BOOL r = [super respondsToSelector:s];                                                   \
		char st[800]; plog_stack(st, sizeof st, 1, 3);                                           \
		plog(V " +respondsToSelector %s -> %d, from %s", sel_getName(s), r, st);                  \
		return r;                                                                                \
	}                                                                                                \
	+ (id)allocWithZone:(NSZone *)z                                                                  \
	{                                                                                                \
		char st[800]; plog_stack(st, sizeof st, 1, 3);                                           \
		plog(V " +allocWithZone, from %s", st);                                                  \
		return [super allocWithZone:z];                                                          \
	}

// ---- variant A ----------------------------------------------------------------------------------------

static uint64_t probeRegistryID(void)
{
	static uint64_t rid;
	if (!rid) {
		io_service_t s = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching("AnathemaMetalProbe"));
		if (s) {
			IORegistryEntryGetRegistryEntryID(s, &rid);
			IOObjectRelease(s);
		}
	}
	return rid;
}

static void addMetalProtocols(Class c)
{
	static const char *const names[] = {"MTLDevice", "MTLDeviceSPI"};
	for (size_t i = 0; i < 2; i++) {
		const char *name = names[i];
		Protocol *p = objc_getProtocol(name);
		BOOL added = p ? class_addProtocol(c, p) : NO;
		plog("%s: protocol %s %s", class_getName(c), name, !p ? "not loaded" : added ? "added" : "already there");
	}
}

static void logLoad(const char *cls)
{
	char stack[2000];
	plog_stack(stack, sizeof stack, 1, 12);
	plog("loaded: class %s in %s (pid %d), from %s", cls, getprogname(), getpid(), stack);
}

@interface AnathemaProbeDeviceA : NSObject <MTLDevice>
@end

@implementation AnathemaProbeDeviceA

+ (void)load
{
	gCounts = [NSMutableDictionary new];
	gProtoTypes = [NSMutableDictionary new];
	logLoad("AnathemaProbeDeviceA");
	addMetalProtocols(self);
	atexit_b(^{ dumpCounts("exit"); });
}
CLASS_QUESTIONS("A")

- (NSString *)name { return @"Anathema Metal probe (A)"; }
- (uint64_t)registryID { return probeRegistryID(); }

+ (BOOL)resolveClassMethod:(SEL)s
{
	plog("A +resolveClassMethod %s", sel_getName(s));
	return NO;
}
+ (BOOL)resolveInstanceMethod:(SEL)s
{
	if (bump("A resolve", s) <= 1)
		plog("A -resolveInstanceMethod %s", sel_getName(s));
	return NO;
}
+ (NSMethodSignature *)methodSignatureForSelector:(SEL)s
{
	return probeSignature(self, s, NO, [super methodSignatureForSelector:s]);
}
+ (void)forwardInvocation:(NSInvocation *)inv { unimplemented(self, inv, "A", NO); }
- (NSMethodSignature *)methodSignatureForSelector:(SEL)s
{
	return probeSignature(self, s, YES, [super methodSignatureForSelector:s]);
}
- (void)forwardInvocation:(NSInvocation *)inv { unimplemented(self, inv, "A", YES); }
- (BOOL)respondsToSelector:(SEL)s
{
	BOOL r = [super respondsToSelector:s];
	if (!r && bump("A respondsToSelector:", s) <= 2) {
		char stack[1000];
		plog_stack(stack, sizeof stack, 1, 4);
		plog("A respondsToSelector %s -> NO, from %s", sel_getName(s), stack);
	}
	return r;
}
- (BOOL)conformsToProtocol:(Protocol *)p
{
	BOOL r = [super conformsToProtocol:p];
	plog("A conformsToProtocol %s -> %d", protocol_getName(p), r);
	return r;
}
@end

// ---- variant B ----------------------------------------------------------------------------------------

@interface IOGPUMetalDevice : NSObject
@end

@interface AnathemaProbeDeviceB : IOGPUMetalDevice
@end

static SEL aliasFor(SEL s)
{
	char name[512];
	snprintf(name, sizeof name, "__probe_%s", sel_getName(s));
	return sel_registerName(name);
}

static BOOL skipHook(const char *n)
{
	static const char *const skip[] = {"dealloc", ".cxx_destruct", ".cxx_construct", "retain", "release", "autorelease",
		"retainCount", "_tryRetain", "_isDeallocating", "allowsWeakReference", "retainWeakReference", "class", "self",
		"zone", "hash", "isEqual:", "description", "debugDescription", "superclass", "respondsToSelector:",
		"methodSignatureForSelector:", "forwardInvocation:", "forwardingTargetForSelector:", "conformsToProtocol:",
		"isKindOfClass:", "isMemberOfClass:", "load", "initialize", "alloc", "allocWithZone:", "resolveInstanceMethod:",
		"resolveClassMethod:", "doesNotRecognizeSelector:", "isProxy", "instancesRespondToSelector:"};
	for (size_t i = 0; i < sizeof skip / sizeof *skip; i++)
		if (!strcmp(n, skip[i])) return YES;
	return NO;
}

// every method of `sub`'s superclass chain up to NSObject: an alias selector runs the inherited implementation,
// the selector itself goes to forwarding (the _stret entry for structs the x86_64 ABI returns in memory)
static NSMutableSet<NSString *> *gHooked;	// "Class -sel" of every method hookChain routed through the logger

static NSString *hookKey(Class cls, SEL s, BOOL instance)
{
	return [NSString stringWithFormat:@"%s %c%s", class_getName(cls), instance ? '-' : '+', sel_getName(s)];
}

static unsigned hookChain(Class sub, BOOL meta)
{
	if (!gHooked) gHooked = [NSMutableSet new];
	Class target = meta ? object_getClass((id)sub) : sub;
	Class above = class_getSuperclass(target);
	NSMutableSet<NSString *> *done = [NSMutableSet set];
	unsigned own = 0, hooked = 0;
	Method *mine = class_copyMethodList(target, &own);
	for (unsigned i = 0; i < own; i++) [done addObject:NSStringFromSelector(method_getName(mine[i]))];
	free(mine);
	for (Class c = class_getSuperclass(sub); c && c != [NSObject class]; c = class_getSuperclass(c)) {
		Class cc = meta ? object_getClass((id)c) : c;
		unsigned n = 0;
		Method *ms = class_copyMethodList(cc, &n);
		for (unsigned i = 0; i < n; i++) {
			SEL s = method_getName(ms[i]);
			const char *name = sel_getName(s);
			NSString *key = NSStringFromSelector(s);
			if (skipHook(name) || [done containsObject:key])
				continue;
			[done addObject:key];
			const char *types = method_getTypeEncoding(ms[i]);
			NSMethodSignature *sig = nil;
			@try { sig = [NSMethodSignature signatureWithObjCTypes:types]; } @catch (id e) {}
			if (!sig) {
				plog("not hooked (types %s): %s %c%s", types, class_getName(sub), meta ? '+' : '-', name);
				continue;
			}
			Method nearest = meta ? class_getClassMethod(class_getSuperclass(sub), s) : class_getInstanceMethod(above, s);
			IMP orig = method_getImplementation(nearest);
			// x86_64 returns structs over 16 bytes in memory. Foundation classifies some small structs (bit
			// fields) as memory-returned too, and NSInvocation would then write the result through a register
			// that holds something else: such methods are left alone, and logged as not hooked.
			const char *rt = skipQualifiers(sig.methodReturnType);
			BOOL stret = *rt == '{' && sig.methodReturnLength > 16;
			BOOL fstret = [[sig debugDescription] rangeOfString:@"is special struct return? YES"].location != NSNotFound;
			if (*rt == '{' && stret != fstret) {
				plog("not hooked (struct return %s): %s %c%s", rt, class_getName(sub), meta ? '+' : '-', name);
				continue;
			}
			class_addMethod(target, aliasFor(s), orig, types);
			class_addMethod(target, s, stret ? (IMP)_objc_msgForward_stret : (IMP)_objc_msgForward, types);
			[gHooked addObject:hookKey(sub, s, !meta)];
			hooked++;
		}
		free(ms);
	}
	return hooked;
}

static void forwardHooked(id self, NSInvocation *inv, BOOL instance, const char *tag)
{
	SEL s = inv.selector;
	SEL a = aliasFor(s);
	// (not class_respondsToSelector: _MTLDevice resolves selectors it does not have)
	Class cls = instance ? object_getClass(self) : (Class)self;
	BOOL known = NO;
	for (Class c = cls; c && !known; c = class_getSuperclass(c))
		known = [gHooked containsObject:hookKey(c, s, instance)];
	if (!known) {
		unimplemented(self, inv, tag, instance);
		return;
	}
	char who[16];
	snprintf(who, sizeof who, "%s%s", tag, instance ? "" : "+");
	unsigned n = bump(who, s);
	int depth = gDepth;
	if (n <= LOG_FIRST) {
		char args[1500], stack[2000];
		describeArgs(inv, args, sizeof args);
		plog_stack(stack, sizeof stack, 1, depth ? 2 : 8);
		plog("%*s> %s %c%s (%s) from %s", depth * 2, "", tag, instance ? '-' : '+', sel_getName(s), args, stack);
	}
	gDepth++;
	inv.selector = a;
	[inv invoke];
	inv.selector = s;
	gDepth--;
	if (n <= LOG_FIRST) {
		char ret[600];
		describeReturn(inv, ret, sizeof ret);
		plog("%*s< %s %c%s = %s", depth * 2, "", tag, instance ? '-' : '+', sel_getName(s), ret);
	}
}

static void dumpChain(Class sub)
{
	for (Class c = class_getSuperclass(sub); c; c = class_getSuperclass(c)) {
		unsigned ni = 0, nc = 0;
		free(class_copyMethodList(c, &ni));
		free(class_copyMethodList(object_getClass((id)c), &nc));
		plog("%s chain: %s (%s), %u instance and %u class methods, instance size %zu", class_getName(sub), class_getName(c),
		     class_getImageName(c) ?: "?", ni, nc, class_getInstanceSize(c));
	}
}

// a device class whose inherited methods all go through the logger; TAG names it in the log
#define HOOKED_DEVICE(NAME, TAG)                                                                         \
	@implementation NAME                                                                             \
	+ (void)load                                                                                     \
	{                                                                                                \
		if (!gCounts) gCounts = [NSMutableDictionary new];                                       \
		if (!gProtoTypes) gProtoTypes = [NSMutableDictionary new];                               \
		logLoad(#NAME);                                                                          \
		dumpChain(self);                                                                         \
		unsigned i = hookChain(self, NO), c = hookChain(self, YES);                              \
		plog(TAG ": %u instance and %u class methods of the superclass chain go through the logger", i, c); \
		/* as Apple's own device classes do: IOGPUMetalDevice's initializer asserts it */        \
		addMetalProtocols(self);                                                                 \
	}                                                                                                \
	CLASS_QUESTIONS(TAG)                                                                             \
	+ (BOOL)resolveClassMethod:(SEL)s                                                                \
	{                                                                                                \
		plog(TAG " +resolveClassMethod %s", sel_getName(s));                                     \
		return [super resolveClassMethod:s];                                                     \
	}                                                                                                \
	+ (NSMethodSignature *)methodSignatureForSelector:(SEL)s                                         \
	{                                                                                                \
		return probeSignature(self, s, NO, [super methodSignatureForSelector:s]);                 \
	}                                                                                                \
	+ (void)forwardInvocation:(NSInvocation *)inv { forwardHooked(self, inv, NO, TAG); }             \
	- (NSMethodSignature *)methodSignatureForSelector:(SEL)s                                         \
	{                                                                                                \
		return probeSignature(self, s, YES, [super methodSignatureForSelector:s]);                \
	}                                                                                                \
	- (void)forwardInvocation:(NSInvocation *)inv { forwardHooked(self, inv, YES, TAG); }            \
	- (BOOL)respondsToSelector:(SEL)s                                                                \
	{                                                                                                \
		BOOL r = [super respondsToSelector:s];                                                   \
		if (!r && bump(TAG " respondsToSelector:", s) <= 2) {                                    \
			char stack[1000];                                                                \
			plog_stack(stack, sizeof stack, 1, 4);                                           \
			plog(TAG " respondsToSelector %s -> NO, from %s", sel_getName(s), stack);        \
		}                                                                                        \
		return r;                                                                                \
	}                                                                                                \
	- (BOOL)conformsToProtocol:(Protocol *)p                                                         \
	{                                                                                                \
		BOOL r = [super conformsToProtocol:p];                                                   \
		plog(TAG " conformsToProtocol %s -> %d", protocol_getName(p), r);                        \
		return r;                                                                                \
	}                                                                                                \
	@end

HOOKED_DEVICE(AnathemaProbeDeviceB, "B")

// ---- variant C: Metal's own device base class (_MTLDevice) without IOGPU -------------------------------
// Metal accepts a plugin class only if it is a subclass of _MTLDevice (getMetalPluginClassForService asks
// +isSubclassOfClass:), so this is the smallest base a device not built on IOGPU can have.

@interface _MTLDevice : NSObject
@end

@interface AnathemaProbeDeviceC : _MTLDevice
@end

@interface AnathemaProbeDeviceC (Init)
@end
@implementation AnathemaProbeDeviceC (Init)
// what Metal sends a plugin class (seen with variant B); _MTLDevice has no such initializer
- (id)initWithAcceleratorPort:(io_connect_t)port
{
	char st[800];
	plog_stack(st, sizeof st, 1, 4);
	plog("C -initWithAcceleratorPort: 0x%x (ours: [super init]) from %s", port, st);
	return [self init];
}
@end

HOOKED_DEVICE(AnathemaProbeDeviceC, "C")

// ---- variant AL: variant A that claims to be a _MTLDevice, to see what Metal does next with it ----------

@interface AnathemaProbeDeviceAL : AnathemaProbeDeviceA
@end

@implementation AnathemaProbeDeviceAL
+ (BOOL)isSubclassOfClass:(Class)c
{
	BOOL r = [super isSubclassOfClass:c] || !strcmp(class_getName(c), "_MTLDevice");
	plog("AL +isSubclassOfClass %s -> %d (claimed)", class_getName(c), r);
	return r;
}
// what MTLAddDevice needs to keep the device (a zero answer drops it)
- (BOOL)_registerInterestNotification { return YES; }
- (id)initWithAcceleratorPort:(unsigned)port { return [self init]; }
@end

// ---- variant D: C with the answers a T1 device would give ----------------------------------------------
// The smallest set seen so far that a _MTLDevice subclass must answer itself (C logs them as UNIMPL or as
// _MTLDevice methods that return nothing): identity and limits, buffers, command queues and compute pipelines.
// Buffers and queues are logging stubs; the pipeline only reads the function's AIR through the MTLFunctionSPI
// accessor, to show that a device can take AIR without Metal's backend compiler plugin.

@interface AnathemaProbeDeviceD : AnathemaProbeDeviceC
@end

@implementation AnathemaProbeDeviceD
- (uint64_t)registryID { return probeRegistryID(); }
- (NSString *)name { return @"Anathema Metal probe (D)"; }
- (NSUInteger)maxBufferLength { return 1ul << 30; }
- (uint64_t)recommendedMaxWorkingSetSize { return 1ull << 30; }
- (BOOL)hasUnifiedMemory { return YES; }
- (MTLSize)maxThreadsPerThreadgroup { return MTLSizeMake(1024, 1024, 64); }
- (id)newCommandQueueWithDescriptor:(id)desc
{
	AnathemaProbeStub *s = [AnathemaProbeStub new];
	snprintf(s->tag, sizeof s->tag, "D.queue");
	plog("D -newCommandQueueWithDescriptor: %s -> stub queue", class_getName(object_getClass(desc)));
	return s;
}
- (id)newComputePipelineStateWithDescriptor:(MTLComputePipelineDescriptor *)desc error:(NSError **)error
{
	id fn = desc.computeFunction;
	id bc = nil;
	if ([fn respondsToSelector:@selector(bitcodeData)])
		bc = [fn performSelector:@selector(bitcodeData)];
	NSUInteger len = 0;
	unsigned char magicBuf[8] = {0}, *magic = magicBuf;
	if ([bc isKindOfClass:[NSData class]]) {
		len = [(NSData *)bc length];
		[(NSData *)bc getBytes:magicBuf length:len < 8 ? len : 8];
	} else if (bc) {
		// dispatch_data_t is an NSObject on macOS: read it through the dispatch API
		dispatch_data_t d = (dispatch_data_t)bc;
		len = dispatch_data_get_size(d);
		dispatch_data_apply(d, ^bool(dispatch_data_t r, size_t off, const void *buf, size_t size) {
			if (off < 8) memcpy(magic + off, buf, size < 8 - off ? size : 8 - off);
			return off + size < 8;
		});
	}
	plog("D -newComputePipelineStateWithDescriptor: function %s (%s), bitcodeData %s %lu bytes, magic %02x%02x%02x%02x %02x%02x%02x%02x",
	     [[fn name] UTF8String], class_getName(object_getClass(fn)), bc ? class_getName(object_getClass(bc)) : "nil",
	     (unsigned long)len, magic[0], magic[1], magic[2], magic[3], magic[4], magic[5], magic[6], magic[7]);
	AnathemaProbeStub *s = [AnathemaProbeStub new];
	snprintf(s->tag, sizeof s->tag, "D.pipeline");
	return s;
}
- (id)newComputePipelineStateWithFunction:(id)fn error:(NSError **)error
{
	MTLComputePipelineDescriptor *d = [[MTLComputePipelineDescriptor new] autorelease];
	d.computeFunction = fn;
	return [self newComputePipelineStateWithDescriptor:d error:error];
}
@end

// ---- variant B2: B with IOGPU's own queue and buffer classes, to see what they ask of the kernel ----------
// IOGPUMetalDevice leaves queues and resources to the vendor subclass (newCommandQueueWithDescriptor: and
// newCommandQueueWithMaxCommandBufferCount: of the base classes call each other). B2 makes them with IOGPU's base
// object classes and zero-filled vendor argument blocks; the IOKit logger then shows the kernel calls they make.

@interface AnathemaProbeDeviceB2 : AnathemaProbeDeviceB
@end

static size_t pointeeSize(Class c, SEL s, unsigned argIndex)
{
	Method m = class_getInstanceMethod(c, s);
	if (!m) return 0;
	char t[1024];
	method_getArgumentType(m, argIndex, t, sizeof t);
	if (t[0] != '^') return 0;
	NSUInteger size = 0;
	@try { NSGetSizeAndAlignment(t + 1, &size, NULL); } @catch (id e) { return 0; }
	return size;
}

@implementation AnathemaProbeDeviceB2
- (id)newCommandQueueWithDescriptor:(id)desc
{
	Class q = objc_getClass("IOGPUMetalCommandQueue");
	id r = ((id(*)(id, SEL, id, id))objc_msgSend)([q alloc], sel_registerName("initWithDevice:descriptor:"), self, desc);
	plog("B2 -newCommandQueueWithDescriptor: -> %s %p", r ? class_getName(object_getClass(r)) : "nil", r);
	return r;
}
- (id)newBufferWithLength:(NSUInteger)len options:(NSUInteger)opts
{
	Class b = objc_getClass("IOGPUMetalBuffer");
	SEL s = sel_registerName("initWithDevice:pointer:length:options:sysMemSize:gpuAddress:args:argsSize:deallocator:");
	size_t argsSize = pointeeSize(b, s, 8);	// self, _cmd, device, pointer, length, options, sysMemSize, gpuAddress, args
	void *args = calloc(1, argsSize ? argsSize : 256);
	plog("B2 -newBufferWithLength: %lu options 0x%lx: IOGPUMetalBuffer with a zeroed %zu-byte IOGPUNewResourceArgs",
	     (unsigned long)len, (unsigned long)opts, argsSize);
	id r = ((id(*)(id, SEL, id, void *, uint64_t, uint64_t, uint64_t, uint64_t, void *, uint32_t, id))objc_msgSend)(
	    [b alloc], s, self, NULL, len, opts, len, 0, args, (uint32_t)argsSize, nil);
	free(args);
	plog("B2 -newBufferWithLength: -> %s %p", r ? class_getName(object_getClass(r)) : "nil", r);
	return r;
}
@end
