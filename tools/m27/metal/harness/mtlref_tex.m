// SPDX-License-Identifier: MIT
// mtlref_tex.m: pixel formats, samplers, texture types, levels, views and blits.
#import "mtlref.h"
#import <IOSurface/IOSurface.h>

static NSString *const kSrc = @
"constexpr sampler near(filter::nearest);\n"
"kernel void rd_f(texture2d<float> t [[texture(0)]], device float4 *o [[buffer(0)]], uint2 p [[thread_position_in_grid]]) { o[p.y * 8 + p.x] = t.read(p); }\n"
"kernel void rd_h(texture2d<half> t [[texture(0)]], device float4 *o [[buffer(0)]], uint2 p [[thread_position_in_grid]]) { o[p.y * 8 + p.x] = float4(t.read(p)); }\n"
"kernel void rd_u(texture2d<uint> t [[texture(0)]], device uint4 *o [[buffer(0)]], uint2 p [[thread_position_in_grid]]) { o[p.y * 8 + p.x] = t.read(p); }\n"
"kernel void rd_i(texture2d<int> t [[texture(0)]], device int4 *o [[buffer(0)]], uint2 p [[thread_position_in_grid]]) { o[p.y * 8 + p.x] = t.read(p); }\n"
"kernel void sm_f(texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]], device float4 *o [[buffer(0)]], const device float4 *c [[buffer(1)]], uint i [[thread_position_in_grid]]) {\n"
"  o[i] = t.sample(s, c[i].xy, level(c[i].z)); }\n"
"kernel void sm_u(texture2d<uint> t [[texture(0)]], sampler s [[sampler(0)]], device uint4 *o [[buffer(0)]], const device float4 *c [[buffer(1)]], uint i [[thread_position_in_grid]]) {\n"
"  o[i] = t.sample(s, c[i].xy, level(c[i].z)); }\n"
"kernel void sm_i(texture2d<int> t [[texture(0)]], sampler s [[sampler(0)]], device int4 *o [[buffer(0)]], const device float4 *c [[buffer(1)]], uint i [[thread_position_in_grid]]) {\n"
"  o[i] = t.sample(s, c[i].xy, level(c[i].z)); }\n"
"kernel void sm_nolod(texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]], device float4 *o [[buffer(0)]], const device float4 *c [[buffer(1)]], uint i [[thread_position_in_grid]]) {\n"
"  o[i] = t.sample(s, c[i].xy); }\n"
"kernel void sm_off(texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]], device float4 *o [[buffer(0)]], const device float4 *c [[buffer(1)]], uint i [[thread_position_in_grid]]) {\n"
"  o[i] = t.sample(s, c[i].xy, level(c[i].z), int2(1, -2)) * 1000 + t.sample(s, c[i].xy, level(c[i].z), int2(-8, 7)); }\n"
"kernel void sm_dynoff(texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]], device float4 *o [[buffer(0)]], const device float4 *c [[buffer(1)]], uint i [[thread_position_in_grid]]) {\n"
"  o[i] = t.sample(s, c[i].xy, level(0), int2(i % 5, 3 - int(i % 7))); }\n"
"kernel void sm_grad(texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]], device float4 *o [[buffer(0)]], const device float4 *c [[buffer(1)]], uint i [[thread_position_in_grid]]) {\n"
"  float g = exp2(c[i].z) / 8; o[i] = t.sample(s, c[i].xy, gradient2d(float2(g, 0), float2(0, g / 2))); }\n"
"kernel void sm_gradmin(texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]], device float4 *o [[buffer(0)]], const device float4 *c [[buffer(1)]], uint i [[thread_position_in_grid]]) {\n"
"  float g = exp2(c[i].z) / 8; o[i] = t.sample(s, c[i].xy, gradient2d(float2(g, 0), float2(0, g)), min_lod_clamp(1.0)); }\n"
"kernel void ga_f(texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]], device float4 *o [[buffer(0)]], const device float4 *c [[buffer(1)]], uint i [[thread_position_in_grid]]) {\n"
"  o[i * 4] = t.gather(s, c[i].xy); o[i * 4 + 1] = t.gather(s, c[i].xy, int2(0), component::y); o[i * 4 + 2] = t.gather(s, c[i].xy, int2(1, -1), component::z);\n"
"  o[i * 4 + 3] = t.gather(s, c[i].xy, int2(0), component::w); }\n"
"kernel void ga_u(texture2d<uint> t [[texture(0)]], sampler s [[sampler(0)]], device uint4 *o [[buffer(0)]], const device float4 *c [[buffer(1)]], uint i [[thread_position_in_grid]]) {\n"
"  o[i * 4] = t.gather(s, c[i].xy); o[i * 4 + 1] = t.gather(s, c[i].xy, int2(0), component::y); o[i * 4 + 2] = t.gather(s, c[i].xy, int2(1, -1), component::z);\n"
"  o[i * 4 + 3] = t.gather(s, c[i].xy, int2(0), component::w); }\n"
"kernel void wr_f(texture2d<float, access::write> t [[texture(0)]], const device float4 *c [[buffer(0)]], uint2 p [[thread_position_in_grid]]) { t.write(c[p.y * 8 + p.x], p); }\n"
"kernel void wr_h(texture2d<half, access::write> t [[texture(0)]], const device float4 *c [[buffer(0)]], uint2 p [[thread_position_in_grid]]) { t.write(half4(c[p.y * 8 + p.x]), p); }\n"
"kernel void wr_u(texture2d<uint, access::write> t [[texture(0)]], const device uint4 *c [[buffer(0)]], uint2 p [[thread_position_in_grid]]) { t.write(c[p.y * 8 + p.x], p); }\n"
"kernel void wr_i(texture2d<int, access::write> t [[texture(0)]], const device int4 *c [[buffer(0)]], uint2 p [[thread_position_in_grid]]) { t.write(c[p.y * 8 + p.x], p); }\n";

static NSString *const kDraw = @
"struct V { float4 pos [[position]]; };\n"
"vertex V vs(uint i [[vertex_id]]) { V o; o.pos = float4(float2((i << 1) & 2, i & 2) * 2 - 1, 0, 1); return o; }\n"
"fragment float4 fs_f(V in [[stage_in]], const device float4 *c [[buffer(0)]]) { return c[uint(in.pos.y) * 8 + uint(in.pos.x)]; }\n"
"fragment uint4 fs_u(V in [[stage_in]], const device uint4 *c [[buffer(0)]]) { return c[uint(in.pos.y) * 8 + uint(in.pos.x)]; }\n"
"fragment int4 fs_i(V in [[stage_in]], const device int4 *c [[buffer(0)]]) { return c[uint(in.pos.y) * 8 + uint(in.pos.x)]; }\n";

// 64 colours: ordinary, out of range, rounding edges
static void colours(float *c)
{
	uint32_t x = 99;
	for (int i = 0; i < 256; i++) {
		x = x * 1664525u + 1013904223u;
		c[i] = (float)((x >> 8) % 1000) / 999.f;
	}
	static const float edge[] = {-0.5f, 1.5f, 0.f, 1.f, 0.5f / 255, 1.5f / 255, 0.5f, 0.0031308f, 0.0031f, 0.2140411f, 1e-4f, 100.f, -1.f, -1.5f, 65504.f, 0.7353569f};
	memcpy(c, edge, sizeof edge);
	c[16] = INFINITY; c[17] = -INFINITY; c[18] = 1e6f; c[19] = 1e-8f;
}

static id<MTLSamplerState> samp(MTLSamplerMinMagFilter f, MTLSamplerMipFilter m, MTLSamplerAddressMode a, void (^more)(MTLSamplerDescriptor *))
{
	MTLSamplerDescriptor *d = [MTLSamplerDescriptor new];
	d.minFilter = d.magFilter = f;
	d.mipFilter = m;
	d.sAddressMode = d.tAddressMode = d.rAddressMode = a;
	if (more) more(d);
	return [dev newSamplerStateWithDescriptor:d];
}

static BOOL isInt(char k) { return k == 'u' || k == 'i'; }

