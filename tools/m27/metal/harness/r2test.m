// SPDX-License-Identifier: MIT
// r2test: T2 rendering cases through the public Metal API (spec 06: tier gates T2-G1/G2, shader cases 03-T2-xx),
// each compared with a CPU reference. One PASS/FAIL line per case.
//   r2test [-n FRAMES] [CASE...]      cases: tri, g1, stagein, tex (T2-G3 textures and samplers), surfperf, perf
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#import <IOSurface/IOSurface.h>
#import <QuartzCore/QuartzCore.h>
#include <math.h>

static NSString *const kSource = @"#include <metal_stdlib>\n"
	"using namespace metal;\n"
	"struct VOut { float4 pos [[position]]; float3 color; };\n"
	"vertex VOut tri_vs(uint vid [[vertex_id]], const device packed_float2 *pos [[buffer(0)]], const device packed_float3 *col [[buffer(1)]]) {\n"
	"  VOut o; o.pos = float4(pos[vid], 0.0, 1.0); o.color = col[vid]; return o; }\n"
	"fragment float4 tri_fs(VOut in [[stage_in]]) { return float4(in.color, 1.0); }\n"
	"struct VIn { float2 pos [[attribute(0)]]; float4 color [[attribute(1)]]; };\n"
	"struct VOut2 { float4 pos [[position]]; float4 color [[user(col)]]; };\n"
	"vertex VOut2 stagein_vs(VIn in [[stage_in]], constant float &z [[buffer(2)]]) { VOut2 o; o.pos = float4(in.pos, z, 1.0); o.color = in.color; return o; }\n"
	"fragment float4 stagein_fs(VOut2 in [[stage_in]]) { return in.color; }\n";

// textures and samplers (T2-G3, 03-T2 texture cases): kernels write what they read/sample into out[]
static NSString *const kTexSource = @"#include <metal_stdlib>\n"
	"using namespace metal;\n"
	"kernel void k_write(texture2d<float, access::write> t [[texture(0)]], uint2 g [[thread_position_in_grid]]) {\n"
	"  t.write(float4(float(g.x) / 255.0, float(g.y) / 255.0, 0.5, 1.0), g); }\n"
	"kernel void k_read(texture2d<float, access::read> t [[texture(0)]], device float4 *out [[buffer(0)]], uint2 g [[thread_position_in_grid]]) {\n"
	"  out[g.y * 16 + g.x] = t.read(g); }\n"
	"kernel void k_readu(texture2d<uint, access::read> t [[texture(0)]], device uint4 *out [[buffer(0)]], uint2 g [[thread_position_in_grid]]) {\n"
	"  out[g.y * 4 + g.x] = t.read(g); }\n"
	"kernel void k_query(texture2d<float> t [[texture(0)]], texture2d<float, access::write> w [[texture(1)]], texture2d<float> n [[texture(2)]],\n"
	"                    device uint *out [[buffer(0)]]) {\n"
	"  out[0] = t.get_width(); out[1] = t.get_height(); out[2] = t.get_num_mip_levels(); out[3] = t.get_width(1); out[4] = t.get_height(2);\n"
	"  out[5] = w.get_width(); out[6] = w.get_height(); out[7] = is_null_texture(n) ? 1 : 0; out[8] = is_null_texture(t) ? 1 : 0; }\n"
	"kernel void k_sample(texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]], const device float2 *uv [[buffer(1)]],\n"
	"                     constant float &lod [[buffer(2)]], device float4 *out [[buffer(0)]], uint i [[thread_position_in_grid]]) {\n"
	"  out[i] = t.sample(s, uv[i], level(lod)); }\n"
	"kernel void k_csample(texture2d<float> t [[texture(0)]], const device float2 *uv [[buffer(1)]], device float4 *out [[buffer(0)]],\n"
	"                      uint i [[thread_position_in_grid]]) {\n"
	"  constexpr sampler lin(filter::linear, address::clamp_to_edge);\n"
	"  constexpr sampler pix(coord::pixel, filter::nearest);\n"
	"  constexpr sampler rep(filter::nearest, address::repeat);\n"
	"  out[3 * i] = t.sample(lin, uv[i], level(0)); out[3 * i + 1] = t.sample(pix, uv[i] * 16.0, level(0)); out[3 * i + 2] = t.sample(rep, uv[i] + 1.0, level(0)); }\n"
	"kernel void k_gather(texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]], device float4 *out [[buffer(0)]]) {\n"
	"  out[0] = t.gather(s, float2(0.5, 0.5)); out[1] = t.gather(s, float2(0.5, 0.5), int2(0), component::y); }\n"
	"kernel void k_compare(depth2d<float> d [[texture(0)]], sampler s [[sampler(0)]], device float *out [[buffer(0)]], uint i [[thread_position_in_grid]]) {\n"
	"  float2 uv = float2((float(i % 4) + 0.5) / 4.0, 0.5); out[i] = d.sample_compare(s, uv, 0.5, level(0)); out[4 + i] = d.read(uint2(i % 4, 0)); }\n"
	"kernel void k_rw(texture2d<float, access::read_write> t [[texture(0)]], uint2 g [[thread_position_in_grid]]) {\n"
	"  float4 v = t.read(g); t.write(v * 0.5, g); }\n"
	"kernel void k_array(texture2d_array<float> a [[texture(0)]], texture3d<float> v [[texture(1)]], texturecube<float> c [[texture(2)]],\n"
	"                    sampler s [[sampler(0)]], device float4 *out [[buffer(0)]]) {\n"
	"  out[0] = a.sample(s, float2(0.5), 1, level(0)); out[1] = a.read(uint2(0), 2); out[2] = v.sample(s, float3(0.5, 0.5, 0.75), level(0));\n"
	"  out[3] = v.read(uint3(0, 0, 1)); out[4] = c.sample(s, float3(1, 0, 0), level(0)); out[5] = c.sample(s, float3(0, 0, -1), level(0)); }\n"
	"kernel void k_half(texture2d<half, access::read> t [[texture(0)]], texture2d<half, access::write> w [[texture(1)]], device half4 *out [[buffer(0)]]) {\n"
	"  out[0] = t.read(uint2(1, 0)); w.write(half4(0.25h, 0.5h, 0.75h, 1.0h), uint2(0)); }\n"
	"struct QOut { float4 pos [[position]]; float2 uv; };\n"
	"vertex QOut quad_vs(uint vid [[vertex_id]]) { float2 p = float2((vid << 1) & 2, vid & 2); QOut o;\n"
	"  o.pos = float4(p * 2.0 - 1.0, 0.0, 1.0); o.uv = float2(p.x, 1.0 - p.y); return o; }\n"
	"fragment float4 quad_fs(QOut in [[stage_in]], texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]]) { return t.sample(s, in.uv); }\n"
	"fragment float4 quad_level_fs(QOut in [[stage_in]], texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]]) { return t.sample(s, in.uv, level(1)); }\n"
	"fragment float4 quad_bias_fs(QOut in [[stage_in]], texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]]) { return t.sample(s, in.uv, bias(1)); }\n";

