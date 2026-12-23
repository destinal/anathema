// SPDX-License-Identifier: MIT
// stitchtest: what [[stitchable]] functions tell about themselves (returnType, arguments), and Core Image kernels from
// source text, which read it. The expected lines are macOS 27.3's (26C62) own, on Apple's device. Without the reflection
// Core Image reads address 0 in +[CIColorKernel kernelWithString:].
#import <CoreImage/CoreImage.h>
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
@interface NSObject (AnaFunctionSPI)
- (id)returnType;
- (NSArray *)arguments;
- (id)dataTypeDescription;
- (NSString *)typeName;
@end

static NSString *type(id t)
{
	if (!t) return @"-";
	NSMutableString *s = [NSMutableString stringWithFormat:@"%lu", (unsigned long)[(MTLType *)t dataType]];
	if ([t isKindOfClass:MTLStructType.class]) {
		[s appendFormat:@" %@", [t typeName]];
		for (MTLStructMember *m in [(MTLStructType *)t members]) [s appendFormat:@" %@@%lu:%lu", m.name, (unsigned long)m.offset, (unsigned long)m.dataType];
	}
	return s;
}

// pixels may differ by one: 0.6 * 0.5 is 76.5 in 8 bits
static BOOL near(NSString *a, NSString *b)
{
	NSArray *x = [a componentsSeparatedByString:@" "], *y = [b componentsSeparatedByString:@" "];
	if (x.count != 4 || y.count != 4 || !a.integerValue) return NO;
	for (int i = 0; i < 4; i++)
		if (labs([x[i] integerValue] - [y[i] integerValue]) > 1) return NO;
	return YES;
}

static int failed, passed;
static void check(const char *what, NSString *got, NSString *want)
{
	BOOL ok = [got isEqualToString:want] || near(got, want);
	ok ? passed++ : failed++;
	printf("%s %s%s%s\n", ok ? "PASS" : "FAIL", what, ok ? "" : ": got ", ok ? "" : [NSString stringWithFormat:@"\n%@ want\n%@", got, want].UTF8String);
}

int main(void)
{
	@autoreleasepool {
		setvbuf(stdout, NULL, _IONBF, 0);
		id<MTLDevice> d = MTLCreateSystemDefaultDevice();
		if (!d) { printf("no Metal device\n"); return 2; }
		printf("device %s\n", d.name.UTF8String);
		NSString *src = @"#include <metal_stdlib>\nusing namespace metal;\nnamespace ns { struct one { float4 s; }; struct two { float4 a; float2 b; }; }\n"
			"[[stitchable]] float4 values(ns::one s, float lo, constant float4 &k, ns::two d, int n, bool q, half4 h, float3x3 m) { return s.s * lo * k + d.a * float(n) + float4(h) * m[0][0] * float(q); }\n"
			"[[stitchable]] float2 things(texture2d<float> t, sampler z, float2 p, constant float *arr, device float4 *out, uint2 g) { out[0] = t.sample(z, p); return p * arr[0] + float2(g); }\n"
			"[[stitchable]] void nothing(float x) {}\n[[visible]] half4 plain(half4 a) { return a; }\n";
		NSError *e = nil;
		id<MTLLibrary> l = [d newLibraryWithSource:src options:nil error:&e];
		if (!l) { printf("FAIL library: %s\n", e.description.UTF8String); return 1; }
		NSDictionary *want = @{
			@"values": @"6|s 29 1 ns::one s@0:6|lo 18 3|k 28 60|d 29 1 ns::two a@0:6 b@16:4|n 18 29|q 18 53|h 18 19|m 18 11",
			@"things": @"4|t 2 58|z 3 -|p 18 4|arr 28 60|out 28 60|g 18 34",
			@"nothing": @"61|x 18 3",
			@"plain": @"-"};
		for (NSString *n in @[@"values", @"things", @"nothing", @"plain"]) {
			id f = [l newFunctionWithName:n];
			NSMutableString *s = [type([f returnType]) mutableCopy];
			for (MTLArgument *a in [f arguments]) [s appendFormat:@"|%@ %ld %@", a.name, (long)a.type, type([(id)a dataTypeDescription])];
			check(n.UTF8String, s, want[n]);
		}
		// red 0.2, green 0.4, blue 0.6 in, no colour management: what each kernel must write
		CIContext *x = [CIContext contextWithMTLDevice:d options:@{kCIContextWorkingColorSpace: [NSNull null]}];
		CIImage *in = [[CIImage imageWithColor:[CIColor colorWithRed:0.2 green:0.4 blue:0.6 alpha:1]] imageByCroppingToRect:CGRectMake(0, 0, 8, 8)];
		NSString *(^px)(CIImage *) = ^(CIImage *o) {
			unsigned char p[4 * 8 * 8] = {0};
			if (!o) return @"no image";
			[x render:o toBitmap:p rowBytes:32 bounds:CGRectMake(0, 0, 8, 8) format:kCIFormatRGBA8 colorSpace:nil];
			return [NSString stringWithFormat:@"%d %d %d %d", p[4 * 27], p[4 * 27 + 1], p[4 * 27 + 2], p[4 * 27 + 3]];
		};
		CIColorKernel *c = [CIColorKernel kernelWithString:@"kernel vec4 half_(__sample s, float f) { return vec4(s.rgb * f, clamp(s.a, 0.0, 1.0)); }"];
		check("color kernel", px([c applyWithExtent:in.extent arguments:@[in, @0.5]]), @"26 51 77 255");
		CIKernel *g = [CIKernel kernelWithString:@"kernel vec4 swap_(sampler s, vec2 v) { vec4 c = sample(s, samplerCoord(s)); return vec4(c.b, c.g * v.x, c.r * v.y, 1.0); }"];
		check("general kernel", px([g applyWithExtent:in.extent roiCallback:^(int i, CGRect r) { return r; } arguments:@[in, [CIVector vectorWithX:1 Y:0.5]]]), @"153 102 26 255");
		CIWarpKernel *w = [CIWarpKernel kernelWithString:@"kernel vec2 move_(float f) { return destCoord() + vec2(f, 0.0); }"];
		check("warp kernel", px([w applyWithExtent:CGRectMake(0, 0, 8, 8) roiCallback:^(int i, CGRect r) { return CGRectInset(r, -2, -2); } inputImage:in arguments:@[@1.0]]), @"51 102 153 255");
		printf("%d passed, %d failed\n", passed, failed);
		return failed != 0;
	}
}
