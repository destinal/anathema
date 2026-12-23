// SPDX-License-Identifier: MIT
// drawbench: what recording a draw costs on the processor, in the mix WindowServer uses (counted on its six-window
// drag: about 30 passes and 100 small indexed draws a command buffer, a texture for every other draw, vertex data at a
// new offset of one buffer for every draw).
//   drawbench [-l libanametal.dylib] [-n ROUNDS] [-m MODE] [-v LIBVULKAN DEVICENAMEPART [DRIVERLIB]]
// -l: this layer from a file (else the system's device); -m: one mode only; -v: the same draws in plain Vulkan too.
// Prints for every mode the median and the 10th and 90th percentile of nanoseconds a draw over ROUNDS command buffers,
// each waited for; "commit" is commit to the return of waitUntilCompleted, "free" what giving the objects back takes.
#import <Foundation/Foundation.h>
#import <IOSurface/IOSurface.h>
#import <Metal/Metal.h>
#include <dlfcn.h>
#include <mach/mach_time.h>

void vkBench(const char *lib, const char *name, const char *driver, int rounds);

uint64_t nowNs(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW); }
static int cmpD(const void *a, const void *b) { double x = *(double *)a, y = *(double *)b; return x < y ? -1 : x > y; }
void benchReport(const char *who, const char *mode, double *v, int n, int draws, double commitUs, double freeUs)
{
	qsort(v, n, sizeof *v, cmpD);
	printf("%-6s %-8s %6d draws  %8.0f ns a draw (p10 %.0f, p90 %.0f)", who, mode, draws, v[n / 2], v[n / 10], v[n * 9 / 10]);
	if (commitUs >= 0) printf("  commit %.0f us, free %.0f us", commitUs, freeUs);
	printf("\n");
	fflush(stdout);
}

static NSString *const kSource = @"#include <metal_stdlib>\nusing namespace metal;\n"
"struct V { float2 pos [[attribute(0)]]; float2 uv [[attribute(1)]]; float4 c [[attribute(2)]]; };\n"
"struct O { float4 pos [[position]]; float2 uv; float4 c; };\n"
"vertex O vs(V v [[stage_in]], constant float4x4 &m [[buffer(1)]]) { O o; o.pos = m * float4(v.pos, 0, 1); o.uv = v.uv; o.c = v.c; return o; }\n"
"fragment float4 fsTex(O i [[stage_in]], texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]]) { return t.sample(s, i.uv) * i.c; }\n"
"fragment float4 fsTint(O i [[stage_in]], texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]], constant float4 &k [[buffer(0)]]) { return t.sample(s, i.uv).aaaa * k; }\n";

enum { kDraws = 128 };
static id<MTLDevice> dev;

static id<MTLRenderPipelineState> mkPipe(id<MTLLibrary> l, NSString *fs)
{
	MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
	d.vertexFunction = [l newFunctionWithName:@"vs"];
	d.fragmentFunction = [l newFunctionWithName:fs];
	MTLVertexDescriptor *v = [MTLVertexDescriptor vertexDescriptor];
	v.attributes[0].format = MTLVertexFormatFloat2;
	v.attributes[1].format = MTLVertexFormatFloat2;
	v.attributes[1].offset = 8;
	v.attributes[2].format = MTLVertexFormatFloat4;
	v.attributes[2].offset = 16;
	v.layouts[0].stride = 32;
	d.vertexDescriptor = v;
	d.colorAttachments[0].pixelFormat = MTLPixelFormatBGRA8Unorm;
	d.colorAttachments[0].blendingEnabled = YES;
	d.colorAttachments[0].sourceRGBBlendFactor = MTLBlendFactorOne;
	d.colorAttachments[0].destinationRGBBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
	NSError *e = nil;
	id<MTLRenderPipelineState> p = [dev newRenderPipelineStateWithDescriptor:d error:&e];
	if (!p) { fprintf(stderr, "pipeline: %s\n", e.localizedDescription.UTF8String); exit(2); }
	return p;
}