static void formats(void)
{
	float sc[36 * 4];
	int nc = 0;
	for (int y = 0; y < 6; y++)
		for (int x = 0; x < 6; x++, nc++) { sc[nc * 4] = -0.1f + x * 0.23f; sc[nc * 4 + 1] = -0.07f + y * 0.21f; sc[nc * 4 + 2] = sc[nc * 4 + 3] = 0; }
	float col[256];
	colours(col);
	uint32_t icol[256];
	for (int i = 0; i < 256; i++) icol[i] = (uint32_t)(i * 2654435761u) >> (i % 4 * 8);
	for (int i = 0; i < 8; i++) icol[i] = (uint32_t[]){0, 127, 128, 255, 256, 65535, 0xffffff80u, 0x80000000u}[i];
	for (int k = 0; k < kNFmts; k++) {
		const struct fmt *f = &kFmts[k];
		BOOL bc = f->kind == 'c';
		if (!begin("fmt.%s", f->name)) continue;
		if (bc && !dev.supportsBCTextureCompression) { note(@"no BC"); continue; }
		const char s = f->kind == 'u' ? 'u' : f->kind == 'i' ? 'i' : 'f';
		id<MTLTexture> t = tex(MTLTextureType2D, f->f, 8, 8, 1, 1, 1, 1, MTLTextureUsageShaderRead);
		if (!t) continue;
		uint8_t raw[64 * 16];
		NSUInteger row = bc ? 2 * f->bytes : 8 * f->bytes;
		fillFmt(f, raw, bc ? 4 : 64, 7 + k);
		put(t, 0, 0, raw, row, 0);
		const char *rt = isInt(f->kind) ? "u32" : bc ? "f32:0.009:0.009" : strstr(f->name, "sRGB") ? "f32:0.002" : "f32:1e-6:1e-6";
		id<MTLBuffer> o = buf(NULL, 64 * 16);
		if (run1(kern(kSrc, [NSString stringWithFormat:@"rd_%c", s]), MTLSizeMake(8, 8, 1), @[ t ], @[], @[ o ])) emit("read", rt, o.contents, 1024);
		if (s == 'f' && run1(kern(kSrc, @"rd_h"), MTLSizeMake(8, 8, 1), @[ t ], @[], @[ o ])) emit("readhalf", bc ? "f32:0.009:0.009" : "f32:0.002:0.001", o.contents, 1024);
		// filtering: nearest for all, linear for what Metal filters (32-bit floats are not on every GPU)
		id<MTLBuffer> cb = buf(sc, sizeof sc), so = buf(NULL, 36 * 16), go = buf(NULL, 36 * 64);
		NSString *sk = [NSString stringWithFormat:@"sm_%c", s];
		if (run1(kern(kSrc, sk), MTLSizeMake(36, 1, 1), @[ t ], @[ samp(0, 0, MTLSamplerAddressModeRepeat, nil) ], @[ so, cb ])) emit("nearest", rt, so.contents, 36 * 16);
		if (s == 'f' && f->kind != 's' && run1(kern(kSrc, sk), MTLSizeMake(36, 1, 1), @[ t ], @[ samp(1, 0, MTLSamplerAddressModeRepeat, nil) ], @[ so, cb ]))
			emit("linear", strstr(f->name, "HDR") || f->kind == 'c' ? "f32:0.02:0.02" : "f32:0.012:0.03", so.contents, 36 * 16);
		if (s != 'i' && run1(kern(kSrc, s == 'f' ? @"ga_f" : @"ga_u"), MTLSizeMake(36, 1, 1), @[ t ], @[ samp(0, 0, MTLSamplerAddressModeRepeat, nil) ], @[ go, cb ]))
			emit("gather", rt, go.contents, 36 * 64);
		if (bc) continue;
		id<MTLBuffer> src = isInt(f->kind) ? buf(icol, sizeof icol) : buf(col, sizeof col);
		if (!strstr(f->name, "RGB9E5") && f->bytes != 2 + 100) {
			id<MTLTexture> w = tex(MTLTextureType2D, f->f, 8, 8, 1, 1, 1, 1, MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite);
			if (w && run1(kern(kSrc, [NSString stringWithFormat:@"wr_%c", s]), MTLSizeMake(8, 8, 1), @[ w ], @[], @[ src ])) {
				memset(raw, 0xee, sizeof raw);
				[w getBytes:raw bytesPerRow:row fromRegion:MTLRegionMake2D(0, 0, 8, 8) mipmapLevel:0];
				emit("write", f->enc, raw, 64 * f->bytes);
			}
		}
		// render targets: values, a clear, blending over a loaded texture
		MTLRenderPipelineDescriptor *pd = [MTLRenderPipelineDescriptor new];
		pd.vertexFunction = [lib(kDraw) newFunctionWithName:@"vs"];
		pd.fragmentFunction = [lib(kDraw) newFunctionWithName:[NSString stringWithFormat:@"fs_%c", s]];
		pd.colorAttachments[0].pixelFormat = f->f;
		for (int bl = 0; bl < (isInt(f->kind) || f->kind == 's' ? 1 : 2); bl++) {
			if (bl) {
				pd.colorAttachments[0].blendingEnabled = YES;
				pd.colorAttachments[0].sourceRGBBlendFactor = MTLBlendFactorSourceAlpha;
				pd.colorAttachments[0].destinationRGBBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
				pd.colorAttachments[0].sourceAlphaBlendFactor = MTLBlendFactorOne;
				pd.colorAttachments[0].destinationAlphaBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
			}
			NSError *e = nil;
			id<MTLRenderPipelineState> p = [dev newRenderPipelineStateWithDescriptor:pd error:&e];
			if (!p) { note(e.localizedDescription); break; }
			for (int clear = 0; clear < (bl ? 1 : 2); clear++) {
				id<MTLTexture> r = tex(MTLTextureType2D, f->f, 8, 8, 1, 1, 1, 1, MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead);
				if (!r) break;
				fillFmt(f, raw, 64, 70 + k);
				put(r, 0, 0, raw, row, 0);
				MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor new];
				rp.colorAttachments[0].texture = r;
				rp.colorAttachments[0].loadAction = clear ? MTLLoadActionClear : MTLLoadActionLoad;
				rp.colorAttachments[0].clearColor = isInt(f->kind) ? MTLClearColorMake(3, 200, 70000, -5) : MTLClearColorMake(0.2, 0.6, 1.7, 0.35);
				id<MTLCommandBuffer> c = [queue commandBuffer];
				id<MTLRenderCommandEncoder> en = [c renderCommandEncoderWithDescriptor:rp];
				if (!clear) {
					[en setRenderPipelineState:p];
					if (bl) { // no infinities or huge values in the blend
						float bc2[256];
						for (int i = 0; i < 256; i++) bc2[i] = fminf(fmaxf(col[i], 0), 1);
						src = buf(bc2, sizeof bc2);
					}
					[en setFragmentBuffer:src offset:0 atIndex:0];
					[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
				}
				[en endEncoding];
				if (!finish(c)) break;
				[r getBytes:raw bytesPerRow:row fromRegion:MTLRegionMake2D(0, 0, 8, 8) mipmapLevel:0];
				char enc[40];
				snprintf(enc, sizeof enc, "%s", f->enc);
				emit(clear ? "clear" : bl ? "blend" : "render", bl && !strncmp(f->enc, "i16", 3) ? "i16:3" : bl && f->kind == 'h' ? "f16:0.002:0.003" : bl && f->kind == 'b' ? "p11:2" : enc, raw, 64 * f->bytes);
			}
		}
	}
}

// an 8x8 RGBA32Float-like texture with four different levels, in RGBA16Float (filterable everywhere)
static id<MTLTexture> mipped(MTLTextureType type, NSUInteger d, NSUInteger layers)
{
	NSUInteger mips = type == MTLTextureType1D || type == MTLTextureType1DArray ? 1 : 4;
	BOOL one = mips == 1, cube = type == MTLTextureTypeCube || type == MTLTextureTypeCubeArray;
	id<MTLTexture> t = tex(type, MTLPixelFormatRGBA16Float, 8, one ? 1 : 8, d, layers, mips, 1, MTLTextureUsageShaderRead | MTLTextureUsagePixelFormatView);
	struct fmt f = {MTLPixelFormatRGBA16Float, "", 8, 'h', 4, ""};
	static __fp16 px[8 * 8 * 8 * 4];
	for (NSUInteger l = 0; l < mips; l++)
		for (NSUInteger s = 0; s < layers * (cube ? 6 : 1); s++) {
			fillFmt(&f, px, 512, (uint32_t)(l * 16 + s + 3));
			for (int i = 0; i < 2048; i++) px[i] += (float)(l * 10);
			NSUInteger w = 8 >> l;
			put(t, l, s, px, w * 8, type == MTLTextureType3D ? w * w * 8 : 0);
		}
	return t;
}

