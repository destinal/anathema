// SPDX-License-Identifier: MIT
// Compute pipeline reflection from the AIR metadata (spec 04 R4.9.3, 02 §3.9 and §7.2): MTLBinding objects for
// buffers and threadgroup memory, and the deprecated MTLArgument list. Builtins are not bindings.
#import "runtime.h"

// MSL type names of scalars, vectors (packed ones too) and matrices to MTLDataType; anything else is a struct
static MTLDataType dataTypeOf(const std::string &full)
{
	static const struct { const char *name; MTLDataType t; MTLDataType m; } k[] = { // type, its 2x2 matrix
		{"float", MTLDataTypeFloat, MTLDataTypeFloat2x2}, {"half", MTLDataTypeHalf, MTLDataTypeHalf2x2}, {"int", MTLDataTypeInt}, {"uint", MTLDataTypeUInt},
		{"short", MTLDataTypeShort}, {"ushort", MTLDataTypeUShort}, {"char", MTLDataTypeChar}, {"uchar", MTLDataTypeUChar}, {"bool", MTLDataTypeBool},
		{"long", MTLDataTypeLong}, {"ulong", MTLDataTypeULong}, {"bfloat", MTLDataTypeBFloat}};
	const std::string n = full.rfind("packed_", 0) == 0 ? full.substr(7) : full;
	for (auto &e : k) {
		const size_t l = strlen(e.name);
		if (n.compare(0, l, e.name)) continue;
		const std::string r = n.substr(l);
		if (r.empty()) return e.t;
		if (r.size() == 1 && r[0] >= '2' && r[0] <= '4') return (MTLDataType)(e.t + (r[0] - '1'));
		if (r.size() == 3 && r[1] == 'x' && e.m && r[0] >= '2' && r[0] <= '4' && r[2] >= '2' && r[2] <= '4')
			return (MTLDataType)(e.m + 3 * (r[0] - '2') + (r[2] - '2'));
	}
	return MTLDataTypeStruct;
}

static void textureKind(const std::string &n, MTLTextureType &type, MTLDataType &data, bool &depth);

// ---- the types in a buffer: Metal's public classes, answering from the AIR's own description (air2spv StructField) ----
@interface AnaStructType : MTLStructType
@property(nonatomic, strong) NSArray<MTLStructMember *> *list;
@end
@interface AnaArrayType : MTLArrayType
@property(nonatomic) MTLDataType elem;
@property(nonatomic) NSUInteger n, step, argStep;
@property(nonatomic, strong) MTLType *inner;
@end
@interface AnaPointerType : MTLPointerType
@property(nonatomic) MTLDataType elem;
@property(nonatomic) MTLBindingAccess acc;
@property(nonatomic) NSUInteger align, bytes;
@property(nonatomic) BOOL args;
@property(nonatomic, strong) MTLType *inner;
@end
@interface AnaTextureType : MTLTextureReferenceType
@property(nonatomic) MTLDataType data;
@property(nonatomic) MTLTextureType kind;
@property(nonatomic) MTLBindingAccess acc;
@property(nonatomic) BOOL depth;
@end
@interface AnaStructMember : MTLStructMember
@property(nonatomic, copy) NSString *n;
@property(nonatomic) NSUInteger off, arg;
@property(nonatomic) MTLDataType type;
@property(nonatomic, strong) MTLType *inner;
@end
#define AS(C, x) ([x isKindOfClass:[C class]] ? (C *)(x) : nil)
@implementation AnaStructType
- (MTLDataType)dataType { return MTLDataTypeStruct; }
- (NSArray<MTLStructMember *> *)members { return _list; }
- (MTLStructMember *)memberByName:(NSString *)n
{
	for (MTLStructMember *m in _list)
		if ([m.name isEqualToString:n]) return m;
	return nil;
}
@end
@implementation AnaArrayType
- (MTLDataType)dataType { return MTLDataTypeArray; }
- (MTLDataType)elementType { return _elem; }
- (NSUInteger)arrayLength { return _n; }
- (NSUInteger)stride { return _step; }
- (NSUInteger)argumentIndexStride { return _argStep; }
- (MTLStructType *)elementStructType { return AS(MTLStructType, _inner); }
- (MTLArrayType *)elementArrayType { return AS(MTLArrayType, _inner); }
- (MTLPointerType *)elementPointerType { return AS(MTLPointerType, _inner); }
- (MTLTextureReferenceType *)elementTextureReferenceType { return AS(MTLTextureReferenceType, _inner); }
@end
@implementation AnaPointerType
- (MTLDataType)dataType { return MTLDataTypePointer; }
- (MTLDataType)elementType { return _elem; }
- (MTLBindingAccess)access { return _acc; }
- (NSUInteger)alignment { return _align; }
- (NSUInteger)dataSize { return _bytes; }
- (BOOL)elementIsArgumentBuffer { return _args; }
- (MTLStructType *)elementStructType { return AS(MTLStructType, _inner); }
- (MTLArrayType *)elementArrayType { return AS(MTLArrayType, _inner); }
@end
@implementation AnaTextureType
- (MTLDataType)dataType { return MTLDataTypeTexture; }
- (MTLDataType)textureDataType { return _data; }
- (MTLTextureType)textureType { return _kind; }
- (MTLBindingAccess)access { return _acc; }
- (BOOL)isDepthTexture { return _depth; }
@end
@implementation AnaStructMember
- (NSString *)name { return _n; }
- (NSUInteger)offset { return _off; }
- (NSUInteger)argumentIndex { return _arg; }
- (MTLDataType)dataType { return _type; }
- (MTLStructType *)structType { return AS(MTLStructType, _inner); }
- (MTLArrayType *)arrayType { return AS(MTLArrayType, _inner); }
- (MTLPointerType *)pointerType { return AS(MTLPointerType, _inner); }
- (MTLTextureReferenceType *)textureReferenceType { return AS(MTLTextureReferenceType, _inner); }
@end

