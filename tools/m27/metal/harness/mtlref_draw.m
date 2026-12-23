// SPDX-License-Identifier: MIT
// mtlref_draw.m: render state and draws.
#import "mtlref.h"
#include <objc/message.h>

static NSString *const kSrc = @
"struct In { packed_float4 pos, col; };\n"
"struct V { float4 pos [[position]]; float4 col; float size [[point_size]]; };\n"
"struct VF { float4 pos [[position]]; float4 col [[flat]]; float4 np [[center_no_perspective]]; float4 ce [[centroid_perspective]]; float4 sa [[sample_perspective]]; };\n"
"vertex V vs(uint i [[vertex_id]], const device In *v [[buffer(0)]]) { V o; o.pos = v[i].pos; o.col = v[i].col; o.size = 5; return o; }\n"
"vertex VF vsf(uint i [[vertex_id]], const device In *v [[buffer(0)]]) { VF o; o.pos = v[i].pos; o.col = o.np = o.ce = o.sa = v[i].col; return o; }\n"
"struct V2 { float4 pos [[position]]; float4 col; };\n"
"vertex V2 vsi(uint i [[vertex_id]], uint n [[instance_id]], uint bv [[base_vertex]], uint bn [[base_instance]], const device In *v [[buffer(0)]]) {\n"
"  V2 o; o.pos = v[i % 3].pos * float4(.25, .25, 1, 1) + float4(float(n % 4) * .5 - .75, float(n / 4) * .5 - .75, 0, 0); o.col = float4(i, n, bv, bn) / 255; return o; }\n"
"struct AV { float4 pos [[attribute(0)]]; float4 a [[attribute(1)]]; float4 b [[attribute(2)]]; };\n"
"vertex V2 vsa(AV in [[stage_in]]) { V2 o; o.pos = in.pos; o.col = float4(in.a.xy, in.b.xy); return o; }\n"
"struct VL { float4 pos [[position]]; float4 col; uint layer [[render_target_array_index]]; };\n"
"vertex VL vsl(uint i [[vertex_id]], uint n [[instance_id]], const device In *v [[buffer(0)]]) { VL o; o.pos = v[i].pos; o.col = v[i].col * float(n + 1) / 3; o.layer = n; return o; }\n"
"struct VP { float4 pos [[position]]; float4 col; uint vp [[viewport_array_index]]; };\n"
"vertex VP vsv(uint i [[vertex_id]], uint n [[instance_id]], const device In *v [[buffer(0)]]) { VP o; o.pos = v[i].pos; o.col = v[i].col * float(n + 1) / 3; o.vp = n; return o; }\n"
"struct VC { float4 pos [[position]]; float4 col; float cd [[clip_distance]][2]; };\n"
"vertex VC vsc(uint i [[vertex_id]], const device In *v [[buffer(0)]]) { VC o; o.pos = v[i].pos; o.col = v[i].col; o.cd[0] = v[i].pos.x + .3; o.cd[1] = .4 - v[i].pos.y; return o; }\n"
"struct VSh { float4 pos [[position, shared]]; float4 col [[shared]]; };\n"
"vertex VSh vssh(uint i [[vertex_id]], const device In *v [[buffer(0)]]) { VSh o; o.pos = v[i].pos; o.col = v[i].col; return o; }\n"
"fragment float4 fs(V2 in [[stage_in]]) { return in.col; }\n"
"struct VB { float4 pos [[position]]; bool odd [[flat]]; bool2 b2 [[flat]]; };\n"
"vertex VB vsbool(uint i [[vertex_id]], const device float4 *p [[buffer(0)]]) { VB o; o.pos = p[i]; o.odd = (i / 3) & 1; o.b2 = bool2(i > 5, i < 3); return o; }\n"
"fragment float4 fsbool(VB in [[stage_in]]) { return float4(in.odd ? 1 : .25, in.b2.x ? 1 : .25, in.b2.y ? 1 : .25, 1); }\n"
"fragment float4 fsbary(V2 in [[stage_in]], float3 b [[barycentric_coord]]) { return float4(b, 1); }\n"
"fragment float4 fsbarynp(V2 in [[stage_in]], float2 b [[barycentric_coord, center_no_perspective]]) { return float4(b, 0, 1); }\n"
"fragment float4 fslane(V2 in [[stage_in]], uint l [[thread_index_in_simdgroup]], uint n [[threads_per_simdgroup]]) { return float4(l < n, n >= 4, 0, 1); }\n"
"fragment float4 fsinfo(V2 in [[stage_in]], bool ff [[front_facing]], uint pid [[primitive_id]]) { return float4(in.pos.xy / 32, ff ? 1 : .25, float(pid + 1) / 16); }\n"
"fragment float4 fspos(V2 in [[stage_in]]) { return in.pos; }\n"
"fragment float4 fspt(V2 in [[stage_in]], float2 pc [[point_coord]]) { return float4(pc, 1, 1); }\n"
"struct F2 { float4 c0 [[color(0)]]; float4 c1 [[color(1)]]; float4 c3 [[color(3)]]; };\n"
"fragment F2 fsmrt(V2 in [[stage_in]]) { F2 o; o.c0 = in.col; o.c1 = in.col.wzyx; o.c3 = 1 - in.col; return o; }\n"
"struct FD { float4 a [[color(0), index(0)]]; float4 b [[color(0), index(1)]]; };\n"
"fragment FD fsdual(V2 in [[stage_in]]) { FD o; o.a = in.col; o.b = in.col.zxyw * .75; return o; }\n"
"struct FDp { float4 c [[color(0)]]; float d [[depth(any)]]; uint s [[stencil]]; };\n"
"struct FDo { float4 c [[color(0)]]; float d [[depth(any)]]; };\n"
"fragment FDo fsdepth(V2 in [[stage_in]]) { FDo o; o.c = in.col; o.d = in.pos.x / 16; return o; }\n"
"fragment FDp fsstencil(V2 in [[stage_in]]) { FDp o; o.c = in.col; o.d = .5; o.s = uint(in.pos.x); return o; }\n"
"struct FM { float4 c [[color(0)]]; uint m [[sample_mask]]; };\n"
"fragment FM fsmask(V2 in [[stage_in]]) { FM o; o.c = in.col; o.m = uint(in.pos.x) & 15; return o; }\n"
"fragment float4 fsflat(VF in [[stage_in]]) { return float4(in.col.x, in.np.y, in.ce.z, 1); }\n"
"fragment float4 fssample(VF in [[stage_in]], uint s [[sample_id]]) { return float4(in.sa.xy, float(s) / 4, 1); }\n"
"fragment float4 fssmask(V2 in [[stage_in]], uint m [[sample_mask]]) { return float4(float(m) / 16, 0, 0, 1); }\n"
"fragment float4 fsread(V2 in [[stage_in]], float4 d [[color(0)]]) { return float4(1 - d.rgb, .5) * in.col.x + d * .25; }\n"
"fragment float4 fsder(V2 in [[stage_in]]) { float2 p = in.pos.xy; float v = p.x * p.x + 3 * p.y; return float4(dfdx(v) / 64, dfdy(v) / 4, fwidth(v) / 64, 1); }\n"
"fragment float4 fsdisc(V2 in [[stage_in]]) { if ((uint(in.pos.x) + uint(in.pos.y)) % 3 == 0) discard_fragment(); return in.col; }\n"
"fragment float4 fsimplicit(V2 in [[stage_in]], texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]], constant float4 &k [[buffer(0)]]) {\n"
"  float2 uv = in.pos.xy / 16 * k.x; return k.y == 0 ? t.sample(s, uv) : k.y == 1 ? t.sample(s, uv, bias(k.z)) : k.y == 2 ? t.sample(s, uv, min_lod_clamp(k.z)) :\n"
"  k.y == 3 ? float4(t.calculate_clamped_lod(s, uv), t.calculate_unclamped_lod(s, uv), 0, 0) : t.sample(s, uv, bias(k.z), min_lod_clamp(1.5), int2(1, 1)); }\n"
"fragment float4 fsms(V2 in [[stage_in]], texture2d_ms<float> t [[texture(0)]]) { uint2 p = uint2(in.pos.xy); return float4(t.read(p, 0).r, t.read(p, 1).g, t.read(p, 3).b, float(t.get_num_samples()) / 8); }\n"
"fragment float4 fsspos(V2 in [[stage_in]]) { uint i = uint(in.pos.x) % 4; return float4(get_sample_position(i), float(get_num_samples()) / 8, 1); }\n"
"struct ArgIn { texture2d<float> t [[id(0)]]; sampler s [[id(1)]]; constant float4 *k [[id(2)]]; float4 v [[id(3)]]; array<texture2d<float>, 2> ts [[id(8)]]; };\n"
"fragment float4 fsarg(V2 in [[stage_in]], constant ArgIn &a [[buffer(3)]]) { return a.t.sample(a.s, in.pos.xy / 16) * a.k[1] + a.v + a.ts[1].read(uint2(1, 1)) * .1; }\n"
"kernel void karg(constant ArgIn &a [[buffer(0)]], device float4 *o [[buffer(1)]]) { o[0] = a.t.read(uint2(3, 3)); o[1] = a.k[1]; o[2] = a.v; o[3] = a.ts[0].read(uint2(2, 1)); o[4] = a.ts[1].sample(a.s, float2(.3)); }\n"
"struct Bindless { texture2d<float> t; sampler s; device float4 *p; uint n; };\n"
"kernel void kbind(const device Bindless *a [[buffer(0)]], device float4 *o [[buffer(1)]], uint i [[thread_position_in_grid]]) { o[i] = a[i % 3].t.sample(a[i % 3].s, float2(.4, .7)) + a[i % 3].p[a[i % 3].n]; }\n";