// ASTC: random blocks (legal ones and error blocks) and one-colour ones, by the CPU, by blits from every kind of buffer, mip levels
// whose size is no multiple of the block, parts of a texture. Read texel by texel
static void astcBlocks(uint8_t *p, int n, uint32_t seed)
{
	uint32_t *w = (uint32_t *)p;
	for (int i = 0; i < n * 4; i++) w[i] = seed = seed * 1664525u + 1013904223u, w[i] ^= w[i] >> 15;
	for (int i = 0; i < n; i++) {
		if (i % 4 == 1) w[i * 4] &= ~0x1800u; // one partition
		if (i % 8 == 2) w[i * 4] = 0xfffffdfc, w[i * 4 + 1] = 0xffffffff; // one colour
	}
}
// a surface of 4-byte pixels taken as RGBA32Uint of a quarter of the width (the TV app), read and written
static void surfaceCases(void)
{
	if (!begin("surface.wide")) return;
	IOSurfaceRef sf = IOSurfaceCreate((__bridge CFDictionaryRef)@{(id)kIOSurfaceWidth : @64, (id)kIOSurfaceHeight : @16, (id)kIOSurfaceBytesPerElement : @4, (id)kIOSurfacePixelFormat : @('BGRA')});
	IOSurfaceLock(sf, 0, NULL);
	const size_t bpr = IOSurfaceGetBytesPerRow(sf);
	uint8_t *p = IOSurfaceGetBaseAddress(sf);
	for (int y = 0; y < 16; y++) for (int x = 0; x < 256; x++) p[y * bpr + x] = (uint8_t)(x * 7 + y * 31);
	IOSurfaceUnlock(sf, 0, NULL);
	MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA32Uint width:16 height:16 mipmapped:NO];
	d.usage = MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite;
	id<MTLTexture> t = [dev newTextureWithDescriptor:d iosurface:sf plane:0];
	if (!t) { note(@"no texture"); return; }
	id<MTLBuffer> o = buf(NULL, 16 * 16 * 16);
	id<MTLComputePipelineState> k = kern(@"#include <metal_stdlib>\nusing namespace metal;\nkernel void f(texture2d<uint, access::read_write> t [[texture(0)]], device uint4 *o [[buffer(0)]], uint2 p "
	                                      "[[thread_position_in_grid]]) { uint4 v = t.read(p); o[p.y * 16 + p.x] = v; t.write(v.wzyx ^ p.x, p); }", @"f");
	if (run1(k, MTLSizeMake(16, 16, 1), @[ t ], @[], @[ o ])) {
		emit("read", "u8", o.contents, 4096);
		NSMutableData *m = [NSMutableData data];
		IOSurfaceLock(sf, kIOSurfaceLockReadOnly, NULL);
		for (int y = 0; y < 16; y++) [m appendBytes:p + y * bpr length:256];
		IOSurfaceUnlock(sf, kIOSurfaceLockReadOnly, NULL);
		emit("written", "u8", m.bytes, m.length);
	}
	CFRelease(sf);
}
static void astcRead(const char *part, id<MTLTexture> a, NSUInteger level, NSUInteger slice)
{
	id<MTLTexture> v = [a newTextureViewWithPixelFormat:a.pixelFormat textureType:MTLTextureType2D levels:NSMakeRange(level, 1) slices:NSMakeRange(slice, 1)];
	id<MTLBuffer> o = buf(NULL, v.width * v.height * 16);
	if (run1(kern(@"#include <metal_stdlib>\nusing namespace metal;\nkernel void f(texture2d<float> t [[texture(0)]], device float4 *o [[buffer(0)]], uint2 p "
	              "[[thread_position_in_grid]]) { o[p.y * t.get_width() + p.x] = t.read(p); }", @"f"), MTLSizeMake(v.width, v.height, 1), @[ v ], @[], @[ o ]))
		emit(part, "f32:0.002", o.contents, v.width * v.height * 16);
}
static void astcCases(void)
{
	static const struct { const char *n; MTLPixelFormat f; int w, h; } A[] = {
		{"8x8", MTLPixelFormatASTC_8x8_LDR, 8, 8}, {"8x8.srgb", MTLPixelFormatASTC_8x8_sRGB, 8, 8}, {"4x4", MTLPixelFormatASTC_4x4_LDR, 4, 4}, {"4x4.srgb", MTLPixelFormatASTC_4x4_sRGB, 4, 4},
		{"6x5", MTLPixelFormatASTC_6x5_LDR, 6, 5}, {"10x8", MTLPixelFormatASTC_10x8_LDR, 10, 8}, {"12x12.srgb", MTLPixelFormatASTC_12x12_sRGB, 12, 12}};
	uint8_t bl[64 * 16];
	for (int k = 0; k < 7; k++) {
		if (!begin("astc.%s", A[k].n)) continue;
		id<MTLTexture> a = tex(MTLTextureType2D, A[k].f, 4 * A[k].w, 4 * A[k].h, 1, 1, 1, 1, MTLTextureUsageShaderRead);
		if (!a) { note(@"no texture"); continue; }
		astcBlocks(bl, 16, 7 + k);
		[a replaceRegion:MTLRegionMake2D(0, 0, a.width, a.height) mipmapLevel:0 withBytes:bl bytesPerRow:64];
		astcRead("", a, 0, 0);
	}
	if (begin("astc.part")) { // two blocks in the middle, and the edge of a texture that ends inside a block
		id<MTLTexture> a = tex(MTLTextureType2D, MTLPixelFormatASTC_8x8_LDR, 29, 21, 1, 1, 1, 1, MTLTextureUsageShaderRead);
		if (a) {
			astcBlocks(bl, 64, 99);
			[a replaceRegion:MTLRegionMake2D(0, 0, 29, 21) mipmapLevel:0 withBytes:bl bytesPerRow:64];
			[a replaceRegion:MTLRegionMake2D(8, 8, 16, 8) mipmapLevel:0 withBytes:bl + 512 bytesPerRow:32];
			[a replaceRegion:MTLRegionMake2D(24, 16, 5, 5) mipmapLevel:0 withBytes:bl + 640 bytesPerRow:16];
			astcRead("", a, 0, 0);
		} else note(@"no texture");
	}
	for (int k = 0; k < 4; k++) { // from a shared, a private and a buffer a kernel writes, levels and cube faces; a copy of the texture
		static const char *N[] = {"shared", "private", "gpu", "copy"};
		if (!begin("astc.blit.%s", N[k])) continue;
		id<MTLTexture> a = tex(MTLTextureTypeCube, MTLPixelFormatASTC_8x8_sRGB, 26, 26, 1, 1, 4, 1, MTLTextureUsageShaderRead), a2 = nil;
		if (!a) { note(@"no texture"); continue; }
		astcBlocks(bl, 64, 1234 + k);
		id<MTLBuffer> src = buf(bl, sizeof bl), b = src;
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		if (k == 2) {
			b = buf(NULL, sizeof bl);
			id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
			[e setComputePipelineState:kern(@"#include <metal_stdlib>\nusing namespace metal;\nkernel void f(device const uint4 *a [[buffer(0)]], device uint4 *b [[buffer(1)]], uint i "
			                                 "[[thread_position_in_grid]]) { b[i] = a[i]; }", @"f")];
			[e setBuffer:src offset:0 atIndex:0];
			[e setBuffer:b offset:0 atIndex:1];
			[e dispatchThreads:MTLSizeMake(64, 1, 1) threadsPerThreadgroup:MTLSizeMake(16, 1, 1)];
			[e endEncoding];
		}
		id<MTLBlitCommandEncoder> e = [cb blitCommandEncoder];
		if (k == 1) {
			b = [dev newBufferWithLength:sizeof bl options:MTLResourceStorageModePrivate];
			[e copyFromBuffer:src sourceOffset:0 toBuffer:b destinationOffset:0 size:sizeof bl];
		}
		NSUInteger off = 0;
		for (NSUInteger l = 0; l < 4; l++) { // 26, 13, 6, 3 texels: 4, 2, 1, 1 blocks a side
			NSUInteger w = 26 >> l, n = (w + 7) / 8;
			for (NSUInteger s = 0; s < 6; s += 5) {
				[e copyFromBuffer:b sourceOffset:off sourceBytesPerRow:n * 16 sourceBytesPerImage:n * n * 16 sourceSize:MTLSizeMake(w, w, 1) toTexture:a destinationSlice:s destinationLevel:l
				    destinationOrigin:MTLOriginMake(0, 0, 0)];
				off += n * n * 16;
			}
		}
		if (k == 3) {
			a2 = tex(MTLTextureTypeCube, MTLPixelFormatASTC_8x8_sRGB, 26, 26, 1, 1, 4, 1, MTLTextureUsageShaderRead);
			for (NSUInteger s = 0; s < 6; s += 5)
				[e copyFromTexture:a sourceSlice:s sourceLevel:0 toTexture:a2 destinationSlice:s destinationLevel:0 sliceCount:1 levelCount:4];
		}
		[e endEncoding];
		if (!finish(cb)) continue;
		for (NSUInteger l = 0; l < 4; l++) {
			char p[16];
			snprintf(p, sizeof p, "0.%lu", (unsigned long)l), astcRead(p, a2 ?: a, l, 0);
			snprintf(p, sizeof p, "5.%lu", (unsigned long)l), astcRead(p, a2 ?: a, l, 5);
		}
	}
}