int main(int argc, char **argv)
{
	@autoreleasepool {
		const char *layer = NULL, *only = NULL, *vk = NULL, *vkName = "", *vkDriver = NULL;
		int rounds = 200;
		for (int i = 1; i < argc; i++) {
			if (!strcmp(argv[i], "-l") && i + 1 < argc) layer = argv[++i];
			else if (!strcmp(argv[i], "-n") && i + 1 < argc) rounds = MAX(10, atoi(argv[++i]));
			else if (!strcmp(argv[i], "-m") && i + 1 < argc) only = argv[++i];
			else if (!strcmp(argv[i], "-v") && i + 2 < argc) {
				vk = argv[++i];
				vkName = argv[++i];
				if (i + 1 < argc && argv[i + 1][0] == '/') vkDriver = argv[++i];
			}
		}
		if (vk) vkBench(vk, vkName, vkDriver, rounds);
		if (layer) {
			if (!dlopen(layer, RTLD_NOW)) { fprintf(stderr, "%s\n", dlerror()); return 1; }
			id (*init)(id, SEL, unsigned) = (void *)[NSClassFromString(@"AnaDevice") instanceMethodForSelector:@selector(initWithAcceleratorPort:)];
			dev = init([NSClassFromString(@"AnaDevice") alloc], @selector(initWithAcceleratorPort:), 0);
		} else
			dev = MTLCreateSystemDefaultDevice();
		if (!dev) { fprintf(stderr, "no Metal device\n"); return 1; }
		printf("# device %s\n", dev.name.UTF8String);
		id<MTLCommandQueue> queue = [dev newCommandQueue];
		NSError *e = nil;
		id<MTLLibrary> l = [dev newLibraryWithSource:kSource options:nil error:&e];
		if (!l) { fprintf(stderr, "%s\n", e.localizedDescription.UTF8String); return 1; }
		id<MTLRenderPipelineState> tex = mkPipe(l, @"fsTex"), tint = mkPipe(l, @"fsTint");
		id<MTLSamplerState> smp = [dev newSamplerStateWithDescriptor:[MTLSamplerDescriptor new]];
		MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm width:256 height:256 mipmapped:NO];
		td.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
		td.storageMode = MTLStorageModePrivate;
		id<MTLTexture> target = [dev newTextureWithDescriptor:td], other = [dev newTextureWithDescriptor:td];
		td.width = td.height = 32;
		td.usage = MTLTextureUsageShaderRead;
		id<MTLTexture> t[8], surf[4];
		for (int i = 0; i < 8; i++) t[i] = [dev newTextureWithDescriptor:td];
		td.storageMode = MTLStorageModeShared;
		for (int i = 0; i < 4; i++) {
			IOSurfaceRef s = IOSurfaceCreate((__bridge CFDictionaryRef)@{ (id)kIOSurfaceWidth : @32, (id)kIOSurfaceHeight : @32, (id)kIOSurfaceBytesPerElement : @4,
			                                                             (id)kIOSurfacePixelFormat : @((uint32_t)'BGRA') });
			surf[i] = [dev newTextureWithDescriptor:td iosurface:s plane:0];
			CFRelease(s);
		}
		id<MTLBuffer> vb = [dev newBufferWithLength:kDraws * 128 options:0], ib = [dev newBufferWithLength:64 options:0], mb = [dev newBufferWithLength:256 options:0];
		for (int i = 0; i < kDraws; i++) {
			float *f = (float *)((char *)vb.contents + 128 * i);
			for (int k = 0; k < 4; k++, f += 8) {
				f[0] = -1 + (i % 16) / 8.f + (k & 1) / 16.f;
				f[1] = -1 + (i / 16) / 4.f + (k >> 1) / 16.f;
				f[2] = k & 1; f[3] = k >> 1; f[4] = f[5] = f[6] = f[7] = 1;
			}
		}
		memcpy(ib.contents, (uint16_t[]){0, 1, 2, 2, 1, 3}, 12);
		memcpy(mb.contents, (float[]){1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1}, 64);
		const float white[4] = {1, 1, 1, 1};

		// same: the draw alone; offs: vertex data at another offset; bytes: and 64 bytes of constants; tex, surf: and
		// another texture (over an IOSurface); pipe: and another pipeline; scis: and another scissor; all: the four;
		// pass: a pass for every 4 draws; loop: every draw reads what the last one drew (a barrier, glass); ws: the mix
		static const char *const modes[] = {"same", "offs", "bytes", "tex", "surf", "pipe", "scis", "all", "pass", "loop", "ws"};
		double *v = malloc(rounds * sizeof *v), *vc = malloc(rounds * sizeof *v), *vf = malloc(rounds * sizeof *v);
		for (int m = 0; m < (int)(sizeof modes / sizeof *modes); m++) {
			if (only && strcmp(only, modes[m])) continue;
			const bool all = m == 7, ws = m == 10;
			const int perPass = m == 8 ? 4 : ws ? 4 : kDraws;
			for (int r = -5; r < rounds; r++) {
				uint64_t t0, t1, t2;
				@autoreleasepool {
					t0 = nowNs();
					id<MTLCommandBuffer> cb = [queue commandBuffer];
					id<MTLRenderCommandEncoder> en = nil;
					for (int i = 0; i < kDraws; i++) {
						if (i % perPass == 0) {
							[en endEncoding];
							MTLRenderPassDescriptor *p = [MTLRenderPassDescriptor renderPassDescriptor];
							p.colorAttachments[0].texture = ws && (i / perPass) % 4 == 1 ? other : target;
							p.colorAttachments[0].loadAction = i ? MTLLoadActionLoad : MTLLoadActionClear;
							p.colorAttachments[0].storeAction = MTLStoreActionStore;
							en = [cb renderCommandEncoderWithDescriptor:p];
							[en setRenderPipelineState:tex];
							[en setVertexBuffer:vb offset:0 atIndex:0];
							[en setVertexBuffer:mb offset:0 atIndex:1];
							[en setFragmentTexture:t[0] atIndex:0];
							[en setFragmentSamplerState:smp atIndex:0];
							[en setFragmentBytes:white length:16 atIndex:0];
						}
						if (m) [en setVertexBufferOffset:128 * i atIndex:0];
						if (m == 2 || all) [en setVertexBytes:mb.contents length:64 atIndex:1];
						if (m == 3 || all || (ws && i % 2)) [en setFragmentTexture:t[i % 8] atIndex:0];
						if (m == 4) [en setFragmentTexture:surf[i % 4] atIndex:0];
						if (m == 5 || all || (ws && i % 8 == 5)) [en setRenderPipelineState:i & 1 ? tint : tex];
						if (m == 6 || all || (ws && i % 8 == 2)) [en setScissorRect:(MTLScissorRect){0, 0, 255 - (i & 1), 256}];
						if (m == 9) { [en setFragmentTexture:target atIndex:0]; [en textureBarrier]; }
						[en drawIndexedPrimitives:MTLPrimitiveTypeTriangle indexCount:6 indexType:MTLIndexTypeUInt16 indexBuffer:ib indexBufferOffset:0];
					}
					[en endEncoding];
					t1 = nowNs();
					[cb commit];
					[cb waitUntilCompleted];
					if (cb.error) { fprintf(stderr, "%s: %s\n", modes[m], cb.error.localizedDescription.UTF8String); return 1; }
					t2 = nowNs();
				}
				if (r < 0) continue;
				v[r] = (double)(t1 - t0) / kDraws;
				vc[r] = (t2 - t1) / 1e3;
				vf[r] = (nowNs() - t2) / 1e3;
			}
			qsort(vc, rounds, sizeof *vc, cmpD);
			qsort(vf, rounds, sizeof *vf, cmpD);
			benchReport("metal", modes[m], v, rounds, kDraws, vc[rounds / 2], vf[rounds / 2]);
		}
	}
	return 0;
}