static id<MTLDevice> dev;
static id<MTLCommandQueue> queue;
static id<MTLLibrary> lib;
static int passes, fails;

static void result(const char *name, BOOL ok, NSString *fmt, ...) NS_FORMAT_FUNCTION(3, 4);
static void result(const char *name, BOOL ok, NSString *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	NSString *s = [[NSString alloc] initWithFormat:fmt arguments:ap];
	va_end(ap);
	printf("%s %s %s\n", ok ? "PASS" : "FAIL", name, s.UTF8String);
	fflush(stdout);
	if (ok) passes++; else fails++;
}

static id<MTLRenderPipelineState> pipeline(NSString *vs, NSString *fs, MTLPixelFormat f, MTLVertexDescriptor *vd, NSUInteger samples,
                                           MTLPixelFormat depth)
{
	MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
	d.vertexFunction = [lib newFunctionWithName:vs];
	d.fragmentFunction = [lib newFunctionWithName:fs];
	d.colorAttachments[0].pixelFormat = f;
	d.vertexDescriptor = vd;
	d.rasterSampleCount = samples;
	d.depthAttachmentPixelFormat = depth;
	if (depth == MTLPixelFormatDepth32Float_Stencil8) d.stencilAttachmentPixelFormat = depth;
	NSError *e = nil;
	id<MTLRenderPipelineState> p = [dev newRenderPipelineStateWithDescriptor:d error:&e];
	if (!p) printf("pipeline %s/%s: %s\n", vs.UTF8String, fs.UTF8String, e.description.UTF8String);
	return p;
}

// the reference: Metal NDC -> window (y down), pixel centres, top-left fill rule for edge pixels
struct Tri { float x[3], y[3], c[3][4]; };
static void toWindow(const float *ndc, int W, int H, struct Tri *t)
{
	for (int i = 0; i < 3; i++) {
		t->x[i] = (ndc[2 * i] + 1) / 2 * W;
		t->y[i] = (1 - ndc[2 * i + 1]) / 2 * H;
	}
}
// coverage with the top-left rule (D3D/Metal/Vulkan): an edge owns its pixels if it is a top or left edge
static int covered(const struct Tri *t, float px, float py, float l[3])
{
	float area = (t->x[1] - t->x[0]) * (t->y[2] - t->y[0]) - (t->x[2] - t->x[0]) * (t->y[1] - t->y[0]);
	float s = area < 0 ? -1 : 1;
	for (int i = 0; i < 3; i++) {
		int j = (i + 1) % 3, k = (i + 2) % 3;
		// edge j->k, barycentric weight of vertex i
		float e = ((t->x[k] - t->x[j]) * (py - t->y[j]) - (t->y[k] - t->y[j]) * (px - t->x[j])) * s;
		l[i] = e / fabsf(area);
		if (e < 0) return 0;
		if (e == 0) {
			float dx = (t->x[k] - t->x[j]) * s, dy = (t->y[k] - t->y[j]) * s;
			int topLeft = (dy == 0 && dx < 0) || dy > 0; // window y down, clockwise in window space
			if (!topLeft) return 0;
		}
	}
	return 1;
}

static int checkTriangle(const uint8_t *px, NSUInteger W, NSUInteger H, NSUInteger pitch, BOOL bgra, const float *ndc, const float *col,
                         float clear[4], int *edgeBad, int *checked)
{
	struct Tri t;
	toWindow(ndc, (int)W, (int)H, &t);
	int bad = 0;
	*edgeBad = 0;
	*checked = 0;
	for (NSUInteger y = 0; y < H; y++)
		for (NSUInteger x = 0; x < W; x++) {
			float l[3];
			int in = covered(&t, x + 0.5f, y + 0.5f, l);
			float e[4];
			if (in) {
				for (int ch = 0; ch < 3; ch++) e[ch] = l[0] * col[ch] + l[1] * col[3 + ch] + l[2] * col[6 + ch];
				e[3] = 1;
			} else
				for (int ch = 0; ch < 4; ch++) e[ch] = clear[ch];
			const uint8_t *p = px + y * pitch + x * 4;
			uint8_t v[4] = {p[0], p[1], p[2], p[3]};
			if (bgra) { v[0] = p[2]; v[2] = p[0]; }
			BOOL wrong = NO;
			for (int ch = 0; ch < 4; ch++) {
				float want = e[ch] * 255;
				// clear colour exact; interior within 1/255 (+ rounding of the reference)
				if (fabsf(v[ch] - want) > (in ? 1.5f : 0.5f)) wrong = YES;
			}
			// the edge test: is the pixel's coverage the same as the reference's?
			BOOL drawn = !(v[0] == (uint8_t)(clear[0] * 255 + 0.5f) && v[1] == (uint8_t)(clear[1] * 255 + 0.5f) && v[2] == (uint8_t)(clear[2] * 255 + 0.5f));
			if (drawn != (BOOL)in) (*edgeBad)++;
			(*checked)++;
			if (wrong) {
				if (bad < 4) printf("  pixel (%lu,%lu): %d %d %d %d want %.1f %.1f %.1f %.1f\n", (unsigned long)x, (unsigned long)y, v[0], v[1], v[2], v[3],
				                    e[0] * 255, e[1] * 255, e[2] * 255, e[3] * 255);
				bad++;
			}
		}
	return bad;
}

