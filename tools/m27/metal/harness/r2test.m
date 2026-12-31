// SPDX-License-Identifier: MIT
// r2test: T2 rendering cases through the public Metal API (spec 06: tier gates T2-G1/G2, shader cases 03-T2-xx),
// each compared with a CPU reference. One PASS/FAIL line per case.
//   r2test [-n FRAMES] [CASE...]      cases: tri, g1, stagein, tex (T2-G3 textures and samplers), t2 (03-T2-xx), surfperf, perf,
//                                     fconst (function constants: types, index vs name, defined(), guarded paths),
//                                     linked (extern [[visible]] functions from fragmentLinkedFunctions, a null texture),
//                                     selfread (passes sampling their own colour target, with textureBarrier),
//                                     compressed (BC and ASTC textures, with replaceRegion and blits),
//                                     mpsint (MPSImageIntegral, which WindowServer runs for window shadows, vs the CPU),
//                                     allocperf (newBuffer/release time by size and storage mode),
//                                     queuespi (setCompletionQueue:/setSubmissionQueue:/setGPUPriority:, SPI CoreDisplay uses),
//                                     msaa (four samples resolved by store actions, by an empty pass, by shaders),
//                                     pixel-coords (samplers with pixel coordinates where one texel gives way to the next), uniform-promise,
//                                     empty-dispatch (no groups at all between two real jobs, direct and indirect),
//                                     argument-arrays (an argument encoder's arrays of pointers, constants and structs),
//                                     cdlib (CoreDisplay's own metallib, what its MetalDevice builds: gpu-cleanroom spec 01/03),
//                                     import (IOSurfaces and client memory, used in place where the driver can)
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <mach/mach.h>
#import <IOSurface/IOSurface.h>
#import <QuartzCore/QuartzCore.h>
#import <objc/message.h>
#import <MetalPerformanceShaders/MetalPerformanceShaders.h>
#include <math.h>
#include <sys/mman.h>

static NSString *const kSource = @"#include <metal_stdlib>\n"
	"using namespace metal;\n"
	"struct VOut { float4 pos [[position]]; float3 color; };\n"
	"struct ClientArgs { const device uint *p; };\n"
	"fragment float4 client_fs(VOut in [[stage_in]], const device ClientArgs &a [[buffer(0)]]) { return unpack_unorm4x8_to_float(a.p[1]); }\n"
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
	"kernel void k_dynoffset(texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]], device float4 *out [[buffer(0)]],\n"
	"                        const device int2 *off [[buffer(1)]], uint i [[thread_position_in_grid]]) {\n"
	"  out[i] = t.sample(s, float2(1.5 / 4.0), level(0), off[i]); }\n"
	"struct ClientArgs { const device uint *p; };\n"
	"kernel void k_client(const device ClientArgs &a [[buffer(0)]], device uint *out [[buffer(1)]], uint i [[thread_position_in_grid]]) { out[i] = a.p[i]; }\n"
	"kernel void k_dynofflod(texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]], device float4 *out [[buffer(0)]],\n"
	"                        const device int2 *off [[buffer(1)]], const device float3 *at [[buffer(2)]], uint i [[thread_position_in_grid]]) {\n"
	"  out[i] = t.sample(s, at[0].xy, level(at[0].z), off[i]); }\n"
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
	"kernel void k_cube_write(texturecube<float, access::write> c [[texture(0)]], uint3 g [[thread_position_in_grid]]) {\n"
	"  c.write(float4(g.x, g.y, g.z, 255) / 255.0, g.xy, g.z); }\n"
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
	"fragment float4 quad_pick_fs(QOut in [[stage_in]], array<texture2d<float>, 2> ts [[texture(0)]], sampler s [[sampler(0)]]) {\n"
	"  return ts[uint(in.uv.x * 16) & 1].sample(s, in.uv); }\n"
	"kernel void k_sarr(texture2d<float> t [[texture(0)]], array<sampler, 2> ss [[sampler(0)]], device float *out [[buffer(0)]], uint i [[thread_position_in_grid]]) {\n"
	"  out[i] = t.sample(ss[i & 1], float2(1.25, 0.5), level(0)).x; }\n"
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

// a multisampled texture averaged in a shader, as ANGLE (WebGL) brings an antialiased canvas onto its surface
static NSString *const kRsSource = @"#include <metal_stdlib>\nusing namespace metal;\n"
	"struct RsParams { float4 rect; int level; int layer; bool gray; uchar pad[7]; };\n"
	"struct RsOut { float4 pos [[position, center_no_perspective]]; float2 uv [[center_no_perspective, user(locn1)]]; };\n"
	"vertex RsOut rs_strip(uint vid [[vertex_id]], constant RsParams &o [[buffer(0)]]) { RsOut r; r.pos.xy = select(float2(-1), float2(1), bool2(vid & uint2(2, 1)));\n"
	"  r.pos.zw = float2(0, 1); r.uv = select(o.rect.xy, o.rect.zw, bool2(vid & uint2(2, 1))); return r; }\n"
	"vertex RsOut rs_vs(uint vid [[vertex_id]], constant RsParams &o [[buffer(0)]]) { const float2 c[4] = {float2(-1, 1), float2(-1, -1), float2(3, 1), float2(3, -1)};\n"
	"  RsOut r; r.pos = float4(c[vid], 0, 1); r.uv = (c[vid] * float2(.5, -.5) + .5) * (o.rect.zw - o.rect.xy) + o.rect.xy; return r; }\n"
	"fragment float4 rs_flat(RsOut in [[stage_in]]) { return float4(1, 1, 0, 1); }\n"
	"fragment float4 rs_one(RsOut in [[stage_in]], texture2d_ms<float> t [[texture(0)]]) { return t.read(uint2(in.uv * float2(t.get_width(), t.get_height())), 0); }\n"
	"fragment float4 rs_all(RsOut in [[stage_in]], texture2d_ms<float> t [[texture(0)]], constant RsParams &o [[buffer(0)]]) {\n"
	"  uint2 p = uint2(in.uv * float2(t.get_width(), t.get_height())); uint n = t.get_num_samples(); float4 c = 0; for (uint i = 0; i < n; i++) c += t.read(p, i);\n"
	"  c /= float(n); if (o.gray) c = float4(c.rrr, c.a); return c; }\n";

static NSString *const kEmptySource = @"#include <metal_stdlib>\n"
	"using namespace metal;\n"
	"kernel void first(device uint *a [[buffer(0)]], uint i [[thread_position_in_grid]]) { a[i] = 1000 + i; }\n"
	"kernel void spoil(device uint *a [[buffer(0)]], device uint *b [[buffer(1)]], uint i [[thread_position_in_grid]]) { a[i] = 7; b[i] = 7; }\n"
	"kernel void second(device uint *a [[buffer(0)]], device uint *b [[buffer(1)]], uint i [[thread_position_in_grid]]) { b[i] = 2 * a[i] + 1; }\n";

// samplers with pixel coordinates at the places where one texel gives way to the next: the whole numbers (MPS's convolutions
// sample there; a card whose sampler gets y / height rounded down answers with the row above) and just before the next one
static NSString *const kPcSource = @"#include <metal_stdlib>\nusing namespace metal;\n"
	"constexpr sampler near(coord::pixel, filter::nearest, address::clamp_to_edge), lin(coord::pixel, filter::linear, address::clamp_to_edge);\n"
	"static float at(texture2d<float> t, int2 p) { return t.read(uint2(clamp(p, int2(0), int2(t.get_width(), t.get_height()) - 1))).x; }\n"
	"static bool4 foot(texture2d<float> t, int2 p, float4 g) { return bool4(g.w != at(t, p), g.z != at(t, p + int2(1, 0)), g.x != at(t, p + int2(0, 1)), g.y != at(t, p + 1)); }\n"
	"kernel void pc_kernel(texture2d<float> t [[texture(0)]], texture2d_array<float> a [[texture(1)]], texture2d<uint> u [[texture(2)]], device atomic_uint *bad [[buffer(0)]],\n"
	"                      uint2 g [[thread_position_in_grid]]) {\n"
	"  int2 i = int2(g); float2 c = float2(g); float v = at(t, i);\n"
	"  bool wrong[8] = {t.sample(near, c).x != v, t.sample(near, c + 0.5).x != v, t.sample(near, c + 0.99).x != v, t.sample(near, c - 1.0, int2(1, 1)).x != v && g.x && g.y,\n"
	"    any(foot(t, i - 1, t.gather(near, c))), any(foot(t, i, t.gather(near, c + 0.75))), a.sample(near, c, 1).x != v, u.sample(near, c).x != uint(v)};\n"
	"  for (int k = 0; k < 8; k++) if (wrong[k]) atomic_fetch_add_explicit(bad + k, 1, memory_order_relaxed);\n"
	"  if (any(foot(t, i - 1, t.gather(lin, c)))) atomic_fetch_add_explicit(bad + 8, 1, memory_order_relaxed);\n"
	"  if (t.sample(near, c - float2(0.25, 0)).x != at(t, i - int2(1, 0))) atomic_fetch_add_explicit(bad + 9, 1, memory_order_relaxed); }\n"
	"struct PcOut { float4 pos [[position]]; };\n"
	"vertex PcOut pc_vs(uint vid [[vertex_id]]) { PcOut o; o.pos = float4(float2((vid << 1) & 2, vid & 2) * 2.0 - 1.0, 0.0, 1.0); return o; }\n"
	"fragment float4 pc_fs(PcOut in [[stage_in]], texture2d<float> t [[texture(0)]]) { uint2 p = uint2(in.pos.xy); return t.sample(near, float2(p)).x == t.read(p).x ? float4(0, 1, 0, 1) : float4(1, 0, 0, 1); }\n";
// uniform<T>: a promise about a value, which must not change it (MPS's convolutions make it)
static NSString *const kArgArrays = @"#include <metal_stdlib>\nusing namespace metal;\n"
	"struct D { float v; };\nstruct In { constant D *p [[id(0)]]; float k [[id(1)]]; };\n"
	"struct A { array<constant D *, 3> a [[id(0)]]; array<device const D *, 2> b [[id(3)]]; array<float, 2> c [[id(5)]]; float d [[id(7)]]; array<In, 2> e [[id(8)]]; };\n"
	"kernel void args(constant A &x [[buffer(0)]], device float *o [[buffer(1)]]) {\n"
	" for (int i = 0; i < 3; i++) o[i] = x.a[i]->v; o[3] = x.b[0]->v; o[4] = x.b[1]->v; o[5] = x.c[0]; o[6] = x.c[1]; o[7] = x.d;\n"
	" for (int i = 0; i < 2; i++) { o[8 + 2 * i] = x.e[i].p->v; o[9 + 2 * i] = x.e[i].k; } }\n"
	"struct B { array<texture2d<float>, 2> t [[id(0)]]; array<sampler, 2> s [[id(2)]]; array<array<constant D *, 2>, 2> n [[id(4)]]; };\n"
	"kernel void args2(constant B &x [[buffer(0)]], device float *o [[buffer(1)]], array<texture2d<float>, 2> t [[texture(1)]], array<sampler, 2> s [[sampler(1)]]) {\n"
	" for (int i = 0; i < 4; i++) { o[i] = t[i / 2].sample(s[i % 2], float2(1.25, 0.5), level(0)).x; o[4 + i] = x.t[i / 2].sample(x.s[i % 2], float2(1.25, 0.5), level(0)).x; o[8 + i] = x.n[i / 2][i % 2]->v; } }\n";
static NSString *const kUniSource = @"#include <metal_stdlib>\nusing namespace metal;\n"
	"kernel void uni(device uint *out [[buffer(0)]], constant uint2 &o [[buffer(1)]], uint i [[thread_position_in_grid]]) {\n"
	"  uniform<uint> u = make_uniform(o.x); uint2 v = make_uniform(o); out[i] = u * 1000 + v.y * 10 + i; }\n";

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

// A dispatch without groups between two real ones, the second of which reads what the first wrote. Metal takes it and does nothing. Intel's engine hangs on such a walker, and
// a kernel driver that refuses it throws the whole command buffer away, real jobs included
static void emptyDispatchCases(void)
{
	NSError *le = nil;
	id<MTLLibrary> l = [dev newLibraryWithSource:kEmptySource options:nil error:&le];
	id<MTLComputePipelineState> k[3];
	for (int i = 0; i < 3; i++) {
		id<MTLFunction> f = [l newFunctionWithName:@[ @"first", @"spoil", @"second" ][i]];
		k[i] = f ? [dev newComputePipelineStateWithFunction:f error:&le] : nil;
		if (!k[i]) { result("empty-dispatch", NO, @"no pipeline: %@", le.description); return; }
	}
	static const uint32_t none[4][3] = {{0, 2, 3}, {2, 0, 3}, {2, 3, 0}, {0, 0, 0}};
	id<MTLBuffer> ind = [dev newBufferWithBytes:none length:sizeof none options:MTLResourceStorageModeShared];
	const char *const how[3] = {"empty-dispatch-groups", "empty-dispatch-threads", "empty-dispatch-indirect"};
	const MTLSize per = MTLSizeMake(8, 1, 1);
	enum { N = 64 };
	for (int h = 0; h < 3; h++) {
		NSString *why = @"";
		for (int apart = 0; apart < 3; apart++) // all in one encoder, an encoder each, a command buffer each
			for (int z = 0; z < 4; z++) {
				id<MTLBuffer> a = [dev newBufferWithLength:N * 4 options:MTLResourceStorageModeShared], b = [dev newBufferWithLength:N * 4 options:MTLResourceStorageModeShared];
				NSMutableArray<id<MTLCommandBuffer>> *cbs = [NSMutableArray array];
				id<MTLComputeCommandEncoder> e = nil;
				for (int j = 0; j < 3; j++) {
					if (!j || apart == 2) [cbs addObject:[queue commandBuffer]];
					if (!j || apart) e = [cbs.lastObject computeCommandEncoder];
					[e setComputePipelineState:k[j]];
					[e setBuffer:a offset:0 atIndex:0];
					[e setBuffer:b offset:0 atIndex:1];
					const MTLSize no = MTLSizeMake(none[z][0], none[z][1], none[z][2]);
					if (j != 1) [e dispatchThreadgroups:MTLSizeMake(N / 8, 1, 1) threadsPerThreadgroup:per];
					else if (h == 0) [e dispatchThreadgroups:no threadsPerThreadgroup:per];
					else if (h == 1) [e dispatchThreads:no threadsPerThreadgroup:per];
					else [e dispatchThreadgroupsWithIndirectBuffer:ind indirectBufferOffset:z * 12 threadsPerThreadgroup:per];
					if (j == 2 || apart) [e endEncoding];
					if (j == 2 || apart == 2) [cbs.lastObject commit];
				}
				[cbs.lastObject waitUntilCompleted];
				uint32_t wa = 0, wb = 0, lost = 0;
				for (id<MTLCommandBuffer> c in cbs) { [c waitUntilCompleted]; lost += c.status != MTLCommandBufferStatusCompleted; }
				for (uint32_t i = 0; i < N; i++) wa += ((uint32_t *)a.contents)[i] != 1000 + i, wb += ((uint32_t *)b.contents)[i] != 2 * (1000 + i) + 1;
				if (lost || wa || wb) why = [why stringByAppendingFormat:@" [layout %d, %u %u %u: %u command buffers failed, %u and %u of %d wrong]", apart, none[z][0], none[z][1], none[z][2], lost, wa, wb, N];
			}
		result(how[h], !why.length, @"12 ways, both jobs around it%@", why.length ? why : @" right");
	}
}

