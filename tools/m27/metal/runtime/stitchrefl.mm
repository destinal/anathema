// SPDX-License-Identifier: MIT
// stitchrefl.mm: returnType and arguments of [[stitchable]] functions (MTLFunctionSPI). Metal's own function object asks
// the device's compiler (-[_MTLDevice compiler]) for them, which this device does not have, and answers nil. Core Image
// reads them for every kernel it makes from source text, +[CIKernel kernelWithString:] and its subclasses, without a
// check: a read at address 0 (Preview died on every PNG and JPEG, in ImageKit's IKImageContentView). They are made from
// the function's AIR here. What each object answers was compared with macOS 27.3 (26C62) on Apple's device, for our own
// MSL with every kind of argument: harness/stitchtest.m has the expected values.
#import "runtime.h"
#include <mutex>
#include <objc/runtime.h>

using air2spv::StitchType;

static MTLDataType dataTypeOf(const StitchType &t)
{
	static const struct { const char *name; MTLDataType scalar, matrix; } k[] = {
		{"float", MTLDataTypeFloat, MTLDataTypeFloat2x2}, {"half", MTLDataTypeHalf, MTLDataTypeHalf2x2},
		{"int", MTLDataTypeInt, MTLDataTypeNone}, {"uint", MTLDataTypeUInt, MTLDataTypeNone},
		{"short", MTLDataTypeShort, MTLDataTypeNone}, {"ushort", MTLDataTypeUShort, MTLDataTypeNone},
		{"char", MTLDataTypeChar, MTLDataTypeNone}, {"uchar", MTLDataTypeUChar, MTLDataTypeNone},
		{"long", MTLDataTypeLong, MTLDataTypeNone}, {"ulong", MTLDataTypeULong, MTLDataTypeNone},
		{"bool", MTLDataTypeBool, MTLDataTypeNone}, {"bfloat", MTLDataTypeBFloat, MTLDataTypeNone}};
	switch (t.kind) {
	case StitchType::Struct: return MTLDataTypeStruct;
	case StitchType::Pointer: return MTLDataTypePointer;
	case StitchType::Texture: return MTLDataTypeTexture;
	case StitchType::Sampler: return MTLDataTypeSampler;
	default: break;
	}
	for (auto &e : k) {
		if (t.name != e.name) continue;
		// the enumeration counts up: type, type2, type3, type4; and 2x2, 2x3, 2x4, 3x2 ... 4x4
		if (t.kind == StitchType::Scalar) return e.scalar;
		if (t.kind == StitchType::Vector && t.rows >= 2 && t.rows <= 4) return (MTLDataType)(e.scalar + t.rows - 1);
		if (t.kind == StitchType::Matrix && e.matrix != MTLDataTypeNone && t.columns >= 2 && t.columns <= 4 && t.rows >= 2 && t.rows <= 4)
			return (MTLDataType)(e.matrix + (t.columns - 2) * 3 + t.rows - 2);
	}
	return MTLDataTypeNone;
}

static MTLType *typeObject(const StitchType &t);

@interface AnaStitchType : MTLType { @public MTLDataType _t; } @end
@implementation AnaStitchType
- (MTLDataType)dataType { return _t; }
@end

@interface AnaStitchMember : MTLStructMember { @public NSString *_n; NSUInteger _o; MTLDataType _t; MTLType *_d; } @end
@implementation AnaStitchMember
- (NSString *)name { return _n; }
- (NSUInteger)offset { return _o; }
- (MTLDataType)dataType { return _t; }
- (MTLStructType *)structType { return _t == MTLDataTypeStruct ? (MTLStructType *)_d : nil; }
- (MTLArrayType *)arrayType { return nil; }
- (MTLTextureReferenceType *)textureReferenceType { return _t == MTLDataTypeTexture ? (MTLTextureReferenceType *)_d : nil; }
- (MTLPointerType *)pointerType { return _t == MTLDataTypePointer ? (MTLPointerType *)_d : nil; }
- (NSUInteger)argumentIndex { return 0; }
@end

