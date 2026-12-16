// SPDX-License-Identifier: MIT
// Compute pipeline reflection from the AIR metadata (spec 04 R4.9.3, 02 §3.9 and §7.2): MTLBinding objects for
// buffers and threadgroup memory, and the deprecated MTLArgument list. Builtins are not bindings.
#import "runtime.h"

// MSL type names of plain scalars and vectors to MTLDataType; anything else (structs, arrays) is a struct
static MTLDataType dataTypeOf(const std::string &n)
{
	static const struct { const char *name; MTLDataType t; } k[] = {
		{"float", MTLDataTypeFloat}, {"float2", MTLDataTypeFloat2}, {"float3", MTLDataTypeFloat3}, {"float4", MTLDataTypeFloat4},
		{"half", MTLDataTypeHalf}, {"half2", MTLDataTypeHalf2}, {"half3", MTLDataTypeHalf3}, {"half4", MTLDataTypeHalf4},
		{"int", MTLDataTypeInt}, {"int2", MTLDataTypeInt2}, {"int3", MTLDataTypeInt3}, {"int4", MTLDataTypeInt4},
		{"uint", MTLDataTypeUInt}, {"uint2", MTLDataTypeUInt2}, {"uint3", MTLDataTypeUInt3}, {"uint4", MTLDataTypeUInt4},
		{"short", MTLDataTypeShort}, {"short2", MTLDataTypeShort2}, {"short4", MTLDataTypeShort4},
		{"ushort", MTLDataTypeUShort}, {"ushort2", MTLDataTypeUShort2}, {"ushort4", MTLDataTypeUShort4},
		{"char", MTLDataTypeChar}, {"char2", MTLDataTypeChar2}, {"char4", MTLDataTypeChar4},
		{"uchar", MTLDataTypeUChar}, {"uchar2", MTLDataTypeUChar2}, {"uchar4", MTLDataTypeUChar4},
		{"long", MTLDataTypeLong}, {"ulong", MTLDataTypeULong}, {"bool", MTLDataTypeBool},
		{"float2x2", MTLDataTypeFloat2x2}, {"float3x3", MTLDataTypeFloat3x3}, {"float4x4", MTLDataTypeFloat4x4},
	};
	for (auto &e : k)
		if (n == e.name) return e.t;
	return MTLDataTypeStruct;
}

@interface AnaBinding : NSObject <MTLBufferBinding, MTLThreadgroupBinding>
@property(nonatomic, copy) NSString *name;
@property(nonatomic) MTLBindingType type;
@property(nonatomic) MTLBindingAccess access;
@property(nonatomic) NSUInteger index;
@property(nonatomic, getter=isUsed) BOOL used;
@property(nonatomic, getter=isArgument) BOOL argument;
@property(nonatomic) NSUInteger bufferAlignment, bufferDataSize;
@property(nonatomic) MTLDataType bufferDataType;
@property(nonatomic) NSUInteger threadgroupMemoryAlignment, threadgroupMemoryDataSize;
@end
@implementation AnaBinding
- (MTLStructType *)bufferStructType { return nil; }   // member layouts: not derived yet
- (MTLPointerType *)bufferPointerType { return nil; }
@end

// MTLArgument (deprecated, still read by older clients): the getters answer from a binding
@interface AnaArgument : MTLArgument
@property(nonatomic, strong) AnaBinding *b;
@end
@implementation AnaArgument
- (NSString *)name { return _b.name; }
- (MTLArgumentType)type { return _b.type == MTLBindingTypeThreadgroupMemory ? MTLArgumentTypeThreadgroupMemory : MTLArgumentTypeBuffer; }
- (MTLBindingAccess)access { return _b.access; }
- (NSUInteger)index { return _b.index; }
- (BOOL)isActive { return _b.used; }
- (NSUInteger)bufferAlignment { return _b.bufferAlignment; }
- (NSUInteger)bufferDataSize { return _b.bufferDataSize; }
- (MTLDataType)bufferDataType { return _b.bufferDataType; }
- (MTLStructType *)bufferStructType { return nil; }
- (MTLPointerType *)bufferPointerType { return nil; }
- (NSUInteger)threadgroupMemoryAlignment { return _b.threadgroupMemoryAlignment; }
- (NSUInteger)threadgroupMemoryDataSize { return _b.threadgroupMemoryDataSize; }
- (NSUInteger)arrayLength { return 1; }
@end

@interface AnaComputeReflection : MTLComputePipelineReflection
@property(nonatomic, strong) NSArray<id<MTLBinding>> *anaBindings;
@end
@implementation AnaComputeReflection
- (NSArray<id<MTLBinding>> *)bindings { return _anaBindings; }
- (NSArray<MTLArgument *> *)arguments
{
	NSMutableArray *a = [NSMutableArray array];
	for (AnaBinding *b in _anaBindings) {
		AnaArgument *x = [AnaArgument alloc];
		x.b = b;
		[a addObject:x];
	}
	return a;
}
@end

MTLComputePipelineReflection *anaComputeReflection(const air2spv::KernelInfo &info)
{
	NSMutableArray *list = [NSMutableArray array];
	for (auto &ba : info.buffers) {
		AnaBinding *b = [AnaBinding new];
		b.name = @(ba.argName.c_str());
		b.type = MTLBindingTypeBuffer;
		b.access = ba.write ? (ba.read ? MTLBindingAccessReadWrite : MTLBindingAccessWriteOnly) : MTLBindingAccessReadOnly;
		b.index = ba.index;
		b.used = !ba.unused;
		b.argument = YES;
		b.bufferAlignment = ba.typeAlign;
		b.bufferDataSize = ba.bufferSize ? ba.bufferSize : ba.typeSize;
		b.bufferDataType = dataTypeOf(ba.typeName);
		[list addObject:b];
	}
	for (auto &ta : info.threadgroupArgs) {
		AnaBinding *b = [AnaBinding new];
		b.name = @(ta.argName.c_str());
		b.type = MTLBindingTypeThreadgroupMemory;
		b.access = MTLBindingAccessReadWrite;
		b.index = ta.index;
		b.used = !ta.unused;
		b.argument = YES;
		b.threadgroupMemoryAlignment = ta.typeAlign;
		b.threadgroupMemoryDataSize = ta.typeSize;
		[list addObject:b];
	}
	[list sortUsingComparator:^NSComparisonResult(AnaBinding *x, AnaBinding *y) {
		if (x.type != y.type) return x.type < y.type ? NSOrderedAscending : NSOrderedDescending;
		return x.index < y.index ? NSOrderedAscending : x.index > y.index ? NSOrderedDescending : NSOrderedSame;
	}];
	AnaComputeReflection *r = [AnaComputeReflection alloc];
	r.anaBindings = list;
	return r;
}