static MTLBindingAccess accessOf(bool read, bool write) { return write ? (read ? MTLBindingAccessReadWrite : MTLBindingAccessWriteOnly) : MTLBindingAccessReadOnly; }

static MTLStructType *structOf(const std::vector<air2spv::StructField> &fields);

// what a buffer or a pointer leads to
static AnaPointerType *pointerOf(const std::string &typeName, const std::vector<air2spv::StructField> &fields, MTLBindingAccess acc, uint32_t align, uint32_t bytes, bool args)
{
	AnaPointerType *p = [AnaPointerType new];
	p.elem = fields.empty() ? dataTypeOf(typeName) : MTLDataTypeStruct;
	p.inner = fields.empty() ? nil : structOf(fields);
	p.acc = acc, p.align = align, p.bytes = bytes, p.args = args;
	return p;
}

static uint32_t argSpan(const std::vector<air2spv::StructField> &fields) // the indices a nested struct takes
{
	uint32_t n = 0;
	for (auto &f : fields)
		n = std::max(n, f.argIndex + (f.kind == 'v' && !f.fields.empty() ? argSpan(f.fields) * std::max(1u, f.arrayLength) : f.argCount));
	return n;
}

static MTLStructType *structOf(const std::vector<air2spv::StructField> &fields)
{
	NSMutableArray *list = [NSMutableArray array];
	for (auto &f : fields) {
		AnaStructMember *m = [AnaStructMember new];
		m.n = @(f.name.c_str());
		m.off = f.offset;
		m.arg = f.argIndex;
		MTLType *inner = nil;
		MTLDataType t = MTLDataTypeStruct;
		uint32_t count = f.arrayLength, stride = f.size;
		switch (f.kind) {
		case 't': {
			const size_t at = f.typeName.rfind("array<", 0) == 0 ? 6 : 0;
			const std::string n = f.typeName.substr(at);
			AnaTextureType *x = [AnaTextureType new];
			MTLTextureType kind;
			MTLDataType data;
			bool depth;
			textureKind(n, kind, data, depth);
			x.kind = kind, x.data = data, x.depth = depth;
			x.acc = n.find("read_write") != std::string::npos ? MTLBindingAccessReadWrite : n.find("write") != std::string::npos ? MTLBindingAccessWriteOnly : MTLBindingAccessReadOnly;
			inner = x, t = MTLDataTypeTexture;
			count = at || f.argCount > 1 ? f.argCount : 0, stride = 0;
			break;
		}
		case 's': t = MTLDataTypeSampler, count = f.argCount > 1 ? f.argCount : 0, stride = 0; break;
		case 'f': t = MTLDataTypeVisibleFunctionTable, count = f.argCount > 1 ? f.argCount : 0, stride = 0; break;
		case 'b':
			t = MTLDataTypePointer;
			inner = pointerOf(f.typeName, f.fields, accessOf(f.read, f.write), f.pointeeAlign, f.pointeeSize, f.pointeeArgs);
			count = f.argCount > 1 ? f.argCount : 0, stride = 0;
			break;
		case 'x': t = MTLDataTypeNone; break;
		default:
			if (f.fields.empty()) t = dataTypeOf(f.typeName);
			else inner = structOf(f.fields);
		}
		if (count) {
			AnaArrayType *a = [AnaArrayType new];
			a.elem = t, a.inner = inner, a.n = count, a.step = stride;
			a.argStep = !f.indexed ? 0 : f.fields.empty() || f.argCount > 1 ? 1 : argSpan(f.fields);
			inner = a, t = MTLDataTypeArray;
		}
		m.type = t;
		m.inner = inner;
		[list addObject:m];
	}
	AnaStructType *st = [AnaStructType new];
	st.list = list;
	return st;
}

