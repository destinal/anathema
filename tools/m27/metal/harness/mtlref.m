// SPDX-License-Identifier: MIT
// mtlref: computes a few thousand small results through the Metal API (textures, samplers, formats, render state, draws,
// argument buffers, SIMD-groups, fast math) and prints them, so that two Metal devices can be compared: Apple's on a Mac
// is the reference, ours is tested in a guest, or on that same Mac under Rosetta with lavapipe (tests/rosetta.sh).
//   mtlref [-l libanametal.dylib] [-s START] [NAMEPART...]
//   -l: make the device from the layer's library instead of asking the system; -s: skip the first START cases
// Offscreen only. A crash is caught and ends the run with "CRASH <number> <name>" (tests/mtlref.sh goes on after it).
#include <dlfcn.h>
#include <execinfo.h>
#include <stdarg.h>
#import "mtlref.h"

id<MTLDevice> dev;
id<MTLCommandQueue> queue;
static int gStart, gNo = -1, gArgc;
static char **gArgv;
static char gName[256];

static void die(int sig)
{
	char b[400];
	int n = snprintf(b, sizeof b, "\n%s %d %s signal %d\n", sig == SIGALRM ? "HANG" : "CRASH", gNo, gName, sig);
	write(1, b, n);
	void *fr[24];
	backtrace_symbols_fd(fr, backtrace(fr, 24), 2);
	_exit(42);
}

BOOL begin(const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	char name[256];
	vsnprintf(name, sizeof name, fmt, ap);
	va_end(ap);
	gNo++;
	if (gNo < gStart) return NO;
	BOOL want = gArgc == 0;
	for (int i = 0; i < gArgc; i++) want |= strncmp(name, gArgv[i], strlen(gArgv[i])) == 0;
	if (!want) return NO;
	strcpy(gName, name);
	alarm(60);
	return YES;
}

void emit(const char *part, const char *type, const void *p, size_t n)
{
	const uint8_t *b = p;
	printf("%s%s%s|%s|", gName, *part ? "." : "", part, type);
	for (size_t i = 0; i < n; i++) printf("%02x", b[i]);
	printf("\n");
	fflush(stdout);
}

void note(NSString *s)
{
	printf("%s|refused|%s\n", gName, [[s ?: @"?" stringByReplacingOccurrencesOfString:@"\n" withString:@" "] substringToIndex:MIN(300, s.length ?: 1)].UTF8String);
	fflush(stdout);
}

id<MTLLibrary> lib(NSString *src)
{
	static NSMutableDictionary *cache;
	if (!cache) cache = [NSMutableDictionary dictionary];
	id<MTLLibrary> l = cache[src];
	if (l) return l;
	NSError *e = nil;
	NSString *full = [@"#include <metal_stdlib>\nusing namespace metal;\n" stringByAppendingString:src];
	l = [dev newLibraryWithSource:full options:nil error:&e];
	if (!l) { fprintf(stderr, "%s: %s\n", gName, e.localizedDescription.UTF8String); note(e.localizedDescription); return nil; }
	cache[src] = l;
	return l;
}

id<MTLComputePipelineState> kern(NSString *src, NSString *fn)
{
	static NSMutableDictionary *cache;
	if (!cache) cache = [NSMutableDictionary dictionary];
	NSString *key = [fn stringByAppendingString:src];
	id p = cache[key];
	if (p) return p == NSNull.null ? nil : p;
	NSError *e = nil;
	id<MTLFunction> f = [lib(src) newFunctionWithName:fn];
	p = f ? [dev newComputePipelineStateWithFunction:f error:&e] : nil;
	if (!p) note(e.localizedDescription ?: @"no function");
	cache[key] = p ?: NSNull.null;
	return p;
}

id<MTLBuffer> buf(const void *p, size_t n)
{
	id<MTLBuffer> b = [dev newBufferWithLength:n options:MTLResourceStorageModeShared];
	if (p) memcpy(b.contents, p, n);
	else memset(b.contents, 0, n);
	return b;
}

