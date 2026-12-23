// SPDX-License-Identifier: MIT
// argenc.mm: argument encoders. An argument buffer here is what the shader reads (spec 02 §7.5): each texture, sampler
// and pointer member is 8 bytes (gpuResourceID, gpuAddress), constants lie in place, at the offsets of the MSL struct.
// The layout of a function's argument buffer comes from its AIR; of a descriptor list, from Metal's packing of it.
#import "runtime.h"
#import "texture.h"
#include <algorithm>
#include <memory>
#include <mutex>
#include <objc/runtime.h>

struct AnaArgLayout {
	std::vector<air2spv::ArgMember> members;
	uint32_t bytes = 0, align = 16;
};

@interface AnaArgumentEncoder : AnaObject <MTLArgumentEncoder>
@end

@implementation AnaArgumentEncoder {
	std::shared_ptr<AnaArgLayout> _l;
	AnaBuffer *_buf;
	NSUInteger _off;
	NSString *_lab;
}
- (instancetype)initWithDevice:(AnaDevice *)d layout:(std::shared_ptr<AnaArgLayout>)l
{
	if ((self = [super initWithDevice:d])) _l = l;
	return self;
}
- (id<MTLDevice>)device { return self.anaDevice; }
- (NSUInteger)encodedLength { return (_l->bytes + _l->align - 1) / _l->align * _l->align; }
- (NSUInteger)alignment { return _l->align; }
- (void)setArgumentBuffer:(id<MTLBuffer>)b offset:(NSUInteger)o { _buf = (AnaBuffer *)b; _off = o; }
- (void)setArgumentBuffer:(id<MTLBuffer>)b startOffset:(NSUInteger)o arrayElement:(NSUInteger)e { _buf = (AnaBuffer *)b; _off = o + e * self.encodedLength; }

