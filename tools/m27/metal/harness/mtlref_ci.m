// SPDX-License-Identifier: MIT
// mtlref_ci.m: Core Image on the device under test: the filters macOS itself uses most, through its public API. A filter whose
// picture is nil, or empty where the reference has one, is what makes apps abort (Maps) and glass backgrounds come out flat.
#import <CoreImage/CoreImage.h>
#import <CoreGraphics/CoreGraphics.h>
#import <CoreVideo/CoreVideo.h>
#import "mtlref.h"

enum { W = 96, H = 64 };
static CIContext *cx;
static CGColorSpaceRef srgb;

// a smooth gradient, hard edges and transparent parts; which = 0 or 1 (the second picture of blends)
static CIImage *pic(int which)
{
	NSMutableData *d = [NSMutableData dataWithLength:W * H * 4];
	uint8_t *p = d.mutableBytes;
	for (int y = 0; y < H; y++)
		for (int x = 0; x < W; x++, p += 4) {
			int c[4] = {x * 255 / (W - 1), y * 255 / (H - 1), 255 - x * 200 / W, 255};
			if (which) { c[0] = 40 + y * 3; c[1] = (x / 12 + y / 8) % 2 * 200 + 20; c[2] = x * 2; c[3] = x > 70 ? 128 : 255; }
			else if ((x - 30) * (x - 30) + (y - 30) * (y - 30) < 200) { c[0] = 250; c[1] = 240; c[2] = 20; }
			else if (x > 60 && x < 72 && y > 10 && y < 50) { c[0] = 5; c[1] = 10; c[2] = 15; }
			for (int i = 0; i < 3; i++) p[i] = (uint8_t)(c[i] * c[3] / 255);
			p[3] = (uint8_t)c[3];
		}
	return [CIImage imageWithBitmapData:d bytesPerRow:W * 4 size:CGSizeMake(W, H) format:kCIFormatRGBA8 colorSpace:srgb];
}

static void show(const char *part, CIImage *im, CGRect r)
{
	if (!im) { note(@"no output image"); return; }
	size_t w = (size_t)r.size.width, h = (size_t)r.size.height;
	NSMutableData *d = [NSMutableData dataWithLength:w * h * 4];
	memset(d.mutableBytes, 0xa5, d.length);
	[cx render:im toBitmap:d.mutableBytes rowBytes:w * 4 bounds:r format:kCIFormatRGBA8 colorSpace:srgb];
	const uint8_t *b = d.bytes;
	size_t k = 0;
	while (k < d.length && b[k] == 0xa5) k++;
	if (k == d.length) { note(@"nothing was rendered"); return; }
	if (h < 16) { emit(part, "u8:2", d.bytes, d.length); return; }
	// every third pixel of every third row: the reference stays small, and blocks of 2, 4 and 8 are still seen at every phase
	NSMutableData *few = [NSMutableData data];
	for (size_t y = 0; y < h; y += 3)
		for (size_t x = 0; x < w; x += 3) [few appendBytes:b + (y * w + x) * 4 length:4];
	emit(part, "u8:2", few.bytes, few.length);
}

static void filter(const char *name, NSDictionary *more, CGRect r)
{
	if (!begin("ci.%s", name)) return;
	@autoreleasepool {
		@try {
			const char *dash = strchr(name, '-'); // a variant: "CIName-what"
			CIFilter *f = [CIFilter filterWithName:dash ? [[NSString alloc] initWithBytes:name length:dash - name encoding:4] : @(name)];
			if (!f) { note(@"no such filter"); return; }
			[f setDefaults];
			for (NSString *k in f.inputKeys) {
				if ([k isEqual:kCIInputImageKey]) [f setValue:pic(0) forKey:k];
				else if ([k isEqual:kCIInputBackgroundImageKey] || [k isEqual:kCIInputTargetImageKey]) [f setValue:pic(1) forKey:k];
				else if ([k isEqual:kCIInputMaskImageKey]) [f setValue:pic(1) forKey:k];
			}
			for (NSString *k in more) [f setValue:more[k] forKey:k];
			show("", f.outputImage, r);
		} @catch (NSException *e) { note(e.reason); }
	}
}