static const float kPos[6] = {-0.8f, -0.8f, 0.8f, -0.8f, 0.0f, 0.8f};
static const float kCol[9] = {1, 0, 0, 0, 1, 0, 0, 0, 1};

static void drawTri(id<MTLTexture> target, MTLClearColor cc, id<MTLRenderPipelineState> p)
{
	MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
	rp.colorAttachments[0].texture = target;
	rp.colorAttachments[0].loadAction = MTLLoadActionClear;
	rp.colorAttachments[0].storeAction = MTLStoreActionStore;
	rp.colorAttachments[0].clearColor = cc;
	id<MTLCommandBuffer> cb = [queue commandBuffer];
	id<MTLRenderCommandEncoder> e = [cb renderCommandEncoderWithDescriptor:rp];
	[e setRenderPipelineState:p];
	[e setVertexBytes:kPos length:sizeof kPos atIndex:0];
	[e setVertexBytes:kCol length:sizeof kCol atIndex:1];
	[e drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
	[e endEncoding];
	[cb commit];
	[cb waitUntilCompleted];
	if (cb.status != MTLCommandBufferStatusCompleted) printf("  command buffer status %ld\n", (long)cb.status);
}

static BOOL want(NSSet *only, NSString *n) { return !only.count || [only containsObject:n]; }

static id<MTLLibrary> texLib;
static id<MTLComputePipelineState> kernelNamed(NSString *n)
{
	NSError *e = nil;
	id<MTLFunction> f = [texLib newFunctionWithName:n];
	id<MTLComputePipelineState> p = f ? [dev newComputePipelineStateWithFunction:f error:&e] : nil;
	if (!p) printf("  kernel %s: %s\n", n.UTF8String, f ? e.description.UTF8String : "not in the library");
	return p;
}
static id<MTLTexture> tex2d(MTLPixelFormat f, NSUInteger w, NSUInteger h, BOOL mip, MTLTextureUsage u)
{
	MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:f width:w height:h mipmapped:mip];
	td.usage = u;
	return [dev newTextureWithDescriptor:td];
}
// one dispatch of `threads` (1D or 2D) with textures, samplers and buffers bound in order
static BOOL runKernel(id<MTLComputePipelineState> p, MTLSize threads, NSArray *textures, NSArray *samplers, NSArray *buffers)
{
	if (!p) return NO;
	id<MTLCommandBuffer> cb = [queue commandBuffer];
	id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
	[e setComputePipelineState:p];
	for (NSUInteger i = 0; i < textures.count; i++) [e setTexture:textures[i] == [NSNull null] ? nil : textures[i] atIndex:i];
	for (NSUInteger i = 0; i < samplers.count; i++) [e setSamplerState:samplers[i] atIndex:i];
	for (NSUInteger i = 0; i < buffers.count; i++) [e setBuffer:buffers[i] offset:0 atIndex:i];
	[e dispatchThreads:threads threadsPerThreadgroup:MTLSizeMake(MIN(threads.width, 16), MIN(threads.height, 16), 1)];
	[e endEncoding];
	[cb commit];
	[cb waitUntilCompleted];
	if (cb.status != MTLCommandBufferStatusCompleted) printf("  command buffer status %ld %s\n", (long)cb.status, cb.error.description.UTF8String);
	return cb.status == MTLCommandBufferStatusCompleted;
}
static id<MTLSamplerState> samplerWith(MTLSamplerMinMagFilter f, MTLSamplerMipFilter mip, MTLSamplerAddressMode a, MTLCompareFunction c, float lodMin)
{
	MTLSamplerDescriptor *d = [MTLSamplerDescriptor new];
	d.minFilter = d.magFilter = f;
	d.mipFilter = mip;
	d.sAddressMode = d.tAddressMode = d.rAddressMode = a;
	d.compareFunction = c;
	d.lodMinClamp = lodMin;
	return [dev newSamplerStateWithDescriptor:d];
}
static BOOL near4(const float *v, float a, float b, float c, float d, float tol)
{
	return fabsf(v[0] - a) <= tol && fabsf(v[1] - b) <= tol && fabsf(v[2] - c) <= tol && fabsf(v[3] - d) <= tol;
}
// a texture whose every level is filled with one RGBA8 colour per level (colours[level])
static void fillLevels(id<MTLTexture> t, const uint8_t (*colours)[4])
{
	for (NSUInteger l = 0; l < t.mipmapLevelCount; l++) {
		NSUInteger w = MAX(1, t.width >> l), h = MAX(1, t.height >> l);
		NSMutableData *d = [NSMutableData dataWithLength:w * h * 4];
		uint8_t *p = d.mutableBytes;
		for (NSUInteger i = 0; i < w * h; i++) memcpy(p + 4 * i, colours[l], 4);
		[t replaceRegion:MTLRegionMake2D(0, 0, w, h) mipmapLevel:l withBytes:p bytesPerRow:w * 4];
	}
}

