// SPDX-License-Identifier: MIT
// warmtest: does warm.mm note the functions that are made from constants, as CoreAnimation makes most of its own, on every way
// In a 27.3 guest, as root:
//   defaults write /Library/Preferences/net.summyt.anathema.metal PipelineRecipes warmtest; ANATHEMA_METAL=1 ./warmtest
#import <Metal/Metal.h>
#import <QuartzCore/QuartzCore.h>
#define FILE_ "/private/var/tmp/anametal-recipes.txt"

static id<MTLRenderPipelineState> pipeline(id<MTLDevice> dev, id<MTLFunction> v, id<MTLFunction> f, MTLPixelFormat fmt)
{
	MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
	d.vertexFunction = v;
	d.fragmentFunction = f;
	d.colorAttachments[0].pixelFormat = fmt;
	NSError *e;
	id<MTLRenderPipelineState> p = [dev newRenderPipelineStateWithDescriptor:d error:&e];
	if (!p) printf("no pipeline: %s\n", e.localizedDescription.UTF8String);
	return p;
}

int main()
{
	@autoreleasepool {
		id<MTLDevice> dev = MTLCreateSystemDefaultDevice();
		NSError *e;
		id<MTLLibrary> lib = [dev newLibraryWithSource:@"#include <metal_stdlib>\nusing namespace metal;\n"
		    "constant bool a [[function_constant(0)]]; constant uchar b [[function_constant(48)]]; constant uchar4 c [[function_constant(59)]]; constant float n [[function_constant(70)]]; constant bool z [[function_constant(71)]];\n"
		    "vertex float4 vs(uint i [[vertex_id]]) { return float4(i == 1 ? 3 : -1, i == 2 ? 3 : -1, 0, 1); }\n"
		    "fragment float4 fs() { return float4(a, b / 255., c.z / 255., z ? 1 : n); }" options:nil error:&e];
		if (!lib) return printf("FAIL no library: %s\n", e.localizedDescription.UTF8String), 1;
		id<MTLFunction> vs = [lib newFunctionWithName:@"vs"];
		unlink(FILE_); // the layer opens it with the first line: nothing is noted before this
		const bool a = true;
		static const uint8_t b = 7, c[4] = { 1, 2, 200, 4 };
		const float n = .5f;
		const bool zero = false;
		__block bool whole = false; // is every constant of the function set?
		MTLFunctionConstantValues *(^values)(void) = ^{
			MTLFunctionConstantValues *k = [MTLFunctionConstantValues new];
			[k setConstantValues:&a type:MTLDataTypeBool withRange:NSMakeRange(0, 1)];
			[k setConstantValue:&b type:MTLDataTypeUChar atIndex:48];
			[k setConstantValue:c type:MTLDataTypeUChar4 atIndex:59];
			[k setConstantValue:&n type:MTLDataTypeFloat withName:@"n"];
			if (whole) [k setConstantValue:&zero type:MTLDataTypeBool atIndex:71];
			return k;
		};
		const MTLPixelFormat fmt[] = { MTLPixelFormatBGRA8Unorm, MTLPixelFormatRGBA8Unorm, MTLPixelFormatRGBA16Float, MTLPixelFormatRGB10A2Unorm };
		const char *way[] = { "name", "descriptor", "name, later", "descriptor, later" };
		const char *want[] = { "vs fs[*,a:53:01,b:49:07,c:52:0102c804,n:3:0000003f] ", "vs fs[a:53:01,b:49:07,c:52:0102c804,n:3:0000003f] " };
		int bad = 0;
		for (int i = 0; i < 4; i++) @autoreleasepool {
			whole = i < 2;
			__block id<MTLFunction> f = nil;
			MTLFunctionDescriptor *d = [MTLFunctionDescriptor functionDescriptor];
			d.name = @"fs";
			d.specializedName = @"TimgXc_Isrc";
			d.constantValues = values();
			dispatch_semaphore_t s = dispatch_semaphore_create(0);
			void (^done)(id<MTLFunction>, NSError *) = ^(id<MTLFunction> g, NSError *err) { f = g; dispatch_semaphore_signal(s); };
			if (i == 0) f = [lib newFunctionWithName:@"fs" constantValues:values() error:&e];
			if (i == 1) f = [lib newFunctionWithDescriptor:d error:&e];
			if (i == 2) [lib newFunctionWithName:@"fs" constantValues:values() completionHandler:done];
			if (i == 3) [lib newFunctionWithDescriptor:d completionHandler:done];
			if (i > 1) dispatch_semaphore_wait(s, dispatch_time(DISPATCH_TIME_NOW, 20 * NSEC_PER_SEC));
			const bool made = f && pipeline(dev, vs, f, fmt[i]);
			NSString *all = [NSString stringWithContentsOfFile:@FILE_ encoding:NSUTF8StringEncoding error:nil];
			NSString *last = [all componentsSeparatedByString:@"\n"].count > 1 ? [all componentsSeparatedByString:@"\n"][[all componentsSeparatedByString:@"\n"].count - 2] : @"(nothing)";
			const bool ok = made && [last hasPrefix:@(want[i / 2])] && [last containsString:[NSString stringWithFormat:@" c 0 %lu ", (unsigned long)fmt[i]]];
			printf("%s %s: %s\n", ok ? "PASS" : "FAIL", way[i], last.UTF8String);
			bad += !ok;
		}
		return bad != 0;
	}
}