static id<MTLLibrary> texLib;
static id<MTLComputePipelineState> kernelNamed(NSString *n)
{
	NSError *e = nil;
	if (!texLib) texLib = [dev newLibraryWithSource:kTexSource options:[MTLCompileOptions new] error:nil];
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

// client memory the GPU uses in place (VK_EXT_external_memory_host): what the processor wrote is what the GPU reads and the other way
// round, a changed surface goes up again, and bytes beside the picture stay
// The program lets go of a buffer over its own memory while a command buffer still uses it, also one with unretained references: the pages
// come back (deallocator) only when that is through. Metal leaves this to the program for unretained references; the layer is kinder,
// because the GPU would read and write pages that are something else by then.
static void clientLifeCases(void)
{
	static const char *const how[] = {"copied by a blit", "bound to a kernel", "kernel, useResource", "drawing, useResource"};
	const size_t big = 1 << 20, small = 16 << 10; // used in place, copied in and out
	id<MTLRenderPipelineState> rp = pipeline(@"tri_vs", @"client_fs", MTLPixelFormatRGBA8Unorm, nil, 1, MTLPixelFormatInvalid);
	id<MTLComputePipelineState> kp = kernelNamed(@"k_client");
	for (int un = 0; un < 2; un++) {
		int bad = 0;
		for (int c = 0; c < 8; c++) {
			const size_t n = c & 1 ? small : big;
			const int h = c / 2;
			uint32_t *mem = mmap(NULL, n, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
			const uint32_t want1 = 2654435761u + c, want9 = 9 * 2654435761u + c;
			__block int freed = 0;
			int early = 0;
			id<MTLBuffer> out = [dev newBufferWithLength:big options:MTLResourceStorageModeShared];
			id<MTLBuffer> args = [dev newBufferWithLength:16 options:MTLResourceStorageModeShared];
			id<MTLTexture> rt = tex2d(MTLPixelFormatRGBA8Unorm, 8, 8, NO, MTLTextureUsageRenderTarget);
			id<MTLCommandBuffer> cb;
			@autoreleasepool {
				id<MTLBuffer> b = [dev newBufferWithBytesNoCopy:mem length:n options:MTLResourceStorageModeShared deallocator:^(void *p, NSUInteger l) {
					memset(p, 0xee, l); // somebody else's by now
					freed++;
				}];
				*(uint64_t *)args.contents = b.gpuAddress;
				for (size_t i = 0; i < n / 4; i++) mem[i] = (uint32_t)i * 2654435761u + c; // after the buffer was made: copied memory goes in at the commit
				cb = un ? [queue commandBufferWithUnretainedReferences] : [queue commandBuffer];
				if (h == 0) {
					id<MTLBlitCommandEncoder> e = [cb blitCommandEncoder];
					[e copyFromBuffer:b sourceOffset:0 toBuffer:out destinationOffset:0 size:n];
					[e endEncoding];
				} else if (h < 3) {
					id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
					[e setComputePipelineState:kp];
					[e setBuffer:args offset:0 atIndex:0];
					[e setBuffer:out offset:0 atIndex:1];
					if (h == 1) [e setBuffer:b offset:0 atIndex:2];
					else [e useResource:b usage:MTLResourceUsageRead];
					[e dispatchThreads:MTLSizeMake(16, 1, 1) threadsPerThreadgroup:MTLSizeMake(16, 1, 1)];
					[e endEncoding];
				} else {
					MTLRenderPassDescriptor *d = [MTLRenderPassDescriptor renderPassDescriptor];
					d.colorAttachments[0].texture = rt;
					d.colorAttachments[0].loadAction = MTLLoadActionClear;
					d.colorAttachments[0].storeAction = MTLStoreActionStore;
					id<MTLRenderCommandEncoder> e = [cb renderCommandEncoderWithDescriptor:d];
					static const float all[] = {-1, -1, 3, -1, -1, 3};
					[e setRenderPipelineState:rp];
					[e setVertexBytes:all length:sizeof all atIndex:0];
					[e setVertexBytes:kCol length:sizeof kCol atIndex:1];
					[e setFragmentBuffer:args offset:0 atIndex:0];
					[e useResource:b usage:MTLResourceUsageRead stages:MTLRenderStageFragment];
					[e drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
					[e endEncoding];
				}
				b = nil;
			}
			early = freed;
			@autoreleasepool {
				[cb commit];
				[cb waitUntilCompleted];
			}
			const BOOL done = cb.status == MTLCommandBufferStatusCompleted;
			cb = nil;
			for (int w = 0; w < 200 && !freed; w++) usleep(10000);
			uint32_t got = ((uint32_t *)out.contents)[9], want = want9;
			if (h == 3) {
				[rt getBytes:&got bytesPerRow:4 fromRegion:MTLRegionMake2D(4, 4, 1, 1) mipmapLevel:0];
				want = want1;
			}
			if (!done || early || freed != 1 || got != want) {
				bad++;
				printf("  %s, %s memory: given back %d times before the commit, %d in all, read %08x want %08x\n", how[h], c & 1 ? "copied" : "in place", early, freed, got, want);
			}
			if (freed) munmap(mem, n);
		}
		result(un ? "client-life, unretained" : "client-life", !bad, @"8 uses of client memory whose buffer is let go before the commit: %d wrong", bad);
	}
}

static void importCases(void)
{
	const NSUInteger W = 2880, H = 1800;
	IOSurfaceRef s = IOSurfaceCreate((__bridge CFDictionaryRef)@{(id)kIOSurfaceWidth: @(W), (id)kIOSurfaceHeight: @(H), (id)kIOSurfaceBytesPerElement: @4,
	                                                              (id)kIOSurfaceBytesPerRow: @(W * 4 + 256), (id)kIOSurfacePixelFormat: @((uint32_t)'BGRA')});
	MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm width:W height:H mipmapped:NO];
	td.usage = MTLTextureUsageShaderRead | MTLTextureUsageRenderTarget;
	id<MTLTexture> t = [dev newTextureWithDescriptor:td iosurface:s plane:0];
	id<MTLBuffer> out = [dev newBufferWithLength:W * H * 4 options:MTLResourceStorageModeShared];
	const size_t bpr = IOSurfaceGetBytesPerRow(s);
	uint32_t *px = IOSurfaceGetBaseAddress(s);
	int badUp = 0, badDown = 0, beside = 0;
	double up = 0, down = 0;
	for (uint32_t round = 0; round < 8; round++) {
		IOSurfaceLock(s, 0, NULL);
		for (NSUInteger y = 0; y < H; y++)
			for (NSUInteger x = 0; x < bpr / 4; x++) px[y * bpr / 4 + x] = x < W ? (uint32_t)(y * W + x) * 2654435761u + round : 0xdeadbeef;
		IOSurfaceUnlock(s, 0, NULL);
		CFTimeInterval t0 = CACurrentMediaTime();
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		id<MTLBlitCommandEncoder> b = [cb blitCommandEncoder];
		[b copyFromTexture:t sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(W, H, 1) toBuffer:out
		        destinationOffset:0 destinationBytesPerRow:W * 4 destinationBytesPerImage:W * H * 4];
		[b endEncoding];
		[cb commit];
		[cb waitUntilCompleted];
		CFTimeInterval t1 = CACurrentMediaTime();
		const uint32_t *o = out.contents;
		for (NSUInteger i = 0; i < W * H; i++) badUp += o[i] != (uint32_t)i * 2654435761u + round;
		const uint32_t seed = IOSurfaceGetSeed(s);
		uint32_t *w = out.contents;
		for (NSUInteger i = 0; i < W * H; i++) w[i] = ~w[i];
		CFTimeInterval t2 = CACurrentMediaTime();
		cb = [queue commandBuffer];
		b = [cb blitCommandEncoder];
		[b copyFromBuffer:out sourceOffset:0 sourceBytesPerRow:W * 4 sourceBytesPerImage:W * H * 4 sourceSize:MTLSizeMake(W, H, 1) toTexture:t
		        destinationSlice:0 destinationLevel:0 destinationOrigin:MTLOriginMake(0, 0, 0)];
		[b endEncoding];
		[cb commit];
		[cb waitUntilCompleted];
		CFTimeInterval t3 = CACurrentMediaTime();
		badDown += IOSurfaceGetSeed(s) == seed; // the others must see that it changed
		IOSurfaceLock(s, kIOSurfaceLockReadOnly, NULL);
		for (NSUInteger y = 0; y < H; y++)
			for (NSUInteger x = 0; x < bpr / 4; x++) {
				if (x < W) badDown += px[y * bpr / 4 + x] != w[y * W + x];
				else beside += px[y * bpr / 4 + x] != 0xdeadbeef;
			}
		IOSurfaceUnlock(s, kIOSurfaceLockReadOnly, NULL);
		if (round) up += t1 - t0, down += t3 - t2;
	}
	result("import-surface", t && !badUp && !badDown && !beside, @"2880x1800, 8 rounds: %d pixels wrong on the GPU, %d back, %d beside the picture; %.2f ms up, %.2f ms back",
	       badUp, badDown, beside, up / 7 * 1e3, down / 7 * 1e3);
	CFRelease(s);

	const size_t n = 3 << 20;
	int bad = 0;
	__block int freed = 0;
	for (int round = 0; round < 32; round++) @autoreleasepool {
		uint32_t *mem = mmap(NULL, n, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
		id<MTLBuffer> c = [dev newBufferWithBytesNoCopy:mem length:n options:MTLResourceStorageModeShared deallocator:^(void *p, NSUInteger l) {
			munmap(p, l);
			freed++;
		}];
		bad += c.contents != mem;
		for (size_t i = 0; i < n / 4; i++) mem[i] = (uint32_t)i ^ round;
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		id<MTLBlitCommandEncoder> b = [cb blitCommandEncoder];
		[b copyFromBuffer:c sourceOffset:0 toBuffer:out destinationOffset:0 size:n];
		[b fillBuffer:c range:NSMakeRange(n / 2, n / 2) value:0x5a];
		[b endEncoding];
		[cb commit];
		[cb waitUntilCompleted];
		const uint32_t *o = out.contents;
		for (size_t i = 0; i < n / 4; i++) bad += o[i] != ((uint32_t)i ^ round) || mem[i] != (i < n / 8 ? ((uint32_t)i ^ round) : 0x5a5a5a5a);
	}
	result("import-buffer", !bad && freed == 32, @"32 buffers over 3 MiB of client memory: %d words wrong, %d given back", bad, freed);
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
		BOOL cOK = near4(o + 4, 10 / 255.f, 20 / 255.f, 30 / 255.f, 40 / 255.f, 1e-6f); // lodMinClamp 1 applies to level(0) (seen on an M5)
		result("tex-sample", ok && nOK && lOK && l1OK && cOK, @"nearest %d linear %d level(1) %d explicit level obeys lodMinClamp %d (centre linear %.4f %.4f %.4f)", nOK,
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
	// a texel offset that is not a constant (MPSImageLanczosScale samples like this)
	{
		id<MTLTexture> t = tex2d(MTLPixelFormatRGBA8Unorm, 4, 4, NO, MTLTextureUsageShaderRead);
		uint8_t px[64];
		for (int i = 0; i < 16; i++) { px[4 * i] = 10 * (i % 4); px[4 * i + 1] = 10 * (i / 4); px[4 * i + 2] = 0; px[4 * i + 3] = 255; }
		[t replaceRegion:MTLRegionMake2D(0, 0, 4, 4) mipmapLevel:0 withBytes:px bytesPerRow:16];
		int off[8] = {0, 0, 1, 0, -1, 2, 2, -1}; // from texel (1,1)
		id<MTLBuffer> ob = [dev newBufferWithBytes:off length:sizeof off options:MTLResourceStorageModeShared];
		id<MTLBuffer> out = [dev newBufferWithLength:64 options:MTLResourceStorageModeShared];
		id<MTLSamplerState> nearest = samplerWith(MTLSamplerMinMagFilterNearest, MTLSamplerMipFilterNotMipmapped, MTLSamplerAddressModeClampToEdge, MTLCompareFunctionNever, 0);
		BOOL ok = runKernel(kernelNamed(@"k_dynoffset"), MTLSizeMake(4, 1, 1), @[t], @[nearest], @[out, ob]);
		const float *o = out.contents;
		int bad = 0;
		for (int i = 0; i < 4; i++)
			if (!near4(o + 4 * i, 10 * (1 + off[2 * i]) / 255.f, 10 * (1 + off[2 * i + 1]) / 255.f, 0, 1, 1e-6f)) bad++;
		result("tex-dynoffset", ok && !bad, @"4 variable offsets: %d wrong", bad);
		// the same offsets with a level the texture has not (the last one is read), with coordinates in pixels, and on a smaller level
		// with and without a mip filter (without: level 0 is read, and a texel is one of level 0)
		id<MTLTexture> m = tex2d(MTLPixelFormatRGBA8Unorm, 8, 8, YES, MTLTextureUsageShaderRead);
		uint8_t p0[256];
		for (int i = 0; i < 64; i++) { p0[4 * i] = 100 + 10 * (i % 8); p0[4 * i + 1] = 100 + 10 * (i / 8); p0[4 * i + 2] = 0; p0[4 * i + 3] = 255; }
		[m replaceRegion:MTLRegionMake2D(0, 0, 8, 8) mipmapLevel:0 withBytes:p0 bytesPerRow:32];
		[m replaceRegion:MTLRegionMake2D(0, 0, 4, 4) mipmapLevel:1 withBytes:px bytesPerRow:16];
		id<MTLSamplerState> mip = samplerWith(MTLSamplerMinMagFilterNearest, MTLSamplerMipFilterNearest, MTLSamplerAddressModeClampToEdge, MTLCompareFunctionNever, 0);
		MTLSamplerDescriptor *sd = [MTLSamplerDescriptor new];
		sd.normalizedCoordinates = NO;
		id<MTLSamplerState> pixel = [dev newSamplerStateWithDescriptor:sd];
		const struct { const char *name; __unsafe_unretained id<MTLTexture> t; __unsafe_unretained id<MTLSamplerState> s; float at, lod; int base, x; } k[] = {
			{"tex-dynoffset, no such level", t, mip, 1.5 / 4, 3, 0, 1}, {"tex-dynoffset, pixels", t, pixel, 1.5, 0, 0, 1},
			{"tex-dynoffset, level 1", m, mip, 1.5 / 4, 1, 0, 1}, {"tex-dynoffset, no mip filter", m, nearest, 2.5 / 8, 1, 100, 2}};
		for (size_t c = 0; c < sizeof k / sizeof *k; c++) {
			float at[4] = {k[c].at, k[c].at, k[c].lod, 0};
			memset(out.contents, 0, 64);
			ok = runKernel(kernelNamed(@"k_dynofflod"), MTLSizeMake(4, 1, 1), @[k[c].t], @[k[c].s], @[out, ob, [dev newBufferWithBytes:at length:sizeof at options:MTLResourceStorageModeShared]]);
			bad = 0;
			for (int i = 0; i < 4; i++) {
				const float x = (k[c].base + 10 * (k[c].x + off[2 * i])) / 255.f, y = (k[c].base + 10 * (k[c].x + off[2 * i + 1])) / 255.f;
				if (!near4(o + 4 * i, x, y, 0, 1, 1e-6f)) {
					bad++;
					printf("  offset %d %d: %.0f %.0f want %.0f %.0f\n", off[2 * i], off[2 * i + 1], o[4 * i] * 255, o[4 * i + 1] * 255, x * 255, y * 255);
				}
			}
			result(k[c].name, ok && !bad, @"4 variable offsets: %d wrong", bad);
		}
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
	// a kernel writes every texel of a cube's six faces (SceneKit makes its environment maps that way)
	{
		MTLTextureDescriptor *cd = [MTLTextureDescriptor textureCubeDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm size:4 mipmapped:NO];
		cd.usage = MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite;
		id<MTLTexture> c = [dev newTextureWithDescriptor:cd];
		BOOL ok = runKernel(kernelNamed(@"k_cube_write"), MTLSizeMake(4, 4, 6), @[c], @[], @[]);
		int bad = 0;
		for (int s = 0; s < 6; s++) {
			uint8_t px[64];
			[c getBytes:px bytesPerRow:16 bytesPerImage:64 fromRegion:MTLRegionMake2D(0, 0, 4, 4) mipmapLevel:0 slice:s];
			for (int i = 0; i < 16; i++) bad += px[4 * i] != i % 4 || px[4 * i + 1] != i / 4 || px[4 * i + 2] != s || px[4 * i + 3] != 255;
		}
		result("tex-cube-write", ok && !bad, @"%d of 96 texels wrong", bad);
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
	// linear textures over client memory (newBufferWithBytesNoCopy, 1 MiB: past sub-allocation), made and dropped three
	// times as WindowServer does while scrolling: the layer recycles their memory and images (plist Recycle), so each
	// round must read its own bytes, never an earlier round's
	{
		__block int freed = 0;
		int bad = 0, made = 0;
		for (int round = 0; round < 3; round++) @autoreleasepool {
			const NSUInteger W = 512, H = 512, len = W * H * 4;
			void *mem = NULL;
			if (posix_memalign(&mem, 16384, len)) break;
			uint8_t *p = mem;
			for (NSUInteger i = 0; i < len; i++) p[i] = (uint8_t)(i * 7 + round * 53);
			id<MTLBuffer> b = [dev newBufferWithBytesNoCopy:mem length:len options:MTLResourceStorageModeShared deallocator:^(void *q, NSUInteger l) {
				free(q);
				freed++;
			}];
			MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:W height:H mipmapped:NO];
			td.usage = MTLTextureUsageShaderRead;
			td.storageMode = MTLStorageModeShared;
			id<MTLTexture> r = [b newTextureWithDescriptor:td offset:0 bytesPerRow:W * 4];
			id<MTLBuffer> out = [dev newBufferWithLength:16 * 16 * 16 options:MTLResourceStorageModeShared];
			if (!b || !r || !runKernel(kernelNamed(@"k_read"), MTLSizeMake(16, 16, 1), @[r], @[], @[out])) continue;
			made++;
			const float *o = out.contents;
			for (int y = 0; y < 16; y++)
				for (int x = 0; x < 16; x++)
					for (int c = 0; c < 4; c++)
						if (fabsf(o[(y * 16 + x) * 4 + c] - p[y * W * 4 + x * 4 + c] / 255.0f) > 1e-6f) bad++;
		}
		for (int i = 0; i < 100 && freed < 3; i++) usleep(10000); // the last one is let go when its command buffer's handlers ran
		result("tex-linear-reuse", made == 3 && !bad && freed == 3, @"3 rounds of 1 MiB client memory + linear texture: %d made, %d of 3072 values wrong, %d freed",
		       made, bad, freed);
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
		// and samplers: 1.25 is the last texel clamped, the first one repeated
		id<MTLTexture> two = tex2d(MTLPixelFormatRGBA8Unorm, 2, 1, NO, MTLTextureUsageShaderRead);
		const uint8_t row[8] = {50, 0, 0, 255, 200, 0, 0, 255};
		[two replaceRegion:MTLRegionMake2D(0, 0, 2, 1) mipmapLevel:0 withBytes:row bytesPerRow:8];
		NSArray *ss = @[samplerWith(MTLSamplerMinMagFilterNearest, MTLSamplerMipFilterNotMipmapped, MTLSamplerAddressModeClampToEdge, MTLCompareFunctionNever, 0),
		                samplerWith(MTLSamplerMinMagFilterNearest, MTLSamplerMipFilterNotMipmapped, MTLSamplerAddressModeRepeat, MTLCompareFunctionNever, 0)];
		memset(out.contents, 0, 16);
		ok = runKernel(kernelNamed(@"k_sarr"), MTLSizeMake(2, 1, 1), @[two], ss, @[out]);
		ok = ok && fabsf(o[0] * 255 - 200) < 0.01f && fabsf(o[1] * 255 - 50) < 0.01f;
		result("sampler-array-arg", ok, @"array<sampler, 2>[i]: %.0f %.0f (want 200 50)", o[0] * 255, o[1] * 255);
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
		NSString *fs[4] = {@"quad_fs", @"quad_level_fs", @"quad_bias_fs", @"quad_pick_fs"}; // the last picks one of two per pixel column: the level must not change
		int wantLevel[4] = {2, 1, 3, 2};
		int got[4] = {-1, -1, -1, -1};
		id<MTLLibrary> keep = lib;
		lib = texLib;
		for (int i = 0; i < 4; i++) {
			id<MTLRenderPipelineState> p = pipeline(@"quad_vs", fs[i], MTLPixelFormatRGBA8Unorm, nil, 1, MTLPixelFormatInvalid);
			if (!p) continue;
			MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
			rp.colorAttachments[0].texture = rt;
			rp.colorAttachments[0].loadAction = MTLLoadActionClear;
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			id<MTLRenderCommandEncoder> en = [cb renderCommandEncoderWithDescriptor:rp];
			[en setRenderPipelineState:p];
			[en setFragmentTexture:t atIndex:0];
			[en setFragmentTexture:t atIndex:1];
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
		BOOL ok = got[0] == wantLevel[0] && got[1] == wantLevel[1] && got[2] == wantLevel[2] && got[3] == wantLevel[3];
		result("tex-fragment", ok, @"64x64 mipmapped on 16x16: implicit level %d (want 2), level(1) %d (want 1), bias(1) %d (want 3), one of two textures %d (want 2)", got[0], got[1], got[2], got[3]);
	}
}

// one block of a single colour: the encodings whose endpoints are easy to write down. rgba: 8 bits each, tol: what is lost
static BOOL solidBlock(MTLPixelFormat f, const uint8_t c[4], uint8_t *b)
{
	memset(b, 0, 16);
	const uint16_t k = (uint16_t)((c[0] >> 3) << 11 | (c[1] >> 2) << 5 | c[2] >> 3);
	switch (f) {
	case MTLPixelFormatBC1_RGBA: memcpy(b, &k, 2); memcpy(b + 2, &k, 2); return YES;
	case MTLPixelFormatBC2_RGBA: memset(b, (c[3] >> 4) * 17, 8); memcpy(b + 8, &k, 2); memcpy(b + 10, &k, 2); return YES;
	case MTLPixelFormatBC3_RGBA: b[0] = b[1] = c[3]; memcpy(b + 8, &k, 2); memcpy(b + 10, &k, 2); return YES;
	case MTLPixelFormatBC4_RUnorm: b[0] = b[1] = c[0]; return YES;
	case MTLPixelFormatBC5_RGUnorm: b[0] = b[1] = c[0]; b[8] = b[9] = c[1]; return YES;
	case MTLPixelFormatBC7_RGBAUnorm: { // mode 6: 7 bits per endpoint and channel, and a shared lowest bit
		unsigned __int128 v = 1 << 6;
		for (int i = 0; i < 8; i++) v |= (unsigned __int128)(c[i / 2] >> 1) << (7 + 7 * i);
		v |= (unsigned __int128)3 << 63;
		memcpy(b, &v, 16);
		return YES;
	}
	default: // ASTC: a void-extent block, 16 bits per channel
		memcpy(b, (uint8_t[]){0xfc, 0xfd, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff}, 8);
		for (int i = 0; i < 4; i++) b[8 + 2 * i] = b[9 + 2 * i] = c[i];
		return YES;
	}
}
static void compressedCases(void)
{
	static const struct { const char *name; MTLPixelFormat f; int w, h, bytes, channels, tol; } k[] = {
		{"BC1", MTLPixelFormatBC1_RGBA, 4, 4, 8, 3, 8}, {"BC2", MTLPixelFormatBC2_RGBA, 4, 4, 16, 4, 16}, {"BC3", MTLPixelFormatBC3_RGBA, 4, 4, 16, 4, 8},
		{"BC4", MTLPixelFormatBC4_RUnorm, 4, 4, 8, 1, 1}, {"BC5", MTLPixelFormatBC5_RGUnorm, 4, 4, 16, 2, 1}, {"BC7", MTLPixelFormatBC7_RGBAUnorm, 4, 4, 16, 4, 1},
		{"ASTC 4x4", MTLPixelFormatASTC_4x4_LDR, 4, 4, 16, 4, 1}, {"ASTC 6x5", MTLPixelFormatASTC_6x5_LDR, 6, 5, 16, 4, 1},
		{"ASTC 8x8", MTLPixelFormatASTC_8x8_LDR, 8, 8, 16, 4, 1}, {"ASTC 12x12", MTLPixelFormatASTC_12x12_LDR, 12, 12, 16, 4, 1}};
	for (size_t i = 0; i < sizeof k / sizeof *k; i++) {
		const int W = 45, H = 34, levels = 4; // edges inside a block at every level
		id<MTLTexture> t = tex2d(k[i].f, W, H, YES, MTLTextureUsageShaderRead);
		if (!t) {
			result(k[i].name, k[i].name[0] == 'A', @"the device has none of it");
			continue;
		}
		int bad = 0, off = 0;
		for (int l = 0; l < levels; l++) {
			const int w = W >> l, h = H >> l, bw = (w + k[i].w - 1) / k[i].w, bh = (h + k[i].h - 1) / k[i].h;
			uint8_t blocks[12 * 9 * 16], colour[12 * 9][4];
			for (int n = 0; n < bw * bh; n++) {
				for (int c = 0; c < 4; c++) colour[n][c] = (uint8_t)(17 + 61 * n + 83 * c + 29 * l) | 1;
				uint8_t b[16];
				solidBlock(k[i].f, colour[n], b);
				memcpy(blocks + n * k[i].bytes, b, k[i].bytes);
			}
			if (l & 1) { // the blit's way, in whole blocks
				id<MTLBuffer> src = [dev newBufferWithBytes:blocks length:sizeof blocks options:MTLResourceStorageModeShared];
				id<MTLCommandBuffer> cb = [queue commandBuffer];
				id<MTLBlitCommandEncoder> e = [cb blitCommandEncoder];
				[e copyFromBuffer:src sourceOffset:0 sourceBytesPerRow:bw * k[i].bytes sourceBytesPerImage:0 sourceSize:MTLSizeMake(bw * k[i].w, bh * k[i].h, 1)
				        toTexture:t destinationSlice:0 destinationLevel:l destinationOrigin:MTLOriginMake(0, 0, 0)];
				[e endEncoding];
				[cb commit];
				[cb waitUntilCompleted];
			} else
				[t replaceRegion:MTLRegionMake2D(0, 0, w, h) mipmapLevel:l withBytes:blocks bytesPerRow:bw * k[i].bytes];
			id<MTLTexture> v = [t newTextureViewWithPixelFormat:k[i].f textureType:MTLTextureType2D levels:NSMakeRange(l, 1) slices:NSMakeRange(0, 1)];
			id<MTLBuffer> out = [dev newBufferWithLength:16 * 16 * 16 options:MTLResourceStorageModeShared];
			if (!runKernel(kernelNamed(@"k_read"), MTLSizeMake(MIN(16, w), MIN(16, h), 1), @[v], @[], @[out])) bad++;
			const float *o = out.contents;
			for (int y = 0; y < MIN(16, h); y++)
				for (int x = 0; x < MIN(16, w); x++)
					for (int c = 0; c < k[i].channels; c++) {
						int d = abs((int)lroundf(o[(y * 16 + x) * 4 + c] * 255) - colour[y / k[i].h * bw + x / k[i].w][c]);
						bad += d > k[i].tol;
						off = MAX(off, d);
					}
		}
		result(k[i].name, !bad, @"%dx%d, %d levels: %d components wrong, at most %d of 255 off", W, H, levels, bad, off);
	}
}

// a copy that starts at or past a level's edge, or on a level the texture has not, changes nothing; one that starts inside and reaches past
// it writes the part inside. 64 wide: past the edge of one row of blocks is the start of the next
static void compressedEdgeCases(void)
{
	enum { W = 64, H = 16, ROW = W / 4 * 8 };
	uint8_t a[16], b[16], fill[ROW * H / 4], got[ROW * H / 4]; // solidBlock clears 16 bytes for every format
	solidBlock(MTLPixelFormatBC1_RGBA, (uint8_t[]){20, 40, 60, 255}, a);
	solidBlock(MTLPixelFormatBC1_RGBA, (uint8_t[]){200, 100, 240, 255}, b);
	for (size_t i = 0; i < sizeof fill; i += 8) memcpy(fill + i, a, 8);
	static const struct { int x, y, w, h; NSUInteger level; int inside; } k[] = {
		{60, 12, 8, 8, 0, 1}, {64, 0, 4, 4, 0, 0}, {68, 0, 4, 4, 0, 0}, {0, 16, 4, 4, 0, 0}, {0, 20, 4, 4, 0, 0}, {36, 0, 4, 4, 1, 0}, {0, 0, 4, 4, 7, 0}, {0, 0, 4, 4, 33, 0}};
	for (int blit = 0; blit < 2; blit++) {
		int bad = 0;
		for (size_t i = 0; i < sizeof k / sizeof *k; i++) {
			id<MTLTexture> t = tex2d(MTLPixelFormatBC1_RGBA, W, H, YES, MTLTextureUsageShaderRead);
			if (!t) {
				result(blit ? "edge, blit" : "edge, replaceRegion", !dev.supportsBCTextureCompression, @"the device has none of it");
				return;
			}
			for (int l = 0; l < 2; l++) [t replaceRegion:MTLRegionMake2D(0, 0, W >> l, H >> l) mipmapLevel:l withBytes:fill bytesPerRow:ROW >> l];
			uint8_t blocks[4 * 8];
			for (int n = 0; n < 4; n++) memcpy(blocks + n * 8, b, 8);
			const NSUInteger bpr = k[i].w / 4 * 8;
			if (blit) {
				id<MTLBuffer> src = [dev newBufferWithBytes:blocks length:sizeof blocks options:MTLResourceStorageModeShared];
				id<MTLCommandBuffer> cb = [queue commandBuffer];
				id<MTLBlitCommandEncoder> e = [cb blitCommandEncoder];
				[e copyFromBuffer:src sourceOffset:0 sourceBytesPerRow:bpr sourceBytesPerImage:0 sourceSize:MTLSizeMake(k[i].w, k[i].h, 1)
				        toTexture:t destinationSlice:0 destinationLevel:k[i].level destinationOrigin:MTLOriginMake(k[i].x, k[i].y, 0)];
				[e endEncoding];
				[cb commit];
				[cb waitUntilCompleted];
			} else
				[t replaceRegion:MTLRegionMake2D(k[i].x, k[i].y, k[i].w, k[i].h) mipmapLevel:k[i].level withBytes:blocks bytesPerRow:bpr];
			int other = 0;
			for (int l = 0; l < 2; l++) {
				const int n = (ROW >> l) * (H >> l) / 4;
				[t getBytes:got bytesPerRow:ROW >> l fromRegion:MTLRegionMake2D(0, 0, W >> l, H >> l) mipmapLevel:l];
				for (int o = 0; o < n; o += 8) {
					const BOOL written = k[i].inside && !l && o == n - 8;
					other += memcmp(got + o, written ? b : a, 8) != 0;
				}
			}
			if (other) printf("  %s at %d,%d level %lu: %d blocks not as expected\n", blit ? "blit" : "replaceRegion", k[i].x, k[i].y, (unsigned long)k[i].level, other);
			bad += other;
			fflush(stdout);
		}
		result(blit ? "edge, blit" : "edge, replaceRegion", !bad, @"%zu copies: %d blocks not as expected", sizeof k / sizeof *k, bad);
	}
}

// the same from texture to texture, compressed and not; the copy that reaches past an edge of either side writes the part both have
static void textureEdgeCases(void)
{
	enum { W = 64, H = 16 };
	static const struct { int sx, sy, sl, dx, dy, dl, w, h, iw, ih; } k[] = { // in units of 4 texels; iw x ih of them arrive
		{0, 0, 0, 15, 3, 0, 2, 2, 1, 1}, {15, 3, 0, 0, 0, 0, 2, 2, 1, 1}, {0, 0, 0, 16, 0, 0, 1, 1, 0, 0}, {0, 0, 0, 17, 0, 0, 1, 1, 0, 0}, {0, 0, 0, 0, 4, 0, 1, 1, 0, 0},
		{0, 0, 0, 9, 0, 1, 1, 1, 0, 0}, {9, 0, 1, 0, 0, 0, 1, 1, 0, 0}, {0, 0, 0, 0, 0, 7, 1, 1, 0, 0}, {0, 0, 0, 0, 0, 33, 1, 1, 0, 0}, {0, 0, 7, 0, 0, 0, 1, 1, 0, 0},
		{0, 0, 33, 0, 0, 0, 1, 1, 0, 0}, {0, 0, 0, 7, 1, 1, 2, 2, 1, 1}, {1, 1, 0, 2, 2, 0, 2, 1, 2, 1}, {7, 0, 1, 3, 0, 0, 3, 1, 1, 1}};
	for (int plain = 0; plain < 2; plain++) {
		const MTLPixelFormat f = plain ? MTLPixelFormatR8Unorm : MTLPixelFormatBC1_RGBA;
		const char *name = plain ? "edge, textures" : "edge, compressed textures";
		if (!plain && !dev.supportsBCTextureCompression) {
			result(name, YES, @"the device has none of it");
			continue;
		}
		uint8_t a[16], b[16], fa[W * H], fb[W * H], got[W * H];
		solidBlock(MTLPixelFormatBC1_RGBA, (uint8_t[]){20, 40, 60, 255}, a);
		solidBlock(MTLPixelFormatBC1_RGBA, (uint8_t[]){200, 100, 240, 255}, b);
		for (size_t i = 0; i < sizeof fa; i++) fa[i] = plain ? 11 : a[i % 8], fb[i] = plain ? 77 : b[i % 8];
		int bad = 0;
		for (size_t i = 0; i < sizeof k / sizeof *k; i++) {
			id<MTLTexture> s = tex2d(f, W, H, YES, MTLTextureUsageShaderRead), t = tex2d(f, W, H, YES, MTLTextureUsageShaderRead);
			const int row = plain ? W : W / 4 * 8;
			for (int l = 0; l < 2; l++) {
				[s replaceRegion:MTLRegionMake2D(0, 0, W >> l, H >> l) mipmapLevel:l withBytes:fb bytesPerRow:row >> l];
				[t replaceRegion:MTLRegionMake2D(0, 0, W >> l, H >> l) mipmapLevel:l withBytes:fa bytesPerRow:row >> l];
			}
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			id<MTLBlitCommandEncoder> e = [cb blitCommandEncoder];
			[e copyFromTexture:s sourceSlice:0 sourceLevel:k[i].sl sourceOrigin:MTLOriginMake(4 * k[i].sx, 4 * k[i].sy, 0) sourceSize:MTLSizeMake(4 * k[i].w, 4 * k[i].h, 1)
			         toTexture:t destinationSlice:0 destinationLevel:k[i].dl destinationOrigin:MTLOriginMake(4 * k[i].dx, 4 * k[i].dy, 0)];
			[e endEncoding];
			[cb commit];
			[cb waitUntilCompleted];
			int other = cb.status != MTLCommandBufferStatusCompleted;
			for (int l = 0; l < 2; l++) {
				[t getBytes:got bytesPerRow:row >> l fromRegion:MTLRegionMake2D(0, 0, W >> l, H >> l) mipmapLevel:l];
				for (int y = 0; y < H >> l; y += 4)
					for (int x = 0; x < W >> l; x += 4) {
						const BOOL in = l == k[i].dl && x / 4 >= k[i].dx && x / 4 < k[i].dx + k[i].iw && y / 4 >= k[i].dy && y / 4 < k[i].dy + k[i].ih;
						if (!plain) other += memcmp(got + y / 4 * (row >> l) + x / 4 * 8, in ? b : a, 8) != 0;
						else
							for (int r = 0; r < 4; r++) other += memcmp(got + (y + r) * (row >> l) + x, in ? fb : fa, 4) != 0;
					}
			}
			if (other) printf("  %s: %d,%d level %d to %d,%d level %d: %d not as expected\n", name, 4 * k[i].sx, 4 * k[i].sy, k[i].sl, 4 * k[i].dx, 4 * k[i].dy, k[i].dl, other);
			bad += other;
			fflush(stdout);
		}
		result(name, !bad, @"%zu copies: %d places not as expected", sizeof k / sizeof *k, bad);
	}
	// a compressed level's blocks to texels of the same size and back, past the edge of the side that counts in the other unit
	if (!dev.supportsBCTextureCompression) return;
	uint32_t in[4 * 2 * 2], out[4 * 2 * 2];
	for (int i = 0; i < 16; i++) in[i] = 0x01010101u * (i + 1);
	id<MTLTexture> c = tex2d(MTLPixelFormatBC1_RGBA, 16, 8, NO, MTLTextureUsageShaderRead), r = tex2d(MTLPixelFormatRG32Uint, 4, 2, NO, MTLTextureUsageShaderRead);
	uint32_t none[4 * 2 * 2] = {0};
	[c replaceRegion:MTLRegionMake2D(0, 0, 16, 8) mipmapLevel:0 withBytes:in bytesPerRow:32];
	[r replaceRegion:MTLRegionMake2D(0, 0, 4, 2) mipmapLevel:0 withBytes:none bytesPerRow:32];
	id<MTLCommandBuffer> cb = [queue commandBuffer];
	id<MTLBlitCommandEncoder> e = [cb blitCommandEncoder];
	[e copyFromTexture:c sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(16, 8, 1) toTexture:r destinationSlice:0 destinationLevel:0
	        destinationOrigin:MTLOriginMake(2, 0, 0)];
	[e endEncoding];
	[cb commit];
	[cb waitUntilCompleted];
	[r getBytes:out bytesPerRow:32 fromRegion:MTLRegionMake2D(0, 0, 4, 2) mipmapLevel:0];
	int bad = 0;
	for (int y = 0; y < 2; y++)
		for (int x = 0; x < 8; x++) bad += out[8 * y + x] != (x < 4 ? 0 : in[8 * y + x - 4]);
	result("edge, blocks to texels", !bad, @"%d of 16 words not as expected", bad);
	// a whole block into a level lower than one (8x2 texels) and out of it again: given as 4x4, which is what a program that counts blocks says
	c = tex2d(MTLPixelFormatBC1_RGBA, 64, 16, YES, MTLTextureUsageShaderRead);
	uint32_t big[16 * 2 * 4] = {0}, tail[4] = {0};
	big[0] = 0x11111111, big[1] = 0x22222222;
	[c replaceRegion:MTLRegionMake2D(0, 0, 64, 16) mipmapLevel:0 withBytes:big bytesPerRow:128];
	[c replaceRegion:MTLRegionMake2D(0, 0, 8, 2) mipmapLevel:3 withBytes:tail bytesPerRow:16];
	cb = [queue commandBuffer];
	e = [cb blitCommandEncoder];
	[e copyFromTexture:c sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(4, 4, 1) toTexture:c destinationSlice:0 destinationLevel:3
	        destinationOrigin:MTLOriginMake(4, 0, 0)];
	[e copyFromTexture:c sourceSlice:0 sourceLevel:3 sourceOrigin:MTLOriginMake(4, 0, 0) sourceSize:MTLSizeMake(4, 4, 1) toTexture:c destinationSlice:0 destinationLevel:0
	        destinationOrigin:MTLOriginMake(8, 8, 0)];
	[e endEncoding];
	[cb commit];
	[cb waitUntilCompleted];
	[c getBytes:tail bytesPerRow:16 fromRegion:MTLRegionMake2D(0, 0, 8, 2) mipmapLevel:3];
	[c getBytes:big bytesPerRow:128 fromRegion:MTLRegionMake2D(0, 0, 64, 16) mipmapLevel:0];
	const uint32_t *back = big + 2 * 32 + 4;
	result("edge, small level", !tail[0] && !tail[1] && tail[2] == 0x11111111 && tail[3] == 0x22222222 && back[0] == tail[2] && back[1] == tail[3],
	       @"in %08x %08x, out again %08x %08x", tail[2], tail[3], back[0], back[1]);
}

// a new compressed texture reads as zero, on every level and slice, also where the memory was another texture's before
static void compressedFreshCases(void)
{
	static const struct { const char *name; MTLPixelFormat f; int bytes; } k[] = {
		{"BC1 new", MTLPixelFormatBC1_RGBA, 8}, {"BC3 new", MTLPixelFormatBC3_RGBA, 16}, {"BC7 new", MTLPixelFormatBC7_RGBAUnorm, 16}};
	for (size_t i = 0; i < sizeof k / sizeof *k; i++) {
		int bad = 0, made = 0;
		for (int round = 0; round < 16; round++)
			@autoreleasepool {
				MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:k[i].f width:64 height:32 mipmapped:YES];
				td.textureType = MTLTextureType2DArray;
				td.arrayLength = 2;
				td.usage = MTLTextureUsageShaderRead;
				id<MTLTexture> t = [dev newTextureWithDescriptor:td];
				if (!t) break;
				made++;
				uint8_t px[16 * 8 * 16], ones[16 * 8 * 16];
				memset(ones, 0xa5, sizeof ones);
				for (NSUInteger s = 0; s < 2; s++)
					for (NSUInteger l = 0; l < td.mipmapLevelCount; l++) {
						const NSUInteger w = MAX(1, 64 >> l), h = MAX(1, 32 >> l), bpr = (w + 3) / 4 * k[i].bytes, n = bpr * ((h + 3) / 4);
						memset(px, 0xff, sizeof px);
						[t getBytes:px bytesPerRow:bpr bytesPerImage:n fromRegion:MTLRegionMake2D(0, 0, w, h) mipmapLevel:l slice:s];
						for (NSUInteger o = 0; o < n; o++) bad += px[o] != 0;
						[t replaceRegion:MTLRegionMake2D(0, 0, w, h) mipmapLevel:l slice:s withBytes:ones bytesPerRow:bpr bytesPerImage:n];
					}
			}
		result(k[i].name, made ? !bad : !dev.supportsBCTextureCompression, @"%d textures: %d bytes not zero", made, bad);
	}
}

// BC6H, mode 11: one pair of 10-bit endpoints per channel, both the same. Unquantised and scaled by 31/64 (31/32 signed) they are the
// bits of a half
static void bc6Cases(void)
{
	static const int e[4][3] = {{480, 0, 300}, {1, 77, 511}, {400, 401, 402}, {250, 511, 9}};
	for (int sign = 0; sign < 2; sign++) {
		const char *name = sign ? "BC6H signed" : "BC6H";
		id<MTLTexture> t = tex2d(sign ? MTLPixelFormatBC6H_RGBFloat : MTLPixelFormatBC6H_RGBUfloat, 8, 8, NO, MTLTextureUsageShaderRead);
		if (!t) {
			result(name, !dev.supportsBCTextureCompression, @"the device has none of it");
			continue;
		}
		uint8_t blocks[4][16];
		float want[4][4];
		for (int n = 0; n < 4; n++) {
			unsigned __int128 v = 3;
			for (int c = 0; c < 3; c++) {
				const int x = sign && (n + c) % 2 ? -e[n][c] : sign ? e[n][c] : e[n][c] * 2, m = abs(x);
				v |= (unsigned __int128)(x & 1023) << (5 + 10 * c) | (unsigned __int128)(x & 1023) << (35 + 10 * c);
				const int u = m == 0 ? 0 : sign ? m >= 511 ? 0x7fff : (m << 15 | 0x4000) >> 9 : m == 1023 ? 0xffff : (m << 16 | 0x8000) >> 10;
				uint16_t h = (uint16_t)(sign ? u * 31 >> 5 | (x < 0 ? 0x8000 : 0) : u * 31 >> 6);
				__fp16 f;
				memcpy(&f, &h, 2);
				want[n][c] = f;
			}
			want[n][3] = 1;
			memcpy(blocks[n], &v, 16);
		}
		[t replaceRegion:MTLRegionMake2D(0, 0, 8, 8) mipmapLevel:0 withBytes:blocks bytesPerRow:32];
		id<MTLBuffer> out = [dev newBufferWithLength:16 * 16 * 16 options:MTLResourceStorageModeShared];
		BOOL ok = runKernel(kernelNamed(@"k_read"), MTLSizeMake(8, 8, 1), @[t], @[], @[out]);
		int bad = 0;
		const float *o = out.contents;
		for (int y = 0; y < 8; y++)
			for (int x = 0; x < 8; x++)
				for (int c = 0; c < 4; c++) bad += o[(y * 16 + x) * 4 + c] != want[y / 4 * 2 + x / 4][c];
		result(name, ok && !bad, @"four blocks: %d of 256 components wrong; first %g %g %g, want %g %g %g", bad, o[0], o[1], o[2], want[0][0], want[0][1], want[0][2]);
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

// coverage accumulated in a second colour target, then resolved with framebuffer fetch under a stencil test (the
// pattern a path renderer uses: signed winding per triangle by facing, additive blending into RG16Float with only
// green written, stencil marked where the path is, one full-target draw that reads [[color(1)]] where the stencil is set)
static NSString *const kWindSource = @"#include <metal_stdlib>\n"
	"using namespace metal;\n"
	"struct P { float4 pos [[position]]; };\n"
	"vertex P w_vs(uint vid [[vertex_id]], const device float4 *p [[buffer(0)]]) { P o; o.pos = p[vid]; return o; }\n"
	"vertex P w_ivs(uint vid [[vertex_id]], uint iid [[instance_id]], const device float4 *p [[buffer(0)]]) { P o; o.pos = p[iid * 3 + vid]; return o; }\n"
	"struct WOut { float4 c0 [[color(0)]]; float2 c1 [[color(1)]]; };\n"
	"fragment WOut w_wind(P in [[stage_in]], bool ff [[front_facing]]) { WOut o; o.c0 = float4(0, 0, 1, 1); o.c1 = float2(0, ff ? 1.0 : -1.0); return o; }\n"
	"fragment WOut w_resolve(P in [[stage_in]], float2 acc [[color(1)]]) { WOut o;\n"
	"  o.c0 = float4(saturate(acc.y), saturate(-acc.y), 0, 1); o.c1 = acc; return o; }\n";

static void windCases(void)
{
	NSError *e = nil;
	id<MTLLibrary> l = [dev newLibraryWithSource:kWindSource options:[MTLCompileOptions new] error:&e];
	if (!l) { result("wind", NO, @"library: %@", e.localizedDescription); return; }
	MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
	d.vertexFunction = [l newFunctionWithName:@"w_vs"];
	d.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
	d.colorAttachments[1].pixelFormat = MTLPixelFormatRG16Float;
	d.stencilAttachmentPixelFormat = MTLPixelFormatStencil8;
	d.fragmentFunction = [l newFunctionWithName:@"w_wind"];
	d.colorAttachments[0].writeMask = MTLColorWriteMaskNone;
	d.colorAttachments[1].writeMask = MTLColorWriteMaskGreen;
	d.colorAttachments[1].blendingEnabled = YES;
	d.colorAttachments[1].sourceRGBBlendFactor = d.colorAttachments[1].destinationRGBBlendFactor = MTLBlendFactorOne;
	d.colorAttachments[1].sourceAlphaBlendFactor = d.colorAttachments[1].destinationAlphaBlendFactor = MTLBlendFactorOne;
	id<MTLRenderPipelineState> pw = [dev newRenderPipelineStateWithDescriptor:d error:&e];
	d.fragmentFunction = [l newFunctionWithName:@"w_resolve"];
	d.colorAttachments[0].writeMask = MTLColorWriteMaskAll;
	d.colorAttachments[1].writeMask = MTLColorWriteMaskNone;
	d.colorAttachments[1].blendingEnabled = NO;
	id<MTLRenderPipelineState> pr = [dev newRenderPipelineStateWithDescriptor:d error:&e];
	d.vertexFunction = [l newFunctionWithName:@"w_ivs"];
	d.fragmentFunction = [l newFunctionWithName:@"w_wind"];
	d.colorAttachments[0].writeMask = MTLColorWriteMaskNone;
	d.colorAttachments[1].writeMask = MTLColorWriteMaskGreen;
	d.colorAttachments[1].blendingEnabled = YES;
	id<MTLRenderPipelineState> piw = [dev newRenderPipelineStateWithDescriptor:d error:&e];
	if (!pw || !pr || !piw) { result("wind", NO, @"pipelines: %@", e.localizedDescription); return; }
	for (int indexed = 0; indexed < 2; indexed++) {
	MTLStencilDescriptor *mark = [MTLStencilDescriptor new];
	mark.depthStencilPassOperation = MTLStencilOperationReplace;
	MTLStencilDescriptor *test = [MTLStencilDescriptor new];
	test.stencilCompareFunction = MTLCompareFunctionNotEqual;
	test.depthStencilPassOperation = MTLStencilOperationZero;
	MTLDepthStencilDescriptor *dd = [MTLDepthStencilDescriptor new];
	dd.frontFaceStencil = dd.backFaceStencil = mark;
	id<MTLDepthStencilState> sMark = [dev newDepthStencilStateWithDescriptor:dd];
	dd.frontFaceStencil = dd.backFaceStencil = test;
	id<MTLDepthStencilState> sTest = [dev newDepthStencilStateWithDescriptor:dd];
	// 16x16: a square over the middle as two clockwise triangles (front: +1), and in its left half a third, counter-
	// clockwise triangle that cancels it (winding 0 there); the resolve covers the whole target
	static const float tri[] = {-0.5, -0.5, 0, 1, -0.5, 0.5, 0, 1, 0.5, 0.5, 0, 1, -0.5, -0.5, 0, 1, 0.5, 0.5, 0, 1, 0.5, -0.5, 0, 1,
	                            -0.5, -0.5, 0, 1, 0, -0.5, 0, 1, -0.5, 0.5, 0, 1};
	static const float full[] = {-1, -1, 0, 1, 3, -1, 0, 1, -1, 3, 0, 1};
	MTLTextureUsage rtu = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
	id<MTLTexture> c0 = tex2d(MTLPixelFormatRGBA8Unorm, 16, 16, NO, rtu);
	id<MTLTexture> c1 = tex2d(MTLPixelFormatRG16Float, 16, 16, NO, MTLTextureUsageRenderTarget);
	id<MTLTexture> st = tex2d(MTLPixelFormatStencil8, 16, 16, NO, MTLTextureUsageRenderTarget);
	MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
	rp.colorAttachments[0].texture = c0;
	rp.colorAttachments[0].loadAction = MTLLoadActionClear;
	rp.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 1);
	rp.colorAttachments[1].texture = c1;
	rp.colorAttachments[1].loadAction = MTLLoadActionClear;
	rp.colorAttachments[1].storeAction = MTLStoreActionDontCare;
	rp.stencilAttachment.texture = st;
	rp.stencilAttachment.loadAction = MTLLoadActionClear;
	rp.stencilAttachment.storeAction = MTLStoreActionDontCare;
	id<MTLCommandBuffer> cb = [queue commandBuffer];
	id<MTLRenderCommandEncoder> en = [cb renderCommandEncoderWithDescriptor:rp];
	// the same through indexed draws: the triangles as 3 instances of one triangle each (16-bit indices at an offset,
	// [[instance_id]] picks the triangle), the resolve as an indexed strip
	static const uint16_t idx[] = {0xdead, 0xdead, 0, 1, 2, 0, 1, 2, 3};
	id<MTLBuffer> ib = [dev newBufferWithBytes:idx length:sizeof idx options:MTLResourceStorageModeShared];
	static const float strip[] = {-1, -1, 0, 1, -1, 1, 0, 1, 1, -1, 0, 1, 1, 1, 0, 1};
	[en setRenderPipelineState:indexed ? piw : pw];
	[en setDepthStencilState:sMark];
	[en setStencilReferenceValue:1];
	[en setVertexBytes:tri length:sizeof tri atIndex:0];
	if (indexed)
		[en drawIndexedPrimitives:MTLPrimitiveTypeTriangle indexCount:3 indexType:MTLIndexTypeUInt16 indexBuffer:ib
		        indexBufferOffset:4 instanceCount:3];
	else
		[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:9];
	[en setRenderPipelineState:pr];
	[en setDepthStencilState:sTest];
	[en setStencilReferenceValue:0];
	if (indexed) {
		[en setVertexBytes:strip length:sizeof strip atIndex:0];
		[en drawIndexedPrimitives:MTLPrimitiveTypeTriangleStrip indexCount:4 indexType:MTLIndexTypeUInt16 indexBuffer:ib
		        indexBufferOffset:10 instanceCount:1];
	} else {
		[en setVertexBytes:full length:sizeof full atIndex:0];
		[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
	}
	[en endEncoding];
	[cb commit];
	[cb waitUntilCompleted];
	uint8_t px[16 * 16 * 4] = {0};
	[c0 getBytes:px bytesPerRow:64 fromRegion:MTLRegionMake2D(0, 0, 16, 16) mipmapLevel:0];
	const uint8_t *in = px + (8 * 16 + 11) * 4, *hole = px + (8 * 16 + 5) * 4, *out = px + (1 * 16 + 1) * 4;
	// inside: winding +1 (red); the left half: +1 -1 = 0, marked by the stencil but resolving to black; outside: never
	// touched by the resolve (stencil 0): the clear colour
	BOOL ok = in[0] == 255 && in[1] == 0 && hole[0] == 0 && hole[1] == 0 && out[0] == 0 && out[1] == 0 && out[3] == 255;
	result(indexed ? "wind-indexed" : "wind", ok, @"winding in RG16Float + stencil + [[color(1)]]%s: inside (%d,%d,%d) want "
	       @"(255,0,0), cancelled (%d,%d,%d) want (0,0,0), outside (%d,%d,%d) want (0,0,0)", indexed ? " (indexed, instanced)" : "",
	       in[0], in[1], in[2], hole[0], hole[1], hole[2], out[0], out[1], out[2]);
	}
}

// a texture of stencil alone (cards of Direct3D's kind keep none without depth): made, marked, tested in a later pass, copied out, in and
// across, read by a shader, and with four samples
static NSString *const kStencilSource = @"#include <metal_stdlib>\n"
	"using namespace metal;\n"
	"vertex float4 s_vs(uint v [[vertex_id]], constant float4 &r [[buffer(0)]]) { return float4(v & 1 ? r.z : r.x, v & 2 ? r.w : r.y, 0.5, 1); }\n"
	"fragment float4 s_fs() { return float4(1, 0, 0, 1); }\n"
	"kernel void s_read(texture2d<uint> t [[texture(0)]], device uint *o [[buffer(0)]], uint2 p [[thread_position_in_grid]]) { o[p.y * 16 + p.x] = t.read(p).r; }\n";

// The card's memory of a program grows with what it allocates (VMware driver: one buffer that is replaced by a larger one).
// A stage that read a buffer before and reads none now must not be left with the replaced one. MallocScribble=1 shows it surely.
static NSString *const kGrowSource = @"#include <metal_stdlib>\nusing namespace metal;\n"
	"struct V { float4 p [[position]]; };\n"
	"vertex V g_vs(uint i [[vertex_id]]) { return { float4(i == 1 ? 3 : -1, i == 2 ? 3 : -1, 0, 1) }; }\n"
	"fragment float4 g_read(device const float4 *c [[buffer(0)]]) { return c[0]; }\n"
	"fragment float4 g_plain() { return float4(0, 1, 0, 1); }\n";
static void growCases(void)
{
	NSError *e = nil;
	id<MTLLibrary> l = [dev newLibraryWithSource:kGrowSource options:nil error:&e];
	MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
	d.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
	d.vertexFunction = [l newFunctionWithName:@"g_vs"], d.fragmentFunction = [l newFunctionWithName:@"g_read"];
	id<MTLRenderPipelineState> rd = l ? [dev newRenderPipelineStateWithDescriptor:d error:&e] : nil;
	d.fragmentFunction = [l newFunctionWithName:@"g_plain"];
	id<MTLRenderPipelineState> plain = l ? [dev newRenderPipelineStateWithDescriptor:d error:&e] : nil;
	if (!rd || !plain) { result("grow", NO, @"pipelines: %@", e.localizedDescription); return; }
	static const float red[] = {1, 0, 0, 1};
	id<MTLBuffer> c = [dev newBufferWithBytes:red length:16 options:MTLResourceStorageModeShared];
	id<MTLTexture> t = tex2d(MTLPixelFormatRGBA8Unorm, 16, 16, NO, MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead);
	NSMutableArray *held = [NSMutableArray new];
	int wrong = 0, failed = 0;
	for (int k = 0; k < 24; k++) {
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		MTLRenderPassDescriptor *p = [MTLRenderPassDescriptor renderPassDescriptor];
		p.colorAttachments[0].texture = t, p.colorAttachments[0].loadAction = MTLLoadActionClear, p.colorAttachments[0].storeAction = MTLStoreActionStore;
		id<MTLRenderCommandEncoder> r = [cb renderCommandEncoderWithDescriptor:p];
		[r setRenderPipelineState:k & 1 ? plain : rd];
		if (!(k & 1)) [r setFragmentBuffer:c offset:0 atIndex:0];
		[r drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
		[r endEncoding];
		[cb commit], [cb waitUntilCompleted];
		failed += cb.status != MTLCommandBufferStatusCompleted;
		uint8_t px[4] = {0};
		[t getBytes:px bytesPerRow:64 fromRegion:MTLRegionMake2D(8, 8, 1, 1) mipmapLevel:0];
		wrong += k & 1 ? px[0] != 0 || px[1] != 255 : px[0] != 255 || px[1] != 0;
		id<MTLBuffer> more = [dev newBufferWithLength:6 << 20 options:MTLResourceStorageModeShared];
		if (more) [held addObject:more];
	}
	result("grow", !wrong && !failed, @"24 passes, %d wrong, %d failed, %d buffers of 6 MB", wrong, failed, (int)held.count);
}

static void stencil8Cases(void)
{
	NSError *e = nil;
	id<MTLLibrary> l = [dev newLibraryWithSource:kStencilSource options:nil error:&e];
	id<MTLTexture> st = tex2d(MTLPixelFormatStencil8, 16, 16, NO, MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead);
	id<MTLTexture> st2 = tex2d(MTLPixelFormatStencil8, 16, 16, NO, MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead);
	result("stencil8-made", l && st && st2 && st.pixelFormat == MTLPixelFormatStencil8, @"library %d, textures %d %d", l != nil, st != nil, st2 != nil);
	if (!l || !st || !st2) return;
	static const float left[] = {-1, -1, 0, 1}, all[] = {-1, -1, 1, 1};
	MTLStencilDescriptor *mark = [MTLStencilDescriptor new], *test = [MTLStencilDescriptor new];
	mark.depthStencilPassOperation = MTLStencilOperationReplace;
	test.stencilCompareFunction = MTLCompareFunctionEqual;
	MTLDepthStencilDescriptor *dd = [MTLDepthStencilDescriptor new];
	dd.frontFaceStencil = dd.backFaceStencil = mark;
	id<MTLDepthStencilState> sMark = [dev newDepthStencilStateWithDescriptor:dd];
	dd.frontFaceStencil = dd.backFaceStencil = test;
	id<MTLDepthStencilState> sTest = [dev newDepthStencilStateWithDescriptor:dd];
	for (int k = 0; k < 3; k++) { // one sample, four, and four with the depth beside it: what a card has to have anyway
		const int samples = k ? 4 : 1;
		const MTLPixelFormat f = k == 2 ? MTLPixelFormatDepth32Float_Stencil8 : MTLPixelFormatStencil8;
		id<MTLTexture> c = tex2d(MTLPixelFormatRGBA8Unorm, 16, 16, NO, MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead), cm = nil, s = st;
		if (samples > 1) {
			MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:16 height:16 mipmapped:NO];
			td.textureType = MTLTextureType2DMultisample, td.sampleCount = samples, td.usage = MTLTextureUsageRenderTarget, td.storageMode = MTLStorageModePrivate;
			cm = [dev newTextureWithDescriptor:td];
			td.pixelFormat = f;
			s = [dev newTextureWithDescriptor:td];
		}
		MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
		d.vertexFunction = [l newFunctionWithName:@"s_vs"], d.fragmentFunction = [l newFunctionWithName:@"s_fs"];
		d.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
		d.stencilAttachmentPixelFormat = f, d.rasterSampleCount = samples;
		if (k == 2) d.depthAttachmentPixelFormat = f;
		id<MTLRenderPipelineState> on = [dev newRenderPipelineStateWithDescriptor:d error:&e];
		d.colorAttachments[0].writeMask = MTLColorWriteMaskNone;
		id<MTLRenderPipelineState> off = [dev newRenderPipelineStateWithDescriptor:d error:&e];
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		for (int pass = 0; pass < 2; pass++) { // the mark in the left half, then red wherever the mark is
			MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
			rp.colorAttachments[0].texture = cm ?: c;
			rp.colorAttachments[0].loadAction = MTLLoadActionClear;
			rp.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 1, 1);
			if (cm) rp.colorAttachments[0].resolveTexture = c, rp.colorAttachments[0].storeAction = MTLStoreActionMultisampleResolve;
			if (k == 2) rp.depthAttachment.texture = s;
			rp.stencilAttachment.texture = s;
			rp.stencilAttachment.loadAction = pass ? MTLLoadActionLoad : MTLLoadActionClear;
			rp.stencilAttachment.clearStencil = 7;
			rp.stencilAttachment.storeAction = MTLStoreActionStore;
			id<MTLRenderCommandEncoder> en = [cb renderCommandEncoderWithDescriptor:rp];
			[en setRenderPipelineState:pass ? on : off];
			[en setDepthStencilState:pass ? sTest : sMark];
			[en setStencilReferenceValue:0x5a];
			[en setVertexBytes:pass ? all : left length:16 atIndex:0];
			[en drawPrimitives:MTLPrimitiveTypeTriangleStrip vertexStart:0 vertexCount:4];
			[en endEncoding];
		}
		[cb commit];
		[cb waitUntilCompleted];
		uint8_t px[16 * 16 * 4] = {0};
		[c getBytes:px bytesPerRow:64 fromRegion:MTLRegionMake2D(0, 0, 16, 16) mipmapLevel:0];
		int bad = 0;
		for (int i = 0; i < 256; i++) bad += px[i * 4] != (i % 16 < 8 ? 255 : 0) || px[i * 4 + 2] != (i % 16 < 8 ? 0 : 255);
		result(k == 2 ? "stencil8-msaa-depth" : k ? "stencil8-msaa" : "stencil8-test", s && !bad && cb.status == MTLCommandBufferStatusCompleted,
		       @"red where the earlier pass marked, %d samples%s: %d of 256 pixels wrong, left %d/%d, right %d/%d (red/blue)", samples, s ? "" : ", NO TEXTURE", bad,
		       px[0], px[2], px[60], px[62]);
	}
	// out, in, across; the marks left in st by the passes above are 0x5a and the clear's 7
	const MTLSize whole = MTLSizeMake(16, 16, 1);
	const MTLOrigin zero = MTLOriginMake(0, 0, 0);
	id<MTLBuffer> out = [dev newBufferWithLength:256 options:MTLResourceStorageModeShared], in = [dev newBufferWithLength:256 options:MTLResourceStorageModeShared];
	id<MTLBuffer> back = [dev newBufferWithLength:256 options:MTLResourceStorageModeShared], seen = [dev newBufferWithLength:1024 options:MTLResourceStorageModeShared];
	for (int i = 0; i < 256; i++) ((uint8_t *)in.contents)[i] = (uint8_t)(i * 7 + 3);
	id<MTLCommandBuffer> cb = [queue commandBuffer];
	id<MTLBlitCommandEncoder> b = [cb blitCommandEncoder];
	[b copyFromTexture:st sourceSlice:0 sourceLevel:0 sourceOrigin:zero sourceSize:whole toBuffer:out destinationOffset:0 destinationBytesPerRow:16 destinationBytesPerImage:256];
	[b copyFromBuffer:in sourceOffset:0 sourceBytesPerRow:16 sourceBytesPerImage:256 sourceSize:whole toTexture:st destinationSlice:0 destinationLevel:0 destinationOrigin:zero];
	[b copyFromTexture:st sourceSlice:0 sourceLevel:0 sourceOrigin:zero sourceSize:whole toTexture:st2 destinationSlice:0 destinationLevel:0 destinationOrigin:zero];
	[b copyFromTexture:st2 sourceSlice:0 sourceLevel:0 sourceOrigin:zero sourceSize:whole toBuffer:back destinationOffset:0 destinationBytesPerRow:16 destinationBytesPerImage:256];
	[b endEncoding];
	id<MTLComputePipelineState> rd = [dev newComputePipelineStateWithFunction:[l newFunctionWithName:@"s_read"] error:&e];
	id<MTLComputeCommandEncoder> ce = [cb computeCommandEncoder];
	[ce setComputePipelineState:rd];
	[ce setTexture:st2 atIndex:0];
	[ce setBuffer:seen offset:0 atIndex:0];
	[ce dispatchThreads:whole threadsPerThreadgroup:MTLSizeMake(8, 8, 1)];
	[ce endEncoding];
	[cb commit];
	[cb waitUntilCompleted];
	int b1 = 0, b2 = 0, b3 = 0;
	for (int i = 0; i < 256; i++) {
		b1 += ((uint8_t *)out.contents)[i] != (i % 16 < 8 ? 0x5a : 7);
		b2 += ((uint8_t *)back.contents)[i] != ((uint8_t *)in.contents)[i];
		b3 += ((uint32_t *)seen.contents)[i] != ((uint8_t *)in.contents)[i];
	}
	result("stencil8-out", !b1, @"a pass's stencil copied to a buffer: %d of 256 wrong", b1);
	result("stencil8-copy", !b2, @"buffer to texture to texture to buffer: %d of 256 wrong", b2);
	result("stencil8-read", !b3, @"read by a kernel: %d of 256 wrong", b3);
}

// spec 18 (RenderBox's path renderer): the features its path_interior pair and its accumulator depend on
static NSString *const kPathSource = @"#include <metal_stdlib>\n"
	"using namespace metal;\n"
	// T2, T3: conversions, one per thread
	"kernel void k_s2f(device const int *in [[buffer(0)]], device float *out [[buffer(1)]], uint i [[thread_position_in_grid]]) {\n"
	"  out[i] = float(in[i]); }\n"
	"kernel void k_f2b(device const float *in [[buffer(0)]], device uint *out [[buffer(1)]], uint i [[thread_position_in_grid]]) {\n"
	"  bool b = bool(in[i]); out[i] = b ? 1u : 0u; }\n"
	// T4: a ushort vertex id and a uint instance id written per vertex (k, j, g = 21 i + j)
	"struct PO { float4 pos [[position]]; float size [[point_size]]; };\n"
	"vertex PO v_ids(ushort v [[vertex_id]], uint i [[instance_id]], device uint4 *out [[buffer(1)]]) {\n"
	"  uint k = uint(v & 3), j = uint(v >> 2); out[i * 64 + (uint(v) & 63)] = uint4(uint(v), k, j, i * 21 + j);\n"
	"  PO o; o.pos = float4(2, 2, 0, 1); o.size = 1; return o; }\n"
	// T1: no inputs but front_facing, only [[color(1)]], +-1 through an int select and a signed conversion
	"struct P { float4 pos [[position]]; };\n"
	"vertex P v_pos2(uint vid [[vertex_id]], const device float2 *p [[buffer(0)]]) { P o; o.pos = float4(p[vid], 0, 1); return o; }\n"
	"struct C1 { float2 c [[color(1)]]; };\n"
	"[[early_fragment_tests]] fragment C1 f_interior(bool ff [[front_facing]]) { C1 o; int s = ff ? 1 : -1; o.c = float2(0.0, float(s)); return o; }\n"
	"fragment C1 f_const1(constant float2 &v [[buffer(0)]]) { C1 o; o.c = v; return o; }\n"
	// T9: the accumulator's mode-2 shape from a fetched [[color(1)]], with a uint4 function constant and values
	// derived from it at program scope (static initialisers), and a predicated argument (T11)
	"constant uint4 S [[function_constant(0)]];\n"
	"constant uint SX = S.x;\n"
	"constant bool hasCov = (S.w & 0x40) != 0;\n"
	"struct AOut { float4 c [[color(0)]]; float2 cov [[color(1)]]; };\n"
	"fragment AOut f_accum(float2 cov [[color(1), function_constant(hasCov)]]) {\n"
	"  float G = hasCov ? cov.y : 0.0; float W = floor(G), e = G - W; bool I = bool(W); uint k8 = (SX >> 8) & 3; float v;\n"
	"  if (k8 == 0) v = I ? 1 - 2 * e : 0; else if (k8 == 1) v = I ? 1 : 2 * e; else if (k8 == 2) v = I ? 1 - e : e; else v = I ? 1 : 0;\n"
	"  AOut o; o.c = float4(v, v, v, 1); o.cov = float2(v, 0); return o; }\n";

static void pathCases(void)
{
	NSError *e = nil;
	id<MTLLibrary> l = [dev newLibraryWithSource:kPathSource options:[MTLCompileOptions new] error:&e];
	if (!l) { result("path", NO, @"library: %@", e.localizedDescription); return; }
	// T2
	{
		static const int in[4] = {-1, 1, -21, 2147483647};
		id<MTLBuffer> bi = [dev newBufferWithBytes:in length:sizeof in options:0], bo = [dev newBufferWithLength:16 options:0];
		id<MTLComputePipelineState> p = [dev newComputePipelineStateWithFunction:[l newFunctionWithName:@"k_s2f"] error:&e];
		BOOL ran = runKernel(p, MTLSizeMake(4, 1, 1), @[], @[], @[bi, bo]);
		const float *o = (const float *)bo.contents;
		result("path-T2", ran && o[0] == -1.0f && o[1] == 1.0f && o[2] == -21.0f && o[3] == 2147483648.0f,
		       @"int to float: %g %g %g %.1f want -1 1 -21 2147483648", o[0], o[1], o[2], o[3]);
	}
	// T3
	{
		static const float in[9] = {0.0f, -0.0f, 0.5f, 1.0f, 2.0f, -1.0f, -2.0f, -0.75f, 1e-30f};
		static const uint32_t want[9] = {0, 0, 1, 1, 1, 1, 1, 1, 1};
		id<MTLBuffer> bi = [dev newBufferWithBytes:in length:sizeof in options:0], bo = [dev newBufferWithLength:36 options:0];
		id<MTLComputePipelineState> p = [dev newComputePipelineStateWithFunction:[l newFunctionWithName:@"k_f2b"] error:&e];
		BOOL ran = runKernel(p, MTLSizeMake(9, 1, 1), @[], @[], @[bi, bo]);
		const uint32_t *o = (const uint32_t *)bo.contents;
		BOOL ok = ran && !memcmp(o, want, sizeof want);
		result("path-T3", ok, @"bool(float) for 0 -0 0.5 1 2 -1 -2 -0.75 1e-30: %u %u %u %u %u %u %u %u %u want 0 0 1 1 1 1 1 1 1",
		       o[0], o[1], o[2], o[3], o[4], o[5], o[6], o[7], o[8]);
	}
	// T4: indices {21, 1} as ushort, 3 instances from base instance 0, base vertex 0; instance 2 vertex 21 -> k 1 j 5 g 47
	{
		MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
		d.vertexFunction = [l newFunctionWithName:@"v_ids"];
		d.rasterizationEnabled = NO;
		d.inputPrimitiveTopology = MTLPrimitiveTopologyClassPoint;
		d.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
		id<MTLRenderPipelineState> p = [dev newRenderPipelineStateWithDescriptor:d error:&e];
		id<MTLBuffer> out = [dev newBufferWithLength:3 * 64 * 16 options:0];
		memset(out.contents, 0xff, out.length);
		static const uint16_t idx[2] = {21, 1};
		id<MTLBuffer> ib = [dev newBufferWithBytes:idx length:sizeof idx options:0];
		id<MTLTexture> rt = tex2d(MTLPixelFormatRGBA8Unorm, 4, 4, NO, MTLTextureUsageRenderTarget);
		BOOL ok = NO;
		if (p) {
			t2Pass(rt, MTLClearColorMake(0, 0, 0, 1), nil, ^(id<MTLRenderCommandEncoder> en) {
				[en setRenderPipelineState:p];
				[en setVertexBuffer:out offset:0 atIndex:1];
				[en drawIndexedPrimitives:MTLPrimitiveTypePoint indexCount:2 indexType:MTLIndexTypeUInt16 indexBuffer:ib
				        indexBufferOffset:0 instanceCount:3];
			});
			const uint32_t *o = (const uint32_t *)out.contents + 4 * (2 * 64 + 21);
			ok = o[0] == 21 && o[1] == 1 && o[2] == 5 && o[3] == 47;
			result("path-T4", ok, @"instance 2, vertex 21: v %u k %u j %u g %u want 21 1 5 47", o[0], o[1], o[2], o[3]);
		} else
			result("path-T4", NO, @"pipeline: %@", e.localizedDescription);
	}
	// T1 and T8 into RG16Float (cleared to 0), read back as signed floats
	MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
	d.vertexFunction = [l newFunctionWithName:@"v_pos2"];
	d.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
	d.colorAttachments[0].writeMask = MTLColorWriteMaskNone;
	d.colorAttachments[1].pixelFormat = MTLPixelFormatRG16Float;
	d.colorAttachments[1].blendingEnabled = YES;
	d.colorAttachments[1].sourceRGBBlendFactor = d.colorAttachments[1].destinationRGBBlendFactor = MTLBlendFactorOne;
	d.colorAttachments[1].sourceAlphaBlendFactor = d.colorAttachments[1].destinationAlphaBlendFactor = MTLBlendFactorOne;
	d.fragmentFunction = [l newFunctionWithName:@"f_interior"];
	id<MTLRenderPipelineState> pAdd = [dev newRenderPipelineStateWithDescriptor:d error:&e];
	d.fragmentFunction = [l newFunctionWithName:@"f_const1"];
	d.colorAttachments[1].rgbBlendOperation = d.colorAttachments[1].alphaBlendOperation = MTLBlendOperationMax;
	id<MTLRenderPipelineState> pMax = [dev newRenderPipelineStateWithDescriptor:d error:&e];
	if (!pAdd || !pMax) { result("path-T1", NO, @"pipelines: %@", e.localizedDescription); return; }
	// clockwise on screen (front) and the same triangle reversed (back), both over the whole 8x8 target
	static const float cw[6] = {-1, -1, -1, 3, 3, -1}, ccw[6] = {-1, -1, 3, -1, -1, 3};
	float (^run)(NSArray *, BOOL) = ^float(NSArray *tris, BOOL distFirst) {
		id<MTLTexture> c0 = tex2d(MTLPixelFormatRGBA8Unorm, 8, 8, NO, MTLTextureUsageRenderTarget);
		id<MTLTexture> c1 = tex2d(MTLPixelFormatRG16Float, 8, 8, NO, MTLTextureUsageRenderTarget);
		MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
		rp.colorAttachments[0].texture = c0;
		rp.colorAttachments[1].texture = c1;
		rp.colorAttachments[1].loadAction = MTLLoadActionClear;
		rp.colorAttachments[1].storeAction = MTLStoreActionStore;
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		id<MTLRenderCommandEncoder> en = [cb renderCommandEncoderWithDescriptor:rp];
		static const float v03[2] = {0, 0.3f};
		if (distFirst) {
			[en setRenderPipelineState:pMax];
			[en setVertexBytes:cw length:sizeof cw atIndex:0];
			[en setFragmentBytes:v03 length:sizeof v03 atIndex:0];
			[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
		}
		[en setRenderPipelineState:pAdd];
		for (NSValue *t in tris) {
			[en setVertexBytes:t.pointerValue length:sizeof cw atIndex:0];
			[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
		}
		[en endEncoding];
		[cb commit];
		[cb waitUntilCompleted];
		__fp16 px[2 * 64];
		[c1 getBytes:px bytesPerRow:8 * 4 fromRegion:MTLRegionMake2D(0, 0, 8, 8) mipmapLevel:0];
		return (float)px[2 * (4 * 8 + 4) + 1];
	};
	NSValue *F = [NSValue valueWithPointer:cw], *B = [NSValue valueWithPointer:ccw];
	float g1 = run(@[F], NO), g2 = run(@[B], NO), g3 = run(@[F, B], NO), g4 = run(@[F, F], NO);
	result("path-T1", g1 == 1.0f && g2 == -1.0f && g3 == 0.0f && g4 == 2.0f,
	       @"front_facing-only fragment into [[color(1)]]: front %g back %g both %g front twice %g want 1 -1 0 2", g1, g2, g3, g4);
	float g8 = run(@[B], YES);
	result("path-T8", fabsf(g8 - (-0.7f)) < 0.002f, @"MAX 0.3 then ADD -1: G %g want -0.7", g8);
	// T9 / T11: mode 2 shape for negative windings (non-zero rule), the coverage read only when S.w bit 6 is set
	struct { float G; uint32_t k8; float want; } rows[] = {
		{0.25f, 1, 0.5f}, {-0.75f, 3, 1}, {-0.75f, 1, 1}, {-0.75f, 2, 0.75f}, {-1.0f, 2, 1}, {-1.6f, 2, 0.6f}, {1.25f, 2, 0.75f}};
	BOOL all = YES;
	NSMutableString *got = [NSMutableString string];
	for (size_t ri = 0; ri < sizeof rows / sizeof rows[0]; ri++) {
		__typeof__(rows[0]) r = rows[ri];
		for (int pred = 1; pred >= 0; pred--) {
			uint32_t S[4] = {0x80u | (r.k8 << 8), 0, 0, pred ? 0x40u : 0u};
			MTLFunctionConstantValues *cv = [MTLFunctionConstantValues new];
			[cv setConstantValue:S type:MTLDataTypeUInt4 atIndex:0];
			id<MTLFunction> fa = [l newFunctionWithName:@"f_accum" constantValues:cv error:&e];
			MTLRenderPipelineDescriptor *da = [MTLRenderPipelineDescriptor new];
			da.vertexFunction = [l newFunctionWithName:@"v_pos2"];
			da.fragmentFunction = fa;
			da.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
			da.colorAttachments[1].pixelFormat = MTLPixelFormatRG16Float;
			id<MTLRenderPipelineState> pa = fa ? [dev newRenderPipelineStateWithDescriptor:da error:&e] : nil;
			if (!pa) { all = NO; [got appendFormat:@" pipeline(%@)", e.localizedDescription]; continue; }
			id<MTLTexture> c0 = tex2d(MTLPixelFormatRGBA8Unorm, 8, 8, NO, MTLTextureUsageRenderTarget);
			id<MTLTexture> c1 = tex2d(MTLPixelFormatRG16Float, 8, 8, NO, MTLTextureUsageRenderTarget);
			MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
			rp.colorAttachments[0].texture = c0;
			rp.colorAttachments[0].loadAction = MTLLoadActionClear;
			rp.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 1);
			rp.colorAttachments[1].texture = c1;
			rp.colorAttachments[1].loadAction = MTLLoadActionClear;
			rp.colorAttachments[1].clearColor = MTLClearColorMake(0, r.G, 0, 0);
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			id<MTLRenderCommandEncoder> en = [cb renderCommandEncoderWithDescriptor:rp];
			[en setRenderPipelineState:pa];
			[en setVertexBytes:cw length:sizeof cw atIndex:0];
			[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
			[en endEncoding];
			[cb commit];
			[cb waitUntilCompleted];
			uint8_t px[4 * 64];
			[c0 getBytes:px bytesPerRow:32 fromRegion:MTLRegionMake2D(0, 0, 8, 8) mipmapLevel:0];
			float v = px[4 * (4 * 8 + 4)] / 255.0f, w = pred ? r.want : 0.0f; // no coverage read: G = 0, shape 0
			BOOL ok = fabsf(v - w) <= 1.5f / 255.0f;
			all = all && ok;
			[got appendFormat:@" %s(G %g k8 %u%s %.3f)", ok ? "" : "BAD", r.G, r.k8, pred ? "" : " nocov", v];
		}
	}
	result("path-T9", all, @"accumulator shape, uint4 function constant, derived constants, predicated [[color(1)]]:%@", got);
}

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

// linked: a fragment function that calls an extern [[visible]] function, defined in another library and given to the
// pipeline through fragmentLinkedFunctions (privateFunctions, then functions), as Core Image builds its programs (the
// icons Finder and the Dock show are drawn that way); and linked-nulltex: a default-constructed texture
// (air.get_null_texture_2d) tested with is_null_texture, which Core Image's programs do too
static NSString *const kLinkMain = @"#include <metal_stdlib>\n"
	"using namespace metal;\n"
	"struct LkOut { float4 pos [[position]]; };\n"
	"vertex LkOut lk_vs(uint vid [[vertex_id]]) { float2 p[3] = {float2(-1, -1), float2(3, -1), float2(-1, 3)}; LkOut o; o.pos = float4(p[vid], 0, 1); return o; }\n"
	"[[visible]] float4 lk_custom(float4 c, float k);\n"
	"fragment float4 lk_fs(LkOut in [[stage_in]], constant float4 &c [[buffer(0)]]) { return lk_custom(c, 0.5); }\n"
	"fragment float4 nt_fs(LkOut in [[stage_in]], constant float4 &c [[buffer(0)]]) {\n"
	"  texture2d<float> n = texture2d<float>();\n"
	"  return is_null_texture(n) ? float4(c.b * 0.5, c.g * 1.0, c.r * 0.5, 1.0) : float4(0.0); }\n";
static NSString *const kLinkLib = @"#include <metal_stdlib>\n"
	"using namespace metal;\n"
	"static float lk_twice(float x) { return x * 2.0; }\n"
	"[[visible]] float4 lk_custom(float4 c, float k) { return float4(c.b * k, lk_twice(c.g) * k, c.r * k, 1.0); }\n";

static void linkedCases(void)
{
	NSError *e = nil;
	id<MTLLibrary> lm = [dev newLibraryWithSource:kLinkMain options:[MTLCompileOptions new] error:&e];
	if (!lm) { result("linked", NO, @"main library: %@", e.localizedDescription); return; }
	id<MTLLibrary> ll = [dev newLibraryWithSource:kLinkLib options:[MTLCompileOptions new] error:&e];
	if (!ll) { result("linked", NO, @"linked library: %@", e.localizedDescription); return; }
	id<MTLFunction> custom = [ll newFunctionWithName:@"lk_custom"];
	if (!custom) { result("linked", NO, @"no lk_custom in the linked library"); return; }
	for (int private_ = 2; private_ >= 0; private_--) {
		const char *name = private_ == 2 ? "linked-nulltex" : private_ ? "linked-private" : "linked-functions";
		MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
		d.vertexFunction = [lm newFunctionWithName:@"lk_vs"];
		d.fragmentFunction = [lm newFunctionWithName:private_ == 2 ? @"nt_fs" : @"lk_fs"];
		d.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
		if (private_ < 2) {
			MTLLinkedFunctions *lf = [MTLLinkedFunctions linkedFunctions];
			if (private_) lf.privateFunctions = @[custom]; else lf.functions = @[custom];
			d.fragmentLinkedFunctions = lf;
		}
		id<MTLRenderPipelineState> p = [dev newRenderPipelineStateWithDescriptor:d error:&e];
		if (!p) { result(name, NO, @"pipeline: %@", e.localizedDescription); continue; }
		MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:4 height:4 mipmapped:NO];
		td.usage = MTLTextureUsageRenderTarget;
		id<MTLTexture> t = [dev newTextureWithDescriptor:td];
		MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
		rp.colorAttachments[0].texture = t;
		rp.colorAttachments[0].loadAction = MTLLoadActionClear;
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		id<MTLRenderCommandEncoder> en = [cb renderCommandEncoderWithDescriptor:rp];
		[en setRenderPipelineState:p];
		float c[4] = {0.2f, 0.3f, 0.8f, 0.0f};
		[en setFragmentBytes:c length:sizeof c atIndex:0];
		[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
		[en endEncoding];
		[cb commit];
		[cb waitUntilCompleted];
		uint8_t px[4];
		[t getBytes:px bytesPerRow:16 fromRegion:MTLRegionMake2D(1, 1, 1, 1) mipmapLevel:0];
		BOOL ok = abs(px[0] - 102) <= 1 && abs(px[1] - 77) <= 1 && abs(px[2] - 26) <= 1 && px[3] == 255;
		result(name, ok, @"got %d %d %d %d, want 102 77 26 255 (%s)", px[0], px[1], px[2], px[3],
		       private_ == 2 ? "a default-constructed texture tested with is_null_texture" : "the linked function and its helper");
	}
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

// a texture made with usage Unknown reports read, write, render target and format view on macOS 27.3, and can do them. Core Image
// takes only destinations that say write (Photo Booth's preview was black: CAMetalLayer with framebufferOnly off asks for Unknown)
static uint32_t surfacePixel(IOSurfaceRef s, const uint32_t *fill) // the first pixel; with fill, all are set to it first
{
	IOSurfaceLock(s, 0, NULL);
	uint32_t *p = IOSurfaceGetBaseAddress(s);
	for (size_t i = 0; fill && i < IOSurfaceGetAllocSize(s) / 4; i++) p[i] = *fill;
	uint32_t v = p[0];
	IOSurfaceUnlock(s, 0, NULL);
	return v;
}
static void usageCases(void)
{
	const MTLTextureUsage all = MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite | MTLTextureUsageRenderTarget | MTLTextureUsagePixelFormatView;
	NSDictionary *props = @{(id)kIOSurfaceWidth: @64, (id)kIOSurfaceHeight: @64, (id)kIOSurfaceBytesPerElement: @4,
	                        (id)kIOSurfacePixelFormat: @((uint32_t)'BGRA')};
	IOSurfaceRef s = IOSurfaceCreate((__bridge CFDictionaryRef)props);
	MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm width:64 height:64 mipmapped:NO];
	td.usage = MTLTextureUsageUnknown;
	id<MTLTexture> plain = [dev newTextureWithDescriptor:td], t = [dev newTextureWithDescriptor:td iosurface:s plane:0];
	id<MTLTexture> view = [t newTextureViewWithPixelFormat:MTLPixelFormatRGBA8Unorm];
	NSMutableArray *asked = [NSMutableArray array];
	for (NSUInteger u = 1; u < 8; u++) {
		MTLTextureDescriptor *d = [td copy];
		d.usage = u;
		NSUInteger got = [dev newTextureWithDescriptor:d].usage;
		if (got != u) [asked addObject:@(u)];
	}
	result("usage-unknown", plain.usage == all && t.usage == all && view.usage == all && td.usage == 0 && !asked.count,
	       @"plain %lu surface %lu view %lu (want %lu), descriptor %lu, changed although asked: %@", (unsigned long)plain.usage,
	       (unsigned long)t.usage, (unsigned long)view.usage, (unsigned long)all, (unsigned long)td.usage, [asked componentsJoinedByString:@" "]);

	if (!texLib) texLib = [dev newLibraryWithSource:kTexSource options:[MTLCompileOptions new] error:nil];
	id<MTLComputePipelineState> w = kernelNamed(@"k_write"), r = kernelNamed(@"k_read");
	const uint32_t before = 0x12345678, later = 0x9abcdef0;
	for (int k = 0; k < 2; k++) { // what a shader writes reaches the surface, directly and through a view
		surfacePixel(s, &before);
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
		[e setComputePipelineState:w];
		[e setTexture:k ? view : t atIndex:0];
		[e dispatchThreads:MTLSizeMake(64, 64, 1) threadsPerThreadgroup:MTLSizeMake(8, 8, 1)];
		[e endEncoding];
		[cb commit];
		[cb waitUntilCompleted];
		uint32_t in = 0, sf = surfacePixel(s, NULL);
		[t getBytes:&in bytesPerRow:256 fromRegion:MTLRegionMake2D(0, 0, 1, 1) mipmapLevel:0];
		result(k ? "usage-write-view" : "usage-write", w && sf != before && sf == in, @"surface %08x texture %08x, before %08x", sf, in, before);
	}
	// a shader that only reads must not put its copy back over what the surface's producer wrote meanwhile (a camera's next frame)
	surfacePixel(s, &before);
	id<MTLBuffer> out = [dev newBufferWithLength:64 * 64 * 16 options:MTLResourceStorageModeShared];
	id<MTLSharedEvent> ev = [dev newSharedEvent];
	id<MTLCommandBuffer> cb = [queue commandBuffer];
	id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
	[e setComputePipelineState:r];
	[e setTexture:t atIndex:0];
	[e setBuffer:out offset:0 atIndex:0];
	[e dispatchThreads:MTLSizeMake(64, 64, 1) threadsPerThreadgroup:MTLSizeMake(8, 8, 1)];
	[e endEncoding];
	[cb encodeWaitForEvent:ev value:1];
	[cb commit];
	usleep(200000);
	surfacePixel(s, &later);
	ev.signaledValue = 1;
	[cb waitUntilCompleted];
	uint32_t now = surfacePixel(s, NULL);
	result("usage-read-only", r && cb.status == MTLCommandBufferStatusCompleted && now == later, @"surface %08x, written meanwhile %08x", now, later);
	CFRelease(s);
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

// bounds: every kind of access through a bound buffer, in each stage, once inside the buffer and once outside it: what is
// read outside is 0, what is written there is dropped. The outside address is that of another buffer of ours full of
// 0x77 (from the two gpuAddresses), so an access without its check shows for certain and hurts nobody
static NSString *const kBoundsSource = @"#include <metal_stdlib>\n"
	"using namespace metal;\n"
	"constant uint KIND [[function_constant(0)]];\n"
	"constant int FIX [[function_constant(1)]];\n" // where the accesses at a fixed offset go, in 16 bytes
	"struct S { float4 a; uint b; half2 c; uchar4 d; uint e; };\n" // 32 bytes
	"struct At { long i; uint edge; uint n; };\n" // the index in words; 3 = the vector across the end; steps of a loop
	"static uint any(uint4 v) { return v.x | v.y | v.z | v.w; }\n"
	// large and called four times with other pointers: air2spv keeps one copy of it
	"#define R(k) s = rotate(s * 0x9e3779b1u + p[k & 3], (s >> 27) + k) ^ (s >> 7); acc |= p[(k + (s >> 31)) & 3];\n"
	"#define R8(k) R(k) R(k + 1) R(k + 2) R(k + 3) R(k + 4) R(k + 5) R(k + 6) R(k + 7)\n"
	"[[gnu::noinline]] static uint2 large(device const uint *p, uint s) { uint acc = 0; R8(0) R8(8) R8(16) R8(24) return uint2(acc, s); }\n"
	"static uint probe(device uint *b, constant uint *c, constant At &at, device uint *noise) {\n"
	"  long i = at.i; device atomic_uint *at1 = (device atomic_uint *)(b + i); uint4 w = uint4(0x99999999u);\n"
	"  device uint *p = b; if (KIND == 9 || KIND == 27) for (uint k = 0; k < at.n; k++) p += i / 4;\n"
	"  if (KIND == 0) return b[i];\n"
	"  if (KIND == 1) return any(((device uint4 *)b)[i / 4]);\n"
	"  if (KIND == 2) { S s = ((device S *)b)[i / 8]; return any(as_type<uint4>(s.a)) | s.b | as_type<uint>(s.c) | as_type<uint>(s.d) | s.e; }\n"
	"  if (KIND == 3) return ((device uchar *)b)[i * 4] * 0x01010101u;\n"
	"  if (KIND == 4) return ((device ushort *)b)[i * 2] * 0x00010001u;\n"
	"  if (KIND == 5) return c[i];\n"
	"  if (KIND == 6) return b[long(FIX) * 4];\n"
	"  if (KIND == 7) return any(((constant uint4 *)c)[FIX]);\n"
	"  if (KIND == 8) return any(((device uint4 *)b)[at.edge]);\n"
	"  if (KIND == 9) return *p;\n"
	"  if (KIND == 10) { uint2 r = large(b + i, 1) | large(b + i + 1, 2) | large(b + i + 2, at.n) | large(b + i + 3, 4); *noise = r.y; return r.x; }\n"
	// a dropped write goes somewhere: what it leaves there must not come back as the next one's old value
	"  if (KIND >= 11 && KIND <= 16 && i) atomic_store_explicit(at1, 0x40404040u, memory_order_relaxed);\n"
	"  if (KIND == 11) return atomic_load_explicit(at1, memory_order_relaxed);\n"
	"  if (KIND == 12) return atomic_fetch_or_explicit(at1, 0u, memory_order_relaxed);\n"
	"  if (KIND == 13) return atomic_exchange_explicit(at1, 0x55555555u, memory_order_relaxed);\n"
	"  if (KIND == 14) { uint e = 1; bool same = atomic_compare_exchange_weak_explicit(at1, &e, 1u, memory_order_relaxed, memory_order_relaxed); return same ? 2 : e; }\n"
	"  if (KIND == 15) return atomic_fetch_min_explicit(at1, 0xffffffffu, memory_order_relaxed);\n"
	"  if (KIND == 16) return as_type<uint>(atomic_fetch_add_explicit((device atomic_float *)(b + i), 0.0f, memory_order_relaxed));\n"
	"  if (KIND == 20) b[i] = w.x;\n"
	"  if (KIND == 21) ((device uint4 *)b)[i / 4] = w;\n"
	"  if (KIND == 22) { S s; s.a = as_type<float4>(w); s.b = s.e = w.x; s.c = as_type<half2>(w.x); s.d = as_type<uchar4>(w.x); ((device S *)b)[i / 8] = s; }\n"
	"  if (KIND == 23) ((device uchar *)b)[i * 4] = 0x99;\n"
	"  if (KIND == 24) ((device ushort *)b)[i * 2] = 0x9999;\n"
	"  if (KIND == 25) b[long(FIX) * 4] = w.x;\n"
	"  if (KIND == 26) ((device uint4 *)b)[at.edge] = w;\n"
	"  if (KIND == 27) *p = w.x;\n"
	"  if (KIND == 28) atomic_store_explicit(at1, w.x, memory_order_relaxed);\n"
	"  if (KIND == 29) atomic_fetch_add_explicit(at1, 0x44444444u, memory_order_relaxed);\n"
	"  return 1; }\n"
	"#define ARGS device uint *b [[buffer(0)]], device uint *o [[buffer(1)]], constant uint *c [[buffer(2)]], constant At &at [[buffer(3)]]\n"
	"kernel void bn_k(ARGS) { o[0] = probe(b, c, at, o + 1); }\n"
	"vertex void bn_v(ARGS) { o[0] = probe(b, c, at, o + 1); }\n"
	"vertex float4 bn_at(uint v [[vertex_id]]) { return float4(v == 1 ? 3 : -1, v == 2 ? 3 : -1, 0, 1); }\n"
	"fragment float4 bn_f(ARGS) { o[0] = probe(b, c, at, o + 1); return float4(1); }\n";

static BOOL allWords(id<MTLBuffer> b, uint32_t v)
{
	const uint32_t *w = b.contents;
	for (NSUInteger i = 0; i < b.length / 4; i++)
		if (w[i] != v) return NO;
	return YES;
}

static void boundsCases(void)
{
	static const struct { uint32_t kind; const char *name; } K[] = {
		{0, "load-word"}, {1, "load-vector"}, {2, "load-struct"}, {3, "load-byte"}, {4, "load-short"}, {5, "load-constant"}, {6, "load-fixed"},
		{7, "load-constant-fixed"}, {8, "load-across-end"}, {9, "load-loop-pointer"}, {10, "load-shared-function"}, {11, "load-atomic"}, {12, "atomic-or"},
		{13, "atomic-exchange"}, {14, "atomic-compare-exchange"}, {15, "atomic-min"}, {16, "atomic-float-add"},
		{20, "store-word"}, {21, "store-vector"}, {22, "store-struct"}, {23, "store-byte"}, {24, "store-short"}, {25, "store-fixed"}, {26, "store-across-end"},
		{27, "store-loop-pointer"}, {28, "store-atomic"}, {29, "atomic-add"},
	};
	NSError *e = nil;
	id<MTLLibrary> l = [dev newLibraryWithSource:kBoundsSource options:[MTLCompileOptions new] error:&e];
	if (!l) { result("bounds", NO, @"library: %@", e.localizedDescription); return; }
	// the bound buffer ends in the middle of its fourth vector; the other one lies behind it, whole vectors away. Drivers
	// hand out addresses upwards, downwards or from pools: any two of these that lie so will do
	enum { LEN = 56, NV = 32 };
	id<MTLBuffer> bound = nil, out = [dev newBufferWithLength:16 options:0], other = nil;
	NSMutableArray *shorts = [NSMutableArray array], *longs = [NSMutableArray array];
	int64_t away = 0;
	for (int i = 0; i < NV; i++) {
		[shorts addObject:[dev newBufferWithLength:LEN options:0]];
		[longs addObject:[dev newBufferWithLength:256 options:0]];
	}
	for (id<MTLBuffer> x in shorts)
		for (id<MTLBuffer> b in longs) {
			int64_t d = (int64_t)(b.gpuAddress - x.gpuAddress);
			if (d >= 64 && d % 128 == 0 && d / 16 < INT32_MAX && (!other || d < away)) { bound = x; other = b; away = d; }
		}
	if (!other) { result("bounds", NO, @"no buffer behind another one (%llx %llx)", ((id<MTLBuffer>)shorts[0]).gpuAddress, ((id<MTLBuffer>)longs[0]).gpuAddress); return; }
	[shorts removeObject:bound];
	NSArray *all = [shorts arrayByAddingObjectsFromArray:longs]; // nobody may touch these
	MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:1 height:1 mipmapped:NO];
	td.usage = MTLTextureUsageRenderTarget;
	id<MTLTexture> t = [dev newTextureWithDescriptor:td];
	for (size_t k = 0; k < sizeof K / sizeof *K; k++) {
		NSMutableString *bad = [NSMutableString string];
		for (int stage = 0; stage < 3; stage++) for (int outside = 0; outside < 2; outside++) @autoreleasepool {
			static NSString *const F[3] = {@"bn_k", @"bn_v", @"bn_f"};
			const char *what[3] = {"kernel", "vertex", "fragment"};
			int32_t fix = outside ? (int32_t)(away / 16) : 0;
			MTLFunctionConstantValues *cv = [MTLFunctionConstantValues new];
			[cv setConstantValue:&K[k].kind type:MTLDataTypeUInt atIndex:0];
			[cv setConstantValue:&fix type:MTLDataTypeInt atIndex:1];
			id<MTLFunction> f = [l newFunctionWithName:F[stage] constantValues:cv error:&e];
			id ps = nil;
			if (stage == 0) ps = [dev newComputePipelineStateWithFunction:f error:&e];
			else {
				MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
				d.vertexFunction = stage == 1 ? f : [l newFunctionWithName:@"bn_at"];
				d.fragmentFunction = stage == 1 ? nil : f;
				d.rasterizationEnabled = stage == 2;
				d.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
				ps = [dev newRenderPipelineStateWithDescriptor:d error:&e];
			}
			if (!ps) { [bad appendFormat:@" %s: no pipeline (%@);", what[stage], e.localizedDescription]; continue; }
			memset(bound.contents, 0x55, LEN);
			memset(out.contents, 0xee, 16);
			for (id<MTLBuffer> b in all) memset(b.contents, 0x77, b.length);
			struct { int64_t i; uint32_t edge, n; } at = {outside ? away / 4 : 0, outside ? 3 : 0, 4};
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			if (stage == 0) {
				id<MTLComputeCommandEncoder> en = [cb computeCommandEncoder];
				[en setComputePipelineState:ps];
				[en setBuffer:bound offset:0 atIndex:0];
				[en setBuffer:out offset:0 atIndex:1];
				[en setBuffer:bound offset:0 atIndex:2];
				[en setBytes:&at length:sizeof at atIndex:3];
				[en dispatchThreads:MTLSizeMake(1, 1, 1) threadsPerThreadgroup:MTLSizeMake(1, 1, 1)];
				[en endEncoding];
			} else {
				MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
				rp.colorAttachments[0].texture = t;
				rp.colorAttachments[0].loadAction = MTLLoadActionClear;
				id<MTLRenderCommandEncoder> en = [cb renderCommandEncoderWithDescriptor:rp];
				[en setRenderPipelineState:ps];
				id<MTLBuffer> bs[3] = {bound, out, bound};
				for (int i = 0; i < 3; i++) if (stage == 1) [en setVertexBuffer:bs[i] offset:0 atIndex:i]; else [en setFragmentBuffer:bs[i] offset:0 atIndex:i];
				if (stage == 1) [en setVertexBytes:&at length:sizeof at atIndex:3]; else [en setFragmentBytes:&at length:sizeof at atIndex:3];
				[en drawPrimitives:stage == 1 ? MTLPrimitiveTypePoint : MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:stage == 1 ? 1 : 3];
				[en endEncoding];
			}
			[cb commit];
			[cb waitUntilCompleted];
			uint32_t got = *(uint32_t *)out.contents;
			BOOL store = K[k].kind >= 20, kept = allWords(bound, 0x55555555), others = YES;
			for (id<MTLBuffer> b in all) others = others && allWords(b, 0x77777777);
			const char *w = what[stage], *at2 = outside ? "outside" : "inside";
			if (cb.status != MTLCommandBufferStatusCompleted) [bad appendFormat:@" %s %s: status %ld;", w, at2, (long)cb.status];
			if (got != (store ? 1 : outside ? 0 : 0x55555555)) [bad appendFormat:@" %s %s: read %08x;", w, at2, got];
			if (kept == (store && !outside)) [bad appendFormat:@" %s %s: %s;", w, at2, kept ? "nothing written" : "the bound buffer changed"];
			if (!others) [bad appendFormat:@" %s %s: wrote into another buffer;", w, at2];
		}
		result([NSString stringWithFormat:@"bounds-%s", K[k].name].UTF8String, !bad.length, @"%@", bad.length ? bad : @"kernel, vertex, fragment: right inside, 0 or dropped outside");
	}
}

// Thousands of small command buffers, as WindowServer makes them in minutes: a finished one must leave nothing behind
static uint64_t footprint(void)
{
	task_vm_info_data_t v;
	mach_msg_type_number_t n = TASK_VM_INFO_COUNT;
	return task_info(mach_task_self(), TASK_VM_INFO, (task_info_t)&v, &n) == KERN_SUCCESS ? v.phys_footprint : 0;
}
static void cbLeakCases(void)
{
	id<MTLBuffer> b = [dev newBufferWithLength:4096 options:MTLResourceStorageModeShared];
	uint64_t at[3];
	double ms[3];
	const int n = 10000;
	int failed = 0, wrong = 0;
	for (int round = 0; round < 3; round++) { // the first one fills the caches
		CFTimeInterval t0 = CACurrentMediaTime();
		for (int i = 0; i < n; i++)
			@autoreleasepool {
				id<MTLCommandBuffer> cb = [queue commandBuffer];
				id<MTLBlitCommandEncoder> e = [cb blitCommandEncoder];
				[e fillBuffer:b range:NSMakeRange(0, 4096) value:(uint8_t)i];
				[e endEncoding];
				[cb commit];
				if (i % 16 != 15) continue;
				[cb waitUntilCompleted];
				failed += cb.status != MTLCommandBufferStatusCompleted;
				wrong += ((uint8_t *)b.contents)[4095] != (uint8_t)i;
			}
		ms[round] = (CACurrentMediaTime() - t0) * 1e3;
		at[round] = footprint();
	}
	double grown = ((double)at[2] - (double)at[0]) / 1048576;
	result("cbleak", at[0] && at[2] && grown < 8 && !failed && !wrong, @"%.1f MB more after %d command buffers, %d failed, %d wrong", grown, 2 * n, failed, wrong);
	printf("time %d command buffers: %.0f, %.0f, %.0f ms\n", n, ms[0], ms[1], ms[2]);
}

// Command buffers that fail (only our layer has the hook, see submitOnQueue): one while it is recorded, one whose second part can't be
// submitted while the GPU still works for the first. The program hears of it, and nothing after them is spoilt.
static id<MTLCommandBuffer> fillCb(id<MTLBuffer> b, uint8_t v, NSString *label)
{
	id<MTLCommandBuffer> cb = [queue commandBuffer];
	cb.label = label;
	id<MTLBlitCommandEncoder> e = [cb blitCommandEncoder];
	[e fillBuffer:b range:NSMakeRange(0, b.length) value:v];
	[e endEncoding];
	return cb;
}
static int notAll(id<MTLBuffer> b, uint8_t v)
{
	int bad = 0;
	for (NSUInteger i = 0; i < b.length; i++) bad += ((uint8_t *)b.contents)[i] != v;
	return bad;
}
static void cbFailCases(void)
{
	id<MTLBuffer> a = [dev newBufferWithLength:65536 options:MTLResourceStorageModeShared], b = [dev newBufferWithLength:65536 options:MTLResourceStorageModeShared],
	              c = [dev newBufferWithLength:65536 options:MTLResourceStorageModeShared];
	@autoreleasepool {
		id<MTLBuffer> p = nil; // a new Private buffer reads as zero even when the first command buffer that uses it fails
		for (int i = 0; i < 8; i++) @autoreleasepool { // (over memory that was used before)
			id<MTLCommandBuffer> z = fillCb(p = [dev newBufferWithLength:65536 options:MTLResourceStorageModePrivate], 0xee, nil);
			[z commit];
			[z waitUntilCompleted];
			p = nil;
		}
		p = [dev newBufferWithLength:65536 options:MTLResourceStorageModePrivate];
		id<MTLCommandBuffer> x = fillCb(a, 1, @"cbfail");
		id<MTLBlitCommandEncoder> e = [x blitCommandEncoder];
		[e copyFromBuffer:p sourceOffset:0 toBuffer:a destinationOffset:0 size:16];
		[e endEncoding];
		[x commit];
		[x waitUntilCompleted];
		id<MTLCommandBuffer> z = [queue commandBuffer];
		e = [z blitCommandEncoder];
		[e copyFromBuffer:p sourceOffset:0 toBuffer:c destinationOffset:0 size:65536];
		[e endEncoding];
		[z commit];
		[z waitUntilCompleted];
		const int old = notAll(c, 0);
		id<MTLCommandBuffer> y = fillCb(b, 2, nil);
		[y commit];
		[y waitUntilCompleted];
		result("cbfail-record", x.status == MTLCommandBufferStatusError && !notAll(a, 0) && y.status == MTLCommandBufferStatusCompleted && !notAll(b, 2) && !old,
		       @"status %lu, %d bytes of it written; the next one: status %lu, %d bytes wrong; its new Private buffer: %d bytes not zero", (unsigned long)x.status, notAll(a, 0),
		       (unsigned long)y.status, notAll(b, 2), old);
		memset(c.contents, 0, 65536);
	}
	MTLCommandBufferStatus was;
	id<MTLCommandQueue> first = queue;
	@autoreleasepool {
		id<MTLCommandBuffer> busy = [queue commandBuffer]; // the GPU stands for half a second
		busy.label = @"cbfail-stall";
		[[busy blitCommandEncoder] endEncoding];
		[busy commit];
		[busy waitUntilScheduled];
		queue = [dev newCommandQueue]; // (a queue tells of its command buffers in their order: on the same one the GPU would be through)
		id<MTLCommandBuffer> x = fillCb(a, 7, @"cbfail");
		[x encodeSignalEvent:[dev newSharedEvent] value:1];
		id<MTLBlitCommandEncoder> e = [x blitCommandEncoder];
		[e fillBuffer:c range:NSMakeRange(0, 65536) value:8];
		[e endEncoding];
		[x commit];
		[x waitUntilCompleted];
		was = x.status;
	}
	id<MTLCommandBuffer> last = nil;
	for (int i = 0; i < 20; i++)
		@autoreleasepool { [(last = fillCb(b, (uint8_t)(20 + i), nil)) commit]; }
	[last waitUntilCompleted];
	queue = first;
	result("cbfail-part", was == MTLCommandBufferStatusError && !notAll(a, 7) && !notAll(b, 39) && !notAll(c, 0),
	       @"status %lu; %d bytes of its first part wrong, %d of the second written, %d wrong of the 20 after it", (unsigned long)was, notAll(a, 7), notAll(c, 0), notAll(b, 39));
}

// ---- multisampling: every way a client gets one sample out of four ----
static NSString *const kMsSource = @"#include <metal_stdlib>\n"
	"using namespace metal;\n"
	"vertex float4 ms_vs(uint vid [[vertex_id]]) { return float4(vid == 1 ? 3.0 : -1.0, vid == 2 ? 3.0 : -1.0, 0.0, 1.0); }\n"
	"fragment float4 ms_half(float4 p [[position]]) { if (p.x > 8.0) discard_fragment(); return float4(1.0, 0.5, 0.0, 1.0); }\n"
	"fragment float4 ms_resolve(float4 p [[position]], texture2d_ms<float> t [[texture(0)]]) {\n"
	"  uint n = t.get_num_samples(); float4 v = 0.0; for (uint i = 0; i < n; i++) v += t.read(uint2(p.xy), i); return v / float(n); }\n"
	"kernel void int_bool(device uint *out [[buffer(0)]], uint i [[thread_position_in_grid]]) {\n"
	"  bool2 b = bool2(i & uint2(2, 1)); uint2 v = select(uint2(0), uint2(2, 1), b); out[i] = (v.x | v.y) + (bool(i & 4) ? 4 : 0); }\n"
	"kernel void ms_read(texture2d_ms<float> t [[texture(0)]], device float4 *out [[buffer(0)]]) {\n"
	"  out[0] = float4(t.get_num_samples(), t.get_width(), t.get_height(), 0.0); out[1] = t.read(uint2(2, 2), 0); out[2] = t.read(uint2(12, 2), 3); }\n";

static BOOL msCheck(id<MTLTexture> t, NSString *name, NSString *what)
{
	uint8_t px[16 * 16 * 4];
	memset(px, 0x77, sizeof px);
	[t getBytes:px bytesPerRow:64 fromRegion:MTLRegionMake2D(0, 0, 16, 16) mipmapLevel:0];
	const uint8_t *l = px + (2 * 16 + 2) * 4, *r = px + (2 * 16 + 12) * 4;
	BOOL ok = l[0] == 255 && abs(l[1] - 128) <= 1 && l[2] == 0 && l[3] == 255 && r[0] == 0 && r[1] == 0 && r[2] == 255 && r[3] == 255;
	result(name.UTF8String, ok, @"%@: drawn (%d,%d,%d,%d) want (255,128,0,255), cleared (%d,%d,%d,%d) want (0,0,255,255)", what, l[0], l[1], l[2], l[3], r[0], r[1], r[2], r[3]);
	return ok;
}

static void msaaCases(void)
{
	NSError *e = nil;
	id<MTLLibrary> l = [dev newLibraryWithSource:kMsSource options:[MTLCompileOptions new] error:&e];
	if (!l) { result("msaa", NO, @"library: %@", e.localizedDescription); return; }
	MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
	d.vertexFunction = [l newFunctionWithName:@"ms_vs"];
	d.fragmentFunction = [l newFunctionWithName:@"ms_half"];
	d.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
	d.rasterSampleCount = 4;
	id<MTLRenderPipelineState> draw = [dev newRenderPipelineStateWithDescriptor:d error:&e];
	d.fragmentFunction = [l newFunctionWithName:@"ms_resolve"];
	d.rasterSampleCount = 1;
	id<MTLRenderPipelineState> res = [dev newRenderPipelineStateWithDescriptor:d error:&e];
	if (!draw || !res) { result("msaa", NO, @"pipelines %d %d: %@", draw != nil, res != nil, e.localizedDescription); return; }
	id<MTLTexture> (^target)(void) = ^{ return tex2d(MTLPixelFormatRGBA8Unorm, 16, 16, NO, MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead); };
	id<MTLTexture> (^multi)(MTLTextureUsage) = ^(MTLTextureUsage u) {
		MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:16 height:16 mipmapped:NO];
		td.textureType = MTLTextureType2DMultisample;
		td.sampleCount = 4;
		td.usage = u;
		td.storageMode = MTLStorageModePrivate;
		return [dev newTextureWithDescriptor:td];
	};
	// one pass over m; resolves into t with the store action a, given at the pass or (late) before its end
	void (^pass)(id<MTLCommandBuffer>, id<MTLTexture>, id<MTLTexture>, MTLLoadAction, MTLStoreAction, BOOL, BOOL) =
	    ^(id<MTLCommandBuffer> cb, id<MTLTexture> m, id<MTLTexture> t, MTLLoadAction load, MTLStoreAction a, BOOL late, BOOL drawIt) {
		MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
		rp.colorAttachments[0].texture = m;
		rp.colorAttachments[0].resolveTexture = t;
		rp.colorAttachments[0].loadAction = load;
		rp.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 1, 1);
		rp.colorAttachments[0].storeAction = late ? MTLStoreActionUnknown : a;
		id<MTLRenderCommandEncoder> en = [cb renderCommandEncoderWithDescriptor:rp];
		if (drawIt) {
			[en setRenderPipelineState:draw];
			[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
		}
		if (late) [en setColorStoreAction:a atIndex:0];
		[en endEncoding];
	};
	const MTLTextureUsage rt = MTLTextureUsageRenderTarget, all = rt | MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite;
	{
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		id<MTLTexture> t = target();
		pass(cb, multi(rt), t, MTLLoadActionClear, MTLStoreActionMultisampleResolve, NO, YES);
		[cb commit]; [cb waitUntilCompleted];
		msCheck(t, @"msaa-resolve", @"store action MultisampleResolve");
	}
	{
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		id<MTLTexture> t = target();
		pass(cb, multi(all), t, MTLLoadActionClear, MTLStoreActionStoreAndMultisampleResolve, YES, YES);
		[cb commit]; [cb waitUntilCompleted];
		msCheck(t, @"msaa-late", @"store action set at the end of the pass");
	}
	{
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		id<MTLTexture> t = target(), m = multi(all);
		pass(cb, m, nil, MTLLoadActionClear, MTLStoreActionStore, NO, YES);
		pass(cb, m, t, MTLLoadActionLoad, MTLStoreActionMultisampleResolve, NO, NO);
		[cb commit]; [cb waitUntilCompleted];
		msCheck(t, @"msaa-empty", @"resolved by a pass that draws nothing");
	}
	{ // bool(x) is x != 0, not the lowest bit (ANGLE's blitVS makes its corners so: nothing was drawn)
		id<MTLBuffer> out = [dev newBufferWithLength:32 options:MTLResourceStorageModeShared];
		BOOL ok = runKernel([dev newComputePipelineStateWithFunction:[l newFunctionWithName:@"int_bool"] error:&e], MTLSizeMake(8, 1, 1), @[], @[], @[out]);
		const uint32_t *o = out.contents;
		for (uint32_t i = 0; i < 8; i++) if (o[i] != i) ok = NO;
		result("int-bool", ok, @"%u %u %u %u %u %u %u %u want 0 to 7", o[0], o[1], o[2], o[3], o[4], o[5], o[6], o[7]);
	}
	id<MTLTexture> m = multi(all), t = target();
	{
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		pass(cb, m, nil, MTLLoadActionClear, MTLStoreActionStore, NO, YES);
		MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
		rp.colorAttachments[0].texture = t;
		rp.colorAttachments[0].loadAction = MTLLoadActionClear;
		rp.colorAttachments[0].storeAction = MTLStoreActionStore;
		id<MTLRenderCommandEncoder> en = [cb renderCommandEncoderWithDescriptor:rp];
		[en setRenderPipelineState:res];
		[en setFragmentTexture:m atIndex:0];
		[en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
		[en endEncoding];
		[cb commit]; [cb waitUntilCompleted];
		msCheck(t, @"msaa-shader", @"resolved by a fragment function (ANGLE's way: WebGL with antialias)");
	}
	{
		id<MTLBuffer> out = [dev newBufferWithLength:48 options:MTLResourceStorageModeShared];
		BOOL ok = runKernel([dev newComputePipelineStateWithFunction:[l newFunctionWithName:@"ms_read"] error:&e], MTLSizeMake(1, 1, 1), @[m], @[], @[out]);
		const float *o = out.contents;
		ok = ok && o[0] == 4 && o[1] == 16 && o[2] == 16 && near4(o + 4, 1, 0.5, 0, 1, 0.005f) && near4(o + 8, 0, 0, 1, 1, 0.005f);
		result("msaa-kernel", ok, @"samples %.0f size %.0fx%.0f, drawn (%.2f %.2f %.2f %.2f), cleared (%.2f %.2f %.2f %.2f)", o[0], o[1], o[2], o[4], o[5], o[6], o[7],
		       o[8], o[9], o[10], o[11]);
	}
}

// A draw whose vertex function reads memory after one whose vertex function reads none, in the same pass: CoreGraphics draws a line of text so (first the white page,
// then the glyphs out of a buffer). On Haswell the second draw read nothing but zeros and Safari's pages had no text.
static void afterPlainCases(void)
{
	NSString *src = @"#include <metal_stdlib>\nusing namespace metal;\nstruct O { float4 p [[position]]; float4 c; };\n"
	    "struct Q { float4 at; float4 color; };\n"
	    "vertex O plain(uint v [[vertex_id]]) { return {float4((v & 1) ? 1 : -1, (v & 2) ? 1 : -1, 0, 1), float4(0.25)}; }\n"
	    "vertex O reads(uint v [[vertex_id]], uint i [[instance_id]], const device Q *q [[buffer(1)]]) { Q x = q[i]; return {float4(x.at.x + (v & 1) * x.at.z, x.at.y + ((v >> 1) & 1) * x.at.w, 0, 1), x.color}; }\n"
	    "fragment float4 f(O i [[stage_in]]) { return i.c; }\n";
	NSError *e = nil;
	id<MTLLibrary> l = [dev newLibraryWithSource:src options:nil error:&e];
	if (!l) { result("after-plain", NO, @"library: %@", e.localizedDescription); return; }
	id<MTLRenderPipelineState> ps[2];
	for (int i = 0; i < 2; i++) {
		MTLRenderPipelineDescriptor *p = [MTLRenderPipelineDescriptor new];
		p.vertexFunction = [l newFunctionWithName:i ? @"reads" : @"plain"];
		p.fragmentFunction = [l newFunctionWithName:@"f"];
		p.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
		ps[i] = [dev newRenderPipelineStateWithDescriptor:p error:&e];
		if (!ps[i]) { result("after-plain", NO, @"pipeline: %@", e.localizedDescription); return; }
	}
	const float quads[16] = {-1, -1, 0.5, 1, 1, 0, 0, 1, 0, 0, 1, 0.5, 0, 1, 0, 1};
	id<MTLBuffer> b = [dev newBufferWithBytes:quads length:sizeof quads options:0];
	MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:32 height:32 mipmapped:NO];
	td.usage = MTLTextureUsageRenderTarget;
	int wrong = 0;
	for (int round = 0; round < 3; round++) {
		id<MTLTexture> t = [dev newTextureWithDescriptor:td];
		MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor new];
		rp.colorAttachments[0].texture = t;
		rp.colorAttachments[0].loadAction = MTLLoadActionClear;
		rp.colorAttachments[0].storeAction = MTLStoreActionStore;
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		id<MTLRenderCommandEncoder> r = [cb renderCommandEncoderWithDescriptor:rp];
		[r setRenderPipelineState:ps[0]];
		[r drawPrimitives:MTLPrimitiveTypeTriangleStrip vertexStart:0 vertexCount:4];
		[r setRenderPipelineState:ps[1]];
		[r setVertexBuffer:b offset:0 atIndex:1];
		[r drawPrimitives:MTLPrimitiveTypeTriangleStrip vertexStart:0 vertexCount:4 instanceCount:2];
		[r endEncoding];
		[cb commit];
		[cb waitUntilCompleted];
		uint32_t px[32 * 32];
		[t getBytes:px bytesPerRow:128 fromRegion:MTLRegionMake2D(0, 0, 32, 32) mipmapLevel:0];
		for (int y = 0; y < 32; y++)
			for (int x = 0; x < 32; x++) {
				const uint32_t want = x < 8 && y >= 16 ? 0xff0000ff : x >= 16 && y >= 8 && y < 16 ? 0xff00ff00 : 0x40404040;
				wrong += px[y * 32 + x] != want;
			}
	}
	result("after-plain", !wrong, @"a draw that reads memory after one that reads none: %d of 3072 pixels wrong", wrong);
}

// textures and samplers out of argument buffers, in every shape a program can write. A device without descriptor indexing gives each one a
// descriptor of its own, read out of the buffer when the draw is encoded; what it cannot name must be refused, never drawn wrong
static NSString *const kArgBuf = @"#include <metal_stdlib>\nusing namespace metal;\n"
	"struct Fix { texture2d<float> a; texture2d<float> b; sampler s; texture2d<float, access::write> w; float k; };\n"
	"kernel void fixed(constant Fix &x [[buffer(0)]], device float *o [[buffer(1)]]) {\n"
	"	o[0] = x.a.sample(x.s, float2(1.25, 0.5)).x; o[1] = x.b.read(uint2(0)).x; o[2] = is_null_texture(x.b); o[3] = x.k; x.w.write(float4(7), uint2(1, 0)); }\n"
	"struct Arr { array<texture2d<float>, 4> t; array<sampler, 2> s; };\n"
	"kernel void computed(constant Arr &x [[buffer(0)]], device float *o [[buffer(1)]], constant uint &i [[buffer(2)]], uint g [[thread_position_in_grid]]) {\n"
	"	o[g] = x.t[g].read(uint2(0)).x + 100 * x.t[(g + i) & 3].sample(x.s[g & 1], float2(1.25, 0.5)).x; }\n"
	"struct Mat { texture2d<float> a; texture2d<float> b; float f; };\nstruct Mats { float first; Mat m[3]; };\n"
	"kernel void structs(constant Mats &x [[buffer(0)]], device float *o [[buffer(1)]], uint g [[thread_position_in_grid]]) { o[g] = x.m[g].b.read(uint2(0)).x * x.m[g].f; }\n"
	"kernel void unbounded(constant Mat *x [[buffer(0)]], device float *o [[buffer(1)]], uint g [[thread_position_in_grid]]) { o[g] = x[g].a.read(uint2(0)).x; }\n"
	"struct Outer { constant Mat *m; };\n"
	"kernel void nested(constant Outer &x [[buffer(0)]], device float *o [[buffer(1)]], uint g [[thread_position_in_grid]]) { o[g] = x.m->a.read(uint2(0)).x; }\n"
	"struct Many { array<texture2d<float>, 90> t; };\n"
	"kernel void many(constant Many &x [[buffer(0)]], device float *o [[buffer(1)]], uint g [[thread_position_in_grid]]) { o[g] = x.t[g].read(uint2(0)).x; }\n"
	"struct V { float4 p [[position]]; float2 uv; };\n"
	"vertex V vs(uint i [[vertex_id]], constant Mat &x [[buffer(0)]]) { V v; v.uv = float2((i << 1) & 2, i & 2); v.p = float4(v.uv * 2 - 1, 0, 1); v.p.x += x.b.read(uint2(0)).x * 0; return v; }\n"
	"fragment float4 fs(V v [[stage_in]], constant Arr &x [[buffer(0)]], constant uint &i [[buffer(1)]]) { return x.t[i].sample(x.s[0], v.uv) + x.t[3].sample(x.s[1], v.uv); }\n";

static void argbufCases(void)
{
	const BOOL fixed = dev.argumentBuffersSupport == MTLArgumentBuffersTier1;
	NSError *le = nil;
	id<MTLLibrary> l = [dev newLibraryWithSource:kArgBuf options:nil error:&le];
	if (!l) { result("argbuf-library", NO, @"%@", le); return; }
	NSMutableArray<id<MTLTexture>> *t = [NSMutableArray array]; // t[i] holds i + 1 left, i + 11 right
	for (int i = 0; i < 6; i++) {
		MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatR32Float width:2 height:1 mipmapped:NO];
		td.usage = MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite;
		float px[2] = {i + 1, i + 11};
		[t addObject:[dev newTextureWithDescriptor:td]];
		[t[i] replaceRegion:MTLRegionMake2D(0, 0, 2, 1) mipmapLevel:0 withBytes:px bytesPerRow:8];
	}
	NSMutableArray<id<MTLSamplerState>> *s = [NSMutableArray array]; // 1.25 is the right texel clamped, the left one repeated
	for (int i = 0; i < 2; i++) {
		MTLSamplerDescriptor *sd = [MTLSamplerDescriptor new];
		sd.supportArgumentBuffers = YES;
		sd.sAddressMode = i ? MTLSamplerAddressModeRepeat : MTLSamplerAddressModeClampToEdge;
		[s addObject:[dev newSamplerStateWithDescriptor:sd]];
	}
	id<MTLBuffer> out = [dev newBufferWithLength:4096 options:MTLResourceStorageModeShared];
	float *o = out.contents;
	__block NSString *err = nil;
	id<MTLComputePipelineState> (^pipe)(NSString *) = ^(NSString *n) {
		NSError *e = nil;
		id<MTLComputePipelineState> k = [dev newComputePipelineStateWithFunction:[l newFunctionWithName:n] error:&e];
		err = k ? @"" : e.localizedDescription ?: @"no text";
		return k;
	};
	// n copies of the argument buffer, 1024 bytes apart, each filled by set
	id<MTLBuffer> (^args)(NSString *, int, void (^)(id<MTLArgumentEncoder>, int)) = ^(NSString *fn, int n, void (^set)(id<MTLArgumentEncoder>, int)) {
		id<MTLArgumentEncoder> en = [[l newFunctionWithName:fn] newArgumentEncoderWithBufferIndex:0];
		id<MTLBuffer> b = [dev newBufferWithLength:1024 * n options:MTLResourceStorageModeShared];
		for (int i = 0; i < n; i++) { [en setArgumentBuffer:b offset:1024 * i]; set(en, i); }
		return b;
	};
	BOOL (^run)(id<MTLComputePipelineState>, id<MTLBuffer>, int, int, void (^)(void)) = ^(id<MTLComputePipelineState> k, id<MTLBuffer> ab, int copies, int threads, void (^late)(void)) {
		memset(o, 0, 4096);
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
		[e setComputePipelineState:k];
		for (int i = 0; i < 6; i++) [e useResource:t[i] usage:MTLResourceUsageRead | MTLResourceUsageWrite];
		const uint32_t one = 1;
		[e setBytes:&one length:4 atIndex:2];
		for (int i = 0; i < copies; i++) {
			[e setBuffer:ab offset:1024 * i atIndex:0];
			[e setBuffer:out offset:256 * i atIndex:1];
			[e dispatchThreads:MTLSizeMake(threads, 1, 1) threadsPerThreadgroup:MTLSizeMake(1, 1, 1)];
		}
		[e endEncoding];
		if (late) late();
		[cb commit];
		[cb waitUntilCompleted];
		return (BOOL)(cb.status == MTLCommandBufferStatusCompleted);
	};
	void (^check)(const char *, BOOL, int, const float *) = ^(const char *name, BOOL ran, int n, const float *want) {
		NSString *why = ran ? @"" : @"did not run";
		for (int i = 0; i < n; i++) { why = [why stringByAppendingFormat:@" %g", o[i]]; ran &= o[i] == want[i]; }
		result(name, ran, @"%@", why);
	};
	id<MTLComputePipelineState> k = pipe(@"fixed");
	if (!k) result("argbuf-fixed", NO, @"%@", err);
	else {
		void (^fill)(id<MTLArgumentEncoder>, int) = ^(id<MTLArgumentEncoder> en, int i) { // the second copy: other textures, one of them none
			[en setTexture:t[i] atIndex:0];
			[en setTexture:i ? nil : t[1] atIndex:1];
			[en setSamplerState:s[i] atIndex:2];
			[en setTexture:t[4 + i] atIndex:3];
			*(float *)[en constantDataAtIndex:4] = 5 + i;
		};
		id<MTLBuffer> ab = args(@"fixed", 2, fill);
		BOOL ran = run(k, ab, 2, 1, nil);
		memcpy(o + 4, o + 64, 16);
		float px[4] = {0};
		for (int i = 0; i < 2; i++) [t[4 + i] getBytes:px + 2 * i bytesPerRow:8 fromRegion:MTLRegionMake2D(0, 0, 2, 1) mipmapLevel:0];
		memcpy(o + 8, px, 16);
		check("argbuf-fixed", ran, 12, (float[]){11, 2, 0, 5, 2, 0, 1, 6, 5, 7, 6, 7}); // fixed index, texture + sampler, nil, written, changed between two dispatches
		if (fixed) { // the program's own memory, as setBytes; a buffer that ends before its textures; none at all
			for (int kind = 0; kind < 3; kind++) {
				memset(o, 0, 64);
				id<MTLCommandBuffer> cb = [queue commandBuffer];
				id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
				[e setComputePipelineState:k];
				if (kind == 0) [e setBytes:ab.contents length:512 atIndex:0];
				else if (kind == 1) [e setBuffer:ab offset:ab.length - 4 atIndex:0];
				[e setBuffer:out offset:0 atIndex:1];
				[e dispatchThreads:MTLSizeMake(1, 1, 1) threadsPerThreadgroup:MTLSizeMake(1, 1, 1)];
				[e endEncoding];
				[cb commit];
				[cb waitUntilCompleted];
				const char *const names[] = {"argbuf-setbytes", "argbuf-short", "argbuf-unbound"};
				check(names[kind], cb.status == MTLCommandBufferStatusCompleted, 3, kind ? (float[]){0, 0, 1} : (float[]){11, 2, 0});
			}
			@autoreleasepool { // a texture that is gone: whatever is read, the program goes on
				MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatR32Float width:2 height:1 mipmapped:NO];
				id<MTLTexture> gone = [dev newTextureWithDescriptor:td];
				id<MTLArgumentEncoder> en = [[l newFunctionWithName:@"fixed"] newArgumentEncoderWithBufferIndex:0];
				[en setArgumentBuffer:ab offset:0];
				[en setTexture:gone atIndex:0];
				[en setTexture:gone atIndex:1];
			}
			ran = run(k, ab, 1, 1, nil);
			result("argbuf-gone", ran && o[0] == 0 && o[1] == 0, @"%g %g", o[0], o[1]);
			const uint32_t wild[] = {0xffffffff, 0xa5a5a5a5, 4097, 7}; // memory nobody filled in: whatever is read, the program goes on
			for (int i = 0; i < 4; i++) {
				memset_pattern4(ab.contents, &wild[i], ab.length);
				ran &= run(k, ab, 2, 1, nil);
			}
			result("argbuf-wild", ran, @"%s", ran ? "" : "did not run");
		}
		ab = args(@"fixed", 1, fill); // changed after it was encoded: Metal reads the new one (4), a pushed descriptor is the old one (2), and the layer says so
		ran = run(k, ab, 1, 1, ^{
			id<MTLArgumentEncoder> en = [[l newFunctionWithName:@"fixed"] newArgumentEncoderWithBufferIndex:0];
			[en setArgumentBuffer:ab offset:0];
			[en setTexture:t[3] atIndex:1];
		});
		result("argbuf-late", ran && o[1] == (fixed ? 2 : 4), @"%g", o[1]);
	}
	if (!(k = pipe(@"computed"))) result("argbuf-computed", NO, @"%@", err);
	else check("argbuf-computed", run(k, args(@"computed", 1, ^(id<MTLArgumentEncoder> en, int i) {
		for (int j = 0; j < 4; j++) [en setTexture:t[j] atIndex:j];
		for (int j = 0; j < 2; j++) [en setSamplerState:s[j] atIndex:4 + j];
	}), 1, 4, nil), 4, (float[]){1201, 302, 1403, 104});
	if (!(k = pipe(@"structs"))) result("argbuf-structs", NO, @"%@", err);
	else check("argbuf-structs", run(k, args(@"structs", 1, ^(id<MTLArgumentEncoder> en, int i) {
		*(float *)[en constantDataAtIndex:0] = 9;
		for (int j = 0; j < 3; j++) {
			[en setTexture:t[3] atIndex:1 + 3 * j];
			[en setTexture:t[j] atIndex:2 + 3 * j];
			*(float *)[en constantDataAtIndex:3 + 3 * j] = 10;
		}
	}), 1, 3, nil), 3, (float[]){10, 20, 30});
	NSDictionary *refused = @{@"unbounded": @"its declaration does not bound", @"nested": @"another buffer points to", @"many": @"textures and samplers"};
	for (NSString *n in refused) { // with descriptor indexing they are pipelines like any other
		k = pipe(n);
		result([@"argbuf-" stringByAppendingString:n].UTF8String, fixed ? !k && [err containsString:refused[n]] : k != nil, @"%@", err);
	}
	MTLRenderPipelineDescriptor *rd = [MTLRenderPipelineDescriptor new];
	rd.vertexFunction = [l newFunctionWithName:@"vs"];
	rd.fragmentFunction = [l newFunctionWithName:@"fs"];
	rd.colorAttachments[0].pixelFormat = MTLPixelFormatR32Float;
	id<MTLRenderPipelineState> r = [dev newRenderPipelineStateWithDescriptor:rd error:&le];
	if (!r) { result("argbuf-render", NO, @"%@", le.localizedDescription); return; }
	id<MTLBuffer> va = args(@"vs", 1, ^(id<MTLArgumentEncoder> en, int i) { [en setTexture:t[0] atIndex:1]; });
	id<MTLBuffer> fa = args(@"fs", 2, ^(id<MTLArgumentEncoder> en, int i) {
		for (int j = 0; j < 4; j++) [en setTexture:t[(j + i) % 4] atIndex:j];
		for (int j = 0; j < 2; j++) [en setSamplerState:s[j] atIndex:4 + j];
	});
	MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatR32Float width:4 height:4 mipmapped:NO];
	td.usage = MTLTextureUsageRenderTarget;
	id<MTLTexture> target = [dev newTextureWithDescriptor:td];
	MTLRenderPassDescriptor *pd = [MTLRenderPassDescriptor new];
	pd.colorAttachments[0].texture = target;
	pd.colorAttachments[0].loadAction = MTLLoadActionClear;
	pd.colorAttachments[0].storeAction = MTLStoreActionStore;
	id<MTLCommandBuffer> cb = [queue commandBuffer];
	id<MTLRenderCommandEncoder> e = [cb renderCommandEncoderWithDescriptor:pd];
	[e setRenderPipelineState:r];
	for (int i = 0; i < 4; i++) [e useResource:t[i] usage:MTLResourceUsageRead stages:MTLRenderStageVertex | MTLRenderStageFragment];
	[e setVertexBuffer:va offset:0 atIndex:0];
	for (uint32_t i = 0; i < 2; i++) { // the upper half, then the lower half from the second copy
		const uint32_t pick = 1 + i;
		[e setScissorRect:(MTLScissorRect){0, 2 * i, 4, 2}];
		[e setFragmentBuffer:fa offset:1024 * i atIndex:0];
		[e setFragmentBytes:&pick length:4 atIndex:1];
		[e drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
	}
	[e endEncoding];
	[cb commit];
	[cb waitUntilCompleted];
	float px[16] = {0};
	[target getBytes:px bytesPerRow:16 fromRegion:MTLRegionMake2D(0, 0, 4, 4) mipmapLevel:0];
	o[0] = px[0], o[1] = px[3], o[2] = px[12], o[3] = px[15]; // t1 + t3; t3 + t0
	check("argbuf-render", cb.status == MTLCommandBufferStatusCompleted, 4, (float[]){6, 26, 5, 25});
}

int main(int argc, char **argv)
{
	@autoreleasepool {
		setenv("ANATHEMA_METAL_TEST_FAIL", "cbfail", 1); // both are read once, at the first command buffer
		setenv("ANATHEMA_METAL_TEST_STALL", "cbfail-stall:0.5", 1);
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

		if (want(only, @"msaa")) msaaCases();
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

		if (want(only, @"newtex")) { // a texture made while the GPU is busy: nobody waits for the GPU, and it still reads as zero
			setenv("ANATHEMA_METAL_TEST_STALL", "newtex-stall:0.5", 1); // (only our layer knows it: the queue stands for half a second)
			id<MTLCommandBuffer> busy = [queue commandBuffer];
			busy.label = @"newtex-stall";
			[[busy blitCommandEncoder] endEncoding];
			[busy commit];
			[busy waitUntilScheduled];
			MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:64 height:64 mipmapped:NO];
			CFTimeInterval t0 = CACurrentMediaTime();
			id<MTLTexture> t = [dev newTextureWithDescriptor:td];
			CFTimeInterval made = CACurrentMediaTime() - t0;
			[busy waitUntilCompleted];
			CFTimeInterval all = CACurrentMediaTime() - t0;
			static uint8_t px[64 * 64 * 4];
			memset(px, 0xa5, sizeof px);
			[t getBytes:px bytesPerRow:256 fromRegion:MTLRegionMake2D(0, 0, 64, 64) mipmapLevel:0];
			int lit = 0;
			for (size_t i = 0; i < sizeof px; i++) lit += px[i] != 0;
			result("newtex", t && !lit && made < 0.1, @"made in %.1f ms while the GPU was busy for %.0f ms; %d bytes not zero", made * 1e3, all * 1e3, lit);
		}

		if (want(only, @"reuse")) { // memory of textures and surfaces' images that is used again: nothing of the last life shows, every change does
			setenv("ANATHEMA_METAL_TEST_STALL", "newtex-stall:0.5", 1); // read once, at the first command buffer
			MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm width:96 height:64 mipmapped:NO];
			td.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
			static uint8_t px[96 * 64 * 4], back[96 * 64 * 4];
			memset(px, 0x5a, sizeof px);
			int dirty = 0;
			for (int k = 0; k < 4; k++) @autoreleasepool {
				id<MTLTexture> t = [dev newTextureWithDescriptor:td];
				[t getBytes:back bytesPerRow:384 fromRegion:MTLRegionMake2D(0, 0, 96, 64) mipmapLevel:0];
				for (size_t i = 0; i < sizeof back; i++) dirty += back[i] != 0;
				[t replaceRegion:MTLRegionMake2D(0, 0, 96, 64) mipmapLevel:0 withBytes:px bytesPerRow:384];
				[t getBytes:back bytesPerRow:384 fromRegion:MTLRegionMake2D(0, 0, 96, 64) mipmapLevel:0];
				if (memcmp(back, px, sizeof px)) dirty += 1000000;
			}
			// a surface wrapped anew for every use, changed by the processor (k 1, 2) and by the GPU (k 4) in between
			IOSurfaceRef s = IOSurfaceCreate((__bridge CFDictionaryRef)@{ (id)kIOSurfaceWidth : @96, (id)kIOSurfaceHeight : @64, (id)kIOSurfaceBytesPerElement : @4,
			                                                             (id)kIOSurfacePixelFormat : @((uint32_t)'BGRA') });
			int wrong = 0;
			uint8_t now = 0;
			for (int k = 0; k < 7; k++) @autoreleasepool {
				if (k == 1 || k == 2) {
					now = (uint8_t)(0x30 + k);
					IOSurfaceLock(s, 0, NULL);
					memset(IOSurfaceGetBaseAddress(s), now, IOSurfaceGetBytesPerRow(s) * 64);
					IOSurfaceUnlock(s, 0, NULL);
				}
				if (k == 6) td.pixelFormat = MTLPixelFormatRGBA8Unorm; // another kind of image over the same pages
				id<MTLTexture> t = [dev newTextureWithDescriptor:td iosurface:s plane:0];
				id<MTLCommandBuffer> cb = [queue commandBuffer];
				if (k == 4) {
					now = 0x80;
					MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
					rp.colorAttachments[0].texture = t;
					rp.colorAttachments[0].loadAction = MTLLoadActionClear;
					rp.colorAttachments[0].clearColor = MTLClearColorMake(128 / 255., 128 / 255., 128 / 255., 128 / 255.);
					rp.colorAttachments[0].storeAction = MTLStoreActionStore;
					[[cb renderCommandEncoderWithDescriptor:rp] endEncoding];
				}
				id<MTLBuffer> b = [dev newBufferWithLength:sizeof px options:0];
				id<MTLBlitCommandEncoder> bl = [cb blitCommandEncoder];
				[bl copyFromTexture:t sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(96, 64, 1) toBuffer:b destinationOffset:0
				    destinationBytesPerRow:384 destinationBytesPerImage:sizeof px];
				[bl endEncoding];
				[cb commit];
				[cb waitUntilCompleted];
				for (size_t i = 0; i < sizeof px; i++) wrong += ((const uint8_t *)b.contents)[i] != now;
			}
			CFRelease(s);
			// bytes into a texture while the GPU is busy: nobody waits for it, and what is read back afterwards is right
			id<MTLTexture> t = [dev newTextureWithDescriptor:td];
			id<MTLCommandBuffer> busy = [queue commandBuffer];
			busy.label = @"newtex-stall";
			[[busy blitCommandEncoder] endEncoding];
			[busy commit];
			[busy waitUntilScheduled];
			CFTimeInterval t0 = CACurrentMediaTime();
			[t replaceRegion:MTLRegionMake2D(0, 0, 96, 64) mipmapLevel:0 withBytes:px bytesPerRow:384];
			CFTimeInterval took = CACurrentMediaTime() - t0;
			[t getBytes:back bytesPerRow:384 fromRegion:MTLRegionMake2D(0, 0, 96, 64) mipmapLevel:0];
			result("reuse", !dirty && !wrong && took < 0.1 && !memcmp(back, px, sizeof px), @"new textures: %d bytes not zero; surface: %d bytes wrong; bytes into a texture took %.1f ms while the GPU was busy",
			       dirty, wrong, took * 1e3);
		}

		if (want(only, @"writeback")) { // a surface used again while its last picture is still on the way into its pages: nobody waits, and no picture is lost
			const int W = 2048, H = 2048;
			IOSurfaceRef s = IOSurfaceCreate((__bridge CFDictionaryRef)@{ (id)kIOSurfaceWidth : @(W), (id)kIOSurfaceHeight : @(H), (id)kIOSurfaceBytesPerElement : @4,
			                                                             (id)kIOSurfacePixelFormat : @((uint32_t)'BGRA') });
			MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm width:W height:H mipmapped:NO];
			td.usage = MTLTextureUsageRenderTarget;
			id<MTLTexture> t = [dev newTextureWithDescriptor:td iosurface:s plane:0];
			CFTimeInterval longest = 0, whole = 0, at = 0;
			int round = 0;
			int wrong = 0, uses = 0, seen = -1;
			for (int k = 1; k <= 6; k++) @autoreleasepool {
				MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
				rp.colorAttachments[0].texture = t;
				rp.colorAttachments[0].loadAction = MTLLoadActionClear;
				rp.colorAttachments[0].clearColor = MTLClearColorMake(k * 20 / 255., k * 20 / 255., k * 20 / 255., 1);
				rp.colorAttachments[0].storeAction = MTLStoreActionStore;
				id<MTLCommandBuffer> cb = [queue commandBuffer];
				[[cb renderCommandEncoderWithDescriptor:rp] endEncoding];
				CFTimeInterval c0 = CACurrentMediaTime();
				[cb commit];
				MTLRenderPassDescriptor *load = [MTLRenderPassDescriptor renderPassDescriptor];
				load.colorAttachments[0].texture = t;
				load.colorAttachments[0].loadAction = MTLLoadActionLoad;
				load.colorAttachments[0].storeAction = MTLStoreActionStore;
				while (cb.status < MTLCommandBufferStatusCompleted) @autoreleasepool { // recorded only, never committed
					id<MTLCommandBuffer> c2 = [queue commandBuffer];
					CFTimeInterval t0 = CACurrentMediaTime();
					[[c2 renderCommandEncoderWithDescriptor:load] endEncoding];
					if (CACurrentMediaTime() - t0 > longest) longest = CACurrentMediaTime() - t0, at = t0 - c0, round = k;
					uses++;
					usleep(200);
				}
				whole = MAX(whole, CACurrentMediaTime() - c0);
				if (cb.error) NSLog(@"writeback: %@", cb.error);
				IOSurfaceLock(s, kIOSurfaceLockReadOnly, NULL);
				const uint8_t *q = IOSurfaceGetBaseAddress(s);
				for (int y = 0; y < H; y += 511) if (q[y * IOSurfaceGetBytesPerRow(s) + 4 * (y % W)] != k * 20) wrong++, seen = q[y * IOSurfaceGetBytesPerRow(s) + 4 * (y % W)] * 1000 + k;
				IOSurfaceUnlock(s, kIOSurfaceLockReadOnly, NULL);
			}
			CFRelease(s);
			result("writeback", t && uses > 6 && !wrong && longest < whole / 8, @"the longest of %d uses meanwhile took %.2f ms, %.0f ms into round %d (the picture itself up to %.0f ms); %d of 54 places wrong (the last: %d in round %d)", uses, longest * 1e3, at * 1e3, round, whole * 1e3, wrong, seen / 1000, seen % 1000);
		}

		if (want(only, @"clearload")) { // a surface cleared for the first time and loaded by the next command buffer before the first is done
			int wrong = 0;
			for (int k = 1; k <= 8; k++) @autoreleasepool {
				const int W = 1024, H = 1024;
				IOSurfaceRef s = IOSurfaceCreate((__bridge CFDictionaryRef)@{ (id)kIOSurfaceWidth : @(W), (id)kIOSurfaceHeight : @(H), (id)kIOSurfaceBytesPerElement : @4,
				                                                             (id)kIOSurfacePixelFormat : @((uint32_t)'BGRA') });
				IOSurfaceLock(s, 0, NULL);
				memset(IOSurfaceGetBaseAddress(s), 0x11, IOSurfaceGetBytesPerRow(s) * H);
				IOSurfaceUnlock(s, 0, NULL);
				MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm width:W height:H mipmapped:NO];
				td.usage = MTLTextureUsageRenderTarget;
				id<MTLTexture> t = [dev newTextureWithDescriptor:td iosurface:s plane:0];
				id<MTLCommandBuffer> cb = nil;
				for (int j = 0; j < 2; j++) {
					MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
					rp.colorAttachments[0].texture = t;
					rp.colorAttachments[0].loadAction = j ? MTLLoadActionLoad : MTLLoadActionClear;
					rp.colorAttachments[0].clearColor = MTLClearColorMake(200 / 255., 200 / 255., 200 / 255., 1);
					rp.colorAttachments[0].storeAction = MTLStoreActionStore;
					cb = [queue commandBuffer];
					[[cb renderCommandEncoderWithDescriptor:rp] endEncoding];
					[cb commit];
				}
				[cb waitUntilCompleted];
				IOSurfaceLock(s, kIOSurfaceLockReadOnly, NULL);
				for (int y = 0; y < H; y += 127) wrong += ((const uint8_t *)IOSurfaceGetBaseAddress(s))[y * IOSurfaceGetBytesPerRow(s) + 4 * y] != 200;
				IOSurfaceUnlock(s, kIOSurfaceLockReadOnly, NULL);
				CFRelease(s);
			}
			result("clearload", !wrong, @"%d of 72 places show the old picture", wrong);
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
		if (want(only, @"path"))
			pathCases();
		if (want(only, @"wind"))
			windCases();
		if (want(only, @"stencil8"))
			stencil8Cases();
		if (want(only, @"grow"))
			growCases();
		if (want(only, @"fconst"))
			fconstCases();
		if (want(only, @"bounds"))
			boundsCases();
		if (want(only, @"linked"))
			linkedCases();
		if (want(only, @"selfread"))
			selfReadCases();
		if ([only containsObject:@"mpsint"]) // Apple's MPS kernels: only on request
			mpsIntCases();
		if ([only containsObject:@"allocperf"]) // a measurement: only on request
			allocPerfCases(frames);
		if (want(only, @"usage"))
			usageCases();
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

		if (want(only, @"after-plain")) afterPlainCases();
		if (want(only, @"cbleak")) cbLeakCases();
		if (want(only, @"cbfail")) cbFailCases();
		if (want(only, @"import")) importCases();
		if (want(only, @"clientlife")) clientLifeCases();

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

		if (want(only, @"compressed")) {
			compressedCases();
			bc6Cases();
			compressedFreshCases();
			compressedEdgeCases();
			textureEdgeCases();
		}

		NSError *e0 = nil;
		for (NSArray *c in @[@[@"rs_vs", @"rs_flat"], @[@"rs_strip", @"rs_flat"], @[@"rs_strip", @"rs_one"], @[@"rs_strip", @"rs_all"]]) {
			NSString *fs = c[1];
			if (!want(only, @"msaa-shader-resolve")) break;
			static id<MTLLibrary> rs;
			if (!rs) rs = [dev newLibraryWithSource:kRsSource options:[MTLCompileOptions new] error:&e0];
			if (!rs) printf("library: %s\n", e0.description.UTF8String);
			id<MTLLibrary> keep = lib;
			lib = rs;
			const NSUInteger W = 64, H = 48;
			MTLTextureDescriptor *md = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:W height:H mipmapped:NO], *td = [md copy];
			md.textureType = MTLTextureType2DMultisample;
			md.sampleCount = 4;
			md.storageMode = MTLStorageModePrivate;
			md.usage = td.usage = MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite | MTLTextureUsageRenderTarget;
			if (getenv("RS_USAGE")) md.usage = td.usage = strtoul(getenv("RS_USAGE"), NULL, 0);
			id<MTLTexture> ms = [dev newTextureWithDescriptor:md], out = [dev newTextureWithDescriptor:td];
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			for (int i = 0; i < 2; i++) { // the source yellow, the target cyan
				MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
				rp.colorAttachments[0].texture = i ? out : ms;
				rp.colorAttachments[0].loadAction = MTLLoadActionClear;
				rp.colorAttachments[0].clearColor = i ? MTLClearColorMake(0, 1, 1, 1) : MTLClearColorMake(1, 1, 0, 1);
				rp.colorAttachments[0].storeAction = MTLStoreActionStore;
				[[cb renderCommandEncoderWithDescriptor:rp] endEncoding];
			}
			MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
			rp.colorAttachments[0].texture = out;
			rp.colorAttachments[0].loadAction = MTLLoadActionLoad;
			rp.colorAttachments[0].storeAction = MTLStoreActionStore;
			id<MTLRenderCommandEncoder> e = [cb renderCommandEncoderWithDescriptor:rp];
			struct { float rect[4]; int level, layer; uint8_t gray, pad[7]; } o = {{0, 0, 1, 1}};
			[e setRenderPipelineState:pipeline(c[0], fs, MTLPixelFormatRGBA8Unorm, nil, 1, MTLPixelFormatInvalid)];
			[e setViewport:(MTLViewport){0, 0, W, H, 0, 1}];
			[e setScissorRect:(MTLScissorRect){0, 0, W, H}];
			[e setVertexBytes:&o length:sizeof o atIndex:0];
			[e setFragmentBytes:&o length:sizeof o atIndex:0];
			[e setFragmentTexture:ms atIndex:0];
			[e drawPrimitives:MTLPrimitiveTypeTriangleStrip vertexStart:0 vertexCount:4];
			[e endEncoding];
			[cb commit];
			[cb waitUntilCompleted];
			uint32_t px[W * H];
			[out getBytes:px bytesPerRow:W * 4 fromRegion:MTLRegionMake2D(0, 0, W, H) mipmapLevel:0];
			int bad = 0;
			for (NSUInteger i = 0; i < W * H; i++) bad += px[i] != 0xff00ffff;
			lib = keep;
			result([NSString stringWithFormat:@"msaa-shader-resolve-%@-%@", c[0], fs].UTF8String, !bad, @"%d of %d pixels wrong, the middle one %08x (want ff00ffff)", bad, (int)(W * H), px[W * H / 2 + W / 2]);
		}

		if (want(only, @"pixel-coords")) {
			id<MTLLibrary> keep = lib;
			NSError *le = nil;
			lib = [dev newLibraryWithSource:kPcSource options:nil error:&le];
			id<MTLComputePipelineState> k = lib ? [dev newComputePipelineStateWithFunction:[lib newFunctionWithName:@"pc_kernel"] error:&le] : nil;
			if (!k) result("pixel-coords", NO, @"%@", le);
			static const NSUInteger sizes[][2] = {{5, 6}, {7, 3}, {16, 16}, {48, 64}, {49, 63}, {100, 41}, {333, 1000}, {1920, 1080}};
			for (size_t n = 0; k && n < sizeof sizes / sizeof *sizes; n++) @autoreleasepool {
				const NSUInteger W = sizes[n][0], H = sizes[n][1];
				float *v = malloc(W * H * 4);
				uint32_t *vu = malloc(W * H * 4);
				for (NSUInteger i = 0; i < W * H; i++) v[i] = (float)(vu[i] = (uint32_t)i + 1);
				MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatR32Float width:W height:H mipmapped:NO];
				td.usage = MTLTextureUsageShaderRead;
				id<MTLTexture> t = [dev newTextureWithDescriptor:td];
				[t replaceRegion:MTLRegionMake2D(0, 0, W, H) mipmapLevel:0 withBytes:v bytesPerRow:W * 4];
				td.pixelFormat = MTLPixelFormatR32Uint;
				id<MTLTexture> u = [dev newTextureWithDescriptor:td];
				[u replaceRegion:MTLRegionMake2D(0, 0, W, H) mipmapLevel:0 withBytes:vu bytesPerRow:W * 4];
				td.pixelFormat = MTLPixelFormatR32Float;
				td.textureType = MTLTextureType2DArray;
				td.arrayLength = 2;
				id<MTLTexture> a = [dev newTextureWithDescriptor:td];
				[a replaceRegion:MTLRegionMake2D(0, 0, W, H) mipmapLevel:0 slice:1 withBytes:v bytesPerRow:W * 4 bytesPerImage:W * H * 4];
				free(v);
				free(vu);
				td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:W height:H mipmapped:NO];
				td.usage = MTLTextureUsageRenderTarget;
				td.storageMode = MTLStorageModeShared;
				id<MTLTexture> out = [dev newTextureWithDescriptor:td];
				id<MTLBuffer> bad = [dev newBufferWithLength:40 options:MTLResourceStorageModeShared];
				id<MTLCommandBuffer> cb = [queue commandBuffer];
				id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
				[e setComputePipelineState:k];
				[e setTexture:t atIndex:0];
				[e setTexture:a atIndex:1];
				[e setTexture:u atIndex:2];
				[e setBuffer:bad offset:0 atIndex:0];
				[e dispatchThreads:MTLSizeMake(W, H, 1) threadsPerThreadgroup:MTLSizeMake(8, 8, 1)];
				[e endEncoding];
				MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
				rp.colorAttachments[0].texture = out;
				rp.colorAttachments[0].loadAction = MTLLoadActionClear;
				rp.colorAttachments[0].storeAction = MTLStoreActionStore;
				id<MTLRenderCommandEncoder> r = [cb renderCommandEncoderWithDescriptor:rp];
				[r setRenderPipelineState:pipeline(@"pc_vs", @"pc_fs", MTLPixelFormatRGBA8Unorm, nil, 1, MTLPixelFormatInvalid)];
				[r setFragmentTexture:t atIndex:0];
				[r drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
				[r endEncoding];
				[cb commit];
				[cb waitUntilCompleted];
				uint32_t *px = malloc(W * H * 4), drawn = 0, sum = 0;
				[out getBytes:px bytesPerRow:W * 4 fromRegion:MTLRegionMake2D(0, 0, W, H) mipmapLevel:0];
				for (NSUInteger i = 0; i < W * H; i++) drawn += px[i] != 0xff00ff00;
				free(px);
				const uint32_t *b = bad.contents;
				for (int i = 0; i < 10; i++) sum += b[i];
				result([NSString stringWithFormat:@"pixel-coords-%lux%lu", (unsigned long)W, (unsigned long)H].UTF8String, !sum && !drawn && cb.status == MTLCommandBufferStatusCompleted,
				       @"wrong texels: whole numbers %u, middles %u, ends %u, with an offset %u, array %u, integers %u, left of the texel %u, drawn %u; gather %u %u %u", b[0], b[1], b[2], b[3], b[6],
				       b[7], b[9], drawn, b[4], b[5], b[8]);
			}
			lib = keep;
		}
		if (want(only, @"empty-dispatch")) emptyDispatchCases();
		if (want(only, @"argbuf")) argbufCases();
		if (want(only, @"argument-arrays")) { // every element of an array has an index of its own, whatever the array is made of
			NSError *le = nil;
			id<MTLLibrary> l = [dev newLibraryWithSource:kArgArrays options:nil error:&le];
			id<MTLFunction> fn = [l newFunctionWithName:@"args"];
			id<MTLComputePipelineState> k = fn ? [dev newComputePipelineStateWithFunction:fn error:&le] : nil;
			id<MTLArgumentEncoder> en = k ? [fn newArgumentEncoderWithBufferIndex:0] : nil;
			id<MTLBuffer> out = [dev newBufferWithLength:64 options:MTLResourceStorageModeShared], vals = [dev newBufferWithLength:64 options:MTLResourceStorageModeShared];
			NSString *why = le.description ?: @"no encoder";
			BOOL good = NO;
			if (en) {
				id<MTLBuffer> ab = [dev newBufferWithLength:en.encodedLength options:MTLResourceStorageModeShared];
				[en setArgumentBuffer:ab offset:0];
				why = @"";
				for (int i = 0; i < 12; i++) {
					((float *)vals.contents)[i] = i + 1;
					if (i < 5 || i == 8 || i == 10) {
						[en setBuffer:vals offset:i * 4 atIndex:i];
						continue;
					}
					float *p = [en constantDataAtIndex:i];
					if (p) *p = i + 1;
					else why = [why stringByAppendingFormat:@" no constant %d", i];
				}
				BOOL all = YES; // an address that isn't there would end the program's channel on a real card
				for (NSUInteger i = 0; i < 5; i++) if (!((uint64_t *)ab.contents)[i]) all = NO, why = [why stringByAppendingFormat:@" no pointer %lu", (unsigned long)i];
				if (all) {
					id<MTLCommandBuffer> cb = [queue commandBuffer];
					id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
					[e setComputePipelineState:k];
					[e setBuffer:ab offset:0 atIndex:0];
					[e setBuffer:out offset:0 atIndex:1];
					[e useResource:vals usage:MTLResourceUsageRead];
					[e dispatchThreads:MTLSizeMake(1, 1, 1) threadsPerThreadgroup:MTLSizeMake(1, 1, 1)];
					[e endEncoding];
					[cb commit];
					[cb waitUntilCompleted];
					good = cb.status == MTLCommandBufferStatusCompleted;
					for (int i = 0; i < 12; i++) {
						why = [why stringByAppendingFormat:@" %g", ((float *)out.contents)[i]];
						good &= ((float *)out.contents)[i] == i + 1;
					}
				}
			}
			result("argument-arrays", good, @"%@", why);
			fn = [l newFunctionWithName:@"args2"]; // textures and samplers, as arguments and in the buffer, and arrays of arrays
			k = fn ? [dev newComputePipelineStateWithFunction:fn error:&le] : nil;
			en = k ? [fn newArgumentEncoderWithBufferIndex:0] : nil;
			why = le.description ?: @"no encoder", good = NO;
			if (en) {
				id<MTLBuffer> ab = [dev newBufferWithLength:en.encodedLength options:MTLResourceStorageModeShared];
				[en setArgumentBuffer:ab offset:0];
				id<MTLTexture> t[2];
				id<MTLSamplerState> s[2];
				for (int i = 0; i < 2; i++) {
					MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatR32Float width:2 height:1 mipmapped:NO];
					float px[2] = {2 * i + 1, 2 * i + 2};
					t[i] = [dev newTextureWithDescriptor:td];
					[t[i] replaceRegion:MTLRegionMake2D(0, 0, 2, 1) mipmapLevel:0 withBytes:px bytesPerRow:8];
					MTLSamplerDescriptor *sd = [MTLSamplerDescriptor new];
					sd.supportArgumentBuffers = YES;
					sd.sAddressMode = i ? MTLSamplerAddressModeRepeat : MTLSamplerAddressModeClampToEdge;
					s[i] = [dev newSamplerStateWithDescriptor:sd];
					[en setTexture:t[i] atIndex:i];
					[en setSamplerState:s[i] atIndex:2 + i];
				}
				for (int i = 0; i < 4; i++) [en setBuffer:vals offset:i * 4 atIndex:4 + i];
				why = @"";
				BOOL all = YES;
				for (int i = 0; i < 4; i++) if (!((uint64_t *)ab.contents)[4 + i]) all = NO, why = [why stringByAppendingFormat:@" no pointer %d", 4 + i];
				if (all) {
					id<MTLCommandBuffer> cb = [queue commandBuffer];
					id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
					[e setComputePipelineState:k];
					[e setBuffer:ab offset:0 atIndex:0];
					[e setBuffer:out offset:0 atIndex:1];
					[e setTextures:t withRange:NSMakeRange(1, 2)];
					[e setSamplerStates:s withRange:NSMakeRange(1, 2)];
					[e useResource:vals usage:MTLResourceUsageRead];
					for (int i = 0; i < 2; i++) [e useResource:t[i] usage:MTLResourceUsageRead];
					[e dispatchThreads:MTLSizeMake(1, 1, 1) threadsPerThreadgroup:MTLSizeMake(1, 1, 1)];
					[e endEncoding];
					[cb commit];
					[cb waitUntilCompleted];
					good = cb.status == MTLCommandBufferStatusCompleted;
					static const float want[12] = {2, 1, 4, 3, 2, 1, 4, 3, 1, 2, 3, 4};
					for (int i = 0; i < 12; i++) {
						why = [why stringByAppendingFormat:@" %g", ((float *)out.contents)[i]];
						good &= ((float *)out.contents)[i] == want[i];
					}
				}
			}
			result("argument-arrays-textures", good, @"%@", why);
			fn = [l newFunctionWithName:@"args"]; // entries nobody set: zeros, and the program goes on drawing (NVIDIA cards end its channel for a read of address 0)
			k = [dev.name containsString:@"NVK"] || [dev.name containsString:@"NVIDIA"] ? [dev newComputePipelineStateWithFunction:fn error:&le] : nil; // elsewhere it's the driver's affair; on the processor's it ends the program
			if (k) {
				id<MTLBuffer> ab = [dev newBufferWithLength:256 options:MTLResourceStorageModeShared];
				MTLCommandBufferStatus st[2];
				memset(out.contents, 0xff, 64);
				for (int i = 0; i < 2; i++) {
					id<MTLCommandBuffer> cb = [queue commandBuffer];
					id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
					[e setComputePipelineState:k];
					[e setBuffer:ab offset:0 atIndex:0];
					[e setBuffer:out offset:0 atIndex:1];
					[e dispatchThreads:MTLSizeMake(1, 1, 1) threadsPerThreadgroup:MTLSizeMake(1, 1, 1)];
					[e endEncoding];
					[cb commit];
					[cb waitUntilCompleted];
					st[i] = cb.status;
				}
				good = st[0] == MTLCommandBufferStatusCompleted && st[1] == MTLCommandBufferStatusCompleted;
				for (int i = 0; i < 12; i++) good &= ((float *)out.contents)[i] == 0;
				result("argument-arrays-unset", good, @"status %lu, then %lu, first %g", (unsigned long)st[0], (unsigned long)st[1], ((float *)out.contents)[0]);
			}
		}
		if (want(only, @"uniform-promise")) {
			NSError *le = nil;
			id<MTLLibrary> l = [dev newLibraryWithSource:kUniSource options:nil error:&le];
			id<MTLComputePipelineState> k = l ? [dev newComputePipelineStateWithFunction:[l newFunctionWithName:@"uni"] error:&le] : nil;
			id<MTLBuffer> out = [dev newBufferWithLength:64 * 4 options:MTLResourceStorageModeShared];
			uint32_t o[2] = {7, 3}, wrong = 0;
			if (k) {
				id<MTLCommandBuffer> cb = [queue commandBuffer];
				id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
				[e setComputePipelineState:k];
				[e setBuffer:out offset:0 atIndex:0];
				[e setBytes:o length:sizeof o atIndex:1];
				[e dispatchThreads:MTLSizeMake(64, 1, 1) threadsPerThreadgroup:MTLSizeMake(32, 1, 1)];
				[e endEncoding];
				[cb commit];
				[cb waitUntilCompleted];
				for (uint32_t i = 0; i < 64; i++) wrong += ((uint32_t *)out.contents)[i] != 7030 + i;
			}
			result("uniform-promise", k && !wrong, @"%u of 64 wrong%@", wrong, k ? @"" : [@", no pipeline: " stringByAppendingString:le.description]);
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
