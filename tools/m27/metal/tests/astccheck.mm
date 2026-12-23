// SPDX-License-Identifier: MIT
// astccheck.mm: our ASTC decoder (runtime/astc.cpp) against an Apple GPU's, block by block. On an Apple silicon Mac:
//   clang++ -std=c++17 -O2 -fobjc-arc tests/astccheck.mm runtime/astc.cpp -framework Foundation -framework Metal -o astccheck
//   ./astccheck [ROUNDS]     (4096 random blocks a round for each of the 14 block sizes, linear and sRGB)
// Prints a line per format and the first differing blocks; exit status 1 when any texel differs by more than one step.
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include "../runtime/astc.h"
#include <cmath>
#include <random>
#include <vector>

static const struct { int w, h, lin, srgb; } S[] = { // MTLPixelFormatASTC_*_LDR and _sRGB
	{4, 4, 204, 186}, {5, 4, 205, 187}, {5, 5, 206, 188}, {6, 5, 207, 189}, {6, 6, 208, 190}, {8, 5, 210, 192}, {8, 6, 211, 193}, {8, 8, 212, 194},
	{10, 5, 213, 195}, {10, 6, 214, 196}, {10, 8, 215, 197}, {10, 10, 216, 198}, {12, 10, 217, 199}, {12, 12, 218, 200}};

int main(int argc, char **argv)
{
	@autoreleasepool {
		const int rounds = argc > 1 ? atoi(argv[1]) : 4, N = 64;
		id<MTLDevice> dev = MTLCreateSystemDefaultDevice();
		id<MTLCommandQueue> q = [dev newCommandQueue];
		NSError *err = nil;
		id<MTLLibrary> lib = [dev newLibraryWithSource:@"#include <metal_stdlib>\nusing namespace metal;\nkernel void rd(texture2d<float> t [[texture(0)]], device float4 *o "
		                                                "[[buffer(0)]], uint2 p [[thread_position_in_grid]]) { o[p.y * t.get_width() + p.x] = t.read(p); }" options:nil error:&err];
		id<MTLComputePipelineState> pso = lib ? [dev newComputePipelineStateWithFunction:[lib newFunctionWithName:@"rd"] error:&err] : nil;
		if (!pso) { fprintf(stderr, "%s\n", err.description.UTF8String); return 2; }
		std::mt19937_64 rng(1);
		int bad = 0;
		for (int f = 0; f < 28; f++) {
			const auto &s = S[f / 2];
			const bool srgb = f & 1;
			const int W = N * s.w, H = N * s.h;
			long blocks = 0, errors = 0, off1 = 0, more = 0, shown = 0;
			double worst16 = 0; // of the linear formats: the GPU's value against the 8-bit one, in 1/255
			for (int r = 0; r < rounds; r++) {
				std::vector<uint8_t> src(N * N * 16), ours((size_t)W * H * 4);
				for (int i = 0; i < N * N; i++) {
					uint8_t *b = &src[i * 16], px[576];
					for (int tries = 0;; tries++) { // most blocks legal, some of everything
						uint64_t v[2] = {rng(), rng()};
						if (i % 8 == 1) v[0] = (v[0] & ~0x1fffull) | (rng() & 0x7ff); // one partition
						if (i % 16 == 2) v[0] = (v[0] & ~0x1ffull) | 0x1fc; // void extents, a few legal
						if (i % 32 == 2) v[0] = 0xfffffffffffffdfcull;
						memcpy(b, v, 16);
						anaAstcBlock(b, s.w, s.h, srgb, px);
						bool e = px[0] == 255 && !px[1] && px[2] == 255 && !memcmp(px, px + 4, 4) && !memcmp(px, px + 4 * (s.w * s.h - 1), 4);
						if (!e || tries > 30 || i % 16 == 5 || i % 16 == 2) { errors += e; break; }
					}
				}
				anaAstcImage(src.data(), N * 16, W, H, s.w, s.h, srgb, ours.data(), W * 4);
				MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:(MTLPixelFormat)(srgb ? s.srgb : s.lin) width:W height:H mipmapped:NO];
				id<MTLTexture> t = [dev newTextureWithDescriptor:d];
				[t replaceRegion:MTLRegionMake2D(0, 0, W, H) mipmapLevel:0 withBytes:src.data() bytesPerRow:N * 16];
				id<MTLBuffer> o = [dev newBufferWithLength:(size_t)W * H * 16 options:MTLResourceStorageModeShared];
				id<MTLCommandBuffer> cb = [q commandBuffer];
				id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
				[e setComputePipelineState:pso];
				[e setTexture:t atIndex:0];
				[e setBuffer:o offset:0 atIndex:0];
				[e dispatchThreads:MTLSizeMake(W, H, 1) threadsPerThreadgroup:MTLSizeMake(32, 8, 1)];
				[e endEncoding];
				[cb commit];
				[cb waitUntilCompleted];
				const float *g = (const float *)o.contents;
				for (int i = 0; i < N * N; i++) {
					int most = 0, at = 0;
					for (int y = 0; y < s.h; y++)
						for (int x = 0; x < s.w; x++) {
							size_t p = ((size_t)(i / N) * s.h + y) * W + (i % N) * s.w + x;
							for (int c = 0; c < 4; c++) {
								double v = g[p * 4 + c];
								if (srgb && c < 3) v = v <= 0.0031308 ? v * 12.92 : 1.055 * pow(v, 1 / 2.4) - 0.055;
								int k = std::isfinite(v) ? abs((int)lround(v * 255) - ours[p * 4 + c]) : 255;
								if (!(srgb && c < 3)) worst16 = std::max(worst16, std::fabs(v * 255 - ours[p * 4 + c]) * (k <= 1));
								if (k > most) most = k, at = (y * s.w + x) * 4 + c;
							}
						}
					blocks++;
					off1 += most == 1;
					more += most > 1;
					if (most > 1 && shown++ < 3) {
						printf("  block ");
						for (int k = 15; k >= 0; k--) printf("%02x", src[i * 16 + k]);
						size_t p = ((size_t)(i / N) * s.h + at / 4 / s.w) * W + (i % N) * s.w + at / 4 % s.w;
						printf(" texel %d,%d: gpu %.4f %.4f %.4f %.4f ours %d %d %d %d\n", at / 4 % s.w, at / 4 / s.w, g[p * 4], g[p * 4 + 1], g[p * 4 + 2], g[p * 4 + 3], ours[p * 4], ours[p * 4 + 1],
						       ours[p * 4 + 2], ours[p * 4 + 3]);
					}
				}
			}
			printf("%2dx%-2d %-6s %ld blocks (%ld of them errors): %ld by one step, %ld by more; furthest from 8 bits %.3f\n", s.w, s.h, srgb ? "sRGB" : "linear", blocks, errors, off1, more, worst16);
			bad += more > 0;
		}
		return bad > 0;
	}
}
