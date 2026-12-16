// SPDX-License-Identifier: MIT
// object.mm: the common base of the layer's Metal objects, and errors.
#import "runtime.h"
#import <objc/runtime.h>
#include <map>
#include <set>
#include <string>

NSError *anaError(NSString *domain, NSInteger code, NSString *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	NSString *msg = [[NSString alloc] initWithFormat:fmt arguments:ap];
	va_end(ap);
	anaLog("%s", msg.UTF8String);
	return [NSError errorWithDomain:domain code:code userInfo:@{NSLocalizedDescriptionKey : msg}];
}

// the type of a selector from the loaded MTL* protocols (the same lookup the probe used)
static const char *protoTypes(SEL s)
{
	static std::mutex lock;
	static std::map<SEL, std::string> cache;
	std::lock_guard<std::mutex> g(lock);
	auto it = cache.find(s);
	if (it != cache.end())
		return it->second.empty() ? nullptr : it->second.c_str();
	unsigned n = 0;
	Protocol *__unsafe_unretained *all = objc_copyProtocolList(&n);
	std::string types;
	for (unsigned i = 0; i < n && types.empty(); i++) {
		if (strncmp(protocol_getName(all[i]), "MTL", 3))
			continue;
		for (int req = 1; req >= 0 && types.empty(); req--) {
			objc_method_description d = protocol_getMethodDescription(all[i], s, req, YES);
			if (d.types)
				types = d.types;
		}
	}
	free(all);
	cache[s] = types;
	return types.empty() ? nullptr : cache[s].c_str();
}

@implementation AnaObject {
	__weak AnaDevice *_dev;
}

- (instancetype)initWithDevice:(AnaDevice *)device
{
	if ((self = [super init]))
		_dev = device;
	return self;
}

- (AnaDevice *)anaDevice { return _dev; }
- (id<MTLDevice>)device { return _dev; }

- (NSMethodSignature *)methodSignatureForSelector:(SEL)s
{
	NSMethodSignature *sig = [super methodSignatureForSelector:s];
	if (sig)
		return sig;
	const char *t = protoTypes(s);
	if (t)
		return [NSMethodSignature signatureWithObjCTypes:t];
	return [NSMethodSignature signatureWithObjCTypes:"@@:"];
}

- (void)forwardInvocation:(NSInvocation *)inv
{
	static std::mutex lock;
	static std::set<std::string> seen;
	std::string key = std::string(class_getName(object_getClass(self))) + " " + sel_getName(inv.selector);
	{
		std::lock_guard<std::mutex> g(lock);
		if (seen.insert(key).second)
			anaLog("not implemented: -[%s] (answered with zero)", key.c_str());
	}
	NSUInteger n = inv.methodSignature.methodReturnLength;
	if (n) {
		std::vector<uint8_t> z(n, 0);
		[inv setReturnValue:z.data()];
	}
}
@end