BOOL finish(id<MTLCommandBuffer> cb)
{
	[cb commit];
	[cb waitUntilCompleted];
	if (cb.status == MTLCommandBufferStatusCompleted) return YES;
	id<MTLCommandBuffer> empty = [queue commandBuffer]; // a lost device answers nothing any more: like a crash, the next process goes on
	[empty commit];
	[empty waitUntilCompleted];
	if (empty.status != MTLCommandBufferStatusCompleted) {
		fflush(stdout);
		printf("\nCRASH %d %s device lost\n", gNo, gName);
		fflush(stdout);
		_exit(43);
	}
	note(cb.error.localizedDescription ?: @"command buffer failed");
	return NO;
}

BOOL run1(id<MTLComputePipelineState> p, MTLSize n, NSArray *tx, NSArray *smp, NSArray *bufs)
{
	if (!p) return NO;
	id<MTLCommandBuffer> cb = [queue commandBuffer];
	id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
	[e setComputePipelineState:p];
	NSUInteger i = 0;
	for (id t in tx) [e setTexture:t == NSNull.null ? nil : t atIndex:i++];
	i = 0;
	for (id s in smp) [e setSamplerState:s atIndex:i++];
	i = 0;
	for (id b in bufs) [e setBuffer:b offset:0 atIndex:i++];
	NSUInteger tw = MIN(p.threadExecutionWidth, 32u);
	[e dispatchThreads:n threadsPerThreadgroup:n.height == 1 && n.depth == 1 ? MTLSizeMake(MIN(tw, n.width), 1, 1) : MTLSizeMake(4, 4, 1)];
	[e endEncoding];
	return finish(cb);
}

id<MTLTexture> tex(MTLTextureType t, MTLPixelFormat f, NSUInteger w, NSUInteger h, NSUInteger d, NSUInteger layers, NSUInteger mips, NSUInteger samples, MTLTextureUsage u)
{
	MTLTextureDescriptor *td = [MTLTextureDescriptor new];
	td.textureType = t;
	td.pixelFormat = f;
	td.width = w;
	td.height = h;
	td.depth = d;
	td.arrayLength = layers;
	td.mipmapLevelCount = mips;
	td.sampleCount = samples;
	td.usage = u;
	BOOL ds = f >= MTLPixelFormatDepth16Unorm && f <= MTLPixelFormatX24_Stencil8;
	td.storageMode = samples > 1 || ds ? MTLStorageModePrivate : MTLStorageModeShared;
	id<MTLTexture> r = [dev newTextureWithDescriptor:td];
	if (!r) note(@"no texture");
	return r;
}

void put(id<MTLTexture> t, NSUInteger level, NSUInteger slice, const void *p, NSUInteger row, NSUInteger image)
{
	MTLRegion r = MTLRegionMake3D(0, 0, 0, MAX(1u, t.width >> level), MAX(1u, t.height >> level), MAX(1u, t.depth >> level));
	[t replaceRegion:r mipmapLevel:level slice:slice withBytes:p bytesPerRow:row bytesPerImage:image];
}

void emitTex(const char *part, const char *type, id<MTLTexture> t, NSUInteger level, NSUInteger slice, NSUInteger bpp)
{
	if (!t) return;
	NSUInteger w = MAX(1u, t.width >> level), h = MAX(1u, t.height >> level), d = MAX(1u, t.depth >> level), row = (w * bpp + 255) & ~255ul;
	id<MTLBuffer> b = buf(NULL, row * h * d);
	id<MTLCommandBuffer> cb = [queue commandBuffer];
	id<MTLBlitCommandEncoder> e = [cb blitCommandEncoder];
	MTLBlitOption o = MTLBlitOptionNone;
	if (t.pixelFormat == MTLPixelFormatDepth32Float_Stencil8) o = bpp == 1 ? MTLBlitOptionStencilFromDepthStencil : MTLBlitOptionDepthFromDepthStencil;
	[e copyFromTexture:t sourceSlice:slice sourceLevel:level sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(w, h, d)
	          toBuffer:b destinationOffset:0 destinationBytesPerRow:row destinationBytesPerImage:row * h options:o];
	[e endEncoding];
	if (!finish(cb)) return;
	NSMutableData *m = [NSMutableData data];
	for (NSUInteger y = 0; y < h * d; y++) [m appendBytes:(uint8_t *)b.contents + y * row length:w * bpp];
	emit(part, type, m.bytes, m.length);
}