static void samplers(void)
{
	id<MTLTexture> t = mipped(MTLTextureType2D, 1, 1);
	float c[64 * 4];
	for (int i = 0; i < 64; i++) { // positions around and beyond the edges, away from texel borders, at levels -1..4
		c[i * 4] = -1.37f + (float)(i % 8) * 0.517f;
		c[i * 4 + 1] = -1.21f + (float)(i / 8) * 0.471f;
		c[i * 4 + 2] = (float)(i % 11) * 0.46f - 0.6f; // no exact halves: which level they pick is open
		c[i * 4 + 3] = 0;
	}
	id<MTLBuffer> cb = buf(c, sizeof c), o = buf(NULL, 64 * 64);
	static const char *an[] = {"edge", "mirroredge", "repeat", "mirror", "zero", "border"};
	NSArray *ks = @[ @"sm_f", @"sm_nolod", @"sm_off", @"sm_grad", @"sm_gradmin", @"ga_f" ];
	for (int a = 0; a < 6; a++)
		for (int bc = 0; bc < (a == 5 ? 3 : 1); bc++)
			for (int fl = 0; fl < 2; fl++)
				for (int m = 0; m < 3; m++)
					for (NSString *k in ks) {
						if (([k isEqual:@"sm_nolod"] || [k isEqual:@"ga_f"]) && m) continue;
						if (!begin("samp.%s%d.%s.mip%d.%s", an[a], bc, fl ? "lin" : "near", m, k.UTF8String)) continue;
						id s = samp(fl, m, a, ^(MTLSamplerDescriptor *d) { d.borderColor = bc; });
						if (!s) { note(@"no sampler"); continue; }
						BOOL ga = [k isEqual:@"ga_f"], off = [k isEqual:@"sm_off"];
						if (run1(kern(kSrc, k), MTLSizeMake(64, 1, 1), @[ t ], @[ s ], @[ o, cb ]))
							emit("", m == 2 ? (off ? "f32:400" : "f32:0.4") : off ? (fl ? "f32:40" : "f32:0.05") : fl && !ga ? "f32:0.05" : "f32:1e-4", o.contents, ga ? 64 * 64 : 64 * 16);
					}
	// lod clamps, bias on the sampler, pixel coordinates, anisotropy, min/mag split, reduction
	for (int k = 0; k < 12; k++) {
		static const char *n[] = {"lodmin1", "lodmax1", "lod05_15", "pixel.near", "pixel.lin", "aniso4", "minlin_magnear", "minnear_maglin", "lodavg", "red.min", "red.max", "bias1"};
		if (!begin("samp.%s", n[k])) continue;
		id s = samp(k != 3 && k != 7, k == 3 || k == 4 ? 0 : 2, 0, ^(MTLSamplerDescriptor *d) {
			if (k == 0) d.lodMinClamp = 1;
			if (k == 1) d.lodMaxClamp = 1;
			if (k == 2) d.lodMinClamp = 0.5, d.lodMaxClamp = 1.5;
			if (k == 3 || k == 4) d.normalizedCoordinates = NO;
			if (k == 5) d.maxAnisotropy = 4;
			if (k == 6) d.magFilter = MTLSamplerMinMagFilterNearest;
			if (k == 7) d.magFilter = MTLSamplerMinMagFilterLinear;
			if (k == 8) d.lodAverage = YES;
			if ([d respondsToSelector:@selector(reductionMode)]) {
				if (k == 9) d.reductionMode = MTLSamplerReductionModeMinimum;
				if (k == 10) d.reductionMode = MTLSamplerReductionModeMaximum;
				if (k == 11) d.lodBias = 1;
			}
		});
		if (!s) { note(@"no sampler"); continue; }
		id<MTLBuffer> cc = cb;
		if (k == 3 || k == 4) {
			float pc[256];
			for (int i = 0; i < 256; i++) pc[i] = i % 4 > 1 ? 0 : c[i] * 5 + 3;
			cc = buf(pc, sizeof pc);
		}
		for (NSString *kn in k == 3 || k == 4 ? @[ @"sm_f" ] : @[ @"sm_f", @"sm_grad" ])
			if (run1(kern(kSrc, kn), MTLSizeMake(64, 1, 1), @[ t ], @[ s ], @[ o, cc ])) emit(kn.UTF8String, [kn isEqual:@"sm_grad"] ? "f32:0.8" : "f32:0.4", o.contents, 1024);
	}
	if (begin("samp.pixel.onelevel")) { // pixel coordinates on a texture without mipmaps
		id<MTLTexture> one = [t newTextureViewWithPixelFormat:t.pixelFormat textureType:MTLTextureType2D levels:NSMakeRange(0, 1) slices:NSMakeRange(0, 1)];
		float pc[256];
		for (int i = 0; i < 256; i++) pc[i] = i % 4 > 1 ? 0 : c[i] * 5 + 3;
		id s = samp(1, 0, 0, ^(MTLSamplerDescriptor *d) { d.normalizedCoordinates = NO; });
		if (run1(kern(kSrc, @"sm_nolod"), MTLSizeMake(64, 1, 1), @[ one ], @[ s ], @[ o, buf(pc, sizeof pc) ])) emit("", "f32:0.05", o.contents, 1024);
	}
	for (int fl = 0; fl < 2; fl++) // pixel coordinates with texel offsets, on texel corners and centres (MPS's median, blurs, convolutions)
		for (int g = 0; g < 2; g++) {
			if (!begin("samp.pixel.offset.%s%s", fl ? "lin" : "near", g ? ".gather" : "")) continue;
			id<MTLTexture> one = [t newTextureViewWithPixelFormat:t.pixelFormat textureType:MTLTextureType2D levels:NSMakeRange(0, 1) slices:NSMakeRange(0, 1)];
			float pc[256] = {0};
			for (int i = 0; i < 64; i++) pc[i * 4] = i % 8 + (g ? 0.75f : fl ? 0.5f : 0), pc[i * 4 + 1] = i / 8 + (g ? 0.75f : fl ? 0.25f : 0);
			id s = samp(fl, 0, 0, ^(MTLSamplerDescriptor *d) { d.normalizedCoordinates = NO; });
			if (run1(kern(kSrc, g ? @"ga_f" : @"sm_off"), MTLSizeMake(64, 1, 1), @[ one ], @[ s ], @[ o, buf(pc, sizeof pc) ]))
				emit("", g ? "f32:1e-4" : fl ? "f32:40" : "f32:0.05", o.contents, g ? 64 * 64 : 1024);
		}
	astcCases();
	surfaceCases();
	for (int k = 0; k < 3; k++) { // an offset that is only known at run time (MPS's Lanczos)
		if (!begin("samp.dynoffset.%s", k == 0 ? "near" : k == 1 ? "lin" : "pixel")) continue;
		id<MTLTexture> one = [t newTextureViewWithPixelFormat:t.pixelFormat textureType:MTLTextureType2D levels:NSMakeRange(0, 1) slices:NSMakeRange(0, 1)];
		float pc[256] = {0};
		for (int i = 0; i < 64; i++) pc[i * 4] = (i % 8 + 0.5f) / (k < 2 ? one.width : 1), pc[i * 4 + 1] = (i / 8 + 0.25f) / (k < 2 ? one.height : 1);
		id s = samp(k == 1, 0, k == 1 ? 2 : 0, ^(MTLSamplerDescriptor *d) { d.normalizedCoordinates = k < 2; });
		if (run1(kern(kSrc, @"sm_dynoff"), MTLSizeMake(64, 1, 1), @[ one ], @[ s ], @[ o, buf(pc, sizeof pc) ])) emit("", k == 1 ? "f32:0.05" : "f32:1e-4", o.contents, 1024);
	}
	// samplers in the shader
	NSString *cs = @"kernel void k(texture2d<float> t [[texture(0)]], device float4 *o [[buffer(0)]], const device float4 *c [[buffer(1)]], uint i [[thread_position_in_grid]]) {\n"
		"  constexpr sampler a(address::repeat, filter::linear, mip_filter::linear), b(coord::pixel, address::clamp_to_edge, filter::nearest), z(address::clamp_to_zero, filter::nearest),\n"
		"    w(address::clamp_to_border, border_color::opaque_white, filter::linear), l(filter::nearest, mip_filter::nearest, lod_clamp(1.0f, 2.0f)), m(s_address::mirrored_repeat, t_address::repeat, filter::nearest);\n"
		"  o[i * 6] = t.sample(a, c[i].xy, level(c[i].z)); o[i * 6 + 1] = t.sample(b, c[i].xy * 6); o[i * 6 + 2] = t.sample(z, c[i].xy); o[i * 6 + 3] = t.sample(w, c[i].xy);\n"
		"  o[i * 6 + 4] = t.sample(l, c[i].xy, level(c[i].z)); o[i * 6 + 5] = t.sample(m, c[i].xy); }\n";
	if (begin("samp.constexpr")) {
		id<MTLBuffer> oo = buf(NULL, 64 * 96);
		if (run1(kern(cs, @"k"), MTLSizeMake(64, 1, 1), @[ t ], @[], @[ oo, cb ])) emit("", "f32:0.4", oo.contents, 64 * 96);
	}
}

