// SPDX-License-Identifier: MIT
// drawbench: what recording a draw costs on the processor, in the mix WindowServer uses (counted on its six-window
// drag: about 30 passes and 100 small indexed draws a command buffer, a texture for every other draw, vertex data at a
// new offset of one buffer for every draw).
//   drawbench [-l libanametal.dylib] [-n ROUNDS] [-m MODE] [-r] [-p FILE] [-v LIBVULKAN DEVICENAMEPART [DRIVERLIB]]
// -l: this layer from a file (else the system's device); -m: one mode only; -r: only record, never commit; -p: a
// profile, one line per sample: IMAGE+OFFSET|SYMBOL of each frame, innermost first; -v: the same draws in plain Vulkan too.
// Prints for every mode the median and the 10th and 90th percentile of nanoseconds a draw over ROUNDS command buffers,
// each waited for; "commit" is commit to the return of waitUntilCompleted, "free" what giving the objects back takes.
#import <Foundation/Foundation.h>
#import <IOSurface/IOSurface.h>
#import <Metal/Metal.h>
#include <dlfcn.h>
#include <stdatomic.h>
#include <mach/mach.h>
#include <pthread.h>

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

// a profiler of our own: sample(1) gets a few samples a second in a virtual machine, and SIGPROF arrives at the next
// way into the kernel. A thread stops the main thread every 0.2 ms or so and walks its frames
enum { kSamples = 20000, kDepth = 24 };
static uint64_t gStacks[kSamples][kDepth];
static int gSampled;
static atomic_bool gProfiling;
static pthread_t gProfiler;
static mach_port_t gMain;
static void *profiler(void *unused)
{
	while (gProfiling && gSampled < kSamples) {
		usleep(200);
		thread_suspend(gMain);
		uint64_t at[kDepth] = {0};
#ifdef __x86_64__
		x86_thread_state64_t st;
		mach_msg_type_number_t n = x86_THREAD_STATE64_COUNT;
		if (!thread_get_state(gMain, x86_THREAD_STATE64, (thread_state_t)&st, &n)) {
			uint64_t fp = st.__rbp, two[2];
			vm_size_t got;
			at[0] = st.__rip;
			for (int k = 1; k < kDepth && fp && !vm_read_overwrite(mach_task_self(), fp, 16, (vm_address_t)two, &got); k++) {
				at[k] = two[1];
				if (two[0] <= fp) break;
				fp = two[0];
			}
		}
#endif
		thread_resume(gMain);
		memcpy(gStacks[gSampled++], at, sizeof at);
	}
	return NULL;
}
static void profile(bool on, const char *path)
{
	gProfiling = on;
	if (on) {
		gMain = mach_thread_self();
		pthread_create(&gProfiler, NULL, profiler, NULL);
		return;
	}
	pthread_join(gProfiler, NULL);
	FILE *f = fopen(path, "w");
	for (int i = 0; f && i < gSampled; i++) {
		for (int k = 0; k < kDepth && gStacks[i][k]; k++) {
			Dl_info d;
			if (!dladdr((void *)gStacks[i][k], &d)) continue;
			const char *img = strrchr(d.dli_fname, '/');
			fprintf(f, "%s%s+%llx|%s", k ? "\t" : "", img ? img + 1 : d.dli_fname, gStacks[i][k] - (uint64_t)d.dli_fbase, d.dli_sname ? d.dli_sname : "?");
		}
		fprintf(f, "\n");
	}
	if (f) fclose(f);
	fprintf(stderr, "%d samples\n", gSampled);
}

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
		const char *layer = NULL, *only = NULL, *vk = NULL, *vkName = "", *vkDriver = NULL, *prof = NULL;
		int rounds = 200;
		bool recordOnly = false;
		for (int i = 1; i < argc; i++) {
			if (!strcmp(argv[i], "-l") && i + 1 < argc) layer = argv[++i];
			else if (!strcmp(argv[i], "-n") && i + 1 < argc) rounds = MAX(10, atoi(argv[++i]));
			else if (!strcmp(argv[i], "-m") && i + 1 < argc) only = argv[++i];
			else if (!strcmp(argv[i], "-r")) recordOnly = true;
			else if (!strcmp(argv[i], "-p") && i + 1 < argc) prof = argv[++i];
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
		IOSurfaceRef big = IOSurfaceCreate((__bridge CFDictionaryRef)@{ (id)kIOSurfaceWidth : @1024, (id)kIOSurfaceHeight : @700, (id)kIOSurfaceBytesPerElement : @4,
		                                                               (id)kIOSurfacePixelFormat : @((uint32_t)'BGRA') });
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
		// wrap, target: the mix, and in every command buffer one 1024x700 IOSurface wrapped anew and drawn, or one new
		// 512x512 render target (what WindowServer does for flattened layers and glass)
		static const char *const modes[] = {"same", "offs", "bytes", "tex", "surf", "pipe", "scis", "all", "pass", "loop", "ws", "wrap", "target"};
		double *v = malloc(rounds * sizeof *v), *vc = malloc(rounds * sizeof *v), *vf = malloc(rounds * sizeof *v);
		for (int m = 0; m < (int)(sizeof modes / sizeof *modes); m++) {
			if (only && strcmp(only, modes[m])) continue;
			const bool all = m == 7, ws = m >= 10;
			const int perPass = m == 8 ? 4 : ws ? 4 : kDraws;
			if (prof) profile(true, NULL);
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
					if (m >= 11) {
						MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm width:m == 11 ? 1024 : 512 height:m == 11 ? 700 : 512 mipmapped:NO];
						d.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
						d.storageMode = m == 11 ? MTLStorageModeShared : MTLStorageModePrivate;
						id<MTLTexture> x = m == 11 ? [dev newTextureWithDescriptor:d iosurface:big plane:0] : [dev newTextureWithDescriptor:d];
						MTLRenderPassDescriptor *p = [MTLRenderPassDescriptor renderPassDescriptor];
						p.colorAttachments[0].texture = m == 11 ? target : x;
						p.colorAttachments[0].loadAction = MTLLoadActionLoad;
						p.colorAttachments[0].storeAction = MTLStoreActionStore;
						en = [cb renderCommandEncoderWithDescriptor:p];
						[en setRenderPipelineState:tex];
						[en setVertexBuffer:vb offset:0 atIndex:0];
						[en setVertexBuffer:mb offset:0 atIndex:1];
						[en setFragmentTexture:m == 11 ? x : t[0] atIndex:0];
						[en setFragmentSamplerState:smp atIndex:0];
						[en drawIndexedPrimitives:MTLPrimitiveTypeTriangle indexCount:6 indexType:MTLIndexTypeUInt16 indexBuffer:ib indexBufferOffset:0];
						[en endEncoding];
					}
					t1 = nowNs();
					if (!recordOnly) {
						[cb commit];
						[cb waitUntilCompleted];
					}
					if (cb.error) { fprintf(stderr, "%s: %s\n", modes[m], cb.error.localizedDescription.UTF8String); return 1; }
					t2 = nowNs();
				}
				if (r < 0) continue;
				v[r] = (double)(t1 - t0) / kDraws;
				vc[r] = (t2 - t1) / 1e3;
				vf[r] = (nowNs() - t2) / 1e3;
			}
			if (prof) profile(false, prof);
			qsort(vc, rounds, sizeof *vc, cmpD);
			qsort(vf, rounds, sizeof *vf, cmpD);
			benchReport("metal", modes[m], v, rounds, kDraws, vc[rounds / 2], vf[rounds / 2]);
		}
	}
	return 0;
}
