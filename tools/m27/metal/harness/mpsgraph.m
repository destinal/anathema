// SPDX-License-Identifier: MIT
// mpsgraph.m: MPSGraph on the default device, each result compared with the processor's.
//   mpsgraph [CASE]   conv, softmax, reduce; all without one. MPSGraph aborts the process when a pipeline is refused, so
//                     a run that ends early is a failure: the last line says how many cases ran
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#import <MetalPerformanceShaders/MetalPerformanceShaders.h>
#import <MetalPerformanceShadersGraph/MetalPerformanceShadersGraph.h>
#include <math.h>

static id<MTLDevice> dev;
static id<MTLCommandQueue> queue;
static int ran, failed;

static float noise(unsigned *s) // -1 to 1
{
	*s = *s * 1103515245u + 12345u;
	return ((*s >> 8) & 0xffff) / 32768.f - 1.f;
}

static void judge(NSString *name, const float *got, const double *want, size_t n, double rel, double abs)
{
	size_t bad = 0, first = 0;
	double worst = 0;
	for (size_t i = 0; i < n; i++) {
		const double d = fabs(got[i] - want[i]);
		if (d > worst) worst = d;
		if (!(d <= rel * fabs(want[i]) + abs) && !bad++) first = i; // (a NaN is wrong, too)
	}
	ran++, failed += bad != 0;
	printf("%s %s: %zu of %zu wrong, largest difference %.3g", bad ? "FAIL" : "PASS", name.UTF8String, bad, n, worst);
	if (bad) printf(", the first at %zu: %.9g, not %.9g", first, got[first], want[first]);
	printf("\n");
	fflush(stdout);
}

static size_t count(NSArray<NSNumber *> *shape)
{
	size_t n = 1;
	for (NSNumber *d in shape) n *= d.unsignedLongValue;
	return n;
}

static MPSGraphTensorData *data(const float *p, NSArray<NSNumber *> *shape)
{
	id<MTLBuffer> b = [dev newBufferWithBytes:p length:count(shape) * 4 options:MTLResourceStorageModeShared];
	return [[MPSGraphTensorData alloc] initWithMTLBuffer:b shape:shape dataType:MPSDataTypeFloat32];
}

// one input, some results; the graph is built by `make`
static NSArray<NSData *> *run(const float *in, NSArray<NSNumber *> *shape, NSArray<MPSGraphTensor *> * (^make)(MPSGraph *, MPSGraphTensor *))
{
	MPSGraph *g = [MPSGraph new];
	MPSGraphTensor *x = [g placeholderWithShape:shape dataType:MPSDataTypeFloat32 name:nil];
	NSArray<MPSGraphTensor *> *out = make(g, x);
	MPSGraphTensorDataDictionary *r = [g runWithMTLCommandQueue:queue feeds:@{x : data(in, shape)} targetTensors:out targetOperations:nil];
	NSMutableArray *all = [NSMutableArray array];
	for (MPSGraphTensor *t in out) {
		NSMutableData *d = [NSMutableData dataWithLength:count(r[t].shape) * 4];
		[[r[t] mpsndarray] readBytes:d.mutableBytes strideBytes:nil];
		[all addObject:d];
	}
	return all;
}

// softmax along `axis`; `scale` 60 needs the largest value taken off first, else exp overflows
static void softmax(NSArray<NSNumber *> *shape, int axis, float scale)
{
	const size_t n = count(shape), len = shape[axis].unsignedLongValue;
	size_t step = 1;
	for (NSUInteger i = axis + 1; i < shape.count; i++) step *= shape[i].unsignedLongValue;
	float *in = malloc(n * 4);
	double *want = malloc(n * 8);
	unsigned seed = 11;
	for (size_t i = 0; i < n; i++) in[i] = noise(&seed) * scale;
	for (size_t i = 0; i < n; i++) {
		if (i / step % len) continue;
		double top = -INFINITY, sum = 0;
		for (size_t k = 0; k < len; k++) top = fmax(top, in[i + k * step]);
		for (size_t k = 0; k < len; k++) sum += exp(in[i + k * step] - top);
		for (size_t k = 0; k < len; k++) want[i + k * step] = exp(in[i + k * step] - top) / sum;
	}
	NSData *got = run(in, shape, ^(MPSGraph *g, MPSGraphTensor *x) { return @[ [g softMaxWithTensor:x axis:axis name:nil] ]; })[0];
	judge([NSString stringWithFormat:@"softmax %@ axis %d, values to %g", [shape componentsJoinedByString:@"x"], axis, scale], got.bytes, want, n, 1e-4, 1e-9);
	free(in), free(want);
}