static NSString *const kTypes = @
"#define ARGS sampler s [[sampler(0)]], device float4 *o [[buffer(0)]], const device float4 *c [[buffer(1)]], uint i [[thread_position_in_grid]]\n"
"kernel void t1d(texture1d<float> t [[texture(0)]], ARGS) { o[i * 2] = t.sample(s, c[i].x); o[i * 2 + 1] = t.read(i % 10); }\n"
"kernel void t1da(texture1d_array<float> t [[texture(0)]], ARGS) { o[i * 2] = t.sample(s, c[i].x, i % 6); o[i * 2 + 1] = t.read(i % 8, i % 3); }\n"
"kernel void t2da(texture2d_array<float> t [[texture(0)]], ARGS) { o[i * 2] = t.sample(s, c[i].xy, i % 6, level(c[i].z)); o[i * 2 + 1] = t.read(uint2(i % 4, i / 16), i % 3, 1); }\n"
"kernel void t2dag(texture2d_array<float> t [[texture(0)]], ARGS) { o[i * 2] = t.gather(s, c[i].xy, i % 5); o[i * 2 + 1] = t.sample(s, c[i].xy, 1, level(0), int2(2, 1)); }\n"
"kernel void t3d(texture3d<float> t [[texture(0)]], ARGS) { o[i * 2] = t.sample(s, c[i].xyx + float3(0, 0, .1), level(c[i].z)); o[i * 2 + 1] = t.read(uint3(i % 8, i / 8, i % 5)); }\n"
"kernel void t3do(texture3d<float> t [[texture(0)]], ARGS) { o[i * 2] = t.sample(s, c[i].xyx + float3(0, 0, .1), level(0), int3(1, -1, 2)); o[i * 2 + 1] = t.sample(s, c[i].yxy, gradient3d(float3(.3), float3(.1))); }\n"
"static float3 dir(float4 c, uint i) { return i % 3 == 0 ? float3(c.x, c.y, .9) : i % 3 == 1 ? float3(-.8, c.x, c.y) : float3(c.y, 1.3, c.x); }\n"
"kernel void tcube(texturecube<float> t [[texture(0)]], ARGS) { o[i * 2] = t.sample(s, dir(c[i], i), level(c[i].z)); o[i * 2 + 1] = t.read(uint2(i % 8, i / 8), i % 6); }\n"
"kernel void tcubeg(texturecube<float> t [[texture(0)]], ARGS) { o[i * 2] = t.gather(s, dir(c[i], i)); o[i * 2 + 1] = t.gather(s, dir(c[i], i), component::z); }\n"
"kernel void tcubegr(texturecube<float> t [[texture(0)]], ARGS) { o[i * 2] = t.sample(s, dir(c[i], i), gradientcube(float3(.2, 0, 0), float3(0, .1, 0))); o[i * 2 + 1] = 0; }\n"
"kernel void tcubea(texturecube_array<float> t [[texture(0)]], ARGS) { o[i * 2] = t.sample(s, dir(c[i], i), i % 4, level(c[i].z)); o[i * 2 + 1] = t.read(uint2(i % 4, i / 16), i % 6, i % 2, 1); }\n"
"kernel void q2d(texture2d<float> t [[texture(0)]], device uint *o [[buffer(0)]]) { o[0] = t.get_width(); o[1] = t.get_height(1); o[2] = t.get_num_mip_levels(); o[3] = t.get_width(3); o[4] = t.get_width(9); }\n"
"kernel void q2da(texture2d_array<float> t [[texture(0)]], device uint *o [[buffer(0)]]) { o[0] = t.get_width(2); o[1] = t.get_height(); o[2] = t.get_num_mip_levels(); o[3] = t.get_array_size(); }\n"
"kernel void q3d(texture3d<float> t [[texture(0)]], device uint *o [[buffer(0)]]) { o[0] = t.get_width(1); o[1] = t.get_height(); o[2] = t.get_depth(2); o[3] = t.get_num_mip_levels(); }\n"
"kernel void qca(texturecube_array<float> t [[texture(0)]], device uint *o [[buffer(0)]]) { o[0] = t.get_width(1); o[1] = t.get_height(); o[2] = t.get_array_size(); o[3] = t.get_num_mip_levels(); }\n"
"kernel void oob(texture2d<float> t [[texture(0)]], device float4 *o [[buffer(0)]]) { o[0] = t.read(uint2(8, 0)); o[1] = t.read(uint2(3, 200)); o[2] = t.read(uint2(4, 0), 1); o[3] = t.read(uint2(0), 7); o[4] = t.read(uint2(0xffffffff, 1)); o[5] = t.read(uint2(7, 7)); }\n"
"kernel void ooba(texture2d_array<float> t [[texture(0)]], device float4 *o [[buffer(0)]]) { o[0] = t.read(uint2(1, 0), 3); o[1] = t.read(uint2(1, 0), 77); o[2] = t.read(uint2(1, 0), 2); }\n"
"kernel void unb(texture2d<float> t [[texture(0)]], texture2d<float> u [[texture(1)]], device float4 *o [[buffer(0)]]) { o[0] = u.read(uint2(0)); o[1] = float4(is_null_texture(u), is_null_texture(t), u.get_width(), 0); }\n"
"kernel void w2da(texture2d_array<float, access::write> t [[texture(0)]], uint2 p [[thread_position_in_grid]]) { t.write(float4(p.x, p.y, 7, 1), p, 1); t.write(float4(9, p.x, p.y, 1), p + uint2(4, 0), 2); t.write(float4(5), p, 9); }\n"
"kernel void wlvl(texture2d<float, access::write> t [[texture(0)]], uint2 p [[thread_position_in_grid]]) { t.write(float4(p.x, p.y, 1, 1), p, 1); if (all(p < 2)) t.write(float4(p.x, p.y, 2, 1), p, 2); if (all(p < 4)) t.write(float4(8), p + 4, 0); }\n"
"kernel void w3d(texture3d<float, access::write> t [[texture(0)]], uint2 p [[thread_position_in_grid]]) { t.write(float4(p.x, p.y, 3, 1), uint3(p, 3)); t.write(float4(p.x, p.y, 0, 1), uint3(p, 0)); }\n"
"kernel void w1d(texture1d<float, access::write> t [[texture(0)]], uint2 p [[thread_position_in_grid]]) { t.write(float4(p.x, 5, 3, 1), p.x); }\n"
"kernel void wcube(texturecube<float, access::write> t [[texture(0)]], uint2 p [[thread_position_in_grid]]) { for (uint f = 0; f < 6; f++) t.write(float4(p.x, p.y, f, 1), p, f); }\n"
"kernel void rw(texture2d<float, access::read_write> t [[texture(0)]], uint2 p [[thread_position_in_grid]]) { float4 v = t.read(p); t.write(v * 2, p); t.fence(); t.write(t.read(p) + 1, p); }\n"
"kernel void tbuf(texture_buffer<float> t [[texture(0)]], device float4 *o [[buffer(0)]], uint i [[thread_position_in_grid]]) { o[i] = t.read(i); if (i == 0) o[16] = t.get_width(); }\n"
"kernel void dsm(depth2d<float> t [[texture(0)]], ARGS) { o[i * 2] = float4(t.sample(s, c[i].xy), t.sample(s, c[i].xy, level(1)), t.read(uint2(i % 8, i / 8)), 0); o[i * 2 + 1] = t.gather(s, c[i].xy); }\n"
"kernel void dcmp(depth2d<float> t [[texture(0)]], ARGS) { float r = float(i % 9) / 8 + .01; o[i * 2] = float4(t.sample_compare(s, c[i].xy, r), t.sample_compare(s, c[i].xy, r, level(1)), t.sample_compare(s, c[i].xy, r, level(0), int2(1, 2)), 0); o[i * 2 + 1] = t.gather_compare(s, c[i].xy, r); }\n";