static void textureCases(void)
{
	NSError *e = nil;
	texLib = [dev newLibraryWithSource:kTexSource options:[MTLCompileOptions new] error:&e];
	if (!texLib) {
		result("tex", NO, @"library: %@", e);
		return;
	}
	MTLTextureUsage rw = MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite;
	// write: a kernel writes every texel; getBytes reads back (03-T1-24 shape)
	{
		id<MTLTexture> t = tex2d(MTLPixelFormatRGBA8Unorm, 16, 16, NO, rw);
		BOOL ok = runKernel(kernelNamed(@"k_write"), MTLSizeMake(16, 16, 1), @[t], @[], @[]);
		uint8_t px[16 * 16 * 4];
		[t getBytes:px bytesPerRow:64 fromRegion:MTLRegionMake2D(0, 0, 16, 16) mipmapLevel:0];
		int bad = 0;
		for (int y = 0; y < 16; y++)
			for (int x = 0; x < 16; x++) {
				const uint8_t *p = px + (y * 16 + x) * 4;
				if (p[0] != x || p[1] != y || p[2] != 128 || p[3] != 255) bad++;
			}
		result("tex-write", ok && !bad, @"RGBA8 16x16 shader write: %d texels wrong", bad);
	}
	// read: float (RGBA8 normalized) and uint (RGBA32Uint) textures through access::read
	{
		id<MTLTexture> t = tex2d(MTLPixelFormatRGBA8Unorm, 16, 16, NO, MTLTextureUsageShaderRead);
		uint8_t px[16 * 16 * 4];
		for (int i = 0; i < 16 * 16 * 4; i++) px[i] = (uint8_t)(i * 7);
		[t replaceRegion:MTLRegionMake2D(0, 0, 16, 16) mipmapLevel:0 withBytes:px bytesPerRow:64];
		id<MTLBuffer> out = [dev newBufferWithLength:16 * 16 * 16 options:MTLResourceStorageModeShared];
		BOOL ok = runKernel(kernelNamed(@"k_read"), MTLSizeMake(16, 16, 1), @[t], @[], @[out]);
		const float *o = out.contents;
		int bad = 0;
		for (int i = 0; i < 16 * 16 * 4; i++)
			if (fabsf(o[i] - px[i] / 255.0f) > 1e-6f) bad++;
		id<MTLTexture> u = tex2d(MTLPixelFormatRGBA32Uint, 4, 4, NO, MTLTextureUsageShaderRead);
		uint32_t ux[64];
		for (int i = 0; i < 64; i++) ux[i] = 0x80000000u + i * 12345u;
		[u replaceRegion:MTLRegionMake2D(0, 0, 4, 4) mipmapLevel:0 withBytes:ux bytesPerRow:64];
		id<MTLBuffer> uo = [dev newBufferWithLength:256 options:MTLResourceStorageModeShared];
		ok = runKernel(kernelNamed(@"k_readu"), MTLSizeMake(4, 4, 1), @[u], @[], @[uo]) && ok;
		int ubad = memcmp(uo.contents, ux, 256) != 0;
		result("tex-read", ok && !bad && !ubad, @"RGBA8 read %d of 1024 components wrong; RGBA32Uint %s", bad, ubad ? "differs" : "exact");
	}
	// size queries and null textures (03 §10.4, §10.5)
	{
		id<MTLTexture> t = tex2d(MTLPixelFormatRGBA8Unorm, 64, 32, YES, MTLTextureUsageShaderRead);
		id<MTLTexture> w = tex2d(MTLPixelFormatRGBA8Unorm, 24, 8, NO, MTLTextureUsageShaderWrite);
		id<MTLBuffer> out = [dev newBufferWithLength:64 options:MTLResourceStorageModeShared];
		BOOL ok = runKernel(kernelNamed(@"k_query"), MTLSizeMake(1, 1, 1), @[t, w, [NSNull null]], @[], @[out]);
		const uint32_t *o = out.contents;
		uint32_t want[9] = {64, 32, 7, 32, 8, 24, 8, 1, 0};
		ok = ok && !memcmp(o, want, sizeof want);
		result("tex-query", ok, @"width %u height %u levels %u w(1) %u h(2) %u write-only %ux%u null %u/%u", o[0], o[1], o[2], o[3], o[4], o[5], o[6],
		       o[7], o[8]);
	}
	// sampling: nearest and linear, explicit level, and the clamps that explicit levels ignore (03 §10.6)
	{
		id<MTLTexture> t = tex2d(MTLPixelFormatRGBA8Unorm, 2, 2, YES, MTLTextureUsageShaderRead);
		uint8_t l0[16] = {0, 0, 0, 255, 255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255}, l1[4] = {10, 20, 30, 40};
		[t replaceRegion:MTLRegionMake2D(0, 0, 2, 2) mipmapLevel:0 withBytes:l0 bytesPerRow:8];
		[t replaceRegion:MTLRegionMake2D(0, 0, 1, 1) mipmapLevel:1 withBytes:l1 bytesPerRow:4];
		float uv[8] = {0.25f, 0.25f, 0.75f, 0.25f, 0.5f, 0.5f, 0.25f, 0.75f};
		id<MTLBuffer> ub = [dev newBufferWithBytes:uv length:sizeof uv options:MTLResourceStorageModeShared];
		id<MTLBuffer> out = [dev newBufferWithLength:4 * 16 options:MTLResourceStorageModeShared];
		float lod = 0;
		id<MTLBuffer> lb = [dev newBufferWithBytes:&lod length:4 options:MTLResourceStorageModeShared];
		id<MTLSamplerState> nearest = samplerWith(MTLSamplerMinMagFilterNearest, MTLSamplerMipFilterNearest, MTLSamplerAddressModeClampToEdge, MTLCompareFunctionNever, 0);
		id<MTLSamplerState> linear = samplerWith(MTLSamplerMinMagFilterLinear, MTLSamplerMipFilterNearest, MTLSamplerAddressModeClampToEdge, MTLCompareFunctionNever, 0);
		id<MTLSamplerState> clamped = samplerWith(MTLSamplerMinMagFilterNearest, MTLSamplerMipFilterNearest, MTLSamplerAddressModeClampToEdge, MTLCompareFunctionNever, 1);
		id<MTLComputePipelineState> k = kernelNamed(@"k_sample");
		const float *o = out.contents;
		BOOL ok = runKernel(k, MTLSizeMake(4, 1, 1), @[t], @[nearest], @[out, ub, lb]);
		BOOL nOK = near4(o, 0, 0, 0, 1, 1e-6f) && near4(o + 4, 1, 0, 0, 1, 1e-6f) && near4(o + 12, 0, 1, 0, 1, 1e-6f);
		ok = runKernel(k, MTLSizeMake(4, 1, 1), @[t], @[linear], @[out, ub, lb]) && ok;
		BOOL lOK = near4(o + 8, 0.25f, 0.25f, 0.25f, 1, 2e-3f); // centre: the average of the four texels
		*(float *)lb.contents = 1;
		ok = runKernel(k, MTLSizeMake(4, 1, 1), @[t], @[nearest], @[out, ub, lb]) && ok;
		BOOL l1OK = near4(o, 10 / 255.f, 20 / 255.f, 30 / 255.f, 40 / 255.f, 1e-6f);
		*(float *)lb.contents = 0;
		ok = runKernel(k, MTLSizeMake(4, 1, 1), @[t], @[clamped], @[out, ub, lb]) && ok;
		BOOL cOK = near4(o + 4, 1, 0, 0, 1, 1e-6f); // lodMinClamp 1 does not apply to level(0)
		result("tex-sample", ok && nOK && lOK && l1OK && cOK, @"nearest %d linear %d level(1) %d explicit level ignores lodMinClamp %d (centre linear %.4f %.4f %.4f)", nOK,
		       lOK, l1OK, cOK, o[8], o[9], o[10]);
	}
	// constexpr samplers: linear clamp, pixel coordinates, repeat (02 §7.7, 03 §11.2-11.3)
	{
		id<MTLTexture> t = tex2d(MTLPixelFormatRGBA8Unorm, 16, 16, NO, MTLTextureUsageShaderRead);
		uint8_t px[16 * 16 * 4];
		for (int y = 0; y < 16; y++)
			for (int x = 0; x < 16; x++) {
				uint8_t *p = px + (y * 16 + x) * 4;
				p[0] = x * 16; p[1] = y * 16; p[2] = 0; p[3] = 255;
			}
		[t replaceRegion:MTLRegionMake2D(0, 0, 16, 16) mipmapLevel:0 withBytes:px bytesPerRow:64];
		float uv[4] = {(3 + 0.5f) / 16, (5 + 0.5f) / 16, (10 + 0.5f) / 16, (1 + 0.5f) / 16};
		id<MTLBuffer> ub = [dev newBufferWithBytes:uv length:sizeof uv options:MTLResourceStorageModeShared];
		id<MTLBuffer> out = [dev newBufferWithLength:6 * 16 options:MTLResourceStorageModeShared];
		BOOL ok = runKernel(kernelNamed(@"k_csample"), MTLSizeMake(2, 1, 1), @[t], @[], @[out, ub]);
		const float *o = out.contents;
		int bad = 0;
		for (int i = 0; i < 2; i++) {
			int x = (int)(uv[2 * i] * 16), y = (int)(uv[2 * i + 1] * 16);
			for (int j = 0; j < 3; j++)
				if (!near4(o + 12 * i + 4 * j, x * 16 / 255.f, y * 16 / 255.f, 0, 1, 1e-5f)) {
					bad++;
					printf("  uv %d sampler %d: %.4f %.4f %.4f %.4f want %.4f %.4f\n", i, j, o[12 * i + 4 * j], o[12 * i + 4 * j + 1], o[12 * i + 4 * j + 2],
					       o[12 * i + 4 * j + 3], x * 16 / 255.f, y * 16 / 255.f);
				}
		}
		result("tex-constsampler", ok && !bad, @"linear/pixel/repeat constexpr samplers at texel centres: %d of 6 wrong", bad);
	}
	// gather (03 §10.6: the footprint order needs no reordering)
	{
		id<MTLTexture> t = tex2d(MTLPixelFormatRGBA8Unorm, 2, 2, NO, MTLTextureUsageShaderRead);
		uint8_t px[16] = {10, 110, 0, 255, 20, 120, 0, 255, 30, 130, 0, 255, 40, 140, 0, 255}; // (0,0) (1,0) / (0,1) (1,1)
		[t replaceRegion:MTLRegionMake2D(0, 0, 2, 2) mipmapLevel:0 withBytes:px bytesPerRow:8];
		id<MTLBuffer> out = [dev newBufferWithLength:32 options:MTLResourceStorageModeShared];
		id<MTLSamplerState> nearest = samplerWith(MTLSamplerMinMagFilterNearest, MTLSamplerMipFilterNotMipmapped, MTLSamplerAddressModeClampToEdge, MTLCompareFunctionNever, 0);
		BOOL ok = runKernel(kernelNamed(@"k_gather"), MTLSizeMake(1, 1, 1), @[t], @[nearest], @[out]);
		const float *o = out.contents;
		// (-,+) (+,+) (+,-) (-,-): texels (0,1) (1,1) (1,0) (0,0)
		BOOL rOK = near4(o, 30 / 255.f, 40 / 255.f, 20 / 255.f, 10 / 255.f, 1e-6f), gOK = near4(o + 4, 130 / 255.f, 140 / 255.f, 120 / 255.f, 110 / 255.f, 1e-6f);
		result("tex-gather", ok && rOK && gOK, @"red %.0f %.0f %.0f %.0f green %.0f %.0f %.0f %.0f (x255)", o[0] * 255, o[1] * 255, o[2] * 255, o[3] * 255,
		       o[4] * 255, o[5] * 255, o[6] * 255, o[7] * 255);
	}
	// depth: sample_compare with the sampler's function, read
	{
		MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatDepth32Float width:4 height:1 mipmapped:NO];
		td.usage = MTLTextureUsageShaderRead;
		td.storageMode = MTLStorageModePrivate;
		id<MTLTexture> d = [dev newTextureWithDescriptor:td];
		float dv[4] = {0.25f, 0.5f, 0.75f, 1.0f};
		id<MTLBuffer> src = [dev newBufferWithBytes:dv length:16 options:MTLResourceStorageModeShared];
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		id<MTLBlitCommandEncoder> bl = [cb blitCommandEncoder];
		[bl copyFromBuffer:src sourceOffset:0 sourceBytesPerRow:16 sourceBytesPerImage:16 sourceSize:MTLSizeMake(4, 1, 1) toTexture:d
		  destinationSlice:0 destinationLevel:0 destinationOrigin:MTLOriginMake(0, 0, 0)];
		[bl endEncoding];
		[cb commit];
		[cb waitUntilCompleted];
		id<MTLBuffer> out = [dev newBufferWithLength:32 options:MTLResourceStorageModeShared];
		id<MTLSamplerState> less = samplerWith(MTLSamplerMinMagFilterNearest, MTLSamplerMipFilterNotMipmapped, MTLSamplerAddressModeClampToEdge, MTLCompareFunctionLess, 0);
		BOOL ok = runKernel(kernelNamed(@"k_compare"), MTLSizeMake(4, 1, 1), @[d], @[less], @[out]);
		const float *o = out.contents;
		// Less: reference 0.5 < texel
		BOOL cOK = o[0] == 0 && o[1] == 0 && o[2] == 1 && o[3] == 1, rOK = o[4] == 0.25f && o[5] == 0.5f && o[6] == 0.75f && o[7] == 1.0f;
		result("tex-depth", ok && cOK && rOK, @"compare %.0f %.0f %.0f %.0f read %.2f %.2f %.2f %.2f", o[0], o[1], o[2], o[3], o[4], o[5], o[6], o[7]);
	}
	// read_write: read, then write the same texel
	{
		id<MTLTexture> t = tex2d(MTLPixelFormatRGBA32Float, 8, 8, NO, rw);
		float px[8 * 8 * 4];
		for (int i = 0; i < 256; i++) px[i] = (float)i;
		[t replaceRegion:MTLRegionMake2D(0, 0, 8, 8) mipmapLevel:0 withBytes:px bytesPerRow:128];
		BOOL ok = runKernel(kernelNamed(@"k_rw"), MTLSizeMake(8, 8, 1), @[t], @[], @[]);
		float back[256];
		[t getBytes:back bytesPerRow:128 fromRegion:MTLRegionMake2D(0, 0, 8, 8) mipmapLevel:0];
		int bad = 0;
		for (int i = 0; i < 256; i++) if (back[i] != i * 0.5f) bad++;
		result("tex-readwrite", ok && !bad, @"RGBA32Float read_write: %d of 256 wrong", bad);
	}
	// 2D array, 3D and cube textures
	{
		MTLTextureDescriptor *ad = [MTLTextureDescriptor new];
		ad.textureType = MTLTextureType2DArray; ad.pixelFormat = MTLPixelFormatRGBA8Unorm; ad.width = ad.height = 4; ad.arrayLength = 3;
		ad.usage = MTLTextureUsageShaderRead;
		id<MTLTexture> a = [dev newTextureWithDescriptor:ad];
		MTLTextureDescriptor *vd = [MTLTextureDescriptor new];
		vd.textureType = MTLTextureType3D; vd.pixelFormat = MTLPixelFormatRGBA8Unorm; vd.width = vd.height = 4; vd.depth = 2;
		vd.usage = MTLTextureUsageShaderRead;
		id<MTLTexture> v = [dev newTextureWithDescriptor:vd];
		MTLTextureDescriptor *cd = [MTLTextureDescriptor textureCubeDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm size:4 mipmapped:NO];
		cd.usage = MTLTextureUsageShaderRead;
		id<MTLTexture> c = [dev newTextureWithDescriptor:cd];
		uint8_t px[64];
		for (int s = 0; s < 6; s++) {
			for (int i = 0; i < 16; i++) { px[4 * i] = 40 * s + 10; px[4 * i + 1] = 0; px[4 * i + 2] = 0; px[4 * i + 3] = 255; }
			if (s < 3) [a replaceRegion:MTLRegionMake2D(0, 0, 4, 4) mipmapLevel:0 slice:s withBytes:px bytesPerRow:16 bytesPerImage:64];
			if (s < 2) [v replaceRegion:MTLRegionMake3D(0, 0, s, 4, 4, 1) mipmapLevel:0 slice:0 withBytes:px bytesPerRow:16 bytesPerImage:64];
			[c replaceRegion:MTLRegionMake2D(0, 0, 4, 4) mipmapLevel:0 slice:s withBytes:px bytesPerRow:16 bytesPerImage:64];
		}
		id<MTLBuffer> out = [dev newBufferWithLength:6 * 16 options:MTLResourceStorageModeShared];
		id<MTLSamplerState> nearest = samplerWith(MTLSamplerMinMagFilterNearest, MTLSamplerMipFilterNotMipmapped, MTLSamplerAddressModeClampToEdge, MTLCompareFunctionNever, 0);
		BOOL ok = runKernel(kernelNamed(@"k_array"), MTLSizeMake(1, 1, 1), @[a, v, c], @[nearest], @[out]);
		const float *o = out.contents;
		float want[6] = {50, 90, 50, 50, 10, 210}; // slice 1, slice 2, z 0.75 -> slice 1, z 1, +X face 0, -Z face 5
		int bad = 0;
		for (int i = 0; i < 6; i++) if (fabsf(o[4 * i] * 255 - want[i]) > 0.01f) bad++;
		result("tex-dims", ok && !bad, @"2D array sample/read %.0f %.0f, 3D sample/read %.0f %.0f, cube +X %.0f -Z %.0f", o[0] * 255, o[4] * 255,
		       o[8] * 255, o[12] * 255, o[16] * 255, o[20] * 255);
	}
	// half texels: read and write through texture2d<half>
	{
		id<MTLTexture> t = tex2d(MTLPixelFormatRGBA16Float, 2, 1, NO, MTLTextureUsageShaderRead);
		uint16_t hv[8] = {0, 0, 0, 0, 0x3c00, 0x3800, 0x3400, 0x3c00}; // texel 1: 1, 0.5, 0.25, 1
		[t replaceRegion:MTLRegionMake2D(0, 0, 2, 1) mipmapLevel:0 withBytes:hv bytesPerRow:16];
		id<MTLTexture> w = tex2d(MTLPixelFormatRGBA16Float, 1, 1, NO, MTLTextureUsageShaderWrite | MTLTextureUsageShaderRead);
		id<MTLBuffer> out = [dev newBufferWithLength:8 options:MTLResourceStorageModeShared];
		BOOL ok = runKernel(kernelNamed(@"k_half"), MTLSizeMake(1, 1, 1), @[t, w], @[], @[out]);
		uint16_t back[4];
		[w getBytes:back bytesPerRow:8 fromRegion:MTLRegionMake2D(0, 0, 1, 1) mipmapLevel:0];
		const uint16_t *o = out.contents;
		BOOL rOK = !memcmp(o, hv + 4, 8), wOK = back[0] == 0x3400 && back[1] == 0x3800 && back[2] == 0x3a00 && back[3] == 0x3c00;
		result("tex-half", ok && rOK && wOK, @"read %04x %04x %04x %04x write %04x %04x %04x %04x", o[0], o[1], o[2], o[3], back[0], back[1], back[2],
		       back[3]);
	}
	// fragment sampling: implicit LOD (minified quad picks level 2), level(1), bias(1) (03 §10.6)
	{
		id<MTLTexture> t = tex2d(MTLPixelFormatRGBA8Unorm, 64, 64, YES, MTLTextureUsageShaderRead);
		uint8_t colours[7][4] = {{255, 0, 0, 255}, {0, 255, 0, 255}, {0, 0, 255, 255}, {255, 255, 0, 255}, {0, 255, 255, 255}, {255, 0, 255, 255}, {9, 9, 9, 255}};
		fillLevels(t, colours);
		id<MTLSamplerState> s = samplerWith(MTLSamplerMinMagFilterNearest, MTLSamplerMipFilterNearest, MTLSamplerAddressModeClampToEdge, MTLCompareFunctionNever, 0);
		id<MTLTexture> rt = tex2d(MTLPixelFormatRGBA8Unorm, 16, 16, NO, MTLTextureUsageRenderTarget);
		NSString *fs[3] = {@"quad_fs", @"quad_level_fs", @"quad_bias_fs"};
		int wantLevel[3] = {2, 1, 3};
		int got[3] = {-1, -1, -1};
		id<MTLLibrary> keep = lib;
		lib = texLib;
		for (int i = 0; i < 3; i++) {
			id<MTLRenderPipelineState> p = pipeline(@"quad_vs", fs[i], MTLPixelFormatRGBA8Unorm, nil, 1, MTLPixelFormatInvalid);
			if (!p) continue;
			MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
			rp.colorAttachments[0].texture = rt;
			rp.colorAttachments[0].loadAction = MTLLoadActionClear;
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			id<MTLRenderCommandEncoder> en = [cb renderCommandEncoderWithDescriptor:rp];
			[en setRenderPipelineState:p];
			[en setFragmentTexture:t atIndex:0];
			[en setFragmentSamplerState:s atIndex:0];
			[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
			[en endEncoding];
			[cb commit];
			[cb waitUntilCompleted];
			uint8_t px[4];
			[rt getBytes:px bytesPerRow:64 fromRegion:MTLRegionMake2D(8, 8, 1, 1) mipmapLevel:0];
			for (int l = 0; l < 7; l++) if (!memcmp(px, colours[l], 4)) got[i] = l;
		}
		lib = keep;
		BOOL ok = got[0] == wantLevel[0] && got[1] == wantLevel[1] && got[2] == wantLevel[2];
		result("tex-fragment", ok, @"64x64 mipmapped on 16x16: implicit level %d (want 2), level(1) %d (want 1), bias(1) %d (want 3)", got[0], got[1], got[2]);
	}
}