@interface AnaStitchStruct : MTLStructType { @public NSString *_n; NSArray<MTLStructMember *> *_m; } - (NSString *)typeName; @end
@implementation AnaStitchStruct
- (MTLDataType)dataType { return MTLDataTypeStruct; }
- (NSString *)typeName { return _n; } // MTLStructTypeSPI: how Core Image knows its sample and destination structs
- (NSArray<MTLStructMember *> *)members { return _m; }
- (MTLStructMember *)memberByName:(NSString *)name
{
	for (MTLStructMember *m in _m)
		if ([m.name isEqualToString:name]) return m;
	return nil;
}
@end

@interface AnaStitchPointer : MTLPointerType { @public MTLType *_e; NSUInteger _a, _s; MTLBindingAccess _w; } @end
@implementation AnaStitchPointer
- (MTLDataType)dataType { return MTLDataTypePointer; }
- (MTLDataType)elementType { return _e ? _e.dataType : MTLDataTypeNone; }
- (MTLBindingAccess)access { return _w; }
- (NSUInteger)alignment { return _a; }
- (NSUInteger)dataSize { return _s; }
- (BOOL)elementIsArgumentBuffer { return NO; }
- (MTLStructType *)elementStructType { return self.elementType == MTLDataTypeStruct ? (MTLStructType *)_e : nil; }
- (MTLArrayType *)elementArrayType { return nil; }
@end

static MTLTextureType textureTypeOf(const std::string &n)
{
	static const struct { const char *name; MTLTextureType t; } k[] = {
		{"1d", MTLTextureType1D}, {"1d_array", MTLTextureType1DArray}, {"2d", MTLTextureType2D}, {"2d_array", MTLTextureType2DArray},
		{"2d_ms", MTLTextureType2DMultisample}, {"2d_ms_array", MTLTextureType2DMultisampleArray}, {"3d", MTLTextureType3D},
		{"cube", MTLTextureTypeCube}, {"cube_array", MTLTextureTypeCubeArray}, {"buffer", MTLTextureTypeTextureBuffer}, {"buffer_1d", MTLTextureTypeTextureBuffer}};
	size_t u = n.find('_');
	for (auto &e : k)
		if (u != std::string::npos && n.compare(u + 1, std::string::npos, e.name) == 0) return e.t;
	return MTLTextureType2D;
}

@interface AnaStitchTexture : MTLTextureReferenceType { @public MTLDataType _e; MTLTextureType _t; MTLBindingAccess _w; BOOL _z; } @end
@implementation AnaStitchTexture
- (MTLDataType)dataType { return MTLDataTypeTexture; }
- (MTLDataType)textureDataType { return _e; }
- (MTLTextureType)textureType { return _t; }
- (MTLBindingAccess)access { return _w; }
- (BOOL)isDepthTexture { return _z; }
@end

static MTLType *typeObject(const StitchType &t)
{
	switch (t.kind) {
	case StitchType::Struct: {
		AnaStitchStruct *s = [AnaStitchStruct new];
		NSMutableArray *m = [NSMutableArray array];
		for (auto &f : t.members) {
			AnaStitchMember *x = [AnaStitchMember new];
			x->_n = @(f.name.c_str());
			x->_o = f.offset;
			x->_t = dataTypeOf(f.type);
			x->_d = typeObject(f.type);
			[m addObject:x];
		}
		s->_n = @(t.name.c_str());
		s->_m = m;
		return s;
	}
	case StitchType::Pointer: {
		AnaStitchPointer *p = [AnaStitchPointer new];
		p->_e = typeObject(t.element[0]);
		p->_a = t.element[0].align;
		p->_s = t.element[0].size;
		p->_w = t.addressSpace == 2 ? MTLBindingAccessReadOnly : MTLBindingAccessReadWrite;
		return p;
	}
	case StitchType::Texture: {
		AnaStitchTexture *x = [AnaStitchTexture new];
		x->_e = dataTypeOf(t.element[0]);
		x->_t = textureTypeOf(t.name);
		x->_w = t.access == "write" ? MTLBindingAccessWriteOnly : t.access == "read_write" ? MTLBindingAccessReadWrite : MTLBindingAccessReadOnly;
		x->_z = t.name.rfind("depth", 0) == 0;
		return x;
	}
	case StitchType::Sampler:
	case StitchType::Other: return nil;
	default: {
		AnaStitchType *x = [AnaStitchType new];
		x->_t = dataTypeOf(t);
		return x;
	}
	}
}