static void types(void)
{
	float c[256];
	for (int i = 0; i < 64; i++) {
		c[i * 4] = -0.37f + (float)(i % 8) * 0.217f;
		c[i * 4 + 1] = -0.21f + (float)(i / 8) * 0.183f;
		c[i * 4 + 2] = (float)(i % 5) * 0.74f;
		c[i * 4 + 3] = 0;
	}
	id<MTLBuffer> cb = buf(c, sizeof c), o = buf(NULL, 2048);
	struct { NSString *k; MTLTextureType t; int d, l; } T[] = {
		{@"t1d", MTLTextureType1D, 1, 1}, {@"t1da", MTLTextureType1DArray, 1, 3}, {@"t2da", MTLTextureType2DArray, 1, 3}, {@"t2dag", MTLTextureType2DArray, 1, 3},
		{@"t3d", MTLTextureType3D, 8, 1}, {@"t3do", MTLTextureType3D, 8, 1}, {@"tcube", MTLTextureTypeCube, 1, 1}, {@"tcubeg", MTLTextureTypeCube, 1, 1},
		{@"tcubegr", MTLTextureTypeCube, 1, 1}, {@"tcubea", MTLTextureTypeCubeArray, 1, 2}};
	for (unsigned k = 0; k < sizeof T / sizeof *T; k++)
		for (int fl = 0; fl < 2; fl++) {
			if (!begin("type.%s.%s", T[k].k.UTF8String, fl ? "lin" : "near")) continue;
			id<MTLTexture> t = mipped(T[k].t, T[k].d, T[k].l);
			if (t && run1(kern(kTypes, T[k].k), MTLSizeMake(64, 1, 1), @[ t ], @[ samp(fl, T[k].t == MTLTextureType1D || T[k].t == MTLTextureType1DArray ? 0 : fl + 1, k & 1 ? 2 : 0, nil) ], @[ o, cb ]))
				emit("", fl ? "f32:0.7" : "f32:1e-4", o.contents, 2048);
		}
	struct { NSString *k; MTLTextureType t; int d, l; } Q[] = {{@"q2d", MTLTextureType2D, 1, 1}, {@"q2da", MTLTextureType2DArray, 1, 3}, {@"q3d", MTLTextureType3D, 8, 1}, {@"qca", MTLTextureTypeCubeArray, 1, 2}};
	for (int k = 0; k < 4; k++) {
		if (!begin("query.%s", Q[k].k.UTF8String)) continue;
		id<MTLTexture> t = mipped(Q[k].t, Q[k].d, Q[k].l);
		id<MTLBuffer> q = buf(NULL, 32);
		if (run1(kern(kTypes, Q[k].k), MTLSizeMake(1, 1, 1), @[ t ], @[], @[ q ])) emit("", "u32", q.contents, 20);
	}
	if (begin("oob.2d") && run1(kern(kTypes, @"oob"), MTLSizeMake(1, 1, 1), @[ mipped(MTLTextureType2D, 1, 1) ], @[], @[ o ])) emit("", "f32:1e-4", o.contents, 96);
	if (begin("oob.2darray") && run1(kern(kTypes, @"ooba"), MTLSizeMake(1, 1, 1), @[ mipped(MTLTextureType2DArray, 1, 3) ], @[], @[ o ])) emit("", "f32:1e-4", o.contents, 48);
	if (begin("oob.unbound") && run1(kern(kTypes, @"unb"), MTLSizeMake(1, 1, 1), @[ mipped(MTLTextureType2D, 1, 1) ], @[], @[ o ])) emit("", "f32:1e-4", o.contents, 32);
	struct { NSString *k; MTLTextureType t; int w, h, d, l, m, slices; } W[] = {
		{@"w2da", MTLTextureType2DArray, 8, 8, 1, 3, 1, 3}, {@"wlvl", MTLTextureType2D, 8, 8, 1, 1, 3, 1}, {@"w3d", MTLTextureType3D, 4, 4, 4, 1, 1, 1},
		{@"w1d", MTLTextureType1D, 8, 1, 1, 1, 1, 1}, {@"wcube", MTLTextureTypeCube, 4, 4, 1, 1, 1, 6}, {@"rw", MTLTextureType2D, 4, 4, 1, 1, 1, 1}};
	for (unsigned k = 0; k < sizeof W / sizeof *W; k++) {
		if (!begin("write.%s", W[k].k.UTF8String)) continue;
		id<MTLTexture> t = tex(W[k].t, [W[k].k isEqual:@"rw"] ? MTLPixelFormatRGBA32Float : MTLPixelFormatRGBA16Float, W[k].w, W[k].h, W[k].d, W[k].l, W[k].m, 1, MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite);
		if (!t) continue;
		int bpp = [W[k].k isEqual:@"rw"] ? 16 : 8;
		float ones[8 * 8 * 8 * 4];
		for (int i = 0; i < 2048; i++) { if (bpp == 16) ones[i] = (float)i / 16; else ((__fp16 *)ones)[i] = 0.5f; }
		for (int l = 0; l < W[k].m; l++)
			for (int s = 0; s < W[k].slices; s++) put(t, l, s, ones, (W[k].w >> l) * bpp, W[k].t == MTLTextureType3D ? W[k].w * W[k].h * bpp : 0);
		if (!run1(kern(kTypes, W[k].k), MTLSizeMake(4, 4, 1), @[ t ], @[], @[])) continue;
		for (int l = 0; l < W[k].m; l++)
			for (int s = 0; s < W[k].slices; s++) {
				char n[32];
				snprintf(n, sizeof n, "l%ds%d", l, s);
				emitTex(n, bpp == 16 ? "f32" : "f16", t, l, s, bpp);
			}
	}
	if (begin("type.tbuf")) {
		uint8_t raw[64];
		for (int i = 0; i < 64; i++) raw[i] = (uint8_t)(i * 37);
		id<MTLBuffer> b = buf(raw, 64), r = buf(NULL, 17 * 16);
		MTLTextureDescriptor *td = [MTLTextureDescriptor textureBufferDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:12 resourceOptions:0 usage:MTLTextureUsageShaderRead];
		id<MTLTexture> t = [b newTextureWithDescriptor:td offset:0 bytesPerRow:64];
		if (!t) note(@"no texture");
		else if (run1(kern(kTypes, @"tbuf"), MTLSizeMake(16, 1, 1), @[ t ], @[], @[ r ])) emit("", "f32:1e-6", r.contents, 17 * 16);
	}
	if (begin("type.linear")) { // a 2D texture over a buffer
		uint8_t raw[256 * 8];
		for (int i = 0; i < 2048; i++) raw[i] = (uint8_t)(i * 37 + i / 256);
		id<MTLBuffer> b = buf(raw, sizeof raw);
		MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm width:8 height:8 mipmapped:NO];
		id<MTLTexture> t = [b newTextureWithDescriptor:td offset:0 bytesPerRow:256];
		if (!t) note(@"no texture");
		else if (run1(kern(kSrc, @"rd_f"), MTLSizeMake(8, 8, 1), @[ t ], @[], @[ o ])) emit("", "f32:1e-6", o.contents, 1024);
	}
	// depth textures: written with a depth-only pass per level, then sampled and compared
	NSString *ds = @"struct V { float4 pos [[position]]; }; struct D { float d [[depth(any)]]; };\n"
		"vertex V vs(uint i [[vertex_id]]) { V o; o.pos = float4(float2((i << 1) & 2, i & 2) * 2 - 1, 0, 1); return o; }\n"
		"fragment D fs(V in [[stage_in]]) { D o; uint2 p = uint2(in.pos.xy); o.d = float((p.x * 5 + p.y * 3) % 9) / 8; return o; }\n";
	for (int f = 0; f < 3; f++) {
		static const MTLPixelFormat pf[] = {MTLPixelFormatDepth32Float, MTLPixelFormatDepth16Unorm, MTLPixelFormatDepth32Float_Stencil8};
		id<MTLTexture> t = nil;
		for (int cmp = -2; cmp < 16; cmp++) {
			if (!begin("depth.%s.%s%d", f == 0 ? "d32" : f == 1 ? "d16" : "d32s8", cmp < 0 ? "sample" : cmp < 8 ? "near" : "lin", cmp < 0 ? cmp + 2 : cmp % 8)) continue;
			if (!t) {
				t = tex(MTLTextureType2D, pf[f], 8, 8, 1, 1, 2, 1, MTLTextureUsageShaderRead | MTLTextureUsageRenderTarget);
				MTLRenderPipelineDescriptor *pd = [MTLRenderPipelineDescriptor new];
				pd.vertexFunction = [lib(ds) newFunctionWithName:@"vs"];
				pd.fragmentFunction = [lib(ds) newFunctionWithName:@"fs"];
				pd.depthAttachmentPixelFormat = pf[f];
				if (f == 2) pd.stencilAttachmentPixelFormat = pf[f];
				NSError *e = nil;
				id<MTLRenderPipelineState> p = [dev newRenderPipelineStateWithDescriptor:pd error:&e];
				if (!p) { note(e.localizedDescription); break; }
				MTLDepthStencilDescriptor *dd = [MTLDepthStencilDescriptor new];
				dd.depthWriteEnabled = YES;
				dd.depthCompareFunction = MTLCompareFunctionAlways;
				for (int l = 0; l < 2; l++) {
					MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor new];
					rp.depthAttachment.texture = t;
					rp.depthAttachment.level = l;
					rp.depthAttachment.loadAction = MTLLoadActionClear;
					rp.depthAttachment.storeAction = MTLStoreActionStore;
					if (f == 2) rp.stencilAttachment.texture = t, rp.stencilAttachment.level = l;
					id<MTLCommandBuffer> c2 = [queue commandBuffer];
					id<MTLRenderCommandEncoder> en = [c2 renderCommandEncoderWithDescriptor:rp];
					[en setRenderPipelineState:p];
					[en setDepthStencilState:[dev newDepthStencilStateWithDescriptor:dd]];
					[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
					[en endEncoding];
					finish(c2);
				}
			}
			id s = samp(cmp < 0 ? cmp + 2 : cmp >= 8, 1, 0, ^(MTLSamplerDescriptor *d) { if (cmp >= 0) d.compareFunction = cmp % 8; });
			if (run1(kern(kTypes, cmp < 0 ? @"dsm" : @"dcmp"), MTLSizeMake(64, 1, 1), @[ t ], @[ s ], @[ o, cb ])) emit("", "f32:0.03", o.contents, 2048);
		}
	}
}