@interface AnaBinding : NSObject <MTLBufferBinding, MTLThreadgroupBinding, MTLTextureBinding>
@property(nonatomic, copy) NSString *name;
@property(nonatomic) MTLBindingType type;
@property(nonatomic) MTLBindingAccess access;
@property(nonatomic) NSUInteger index;
@property(nonatomic, getter=isUsed) BOOL used;
@property(nonatomic, getter=isArgument) BOOL argument;
@property(nonatomic) NSUInteger bufferAlignment, bufferDataSize;
@property(nonatomic) MTLDataType bufferDataType;
@property(nonatomic) NSUInteger threadgroupMemoryAlignment, threadgroupMemoryDataSize;
@property(nonatomic) MTLTextureType textureType;
@property(nonatomic) MTLDataType textureDataType;
@property(nonatomic, getter=isDepthTexture) BOOL depthTexture;
@property(nonatomic) NSUInteger arrayLength;
@property(nonatomic, strong) MTLPointerType *bufferPointerType;
@end
@implementation AnaBinding
- (MTLStructType *)bufferStructType { return _bufferPointerType.elementStructType; }
@end

// MTLArgument (deprecated, still read by older clients): the getters answer from a binding
@interface AnaArgument : MTLArgument
@property(nonatomic, strong) AnaBinding *b;
@end
@implementation AnaArgument
- (NSString *)name { return _b.name; }
- (MTLArgumentType)type
{
	switch (_b.type) {
	case MTLBindingTypeThreadgroupMemory: return MTLArgumentTypeThreadgroupMemory;
	case MTLBindingTypeTexture: return MTLArgumentTypeTexture;
	case MTLBindingTypeSampler: return MTLArgumentTypeSampler;
	default: return MTLArgumentTypeBuffer;
	}
}
- (MTLTextureType)textureType { return _b.textureType; }
- (MTLDataType)textureDataType { return _b.textureDataType; }
- (BOOL)isDepthTexture { return _b.depthTexture; }
- (MTLBindingAccess)access { return _b.access; }
- (NSUInteger)index { return _b.index; }
- (BOOL)isActive { return _b.used; }
- (NSUInteger)bufferAlignment { return _b.bufferAlignment; }
- (NSUInteger)bufferDataSize { return _b.bufferDataSize; }
- (MTLDataType)bufferDataType { return _b.bufferDataType; }
- (MTLStructType *)bufferStructType { return _b.bufferStructType; }
- (MTLPointerType *)bufferPointerType { return _b.bufferPointerType; }
- (NSUInteger)threadgroupMemoryAlignment { return _b.threadgroupMemoryAlignment; }
- (NSUInteger)threadgroupMemoryDataSize { return _b.threadgroupMemoryDataSize; }
- (NSUInteger)arrayLength { return _b.arrayLength ? _b.arrayLength : 1; }
@end

static NSArray *argumentsOf(NSArray *bindings);

@interface AnaComputeReflection : MTLComputePipelineReflection
@property(nonatomic, strong) NSArray<id<MTLBinding>> *anaBindings;
@end
@implementation AnaComputeReflection
- (NSArray<id<MTLBinding>> *)bindings { return _anaBindings; }
- (NSArray<MTLArgument *> *)arguments { return argumentsOf(_anaBindings); }
@end