@interface AnaStitchArgument : MTLArgument { @public NSString *_n; NSUInteger _k; MTLType *_d; } - (MTLType *)dataTypeDescription; @end
@implementation AnaStitchArgument
- (NSString *)name { return _n; }
- (MTLArgumentType)type { return (MTLArgumentType)_k; }
- (MTLType *)dataTypeDescription { return _d; }
- (MTLBindingAccess)access { return MTLBindingAccessReadOnly; }
- (NSUInteger)index { return 0; }
- (BOOL)isActive { return NO; }
- (NSUInteger)arrayLength { return 0; }
- (MTLTextureType)textureType { return [_d isKindOfClass:AnaStitchTexture.class] ? ((AnaStitchTexture *)_d)->_t : MTLTextureType1D; }
- (MTLDataType)textureDataType { return [_d isKindOfClass:AnaStitchTexture.class] ? ((AnaStitchTexture *)_d)->_e : MTLDataTypeNone; }
- (BOOL)isDepthTexture { return [_d isKindOfClass:AnaStitchTexture.class] && ((AnaStitchTexture *)_d)->_z; }
@end

@interface AnaStitchReflection : NSObject { @public MTLType *_result; NSArray *_args; } @end
@implementation AnaStitchReflection
@end

static AnaStitchReflection *reflectionOf(id<MTLFunction> f)
{
	static char key;
	static std::mutex lock;
	std::lock_guard<std::mutex> g(lock);
	AnaStitchReflection *r = objc_getAssociatedObject(f, &key);
	if (r) return r;
	r = [AnaStitchReflection new];
	NSMutableArray *a = [NSMutableArray array];
	std::vector<uint8_t> air = anaFunctionAIR(f);
	air2spv::StitchInfo info;
	std::string err = "no AIR";
	if (air.empty() || !air2spv::stitchInfo(air.data(), air.size(), f.name.UTF8String, info, err))
		anaLog("arguments of %s: %s", f.name.UTF8String, err.c_str());
	if (info.stitchable) {
		AnaStitchType *v = [AnaStitchType new];
		v->_t = (MTLDataType)61; // void, not in the public enumeration
		r->_result = info.returnsVoid ? v : typeObject(info.result);
	}
	for (auto &x : info.args) {
		AnaStitchArgument *o = [AnaStitchArgument new];
		o->_n = @(x.first.c_str());
		o->_d = typeObject(x.second);
		switch (x.second.kind) { // 18, 28, 29: by value, pointer, struct; also not public
		case StitchType::Texture: o->_k = MTLArgumentTypeTexture; break;
		case StitchType::Sampler: o->_k = MTLArgumentTypeSampler; break;
		case StitchType::Pointer: o->_k = 28; break;
		case StitchType::Struct: o->_k = 29; break;
		default: o->_k = 18;
		}
		[a addObject:o];
	}
	r->_args = a;
	objc_setAssociatedObject(f, &key, r, OBJC_ASSOCIATION_RETAIN);
	return r;
}

void anaHookStitchReflection(void)
{
	static std::once_flag once;
	std::call_once(once, [] {
		Class c = NSClassFromString(@"_MTLFunctionInternal");
		int hooked = 0;
		for (SEL s : {NSSelectorFromString(@"arguments"), NSSelectorFromString(@"returnType")}) {
			Method m = class_getInstanceMethod(c, s);
			if (!m) continue;
			auto old = (id (*)(id, SEL))method_getImplementation(m);
			BOOL args = sel_isEqual(s, NSSelectorFromString(@"arguments"));
			IMP mine = imp_implementationWithBlock(^id(id<MTLFunction> f) {
				if (f.functionType != MTLFunctionTypeVisible || ![f.device isKindOfClass:[AnaDevice class]]) return old(f, s);
				AnaStitchReflection *r = reflectionOf(f);
				return args ? r->_args : r->_result;
			});
			class_replaceMethod(c, s, mine, method_getTypeEncoding(m));
			hooked++;
		}
		anaLog("stitchable functions: %d methods answered from the AIR", hooked);
	});
}