static void reduce(NSArray<NSNumber *> *shape) // over the last axis: sum, largest, smallest
{
	const size_t n = count(shape), len = shape.lastObject.unsignedLongValue, rows = n / len;
	float *in = malloc(n * 4);
	double *want[3];
	unsigned seed = 5;
	for (size_t i = 0; i < n; i++) in[i] = noise(&seed);
	for (int k = 0; k < 3; k++) want[k] = malloc(rows * 8);
	for (size_t r = 0; r < rows; r++) {
		want[0][r] = 0, want[1][r] = -INFINITY, want[2][r] = INFINITY;
		for (size_t i = r * len; i < (r + 1) * len; i++) want[0][r] += in[i], want[1][r] = fmax(want[1][r], in[i]), want[2][r] = fmin(want[2][r], in[i]);
	}
	const NSInteger axis = shape.count - 1;
	NSArray<NSData *> *got = run(in, shape, ^(MPSGraph *g, MPSGraphTensor *x) {
		return @[ [g reductionSumWithTensor:x axis:axis name:nil], [g reductionMaximumWithTensor:x axis:axis name:nil], [g reductionMinimumWithTensor:x axis:axis name:nil] ];
	});
	for (int k = 0; k < 3; k++) {
		judge([NSString stringWithFormat:@"%s of %@", k == 0 ? "sum" : k == 1 ? "largest" : "smallest", [shape componentsJoinedByString:@"x"]], got[k].bytes, want[k], rows, 0, k ? 0 : 1e-7 * len);
		free(want[k]);
	}
	free(in);
}

static void conv(void) // 3x3, 3 to 5 channels, zeros outside, and softmax over the channels of its result
{
	enum { H = 32, W = 40, CI = 3, CO = 5, K = 3 };
	float *in = malloc(H * W * CI * 4), *w = malloc(K * K * CI * CO * 4);
	double *want = calloc(H * W * CO, 8), *soft = malloc(H * W * CO * 8);
	unsigned seed = 3;
	for (int i = 0; i < H * W * CI; i++) in[i] = noise(&seed);
	for (int i = 0; i < K * K * CI * CO; i++) w[i] = noise(&seed);
	for (int y = 0; y < H; y++)
		for (int x = 0; x < W; x++) {
			double *o = want + (y * W + x) * CO, sum = 0;
			for (int ky = 0; ky < K; ky++)
				for (int kx = 0; kx < K; kx++) {
					const int yy = y + ky - 1, xx = x + kx - 1;
					if (yy < 0 || xx < 0 || yy >= H || xx >= W) continue;
					for (int i = 0; i < CI * CO; i++) o[i % CO] += (double)in[(yy * W + xx) * CI + i / CO] * w[(ky * K + kx) * CI * CO + i];
				}
			for (int c = 0; c < CO; c++) sum += exp(o[c]);
			for (int c = 0; c < CO; c++) soft[(y * W + x) * CO + c] = exp(o[c]) / sum;
		}
	NSArray<NSData *> *got = run(in, @[ @1, @(H), @(W), @(CI) ], ^(MPSGraph *g, MPSGraphTensor *x) {
		MPSGraphConvolution2DOpDescriptor *d = [MPSGraphConvolution2DOpDescriptor descriptorWithStrideInX:1 strideInY:1 dilationRateInX:1 dilationRateInY:1 groups:1
			paddingStyle:MPSGraphPaddingStyleTF_SAME dataLayout:MPSGraphTensorNamedDataLayoutNHWC weightsLayout:MPSGraphTensorNamedDataLayoutHWIO];
		MPSGraphTensor *k = [g constantWithData:[NSData dataWithBytes:w length:K * K * CI * CO * 4] shape:@[ @(K), @(K), @(CI), @(CO) ] dataType:MPSDataTypeFloat32];
		MPSGraphTensor *c = [g convolution2DWithSourceTensor:x weightsTensor:k descriptor:d name:nil];
		return @[ c, [g softMaxWithTensor:c axis:3 name:nil] ];
	});
	// MPS may work out a 3x3 convolution with fewer multiplications (Winograd), a real M5 is 1.6e-3 off
	judge(@"convolution 3x3, 3 to 5 channels", got[0].bytes, want, H * W * CO, 0, 2e-3);
	judge(@"softmax of its result", got[1].bytes, soft, H * W * CO, 4e-3, 0);
	free(in), free(w), free(want), free(soft);
}

int main(int argc, char **argv)
{
	@autoreleasepool {
		dev = MTLCreateSystemDefaultDevice();
		if (!dev) return puts("FAIL no Metal device"), 1;
		queue = [dev newCommandQueue];
		printf("device: %s\n", dev.name.UTF8String);
		const char *only = argc > 1 ? argv[1] : "";
		if (!*only || !strcmp(only, "softmax")) {
			softmax(@[ @4, @1000 ], 1, 5); // a classifier's last layer
			softmax(@[ @4, @1000 ], 1, 60);
			softmax(@[ @8, @16, @12 ], 1, 5);
			softmax(@[ @33, @7, @9 ], 0, 5);
			softmax(@[ @1, @32, @40, @5 ], 3, 5);
		}
		if (!*only || !strcmp(only, "reduce")) reduce(@[ @16, @300 ]);
		if (!*only || !strcmp(only, "conv")) conv();
		printf("%d cases, %d failed\n", ran, failed);
	}
	return !ran || failed;
}