// where the member with [[id(i)]] is in the buffer, nullptr if there is none (or no buffer, or it is private)
- (uint8_t *)at:(NSUInteger)i kind:(char)k member:(const air2spv::ArgMember **)out
{
	uint8_t *base = (uint8_t *)_buf.contents;
	for (auto &m : _l->members)
		if (i >= m.id && i < m.id + m.count) {
			const size_t o = _off + m.offset + (i - m.id) * m.stride;
			if (m.kind != k || !base || o + m.stride > _buf.length) {
				anaLog("argument encoder: index %lu ('%s') is not a %s, or no room for it", (unsigned long)i, m.name.c_str(), k == 't' ? "texture" : k == 's' ? "sampler" : k == 'b' ? "buffer" : k == 'f' ? "function table" : "constant");
				return nullptr;
			}
			if (out) *out = &m;
			return base + o;
		}
	return nullptr;
}
- (void)put:(uint64_t)v at:(NSUInteger)i kind:(char)k
{
	if (uint8_t *p = [self at:i kind:k member:nullptr]) memcpy(p, &v, 8);
}
- (void)setBuffer:(id<MTLBuffer>)b offset:(NSUInteger)o atIndex:(NSUInteger)i { [self put:b ? b.gpuAddress + o : 0 at:i kind:'b']; }
- (void)setBuffers:(const id<MTLBuffer> __unsafe_unretained *)b offsets:(const NSUInteger *)o withRange:(NSRange)r
{
	for (NSUInteger k = 0; k < r.length; k++) [self setBuffer:b[k] offset:o[k] atIndex:r.location + k];
}
- (void)setTexture:(id<MTLTexture>)t atIndex:(NSUInteger)i { [self put:t ? t.gpuResourceID._impl : 0 at:i kind:'t']; }
- (void)setTextures:(const id<MTLTexture> __unsafe_unretained *)t withRange:(NSRange)r
{
	for (NSUInteger k = 0; k < r.length; k++) [self setTexture:t[k] atIndex:r.location + k];
}
- (void)setSamplerState:(id<MTLSamplerState>)s atIndex:(NSUInteger)i { [self put:s ? s.gpuResourceID._impl : 0 at:i kind:'s']; }
- (void)setSamplerStates:(const id<MTLSamplerState> __unsafe_unretained *)s withRange:(NSRange)r
{
	for (NSUInteger k = 0; k < r.length; k++) [self setSamplerState:s[k] atIndex:r.location + k];
}
- (void *)constantDataAtIndex:(NSUInteger)i { return [self at:i kind:'c' member:nullptr]; }
- (id<MTLArgumentEncoder>)newArgumentEncoderForBufferAtIndex:(NSUInteger)i
{
	for (auto &m : _l->members)
		if (i >= m.id && i < m.id + m.count && !m.pointee.empty()) {
			auto l = std::make_shared<AnaArgLayout>();
			l->members = m.pointee;
			l->bytes = m.pointeeSize;
			return [[AnaArgumentEncoder alloc] initWithDevice:self.anaDevice layout:l];
		}
	anaLog("argument encoder: index %lu is not a pointer to an argument buffer", (unsigned long)i);
	return nil;
}
// members this device does not have (function tables, indirect command buffers, acceleration structures): left as they are
- (void)setRenderPipelineState:(id<MTLRenderPipelineState>)p atIndex:(NSUInteger)i {}
- (void)setRenderPipelineStates:(const id<MTLRenderPipelineState> __unsafe_unretained *)p withRange:(NSRange)r {}
- (void)setComputePipelineState:(id<MTLComputePipelineState>)p atIndex:(NSUInteger)i {}
- (void)setComputePipelineStates:(const id<MTLComputePipelineState> __unsafe_unretained *)p withRange:(NSRange)r {}
- (void)setIndirectCommandBuffer:(id<MTLIndirectCommandBuffer>)b atIndex:(NSUInteger)i {}
- (void)setIndirectCommandBuffers:(const id<MTLIndirectCommandBuffer> __unsafe_unretained *)b withRange:(NSRange)r {}
- (void)setAccelerationStructure:(id<MTLAccelerationStructure>)a atIndex:(NSUInteger)i {}
- (void)setVisibleFunctionTable:(id<MTLVisibleFunctionTable>)t atIndex:(NSUInteger)i { [self put:t ? t.gpuResourceID._impl : 0 at:i kind:'f']; }
- (void)setVisibleFunctionTables:(const id<MTLVisibleFunctionTable> __unsafe_unretained *)t withRange:(NSRange)r
{
	for (NSUInteger k = 0; k < r.length; k++) [self setVisibleFunctionTable:t[k] atIndex:r.location + k];
}
- (void)setIntersectionFunctionTable:(id<MTLIntersectionFunctionTable>)t atIndex:(NSUInteger)i {}
- (void)setIntersectionFunctionTables:(const id<MTLIntersectionFunctionTable> __unsafe_unretained *)t withRange:(NSRange)r {}
- (void)setDepthStencilState:(id<MTLDepthStencilState>)s atIndex:(NSUInteger)i {}
- (void)setDepthStencilStates:(const id<MTLDepthStencilState> __unsafe_unretained *)s withRange:(NSRange)r {}
@end

// size and alignment of a constant member (MSL 2.1, 2.2, 2.3); 0 for what an argument buffer does not hold as data
static void dataSize(MTLDataType t, uint32_t &size, uint32_t &align)
{
	struct { MTLDataType first; int n; uint32_t scalar; } vec[] = {{MTLDataTypeFloat, 4, 4}, {MTLDataTypeHalf, 4, 2}, {MTLDataTypeInt, 4, 4}, {MTLDataTypeUInt, 4, 4},
		{MTLDataTypeShort, 4, 2}, {MTLDataTypeUShort, 4, 2}, {MTLDataTypeChar, 4, 1}, {MTLDataTypeUChar, 4, 1}, {MTLDataTypeBool, 4, 1}, {MTLDataTypeLong, 4, 8}, {MTLDataTypeULong, 4, 8}};
	size = align = 0;
	for (auto &v : vec)
		if (t >= v.first && t < v.first + v.n) {
			const uint32_t c = (uint32_t)(t - v.first) + 1;
			size = align = v.scalar * (c == 3 ? 4 : c);
			return;
		}
	for (auto &m : {std::pair{MTLDataTypeFloat2x2, 4u}, {MTLDataTypeHalf2x2, 2u}})
		if (t >= m.first && t < m.first + 9) { // CxR, columns 2..4 of rows 2..4
			const uint32_t cols = (uint32_t)(t - m.first) / 3 + 2, rows = (uint32_t)(t - m.first) % 3 + 2;
			align = m.second * (rows == 3 ? 4 : rows);
			size = align * cols;
			return;
		}
}