int main(int argc, char **argv)
{
	@autoreleasepool {
		int frames = 300;
		NSMutableSet *only = [NSMutableSet set];
		for (int i = 1; i < argc; i++) {
			if (!strcmp(argv[i], "-n") && i + 1 < argc) frames = atoi(argv[++i]);
			else [only addObject:@(argv[i])];
		}
		dev = MTLCreateSystemDefaultDevice();
		if (!dev) { printf("FAIL no device\n"); return 100; }
		queue = [dev newCommandQueue];
		NSError *e = nil;
		lib = [dev newLibraryWithSource:kSource options:[MTLCompileOptions new] error:&e];
		if (!lib) { printf("FAIL library: %s\n", e.description.UTF8String); return 100; }
		printf("device %s\n", dev.name.UTF8String);

		if (want(only, @"tri")) { // 03-T2-01: orientation and y-flip, offscreen RGBA8 64x64, read back with getBytes
			MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:64 height:64 mipmapped:NO];
			td.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
			id<MTLTexture> t = [dev newTextureWithDescriptor:td];
			id<MTLRenderPipelineState> p = pipeline(@"tri_vs", @"tri_fs", MTLPixelFormatRGBA8Unorm, nil, 1, MTLPixelFormatInvalid);
			BOOL ok = t && p;
			if (ok) {
				drawTri(t, MTLClearColorMake(0, 0, 0, 1), p);
				uint8_t px[64 * 64 * 4];
				[t getBytes:px bytesPerRow:256 fromRegion:MTLRegionMake2D(0, 0, 64, 64) mipmapLevel:0];
				float clear[4] = {0, 0, 0, 1};
				int edge, checked;
				int bad = checkTriangle(px, 64, 64, 256, NO, kPos, kCol, clear, &edge, &checked);
				// apex at the top (y flip), blue there; red bottom-left
				const uint8_t *apex = px + (12 * 64 + 32) * 4, *bl = px + (56 * 64 + 9) * 4;
				ok = bad == 0 && apex[2] > 150 && bl[0] > 150;
				result("tri", ok, @"%d of %d pixels wrong, %d coverage differences; apex (%d,%d,%d) bottom-left (%d,%d,%d)", bad, checked, edge,
				       apex[0], apex[1], apex[2], bl[0], bl[1], bl[2]);
			} else
				result("tri", NO, @"texture %d pipeline %d", t != nil, p != nil);
		}

		if (want(only, @"g1")) { // T2-G1: triangle into an IOSurface-backed BGRA8 256x256, read on the CPU
			NSDictionary *props = @{(id)kIOSurfaceWidth: @256, (id)kIOSurfaceHeight: @256, (id)kIOSurfaceBytesPerElement: @4,
			                        (id)kIOSurfacePixelFormat: @((uint32_t)'BGRA')};
			IOSurfaceRef s = IOSurfaceCreate((__bridge CFDictionaryRef)props);
			MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm width:256 height:256 mipmapped:NO];
			td.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
			td.storageMode = MTLStorageModeShared;
			id<MTLTexture> t = s ? [dev newTextureWithDescriptor:td iosurface:s plane:0] : nil;
			id<MTLRenderPipelineState> p = pipeline(@"tri_vs", @"tri_fs", MTLPixelFormatBGRA8Unorm, nil, 1, MTLPixelFormatInvalid);
			BOOL ok = t && p && t.iosurface == s;
			if (ok) {
				MTLClearColor cc = MTLClearColorMake(0.2, 0.4, 0.6, 1.0);
				drawTri(t, cc, p);
				IOSurfaceLock(s, kIOSurfaceLockReadOnly, NULL);
				const uint8_t *px = IOSurfaceGetBaseAddress(s);
				float clear[4] = {(float)cc.red, (float)cc.green, (float)cc.blue, 1};
				int edge, checked;
				int bad = checkTriangle(px, 256, 256, IOSurfaceGetBytesPerRow(s), YES, kPos, kCol, clear, &edge, &checked);
				IOSurfaceUnlock(s, kIOSurfaceLockReadOnly, NULL);
				ok = bad == 0 && edge == 0;
				result("T2-G1", ok, @"IOSurface 256x256 BGRA8: %d of %d pixels wrong, %d coverage differences from the top-left rule", bad, checked, edge);
			} else
				result("T2-G1", NO, @"surface %d texture %d pipeline %d", s != NULL, t != nil, p != nil);
			if (s) CFRelease(s);
		}

		if (want(only, @"stagein")) { // vertex descriptor fetch + a constant buffer
			MTLVertexDescriptor *vd = [MTLVertexDescriptor vertexDescriptor];
			vd.attributes[0].format = MTLVertexFormatFloat2;
			vd.attributes[0].offset = 0;
			vd.attributes[0].bufferIndex = 0;
			vd.attributes[1].format = MTLVertexFormatUChar4Normalized;
			vd.attributes[1].offset = 8;
			vd.attributes[1].bufferIndex = 0;
			vd.layouts[0].stride = 12;
			struct { float x, y; uint8_t c[4]; } v[3] = {{-0.8f, -0.8f, {255, 0, 0, 255}}, {0.8f, -0.8f, {0, 255, 0, 255}}, {0, 0.8f, {0, 0, 255, 255}}};
			id<MTLBuffer> vb = [dev newBufferWithBytes:v length:sizeof v options:MTLResourceStorageModeShared];
			MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:64 height:64 mipmapped:NO];
			td.usage = MTLTextureUsageRenderTarget;
			id<MTLTexture> t = [dev newTextureWithDescriptor:td];
			id<MTLRenderPipelineState> p = pipeline(@"stagein_vs", @"stagein_fs", MTLPixelFormatRGBA8Unorm, vd, 1, MTLPixelFormatInvalid);
			BOOL ok = t && p;
			if (ok) {
				MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
				rp.colorAttachments[0].texture = t;
				rp.colorAttachments[0].loadAction = MTLLoadActionClear;
				rp.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 1);
				id<MTLCommandBuffer> cb = [queue commandBuffer];
				id<MTLRenderCommandEncoder> en = [cb renderCommandEncoderWithDescriptor:rp];
				[en setRenderPipelineState:p];
				[en setVertexBuffer:vb offset:0 atIndex:0];
				float z = 0.5f;
				[en setVertexBytes:&z length:4 atIndex:2];
				[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
				[en endEncoding];
				[cb commit];
				[cb waitUntilCompleted];
				uint8_t px[64 * 64 * 4];
				[t getBytes:px bytesPerRow:256 fromRegion:MTLRegionMake2D(0, 0, 64, 64) mipmapLevel:0];
				float clear[4] = {0, 0, 0, 1};
				int edge, checked;
				int bad = checkTriangle(px, 64, 64, 256, NO, kPos, kCol, clear, &edge, &checked);
				ok = bad == 0;
				result("stagein", ok, @"vertex descriptor (float2 + uchar4 normalized): %d of %d pixels wrong", bad, checked);
			} else
				result("stagein", NO, @"texture %d pipeline %d", t != nil, p != nil);
		}

		if (want(only, @"tex"))
			textureCases();

		if (want(only, @"surfperf")) { // frames into a 1280x800 IOSurface texture, each waited for (T2-G4 without CoreAnimation)
			NSDictionary *props = @{(id)kIOSurfaceWidth: @1280, (id)kIOSurfaceHeight: @800, (id)kIOSurfaceBytesPerElement: @4,
			                        (id)kIOSurfacePixelFormat: @((uint32_t)'BGRA')};
			IOSurfaceRef s = IOSurfaceCreate((__bridge CFDictionaryRef)props);
			MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm width:1280 height:800 mipmapped:NO];
			td.usage = MTLTextureUsageRenderTarget;
			id<MTLTexture> t = [dev newTextureWithDescriptor:td iosurface:s plane:0];
			id<MTLRenderPipelineState> p = pipeline(@"tri_vs", @"tri_fs", MTLPixelFormatBGRA8Unorm, nil, 1, MTLPixelFormatInvalid);
			int n = frames < 100 ? frames : 100;
			CFTimeInterval t0 = CACurrentMediaTime();
			for (int f = 0; f < n; f++)
				drawTri(t, MTLClearColorMake(0, 0, 0, 1), p);
			double ms = (CACurrentMediaTime() - t0) / n * 1e3;
			printf("time %d frames 1280x800 IOSurface: %.2f ms per frame\n", n, ms);
			CFRelease(s);
		}

		if (want(only, @"perf")) { // per pass: clear + one triangle, 64x64, many passes in one command buffer; compare with vkdraw -n
			MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:64 height:64 mipmapped:NO];
			td.usage = MTLTextureUsageRenderTarget;
			id<MTLTexture> t = [dev newTextureWithDescriptor:td];
			id<MTLRenderPipelineState> p = pipeline(@"tri_vs", @"tri_fs", MTLPixelFormatRGBA8Unorm, nil, 1, MTLPixelFormatInvalid);
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			for (int f = 0; f < frames; f++) {
				MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
				rp.colorAttachments[0].texture = t;
				rp.colorAttachments[0].loadAction = MTLLoadActionClear;
				id<MTLRenderCommandEncoder> e = [cb renderCommandEncoderWithDescriptor:rp];
				[e setRenderPipelineState:p];
				[e setVertexBytes:kPos length:sizeof kPos atIndex:0];
				[e setVertexBytes:kCol length:sizeof kCol atIndex:1];
				[e drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
				[e endEncoding];
			}
			CFTimeInterval t0 = CACurrentMediaTime();
			[cb commit];
			[cb waitUntilCompleted];
			double us = (CACurrentMediaTime() - t0) / frames * 1e6;
			printf("time %d passes: %.3f us per pass\n", frames, us);
		}
		printf("%d passed, %d failed\n", passes, fails);
		return fails;
	}
}
