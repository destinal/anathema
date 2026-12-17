// SPDX-License-Identifier: MIT
// r2test: T2 rendering cases through the public Metal API (spec 06: tier gates T2-G1/G2, shader cases 03-T2-xx),
// each compared with a CPU reference. One PASS/FAIL line per case.
//   r2test [-n FRAMES] [CASE...]      cases: tri, g1, stagein, tex (T2-G3 textures and samplers), t2 (03-T2-xx), surfperf, perf,
//                                     fconst (function constants: types, index vs name, defined(), guarded paths),
//                                     selfread (passes sampling their own colour target, with textureBarrier),
//                                     mpsint (MPSImageIntegral, which WindowServer runs for window shadows, vs the CPU),
//                                     allocperf (newBuffer/release time by size and storage mode),
//                                     queuespi (setCompletionQueue:/setSubmissionQueue:/setGPUPriority:, SPI CoreDisplay uses),
//                                     cdlib (CoreDisplay's own metallib, what its MetalDevice builds: gpu-cleanroom spec 01/03)
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#import <IOSurface/IOSurface.h>
#import <QuartzCore/QuartzCore.h>
#import <objc/message.h>
#import <MetalPerformanceShaders/MetalPerformanceShaders.h>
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
	"  out[3] = v.read(uint3(0, 0, 1)); out[4] = c.sample(s, float3(1, 0, 0), level(0)); out[5] = c.sample(s, float3(0, 0, -1), level(0));\n"
	"  out[6] = c.read(uint2(1, 2), 3); }\n"
	"kernel void k_half(texture2d<half, access::read> t [[texture(0)]], texture2d<half, access::write> w [[texture(1)]], device half4 *out [[buffer(0)]]) {\n"
	"  out[0] = t.read(uint2(1, 0)); w.write(half4(0.25h, 0.5h, 0.75h, 1.0h), uint2(0)); }\n"
	"kernel void k_tbuf(texture_buffer<float, access::read> r [[texture(0)]], texture_buffer<float, access::write> w [[texture(1)]],\n"
	"                   device float4 *out [[buffer(0)]], uint i [[thread_position_in_grid]]) {\n"
	"  out[i] = r.read(i); w.write(r.read(i) * 2.0, i); if (i == 0) out[8] = float4(float(r.get_width()), float(w.get_width()), 0, 0); }\n"
	"kernel void k_tarr(array<texture2d<float>, 3> ts [[texture(0)]], device float *out [[buffer(0)]], uint i [[thread_position_in_grid]]) {\n"
	"  out[i] = ts[i].read(uint2(0)).r; }\n"
	"struct QOut { float4 pos [[position]]; float2 uv; };\n"
	"vertex QOut quad_vs(uint vid [[vertex_id]]) { float2 p = float2((vid << 1) & 2, vid & 2); QOut o;\n"
	"  o.pos = float4(p * 2.0 - 1.0, 0.0, 1.0); o.uv = float2(p.x, 1.0 - p.y); return o; }\n"
	"fragment float4 quad_fs(QOut in [[stage_in]], texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]]) { return t.sample(s, in.uv); }\n"
	"fragment float4 quad_level_fs(QOut in [[stage_in]], texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]]) { return t.sample(s, in.uv, level(1)); }\n"
	"fragment float4 quad_bias_fs(QOut in [[stage_in]], texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]]) { return t.sample(s, in.uv, bias(1)); }\n";

// 03-T2 conformance cases (spec 06-tests/03)
static NSString *const kT2Source = @"#include <metal_stdlib>\n"
	"using namespace metal;\n"
	"struct P { float4 pos [[position]]; };\n"
	"struct PF { float4 pos [[position]]; bool ff [[front_facing]]; };\n"
	"vertex P v_pos(uint vid [[vertex_id]], const device float4 *p [[buffer(0)]]) { P o; o.pos = p[vid]; return o; }\n"
	"fragment float4 f_red() { return float4(1, 0, 0, 1); }\n"
	"fragment float4 f_ff(P in [[stage_in]], bool ff [[front_facing]]) { return float4(1, ff ? 1 : 0, 0, 1); }\n"
	"fragment float4 f_const(constant float4 &c [[buffer(0)]]) { return c; }\n"
	"fragment float4 f_position(P in [[stage_in]]) { return in.pos; }\n"
	"struct Pt { float4 pos [[position]]; float size [[point_size]]; };\n"
	"vertex Pt v_point(constant float4 &p [[buffer(0)]]) { Pt o; o.pos = p; o.size = 9; return o; }\n"
	"vertex P v_point1(constant float4 &p [[buffer(0)]]) { P o; o.pos = p; return o; }\n"
	"fragment float4 f_pointcoord(float2 pc [[point_coord]]) { return float4(pc, 0, 1); }\n"
	"fragment float4 f_discard(P in [[stage_in]], device atomic_uint *count [[buffer(0)]]) {\n"
	"  if (in.pos.x < 32) discard_fragment(); atomic_fetch_add_explicit(count, 1, memory_order_relaxed);\n"
	"  return float4(dfdx(in.pos.x), 0, 0, 1); }\n"
	"fragment float2 f_pad() { return float2(0.25, 0.5); }\n"
	"fragment half4 f_half() { return half4(float4(1.0 + 3.0 / 4096.0)); }\n"
	"fragment float4 f_depthcolor(texture2d<float> t [[texture(0)]]) { return t.read(uint2(0, 0)); }\n"
	"fragment float4 f_fetch(float4 dst [[color(0)]]) { return float4(dst.r * 0.5, dst.g + 0.5, dst.b, 1.0); }\n"
	"struct VId { float4 pos [[position]]; float size [[point_size]]; };\n"
	"vertex VId v_vid(uint vid [[vertex_id]], uint bv [[base_vertex]], device uint *out [[buffer(0)]]) {\n"
	"  out[vid % 8] = vid; out[8 + vid % 8] = bv; VId o; o.pos = float4(2, 2, 0, 1); o.size = 1; return o; }\n"
	"struct SI { float v [[attribute(0)]]; };\n"
	"vertex VId v_step(SI in [[stage_in]], uint iid [[instance_id]], uint vid [[vertex_id]], device float *out [[buffer(1)]]) {\n"
	"  out[(iid % 8) * 4 + vid % 4] = in.v; VId o; o.pos = float4(2, 2, 0, 1); o.size = 1; return o; }\n"
	"kernel void k_cmp(depth2d<float> d [[texture(0)]], sampler s [[sampler(0)]], device float *out [[buffer(0)]]) {\n"
	"  out[0] = d.sample_compare(s, float2(0.5), 0.25, level(0)); float4 g = d.gather(s, float2(0.5));\n"
	"  out[1] = g.x; out[2] = g.y; out[3] = g.z; out[4] = g.w; }\n";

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

static id<MTLLibrary> t2Lib;
static id<MTLRenderPipelineState> t2Pipe(NSString *vs, NSString *fs, MTLPixelFormat f, MTLPixelFormat depth)
{
	id<MTLLibrary> keep = lib;
	lib = t2Lib;
	id<MTLRenderPipelineState> p = pipeline(vs, fs, f, nil, 1, depth);
	lib = keep;
	return p;
}
// one render pass into `rt` (cleared to `cc`), `draw` encodes the draws
static void t2Pass(id<MTLTexture> rt, MTLClearColor cc, id<MTLTexture> depth, void (^draw)(id<MTLRenderCommandEncoder>))
{
	MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
	rp.colorAttachments[0].texture = rt;
	rp.colorAttachments[0].loadAction = MTLLoadActionClear;
	rp.colorAttachments[0].clearColor = cc;
	if (depth) {
		rp.depthAttachment.texture = depth;
		rp.depthAttachment.loadAction = MTLLoadActionClear;
		rp.depthAttachment.clearDepth = 1.0;
		rp.depthAttachment.storeAction = MTLStoreActionStore;
	}
	id<MTLCommandBuffer> cb = [queue commandBuffer];
	id<MTLRenderCommandEncoder> e = [cb renderCommandEncoderWithDescriptor:rp];
	draw(e);
	[e endEncoding];
	[cb commit];
	[cb waitUntilCompleted];
	if (cb.status != MTLCommandBufferStatusCompleted) printf("  command buffer status %ld\n", (long)cb.status);
}
static void px8(id<MTLTexture> t, int x, int y, uint8_t out[4])
{
	[t getBytes:out bytesPerRow:4 fromRegion:MTLRegionMake2D(x, y, 1, 1) mipmapLevel:0];
}