id<MTLArgumentEncoder> anaArgumentEncoder(AnaDevice *d, NSArray<MTLArgumentDescriptor *> *args)
{
	auto l = std::make_shared<AnaArgLayout>();
	uint32_t at = 0;
	for (MTLArgumentDescriptor *a in [args sortedArrayUsingComparator:^NSComparisonResult(MTLArgumentDescriptor *x, MTLArgumentDescriptor *y) {
		     return x.index < y.index ? NSOrderedAscending : x.index > y.index ? NSOrderedDescending : NSOrderedSame; }]) {
		air2spv::ArgMember m;
		m.id = (uint32_t)a.index;
		m.count = (uint32_t)std::max<NSUInteger>(1, a.arrayLength);
		uint32_t size = 8, align = 8;
		switch (a.dataType) {
		case MTLDataTypeTexture: m.kind = 't'; break;
		case MTLDataTypeVisibleFunctionTable: m.kind = 'f'; break;
		case MTLDataTypeSampler: m.kind = 's'; break;
		case MTLDataTypePointer: m.kind = 'b'; break;
		default:
			dataSize(a.dataType, size, align);
			m.kind = size ? 'c' : 'x';
			if (!size) size = align = 8; // a handle of a kind this device does not have
		}
		align = std::max(align, (uint32_t)a.constantBlockAlignment);
		at = (at + align - 1) / align * align;
		m.offset = at;
		m.stride = size;
		at += size * m.count;
		l->members.push_back(m);
	}
	l->bytes = at;
	return [[AnaArgumentEncoder alloc] initWithDevice:d layout:l];
}

// SPI that VFX (Weather's sky) uses: an encoder for a struct type of the reflection, by way of a layout object
@interface AnaStructLayout : AnaObject
@end
@implementation AnaStructLayout {
@public
	std::shared_ptr<AnaArgLayout> _l;
}
@end

static void structMembers(MTLStructType *st, uint32_t base, uint32_t id, std::vector<air2spv::ArgMember> &out, int depth = 0)
{
	for (MTLStructMember *sm in st.members) {
		air2spv::ArgMember m;
		m.name = sm.name.UTF8String ?: "";
		m.id = id + (uint32_t)sm.argumentIndex;
		m.offset = base + (uint32_t)sm.offset;
		MTLDataType t = sm.dataType;
		MTLStructType *inner = sm.structType, *pointee = sm.pointerType.elementStructType;
		uint32_t idStep = 1;
		if (MTLArrayType *a = t == MTLDataTypeArray ? sm.arrayType : nil) {
			t = a.elementType;
			m.count = (uint32_t)a.arrayLength;
			m.stride = (uint32_t)a.stride;
			idStep = (uint32_t)std::max<NSUInteger>(1, a.argumentIndexStride);
			inner = a.elementStructType;
			pointee = a.elementPointerType.elementStructType;
		}
		if (t == MTLDataTypeStruct) {
			for (uint32_t k = 0; k < m.count; k++) structMembers(inner, m.offset + k * m.stride, m.id + k * idStep, out, depth);
			continue;
		}
		uint32_t size = 8, align = 8;
		if (t == MTLDataTypeTexture) m.kind = 't';
		else if (t == MTLDataTypeSampler) m.kind = 's';
		else if (t == MTLDataTypeVisibleFunctionTable) m.kind = 'f';
		else if (t == MTLDataTypePointer) {
			m.kind = 'b';
			if (pointee && depth < 4) structMembers(pointee, 0, 0, m.pointee, depth + 1); // (a struct may point to its own kind)
			for (auto &p : m.pointee) m.pointeeSize = std::max(m.pointeeSize, p.offset + p.count * p.stride);
		} else {
			dataSize(t, size, align);
			m.kind = size ? 'c' : 'x';
			if (!size) size = 8;
		}
		if (m.count == 1 || !m.stride) m.stride = size;
		out.push_back(m);
	}
}

