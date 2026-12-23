// SPDX-License-Identifier: MIT
// fntable.mm: function handles and visible function tables (air2spv/fntables.cpp says how shaders call through them).
#import "runtime.h"
#import "fntable.h"

@implementation AnaFunctionHandle {
	NSString *_name;
	uint32_t _number;
}
- (instancetype)initWithDevice:(AnaDevice *)d name:(NSString *)name number:(uint32_t)n
{
	if ((self = [super initWithDevice:d])) _name = [name copy], _number = n;
	return self;
}
- (uint32_t)number { return _number; }
- (NSString *)name { return _name; }
- (MTLFunctionType)functionType { return MTLFunctionTypeVisible; }
- (MTLResourceID)gpuResourceID { return (MTLResourceID){_number}; }
@end

@implementation AnaFunctionTable {
	AnaBuffer *_buf;
	NSUInteger _count;
}
- (instancetype)initWithDevice:(AnaDevice *)d count:(NSUInteger)n
{
	if (!(self = [super initWithDevice:d])) return nil;
	_count = n;
	_buf = [[AnaBuffer alloc] initWithDevice:d length:ANA_FNTABLE_ENTRIES + 8 * MAX(n, 1u) options:MTLResourceStorageModeShared bytes:nullptr noCopy:nullptr deallocator:nil];
	if (!_buf) return nil;
	*(uint32_t *)_buf.contents = (uint32_t)n; // (new buffers are zero)
	return self;
}
- (AnaBuffer *)buffer { return _buf; }
- (NSUInteger)allocatedSize { return _buf.length; }
- (MTLResourceID)gpuResourceID { return (MTLResourceID){_buf.gpuAddress}; } // what an argument buffer holds
- (void)setFunction:(id<MTLFunctionHandle>)f atIndex:(NSUInteger)i
{
	if (i < _count) ((uint64_t *)((uint8_t *)_buf.contents + ANA_FNTABLE_ENTRIES))[i] = f ? ((AnaFunctionHandle *)f).number : 0;
}
- (void)setFunctions:(const id<MTLFunctionHandle> __unsafe_unretained *)f withRange:(NSRange)r
{
	for (NSUInteger k = 0; k < r.length; k++) [self setFunction:f[k] atIndex:r.location + k];
}
- (MTLResourceOptions)resourceOptions { return MTLResourceStorageModeShared; }
- (MTLStorageMode)storageMode { return MTLStorageModeShared; }
- (MTLCPUCacheMode)cpuCacheMode { return MTLCPUCacheModeDefaultCache; }
- (MTLHazardTrackingMode)hazardTrackingMode { return MTLHazardTrackingModeTracked; }
- (MTLPurgeableState)setPurgeableState:(MTLPurgeableState)s { return MTLPurgeableStateNonVolatile; }
@end

id<MTLFunctionHandle> anaFunctionHandle(AnaDevice *d, const std::vector<std::string> &linked, NSString *name)
{
	for (size_t i = 0; name && i < linked.size(); i++)
		if (linked[i] == name.UTF8String) return [[AnaFunctionHandle alloc] initWithDevice:d name:name number:(uint32_t)i + 1];
	anaLog("function handle: '%s' is not among the pipeline's linked functions", name.UTF8String ?: "?");
	return nil;
}