void ciGroups(void)
{
	srgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
	cx = [CIContext contextWithMTLDevice:dev options:@{kCIContextCacheIntermediates: @NO}];
	const CGRect all = CGRectMake(0, 0, W, H), one = CGRectMake(0, 0, 1, 1), out = CGRectMake(-16, -16, W + 32, H + 32);
	CIVector *ext = [CIVector vectorWithCGRect:all], *mid = [CIVector vectorWithX:48 Y:32];
	if (begin("ci.plain")) show("", pic(0), all);
	if (begin("ci.CGImage")) {
		CGImageRef g = [cx createCGImage:pic(0) fromRect:all];
		if (!g) note(@"nil"); else { show("", [CIImage imageWithCGImage:g], all); CGImageRelease(g); }
	}
	if (begin("ci.CGImage-blur")) { // as Maps' gradient does it
		CIImage *b = [[pic(0) imageByClampingToExtent] imageByApplyingGaussianBlurWithSigma:20];
		CGImageRef g = [cx createCGImage:b fromRect:all];
		if (!g) note(@"nil"); else { show("", [CIImage imageWithCGImage:g], all); CGImageRelease(g); }
	}
	if (begin("ci.CGImage-average")) {
		CGImageRef g = [cx createCGImage:[pic(0) imageByApplyingFilter:@"CIAreaAverage" withInputParameters:@{kCIInputExtentKey: ext}] fromRect:one];
		if (!g) note(@"nil"); else { show("", [CIImage imageWithCGImage:g], one); CGImageRelease(g); }
	}
	for (int k = 0; k < 2; k++) { // into textures and surfaces, the way a compositor does
		if (!begin("ci.to-%s", k ? "surface" : "texture")) continue;
		MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm width:W height:H mipmapped:NO];
		td.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite;
		CIImage *b = [[pic(0) imageByClampingToExtent] imageByApplyingGaussianBlurWithSigma:5];
		if (k) {
			CVPixelBufferRef pb = NULL;
			CVPixelBufferCreate(NULL, W, H, kCVPixelFormatType_32BGRA, (__bridge CFDictionaryRef)@{(id)kCVPixelBufferIOSurfacePropertiesKey: @{}}, &pb);
			[cx render:b toCVPixelBuffer:pb bounds:all colorSpace:srgb];
			CVPixelBufferLockBaseAddress(pb, 1);
			NSMutableData *m = [NSMutableData data];
			for (int y = 0; y < H; y++) [m appendBytes:(char *)CVPixelBufferGetBaseAddress(pb) + y * CVPixelBufferGetBytesPerRow(pb) length:W * 4];
			CVPixelBufferUnlockBaseAddress(pb, 1);
			emit("", "u8:2", m.bytes, m.length);
			CVPixelBufferRelease(pb);
			continue;
		}
		id<MTLTexture> t = [dev newTextureWithDescriptor:td];
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		[cx render:b toMTLTexture:t commandBuffer:cb bounds:all colorSpace:srgb];
		if (finish(cb)) emitTex("", "u8:2", t, 0, 0, 4);
	}
	if (begin("ci.affine")) show("", [pic(0) imageByApplyingTransform:CGAffineTransformRotate(CGAffineTransformMakeScale(0.7, 1.3), 0.3)], all);
	if (begin("ci.affine-nearest")) show("", [[pic(0) imageBySamplingNearest] imageByApplyingTransform:CGAffineTransformMakeScale(1.5, 1.5)], all);
	if (begin("ci.crop")) show("", [[pic(0) imageByCroppingToRect:CGRectMake(10, 12, 50, 30)] imageByCompositingOverImage:pic(1)], all);
	if (begin("ci.alpha")) show("", [[pic(1) imageByUnpremultiplyingAlpha] imageByPremultiplyingAlpha], all);
	if (begin("ci.linear")) show("", [[pic(0) imageByApplyingFilter:@"CISRGBToneCurveToLinear"] imageByApplyingFilter:@"CILinearToSRGBToneCurve"], all);
	if (begin("ci.clamp")) show("", [pic(0) imageByClampingToExtent], out);
	if (begin("ci.histogram")) { // computed, then drawn
		CIImage *h = [pic(0) imageByApplyingFilter:@"CIAreaHistogram" withInputParameters:@{kCIInputExtentKey: ext, @"inputCount": @64, @"inputScale": @8}];
		show("data", h, CGRectMake(0, 0, 64, 1));
		show("shown", [h imageByApplyingFilter:@"CIHistogramDisplayFilter" withInputParameters:@{@"inputHeight": @40}], CGRectMake(0, 0, 64, 40));
	}

	NSNumber *(^n)(double) = ^(double v) { return @(v); };
	for (NSNumber *r in @[@1, @3, @10, @30]) filter([NSString stringWithFormat:@"CIGaussianBlur-%@", r].UTF8String, @{kCIInputRadiusKey: r}, out);
	for (NSNumber *r in @[@3, @10, @30]) filter([NSString stringWithFormat:@"CIBoxBlur-%@", r].UTF8String, @{kCIInputRadiusKey: r}, out);
	filter("CIDiscBlur", @{kCIInputRadiusKey: @6}, all);
	filter("CIMotionBlur", @{kCIInputRadiusKey: @8, kCIInputAngleKey: @0.5}, all);
	filter("CIZoomBlur", @{kCIInputCenterKey: mid, @"inputAmount": @10}, all);
	filter("CIMedianFilter", nil, all);
	filter("CINoiseReduction", nil, all);
	filter("CIBokehBlur", @{kCIInputRadiusKey: @6}, all);
	filter("CIMaskedVariableBlur", @{kCIInputRadiusKey: @6, @"inputMask": pic(1)}, all);
	filter("CIMorphologyMaximum", @{kCIInputRadiusKey: @3}, all);
	filter("CIMorphologyMinimum", @{kCIInputRadiusKey: @3}, all);
	filter("CIMorphologyGradient", @{kCIInputRadiusKey: @3}, all);
	filter("CISharpenLuminance", @{kCIInputSharpnessKey: @1}, all);
	filter("CIUnsharpMask", @{kCIInputRadiusKey: @3, kCIInputIntensityKey: @0.8}, all);
	filter("CIConvolution3X3", @{@"inputWeights": [CIVector vectorWithString:@"[0 -1 0 -1 5 -1 0 -1 0]"]}, all);
	filter("CIEdges", @{kCIInputIntensityKey: @4}, all);
	filter("CIBloom", @{kCIInputRadiusKey: @6, kCIInputIntensityKey: @0.8}, all);
	filter("CIGloom", @{kCIInputRadiusKey: @6, kCIInputIntensityKey: @0.8}, all);

	for (const char *const *a = (const char *const[]){"Average", "Maximum", "Minimum", "MaximumAlpha", "MinimumAlpha", NULL}; *a; a++)
		filter([NSString stringWithFormat:@"CIArea%s", *a].UTF8String, @{kCIInputExtentKey: ext}, one);
	filter("CIAreaMinMax", @{kCIInputExtentKey: ext}, CGRectMake(0, 0, 2, 1));
	filter("CIAreaMinMaxRed", @{kCIInputExtentKey: ext}, one);
	filter("CIAreaHistogram", @{kCIInputExtentKey: ext, @"inputCount": @32, @"inputScale": @4}, CGRectMake(0, 0, 32, 1));
	filter("CIRowAverage", @{kCIInputExtentKey: ext}, CGRectMake(0, 0, W, 1));
	filter("CIColumnAverage", @{kCIInputExtentKey: ext}, CGRectMake(0, 0, H, 1));
	filter("CIKMeans", @{kCIInputExtentKey: ext, @"inputCount": @3, @"inputPasses": @3}, CGRectMake(0, 0, 3, 1));

	filter("CIColorControls", @{kCIInputSaturationKey: @1.8, kCIInputBrightnessKey: @0.05, kCIInputContrastKey: @1.2}, all);
	filter("CIColorMatrix", @{@"inputRVector": [CIVector vectorWithX:0.5 Y:0.2 Z:0 W:0], @"inputBiasVector": [CIVector vectorWithX:0.1 Y:0 Z:0 W:0]}, all);
	filter("CIColorClamp", @{@"inputMinComponents": [CIVector vectorWithX:0.2 Y:0.2 Z:0.2 W:0], @"inputMaxComponents": [CIVector vectorWithX:0.7 Y:0.7 Z:0.7 W:1]}, all);
	filter("CIColorPolynomial", @{@"inputRedCoefficients": [CIVector vectorWithX:0 Y:0.5 Z:0.5 W:0]}, all);
	filter("CIExposureAdjust", @{kCIInputEVKey: @0.7}, all);
	filter("CIGammaAdjust", @{@"inputPower": @1.7}, all);
	filter("CIHueAdjust", @{kCIInputAngleKey: @1}, all);
	filter("CITemperatureAndTint", @{@"inputTargetNeutral": [CIVector vectorWithX:4000 Y:0]}, all);
	filter("CIVibrance", @{@"inputAmount": @0.8}, all);
	filter("CIToneCurve", @{@"inputPoint2": [CIVector vectorWithX:0.5 Y:0.7]}, all);
	filter("CIWhitePointAdjust", @{kCIInputColorKey: [CIColor colorWithRed:0.9 green:0.8 blue:0.6]}, all);
	filter("CIHighlightShadowAdjust", @{@"inputShadowAmount": @0.6}, all);
	for (NSString *s in @[@"CIColorInvert", @"CIColorMonochrome", @"CIFalseColor", @"CIMaskToAlpha", @"CIMaximumComponent", @"CIMinimumComponent", @"CIPhotoEffectNoir",
	                      @"CIPhotoEffectChrome", @"CISepiaTone", @"CIVignette", @"CIColorPosterize", @"CIColorThreshold", @"CIColorThresholdOtsu", @"CIDither"]) filter(s.UTF8String, nil, all);
	filter("CIVignetteEffect", @{kCIInputCenterKey: mid, kCIInputRadiusKey: @30}, all);
	{
		float cube[8 * 8 * 8 * 4];
		for (int i = 0; i < 512; i++) { cube[i * 4] = (i / 64) / 7.f; cube[i * 4 + 1] = (i % 8) / 7.f; cube[i * 4 + 2] = 1 - (i / 8 % 8) / 7.f; cube[i * 4 + 3] = 1; }
		filter("CIColorCube", @{@"inputCubeDimension": @8, @"inputCubeData": [NSData dataWithBytes:cube length:sizeof cube]}, all);
	}

	for (NSString *s in [CIFilter filterNamesInCategory:kCICategoryCompositeOperation]) filter(s.UTF8String, nil, all);
	for (NSString *s in @[@"CIBlendWithAlphaMask", @"CIBlendWithMask", @"CIBlendWithRedMask"]) filter(s.UTF8String, nil, all);
	filter("CIDissolveTransition", @{kCIInputTimeKey: @0.4}, all);
	filter("CIMix", @{@"inputAmount": @0.4}, all);

	filter("CILanczosScaleTransform-down", @{kCIInputScaleKey: @0.4}, CGRectMake(0, 0, 38, 25));
	filter("CILanczosScaleTransform-up", @{kCIInputScaleKey: @1.7, kCIInputAspectRatioKey: @0.8}, CGRectMake(0, 0, 100, 80));
	filter("CIBicubicScaleTransform", @{kCIInputScaleKey: @1.7}, CGRectMake(0, 0, 100, 80));
	filter("CIEdgePreserveUpsampleFilter", @{@"inputSmallImage": [pic(1) imageByApplyingTransform:CGAffineTransformMakeScale(0.25, 0.25)]}, all);
	filter("CIAffineClamp", @{kCIInputTransformKey: [NSAffineTransform transform]}, out);
	filter("CIAffineTile", @{kCIInputTransformKey: [NSAffineTransform transform]}, out);
	filter("CIPerspectiveTransform", @{@"inputTopLeft": [CIVector vectorWithX:5 Y:60], @"inputTopRight": [CIVector vectorWithX:90 Y:50], @"inputBottomRight": [CIVector vectorWithX:80 Y:5], @"inputBottomLeft": [CIVector vectorWithX:15 Y:10]}, all);
	filter("CIBumpDistortion", @{kCIInputCenterKey: mid, kCIInputRadiusKey: @25}, all);
	filter("CIDisplacementDistortion", @{@"inputDisplacementImage": pic(1), kCIInputScaleKey: @10}, all);
	filter("CIGlassDistortion", @{@"inputTexture": pic(1), kCIInputCenterKey: mid, kCIInputScaleKey: @20}, all);
	filter("CIPixellate", @{kCIInputCenterKey: mid, kCIInputScaleKey: @7}, all);
	filter("CICrystallize", @{kCIInputCenterKey: mid, kCIInputRadiusKey: @8}, all);

	filter("CIConstantColorGenerator", @{kCIInputColorKey: [CIColor colorWithRed:0.2 green:0.5 blue:0.8 alpha:0.5]}, all);
	filter("CILinearGradient", @{@"inputPoint0": [CIVector vectorWithX:5 Y:5], @"inputPoint1": [CIVector vectorWithX:90 Y:50]}, all);
	filter("CISmoothLinearGradient", @{@"inputPoint0": [CIVector vectorWithX:5 Y:5], @"inputPoint1": [CIVector vectorWithX:90 Y:50]}, all);
	filter("CIRadialGradient", @{kCIInputCenterKey: mid, @"inputRadius0": @5, @"inputRadius1": @30}, all);
	filter("CIGaussianGradient", @{kCIInputCenterKey: mid, kCIInputRadiusKey: @30}, all);
	filter("CICheckerboardGenerator", @{kCIInputCenterKey: mid, kCIInputWidthKey: n(9.5)}, all);
	filter("CIRandomGenerator", nil, all);
	filter("CIRoundedRectangleGenerator", @{kCIInputExtentKey: [CIVector vectorWithX:10 Y:10 Z:70 W:40], kCIInputRadiusKey: @12}, all);
	filter("CIRoundedRectangleStrokeGenerator", @{kCIInputExtentKey: [CIVector vectorWithX:10 Y:10 Z:70 W:40], kCIInputRadiusKey: @12, kCIInputWidthKey: @4}, all);
}