static float tri[8 * 64];
static id<MTLBuffer> verts(const float (*p)[4], const float (*c)[4], int n)
{
	for (int i = 0; i < n; i++) { memcpy(tri + i * 8, p[i], 16); memcpy(tri + i * 8 + 4, c[i], 16); }
	return buf(tri, n * 32);
}
static const float kFull[3][4] = {{-1, -1, .5f, 1}, {3, -1, .5f, 1}, {-1, 3, .5f, 1}};
static const float kTri[3][4] = {{-.83f, -.71f, .2f, 1}, {.77f, -.55f, .6f, 1}, {-.13f, .91f, .9f, 1}};
static const float kCol[3][4] = {{.9f, .2f, .1f, .7f}, {.1f, .8f, .4f, .5f}, {.3f, .1f, 1, .9f}};
static const float kOne[3][4] = {{.8f, .4f, .2f, .6f}, {.8f, .4f, .2f, .6f}, {.8f, .4f, .2f, .6f}};

struct pass {
	MTLPixelFormat color, depth;
	int samples, w, h, layers;
	MTLClearColor clear;
	double clearDepth;
	uint32_t clearStencil;
	NSString *vs, *fs;
	void (^pipe)(MTLRenderPipelineDescriptor *);
	void (^rp)(MTLRenderPassDescriptor *);
	void (^ds)(MTLDepthStencilDescriptor *);
	void (^draw)(id<MTLRenderCommandEncoder>);
	id<MTLTexture> outColor, outDepth;
};
static struct pass P(NSString *vs, NSString *fs, void (^draw)(id<MTLRenderCommandEncoder>))
{
	struct pass p = {MTLPixelFormatRGBA8Unorm, 0, 1, 16, 16, 1, MTLClearColorMake(.1, .3, .5, .25), 1, 0, vs, fs};
	p.draw = draw;
	return p;
}

static BOOL go(struct pass *p)
{
	MTLRenderPipelineDescriptor *pd = [MTLRenderPipelineDescriptor new];
	id<MTLLibrary> l = lib(kSrc);
	if (!l) return NO;
	pd.vertexFunction = [l newFunctionWithName:p->vs];
	pd.fragmentFunction = p->fs ? [l newFunctionWithName:p->fs] : nil;
	pd.colorAttachments[0].pixelFormat = p->color;
	pd.depthAttachmentPixelFormat = p->depth;
	if (p->depth == MTLPixelFormatDepth32Float_Stencil8) pd.stencilAttachmentPixelFormat = p->depth;
	pd.rasterSampleCount = p->samples;
	if (p->layers > 1) pd.inputPrimitiveTopology = MTLPrimitiveTopologyClassTriangle;
	if (p->pipe) p->pipe(pd);
	NSError *e = nil;
	id<MTLRenderPipelineState> ps = [dev newRenderPipelineStateWithDescriptor:pd error:&e];
	if (!ps) { note(e.localizedDescription); return NO; }
	BOOL ms = p->samples > 1;
	MTLTextureType tt = p->layers > 1 ? MTLTextureType2DArray : MTLTextureType2D;
	MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor new];
	if (p->color) {
		p->outColor = tex(tt, p->color, p->w, p->h, 1, p->layers, 1, 1, MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead);
		if (!p->outColor) return NO;
		rp.colorAttachments[0].texture = ms ? tex(MTLTextureType2DMultisample, p->color, p->w, p->h, 1, 1, 1, p->samples, MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead) : p->outColor;
		if (ms) rp.colorAttachments[0].resolveTexture = p->outColor;
		rp.colorAttachments[0].storeAction = ms ? MTLStoreActionStoreAndMultisampleResolve : MTLStoreActionStore;
		rp.colorAttachments[0].loadAction = MTLLoadActionClear;
		rp.colorAttachments[0].clearColor = p->clear;
	}
	if (p->depth) {
		p->outDepth = tex(ms ? MTLTextureType2DMultisample : tt, p->depth, p->w, p->h, 1, p->layers, 1, p->samples, MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead);
		rp.depthAttachment.texture = p->outDepth;
		rp.depthAttachment.loadAction = MTLLoadActionClear;
		rp.depthAttachment.storeAction = MTLStoreActionStore;
		rp.depthAttachment.clearDepth = p->clearDepth;
		if (p->depth == MTLPixelFormatDepth32Float_Stencil8) {
			rp.stencilAttachment.texture = p->outDepth;
			rp.stencilAttachment.loadAction = MTLLoadActionClear;
			rp.stencilAttachment.storeAction = MTLStoreActionStore;
			rp.stencilAttachment.clearStencil = p->clearStencil;
		}
	}
	if (p->layers > 1) rp.renderTargetArrayLength = p->layers;
	if (p->rp) p->rp(rp);
	id<MTLCommandBuffer> cb = [queue commandBuffer];
	id<MTLRenderCommandEncoder> en = [cb renderCommandEncoderWithDescriptor:rp];
	[en setRenderPipelineState:ps];
	if (p->ds) {
		MTLDepthStencilDescriptor *dd = [MTLDepthStencilDescriptor new];
		p->ds(dd);
		[en setDepthStencilState:[dev newDepthStencilStateWithDescriptor:dd]];
	}
	p->draw(en);
	[en endEncoding];
	return finish(cb);
}
static void outc(struct pass *p, const char *part, const char *type) { emitTex(part, type, p->outColor, 0, 0, p->color == MTLPixelFormatRGBA32Float ? 16 : p->color == MTLPixelFormatRGBA16Float ? 8 : 4); }

#define DRAW(vb, n) ^(id<MTLRenderCommandEncoder> e) { [e setVertexBuffer:vb offset:0 atIndex:0]; [e drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:n]; }