static void viewsAndBlits(void)
{
	uint8_t raw[8 * 8 * 16 * 4];
	id<MTLBuffer> o = buf(NULL, 2048);
	const struct fmt *rgba = NULL;
	for (int k = 0; k < kNFmts; k++) if (kFmts[k].f == MTLPixelFormatRGBA8Unorm) rgba = &kFmts[k];
	fillFmt(rgba, raw, 256, 5);
	struct { const char *n; MTLPixelFormat from, to; char k; } V[] = {
		{"srgb", MTLPixelFormatRGBA8Unorm, MTLPixelFormatRGBA8Unorm_sRGB, 'f'}, {"unsrgb", MTLPixelFormatBGRA8Unorm_sRGB, MTLPixelFormatBGRA8Unorm, 'f'},
		{"r32u", MTLPixelFormatRGBA8Unorm, MTLPixelFormatR32Uint, 'u'}, {"rgba8u", MTLPixelFormatRGBA8Unorm, MTLPixelFormatRGBA8Uint, 'u'},
		{"rg16", MTLPixelFormatRGBA8Uint, MTLPixelFormatRG16Unorm, 'f'}, {"bgraofrgba", MTLPixelFormatRGBA8Unorm, MTLPixelFormatBGRA8Unorm, 'f'}, {"rgb10", MTLPixelFormatR32Uint, MTLPixelFormatRGB10A2Unorm, 'f'}};
	for (unsigned k = 0; k < sizeof V / sizeof *V; k++) {
		if (!begin("view.%s", V[k].n)) continue;
		id<MTLTexture> t = tex(MTLTextureType2D, V[k].from, 8, 8, 1, 1, 1, 1, MTLTextureUsageShaderRead | MTLTextureUsagePixelFormatView);
		put(t, 0, 0, raw, 32, 0);
		id<MTLTexture> v = [t newTextureViewWithPixelFormat:V[k].to];
		if (!v) { note(@"no view"); continue; }
		if (run1(kern(kSrc, V[k].k == 'u' ? @"rd_u" : @"rd_f"), MTLSizeMake(8, 8, 1), @[ v ], @[], @[ o ])) emit("", V[k].k == 'u' ? "u32" : "f32:0.002", o.contents, 1024);
	}
	for (int k = 0; k < 8; k++) {
		if (!begin("view.swizzle%d", k)) continue;
		static const uint8_t sw[8][4] = {{2, 3, 4, 5}, {5, 4, 3, 2}, {0, 1, 2, 3}, {2, 2, 2, 1}, {4, 3, 2, 5}, {3, 0, 5, 1}, {1, 1, 1, 2}, {5, 5, 5, 5}};
		MTLPixelFormat pf = k == 6 ? MTLPixelFormatR8Unorm : k == 7 ? MTLPixelFormatA8Unorm : k == 4 ? MTLPixelFormatBGRA8Unorm : MTLPixelFormatRGBA8Unorm;
		MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:pf width:8 height:8 mipmapped:NO];
		td.usage = MTLTextureUsageShaderRead | MTLTextureUsagePixelFormatView;
		td.swizzle = MTLTextureSwizzleChannelsMake(sw[k][0], sw[k][1], sw[k][2], sw[k][3]);
		id<MTLTexture> t = [dev newTextureWithDescriptor:td];
		if (!t) { note(@"no texture"); continue; }
		put(t, 0, 0, raw, k >= 6 ? 8 : 32, 0);
		if (run1(kern(kSrc, @"rd_f"), MTLSizeMake(8, 8, 1), @[ t ], @[], @[ o ])) emit("read", "f32:1e-6", o.contents, 1024);
		float c[16] = {0.1f, 0.1f, 0, 0, 0.6f, 0.3f, 0, 0, 0.9f, 0.9f, 0, 0, 1.5f, 0.5f, 0, 0};
		if (run1(kern(kSrc, @"ga_f"), MTLSizeMake(4, 1, 1), @[ t ], @[ samp(0, 0, 4, nil) ], @[ o, buf(c, sizeof c) ])) emit("gather", "f32:1e-6", o.contents, 256);
		if (run1(kern(kSrc, @"sm_f"), MTLSizeMake(4, 1, 1), @[ t ], @[ samp(0, 0, 4, nil) ], @[ o, buf(c, sizeof c) ])) emit("zero", "f32:1e-6", o.contents, 64);
		id<MTLTexture> v = [t newTextureViewWithPixelFormat:pf textureType:MTLTextureType2D levels:NSMakeRange(0, 1) slices:NSMakeRange(0, 1) swizzle:MTLTextureSwizzleChannelsMake(5, 2, 3, 1)];
		if (run1(kern(kSrc, @"rd_f"), MTLSizeMake(8, 8, 1), @[ v ], @[], @[ o ])) emit("viewofview", "f32:1e-6", o.contents, 1024);
	}
	// one level of one slice of an array, and an array over a cube
	if (begin("view.levelslice")) {
		id<MTLTexture> t = mipped(MTLTextureType2DArray, 1, 3);
		id<MTLTexture> v = [t newTextureViewWithPixelFormat:t.pixelFormat textureType:MTLTextureType2D levels:NSMakeRange(1, 2) slices:NSMakeRange(2, 1)];
		if (run1(kern(kTypes, @"oob"), MTLSizeMake(1, 1, 1), @[ v ], @[], @[ o ])) emit("", "f32:1e-4", o.contents, 96);
		id<MTLBuffer> q = buf(NULL, 32);
		if (run1(kern(kTypes, @"q2d"), MTLSizeMake(1, 1, 1), @[ v ], @[], @[ q ])) emit("size", "u32", q.contents, 20);
	}
	if (begin("view.cubefaces")) {
		id<MTLTexture> v = [mipped(MTLTextureTypeCube, 1, 1) newTextureViewWithPixelFormat:MTLPixelFormatRGBA16Float textureType:MTLTextureType2DArray levels:NSMakeRange(0, 1) slices:NSMakeRange(2, 3)];
		if (run1(kern(kTypes, @"ooba"), MTLSizeMake(1, 1, 1), @[ v ], @[], @[ o ])) emit("", "f32:1e-4", o.contents, 48);
	}
	struct { MTLPixelFormat f; const char *n, *e; int b, w, h; MTLTextureType t; } G[] = {
		{MTLPixelFormatRGBA8Unorm, "rgba8", "u8:2", 4, 16, 8, MTLTextureType2D}, {MTLPixelFormatRGBA8Unorm_sRGB, "srgb", "u8:3", 4, 16, 16, MTLTextureType2D},
		{MTLPixelFormatRGBA16Float, "rgba16f", "f16:0.02", 8, 13, 7, MTLTextureType2D}, {MTLPixelFormatR8Unorm, "r8odd", "u8:2", 1, 9, 5, MTLTextureType2D},
		{MTLPixelFormatRGBA8Unorm, "3d", "u8:2", 4, 8, 8, MTLTextureType3D}, {MTLPixelFormatRGBA8Unorm, "array", "u8:2", 4, 8, 8, MTLTextureType2DArray}};
	for (unsigned k = 0; k < sizeof G / sizeof *G; k++) {
		if (!begin("mipgen.%s", G[k].n)) continue;
		BOOL v3 = G[k].t == MTLTextureType3D, arr = G[k].t == MTLTextureType2DArray;
		int mips = 0;
		while (MAX(G[k].w, G[k].h) >> mips) mips++;
		id<MTLTexture> t = tex(G[k].t, G[k].f, G[k].w, G[k].h, v3 ? 4 : 1, arr ? 2 : 1, mips, 1, MTLTextureUsageShaderRead | MTLTextureUsageRenderTarget);
		static uint8_t big[16 * 16 * 8 * 4];
		struct fmt ff = {G[k].f, "", G[k].b, G[k].b == 8 ? 'h' : 'f', 4, ""};
		for (int s = 0; s < (arr ? 2 : 1); s++) { fillFmt(&ff, big, 256, 17 + s); put(t, 0, s, big, G[k].w * G[k].b, v3 ? G[k].w * G[k].h * G[k].b : 0); }
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		id<MTLBlitCommandEncoder> e = [cb blitCommandEncoder];
		[e generateMipmapsForTexture:t];
		[e endEncoding];
		if (!finish(cb)) continue;
		for (int l = 1; l < mips; l++)
			for (int s = 0; s < (arr ? 2 : 1); s++) { char n[24]; snprintf(n, sizeof n, "l%ds%d", l, s); emitTex(n, G[k].e, t, l, s, G[k].b); }
	}
	if (begin("blit.copies")) {
		id<MTLTexture> a = tex(MTLTextureType2DArray, MTLPixelFormatRGBA8Unorm, 8, 8, 1, 2, 2, 1, MTLTextureUsageShaderRead), b = tex(MTLTextureType2DArray, MTLPixelFormatRGBA8Unorm, 8, 8, 1, 2, 2, 1, MTLTextureUsageShaderRead);
		for (int s = 0; s < 2; s++) for (int l = 0; l < 2; l++) { put(a, l, s, raw + s * 64 + l * 16, 32 >> l, 0); memset(raw + 2048, 0, 256); put(b, l, s, raw + 2048, 32 >> l, 0); }
		id<MTLBuffer> bb = buf(raw, 1024);
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		id<MTLBlitCommandEncoder> e = [cb blitCommandEncoder];
		[e copyFromTexture:a sourceSlice:1 sourceLevel:0 sourceOrigin:MTLOriginMake(1, 2, 0) sourceSize:MTLSizeMake(3, 4, 1) toTexture:b destinationSlice:0 destinationLevel:0 destinationOrigin:MTLOriginMake(4, 1, 0)];
		[e copyFromBuffer:bb sourceOffset:12 sourceBytesPerRow:20 sourceBytesPerImage:0 sourceSize:MTLSizeMake(3, 2, 1) toTexture:b destinationSlice:1 destinationLevel:1 destinationOrigin:MTLOriginMake(1, 1, 0)];
		[e copyFromTexture:a sourceSlice:0 sourceLevel:1 sourceOrigin:MTLOriginMake(0, 1, 0) sourceSize:MTLSizeMake(4, 2, 1) toBuffer:bb destinationOffset:600 destinationBytesPerRow:24 destinationBytesPerImage:0];
		[e fillBuffer:bb range:NSMakeRange(3, 7) value:0xab];
		[e copyFromBuffer:bb sourceOffset:100 toBuffer:bb destinationOffset:801 size:33];
		[e endEncoding];
		if (finish(cb)) {
			emit("buffer", "u8", bb.contents, 1024);
			for (int s = 0; s < 2; s++) for (int l = 0; l < 2; l++) { char n[24]; snprintf(n, sizeof n, "l%ds%d", l, s); emitTex(n, "u8", b, l, s, 4); }
		}
	}
	if (begin("region.getbytes")) {
		id<MTLTexture> t = tex(MTLTextureType2D, MTLPixelFormatRGBA8Unorm, 8, 8, 1, 1, 1, 1, MTLTextureUsageShaderRead);
		put(t, 0, 0, raw, 32, 0);
		[t replaceRegion:MTLRegionMake2D(2, 3, 3, 2) mipmapLevel:0 withBytes:raw + 500 bytesPerRow:16];
		uint8_t g[256] = {0};
		[t getBytes:g bytesPerRow:40 fromRegion:MTLRegionMake2D(1, 1, 6, 6) mipmapLevel:0];
		emit("", "u8", g, 256);
	}
}

void texGroups(void)
{
	formats();
	samplers();
	types();
	viewsAndBlits();
}