id anaStructLayout(AnaDevice *d, MTLStructType *st)
{
	if (![st isKindOfClass:[MTLStructType class]]) return nil;
	AnaStructLayout *o = [[AnaStructLayout alloc] initWithDevice:d];
	o->_l = std::make_shared<AnaArgLayout>();
	structMembers(st, 0, 0, o->_l->members);
	for (auto &m : o->_l->members) o->_l->bytes = std::max<decltype(o->_l->bytes)>(o->_l->bytes, m.offset + m.count * m.stride);
	o->_l->align = 16;
	return o;
}
id<MTLArgumentEncoder> anaLayoutEncoder(AnaDevice *d, id layout)
{
	return [layout isKindOfClass:[AnaStructLayout class]] ? [[AnaArgumentEncoder alloc] initWithDevice:d layout:((AnaStructLayout *)layout)->_l] : nil;
}

// Metal's own function objects make argument encoders from reflection only its compiled GPU binaries carry, and assert
// without it. For functions of our device the layout is read from their AIR instead; other devices keep Metal's.
static id functionEncoder(id<MTLFunction> f, NSUInteger index)
{
	auto l = std::make_shared<AnaArgLayout>();
	std::vector<uint8_t> air = anaFunctionAIR(f);
	std::string err = "no AIR";
	if (air.empty() || !air2spv::argumentLayout(air.data(), air.size(), f.name.UTF8String, (uint32_t)index, l->members, l->bytes, l->align, err)) {
		anaLog("argument encoder of %s: %s", f.name.UTF8String, err.c_str());
		return nil;
	}
	l->align = std::max(l->align, 16u);
	return [[AnaArgumentEncoder alloc] initWithDevice:(AnaDevice *)f.device layout:l];
}

void anaHookArgumentEncoders(void)
{
	static std::once_flag once;
	std::call_once(once, [] {
		Class c = NSClassFromString(@"_MTLFunctionInternal");
		int hooked = 0;
		SEL plain = @selector(newArgumentEncoderWithBufferIndex:), refl = @selector(newArgumentEncoderWithBufferIndex:reflection:);
		if (Method m = class_getInstanceMethod(c, plain)) {
			auto old = (id (*)(id, SEL, NSUInteger))method_getImplementation(m);
			IMP mine = imp_implementationWithBlock(^id(id<MTLFunction> f, NSUInteger i) NS_RETURNS_RETAINED {
				return [f.device isKindOfClass:[AnaDevice class]] ? functionEncoder(f, i) : old(f, plain, i);
			});
			class_replaceMethod(c, plain, mine, method_getTypeEncoding(m));
			hooked++;
		}
		if (Method m = class_getInstanceMethod(c, refl)) {
			auto old = (id (*)(id, SEL, NSUInteger, void *))method_getImplementation(m);
			IMP mine = imp_implementationWithBlock(^id(id<MTLFunction> f, NSUInteger i, void *r) NS_RETURNS_RETAINED {
				if (![f.device isKindOfClass:[AnaDevice class]]) return old(f, refl, i, r);
				if (r) *(void **)r = nullptr; // member reflection: not derived
				return functionEncoder(f, i);
			});
			class_replaceMethod(c, refl, mine, method_getTypeEncoding(m));
			hooked++;
		}
		anaLog("argument encoders: %d function methods answered from the AIR", hooked);
	});
}