static void blending(void)
{
	id<MTLBuffer> full = verts(kFull, kOne, 3);
	for (int f = 0; f < 19; f++)
		for (int dst = 0; dst < 2; dst++)
			for (int hdr = 0; hdr < 2; hdr++) {
				if (!begin("blend.%s%d.%s", dst ? "dst" : "src", f, hdr ? "f16" : "u8")) continue;
				struct pass p = P(@"vsi", f >= 15 ? @"fsdual" : @"fs", ^(id<MTLRenderCommandEncoder> e) {
					[e setVertexBuffer:full offset:0 atIndex:0];
					[e setBlendColorRed:.3 green:.6 blue:.9 alpha:.45];
					[e drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
				});
				p.vs = @"vs";
				if (hdr) p.color = MTLPixelFormatRGBA16Float;
				p.pipe = ^(MTLRenderPipelineDescriptor *d) {
					MTLRenderPipelineColorAttachmentDescriptor *c = d.colorAttachments[0];
					c.blendingEnabled = YES;
					c.sourceRGBBlendFactor = c.sourceAlphaBlendFactor = dst ? MTLBlendFactorOne : f;
					c.destinationRGBBlendFactor = c.destinationAlphaBlendFactor = dst ? f : MTLBlendFactorOne;
				};
				if (go(&p)) outc(&p, "", hdr ? "f16:0.002" : "u8:2");
			}
	for (int op = 0; op < 5; op++)
		for (int hdr = 0; hdr < 2; hdr++) {
			if (!begin("blend.op%d.%s", op, hdr ? "f16" : "u8")) continue;
			struct pass p = P(@"vs", @"fs", DRAW(full, 3));
			if (hdr) p.color = MTLPixelFormatRGBA16Float;
			p.pipe = ^(MTLRenderPipelineDescriptor *d) {
				MTLRenderPipelineColorAttachmentDescriptor *c = d.colorAttachments[0];
				c.blendingEnabled = YES;
				c.rgbBlendOperation = op;
				c.alphaBlendOperation = (op + 1) % 5;
				c.sourceRGBBlendFactor = MTLBlendFactorSourceAlpha;
				c.destinationRGBBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
				c.sourceAlphaBlendFactor = MTLBlendFactorDestinationAlpha;
				c.destinationAlphaBlendFactor = MTLBlendFactorOne;
			};
			if (go(&p)) outc(&p, "", hdr ? "f16:0.002" : "u8:1");
		}
	for (int m = 0; m < 16; m++) {
		if (!begin("blend.mask%d", m)) continue;
		struct pass p = P(@"vs", @"fs", DRAW(full, 3));
		p.pipe = ^(MTLRenderPipelineDescriptor *d) { d.colorAttachments[0].writeMask = m; };
		if (go(&p)) outc(&p, "", "u8:1");
	}
	if (begin("mrt")) {
		id<MTLTexture> a = tex(MTLTextureType2D, MTLPixelFormatRGBA16Float, 16, 16, 1, 1, 1, 1, 5), b = tex(MTLTextureType2D, MTLPixelFormatBGRA8Unorm_sRGB, 16, 16, 1, 1, 1, 1, 5);
		struct pass p = P(@"vs", @"fsmrt", DRAW(verts(kTri, kCol, 3), 3));
		p.pipe = ^(MTLRenderPipelineDescriptor *d) {
			d.colorAttachments[1].pixelFormat = MTLPixelFormatRGBA16Float;
			d.colorAttachments[1].writeMask = MTLColorWriteMaskRed | MTLColorWriteMaskAlpha;
			d.colorAttachments[3].pixelFormat = MTLPixelFormatBGRA8Unorm_sRGB;
			d.colorAttachments[3].blendingEnabled = YES;
			d.colorAttachments[3].destinationRGBBlendFactor = MTLBlendFactorOne;
		};
		p.rp = ^(MTLRenderPassDescriptor *r) {
			r.colorAttachments[1].texture = a; r.colorAttachments[1].loadAction = MTLLoadActionClear; r.colorAttachments[1].storeAction = MTLStoreActionStore; r.colorAttachments[1].clearColor = MTLClearColorMake(2, 3, 4, 5);
			r.colorAttachments[3].texture = b; r.colorAttachments[3].loadAction = MTLLoadActionClear; r.colorAttachments[3].storeAction = MTLStoreActionStore; r.colorAttachments[3].clearColor = MTLClearColorMake(.1, .2, .3, .4);
		};
		if (go(&p)) { outc(&p, "0", "u8:1"); emitTex("1", "f16:0.004", a, 0, 0, 8); emitTex("3", "u8:2", b, 0, 0, 4); }
	}
	if (begin("fbfetch")) {
		struct pass p = P(@"vs", @"fsread", DRAW(verts(kTri, kCol, 3), 3));
		if (go(&p)) outc(&p, "", "u8:1");
	}
}

static void depthStencil(void)
{
	static const float dcol[3][4] = {{1, 1, 1, 1}, {1, 1, 1, 1}, {1, 1, 1, 1}};
	id<MTLBuffer> t = verts(kTri, dcol, 3);
	for (int c = 0; c < 8; c++)
		for (int w = 0; w < 2; w++)
			for (int d16 = 0; d16 < 2; d16++) {
				if (!begin("depth.cmp%d.write%d.%s", c, w, d16 ? "d16" : "d32")) continue;
				struct pass p = P(@"vs", @"fs", DRAW(t, 3));
				p.depth = d16 ? MTLPixelFormatDepth16Unorm : MTLPixelFormatDepth32Float;
				p.clearDepth = .5;
				p.ds = ^(MTLDepthStencilDescriptor *d) { d.depthCompareFunction = c; d.depthWriteEnabled = w; };
				if (go(&p)) { outc(&p, "color", "u8:1"); emitTex("depth", d16 ? "u16:7" : "f32:1e-4", p.outDepth, 0, 0, d16 ? 2 : 4); }
			}
	for (int k = 0; k < 9; k++) {
		static const char *n[] = {"bias1", "slope", "biasclamp", "clip", "clamp", "fragdepth", "beyond", "bias16", "bias0to1"};
		if (!begin("depth.%s", n[k])) continue;
		static const float far1[3][4] = {{-.83f, -.71f, -.4f, 1}, {.77f, -.55f, .6f, 1}, {-.13f, .91f, 1.8f, 1}};
		id<MTLBuffer> vb = k == 3 || k == 4 || k == 6 ? verts(far1, dcol, 3) : t;
		struct pass p = P(@"vs", k == 5 ? @"fsdepth" : @"fs", ^(id<MTLRenderCommandEncoder> e) {
			[e setVertexBuffer:vb offset:0 atIndex:0];
			if (k == 0) [e setDepthBias:1000 slopeScale:0 clamp:0];
			if (k == 1) [e setDepthBias:0 slopeScale:2 clamp:0];
			if (k == 2) [e setDepthBias:1e6 slopeScale:0 clamp:.01];
			if (k == 7) [e setDepthBias:10 slopeScale:1 clamp:0];
			if (k == 4) [e setDepthClipMode:MTLDepthClipModeClamp];
			if (k == 6) [e setDepthClipMode:MTLDepthClipModeClamp], [e setViewport:(MTLViewport){0, 0, 16, 16, .25, .75}];
			if (k == 8) [e setViewport:(MTLViewport){0, 0, 16, 16, 1, 0}];
			[e drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
		});
		p.depth = k == 7 ? MTLPixelFormatDepth16Unorm : MTLPixelFormatDepth32Float;
		p.ds = ^(MTLDepthStencilDescriptor *d) { d.depthCompareFunction = MTLCompareFunctionAlways; d.depthWriteEnabled = YES; };
		if (go(&p)) { outc(&p, "color", "u8:1"); emitTex("depth", k == 7 ? "u16:7" : "f32:5e-4", p.outDepth, 0, 0, k == 7 ? 2 : 4); }
	}
	for (int c = 0; c < 8; c++)
		for (int op = 0; op < 8; op++) {
			if (!begin("stencil.cmp%d.op%d", c, op)) continue;
			static const float two[6][4] = {{-1, -1, .2f, 1}, {1, -1, .2f, 1}, {-1, 1, .8f, 1}, {1, -1, .2f, 1}, {1, 1, .8f, 1}, {-1, 1, .8f, 1}};
			static const float w6[6][4] = {{1, 1, 1, 1}, {1, 1, 1, 1}, {1, 1, 1, 1}, {1, 1, 1, 1}, {1, 1, 1, 1}, {1, 1, 1, 1}};
			id<MTLBuffer> vb = verts(two, w6, 6);
			struct pass p = P(@"vs", @"fs", ^(id<MTLRenderCommandEncoder> e) {
				[e setVertexBuffer:vb offset:0 atIndex:0];
				[e setStencilFrontReferenceValue:0x35 backReferenceValue:0xff];
				[e drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
				[e setStencilReferenceValue:0x74];
				[e setCullMode:MTLCullModeNone];
				[e drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:6];
			});
			p.depth = MTLPixelFormatDepth32Float_Stencil8;
			p.clearDepth = .5;
			p.clearStencil = 0x35;
			p.ds = ^(MTLDepthStencilDescriptor *d) {
				d.depthCompareFunction = MTLCompareFunctionLess;
				d.depthWriteEnabled = NO;
				MTLStencilDescriptor *f = [MTLStencilDescriptor new], *b = [MTLStencilDescriptor new];
				f.stencilCompareFunction = c;
				f.stencilFailureOperation = op;
				f.depthFailureOperation = (op + 3) % 8;
				f.depthStencilPassOperation = (op + 5) % 8;
				f.readMask = 0x7e;
				f.writeMask = 0xdf;
				b.stencilCompareFunction = (c + 1) % 8;
				b.depthStencilPassOperation = op;
				b.writeMask = 0x0f;
				d.frontFaceStencil = f;
				d.backFaceStencil = b;
			};
			if (go(&p)) { outc(&p, "color", "u8:1"); emitTex("stencil", "u8", p.outDepth, 0, 0, 1); }
		}
	if (begin("stencil.export")) {
		struct pass p = P(@"vs", @"fsstencil", DRAW(verts(kFull, kOne, 3), 3));
		p.depth = MTLPixelFormatDepth32Float_Stencil8;
		p.ds = ^(MTLDepthStencilDescriptor *d) {
			MTLStencilDescriptor *f = [MTLStencilDescriptor new];
			f.depthStencilPassOperation = MTLStencilOperationReplace;
			d.frontFaceStencil = d.backFaceStencil = f;
		};
		if (go(&p)) { outc(&p, "color", "u8:1"); emitTex("stencil", "u8", p.outDepth, 0, 0, 1); }
	}
}

static void raster(void)
{
	static float px[24][4], cl[24][4];
	for (int i = 0; i < 24; i++) {
		px[i][0] = -.9f + .076f * i;
		px[i][1] = i % 2 ? .8f - .031f * i : -.77f + .021f * i;
		px[i][2] = .5f;
		px[i][3] = i % 5 == 4 ? 1.6f : 1;
		for (int c = 0; c < 4; c++) cl[i][c] = (float)((i * 7 + c * 5) % 11) / 10;
	}
	id<MTLBuffer> vb = verts(px, cl, 24);
	for (int cull = 0; cull < 3; cull++)
		for (int wind = 0; wind < 2; wind++) {
			if (!begin("raster.cull%d.wind%d", cull, wind)) continue;
			struct pass p = P(@"vs", @"fsinfo", ^(id<MTLRenderCommandEncoder> e) {
				[e setVertexBuffer:vb offset:0 atIndex:0];
				[e setCullMode:cull];
				[e setFrontFacingWinding:wind];
				[e drawPrimitives:MTLPrimitiveTypeTriangleStrip vertexStart:0 vertexCount:24];
			});
			p.w = p.h = 32;
			if (go(&p)) outc(&p, "", "u8:1");
		}
	for (int k = 0; k < 4; k++) { // perspective (w differs), strips (vertex order), bool values between the stages, SIMD lanes
		static const char *N[] = {"bary", "bary.noperspective", "boolvarying", "lane"};
		if (!begin("raster.%s", N[k])) continue;
		struct pass p = P(k == 2 ? @"vsbool" : @"vs", @[ @"fsbary", @"fsbarynp", @"fsbool", @"fslane" ][k], ^(id<MTLRenderCommandEncoder> e) {
			[e setVertexBuffer:vb offset:0 atIndex:0];
			[e drawPrimitives:k == 2 ? MTLPrimitiveTypeTriangle : MTLPrimitiveTypeTriangleStrip vertexStart:0 vertexCount:24];
		});
		p.w = p.h = 32;
		if (go(&p)) outc(&p, "", "u8:2");
	}
	static const char *tn[] = {"point", "line", "linestrip", "tri", "strip"};
	for (int t = 0; t < 5; t++)
		for (int k = 0; k < 6; k++) {
			static const char *kn[] = {"plain", "u16restart", "u32restart", "wire", "start3", "ffff32"};
			if (!begin("raster.%s.%s", tn[t], kn[k])) continue;
			struct pass p = P(@"vs", t == 0 ? @"fspt" : @"fsinfo", ^(id<MTLRenderCommandEncoder> e) {
				[e setVertexBuffer:vb offset:0 atIndex:0];
				if (k == 3) [e setTriangleFillMode:MTLTriangleFillModeLines];
				uint16_t i16[] = {0, 1, 2, 3, 4, 0xffff, 8, 9, 10, 11, 0xffff, 14, 15, 0xffff, 17, 18, 19, 20};
				uint32_t i32[18];
				for (int i = 0; i < 18; i++) i32[i] = i16[i] == 0xffff ? (k == 5 ? 0xffff : 0xffffffffu) : i16[i];
				if (k == 1) [e drawIndexedPrimitives:t indexCount:18 indexType:MTLIndexTypeUInt16 indexBuffer:buf(i16, sizeof i16) indexBufferOffset:0];
				else if (k == 2) [e drawIndexedPrimitives:t indexCount:18 indexType:MTLIndexTypeUInt32 indexBuffer:buf(i32, sizeof i32) indexBufferOffset:0];
				else if (k == 5) [e drawIndexedPrimitives:t indexCount:5 indexType:MTLIndexTypeUInt32 indexBuffer:buf(i32, sizeof i32) indexBufferOffset:4];
				else [e drawPrimitives:t vertexStart:k == 4 ? 3 : 0 vertexCount:k == 4 ? 13 : 24];
			});
			p.w = p.h = 32;
			if (go(&p)) outc(&p, "", "u8:1");
		}
	id<MTLBuffer> full = verts(kFull, kOne, 3), tr = verts(kTri, kCol, 3);
	struct { const char *n; MTLViewport v; MTLScissorRect s; } VP[] = {
		{"frac", {1.5, 2.25, 11.3, 9.6, 0, 1}, {0, 0, 16, 16}}, {"beyond", {-5, -3, 30, 25, 0, 1}, {0, 0, 16, 16}}, {"negorigin", {-20, 3, 30, 8, 0, 1}, {0, 0, 16, 16}},
		{"scissor", {0, 0, 16, 16, 0, 1}, {3, 5, 7, 4}}, {"scissor0", {0, 0, 16, 16, 0, 1}, {0, 0, 0, 0}}, {"scissoredge", {0, 0, 16, 16, 0, 1}, {15, 15, 1, 1}},
		{"both", {4, 4, 8, 8, 0, 1}, {0, 0, 7, 16}}, {"flipped", {0, 16, 16, -16, 0, 1}, {0, 0, 16, 16}}, {"tiny", {7, 7, .5, .5, 0, 1}, {0, 0, 16, 16}}, {"empty", {0, 0, 0, 0, 0, 1}, {0, 0, 16, 16}}};
	for (unsigned k = 0; k < sizeof VP / sizeof *VP; k++) {
		if (!begin("raster.vp.%s", VP[k].n)) continue;
		MTLViewport v = VP[k].v; MTLScissorRect s = VP[k].s;
		struct pass p = P(@"vs", @"fs", ^(id<MTLRenderCommandEncoder> e) {
			[e setVertexBuffer:tr offset:0 atIndex:0];
			[e setViewport:v];
			[e setScissorRect:s];
			[e drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
		});
		if (go(&p)) outc(&p, "", "u8:1");
	}
	struct { const char *n; NSString *vs, *fs; int samples; MTLPixelFormat f; } S[] = {
		{"interp", @"vs", @"fs", 1}, {"position", @"vs", @"fspos", 1, MTLPixelFormatRGBA32Float}, {"derivs", @"vs", @"fsder", 1}, {"discard", @"vs", @"fsdisc", 1}, {"flat", @"vsf", @"fsflat", 1},
		{"clipdist", @"vsc", @"fs", 1}, {"shared", @"vssh", @"fs", 1}, {"msaa4", @"vs", @"fs", 4}, {"msaa2", @"vs", @"fs", 2}, {"msaa4.f16", @"vs", @"fs", 4, MTLPixelFormatRGBA16Float}, {"msaa4.srgb", @"vs", @"fs", 4, MTLPixelFormatRGBA8Unorm_sRGB},
		{"maskout", @"vs", @"fsmask", 4}, {"maskin", @"vs", @"fssmask", 4}, {"persample", @"vsf", @"fssample", 4}, {"samplepos", @"vs", @"fsspos", 4}, {"centroid", @"vsf", @"fsflat", 4}, {"msaa8", @"vs", @"fs", 8}};
	for (unsigned k = 0; k < sizeof S / sizeof *S; k++) {
		if (!begin("raster.%s", S[k].n)) continue;
		if (![dev supportsTextureSampleCount:S[k].samples]) { note(@"sample count"); continue; }
		static const float persp[3][4] = {{-.83f, -.71f, .2f, 1}, {1.54f, -1.1f, .6f, 2}, {-.065f, .455f, .3f, .5f}};
		id<MTLBuffer> t = verts(persp, kCol, 3);
		struct pass p = P(S[k].vs, S[k].fs, DRAW(t, 3));
		p.samples = S[k].samples;
		if (S[k].f) p.color = S[k].f;
		if (go(&p)) outc(&p, "", p.color == MTLPixelFormatRGBA32Float ? "f32:3e-4" : p.color == MTLPixelFormatRGBA16Float ? "f16:0.003" : p.color == MTLPixelFormatRGBA8Unorm_sRGB ? "u8:2" : "u8:1");
	}
	for (int k = 0; k < 4; k++) {
		static const char *n[] = {"alphatocoverage", "alphatoone", "msread", "samplemaskstate"};
		if (!begin("msaa.%s", n[k])) continue;
		struct pass p = P(@"vs", @"fs", DRAW(tr, 3));
		p.samples = 4;
		p.pipe = ^(MTLRenderPipelineDescriptor *d) { d.alphaToCoverageEnabled = k == 0; d.alphaToOneEnabled = k == 1; };
		__block id<MTLTexture> ms = nil;
		if (k == 2) p.rp = ^(MTLRenderPassDescriptor *r) { ms = r.colorAttachments[0].texture; };
		if (!go(&p)) continue;
		if (k == 2) {
			struct pass q = P(@"vs", @"fsms", ^(id<MTLRenderCommandEncoder> e) { [e setVertexBuffer:full offset:0 atIndex:0]; [e setFragmentTexture:ms atIndex:0]; [e drawPrimitives:3 vertexStart:0 vertexCount:3]; });
			if (go(&q)) outc(&q, "", "u8:1");
		} else outc(&p, "", "u8:1");
	}
	if (begin("layers")) {
		struct pass p = P(@"vsl", @"fs", ^(id<MTLRenderCommandEncoder> e) { [e setVertexBuffer:tr offset:0 atIndex:0]; [e drawPrimitives:3 vertexStart:0 vertexCount:3 instanceCount:3]; });
		p.layers = 3;
		if (go(&p)) for (int s = 0; s < 3; s++) { char b[8]; snprintf(b, 8, "s%d", s); emitTex(b, "u8:1", p.outColor, 0, s, 4); }
	}
	if (begin("viewports")) {
		struct pass p = P(@"vsv", @"fs", ^(id<MTLRenderCommandEncoder> e) {
			[e setVertexBuffer:tr offset:0 atIndex:0];
			MTLViewport v[3] = {{0, 0, 8, 8, 0, 1}, {8, 0, 8, 8, 0, 1}, {4, 8, 8, 8, 0, 1}};
			MTLScissorRect s[3] = {{0, 0, 16, 16}, {0, 0, 12, 16}, {0, 0, 16, 13}};
			[e setViewports:v count:3];
			[e setScissorRects:s count:3];
			[e drawPrimitives:3 vertexStart:0 vertexCount:3 instanceCount:3];
		});
		p.pipe = ^(MTLRenderPipelineDescriptor *d) { d.inputPrimitiveTopology = MTLPrimitiveTopologyClassTriangle; };
		if (go(&p)) outc(&p, "", "u8:1");
	}
	for (int k = 0; k < 3; k++) {
		if (!begin("occlusion.%s", k == 0 ? "counting" : k == 1 ? "boolean" : "msaa")) continue;
		id<MTLBuffer> vis = buf(NULL, 64);
		struct pass p = P(@"vs", @"fs", ^(id<MTLRenderCommandEncoder> e) {
			MTLVisibilityResultMode m = k == 1 ? MTLVisibilityResultModeBoolean : MTLVisibilityResultModeCounting;
			[e setVertexBuffer:full offset:0 atIndex:0];
			[e setVisibilityResultMode:m offset:8];
			[e setScissorRect:(MTLScissorRect){0, 0, 5, 7}];
			[e drawPrimitives:3 vertexStart:0 vertexCount:3];
			[e drawPrimitives:3 vertexStart:0 vertexCount:3];
			[e setVisibilityResultMode:m offset:24];
			[e drawPrimitives:3 vertexStart:0 vertexCount:0];
			[e setVisibilityResultMode:MTLVisibilityResultModeDisabled offset:0];
			[e drawPrimitives:3 vertexStart:0 vertexCount:3];
			[e setVisibilityResultMode:m offset:32];
			[e setScissorRect:(MTLScissorRect){2, 2, 3, 3}];
			[e drawPrimitives:3 vertexStart:0 vertexCount:3];
		});
		if (k == 2) p.samples = 4;
		p.rp = ^(MTLRenderPassDescriptor *r) { r.visibilityResultBuffer = vis; };
		if (go(&p)) {
			if (k == 1) for (int i = 0; i < 8; i++) ((uint64_t *)vis.contents)[i] = !!((uint64_t *)vis.contents)[i]; // any non-zero value means visible
			emit("", "u32", vis.contents, 64);
		}
	}
	// implicit level of detail
	id<MTLTexture> t = nil;
	for (int k = 0; k < 24; k++) {
		if (!begin("lod.scale%d.op%d", k / 5, k % 5)) continue;
		if (!t) {
			t = tex(MTLTextureType2D, MTLPixelFormatRGBA16Float, 16, 16, 1, 1, 5, 1, MTLTextureUsageShaderRead);
			for (int l = 0; l < 5; l++) { __fp16 v[256 * 4]; for (int i = 0; i < 1024; i++) v[i] = (float)l + (float)(i % 4) * .01f; put(t, l, 0, v, (16 >> l) * 8, 0); }
		}
		struct { float v[4]; } a = {{(float[]){1, 1.7f, 3, 5, .3f}[k / 5], (float)(k % 5), (float[]){0, .8f, 1.2f, 0, -.5f}[k % 5], 0}};
		MTLSamplerDescriptor *sd = [MTLSamplerDescriptor new];
		sd.minFilter = sd.magFilter = 1; sd.mipFilter = 2; sd.sAddressMode = sd.tAddressMode = 2; sd.lodMaxClamp = 3;
		id<MTLSamplerState> s = [dev newSamplerStateWithDescriptor:sd];
		struct pass p = P(@"vs", @"fsimplicit", ^(id<MTLRenderCommandEncoder> e) {
			[e setVertexBuffer:full offset:0 atIndex:0]; [e setFragmentTexture:t atIndex:0]; [e setFragmentSamplerState:s atIndex:0]; [e setFragmentBytes:&a length:16 atIndex:0];
			[e drawPrimitives:3 vertexStart:0 vertexCount:3];
		});
		p.color = MTLPixelFormatRGBA32Float;
		if (go(&p)) outc(&p, "", "f32:0.05");
	}
}

static void draws(void)
{
	id<MTLBuffer> v = verts(kTri, kCol, 3);
	uint16_t idx[] = {9, 0, 1, 2, 2, 1, 0, 4, 5, 3};
	id<MTLBuffer> ib = buf(idx, sizeof idx);
	for (int k = 0; k < 7; k++) {
		static const char *n[] = {"instanced", "baseinstance", "indexed", "indexedbase", "indirect", "indexedindirect", "negbase"};
		if (!begin("draw.%s", n[k])) continue;
		struct pass p = P(@"vsi", @"fs", ^(id<MTLRenderCommandEncoder> e) {
			[e setVertexBuffer:v offset:0 atIndex:0];
			uint32_t ind[] = {0, 3, 5, 3, 7, 0, 6, 4, 1, 12, 2};
			id<MTLBuffer> id_ = buf(ind, sizeof ind);
			switch (k) {
			case 0: [e drawPrimitives:3 vertexStart:0 vertexCount:3 instanceCount:7]; break;
			case 1: [e drawPrimitives:3 vertexStart:6 vertexCount:3 instanceCount:4 baseInstance:9]; break;
			case 2: [e drawIndexedPrimitives:3 indexCount:6 indexType:0 indexBuffer:ib indexBufferOffset:2 instanceCount:3]; break;
			case 3: [e drawIndexedPrimitives:3 indexCount:3 indexType:0 indexBuffer:ib indexBufferOffset:2 instanceCount:5 baseVertex:30 baseInstance:6]; break;
			case 4: [e drawPrimitives:3 indirectBuffer:id_ indirectBufferOffset:4]; break;
			case 5: [e drawIndexedPrimitives:3 indexType:0 indexBuffer:ib indexBufferOffset:0 indirectBuffer:id_ indirectBufferOffset:24]; break;
			case 6: [e drawIndexedPrimitives:3 indexCount:3 indexType:0 indexBuffer:ib indexBufferOffset:14 instanceCount:2 baseVertex:-3 baseInstance:0]; break;
			}
		});
		p.w = p.h = 32;
		if (go(&p)) outc(&p, "", "u8:1");
	}
	// vertex formats through stage_in: a = the format under test, b = per instance
	for (int f = 1; f <= 53; f++) {
		if (!begin("vfmt.%d", f)) continue;
		uint8_t raw[256];
		for (int i = 0; i < 256; i++) raw[i] = (uint8_t)(i * 73 + 41);
		BOOL half = f == MTLVertexFormatHalf || (f >= MTLVertexFormatHalf2 && f <= MTLVertexFormatHalf4), fl = f >= MTLVertexFormatFloat && f <= MTLVertexFormatFloat4;
		if (half) for (int i = 0; i < 128; i++) ((__fp16 *)raw)[i] = (float)(i % 17) / 16;
		if (fl) for (int i = 0; i < 64; i++) ((float *)raw)[i] = (float)(i % 17) / 16;
		if ((f >= MTLVertexFormatInt && f <= MTLVertexFormatUInt4) || (f <= 6 && f >= 1) || (f >= 13 && f <= 18) || f == 45 || f == 46 || f == 49 || f == 50) { note(@"integer format"); continue; } // needs an integer attribute
		id<MTLBuffer> rb = buf(raw, 256);
		struct pass p = P(@"vsa", @"fs", ^(id<MTLRenderCommandEncoder> e) {
			[e setVertexBuffer:v offset:0 atIndex:1]; [e setVertexBuffer:rb offset:0 atIndex:2]; [e setVertexBuffer:rb offset:64 atIndex:3];
			[e drawPrimitives:3 vertexStart:0 vertexCount:3];
		});
		p.color = MTLPixelFormatRGBA32Float;
		p.pipe = ^(MTLRenderPipelineDescriptor *d) {
			MTLVertexDescriptor *vd = [MTLVertexDescriptor vertexDescriptor];
			vd.attributes[0].format = MTLVertexFormatFloat4; vd.attributes[0].bufferIndex = 1; vd.layouts[1].stride = 32;
			vd.attributes[1].format = f; vd.attributes[1].bufferIndex = 2; vd.attributes[1].offset = 0; vd.layouts[2].stride = 16;
			vd.attributes[2].format = MTLVertexFormatUChar4Normalized; vd.attributes[2].bufferIndex = 3; vd.layouts[3].stride = 4; vd.layouts[3].stepFunction = MTLVertexStepFunctionPerInstance;
			d.vertexDescriptor = vd;
		};
		if (go(&p)) outc(&p, "", "f32:0.002:0.002");
	}
	for (int k = 0; k < 2; k++) {
		if (!begin("draw.%s", k ? "stepconstant" : "steprate2")) continue;
		uint8_t raw[64];
		for (int i = 0; i < 64; i++) raw[i] = (uint8_t)(i * 13);
		id<MTLBuffer> rb = buf(raw, 64);
		struct pass p = P(@"vsa", @"fs", ^(id<MTLRenderCommandEncoder> e) {
			[e setVertexBuffer:v offset:0 atIndex:1]; [e setVertexBuffer:rb offset:0 atIndex:2];
			for (int i = 0; i < 4; i++) { [e setScissorRect:(MTLScissorRect){i * 4, 0, 4, 16}]; [e drawPrimitives:3 vertexStart:0 vertexCount:3 instanceCount:1 baseInstance:i]; }
			[e setScissorRect:(MTLScissorRect){0, 12, 16, 4}]; [e drawPrimitives:3 vertexStart:0 vertexCount:3 instanceCount:5];
		});
		p.pipe = ^(MTLRenderPipelineDescriptor *d) {
			MTLVertexDescriptor *vd = [MTLVertexDescriptor vertexDescriptor];
			vd.attributes[0].format = MTLVertexFormatFloat4; vd.attributes[0].bufferIndex = 1; vd.layouts[1].stride = 32;
			vd.attributes[1].format = vd.attributes[2].format = MTLVertexFormatUChar4Normalized; vd.attributes[1].bufferIndex = vd.attributes[2].bufferIndex = 2; vd.attributes[2].offset = 2;
			vd.layouts[2].stride = 8; vd.layouts[2].stepFunction = k ? MTLVertexStepFunctionConstant : MTLVertexStepFunctionPerInstance; vd.layouts[2].stepRate = k ? 0 : 2;
			d.vertexDescriptor = vd;
		};
		if (go(&p)) outc(&p, "", "u8:1");
	}
}

static id<MTLTexture> small(uint32_t seed)
{
	id<MTLTexture> t = tex(MTLTextureType2D, MTLPixelFormatRGBA8Unorm, 4, 4, 1, 1, 1, 1, MTLTextureUsageShaderRead);
	uint32_t p[16];
	for (int i = 0; i < 16; i++) p[i] = seed = seed * 1664525u + 1013904223u;
	put(t, 0, 0, p, 16, 0);
	return t;
}

static void arguments(void)
{
	id<MTLBuffer> full = verts(kFull, kOne, 3);
	MTLSamplerDescriptor *sd = [MTLSamplerDescriptor new];
	sd.supportArgumentBuffers = YES;
	sd.minFilter = sd.magFilter = 1;
	sd.sAddressMode = sd.tAddressMode = 2;
	id<MTLSamplerState> s = [dev newSamplerStateWithDescriptor:sd];
	id<MTLTexture> t0 = small(1), t1 = small(2), t2 = small(3);
	float k[8] = {0, 0, 0, 0, .5f, .25f, .75f, 1};
	id<MTLBuffer> kb = buf(k, 32);
	for (int c = 0; c < 3; c++) {
		if (!begin("args.encoder.%s", c == 2 ? "layout" : c ? "kernel" : "fragment")) continue;
		id<MTLFunction> fn = [lib(kSrc) newFunctionWithName:c ? @"karg" : @"fsarg"];
		id<MTLArgumentEncoder> ae = [fn newArgumentEncoderWithBufferIndex:c ? 0 : 3];
		if (c == 2) { // from the reflection's struct type, as VFX does it (SPI; an Apple GPU's device asserts here, so ours only: must equal args.encoder.kernel)
			if (![NSStringFromClass([dev class]) hasPrefix:@"Ana"]) { note(@"not asked"); continue; }
			MTLComputePipelineReflection *r = nil;
			[dev newComputePipelineStateWithFunction:fn options:MTLPipelineOptionBindingInfo | MTLPipelineOptionBufferTypeInfo reflection:&r error:nil];
			MTLStructType *st = nil;
			for (id<MTLBufferBinding> b in r.bindings) if (b.type == MTLBindingTypeBuffer && b.index == 0) st = b.bufferStructType;
			id lay = ((id (*)(id, SEL, id))objc_msgSend)(dev, @selector(newIndirectArgumentBufferLayoutWithStructType:), st);
			ae = lay ? ((id (*)(id, SEL, id))objc_msgSend)(dev, @selector(newIndirectArgumentEncoderWithLayout:), lay) : nil;
		}
		if (!ae) { note(@"no argument encoder"); continue; }
		id<MTLBuffer> ab = buf(NULL, ae.encodedLength + 256);
		[ae setArgumentBuffer:ab offset:256];
		[ae setTexture:t0 atIndex:0]; [ae setSamplerState:s atIndex:1]; [ae setBuffer:kb offset:0 atIndex:2];
		float val[4] = {.1f, .05f, 0, .2f};
		memcpy([ae constantDataAtIndex:3], val, 16);
		[ae setTextures:(const id<MTLTexture>[]){t1, t2} withRange:NSMakeRange(8, 2)];
		if (c) {
			id<MTLBuffer> o = buf(NULL, 80);
			id<MTLComputePipelineState> p = kern(kSrc, @"karg");
			if (!p) continue;
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
			[e setComputePipelineState:p]; [e setBuffer:ab offset:256 atIndex:0]; [e setBuffer:o offset:0 atIndex:1];
			[e useResource:kb usage:1]; for (id t in @[ t0, t1, t2 ]) [e useResource:t usage:1];
			[e dispatchThreads:MTLSizeMake(1, 1, 1) threadsPerThreadgroup:MTLSizeMake(1, 1, 1)];
			[e endEncoding];
			if (finish(cb)) emit("", "f32:0.01", o.contents, 80);
		} else {
			struct pass p = P(@"vs", @"fsarg", ^(id<MTLRenderCommandEncoder> e) {
				[e setVertexBuffer:full offset:0 atIndex:0]; [e setFragmentBuffer:ab offset:256 atIndex:3];
				[e useResource:kb usage:1 stages:MTLRenderStageFragment]; for (id t in @[ t0, t1, t2 ]) [e useResource:t usage:1 stages:MTLRenderStageFragment];
				[e drawPrimitives:3 vertexStart:0 vertexCount:3];
			});
			if (go(&p)) outc(&p, "", "u8:2");
		}
	}
	if (begin("args.bindless")) {
		struct { MTLResourceID t, s; uint64_t p; uint32_t n, pad; } a[3];
		NSArray *ts = @[ t0, t1, t2 ];
		for (int i = 0; i < 3; i++) { a[i].t = [ts[i] gpuResourceID]; a[i].s = s.gpuResourceID; a[i].p = kb.gpuAddress; a[i].n = i % 2; }
		id<MTLBuffer> o = buf(NULL, 96);
		id<MTLComputePipelineState> p = kern(kSrc, @"kbind");
		if (p) {
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
			[e setComputePipelineState:p]; [e setBuffer:buf(a, sizeof a) offset:0 atIndex:0]; [e setBuffer:o offset:0 atIndex:1];
			[e useResource:kb usage:1]; for (id t in ts) [e useResource:t usage:1];
			[e dispatchThreads:MTLSizeMake(6, 1, 1) threadsPerThreadgroup:MTLSizeMake(6, 1, 1)];
			[e endEncoding];
			if (finish(cb)) emit("", "f32:0.01", o.contents, 96);
		}
	}
}

// textures over a buffer, read and written only through an argument buffer: the buffer's bytes must be seen, and changed
static void indirectLinear(void)
{
	for (int w = 0; w < 2; w++) {
		if (!begin("args.linear.%s", w ? "write" : "read")) continue;
		NSString *src = @"struct A { texture2d<float> r; texture2d<float, access::write> w; };\n"
			"kernel void ab(const device A *a [[buffer(0)]], device float4 *o [[buffer(1)]], uint2 p [[thread_position_in_grid]]) { o[p.y * 4 + p.x] = a->r.read(p); }\n"
			"kernel void aw(const device A *a [[buffer(0)]], uint2 p [[thread_position_in_grid]]) { a->w.write(float4(p.x, p.y, 1, 3) / 5, p); }\n";
		id<MTLBuffer> back = buf(NULL, 1024);
		MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:4 height:4 mipmapped:NO];
		td.usage = MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite;
		id<MTLTexture> t = [back newTextureWithDescriptor:td offset:0 bytesPerRow:256];
		if (!t) { note(@"no texture"); continue; }
		for (int i = 0; i < 1024; i++) ((uint8_t *)back.contents)[i] = (uint8_t)(i * 7 + i / 256);
		MTLResourceID ids[2] = {t.gpuResourceID, t.gpuResourceID};
		id<MTLBuffer> o = buf(NULL, 256);
		id<MTLComputePipelineState> p = kern(src, w ? @"aw" : @"ab");
		if (!p) continue;
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
		[e setComputePipelineState:p]; [e setBuffer:buf(ids, 16) offset:0 atIndex:0]; [e setBuffer:o offset:0 atIndex:1];
		[e useResource:t usage:w ? MTLResourceUsageWrite : MTLResourceUsageRead];
		[e dispatchThreads:MTLSizeMake(4, 4, 1) threadsPerThreadgroup:MTLSizeMake(4, 4, 1)];
		[e endEncoding];
		if (finish(cb)) emit("", w ? "u8:1" : "f32:1e-5", w ? back.contents : o.contents, w ? 1024 : 256);
	}
}

// ---- one encoder through a random run of state changes ----
// A layer that leaves out what it takes for unchanged shows here: every draw fills a cell of the target with a colour
// that depends on the pipeline, the buffers, offsets, bytes, textures, scissor, cull mode and depth state of that moment.
static NSString *const kStates = @
"struct V { float2 p [[attribute(0)]]; float4 c [[attribute(1)]]; };\n"
"struct O { float4 p [[position]]; float4 c [[flat]]; };\n"
"vertex O sv(V v [[stage_in]], constant float4 &m [[buffer(3)]]) { return {float4(v.p * m.xy + m.zw, .5, 1), v.c}; }\n"
"vertex O sv2(V v [[stage_in]], constant float4 &m [[buffer(3)]], constant float4 &k [[buffer(5)]]) { return {float4(v.p * m.xy + m.zw, k.w, 1), k}; }\n"
"fragment float4 f0(O i [[stage_in]]) { return i.c; }\n"
"fragment float4 f1(O i [[stage_in]], constant float4 &k [[buffer(0)]]) { return k; }\n"
"fragment float4 f2(O i [[stage_in]], texture2d<float> a [[texture(0)]], constant float4 &k [[buffer(2)]]) { return a.read(uint2(1, 1)) + k; }\n"
"fragment float4 f3(O i [[stage_in]], texture2d<float> a [[texture(5)]], texture2d<float> b [[texture(0)]], sampler s [[sampler(1)]]) { return a.read(uint2(0, 1)) * float4(1, 1, 0, 1) + b.sample(s, float2(1.25, .5)) * float4(0, 0, 1, 0); }\n";

static void states(void)
{
	enum { kCells = 64, kPipes = 10 };
	static id<MTLRenderPipelineState> pipes[kPipes];
	static id<MTLTexture> texs[6];
	static id<MTLSamplerState> smps[2];
	static id<MTLDepthStencilState> dss[3];
	static id<MTLBuffer> vb, vb2, ib, kb;
	for (int seed = 0; seed < 32; seed++) {
		if (!begin("states.%d", seed)) continue;
		if (!vb) {
			id<MTLLibrary> l = lib(kStates);
			for (int k = 0; k < kPipes; k++) {
				MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
				d.vertexFunction = [l newFunctionWithName:k & 1 ? @"sv2" : @"sv"];
				d.fragmentFunction = [l newFunctionWithName:@[ @"f0", @"f1", @"f2", @"f3" ][k / 2 % 4]];
				MTLVertexDescriptor *v = [MTLVertexDescriptor vertexDescriptor];
				const int at = k == 4 ? 7 : 1; // one with its vertex data at another index, two with strides from the encoder
				v.attributes[0].format = MTLVertexFormatFloat2;
				v.attributes[1].format = MTLVertexFormatUChar4Normalized;
				v.attributes[1].offset = 8;
				v.attributes[0].bufferIndex = v.attributes[1].bufferIndex = at;
				v.layouts[at].stride = k >= 8 ? MTLBufferLayoutStrideDynamic : 16;
				d.vertexDescriptor = v;
				d.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
				d.colorAttachments[0].blendingEnabled = k % 3 == 2; // adds
				d.colorAttachments[0].destinationRGBBlendFactor = MTLBlendFactorOne;
				d.depthAttachmentPixelFormat = MTLPixelFormatDepth32Float;
				NSError *e = nil;
				if (!(pipes[k] = [dev newRenderPipelineStateWithDescriptor:d error:&e])) { note(e.localizedDescription); return; }
			}
			for (int k = 0; k < 6; k++) {
				uint8_t px[4][4];
				for (int i = 0; i < 4; i++) { px[i][0] = 20 * k + 5 * i; px[i][1] = 200 - 30 * k; px[i][2] = 11 * i + 9 * k; px[i][3] = 255; }
				texs[k] = tex(MTLTextureType2D, MTLPixelFormatRGBA8Unorm, 2, 2, 1, 1, 1, 1, MTLTextureUsageShaderRead);
				put(texs[k], 0, 0, px, 8, 16);
			}
			for (int k = 0; k < 2; k++) {
				MTLSamplerDescriptor *d = [MTLSamplerDescriptor new];
				d.sAddressMode = k ? MTLSamplerAddressModeRepeat : MTLSamplerAddressModeClampToEdge;
				smps[k] = [dev newSamplerStateWithDescriptor:d];
			}
			for (int k = 0; k < 3; k++) {
				MTLDepthStencilDescriptor *d = [MTLDepthStencilDescriptor new];
				d.depthCompareFunction = k == 1 ? MTLCompareFunctionLess : MTLCompareFunctionAlways;
				d.depthWriteEnabled = k == 2;
				dss[k] = [dev newDepthStencilStateWithDescriptor:d];
			}
			// vb: a cell's 4 corners, 16 bytes each; vb2: the same 32 apart (its first bytes at 16)
			vb = buf(NULL, kCells * 64);
			vb2 = buf(NULL, kCells * 128 + 16);
			for (int c = 0; c < kCells; c++)
				for (int i = 0; i < 4; i++) {
					struct { float p[2]; uint8_t c[4]; uint32_t pad; } v = {{-1 + (c % 8 + (i & 1)) / 4.f, -1 + (c / 8 + (i >> 1)) / 4.f}, {3 * c, 255 - 2 * c, 40 + c, 255}, 0};
					memcpy((char *)vb.contents + 64 * c + 16 * i, &v, 16);
					v.c[0] ^= 0x80;
					memcpy((char *)vb2.contents + 16 + 128 * c + 32 * i, &v, 16);
				}
			// 16 bit triangles, a strip, the other way round, then the same in 32 bit
			const uint16_t i16[] = {0, 1, 2, 2, 1, 3, 0, 1, 2, 3, 0, 2, 1, 1, 2, 3};
			uint32_t i32[16];
			for (int i = 0; i < 16; i++) i32[i] = i16[i];
			ib = buf(NULL, 32 + 64);
			memcpy(ib.contents, i16, 32);
			memcpy((char *)ib.contents + 32, i32, 64);
			kb = buf(NULL, 16 * 16);
			for (int i = 0; i < 64; i++) ((float *)kb.contents)[i] = (i % 4 == 3 ? 128 : (i * 37) % 90) / 255.f;
		}
		__block uint32_t r = 2166136261u ^ (seed * 7919u);
		uint32_t (^rnd)(uint32_t) = ^(uint32_t n) { r ^= r << 13; r ^= r >> 17; r ^= r << 5; return r % n; };
		id<MTLTexture> t = tex(MTLTextureType2D, MTLPixelFormatRGBA8Unorm, 64, 64, 1, 1, 1, 1, MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead);
		id<MTLTexture> z = tex(MTLTextureType2D, MTLPixelFormatDepth32Float, 64, 64, 1, 1, 1, 1, MTLTextureUsageRenderTarget);
		id<MTLCommandBuffer> cb = seed & 1 ? [queue commandBufferWithUnretainedReferences] : [queue commandBuffer];
		int cell = 0;
		for (int pass = 0; pass < 2; pass++) {
			MTLRenderPassDescriptor *p = [MTLRenderPassDescriptor renderPassDescriptor];
			p.colorAttachments[0].texture = t;
			p.colorAttachments[0].loadAction = pass ? MTLLoadActionLoad : MTLLoadActionClear;
			p.colorAttachments[0].storeAction = MTLStoreActionStore;
			p.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 1);
			p.depthAttachment.texture = z;
			p.depthAttachment.loadAction = pass ? MTLLoadActionLoad : MTLLoadActionClear;
			p.depthAttachment.storeAction = MTLStoreActionStore;
			id<MTLRenderCommandEncoder> en = [cb renderCommandEncoderWithDescriptor:p];
			const float unit[4] = {1, 1, 0, 0};
			// everything has a value first: what a draw reads unset is not defined
			[en setRenderPipelineState:pipes[0]];
			[en setVertexBuffer:vb offset:0 attributeStride:16 atIndex:1];
			[en setVertexBuffer:vb offset:0 atIndex:7];
			[en setVertexBytes:unit length:16 atIndex:3];
			[en setVertexBuffer:kb offset:0 atIndex:5];
			[en setFragmentBuffer:kb offset:16 atIndex:0];
			[en setFragmentBuffer:kb offset:32 atIndex:2];
			[en setFragmentTexture:texs[0] atIndex:0];
			[en setFragmentTexture:texs[1] atIndex:5];
			[en setFragmentSamplerState:smps[0] atIndex:1];
			BOOL wide = NO;
			uint32_t bytes = 0; // bit n: fragment buffer 2n holds bytes
			for (int d = 0; d < 48; d++) {
				for (uint32_t k = rnd(4); k; k--)
					switch (rnd(16)) {
					case 0: case 1: [en setRenderPipelineState:pipes[rnd(kPipes)]]; break;
					case 2: [en setVertexBuffer:kb offset:16 * rnd(8) atIndex:5]; break;
					case 3: [en setVertexBufferOffset:16 * rnd(8) atIndex:5]; break;
					case 4: { uint32_t at = rnd(2); if (!(bytes >> at & 1)) [en setFragmentBufferOffset:16 * rnd(8) atIndex:at * 2]; break; } // no offset into bytes
					case 5: { float b[4] = {rnd(90) / 255.f, rnd(90) / 255.f, rnd(90) / 255.f, 1}; uint32_t at = rnd(2); [en setFragmentBytes:b length:16 atIndex:at * 2]; bytes |= 1u << at; break; }
					case 6: [en setFragmentTexture:texs[rnd(6)] atIndex:rnd(2) * 5]; break;
					case 7: { id<MTLTexture> two[2] = {texs[rnd(6)], texs[rnd(6)]}; [en setFragmentTextures:two withRange:NSMakeRange(rnd(2) * 4, 2)]; break; }
					case 8: [en setFragmentSamplerState:smps[rnd(2)] atIndex:rnd(2)]; break;
					case 9: { uint32_t x = rnd(5), y = rnd(5); [en setScissorRect:(MTLScissorRect){x, y, 64 - x - rnd(4), 64 - y - rnd(4)}]; break; }
					case 10: [en setCullMode:rnd(3) ? MTLCullModeNone : MTLCullModeBack]; break;
					case 11: [en setDepthStencilState:dss[rnd(3)]]; break;
					case 12: { float m[4] = {1, 1, (int)rnd(3) / 32.f - 1 / 32.f, 0}; [en setVertexBytes:m length:16 atIndex:3]; break; }
					case 13: [en setFrontFacingWinding:rnd(2) ? MTLWindingClockwise : MTLWindingCounterClockwise]; break;
					case 15: { uint32_t at = rnd(2); [en setFragmentBuffer:kb offset:16 * rnd(8) atIndex:at * 2]; bytes &= ~(1u << at); break; }
					case 14: [en setViewport:(MTLViewport){(double)rnd(3), 0, 64, 64, 0, 1}]; break;
					}
				const int c = cell++ * 11 % kCells;
				const BOOL turn = rnd(6) == 0;
				if (turn) {
					wide = !wide;
					[en setVertexBuffer:wide ? vb2 : vb offset:wide ? 16 : 0 attributeStride:wide ? 32 : 16 atIndex:1];
				}
				// a pipeline with a fixed stride reads the wide buffer 16 apart: skewed cells, the same on every device
				if (turn || rnd(4)) // else the last draw's cell again
					[en setVertexBufferOffset:wide ? 16 + 128 * c : 64 * c attributeStride:wide ? 32 : 16 atIndex:1];
				if (rnd(3)) [en setVertexBufferOffset:64 * c atIndex:7];
				switch (rnd(5)) {
				case 0: [en drawIndexedPrimitives:MTLPrimitiveTypeTriangle indexCount:6 indexType:MTLIndexTypeUInt16 indexBuffer:ib indexBufferOffset:0]; break;
				case 1: [en drawIndexedPrimitives:MTLPrimitiveTypeTriangleStrip indexCount:4 indexType:MTLIndexTypeUInt16 indexBuffer:ib indexBufferOffset:12]; break;
				case 2: [en drawIndexedPrimitives:MTLPrimitiveTypeTriangle indexCount:6 indexType:MTLIndexTypeUInt32 indexBuffer:ib indexBufferOffset:32 + 40]; break;
				case 3: [en drawPrimitives:MTLPrimitiveTypeTriangleStrip vertexStart:0 vertexCount:4]; break;
				case 4: [en drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:1 vertexCount:3]; break;
				}
			}
			[en endEncoding];
		}
		if (finish(cb)) emitTex("color", "u8:1", t, 0, 0, 4);
	}
}

void drawGroups(void)
{
	states();
	blending();
	depthStencil();
	raster();
	draws();
	arguments();
	indirectLinear();
}