#define F(n, b, k, c, e) {MTLPixelFormat##n, #n, b, k, c, e}
const struct fmt kFmts[] = {
	F(A8Unorm, 1, 'f', 1, "u8:1"), F(R8Unorm, 1, 'f', 1, "u8:1"), F(R8Unorm_sRGB, 1, 'f', 1, "u8:1"), F(R8Snorm, 1, 'f', 1, "i8:1"),
	F(R8Uint, 1, 'u', 1, "u8"), F(R8Sint, 1, 'i', 1, "u8"), F(R16Unorm, 2, 'f', 1, "u16:1"), F(R16Snorm, 2, 'f', 1, "i16:1"),
	F(R16Uint, 2, 'u', 1, "u16"), F(R16Sint, 2, 'i', 1, "u16"), F(R16Float, 2, 'h', 1, "f16:0:0.001"),
	F(RG8Unorm, 2, 'f', 2, "u8:1"), F(RG8Unorm_sRGB, 2, 'f', 2, "u8:1"), F(RG8Snorm, 2, 'f', 2, "i8:1"), F(RG8Uint, 2, 'u', 2, "u8"), F(RG8Sint, 2, 'i', 2, "u8"),
	F(B5G6R5Unorm, 2, 'f', 3, "p565:1"), F(A1BGR5Unorm, 2, 'f', 4, "p5551:1"), F(ABGR4Unorm, 2, 'f', 4, "p4444:1"), F(BGR5A1Unorm, 2, 'f', 4, "p1555:1"),
	F(R32Uint, 4, 'u', 1, "u32"), F(R32Sint, 4, 'i', 1, "u32"), F(R32Float, 4, 's', 1, "f32:0:1e-6"),
	F(RG16Unorm, 4, 'f', 2, "u16:1"), F(RG16Snorm, 4, 'f', 2, "i16:1"), F(RG16Uint, 4, 'u', 2, "u16"), F(RG16Sint, 4, 'i', 2, "u16"), F(RG16Float, 4, 'h', 2, "f16:0:0.001"),
	F(RGBA8Unorm, 4, 'f', 4, "u8:1"), F(RGBA8Unorm_sRGB, 4, 'f', 4, "u8:1"), F(RGBA8Snorm, 4, 'f', 4, "i8:1"), F(RGBA8Uint, 4, 'u', 4, "u8"), F(RGBA8Sint, 4, 'i', 4, "u8"),
	F(BGRA8Unorm, 4, 'f', 4, "u8:1"), F(BGRA8Unorm_sRGB, 4, 'f', 4, "u8:1"),
	F(RGB10A2Unorm, 4, 'f', 4, "p10:1"), F(RGB10A2Uint, 4, 'u', 4, "p10"), F(RG11B10Float, 4, 'b', 3, "p11:1"), F(RGB9E5Float, 4, 'e', 3, "p9e5"), F(BGR10A2Unorm, 4, 'f', 4, "p10:1"),
	F(RG32Uint, 8, 'u', 2, "u32"), F(RG32Sint, 8, 'i', 2, "u32"), F(RG32Float, 8, 's', 2, "f32:0:1e-6"),
	F(RGBA16Unorm, 8, 'f', 4, "u16:1"), F(RGBA16Snorm, 8, 'f', 4, "i16:1"), F(RGBA16Uint, 8, 'u', 4, "u16"), F(RGBA16Sint, 8, 'i', 4, "u16"), F(RGBA16Float, 8, 'h', 4, "f16:0:0.001"),
	F(RGBA32Uint, 16, 'u', 4, "u32"), F(RGBA32Sint, 16, 'i', 4, "u32"), F(RGBA32Float, 16, 's', 4, "f32:0:1e-6"),
	F(BC1_RGBA, 8, 'c', 4, ""), F(BC1_RGBA_sRGB, 8, 'c', 4, ""), F(BC2_RGBA, 16, 'c', 4, ""), F(BC2_RGBA_sRGB, 16, 'c', 4, ""), F(BC3_RGBA, 16, 'c', 4, ""), F(BC3_RGBA_sRGB, 16, 'c', 4, ""),
	F(BC4_RUnorm, 8, 'c', 1, ""), F(BC4_RSnorm, 8, 'c', 1, ""), F(BC5_RGUnorm, 16, 'c', 2, ""), F(BC5_RGSnorm, 16, 'c', 2, ""),
	F(BC6H_RGBFloat, 16, 'c', 3, ""), F(BC6H_RGBUfloat, 16, 'c', 3, ""), F(BC7_RGBAUnorm, 16, 'c', 4, ""), F(BC7_RGBAUnorm_sRGB, 16, 'c', 4, ""),
};
#undef F
const int kNFmts = sizeof kFmts / sizeof *kFmts;