// the texture type and data type from the MSL type name ("texture2d<float, sample>", "depth2d<float>", ...)
static void textureKind(const std::string &n, MTLTextureType &type, MTLDataType &data, bool &depth)
{
	struct { const char *p; MTLTextureType t; } kinds[] = {
		{"texture1d_array", MTLTextureType1DArray}, {"texture1d", MTLTextureType1D}, {"texture2d_ms_array", MTLTextureType2DMultisampleArray},
		{"texture2d_ms", MTLTextureType2DMultisample}, {"texture2d_array", MTLTextureType2DArray}, {"texture2d", MTLTextureType2D},
		{"texture3d", MTLTextureType3D}, {"texturecube_array", MTLTextureTypeCubeArray}, {"texturecube", MTLTextureTypeCube},
		{"texture_buffer", MTLTextureTypeTextureBuffer}, {"depth2d_ms_array", MTLTextureType2DMultisampleArray},
		{"depth2d_ms", MTLTextureType2DMultisample}, {"depth2d_array", MTLTextureType2DArray}, {"depth2d", MTLTextureType2D},
		{"depthcube_array", MTLTextureTypeCubeArray}, {"depthcube", MTLTextureTypeCube}};
	type = MTLTextureType2D;
	for (auto &k : kinds)
		if (n.rfind(k.p, 0) == 0) {
			type = k.t;
			break;
		}
	depth = n.rfind("depth", 0) == 0;
	size_t lt = n.find('<');
	std::string e = lt == std::string::npos ? "float" : n.substr(lt + 1, n.find_first_of(",>", lt) - lt - 1);
	data = e == "half" ? MTLDataTypeHalf : e == "int" ? MTLDataTypeInt : e == "uint" ? MTLDataTypeUInt : e == "short" ? MTLDataTypeShort
	                  : e == "ushort" ? MTLDataTypeUShort : e == "ulong" ? MTLDataTypeULong : MTLDataTypeFloat;
}

// buffers, threadgroup memory, textures and samplers of one function, sorted by type and index
static NSArray *bindingsOf(const air2spv::KernelInfo &info)
{
	NSMutableArray *list = [NSMutableArray array];
	for (auto &ta : info.textures) {
		AnaBinding *b = [AnaBinding new];
		b.name = @(ta.argName.c_str());
		b.type = MTLBindingTypeTexture;
		b.access = ta.access == 2 ? MTLBindingAccessWriteOnly : ta.access == 3 ? MTLBindingAccessReadWrite : MTLBindingAccessReadOnly;
		b.index = ta.index;
		b.used = !ta.unused;
		b.argument = YES;
		b.arrayLength = ta.count;
		MTLTextureType kind;
		MTLDataType data;
		bool depth;
		textureKind(ta.typeName.substr(ta.typeName.rfind("array<", 0) == 0 ? 6 : 0), kind, data, depth);
		b.textureType = kind, b.textureDataType = data, b.depthTexture = depth;
		[list addObject:b];
	}
	for (auto &sa : info.samplers) {
		AnaBinding *b = [AnaBinding new];
		b.name = @(sa.argName.c_str());
		b.type = MTLBindingTypeSampler;
		b.access = MTLBindingAccessReadOnly;
		b.index = sa.index;
		b.used = YES;
		b.argument = YES;
		[list addObject:b];
	}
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
		b.bufferPointerType = pointerOf(ba.typeName, ba.fields, b.access, ba.typeAlign, b.bufferDataSize, ba.argumentBuffer);
		b.bufferDataType = b.bufferPointerType.elementType;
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
	return list;
}

static NSArray *argumentsOf(NSArray *bindings)
{
	NSMutableArray *a = [NSMutableArray array];
	for (AnaBinding *b in bindings) {
		AnaArgument *x = [AnaArgument alloc];
		x.b = b;
		[a addObject:x];
	}
	return a;
}

MTLComputePipelineReflection *anaComputeReflection(const air2spv::KernelInfo &info)
{
	AnaComputeReflection *r = [AnaComputeReflection alloc];
	r.anaBindings = bindingsOf(info);
	return r;
}

@interface AnaRenderReflection : MTLRenderPipelineReflection
@property(nonatomic, strong) NSArray<id<MTLBinding>> *vb, *fb;
@end
@implementation AnaRenderReflection
- (NSArray<id<MTLBinding>> *)vertexBindings { return _vb; }
- (NSArray<id<MTLBinding>> *)fragmentBindings { return _fb; }
- (NSArray<id<MTLBinding>> *)tileBindings { return @[]; }
- (NSArray<id<MTLBinding>> *)objectBindings { return @[]; }
- (NSArray<id<MTLBinding>> *)meshBindings { return @[]; }
- (NSArray<MTLArgument *> *)vertexArguments { return argumentsOf(_vb); }
- (NSArray<MTLArgument *> *)fragmentArguments { return argumentsOf(_fb); }
- (NSArray<MTLArgument *> *)tileArguments { return @[]; }
@end

MTLRenderPipelineReflection *anaRenderReflection(const air2spv::KernelInfo &vs, const air2spv::KernelInfo *fs)
{
	AnaRenderReflection *r = [AnaRenderReflection alloc];
	r.vb = bindingsOf(vs);
	r.fb = fs ? bindingsOf(*fs) : @[];
	return r;
}