static void t2Cases(void)
{
	NSError *e = nil;
	t2Lib = [dev newLibraryWithSource:kT2Source options:[MTLCompileOptions new] error:&e];
	if (!t2Lib) {
		result("t2", NO, @"library: %@", e);
		return;
	}
	MTLTextureUsage rtu = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
	MTLClearColor black = MTLClearColorMake(0, 0, 0, 0);
	// 03-T2-01/02/16: the top-left triangle, culling with the default winding (clockwise on screen = front)
	{
		id<MTLTexture> rt = tex2d(MTLPixelFormatRGBA8Unorm, 64, 64, NO, rtu);
		id<MTLRenderPipelineState> p = t2Pipe(@"v_pos", @"f_ff", MTLPixelFormatRGBA8Unorm, MTLPixelFormatInvalid);
		static const float v[12] = {-1, 1, 0, 1, 1, 1, 0, 1, -1, -1, 0, 1};
		uint8_t a[4], b[4], c[4], d[4];
		int res[3][4];
		static const MTLWinding wind[3] = {MTLWindingClockwise, MTLWindingCounterClockwise, MTLWindingClockwise};
		static const MTLCullMode cull[3] = {MTLCullModeBack, MTLCullModeBack, MTLCullModeFront};
		for (int k = 0; k < 3 && p; k++) {
			t2Pass(rt, black, nil, ^(id<MTLRenderCommandEncoder> en) {
				[en setRenderPipelineState:p];
				[en setVertexBytes:v length:sizeof v atIndex:0];
				[en setCullMode:cull[k]];
				[en setFrontFacingWinding:wind[k]];
				[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
			});
			px8(rt, 2, 2, a); px8(rt, 2, 58, b); px8(rt, 58, 2, c); px8(rt, 61, 61, d);
			res[k][0] = a[0]; res[k][1] = a[1]; res[k][2] = b[0] && c[0] && !d[0]; res[k][3] = 0;
		}
		// default: drawn, front facing; CCW front: back face culled; cull front with CW front: culled
		BOOL ok = p && res[0][0] == 255 && res[0][1] == 255 && res[0][2] && res[1][0] == 0 && res[2][0] == 0;
		result("03-T2-02", ok, @"cw/back: drawn %d front_facing %d corners %d; ccw/back drawn %d; cw/front drawn %d", res[0][0] == 255, res[0][1] == 255,
		       res[0][2], res[1][0] == 255, res[2][0] == 255);
	}
	// 03-T2-03: depth range and clipping (z -0.1, 0.5, 1.1; Less; cleared to 1), then depth clamp
	{
		MTLTextureDescriptor *dd = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatDepth32Float width:16 height:16 mipmapped:NO];
		dd.usage = MTLTextureUsageRenderTarget;
		dd.storageMode = MTLStorageModePrivate;
		id<MTLTexture> depth = [dev newTextureWithDescriptor:dd];
		id<MTLTexture> rt = tex2d(MTLPixelFormatRGBA8Unorm, 16, 16, NO, rtu);
		id<MTLRenderPipelineState> p = t2Pipe(@"v_pos", @"f_const", MTLPixelFormatRGBA8Unorm, MTLPixelFormatDepth32Float);
		MTLDepthStencilDescriptor *dsd = [MTLDepthStencilDescriptor new];
		dsd.depthCompareFunction = MTLCompareFunctionLess;
		dsd.depthWriteEnabled = YES;
		id<MTLDepthStencilState> ds = [dev newDepthStencilStateWithDescriptor:dsd];
		static const float zs[3] = {-0.1f, 0.5f, 1.1f};
		static const float cols[3][4] = {{1, 0, 0, 1}, {0, 1, 0, 1}, {0, 0, 1, 1}};
		uint8_t got[2][4];
		for (int clamp = 0; clamp < 2 && p; clamp++) {
			t2Pass(rt, black, depth, ^(id<MTLRenderCommandEncoder> en) {
				[en setRenderPipelineState:p];
				[en setDepthStencilState:ds];
				if (clamp) [en setDepthClipMode:MTLDepthClipModeClamp];
				for (int q = 2; q >= 0; q--) { // far to near does not matter with Less; draw 1.1, 0.5, -0.1
					float z = zs[q];
					float v[24] = {-1, -1, z, 1, 1, -1, z, 1, -1, 1, z, 1, 1, -1, z, 1, 1, 1, z, 1, -1, 1, z, 1};
					[en setVertexBytes:v length:sizeof v atIndex:0];
					[en setFragmentBytes:cols[q] length:16 atIndex:0];
					[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:6];
				}
			});
			px8(rt, 8, 8, got[clamp]);
		}
		BOOL ok = p && got[0][1] == 255 && got[0][0] == 0 && got[1][0] == 255;
		result("03-T2-03", ok, @"clip: (%d,%d,%d) want green; clamp: (%d,%d,%d) want red", got[0][0], got[0][1], got[0][2], got[1][0], got[1][1], got[1][2]);
	}
	// 03-T2-04: [[position]] = (x+0.5, y+0.5, z, 1/w) for a quad with w = 2
	{
		id<MTLTexture> rt = tex2d(MTLPixelFormatRGBA32Float, 8, 8, NO, rtu);
		id<MTLRenderPipelineState> p = t2Pipe(@"v_pos", @"f_position", MTLPixelFormatRGBA32Float, MTLPixelFormatInvalid);
		static const float v[24] = {-2, -2, 1, 2, 2, -2, 1, 2, -2, 2, 1, 2, 2, -2, 1, 2, 2, 2, 1, 2, -2, 2, 1, 2}; // z/w = 0.5
		BOOL ok = p != nil;
		float px[4] = {0};
		if (p) {
			t2Pass(rt, black, nil, ^(id<MTLRenderCommandEncoder> en) {
				[en setRenderPipelineState:p];
				[en setVertexBytes:v length:sizeof v atIndex:0];
				[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:6];
			});
			[rt getBytes:px bytesPerRow:16 fromRegion:MTLRegionMake2D(3, 5, 1, 1) mipmapLevel:0];
			ok = px[0] == 3.5f && px[1] == 5.5f && fabsf(px[2] - 0.5f) <= 6e-8f && px[3] == 0.5f;
		}
		result("03-T2-04", ok, @"pixel (3,5): %g %g %g %g want 3.5 5.5 0.5 0.5", px[0], px[1], px[2], px[3]);
	}
	// 03-T2-07: point size 9 and point_coord; then a 1-pixel point without point_size
	{
		id<MTLTexture> rt = tex2d(MTLPixelFormatRGBA32Float, 64, 64, NO, rtu);
		id<MTLRenderPipelineState> p = t2Pipe(@"v_point", @"f_pointcoord", MTLPixelFormatRGBA32Float, MTLPixelFormatInvalid);
		static const float c[4] = {31.5f / 32 - 1, 1 - 31.5f / 32, 0, 1};
		float tl[4] = {0}, br[4] = {0}, out[4] = {0};
		if (p) {
			t2Pass(rt, black, nil, ^(id<MTLRenderCommandEncoder> en) {
				[en setRenderPipelineState:p];
				[en setVertexBytes:c length:16 atIndex:0];
				[en drawPrimitives:MTLPrimitiveTypePoint vertexStart:0 vertexCount:1];
			});
			[rt getBytes:tl bytesPerRow:16 fromRegion:MTLRegionMake2D(27, 27, 1, 1) mipmapLevel:0];
			[rt getBytes:br bytesPerRow:16 fromRegion:MTLRegionMake2D(35, 35, 1, 1) mipmapLevel:0];
			[rt getBytes:out bytesPerRow:16 fromRegion:MTLRegionMake2D(36, 36, 1, 1) mipmapLevel:0];
		}
		float tol = 1.0f / 1024;
		BOOL ok = p && fabsf(tl[0] - 1.0f / 18) <= tol && fabsf(tl[1] - 1.0f / 18) <= tol && fabsf(br[0] - 17.0f / 18) <= tol &&
		          fabsf(br[1] - 17.0f / 18) <= tol && out[3] == 0;
		result("03-T2-07", ok, @"9x9 point: top-left (%.4f,%.4f) bottom-right (%.4f,%.4f) want 0.0556/0.9444; outside alpha %.0f", tl[0], tl[1], br[0], br[1], out[3]);
	}
	// 03-T2-13: sample_compare (Less, linear, reference 0.25) and gather order on a 2x2 depth texture
	{
		MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatDepth32Float width:2 height:2 mipmapped:NO];
		td.usage = MTLTextureUsageShaderRead;
		td.storageMode = MTLStorageModePrivate;
		id<MTLTexture> d = [dev newTextureWithDescriptor:td];
		float dv[4] = {0.1f, 0.2f, 0.3f, 0.4f};
		id<MTLBuffer> src = [dev newBufferWithBytes:dv length:16 options:MTLResourceStorageModeShared];
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		id<MTLBlitCommandEncoder> bl = [cb blitCommandEncoder];
		[bl copyFromBuffer:src sourceOffset:0 sourceBytesPerRow:8 sourceBytesPerImage:16 sourceSize:MTLSizeMake(2, 2, 1) toTexture:d
		  destinationSlice:0 destinationLevel:0 destinationOrigin:MTLOriginMake(0, 0, 0)];
		[bl endEncoding];
		[cb commit];
		[cb waitUntilCompleted];
		id<MTLSamplerState> s = samplerWith(MTLSamplerMinMagFilterLinear, MTLSamplerMipFilterNotMipmapped, MTLSamplerAddressModeClampToEdge, MTLCompareFunctionLess, 0);
		id<MTLBuffer> out = [dev newBufferWithLength:32 options:MTLResourceStorageModeShared];
		id<MTLLibrary> keep = texLib;
		texLib = t2Lib;
		BOOL ok = runKernel(kernelNamed(@"k_cmp"), MTLSizeMake(1, 1, 1), @[d], @[s], @[out]);
		texLib = keep;
		const float *o = out.contents;
		ok = ok && o[0] == 0.5f && o[1] == 0.3f && o[2] == 0.4f && o[3] == 0.2f && o[4] == 0.1f;
		result("03-T2-13", ok, @"compare %g (want 0.5), gather %g %g %g %g (want 0.3 0.4 0.2 0.1)", o[0], o[1], o[2], o[3], o[4]);
	}
	// 03-T2-17: discard, derivatives of helpers, side effects only of kept fragments
	{
		id<MTLTexture> rt = tex2d(MTLPixelFormatRGBA32Float, 64, 4, NO, rtu);
		id<MTLRenderPipelineState> p = t2Pipe(@"v_pos", @"f_discard", MTLPixelFormatRGBA32Float, MTLPixelFormatInvalid);
		id<MTLBuffer> count = [dev newBufferWithLength:4 options:MTLResourceStorageModeShared];
		*(uint32_t *)count.contents = 0;
		static const float v[24] = {-1, -1, 0, 1, 1, -1, 0, 1, -1, 1, 0, 1, 1, -1, 0, 1, 1, 1, 0, 1, -1, 1, 0, 1};
		float px[64 * 4 * 4] = {0};
		if (p) {
			t2Pass(rt, black, nil, ^(id<MTLRenderCommandEncoder> en) {
				[en setRenderPipelineState:p];
				[en setVertexBytes:v length:sizeof v atIndex:0];
				[en setFragmentBuffer:count offset:0 atIndex:0];
				[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:6];
			});
			[rt getBytes:px bytesPerRow:64 * 16 fromRegion:MTLRegionMake2D(0, 0, 64, 4) mipmapLevel:0];
		}
		int written = 0, wrongDeriv = 0;
		for (int y = 0; y < 4; y++)
			for (int x = 0; x < 64; x++) {
				const float *q = px + (y * 64 + x) * 4;
				if (q[3] != 0) { written++; if (x < 32) wrongDeriv += 100; else if (q[0] != 1.0f) wrongDeriv++; }
			}
		uint32_t n = *(uint32_t *)count.contents;
		BOOL ok = p && written == 128 && !wrongDeriv && n == 128;
		result("03-T2-17", ok, @"written %d (want 128), derivative errors %d, counter %u (want 128)", written, wrongDeriv, n);
	}
	// 03-T2-19: float2 into RGBA8: (64, 128, 0, 255) pending Apple's B and A
	{
		id<MTLTexture> rt = tex2d(MTLPixelFormatRGBA8Unorm, 4, 4, NO, rtu);
		id<MTLRenderPipelineState> p = t2Pipe(@"v_pos", @"f_pad", MTLPixelFormatRGBA8Unorm, MTLPixelFormatInvalid);
		static const float v[12] = {-1, -1, 0, 1, 3, -1, 0, 1, -1, 3, 0, 1};
		uint8_t c[4] = {0};
		if (p) {
			t2Pass(rt, MTLClearColorMake(1, 1, 1, 1), nil, ^(id<MTLRenderCommandEncoder> en) {
				[en setRenderPipelineState:p];
				[en setVertexBytes:v length:sizeof v atIndex:0];
				[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
			});
			px8(rt, 1, 1, c);
		}
		// 0.5 -> 0x80 on Apple, 0x7f on NVIDIA (accepted tie difference, spec 03 §16.5)
		result("03-T2-19", p && c[0] == 64 && (c[1] == 128 || c[1] == 127) && c[2] == 0 && c[3] == 255, @"(%d,%d,%d,%d) want (64,128,0,255)", c[0], c[1],
		       c[2], c[3]);
	}
	// 03-T2-21: 1 + 3*2^-12 into RGBA16Float: records the rounding (Apple: 1.0; nearest-even: 1.0009766)
	{
		id<MTLTexture> rt = tex2d(MTLPixelFormatRGBA16Float, 4, 4, NO, rtu);
		id<MTLRenderPipelineState> p = t2Pipe(@"v_pos", @"f_half", MTLPixelFormatRGBA16Float, MTLPixelFormatInvalid);
		static const float v[12] = {-1, -1, 0, 1, 3, -1, 0, 1, -1, 3, 0, 1};
		uint16_t h[4] = {0};
		if (p) {
			t2Pass(rt, black, nil, ^(id<MTLRenderCommandEncoder> en) {
				[en setRenderPipelineState:p];
				[en setVertexBytes:v length:sizeof v atIndex:0];
				[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
			});
			[rt getBytes:h bytesPerRow:8 fromRegion:MTLRegionMake2D(1, 1, 1, 1) mipmapLevel:0];
		}
		result("03-T2-21", p && (h[0] == 0x3c00 || h[0] == 0x3c01), @"stored %04x (%s; spec 16.5 accepts both)", h[0],
		       h[0] == 0x3c00 ? "1.0, Apple's" : h[0] == 0x3c01 ? "1.0009766, nearest-even" : "unexpected");
	}
	// 03-T2-22: Depth32Float through texture2d<float>: (d, d, d, 1) wanted (10.11), (d, 0, 0, 1) recorded otherwise
	{
		MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatDepth32Float width:1 height:1 mipmapped:NO];
		td.usage = MTLTextureUsageShaderRead;
		td.storageMode = MTLStorageModePrivate;
		id<MTLTexture> d = [dev newTextureWithDescriptor:td];
		float half = 0.5f;
		id<MTLBuffer> src = [dev newBufferWithBytes:&half length:4 options:MTLResourceStorageModeShared];
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		id<MTLBlitCommandEncoder> bl = [cb blitCommandEncoder];
		[bl copyFromBuffer:src sourceOffset:0 sourceBytesPerRow:4 sourceBytesPerImage:4 sourceSize:MTLSizeMake(1, 1, 1) toTexture:d
		  destinationSlice:0 destinationLevel:0 destinationOrigin:MTLOriginMake(0, 0, 0)];
		[bl endEncoding];
		[cb commit];
		[cb waitUntilCompleted];
		id<MTLTexture> rt = tex2d(MTLPixelFormatRGBA32Float, 4, 4, NO, rtu);
		id<MTLRenderPipelineState> p = t2Pipe(@"v_pos", @"f_depthcolor", MTLPixelFormatRGBA32Float, MTLPixelFormatInvalid);
		static const float v[12] = {-1, -1, 0, 1, 3, -1, 0, 1, -1, 3, 0, 1};
		float c[4] = {0};
		if (p) {
			t2Pass(rt, black, nil, ^(id<MTLRenderCommandEncoder> en) {
				[en setRenderPipelineState:p];
				[en setVertexBytes:v length:sizeof v atIndex:0];
				[en setFragmentTexture:d atIndex:0];
				[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
			});
			[rt getBytes:c bytesPerRow:64 fromRegion:MTLRegionMake2D(1, 1, 1, 1) mipmapLevel:0];
		}
		result("03-T2-22", p && c[0] == 0.5f && c[1] == 0.5f && c[2] == 0.5f && c[3] == 1, @"(%g, %g, %g, %g) want (0.5, 0.5, 0.5, 1)", c[0], c[1], c[2], c[3]);
	}
	// vertex step functions: rate 2 with base instance 2 (03-T2-14), constant with base instance 3 (03-T2-15),
	// dynamic strides (setVertexBuffer:offset:attributeStride:)
	{
		id<MTLTexture> rt = tex2d(MTLPixelFormatRGBA8Unorm, 4, 4, NO, rtu);
		id<MTLBuffer> out = [dev newBufferWithLength:4 * 32 options:MTLResourceStorageModeShared];
		float vals[8] = {10, 11, 12, 13, 14, 15, 16, 17};
		id<MTLBuffer> vb = [dev newBufferWithBytes:vals length:sizeof vals options:MTLResourceStorageModeShared];
		float r14[4] = {0}, r15[4] = {0}, rdyn[3] = {0};
		for (int k = 0; k < 3; k++) {
			MTLVertexDescriptor *vd = [MTLVertexDescriptor vertexDescriptor];
			vd.attributes[0].format = MTLVertexFormatFloat;
			vd.attributes[0].bufferIndex = 0;
			vd.layouts[0].stride = k == 2 ? MTLBufferLayoutStrideDynamic : 4;
			vd.layouts[0].stepFunction = k == 0 ? MTLVertexStepFunctionPerInstance : k == 1 ? MTLVertexStepFunctionConstant : MTLVertexStepFunctionPerVertex;
			vd.layouts[0].stepRate = k == 0 ? 2 : k == 1 ? 0 : 1;
			id<MTLLibrary> keep = lib;
			lib = t2Lib;
			id<MTLRenderPipelineState> p = pipeline(@"v_step", @"f_red", MTLPixelFormatRGBA8Unorm, vd, 1, MTLPixelFormatInvalid);
			lib = keep;
			if (!p) continue;
			memset(out.contents, 0, 4 * 32);
			t2Pass(rt, black, nil, ^(id<MTLRenderCommandEncoder> en) {
				[en setRenderPipelineState:p];
				[en setVertexBuffer:out offset:0 atIndex:1];
				if (k == 2)
					[en setVertexBuffer:vb offset:0 attributeStride:8 atIndex:0];
				else
					[en setVertexBuffer:vb offset:0 atIndex:0];
				if (k == 2)
					[en drawPrimitives:MTLPrimitiveTypePoint vertexStart:0 vertexCount:3];
				else
					[en drawPrimitives:MTLPrimitiveTypePoint vertexStart:0 vertexCount:1 instanceCount:4 baseInstance:k == 0 ? 2 : 3];
			});
			const float *o = out.contents;
			for (int i = 0; i < 4; i++) {
				if (k == 0) r14[i] = o[((2 + i) % 8) * 4];
				if (k == 1) r15[i] = o[((3 + i) % 8) * 4];
			}
			if (k == 2) for (int v = 0; v < 3; v++) rdyn[v] = o[v];
		}
		BOOL ok14 = (r14[0] == 12 && r14[1] == 12 && r14[2] == 13 && r14[3] == 13) || (r14[0] == 11 && r14[1] == 11 && r14[2] == 12 && r14[3] == 12);
		result("03-T2-14", ok14, @"step rate 2, base instance 2: %g %g %g %g (candidates 12 12 13 13 / 11 11 12 12; Apple pending)", r14[0], r14[1], r14[2], r14[3]);
		result("03-T2-15", r15[0] == 10 && r15[1] == 10 && r15[2] == 10 && r15[3] == 10, @"constant step, base instance 3: %g %g %g %g (want the first element)",
		       r15[0], r15[1], r15[2], r15[3]);
		result("dynstride", rdyn[0] == 10 && rdyn[1] == 12 && rdyn[2] == 14, @"attributeStride 8: %g %g %g (want 10 12 14)", rdyn[0], rdyn[1], rdyn[2]);
	}
	// visibility results: a covering triangle counted, a clipped one not, Boolean mode, two spans on one offset accumulate
	{
		id<MTLTexture> rt = tex2d(MTLPixelFormatRGBA8Unorm, 16, 16, NO, rtu);
		id<MTLRenderPipelineState> p = t2Pipe(@"v_pos", @"f_red", MTLPixelFormatRGBA8Unorm, MTLPixelFormatInvalid);
		id<MTLBuffer> vis = [dev newBufferWithLength:32 options:MTLResourceStorageModeShared];
		memset(vis.contents, 0xee, 32);
		static const float on[12] = {-1, -1, 0, 1, 3, -1, 0, 1, -1, 3, 0, 1};      // covers all 256 pixels
		static const float off[12] = {-1, -1, 2, 1, 3, -1, 2, 1, -1, 3, 2, 1};     // z = 2: clipped away
		MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
		rp.colorAttachments[0].texture = rt;
		rp.colorAttachments[0].loadAction = MTLLoadActionClear;
		rp.visibilityResultBuffer = vis;
		if (p) {
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			id<MTLRenderCommandEncoder> en = [cb renderCommandEncoderWithDescriptor:rp];
			[en setRenderPipelineState:p];
			[en setVisibilityResultMode:MTLVisibilityResultModeCounting offset:0];
			[en setVertexBytes:on length:sizeof on atIndex:0];
			[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
			[en setVisibilityResultMode:MTLVisibilityResultModeCounting offset:8];
			[en setVertexBytes:off length:sizeof off atIndex:0];
			[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
			[en setVisibilityResultMode:MTLVisibilityResultModeBoolean offset:16];
			[en setVertexBytes:on length:sizeof on atIndex:0];
			[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
			[en setVisibilityResultMode:MTLVisibilityResultModeCounting offset:0]; // accumulates into offset 0
			[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
			[en setVisibilityResultMode:MTLVisibilityResultModeDisabled offset:0];
			[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
			[en endEncoding];
			[cb commit];
			[cb waitUntilCompleted];
		}
		const uint64_t *r = vis.contents;
		BOOL ok = p && r[0] == 512 && r[1] == 0 && r[2] != 0 && r[3] == 0xeeeeeeeeeeeeeeeeull;
		result("visibility", ok, @"counting %llu (want 512), clipped %llu (want 0), boolean %llu (want non-zero), untouched %llx", r[0], r[1], r[2], r[3]);
	}
	// A8Unorm (stored as R8): sampled reads give (0,0,0,a); rendering stores the output's alpha
	{
		id<MTLTexture> a8 = tex2d(MTLPixelFormatA8Unorm, 4, 4, NO, MTLTextureUsageShaderRead | MTLTextureUsageRenderTarget);
		uint8_t src[16];
		for (int i = 0; i < 16; i++) src[i] = (uint8_t)(i * 16);
		src[0] = 200;
		[a8 replaceRegion:MTLRegionMake2D(0, 0, 4, 4) mipmapLevel:0 withBytes:src bytesPerRow:4];
		id<MTLTexture> rt = tex2d(MTLPixelFormatRGBA32Float, 4, 4, NO, rtu);
		id<MTLRenderPipelineState> pr = t2Pipe(@"v_pos", @"f_depthcolor", MTLPixelFormatRGBA32Float, MTLPixelFormatInvalid);
		id<MTLRenderPipelineState> pw = t2Pipe(@"v_pos", @"f_const", MTLPixelFormatA8Unorm, MTLPixelFormatInvalid);
		static const float v[12] = {-1, -1, 0, 1, 3, -1, 0, 1, -1, 3, 0, 1};
		static const float col[4] = {0.2f, 0.4f, 0.6f, 0.75f};
		float r[4] = {0};
		uint8_t w = 0;
		if (pr && pw) {
			t2Pass(rt, black, nil, ^(id<MTLRenderCommandEncoder> en) {
				[en setRenderPipelineState:pr];
				[en setVertexBytes:v length:sizeof v atIndex:0];
				[en setFragmentTexture:a8 atIndex:0];
				[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
			});
			[rt getBytes:r bytesPerRow:64 fromRegion:MTLRegionMake2D(1, 1, 1, 1) mipmapLevel:0]; // f_depthcolor reads texel (0,0)
			t2Pass(a8, black, nil, ^(id<MTLRenderCommandEncoder> en) {
				[en setRenderPipelineState:pw];
				[en setVertexBytes:v length:sizeof v atIndex:0];
				[en setFragmentBytes:col length:16 atIndex:0];
				[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
			});
			[a8 getBytes:&w bytesPerRow:4 fromRegion:MTLRegionMake2D(2, 2, 1, 1) mipmapLevel:0];
		}
		BOOL ok = pr && pw && r[0] == 0 && r[1] == 0 && r[2] == 0 && fabsf(r[3] - 200 / 255.0f) < 1e-6f && (w == 191 || w == 192);
		result("a8unorm", ok, @"read (%g,%g,%g,%g) want (0,0,0,0.784); write alpha 0.75 -> %d (want 191/192)", r[0], r[1], r[2], r[3], w);
	}
	// R4.7.46: a pipeline with two colour formats drawn into a pass with only the first attachment (output 1 dropped)
	{
		id<MTLTexture> rt = tex2d(MTLPixelFormatRGBA8Unorm, 4, 4, NO, rtu);
		MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
		d.vertexFunction = [t2Lib newFunctionWithName:@"v_pos"];
		d.fragmentFunction = [t2Lib newFunctionWithName:@"f_red"];
		d.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
		d.colorAttachments[1].pixelFormat = MTLPixelFormatRGBA8Unorm;
		NSError *pe = nil;
		id<MTLRenderPipelineState> p = [dev newRenderPipelineStateWithDescriptor:d error:&pe];
		static const float v[12] = {-1, -1, 0, 1, 3, -1, 0, 1, -1, 3, 0, 1};
		uint8_t c[4] = {0};
		if (p) {
			t2Pass(rt, black, nil, ^(id<MTLRenderCommandEncoder> en) {
				[en setRenderPipelineState:p];
				[en setVertexBytes:v length:sizeof v atIndex:0];
				[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
			});
			px8(rt, 1, 1, c);
		}
		result("R4.7.46", p && c[0] == 255 && c[3] == 255, @"two-target pipeline in a one-attachment pass: (%d,%d,%d,%d) want red", c[0], c[1], c[2], c[3]);
	}
	// framebuffer fetch ([[color(0)]] input): the second and third draws read what the previous one wrote
	{
		id<MTLTexture> rt = tex2d(MTLPixelFormatRGBA8Unorm, 8, 8, NO, rtu);
		id<MTLRenderPipelineState> pr = t2Pipe(@"v_pos", @"f_red", MTLPixelFormatRGBA8Unorm, MTLPixelFormatInvalid);
		id<MTLRenderPipelineState> pf = t2Pipe(@"v_pos", @"f_fetch", MTLPixelFormatRGBA8Unorm, MTLPixelFormatInvalid);
		static const float v[12] = {-1, -1, 0, 1, 3, -1, 0, 1, -1, 3, 0, 1};
		uint8_t c[4] = {0};
		if (pr && pf) {
			t2Pass(rt, black, nil, ^(id<MTLRenderCommandEncoder> en) {
				[en setVertexBytes:v length:sizeof v atIndex:0];
				[en setRenderPipelineState:pr];
				[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
				[en setRenderPipelineState:pf];
				[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
				[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
			});
			px8(rt, 3, 3, c);
		}
		// red 255 -> 128 -> 64; green 0 -> 128 -> 255
		BOOL ok = pr && pf && abs(c[0] - 64) <= 1 && c[1] >= 254 && c[2] == 0; // 0.5 ties: NVIDIA rounds down (03 §16.5)
		result("fetch", ok, @"framebuffer fetch twice: (%d,%d,%d,%d) want (64,255,0,255)", c[0], c[1], c[2], c[3]);
	}
	// 03-T2-24: vertex_id and base_vertex for an indexed draw with base vertex 100 and a draw from vertex 5
	{
		id<MTLTexture> rt = tex2d(MTLPixelFormatRGBA8Unorm, 4, 4, NO, rtu);
		id<MTLRenderPipelineState> p = t2Pipe(@"v_vid", @"f_red", MTLPixelFormatRGBA8Unorm, MTLPixelFormatInvalid);
		id<MTLBuffer> out = [dev newBufferWithLength:64 options:MTLResourceStorageModeShared];
		uint16_t idx[3] = {0, 1, 2};
		id<MTLBuffer> ib = [dev newBufferWithBytes:idx length:6 options:MTLResourceStorageModeShared];
		uint32_t a[16] = {0}, b[16] = {0};
		for (int k = 0; k < 2 && p; k++) {
			memset(out.contents, 0xff, 64);
			t2Pass(rt, black, nil, ^(id<MTLRenderCommandEncoder> en) {
				[en setRenderPipelineState:p];
				[en setVertexBuffer:out offset:0 atIndex:0];
				if (k == 0)
					[en drawIndexedPrimitives:MTLPrimitiveTypePoint indexCount:3 indexType:MTLIndexTypeUInt16 indexBuffer:ib indexBufferOffset:0
					            instanceCount:1 baseVertex:100 baseInstance:0];
				else
					[en drawPrimitives:MTLPrimitiveTypePoint vertexStart:5 vertexCount:3];
			});
			memcpy(k ? b : a, out.contents, 64);
		}
		// vid % 8 slots: 100..102 -> 4,5,6; 5..7 -> 5,6,7
		BOOL ok = p && a[4] == 100 && a[5] == 101 && a[6] == 102 && a[12] == 100 && b[5] == 5 && b[6] == 6 && b[7] == 7;
		result("03-T2-24", ok, @"indexed: vid %u %u %u base %u; from 5: vid %u %u %u base %u (base unverified for non-indexed)", a[4], a[5], a[6], a[12],
		       b[5], b[6], b[7], b[13]);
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
				// 0.5 is a tie: Metal stores 0x80, NVIDIA 0x7f (accepted difference, spec 03 §16.5)
				if (p[0] != x || p[1] != y || (p[2] != 128 && p[2] != 127) || p[3] != 255) {
					if (bad < 3) printf("  texel (%d,%d): %d %d %d %d\n", x, y, p[0], p[1], p[2], p[3]);
					bad++;
				}
			}
		result("tex-write", ok && !bad, @"RGBA8 16x16 shader write: %d texels wrong (0.5 stored as %d)", bad, px[2]);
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
		id<MTLBuffer> out = [dev newBufferWithLength:7 * 16 options:MTLResourceStorageModeShared];
		id<MTLSamplerState> nearest = samplerWith(MTLSamplerMinMagFilterNearest, MTLSamplerMipFilterNotMipmapped, MTLSamplerAddressModeClampToEdge, MTLCompareFunctionNever, 0);
		// face 3 texel (1,2) gets its own green value, to check the read lands on that texel
		uint8_t mark[4] = {130, 77, 0, 255};
		[c replaceRegion:MTLRegionMake2D(1, 2, 1, 1) mipmapLevel:0 slice:3 withBytes:mark bytesPerRow:4 bytesPerImage:4];
		BOOL ok = runKernel(kernelNamed(@"k_array"), MTLSizeMake(1, 1, 1), @[a, v, c], @[nearest], @[out]);
		const float *o = out.contents;
		float want[7] = {50, 90, 50, 50, 10, 210, 130}; // slice 1, slice 2, z 0.75 -> slice 1, z 1, +X face 0, -Z face 5, face 3 read
		int bad = 0;
		for (int i = 0; i < 7; i++) if (fabsf(o[4 * i] * 255 - want[i]) > 0.01f) bad++;
		if (fabsf(o[25] * 255 - 77) > 0.01f) bad++;
		result("tex-dims", ok && !bad, @"2D array sample/read %.0f %.0f, 3D sample/read %.0f %.0f, cube +X %.0f -Z %.0f read(face 3) %.0f/%.0f", o[0] * 255,
		       o[4] * 255, o[8] * 255, o[12] * 255, o[16] * 255, o[20] * 255, o[24] * 255, o[25] * 255);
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
	// heaps: resources from a heap, its accounting, a texture from it used by a kernel
	{
		MTLHeapDescriptor *hd = [MTLHeapDescriptor new];
		hd.size = 4 << 20;
		hd.storageMode = MTLStorageModePrivate;
		id<MTLHeap> h = [dev newHeapWithDescriptor:hd];
		id<MTLBuffer> b = [h newBufferWithLength:4096 options:MTLResourceStorageModePrivate];
		NSUInteger u1 = h.usedSize;
		MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:16 height:16 mipmapped:NO];
		td.usage = MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite;
		td.storageMode = MTLStorageModePrivate;
		id<MTLTexture> t = [h newTextureWithDescriptor:td];
		BOOL ok = h && b && t && u1 >= 4096 && h.usedSize > u1 && [h maxAvailableSizeWithAlignment:256] <= hd.size - h.usedSize;
		ok = ok && runKernel(kernelNamed(@"k_write"), MTLSizeMake(16, 16, 1), @[t], @[], @[]);
		uint8_t px[4] = {0};
		if (t) {
			id<MTLBuffer> rb = [dev newBufferWithLength:1024 options:MTLResourceStorageModeShared];
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			id<MTLBlitCommandEncoder> bl = [cb blitCommandEncoder];
			[bl copyFromTexture:t sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(3, 5, 0) sourceSize:MTLSizeMake(1, 1, 1) toBuffer:rb
			  destinationOffset:0 destinationBytesPerRow:4 destinationBytesPerImage:4];
			[bl endEncoding];
			[cb commit];
			[cb waitUntilCompleted];
			memcpy(px, rb.contents, 4);
		}
		ok = ok && px[0] == 3 && px[1] == 5;
		result("heap", ok, @"heap 4 MiB: used %lu after a buffer, %lu after a texture; texel (3,5) = %d %d", (unsigned long)u1, (unsigned long)h.usedSize, px[0], px[1]);
	}
	// linear textures over buffers: read one, write another, the buffers see the texels
	{
		id<MTLBuffer> rb = [dev newBufferWithLength:16 * 128 options:MTLResourceStorageModeShared];
		id<MTLBuffer> wb = [dev newBufferWithLength:16 * 128 options:MTLResourceStorageModeShared];
		uint8_t *rp = rb.contents;
		for (int i = 0; i < 16 * 128; i++) rp[i] = (uint8_t)(i * 3);
		MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:16 height:16 mipmapped:NO];
		td.usage = MTLTextureUsageShaderRead;
		td.storageMode = MTLStorageModeShared;
		id<MTLTexture> r = [rb newTextureWithDescriptor:td offset:0 bytesPerRow:128]; // pitch 128 > 64 bytes of texels
		td.usage = MTLTextureUsageShaderWrite;
		id<MTLTexture> w = [wb newTextureWithDescriptor:td offset:0 bytesPerRow:128];
		id<MTLBuffer> out = [dev newBufferWithLength:16 * 16 * 16 options:MTLResourceStorageModeShared];
		BOOL ok = r && w && runKernel(kernelNamed(@"k_read"), MTLSizeMake(16, 16, 1), @[r], @[], @[out]);
		ok = ok && runKernel(kernelNamed(@"k_write"), MTLSizeMake(16, 16, 1), @[w], @[], @[]);
		const float *o = out.contents;
		const uint8_t *wp = wb.contents;
		int bad = 0;
		for (int y = 0; y < 16; y++)
			for (int x = 0; x < 16; x++)
				for (int c = 0; c < 4; c++) {
					if (fabsf(o[(y * 16 + x) * 4 + c] - rp[y * 128 + x * 4 + c] / 255.0f) > 1e-6f) bad++;
					uint8_t want = c == 0 ? x : c == 1 ? y : c == 2 ? 128 : 255;
					uint8_t got = wp[y * 128 + x * 4 + c];
					if (got != want && !(c == 2 && got == 127)) bad++;
				}
		result("tex-linear", ok && !bad, @"textures over buffers (pitch 128): %d of 2048 values wrong (textures %d %d)", bad, r != nil, w != nil);
	}
	// texture arrays as arguments, indexed per thread (T-AIR-54, non-uniform handles)
	{
		NSMutableArray *ts = [NSMutableArray array];
		for (int k = 0; k < 3; k++) {
			id<MTLTexture> t = tex2d(MTLPixelFormatRGBA8Unorm, 1, 1, NO, MTLTextureUsageShaderRead);
			uint8_t px[4] = {(uint8_t)(50 * (k + 1)), 0, 0, 255};
			[t replaceRegion:MTLRegionMake2D(0, 0, 1, 1) mipmapLevel:0 withBytes:px bytesPerRow:4];
			[ts addObject:t];
		}
		id<MTLBuffer> out = [dev newBufferWithLength:16 options:MTLResourceStorageModeShared];
		BOOL ok = runKernel(kernelNamed(@"k_tarr"), MTLSizeMake(3, 1, 1), ts, @[], @[out]);
		const float *o = out.contents;
		ok = ok && fabsf(o[0] * 255 - 50) < 0.01f && fabsf(o[1] * 255 - 100) < 0.01f && fabsf(o[2] * 255 - 150) < 0.01f;
		result("tex-array-arg", ok, @"array<texture2d, 3>[i]: %.0f %.0f %.0f (want 50 100 150)", o[0] * 255, o[1] * 255, o[2] * 255);
	}
	// texture buffers over MTLBuffers (03 §10.9): read, write, width
	{
		id<MTLBuffer> rb = [dev newBufferWithLength:256 options:MTLResourceStorageModeShared];
		id<MTLBuffer> wb = [dev newBufferWithLength:256 options:MTLResourceStorageModeShared];
		float *rv = rb.contents;
		for (int i = 0; i < 32; i++) rv[i] = i * 0.25f;
		MTLTextureDescriptor *td = [MTLTextureDescriptor textureBufferDescriptorWithPixelFormat:MTLPixelFormatRGBA32Float width:8
		                                                                       resourceOptions:MTLResourceStorageModeShared usage:MTLTextureUsageShaderRead];
		id<MTLTexture> r = [rb newTextureWithDescriptor:td offset:0 bytesPerRow:128];
		td.usage = MTLTextureUsageShaderWrite;
		id<MTLTexture> w = [wb newTextureWithDescriptor:td offset:0 bytesPerRow:128];
		id<MTLBuffer> out = [dev newBufferWithLength:9 * 16 options:MTLResourceStorageModeShared];
		BOOL ok = r && w && runKernel(kernelNamed(@"k_tbuf"), MTLSizeMake(8, 1, 1), @[r, w], @[], @[out]);
		const float *o = out.contents, *wv = wb.contents;
		int bad = 0;
		for (int i = 0; i < 32; i++) if (o[i] != i * 0.25f || wv[i] != i * 0.5f) bad++;
		ok = ok && !bad && o[32] == 8 && o[33] == 8;
		result("tex-buffer", ok, @"texture_buffer RGBA32Float x8: %d values wrong, widths %.0f %.0f (textures %d %d)", bad, o[32], o[33], r != nil, w != nil);
	}
	// render pipeline reflection: the fragment function's texture and sampler bindings
	{
		MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
		d.vertexFunction = [texLib newFunctionWithName:@"quad_vs"];
		d.fragmentFunction = [texLib newFunctionWithName:@"quad_fs"];
		d.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
		MTLAutoreleasedRenderPipelineReflection refl = nil;
		NSError *re = nil;
		id<MTLRenderPipelineState> p = [dev newRenderPipelineStateWithDescriptor:d options:MTLPipelineOptionBindingInfo reflection:&refl error:&re];
		NSString *got = @"";
		BOOL tex = NO, smp = NO;
		for (id<MTLBinding> b in refl.fragmentBindings) {
			got = [got stringByAppendingFormat:@"%@:%lu:%lu ", b.name, (unsigned long)b.type, (unsigned long)b.index];
			if (b.type == MTLBindingTypeTexture && b.index == 0 && ((id<MTLTextureBinding>)b).textureType == MTLTextureType2D) tex = YES;
			if (b.type == MTLBindingTypeSampler && b.index == 0) smp = YES;
		}
		result("reflection", p && refl && tex && smp, @"fragment bindings: %@(vertex %lu)", got, (unsigned long)refl.vertexBindings.count);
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

// fconst: function constants (CoreAnimation's Metal renderer picks its kernels through ~50 of them, gpu-cleanroom
// spec/16): every scalar type and a vector, set by index and by name, a code path only a constant enables, and
// is_function_constant_defined for one left unset. The fragment colour encodes what the shader saw.
static NSString *const kFcSource = @"#include <metal_stdlib>\n"
	"using namespace metal;\n"
	"constant bool fcBool [[function_constant(0)]];\n"
	"constant int fcInt [[function_constant(1)]];\n"
	"constant uint fcUint [[function_constant(2)]];\n"
	"constant float fcFloat [[function_constant(3)]];\n"
	"constant half fcHalf [[function_constant(4)]];\n"
	"constant float2 fcVec [[function_constant(5)]];\n"
	"constant bool fcUnset [[function_constant(6)]];\n"
	"constant bool fcNamed [[function_constant(7)]];\n"
	"constant bool hasUnset = is_function_constant_defined(fcUnset);\n"
	"struct VO { float4 p [[position]]; };\n"
	"vertex VO fc_vs(uint v [[vertex_id]]) { float2 q = float2((v & 1) ? 3.0 : -1.0, (v & 2) ? 3.0 : -1.0); VO o; o.p = float4(q, 0, 1); return o; }\n"
	"fragment float4 fc_fs(VO in [[stage_in]]) {\n"
	"  float4 c = float4(0, 0, 0, 1);\n"
	"  if (fcBool) c.r = 1.0;\n"                                   // bool true  -> r 255
	"  c.g = float(fcInt) / 255.0;\n"                               // int 100    -> g 100
	"  c.b = float(fcUint) / 255.0;\n"                              // uint 200   -> b 200
	"  c.a = fcFloat * 0.5 + float(fcHalf) * 0.25 + (fcVec.y - fcVec.x) * 0.0;\n" // float 1, half 1 -> a 0.75
	"  if (fcNamed) c.g += 20.0 / 255.0;\n"                         // by name    -> g 120
	"  if (hasUnset) c.b = 0;\n"                                    // unset: not defined -> b stays
	"  if (fcVec.x > 0.5) c.r = 0.5;\n"                             // float2(0.25, 0.75): r stays 1
	"  return c; }\n";

static void fconstCases(void)
{
	NSError *e = nil;
	id<MTLLibrary> l = [dev newLibraryWithSource:kFcSource options:[MTLCompileOptions new] error:&e];
	if (!l) { result("fconst", NO, @"library: %@", e.localizedDescription); return; }
	MTLFunctionConstantValues *cv = [MTLFunctionConstantValues new];
	bool b = true;
	int32_t i = 100;
	uint32_t u = 200;
	float f = 1.0f;
	__fp16 h = 1.0;
	float v2[2] = {0.25f, 0.75f};
	bool named = true;
	[cv setConstantValue:&b type:MTLDataTypeBool atIndex:0];
	[cv setConstantValue:&i type:MTLDataTypeInt atIndex:1];
	[cv setConstantValue:&u type:MTLDataTypeUInt atIndex:2];
	[cv setConstantValue:&f type:MTLDataTypeFloat atIndex:3];
	[cv setConstantValue:&h type:MTLDataTypeHalf atIndex:4];
	[cv setConstantValue:v2 type:MTLDataTypeFloat2 atIndex:5];
	[cv setConstantValue:&named type:MTLDataTypeBool withName:@"fcNamed"];
	id<MTLFunction> fs = [l newFunctionWithName:@"fc_fs" constantValues:cv error:&e];
	if (!fs) { result("fconst", NO, @"specialisation: %@", e.localizedDescription); return; }
	MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
	d.vertexFunction = [l newFunctionWithName:@"fc_vs"];
	d.fragmentFunction = fs;
	d.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
	id<MTLRenderPipelineState> p = [dev newRenderPipelineStateWithDescriptor:d error:&e];
	if (!p) { result("fconst", NO, @"pipeline: %@", e.localizedDescription); return; }
	MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:4 height:4 mipmapped:NO];
	td.usage = MTLTextureUsageRenderTarget;
	id<MTLTexture> t = [dev newTextureWithDescriptor:td];
	MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
	rp.colorAttachments[0].texture = t;
	rp.colorAttachments[0].loadAction = MTLLoadActionClear;
	id<MTLCommandBuffer> cb = [queue commandBuffer];
	id<MTLRenderCommandEncoder> en = [cb renderCommandEncoderWithDescriptor:rp];
	[en setRenderPipelineState:p];
	[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
	[en endEncoding];
	[cb commit];
	[cb waitUntilCompleted];
	uint8_t px[4];
	[t getBytes:px bytesPerRow:16 fromRegion:MTLRegionMake2D(1, 1, 1, 1) mipmapLevel:0];
	BOOL ok = px[0] == 255 && abs(px[1] - 120) <= 1 && abs(px[2] - 200) <= 1 && abs(px[3] - 191) <= 1;
	result("fconst", ok, @"got %d %d %d %d, want 255 120 200 191 (bool, int+named, uint, float/half)", px[0], px[1], px[2], px[3]);
}

// selfread: passes that sample their own colour target, as CoreAnimation's blend modes and glass do on GPUs without
// programmable blending (Tcim/Tmua/Tmpc... pipelines bind the target as texture 0), ordered with textureBarrier.
// Without feedback-loop usage on the image NVIDIA reads stale tiles along the edge between a quad's two triangles.
static NSString *const kSelfSource = @"#include <metal_stdlib>\n"
	"using namespace metal;\n"
	"struct VO { float4 p [[position]]; };\n"
	"vertex VO self_vs(uint v [[vertex_id]], constant float4 &r [[buffer(0)]]) { VO o;\n"
	"  float2 q = float2((v & 1) ? r.z : r.x, (v & 2) ? r.w : r.y); o.p = float4(q, 0, 1); return o; }\n"
	"fragment float4 self_init(VO in [[stage_in]]) { uint2 c = uint2(in.p.xy);\n"
	"  return float4(c.x & 255, c.y & 255, (c.x ^ c.y) & 255, 255) / 255.0; }\n"
	"fragment float4 self_read(VO in [[stage_in]], texture2d<float> t [[texture(0)]]) {\n"
	"  float4 d = t.read(uint2(in.p.xy)); return float4(1.0 - d.rgb, 1); }\n"
	"fragment float4 self_sample(VO in [[stage_in]], texture2d<float> t [[texture(0)]]) {\n"
	"  constexpr sampler s(coord::pixel, filter::linear); float4 d = t.sample(s, in.p.xy); return float4(1.0 - d.rgb, 1); }\n"
	"fragment float4 self_shift(VO in [[stage_in]], texture2d<float> t [[texture(0)]]) {\n" // what an earlier draw wrote elsewhere
	"  float4 d = t.read(uint2(in.p.xy) - uint2(300, 0)); return float4(1.0 - d.rgb, 1); }\n";

static void selfReadCases(void)
{
	enum { W = 1200, H = 800, N = 60 };
	NSError *e = nil;
	id<MTLLibrary> l = [dev newLibraryWithSource:kSelfSource options:nil error:&e];
	if (!l) { result("selfread", NO, @"library: %@", e.localizedDescription); return; }
	id<MTLRenderPipelineState> p[4];
	NSString *fn[4] = {@"self_init", @"self_read", @"self_sample", @"self_shift"};
	for (int i = 0; i < 4; i++) {
		MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
		d.vertexFunction = [l newFunctionWithName:@"self_vs"];
		d.fragmentFunction = [l newFunctionWithName:fn[i]];
		d.colorAttachments[0].pixelFormat = MTLPixelFormatBGRA8Unorm;
		if (!(p[i] = [dev newRenderPipelineStateWithDescriptor:d error:&e])) { result("selfread", NO, @"pipeline: %@", e.localizedDescription); return; }
	}
	for (int mode = 1; mode <= 3; mode++) {
		MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm width:W height:H mipmapped:NO];
		td.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
		td.storageMode = MTLStorageModePrivate;
		id<MTLTexture> t = [dev newTextureWithDescriptor:td];
		uint32_t *ref = malloc(W * H * 4);
		for (int y = 0; y < H; y++)
			for (int x = 0; x < W; x++) ref[y * W + x] = 0xff000000u | (x & 255) << 16 | (y & 255) << 8 | ((x ^ y) & 255);
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
		rp.colorAttachments[0].texture = t;
		rp.colorAttachments[0].loadAction = MTLLoadActionClear;
		rp.colorAttachments[0].storeAction = MTLStoreActionStore;
		id<MTLRenderCommandEncoder> en = [cb renderCommandEncoderWithDescriptor:rp];
		float full[4] = {-1, -1, 1, 1};
		[en setRenderPipelineState:p[0]];
		[en setVertexBytes:full length:16 atIndex:0];
		[en drawPrimitives:MTLPrimitiveTypeTriangleStrip vertexStart:0 vertexCount:4];
		[en setRenderPipelineState:p[mode]];
		[en setFragmentTexture:t atIndex:0];
		srand(mode);
		for (int k = 0; k < N; k++) {
			int w = 8 + rand() % 290, h = 8 + rand() % 500, x0 = 300 + rand() % (W - 300 - w), y0 = rand() % (H - h);
			float r[4] = {2.0f * x0 / W - 1, 1 - 2.0f * y0 / H, 2.0f * (x0 + w) / W - 1, 1 - 2.0f * (y0 + h) / H};
			[en textureBarrier];
			[en setVertexBytes:r length:16 atIndex:0];
			[en drawPrimitives:MTLPrimitiveTypeTriangleStrip vertexStart:0 vertexCount:4];
			int sh = mode == 3 ? 300 : 0; // w < 300: the source never overlaps the rectangle
			for (int y = y0; y < y0 + h; y++)
				for (int x = x0; x < x0 + w; x++) ref[y * W + x] = ref[y * W + x - sh] ^ 0xffffffu;
		}
		[en endEncoding];
		id<MTLBuffer> out = [dev newBufferWithLength:W * H * 4 options:MTLResourceStorageModeShared];
		id<MTLBlitCommandEncoder> b = [cb blitCommandEncoder];
		[b copyFromTexture:t sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(W, H, 1) toBuffer:out
		  destinationOffset:0 destinationBytesPerRow:W * 4 destinationBytesPerImage:W * H * 4];
		[b endEncoding];
		[cb commit];
		[cb waitUntilCompleted];
		const uint32_t *px = out.contents;
		int bad = 0, bx = -1, by = -1;
		for (int i = 0; i < W * H; i++)
			for (int s = 0; s < 32; s += 8)
				if (abs((int)(px[i] >> s & 255) - (int)(ref[i] >> s & 255)) > (mode == 2 ? 1 : 0)) {
					if (!bad++) { bx = i % W; by = i / W; }
					break;
				}
		const char *names[4] = {0, "selfread-read", "selfread-sample", "selfread-shift"};
		result(names[mode], bad == 0 && cb.status == MTLCommandBufferStatusCompleted, @"%d of %d pixels wrong after %d self-reading quads%@", bad, W * H, N,
		       bad ? [NSString stringWithFormat:@", first at %d,%d", bx, by] : @"");
		free(ref);
	}
}

// mpsint: MPSImageIntegral (public API) on our device against a CPU summed-area table. WindowServer's only compute work
// on the layer is MPSImage's sum_rgba_rows/sum_rgba_columns (window shadows); black opaque shadows pointed here.
static void mpsIntCases(void)
{
	const int W = 37, H = 23;
	struct { MTLPixelFormat src, dst; const char *name; int comps; } fs[] = {
		{MTLPixelFormatRGBA8Unorm, MTLPixelFormatRGBA32Float, "rgba8->rgba32f", 4},
		{MTLPixelFormatBGRA8Unorm, MTLPixelFormatRGBA32Float, "bgra8->rgba32f", 4},
		{MTLPixelFormatR8Unorm, MTLPixelFormatR32Float, "r8->r32f", 1},
		{MTLPixelFormatA8Unorm, MTLPixelFormatR32Float, "a8->r32f", 1},
		{MTLPixelFormatRGBA16Float, MTLPixelFormatRGBA32Float, "rgba16f->rgba32f", 4},
		{MTLPixelFormatR32Float, MTLPixelFormatR32Float, "r32f->r32f", 1},
	};
	srand(7);
	uint8_t px[W * H * 4];
	for (int i = 0; i < W * H * 4; i++) px[i] = (uint8_t)(rand() & 0xff);
	for (size_t f = 0; f < sizeof fs / sizeof *fs; f++) {
		MTLTextureDescriptor *sd = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:fs[f].src width:W height:H mipmapped:NO];
		sd.usage = MTLTextureUsageShaderRead;
		id<MTLTexture> st = [dev newTextureWithDescriptor:sd];
		int bpp = fs[f].src == MTLPixelFormatRGBA16Float ? 8 : fs[f].src == MTLPixelFormatR32Float ? 4 : fs[f].comps;
		float *in = calloc(W * H * 4, sizeof(float));
		NSMutableData *up = [NSMutableData dataWithLength:W * H * bpp];
		for (int i = 0; i < W * H; i++)
			for (int c = 0; c < fs[f].comps; c++) {
				uint8_t v = px[i * 4 + c];
				float x = v / 255.f;
				if (fs[f].src == MTLPixelFormatRGBA16Float) {
					__fp16 hv = (__fp16)x;
					((__fp16 *)up.mutableBytes)[i * 4 + c] = hv;
					x = (float)hv;
				} else if (fs[f].src == MTLPixelFormatR32Float)
					((float *)up.mutableBytes)[i] = x;
				else
					((uint8_t *)up.mutableBytes)[i * bpp + c] = v;
				// what a shader reads: BGRA8 is read as rgba (swizzled by the format); A8 lands in .a, .r reads 0
				int lane = c;
				if (fs[f].src == MTLPixelFormatBGRA8Unorm) lane = c == 0 ? 2 : c == 2 ? 0 : c;
				if (fs[f].src == MTLPixelFormatA8Unorm) lane = 3;
				in[i * 4 + lane] = x;
			}
		[st replaceRegion:MTLRegionMake2D(0, 0, W, H) mipmapLevel:0 withBytes:up.bytes bytesPerRow:W * bpp];
		MTLTextureDescriptor *dd = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:fs[f].dst width:W height:H mipmapped:NO];
		dd.usage = MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite;
		id<MTLTexture> dt = [dev newTextureWithDescriptor:dd];
		MPSImageIntegral *k = [[MPSImageIntegral alloc] initWithDevice:dev];
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		[k encodeToCommandBuffer:cb sourceTexture:st destinationTexture:dt];
		[cb commit];
		[cb waitUntilCompleted];
		int dc = fs[f].dst == MTLPixelFormatR32Float ? 1 : 4;
		float *out = calloc(W * H * dc, sizeof(float));
		[dt getBytes:out bytesPerRow:W * dc * 4 fromRegion:MTLRegionMake2D(0, 0, W, H) mipmapLevel:0];
		// CPU: out(x,y) = sum of in over [0..x]x[0..y], per channel; single-channel destinations get .r
		int bad = 0, firstX = -1, firstY = -1, firstC = 0;
		double maxErr = 0;
		float got0 = 0, want0 = 0;
		for (int y = 0; y < H; y++)
			for (int x = 0; x < W; x++)
				for (int c = 0; c < dc; c++) {
					double sum = 0;
					for (int yy = 0; yy <= y; yy++)
						for (int xx = 0; xx <= x; xx++) sum += in[(yy * W + xx) * 4 + c];
					double e = fabs(out[(y * W + x) * dc + c] - sum);
					if (e > maxErr) maxErr = e;
					if (e > 1e-3 * (1 + sum)) {
						if (!bad) { firstX = x; firstY = y; firstC = c; got0 = out[(y * W + x) * dc + c]; want0 = (float)sum; }
						bad++;
					}
				}
		result([NSString stringWithFormat:@"mpsint-%s", fs[f].name].UTF8String, cb.status == MTLCommandBufferStatusCompleted && !bad,
		       @"%d of %d values wrong (max error %.4f)%@; status %lu %@", bad, W * H * dc, maxErr,
		       bad ? [NSString stringWithFormat:@", first at (%d,%d) c%d: got %.4f want %.4f", firstX, firstY, firstC, got0, want0] : @"",
		       (unsigned long)cb.status, cb.error.localizedDescription ?: @"");
		free(in);
		free(out);
	}
}

// allocperf: what one MTLBuffer costs to make and to free, by size and storage mode (WindowServer and CoreAnimation
// make many small ones); also checks each new buffer reads as zero and keeps what is written into it
static void allocPerfCases(int n)
{
	const NSUInteger sizes[] = {256, 4096, 65536, 1u << 20};
	const MTLResourceOptions modes[] = {MTLResourceStorageModeShared, MTLResourceStorageModePrivate};
	BOOL ok = YES;
	for (int m = 0; m < 2; m++)
		for (NSUInteger si = 0; si < sizeof sizes / sizeof *sizes; si++) {
			NSUInteger len = sizes[si];
			int count = len >= (1u << 20) ? MIN(n, 64) : n;
			NSMutableArray *keep = [NSMutableArray arrayWithCapacity:count];
			CFTimeInterval t0 = CACurrentMediaTime();
			for (int i = 0; i < count; i++) {
				id<MTLBuffer> b = [dev newBufferWithLength:len options:modes[m]];
				if (!b) { ok = NO; break; }
				[keep addObject:b];
			}
			CFTimeInterval t1 = CACurrentMediaTime();
			if (m == 0)
				for (id<MTLBuffer> b in keep) { // zero on arrival, then a pattern that must not leak into neighbours
					const uint8_t *p = b.contents;
					for (NSUInteger k = 0; k < len; k += 61) ok = ok && p[k] == 0;
					memset(b.contents, 0xa5, len);
				}
			NSUInteger kept = keep.count;
			CFTimeInterval t2 = CACurrentMediaTime();
			[keep removeAllObjects];
			CFTimeInterval t3 = CACurrentMediaTime();
			printf("alloc %s %7lu B: %4lu buffers, new %.1f us, release %.1f us each\n", m ? "private" : "shared ", (unsigned long)len,
			       (unsigned long)kept, (t1 - t0) * 1e6 / MAX(kept, 1u), (t3 - t2) * 1e6 / MAX(kept, 1u));
		}
	// sub-allocated neighbours: a GPU fill of one buffer must not touch the next
	id<MTLBuffer> a = [dev newBufferWithLength:256 options:MTLResourceStorageModeShared];
	id<MTLBuffer> b = [dev newBufferWithLength:256 options:MTLResourceStorageModeShared];
	memset(b.contents, 0x11, 256);
	id<MTLCommandBuffer> cb = [queue commandBuffer];
	id<MTLBlitCommandEncoder> bl = [cb blitCommandEncoder];
	[bl fillBuffer:a range:NSMakeRange(0, 256) value:0x77];
	[bl endEncoding];
	[cb commit];
	[cb waitUntilCompleted];
	const uint8_t *pa = a.contents, *pb = b.contents;
	BOOL apart = pa[0] == 0x77 && pa[255] == 0x77 && pb[0] == 0x11 && pb[255] == 0x11;
	// Private buffers are zeroed on the queue without a wait: a new one in the range of a dirty released one, and
	// one released before its zeroing ran, must both be harmless
	BOOL pzero = YES;
	id<MTLBuffer> out = [dev newBufferWithLength:4096 options:MTLResourceStorageModeShared];
	for (int round = 0; round < 8 && pzero; round++) {
		id<MTLBuffer> dirty = [dev newBufferWithLength:4096 options:MTLResourceStorageModePrivate];
		id<MTLCommandBuffer> c1 = [queue commandBuffer];
		id<MTLBlitCommandEncoder> e1 = [c1 blitCommandEncoder];
		[e1 fillBuffer:dirty range:NSMakeRange(0, 4096) value:0xa5];
		[e1 endEncoding];
		[c1 commit];
		[c1 waitUntilCompleted];
		dirty = nil;
		for (int k = 0; k < 4; k++) (void)[dev newBufferWithLength:4096 options:MTLResourceStorageModePrivate]; // made and dropped at once
		id<MTLBuffer> fresh = [dev newBufferWithLength:4096 options:MTLResourceStorageModePrivate];
		id<MTLCommandBuffer> c2 = [queue commandBuffer];
		id<MTLBlitCommandEncoder> e2 = [c2 blitCommandEncoder];
		[e2 copyFromBuffer:fresh sourceOffset:0 toBuffer:out destinationOffset:0 size:4096];
		[e2 endEncoding];
		[c2 commit];
		[c2 waitUntilCompleted];
		const uint8_t *po = out.contents;
		for (int k = 0; k < 4096; k++) pzero = pzero && po[k] == 0;
	}
	result("allocperf", ok && apart && pzero, @"zeroed and written %d, neighbours apart %d, private zero after reuse %d (gpu addresses %llx %llx)",
	       ok, apart, pzero, (unsigned long long)a.gpuAddress, (unsigned long long)b.gpuAddress);
}

// queuespi: the command-queue SPI CoreDisplay and WindowServer call on a new queue (gpu-cleanroom spec 03 step 1);
// signatures from the runtime's protocol descriptions (results/runtime-dump.txt): v@:@, v@:@, c@:Q, Q@:
static void queueSpiCases(void)
{
	id<MTLCommandQueue> q = [dev newCommandQueue];
	static char key;
	dispatch_queue_t cq = dispatch_queue_create("r2test.completion", DISPATCH_QUEUE_SERIAL);
	dispatch_queue_t sq = dispatch_queue_create("r2test.submission", DISPATCH_QUEUE_SERIAL);
	dispatch_queue_set_specific(cq, &key, (void *)1, NULL);
	SEL sc = NSSelectorFromString(@"setCompletionQueue:"), ss = NSSelectorFromString(@"setSubmissionQueue:");
	SEL sp = NSSelectorFromString(@"setGPUPriority:"), gp = NSSelectorFromString(@"getGPUPriority");
	BOOL has = [q respondsToSelector:sc] && [q respondsToSelector:ss] && [q respondsToSelector:sp] && [q respondsToSelector:gp];
	if (!has) { result("queuespi", NO, @"selectors missing"); return; }
	((void (*)(id, SEL, id))objc_msgSend)(q, sc, cq);
	((void (*)(id, SEL, id))objc_msgSend)(q, ss, sq);
	BOOL set = ((BOOL (*)(id, SEL, NSUInteger))objc_msgSend)(q, sp, 3);
	NSUInteger got = ((NSUInteger (*)(id, SEL))objc_msgSend)(q, gp);
	enum { N = 20 };
	static int order[N];
	__block int n = 0;
	__block BOOL onQueue = YES;
	NSMutableArray *cbs = [NSMutableArray array];
	MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:64 height:64 mipmapped:NO];
	td.usage = MTLTextureUsageRenderTarget;
	id<MTLTexture> t = [dev newTextureWithDescriptor:td];
	for (int i = 0; i < N; i++) {
		id<MTLCommandBuffer> cb = [q commandBuffer];
		MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
		rp.colorAttachments[0].texture = t;
		rp.colorAttachments[0].loadAction = MTLLoadActionClear;
		[[cb renderCommandEncoderWithDescriptor:rp] endEncoding];
		[cb addCompletedHandler:^(id<MTLCommandBuffer> c) {
			if (!dispatch_get_specific(&key)) onQueue = NO;
			usleep(1000);
			order[n++] = i;
		}];
		[cb commit];
		[cbs addObject:cb];
	}
	[cbs.lastObject waitUntilCompleted];
	int seen = n; // every handler before waitUntilCompleted returned (R4.6.22), in commit order
	BOOL inOrder = seen == N;
	for (int i = 0; i < seen; i++) inOrder = inOrder && order[i] == i;
	// commitAndWaitUntilSubmitted (CoreDisplay's call) with the submission queue set
	id<MTLCommandBuffer> cb = [q commandBuffer];
	SEL cw = NSSelectorFromString(@"commitAndWaitUntilSubmitted");
	((void (*)(id, SEL))objc_msgSend)(cb, cw);
	BOOL scheduled = cb.status >= MTLCommandBufferStatusScheduled;
	[cb waitUntilCompleted];
	result("queuespi", onQueue && inOrder && set && got == 3 && scheduled && cb.status == MTLCommandBufferStatusCompleted,
	       @"handlers on the completion queue %d, %d of %d before waitUntilCompleted in order %d; priority set %d read %lu; "
	       "commitAndWaitUntilSubmitted scheduled %d", onQueue, seen, N, inOrder, set, (unsigned long)got, scheduled);
}

// cdlib: CoreDisplay's MetalDevice loads its framework's default.metallib and specialises ViewportToNDC, TextureCopy and
// ColorFill with function constants, then builds pipelines for BGR10A2Unorm (format 94) first (gpu-cleanroom spec 01 §2,
// 03 step 1). Black box through the public API only: names, constants and arguments come from Metal's own reflection;
// every constant combination is specialised, and one draw per pipeline runs into an IOSurface with dummy arguments
// (the result's colours are not known, only that the command buffer completes without an error).
static id cdConst(MTLDataType t, int v, void *buf)
{
	switch (t) {
	case MTLDataTypeBool: *(uint8_t *)buf = v != 0; break;
	case MTLDataTypeFloat: *(float *)buf = v; break;
	case MTLDataTypeHalf: *(uint16_t *)buf = v ? 0x3c00 : 0; break;
	default: memset(buf, 0, 16); *(int32_t *)buf = v; break;
	}
	return nil;
}

static void cdlibCases(void)
{
	NSString *path = @"/System/Library/Frameworks/CoreDisplay.framework/Versions/A/Resources/default.metallib";
	NSError *e = nil;
	id<MTLLibrary> l = [dev newLibraryWithURL:[NSURL fileURLWithPath:path] error:&e];
	result("cdlib-load", l != nil, @"%lu functions%s%s", (unsigned long)l.functionNames.count, e ? ": " : "", e ? e.localizedDescription.UTF8String : "");
	if (!l) return;
	// every specialisation is kept: our layer translates when a pipeline is made, so each one gets a pipeline and a draw
	NSMutableDictionary<NSString *, NSMutableArray<id<MTLFunction>> *> *vs = [NSMutableDictionary dictionary], *fs = [NSMutableDictionary dictionary];
	for (NSString *n in [l.functionNames sortedArrayUsingSelector:@selector(compare:)]) {
		id<MTLFunction> f = [l newFunctionWithName:n];
		NSDictionary<NSString *, MTLFunctionConstant *> *cs = f.functionConstantsDictionary;
		NSMutableString *desc = [NSMutableString string];
		NSArray<MTLFunctionConstant *> *list = [cs.allValues sortedArrayUsingComparator:^(MTLFunctionConstant *a, MTLFunctionConstant *b) {
			return [@(a.index) compare:@(b.index)];
		}];
		for (MTLFunctionConstant *c in list) [desc appendFormat:@" %@[%lu] type %lu%s", c.name, (unsigned long)c.index, (unsigned long)c.type, c.required ? " required" : ""];
		printf("cdlib %s: type %lu, %lu constants%s\n", n.UTF8String, (unsigned long)f.functionType, (unsigned long)list.count, desc.UTF8String);
		// integer constants may be bit masks: per constant 0, each of the low 8 bits alone, 0xff and all ones (at most 2
		// constants combined that way, then every 0/1 combination, at most 64 variants)
		static const uint32_t masks[] = {0, 1, 2, 4, 8, 0x10, 0x20, 0x40, 0x80, 0xff, 0xffffffffu};
		const NSUInteger nm = sizeof masks / sizeof *masks;
		BOOL ints = list.count && list.count <= 2;
		for (MTLFunctionConstant *c in list) ints = ints && c.type != MTLDataTypeBool && c.type != MTLDataTypeFloat && c.type != MTLDataTypeHalf;
		NSUInteger combos = ints ? (list.count == 1 ? nm : nm * nm) : list.count > 6 ? 64 : 1u << list.count, ok = 0;
		NSMutableArray<id<MTLFunction>> *all = [NSMutableArray array];
		NSString *err = nil;
		for (NSUInteger m = 0; m < combos; m++) {
			MTLFunctionConstantValues *cv = [MTLFunctionConstantValues new];
			uint8_t buf[16];
			for (NSUInteger i = 0; i < list.count; i++) {
				if (ints) { memset(buf, 0, sizeof buf); *(uint32_t *)buf = masks[i ? m / nm : m % nm]; }
				else cdConst(list[i].type, (m >> i) & 1, buf);
				[cv setConstantValue:buf type:list[i].type atIndex:list[i].index];
			}
			NSError *fe = nil;
			id<MTLFunction> g = [l newFunctionWithName:n constantValues:cv error:&fe];
			if (g) { ok++; [all addObject:g]; }
			else if (!err) err = fe.localizedDescription;
		}
		result([NSString stringWithFormat:@"cdlib-fn-%@", n].UTF8String, ok == combos, @"%lu of %lu specialisations%s%@", (unsigned long)ok,
		       (unsigned long)combos, err ? ": " : "", err ?: @"");
		if (f.functionType == MTLFunctionTypeVertex) vs[n] = all;
		else if (f.functionType == MTLFunctionTypeFragment) fs[n] = all;
	}
	NSDictionary *props = @{(id)kIOSurfaceWidth: @64, (id)kIOSurfaceHeight: @64, (id)kIOSurfaceBytesPerElement: @4,
	                        (id)kIOSurfacePixelFormat: @((uint32_t)'l10r')};
	IOSurfaceRef s = IOSurfaceCreate((__bridge CFDictionaryRef)props);
	MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGR10A2Unorm width:64 height:64 mipmapped:NO];
	td.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
	id<MTLTexture> rt = s ? [dev newTextureWithDescriptor:td iosurface:s plane:0] : nil;
	MTLTextureDescriptor *sd = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm width:64 height:64 mipmapped:NO];
	id<MTLTexture> src = [dev newTextureWithDescriptor:sd];
	for (NSString *vn in vs) for (NSString *fn in fs) {
		NSUInteger good = 0, total = 0;
		NSString *firstErr = nil;
		NSMutableString *args = [NSMutableString string];
		CFTimeInterval t0 = CACurrentMediaTime();
		for (id<MTLFunction> vf in vs[vn]) for (id<MTLFunction> ff in fs[fn]) {
			total++;
			MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
			d.vertexFunction = vf;
			d.fragmentFunction = ff;
			d.colorAttachments[0].pixelFormat = MTLPixelFormatBGR10A2Unorm;
			NSError *pe = nil;
			MTLAutoreleasedRenderPipelineReflection refl = nil;
			id<MTLRenderPipelineState> p = [dev newRenderPipelineStateWithDescriptor:d options:MTLPipelineOptionArgumentInfo reflection:&refl error:&pe];
			if (!p) { if (!firstErr) firstErr = [NSString stringWithFormat:@"pipeline %lu: %@", (unsigned long)total, pe.localizedDescription]; continue; }
			MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
			rp.colorAttachments[0].texture = rt;
			rp.colorAttachments[0].loadAction = MTLLoadActionClear;
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			id<MTLRenderCommandEncoder> en = [cb renderCommandEncoderWithDescriptor:rp];
			[en setRenderPipelineState:p];
			static uint8_t zero[4096];
			for (int stage = 0; stage < 2; stage++)
				for (MTLArgument *a in stage ? refl.fragmentArguments : refl.vertexArguments) {
					if (!a.active) continue;
					if (total == 1)
						[args appendFormat:@" %s:%@[%lu]%s", stage ? "fs" : "vs", a.name, (unsigned long)a.index,
						       a.type == MTLArgumentTypeBuffer ? [NSString stringWithFormat:@"buf%lu", (unsigned long)a.bufferDataSize].UTF8String :
						       a.type == MTLArgumentTypeTexture ? "tex" : a.type == MTLArgumentTypeSampler ? "smp" : "?"];
					if (a.type == MTLArgumentTypeBuffer) {
						NSUInteger n = MIN(MAX(a.bufferDataSize, 16u), sizeof zero);
						if (stage) [en setFragmentBytes:zero length:n atIndex:a.index];
						else [en setVertexBytes:zero length:n atIndex:a.index];
					} else if (a.type == MTLArgumentTypeTexture) {
						if (stage) [en setFragmentTexture:src atIndex:a.index];
						else [en setVertexTexture:src atIndex:a.index];
					}
				}
			[en drawPrimitives:MTLPrimitiveTypeTriangleStrip vertexStart:0 vertexCount:4];
			[en endEncoding];
			[cb commit];
			[cb waitUntilCompleted];
			if (cb.status == MTLCommandBufferStatusCompleted) good++;
			else if (!firstErr) firstErr = [NSString stringWithFormat:@"draw %lu: status %lu %@", (unsigned long)total, (unsigned long)cb.status,
			                                cb.error.localizedDescription ?: @""];
		}
		NSString *name = [NSString stringWithFormat:@"cdlib-%@+%@", vn, fn];
		result(name.UTF8String, good == total, @"%lu of %lu BGR10A2 pipelines drawn into an IOSurface (%.1f ms each)%s%@; arguments%@",
		       (unsigned long)good, (unsigned long)total, (CACurrentMediaTime() - t0) * 1e3 / MAX(total, 1u), firstErr ? ": " : "", firstErr ?: @"", args);
	}
	if (s) CFRelease(s);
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
		if (want(only, @"t2"))
			t2Cases();
		if (want(only, @"fconst"))
			fconstCases();
		if (want(only, @"selfread"))
			selfReadCases();
		if ([only containsObject:@"mpsint"]) // Apple's MPS kernels: only on request
			mpsIntCases();
		if ([only containsObject:@"allocperf"]) // a measurement: only on request
			allocPerfCases(frames);
		if (want(only, @"queuespi"))
			queueSpiCases();
		if ([only containsObject:@"cdlib"]) // Apple's library: only on request
			cdlibCases();

		if (want(only, @"texperf")) { // per pass: a 1024^2 target filled by one linear sample per pixel (compare: vkdraw -t 1024)
			NSError *te = nil;
			if (!texLib) texLib = [dev newLibraryWithSource:kTexSource options:[MTLCompileOptions new] error:&te];
			const int S = 1024;
			id<MTLTexture> t = tex2d(MTLPixelFormatRGBA8Unorm, S, S, NO, MTLTextureUsageShaderRead);
			NSMutableData *d = [NSMutableData dataWithLength:S * S * 4];
			uint32_t *g = d.mutableBytes;
			for (int i = 0; i < S * S; i++) g[i] = 0xff000000u | ((i % S) * 255 / S) | (((i / S) * 255 / S) << 8);
			[t replaceRegion:MTLRegionMake2D(0, 0, S, S) mipmapLevel:0 withBytes:g bytesPerRow:S * 4];
			id<MTLTexture> rt = tex2d(MTLPixelFormatRGBA8Unorm, S, S, NO, MTLTextureUsageRenderTarget);
			id<MTLSamplerState> s = samplerWith(MTLSamplerMinMagFilterLinear, MTLSamplerMipFilterNotMipmapped, MTLSamplerAddressModeClampToEdge,
			                                    MTLCompareFunctionNever, 0);
			id<MTLLibrary> keep = lib;
			lib = texLib;
			id<MTLRenderPipelineState> p = pipeline(@"quad_vs", @"quad_fs", MTLPixelFormatRGBA8Unorm, nil, 1, MTLPixelFormatInvalid);
			lib = keep;
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			for (int f = 0; f < frames && p; f++) {
				MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
				rp.colorAttachments[0].texture = rt;
				rp.colorAttachments[0].loadAction = MTLLoadActionClear;
				id<MTLRenderCommandEncoder> en = [cb renderCommandEncoderWithDescriptor:rp];
				[en setRenderPipelineState:p];
				[en setFragmentTexture:t atIndex:0];
				[en setFragmentSamplerState:s atIndex:0];
				[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
				[en endEncoding];
			}
			CFTimeInterval t0 = CACurrentMediaTime();
			[cb commit];
			[cb waitUntilCompleted];
			double us = (CACurrentMediaTime() - t0) / frames * 1e6;
			uint8_t c[4];
			[rt getBytes:c bytesPerRow:4 fromRegion:MTLRegionMake2D(S / 2, S / 2, 1, 1) mipmapLevel:0];
			result("texperf", p && abs(c[0] - 127) <= 2 && abs(c[1] - 127) <= 2, @"centre %d %d %d %d", c[0], c[1], c[2], c[3]);
			printf("time %d textured passes %dx%d: %.3f us per pass\n", frames, S, S, us);
		}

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
