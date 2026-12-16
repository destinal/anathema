// SPDX-License-Identifier: MIT
// r2test: T2 rendering cases through the public Metal API (spec 06: tier gates T2-G1/G2, shader cases 03-T2-xx),
// each compared with a CPU reference. One PASS/FAIL line per case.
//   r2test [-n FRAMES] [CASE...]      cases: tri, g1, stagein, g2, perf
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
