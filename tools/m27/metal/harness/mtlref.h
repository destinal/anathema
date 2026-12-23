// SPDX-License-Identifier: MIT
// mtlref.h: helpers of mtlref.m. A case computes something through the Metal API and emits its bytes under a name;
// two runs (Apple's Metal on a Mac, our layer) are compared by tests/refdiff.py.
#pragma once
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <signal.h>
#include <unistd.h>

extern id<MTLDevice> dev;
extern id<MTLCommandQueue> queue;

// begin("name"): the case is wanted (filter, restart after a crash). Everything until the next begin belongs to it
BOOL begin(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
// type: f32 f16 u8 u16 u32 i32, optionally ":TOL" (absolute; for floats a relative tolerance after a second colon)
void emit(const char *part, const char *type, const void *p, size_t bytes);
void note(NSString *s); // an error text or a refusal, compared as "refused"

id<MTLLibrary> lib(NSString *src);
id<MTLComputePipelineState> kern(NSString *src, NSString *fn);
id<MTLBuffer> buf(const void *p, size_t n);
// runs a kernel over n threads; textures at 0.., samplers at 0.., buffers at 0..
BOOL run1(id<MTLComputePipelineState> p, MTLSize n, NSArray *tex, NSArray *smp, NSArray *bufs);
id<MTLTexture> tex(MTLTextureType t, MTLPixelFormat f, NSUInteger w, NSUInteger h, NSUInteger d, NSUInteger layers, NSUInteger mips, NSUInteger samples, MTLTextureUsage u);
void put(id<MTLTexture> t, NSUInteger level, NSUInteger slice, const void *p, NSUInteger row, NSUInteger image);
BOOL finish(id<MTLCommandBuffer> cb);
// the texture's texels through a blit (works for private and multisample-resolved targets alike)
void emitTex(const char *part, const char *type, id<MTLTexture> t, NSUInteger level, NSUInteger slice, NSUInteger bpp);

struct fmt { MTLPixelFormat f; const char *name; int bytes; char kind; int ch; const char *enc; };
extern const struct fmt kFmts[];
extern const int kNFmts;
void fillFmt(const struct fmt *f, void *p, size_t texels, uint32_t seed);

void texGroups(void);
void drawGroups(void);
void computeGroups(void);
void ciGroups(void);