// deterministic texels; floats stay finite
void fillFmt(const struct fmt *f, void *p, size_t texels, uint32_t seed)
{
	uint32_t x = seed * 2654435761u + 12345;
#define R (x = x * 1664525u + 1013904223u, x >> 8)
	size_t n = texels * f->bytes;
	uint8_t *b = p;
	if (f->kind == 's') for (size_t i = 0; i < n / 4; i++) ((float *)p)[i] = (float)(R % 6000) / 1000.f - 2.f;
	else if (f->kind == 'h') for (size_t i = 0; i < n / 2; i++) ((__fp16 *)p)[i] = (__fp16)((float)(R % 6000) / 1000.f - 2.f);
	else if (f->kind == 'b') for (size_t i = 0; i < texels; i++) {
		uint32_t a = (10 + R % 8) << 6 | R % 64, g = (10 + R % 8) << 6 | R % 64, c = (10 + R % 8) << 5 | R % 32;
		((uint32_t *)p)[i] = a | g << 11 | c << 22;
	} else for (size_t i = 0; i < n; i++) b[i] = (uint8_t)R;
	if (f->f == MTLPixelFormatBC7_RGBAUnorm || f->f == MTLPixelFormatBC7_RGBAUnorm_sRGB) // the eight modes, never the reserved one
		for (size_t i = 0; i < texels; i++) b[i * 16] = (uint8_t)((b[i * 16] & ~((2u << (i % 8)) - 1)) | 1u << (i % 8));
	if (f->f == MTLPixelFormatBC6H_RGBFloat || f->f == MTLPixelFormatBC6H_RGBUfloat)
		for (size_t i = 0; i < texels; i++) { static const uint8_t m[8] = {0, 1, 2, 6, 10, 14, 3, 7}; b[i * 16] = (uint8_t)((b[i * 16] & 0xe0) | m[i % 8]); }
#undef R
}

int main(int argc, char **argv)
{
	@autoreleasepool {
		int ai = 1;
		const char *layer = NULL;
		for (; ai + 1 < argc && argv[ai][0] == '-'; ai += 2) {
			if (!strcmp(argv[ai], "-l")) layer = argv[ai + 1];
			else if (!strcmp(argv[ai], "-s")) gStart = atoi(argv[ai + 1]);
		}
		gArgc = argc - ai;
		gArgv = argv + ai;
		static const int sigs[] = {SIGSEGV, SIGBUS, SIGILL, SIGABRT, SIGTRAP, SIGFPE, SIGALRM};
		for (unsigned i = 0; i < sizeof sigs / sizeof *sigs; i++) signal(sigs[i], die);
		if (layer) {
			if (!dlopen(layer, RTLD_NOW)) { fprintf(stderr, "%s\n", dlerror()); return 1; }
			id (*init)(id, SEL, unsigned) = (void *)[NSClassFromString(@"AnaDevice") instanceMethodForSelector:@selector(initWithAcceleratorPort:)];
			dev = init([NSClassFromString(@"AnaDevice") alloc], @selector(initWithAcceleratorPort:), 0);
		} else
			dev = MTLCreateSystemDefaultDevice();
		if (!dev) { fprintf(stderr, "no Metal device\n"); return 1; }
		printf("# device %s\n", dev.name.UTF8String);
		queue = [dev newCommandQueue];
		texGroups();
		drawGroups();
		computeGroups();
		ciGroups();
		printf("# end %d\n", gNo + 1);
		return 0;
	}
}
