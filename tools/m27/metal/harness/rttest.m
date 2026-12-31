// SPDX-License-Identifier: MIT
// rttest: the runtime conformance cases of spec 06-tests/04 (RT-1-xx) through the public Metal API, on the system
// default device. Prints one PASS/FAIL line per case with what was observed. RT-1-40, 41 and 43 run child processes
// of this binary (--child...). RT-1-41 uses the layer's test hooks (ANATHEMA_METAL_TEST_LOSE, a command buffer label
// that reports device loss; ANATHEMA_METAL_WATCHDOG_MS) instead of faulting a real GPU. 56 is T-AIR-56 (reflection).
//   rttest [CASE-NUMBER...]
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#import <QuartzCore/QuartzCore.h>
#include <stdatomic.h>
#include <crt_externs.h>
#include <mach-o/dyld.h>
#include <signal.h>
#include <fcntl.h>
#include <math.h>
#include <spawn.h>
#include <sys/mman.h>
#include <sys/wait.h>

static NSString *const kSource = @"#include <metal_stdlib>\n"
	"using namespace metal;\n"
	"kernel void mul3(device uint *out [[buffer(0)]], uint gid [[thread_position_in_grid]]) { out[gid] = gid * 3; }\n"
	"kernel void mul3_3d(device uint *out [[buffer(0)]], uint3 g [[thread_position_in_grid]], uint3 n [[threads_per_grid]]) {\n"
	"  uint i = (g.z * n.y + g.y) * n.x + g.x; out[i] = i * 3; }\n"
	"kernel void tptg(device uint4 *out [[buffer(0)]], uint2 g [[thread_position_in_grid]], uint2 t [[threads_per_threadgroup]]) {\n"
	"  out[g.y * 1024 + g.x] = uint4(t.x, t.y, g.x, g.y); }\n"
	"kernel void simdw(device uint *out [[buffer(0)]], uint w [[threads_per_simdgroup]], uint gid [[thread_position_in_grid]]) { out[gid] = w; }\n"
	"kernel void write_ind(device uint *ind [[buffer(0)]]) { ind[4] = 17; ind[5] = 3; ind[6] = 1; }\n"
	"kernel void group_ids(device atomic_uint *cnt [[buffer(0)]], device uint2 *ids [[buffer(1)]], uint2 g [[threadgroup_position_in_grid]],\n"
	"  uint l [[thread_index_in_threadgroup]]) { if (l == 0) { uint i = atomic_fetch_add_explicit(cnt, 1u, memory_order_relaxed); ids[i] = g; } }\n"
	"kernel void affine(device const uint *x [[buffer(0)]], device uint *y [[buffer(1)]], constant uint &k [[buffer(2)]], uint gid [[thread_position_in_grid]]) {\n"
	"  y[gid] = x[gid] * k + 1; }\n"
	"kernel void sum_words(device const uint *b [[buffer(0)]], device atomic_uint *s [[buffer(1)]], constant uint &n [[buffer(2)]], uint gid [[thread_position_in_grid]]) {\n"
	"  if (gid < n) atomic_fetch_add_explicit(s, b[gid], memory_order_relaxed); }\n"
	"kernel void read_nil(device const uint *b [[buffer(5)]], device uint *out [[buffer(0)]]) { out[0] = b[0] + b[7] + 1; }\n"
	"kernel void busy(device uint *out [[buffer(0)]], constant uint &iters [[buffer(1)]], uint gid [[thread_position_in_grid]]) {\n"
	"  uint x = gid; for (uint i = 0; i < iters; i++) x = x * 1664525u + 1013904223u; out[gid] = x; }\n"
	"kernel void append(device atomic_uint *cnt [[buffer(0)]], device uint *log [[buffer(1)]], constant uint &idx [[buffer(2)]]) {\n"
	"  uint i = atomic_fetch_add_explicit(cnt, 1u, memory_order_relaxed); log[i] = idx; }\n"
	"struct Odd { half d; uchar q[4]; ushort h; };\n" // a uint at an address that is only even, as in llama.cpp's q5_0 blocks
	"kernel void odd_mem(device const Odd *in [[buffer(0)]], device uint *out [[buffer(1)]], device Odd *back [[buffer(2)]], threadgroup uint *shm [[threadgroup(0)]],\n"
	"                    uint i [[thread_index_in_threadgroup]], uint gid [[thread_position_in_grid]]) {\n"
	"  threadgroup uint *two[2] = {shm, shm + 64}; two[in[gid].h & 1][i] = gid + 1; two[~in[gid].h & 1][i] = 7;\n" // pointers to threadgroup memory in an array
	"  threadgroup_barrier(mem_flags::mem_threadgroup); out[gid] = *(device const uint *)in[gid].q + two[in[gid].h & 1][i] * 3 + two[~in[gid].h & 1][i];\n"
	"  *(device uint *)back[gid].q = out[gid]; }\n"
	"kernel void brain(device const bfloat *a [[buffer(0)]], device const float *f [[buffer(1)]], device bfloat *o [[buffer(2)]], device float *g [[buffer(3)]],\n"
	"                  uint i [[thread_position_in_grid]]) {\n"
	"  bfloat x = a[i], y = bfloat(f[i]); o[i] = y; o[i + 64] = x * y + 1.5bf; o[i + 128] = as_type<bfloat>(ushort(i * 517)); o[i + 192] = bfloat(int(i) * 257);\n"
	"  g[i] = float(x); g[i + 64] = float(half(y)); bfloat4 v = bfloat4(x, y, x, y); g[i + 128] = dot(float4(v), float4(1, 2, 4, 8)); g[i + 192] = float(as_type<ushort>(-x)); g[i + 256] = float(as_type<half>(ushort(i * 37))) * 16777216.0f; }\n"
	"kernel void sg_ways(device uint *out [[buffer(0)]], constant uint &mode [[buffer(1)]], uint i [[thread_index_in_threadgroup]], uint g [[threadgroup_position_in_grid]],\n"
	"                    uint s [[simdgroup_index_in_threadgroup]], uint l [[thread_index_in_simdgroup]]) {\n"
	"  uint n = g * 4 + s, r = 0, o = (g * 128 + i) * 16; if (n == 5) return;\n" // one SIMD-group leaves early, the others go round 1 to 4 times
	"  for (uint k = 0; k <= n % 4; k++) r = r * 3 + simd_sum(i + k) + simd_shuffle_xor(i, 1 << k);\n"
	"  out[o] = r; out[o + 1] = simd_prefix_exclusive_sum(l + 1); out[o + 2] = simd_prefix_inclusive_sum(n + 1); out[o + 3] = uint(simd_prefix_exclusive_product(l < 5 ? 2.0f : 1.0f));\n"
	"  out[o + 4] = uint(ulong(simd_vote::vote_t(simd_active_threads_mask()))); out[o + 5] = simd_max(i) * 1000 + simd_min(i); out[o + 6] = simd_any(l == 31 && (n & 1)) * 2 + simd_all(l < 32 - (n & 1));\n"
	"  out[o + 7] = simd_broadcast(i, 7) * 1000 + simd_broadcast_first(i); out[o + 8] = simd_is_first(); out[o + 9] = quad_sum(i) * 2 + quad_all(i % 8 < 4); out[o + 10] = simd_shuffle_and_fill_up(i, i + 1000, 3);\n"
	"  out[o + 11] = uint(simd_sum(float(i))) + simd_xor(i * 7); out[o + 12] = simd_shuffle_down(i, 2) * (l < 30) + 1; int v = simd_min(int(l) - int(n)); out[o + 13] = uint(v);\n"
	"  if (l & 1) out[o + 14] = simd_sum(l) * 100 + simd_broadcast_first(l); out[o + 15] = 1; }\n"
	"kernel void sat(device uint4 *o [[buffer(0)]], uint i [[thread_position_in_grid]]) { uint a = i * 0x01234567u, b = i * 0x89abcdefu; ushort2 h = ushort2(a, b >> 7), k = ushort2(b, a >> 9);\n"
	"  o[i] = uint4(a > b ? a - b : 0, a > ~b ? ~0u : a + b, as_type<uint>(select(ushort2(0), h - k, h > k)), uint(clamp(int(short(h.x)) + int(short(k.x)), -32768, 32767))); }\n"
	"kernel void small_scratch(device uint *o [[buffer(0)]], constant uint &n [[buffer(1)]], uint i [[thread_position_in_grid]]) { uint a[64]; for (uint k = 0; k < 64; k++) a[k] = k * i;\n"
	"  for (uint j = 0; j < n; j++) a[(j * 7 + i) & 63] += a[(j * 13) & 63] ^ j; uint s = 0; for (uint k = 0; k < 64; k++) s = s * 31 + a[k]; o[i] = s; }\n"
	"kernel void large_scratch(device uint *o [[buffer(0)]], constant uint &n [[buffer(1)]], uint i [[thread_position_in_grid]]) { uint a[2048]; for (uint k = 0; k < 2048; k++) a[k] = k ^ i; for (uint j = 0; j < n; j++) a[(j * 7 + i) & 2047] += a[(j * 13) & 2047]; o[i] = a[i & 2047] + a[n & 2047]; }\n"
	"kernel void unal(device char *o [[buffer(0)]], device const char *a [[buffer(1)]], constant uint &off [[buffer(2)]], uint i [[thread_position_in_grid]]) { uint n = i * 100 + off;\n"
	"  *(device float4 *)(o + n) = *(device const float4 *)(a + n) * 2; *(device half4 *)(o + n + 18) = *(device const half4 *)(a + n + 18); *(device int2 *)(o + n + 28) = *(device const int2 *)(a + n + 28) + 1;\n"
	"  *(device ulong *)(o + n + 36) = *(device const ulong *)(a + n + 36) + 1; *(device float3 *)(o + n + 48) = *(device const float3 *)(a + n + 48); *(device float2x4 *)(o + n + 64) = *(device const float2x4 *)(a + n + 64); }\n"
	"kernel void inc(device uint *p [[buffer(0)]], uint gid [[thread_position_in_grid]]) { p[gid] += 1; }\n"
	"kernel void tg_initial(device uint *out [[buffer(0)]], device const uint *never [[buffer(1)]], uint l [[thread_index_in_threadgroup]]) {\n"
	"  threadgroup uint t[256]; if (l == never[0]) t[l] = 5; threadgroup_barrier(mem_flags::mem_threadgroup); out[l] = t[l]; }\n"
	"kernel void refl(device float *out [[buffer(0)]], device const float *unused_in [[buffer(1)]], constant uint &n [[buffer(2)]],\n"
	"  threadgroup float *tg [[threadgroup(0)]], uint i [[thread_position_in_grid]], uint l [[thread_index_in_threadgroup]]) {\n"
	"  tg[l] = float(n); threadgroup_barrier(mem_flags::mem_threadgroup); out[i] = tg[l ^ 1]; }\n"
	"kernel void read_addr(device const ulong *addrs [[buffer(0)]], device uint *out [[buffer(1)]], uint i [[thread_position_in_grid]]) {\n"
	"  out[i] = *(device const uint *)addrs[i]; }\n";

static id<MTLDevice> dev;
static id<MTLCommandQueue> queue;
static id<MTLLibrary> lib;
static int fails, passes;

static void result(int id, BOOL ok, NSString *fmt, ...) NS_FORMAT_FUNCTION(3, 4);
static void result(int id, BOOL ok, NSString *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	NSString *s = [[NSString alloc] initWithFormat:fmt arguments:ap];
	va_end(ap);
	printf("%s RT-1-%02d %s\n", ok ? "PASS" : "FAIL", id, s.UTF8String);
	fflush(stdout);
	if (ok) passes++; else fails++;
}

static id<MTLComputePipelineState> pso(NSString *name)
{
	static NSMutableDictionary *cache;
	if (!cache) cache = [NSMutableDictionary dictionary];
	if (cache[name]) return cache[name];
	NSError *e = nil;
	id<MTLComputePipelineState> p = [dev newComputePipelineStateWithFunction:[lib newFunctionWithName:name] error:&e];
	if (!p) printf("pipeline %s: %s\n", name.UTF8String, e.description.UTF8String);
	if (p) cache[name] = p;
	return p;
}

static id<MTLBuffer> buf(NSUInteger len) { return [dev newBufferWithLength:len options:MTLResourceStorageModeShared]; }

// one dispatch in its own command buffer, waited for
static id<MTLCommandBuffer> run1(NSString *k, NSArray *bufs, MTLSize grid, MTLSize tg, BOOL threads)
{
	id<MTLCommandBuffer> cb = [queue commandBuffer];
	id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
	[e setComputePipelineState:pso(k)];
	for (NSUInteger i = 0; i < bufs.count; i++)
		if (bufs[i] != [NSNull null]) [e setBuffer:bufs[i] offset:0 atIndex:i];
	if (threads) [e dispatchThreads:grid threadsPerThreadgroup:tg];
	else [e dispatchThreadgroups:grid threadsPerThreadgroup:tg];
	[e endEncoding];
	[cb commit];
	[cb waitUntilCompleted];
	return cb;
}

static uint32_t busyIters; // ~50 ms on one thread

static void encodeBusy(id<MTLCommandBuffer> cb, id<MTLBuffer> out, uint32_t iters)
{
	id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
	[e setComputePipelineState:pso(@"busy")];
	[e setBuffer:out offset:0 atIndex:0];
	[e setBytes:&iters length:4 atIndex:1];
	[e dispatchThreads:MTLSizeMake(1, 1, 1) threadsPerThreadgroup:MTLSizeMake(1, 1, 1)];
	[e endEncoding];
}

static double timeBusy(id<MTLBuffer> out, uint32_t iters)
{
	id<MTLCommandBuffer> cb = [queue commandBuffer];
	encodeBusy(cb, out, iters);
	CFTimeInterval start = CACurrentMediaTime();
	[cb commit];
	[cb waitUntilCompleted];
	return CACurrentMediaTime() - start;
}

static void calibrate(void)
{
	id<MTLBuffer> o = buf(64);
	(void)pso(@"busy"); // the pipeline is made before the timing
	uint32_t it = 0; // first what a command buffer takes by itself: 40 ms on the simulated VMware card, which looked like work
	double empty = 0;
	for (;;) {
		double t = 1e9;
		for (int k = 0; k < 3; k++) { // the shortest: lavapipe compiles in the first run, and a busy machine makes one long (cases 38 and 41 then got far too little work)
			double elapsed = timeBusy(o, it);
			t = MIN(t, elapsed);
		}
		if (!it) {
			empty = t;
			it = 1 << 16;
			continue;
		}
		t = MAX(t - empty, 1e-6);
		if (t > 0.02 + empty || it >= (1u << 30)) { // times 4 once more is 0: without an end on a card that does nothing
			busyIters = (uint32_t)(it * (0.05 / t));
			printf("busy kernel: %u iterations for ~50 ms, an empty command buffer %.1f ms\n", busyIters, empty * 1e3);
			return;
		}
		it *= 4;
	}
}

// a case by itself (rttest 38) calibrates here: with 0 iterations 38 and 41 fail and 24 and 31 test nothing
static uint32_t busy(void)
{
	if (!busyIters) calibrate();
	return busyIters;
}

// when the running child printed its first line: how long a process takes to start (seconds on a busy machine) is not the test
static dispatch_semaphore_t childSpoke;
static double childSpokeAt;

// runs this binary with ARGS and extra environment; its stdout; *status: wait status, -1 if killed after the timeout
static NSString *child(NSArray<NSString *> *args, NSDictionary<NSString *, NSString *> *env, double timeout, int *status, double *secs)
{
	char path[4096];
	uint32_t n = sizeof path;
	_NSGetExecutablePath(path, &n);
	int fds[2];
	pipe(fds);
	posix_spawn_file_actions_t fa;
	posix_spawn_file_actions_init(&fa);
	posix_spawn_file_actions_adddup2(&fa, fds[1], 1);
	posix_spawn_file_actions_addclose(&fa, fds[0]);
	NSMutableArray *av = [NSMutableArray arrayWithObject:@(path)];
	[av addObjectsFromArray:args];
	char *cargv[16];
	for (NSUInteger i = 0; i < av.count && i < 15; i++) cargv[i] = (char *)[av[i] UTF8String];
	cargv[MIN(av.count, 15)] = NULL;
	NSMutableArray *ev = [NSMutableArray array];
	for (char **e = *_NSGetEnviron(); *e; e++) [ev addObject:@(*e)];
	for (NSString *k in env) [ev addObject:[NSString stringWithFormat:@"%@=%@", k, env[k]]];
	char **cenv = calloc(ev.count + 1, sizeof(char *));
	for (NSUInteger i = 0; i < ev.count; i++) cenv[i] = (char *)[ev[i] UTF8String];
	pid_t pid;
	CFTimeInterval t0 = CACurrentMediaTime();
	int r = posix_spawn(&pid, path, &fa, NULL, cargv, cenv);
	close(fds[1]);
	free(cenv);
	if (r) { close(fds[0]); *status = -2; return @""; }
	NSMutableData *out = [NSMutableData data];
	fcntl(fds[0], F_SETFL, O_NONBLOCK);
	*status = -1;
	childSpokeAt = 0;
	for (;;) {
		char b[4096];
		ssize_t k;
		while ((k = read(fds[0], b, sizeof b)) > 0) [out appendBytes:b length:k];
		if (out.length && !childSpokeAt) {
			childSpokeAt = CACurrentMediaTime() - t0;
			if (childSpoke) dispatch_semaphore_signal(childSpoke);
		}
		int st;
		if (waitpid(pid, &st, WNOHANG) == pid) {
			*status = st;
			while ((k = read(fds[0], b, sizeof b)) > 0) [out appendBytes:b length:k];
			break;
		}
		if (CACurrentMediaTime() - t0 > timeout) {
			kill(pid, SIGKILL);
			waitpid(pid, &st, 0);
			break;
		}
		usleep(5000);
	}
	*secs = CACurrentMediaTime() - t0;
	close(fds[0]);
	return [[NSString alloc] initWithData:out encoding:NSUTF8StringEncoding];
}

static NSUInteger crashReports(void)
{
	NSUInteger c = 0;
	for (NSString *dir in @[@"/Library/Logs/DiagnosticReports", [NSHomeDirectory() stringByAppendingPathComponent:@"Library/Logs/DiagnosticReports"]])
		for (NSString *f in [[NSFileManager defaultManager] contentsOfDirectoryAtPath:dir error:nil])
			if ([f hasPrefix:@"rttest"]) c++;
	return c;
}

static BOOL mul3ok(void)
{
	id<MTLBuffer> o = buf(4096);
	id<MTLCommandBuffer> cb = run1(@"mul3", @[o], MTLSizeMake(1024, 1, 1), MTLSizeMake(64, 1, 1), YES);
	for (uint32_t i = 0; i < 1024; i++) if (((uint32_t *)o.contents)[i] != i * 3) return NO;
	return cb.status == MTLCommandBufferStatusCompleted;
}

// the child halves of RT-1-40/41/43; their exit status is the verdict, their stdout what they saw
static int childMain(int argc, char **argv)
{
	NSString *mode = @(argv[1]);
	if ([mode isEqualToString:@"--child40"]) { // B: decode the handle, GPU-wait for 1, then work
		NSMutableData *d = [NSMutableData data];
		const char *hex = argv[2];
		for (size_t i = 0; hex[i] && hex[i + 1]; i += 2) { unsigned v; sscanf(hex + i, "%2x", &v); uint8_t c = v; [d appendBytes:&c length:1]; }
		NSError *e = nil;
		MTLSharedEventHandle *h = [NSKeyedUnarchiver unarchivedObjectOfClass:[MTLSharedEventHandle class] fromData:d error:&e];
		id<MTLSharedEvent> ev = h ? [dev newSharedEventWithHandle:h] : nil;
		if (!ev) { printf("child: no event from the handle (%s)\n", e.description.UTF8String); return 2; }
		printf("child: event value %llu at start\n", ev.signaledValue);
		fflush(stdout);
		id<MTLBuffer> o = buf(4096);
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		[cb encodeWaitForEvent:ev value:1];
		id<MTLComputeCommandEncoder> en = [cb computeCommandEncoder];
		[en setComputePipelineState:pso(@"mul3")];
		[en setBuffer:o offset:0 atIndex:0];
		[en dispatchThreads:MTLSizeMake(1024, 1, 1) threadsPerThreadgroup:MTLSizeMake(64, 1, 1)];
		[en endEncoding];
		CFTimeInterval t0 = CACurrentMediaTime();
		[cb commit];
		[cb waitUntilCompleted];
		double ms = (CACurrentMediaTime() - t0) * 1000;
		BOOL right = YES;
		for (uint32_t i = 0; i < 1024; i++) if (((uint32_t *)o.contents)[i] != i * 3) right = NO;
		printf("child: completed after %.0f ms, status %ld, results %s, value %llu\n", ms, (long)cb.status, right ? "right" : "wrong", ev.signaledValue);
		return cb.status == MTLCommandBufferStatusCompleted && right && ev.signaledValue == 1 && ms > 300 ? 0 : 1;
	}
	if ([mode isEqualToString:@"--child41"]) { // device loss through the layer's test hook
		BOOL before = mul3ok();
		__block BOOL handler = NO;
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		cb.label = @"lose";
		[cb addCompletedHandler:^(id<MTLCommandBuffer> c) { handler = YES; }];
		id<MTLComputeCommandEncoder> en = [cb computeCommandEncoder];
		[en setComputePipelineState:pso(@"mul3")];
		[en setBuffer:buf(4096) offset:0 atIndex:0];
		[en dispatchThreads:MTLSizeMake(1024, 1, 1) threadsPerThreadgroup:MTLSizeMake(64, 1, 1)];
		[en endEncoding];
		[cb commit];
		[cb waitUntilCompleted];
		id<MTLCommandBuffer> later = [queue commandBuffer];
		[later commit];
		[later waitUntilCompleted];
		printf("child: before %d; lost: status %ld code %ld handler %d; later: status %ld\n", before, (long)cb.status, (long)cb.error.code,
		       handler, (long)later.status);
		return before && cb.status == MTLCommandBufferStatusError && cb.error.code == MTLCommandBufferErrorInternal && handler &&
		               later.status == MTLCommandBufferStatusError ? 0 : 1;
	}
	if ([mode isEqualToString:@"--child45"]) { // the driver cut a command buffer off, never ran one, lost the device after one (test hook)
		NSArray<NSString *> *names = @[@"before", @"cut", @"after", @"cut-never", @"between", @"cut-lost", @"late", @"empty"];
		const BOOL good[] = {YES, NO, YES, NO, YES, YES, NO, NO};
		BOOL ok = mul3ok();
		id<MTLSharedEvent> ev = [dev newSharedEvent];
		for (NSUInteger i = 0; i < names.count; i++) {
			__block MTLCommandBufferStatus told = MTLCommandBufferStatusNotEnqueued;
			dispatch_semaphore_t handler = dispatch_semaphore_create(0);
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			cb.label = names[i];
			[cb addCompletedHandler:^(id<MTLCommandBuffer> c) { told = c.status; dispatch_semaphore_signal(handler); }];
			const BOOL work = i + 1 < names.count; // the last one carries nothing at all
			if (work) {
				id<MTLComputeCommandEncoder> en = [cb computeCommandEncoder];
				[en setComputePipelineState:pso(@"mul3")];
				[en setBuffer:buf(4096) offset:0 atIndex:0];
				[en dispatchThreads:MTLSizeMake(1024, 1, 1) threadsPerThreadgroup:MTLSizeMake(64, 1, 1)];
				[en endEncoding];
				[cb encodeSignalEvent:ev value:i + 1];
			}
			[cb commit];
			[cb waitUntilCompleted];
			BOOL called = !dispatch_semaphore_wait(handler, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC));
			BOOL right = called && told == cb.status && (!work || ev.signaledValue == i + 1) &&
			             (good[i] ? cb.status == MTLCommandBufferStatusCompleted && !cb.error
			                      : cb.status == MTLCommandBufferStatusError && [cb.error.domain isEqualToString:MTLCommandBufferErrorDomain]);
			ok = ok && right;
			printf("%s: status %ld code %ld%s; ", [names[i] UTF8String], (long)cb.status, (long)cb.error.code, right ? "" : " WRONG");
		}
		printf("\n");
		return ok ? 0 : 1;
	}
	if ([mode isEqualToString:@"--child41w"]) { // the watchdog (ANATHEMA_METAL_WATCHDOG_MS from the parent)
		uint32_t iters = (uint32_t)strtoul(argv[2], NULL, 10);
		__block BOOL handler = NO;
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		[cb addCompletedHandler:^(id<MTLCommandBuffer> c) { handler = YES; }];
		encodeBusy(cb, buf(64), iters);
		CFTimeInterval t0 = CACurrentMediaTime();
		[cb commit];
		[cb waitUntilCompleted];
		double ms = (CACurrentMediaTime() - t0) * 1000;
		id<MTLCommandBuffer> later = [queue commandBuffer];
		[later commit];
		[later waitUntilCompleted];
		printf("child: watchdog after %.0f ms: status %ld code %ld handler %d; later: status %ld\n", ms, (long)cb.status,
		       (long)cb.error.code, handler, (long)later.status);
		// a timeout ends that command buffer only: work after the slow one gets through, and its results are right
		id<MTLBuffer> out = buf(4096);
		id<MTLCommandBuffer> work = [queue commandBuffer];
		id<MTLBlitCommandEncoder> be = [work blitCommandEncoder];
		[be fillBuffer:out range:NSMakeRange(0, 4096) value:0x5a];
		[be endEncoding];
		[work commit];
		[work waitUntilCompleted];
		const uint8_t *o = out.contents;
		printf("child: work after it: status %ld, byte %02x\n", (long)work.status, o[4095]);
		return cb.status == MTLCommandBufferStatusError && cb.error.code == MTLCommandBufferErrorTimeout && handler &&
		               work.status == MTLCommandBufferStatusCompleted && o[0] == 0x5a && o[4095] == 0x5a ? 0 : 1;
	}
	if ([mode isEqualToString:@"--child43"] || [mode isEqualToString:@"--child43s"]) { // GPU work in flight, then exit at once
		uint32_t iters = (uint32_t)strtoul(argv[2], NULL, 10);
		id<MTLCommandBuffer> first = [queue commandBuffer]; // lavapipe compiles at the first use, with an LLVM of its own that is destroyed at exit
		encodeBusy(first, buf(64), 1);
		[first commit];
		[first waitUntilCompleted];
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		encodeBusy(cb, buf(64), iters);
		[cb commit];
		printf("child: committed, exiting\n");
		fflush(stdout);
		exit(0);
	}
	if ([mode isEqualToString:@"--child43b"]) // the next process
		return mul3ok() ? 0 : 1;
	printf("unknown child mode %s\n", argv[1]);
	return 3;
}

static BOOL want(NSSet *only, int n) { return !only.count || [only containsObject:@(n)]; }

// work that ends while the process is in its exit handlers: this one is registered before Metal is loaded, so it runs last,
// after the static objects of every library are gone
static void lastHandler(void) { usleep(1500000); }

int main(int argc, char **argv)
{
	if (argc > 1 && !strcmp(argv[1], "--child43s")) atexit(lastHandler);
	@autoreleasepool {
		NSMutableSet *only = [NSMutableSet set];
		for (int i = 1; i < argc; i++) [only addObject:@(atoi(argv[i]))];
		dev = MTLCreateSystemDefaultDevice();
		if (!dev) { printf("FAIL no device\n"); return 100; }
		queue = [dev newCommandQueue];
		NSError *e = nil;
		MTLCompileOptions *co = [MTLCompileOptions new];
		co.mathMode = MTLMathModeSafe;
		lib = [dev newLibraryWithSource:kSource options:co error:&e];
		if (!lib) { printf("FAIL library: %s\n", e.description.UTF8String); return 100; }
		if (argc > 1 && !strncmp(argv[1], "--child", 7))
			return childMain(argc, argv);
		printf("device %s\n", dev.name.UTF8String);

		if (want(only, 1)) {
			id<MTLDevice> d2 = MTLCreateSystemDefaultDevice();
			NSArray *all = MTLCopyAllDevices();
			NSUInteger same = 0;
			for (id<MTLDevice> d in all) if (d == dev) same++;
			result(1, d2 == dev && same == 1 && dev.registryID && dev.name.length, @"same object %d, in all devices %lu time(s) of %lu, registryID 0x%llx, name '%@'",
			       d2 == dev, (unsigned long)same, (unsigned long)all.count, dev.registryID, dev.name);
		}
		if (want(only, 2)) {
			MTLSize m = dev.maxThreadsPerThreadgroup;
			NSUInteger tgm = dev.maxThreadgroupMemoryLength;
			result(2, m.width >= 256 && tgm >= 16384 && tgm <= 32768 && tgm % 16 == 0 && dev.maxBufferLength && dev.recommendedMaxWorkingSetSize,
			       @"maxThreads %lux%lux%lu tgmem %lu maxBuffer %lu unified %d workingSet %llu", (unsigned long)m.width, (unsigned long)m.height,
			       (unsigned long)m.depth, (unsigned long)tgm, (unsigned long)dev.maxBufferLength, dev.hasUnifiedMemory, dev.recommendedMaxWorkingSetSize);
		}
		if (want(only, 3)) {
			NSMutableString *s = [NSMutableString string];
			int fam[] = {1001, 1002, 1003, 1004, 1005, 1006, 1007, 1008, 1009, 1010, 1011, 2001, 2002, 3001, 3002, 3003, 5001, 5002};
			BOOL ok = YES;
			for (int i = 0; i < 18; i++) {
				BOOL y = [dev supportsFamily:(MTLGPUFamily)fam[i]];
				if (y) [s appendFormat:@"%d ", fam[i]];
				if (fam[i] == 5002 && y) ok = NO;
				if (fam[i] >= 1001 && fam[i] <= 1011 && y) ok = NO; // option (a): no Apple families
			}
			result(3, ok && [dev supportsFamily:MTLGPUFamilyMac2], @"YES for: %@", s);
		}
		if (want(only, 4)) {
			id<MTLBuffer> b = buf(4096);
			const uint8_t *p = b.contents;
			BOOL zero = YES;
			for (int i = 0; i < 4096; i++) if (p[i]) zero = NO;
			result(4, p && zero && b.contents == p, @"contents %p, zero %d", p, zero);
		}
		if (want(only, 5)) {
			id<MTLBuffer> pv = [dev newBufferWithLength:1 << 20 options:MTLResourceStorageModePrivate];
			id<MTLBuffer> sh = buf(1 << 20);
			memset(sh.contents, 0x77, 1 << 20);
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			id<MTLBlitCommandEncoder> bl = [cb blitCommandEncoder];
			[bl copyFromBuffer:pv sourceOffset:0 toBuffer:sh destinationOffset:0 size:1 << 20];
			[bl endEncoding];
			[cb commit];
			[cb waitUntilCompleted];
			const uint8_t *p = sh.contents;
			long nz = 0;
			for (int i = 0; i < (1 << 20); i++) if (p[i]) nz++;
			result(5, pv && pv.contents == NULL && nz == 0, @"private contents %p, non-zero bytes after copy %ld", pv.contents, nz);
		}
		if (want(only, 6)) {
			uint8_t pat[3072];
			for (int i = 0; i < 3072; i++) pat[i] = (uint8_t)(i * 7 + 1);
			id<MTLBuffer> b = [dev newBufferWithBytes:pat length:3072 options:MTLResourceStorageModeShared];
			result(6, !memcmp(b.contents, pat, 3072), @"pattern intact");
		}
		if (want(only, 7)) {
			NSMutableArray *bs = [NSMutableArray array];
			BOOL ok = YES;
			uint64_t lo[100], hi[100];
			for (int i = 0; i < 100; i++) {
				NSUInteger len = 1 + arc4random_uniform(1 << 20);
				id<MTLBuffer> b = buf(len);
				*(uint32_t *)b.contents = 0x1000 + i;
				[bs addObject:b];
				lo[i] = b.gpuAddress;
				hi[i] = b.gpuAddress + len;
				if (!b.gpuAddress || b.gpuAddress % 16) ok = NO;
			}
			for (int i = 0; i < 100 && ok; i++)
				for (int j = 0; j < i; j++)
					if (lo[i] < hi[j] && lo[j] < hi[i]) ok = NO;
			id<MTLBuffer> addrs = buf(800), out = buf(400);
			for (int i = 0; i < 100; i++) ((uint64_t *)addrs.contents)[i] = lo[i];
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			id<MTLComputeCommandEncoder> en = [cb computeCommandEncoder];
			[en setComputePipelineState:pso(@"read_addr")];
			[en setBuffer:addrs offset:0 atIndex:0];
			[en setBuffer:out offset:0 atIndex:1];
			for (id<MTLBuffer> b in bs) [en useResource:b usage:MTLResourceUsageRead];
			[en dispatchThreads:MTLSizeMake(100, 1, 1) threadsPerThreadgroup:MTLSizeMake(64, 1, 1)];
			[en endEncoding];
			[cb commit];
			[cb waitUntilCompleted];
			int bad = 0;
			for (int i = 0; i < 100; i++) if (((uint32_t *)out.contents)[i] != 0x1000u + i) bad++;
			result(7, ok && !bad, @"addresses aligned/disjoint %d, reads through gpuAddress wrong: %d", ok, bad);
		}
		if (want(only, 8)) {
			BOOL ok = YES;
			MTLResourceOptions cache[] = {MTLResourceCPUCacheModeDefaultCache, MTLResourceCPUCacheModeWriteCombined};
			MTLResourceOptions stor[] = {MTLResourceStorageModeShared, MTLResourceStorageModePrivate, MTLResourceStorageModeManaged};
			MTLResourceOptions haz[] = {MTLResourceHazardTrackingModeDefault, MTLResourceHazardTrackingModeUntracked, MTLResourceHazardTrackingModeTracked};
			for (int c = 0; c < 2; c++) for (int s = 0; s < 3; s++) for (int h = 0; h < 3; h++) {
				id<MTLBuffer> b = [dev newBufferWithLength:256 options:cache[c] | stor[s] | haz[h] | (1u << 24)];
				if (!b || b.storageMode != (MTLStorageMode)(stor[s] >> MTLResourceStorageModeShift) ||
				    b.cpuCacheMode != (MTLCPUCacheMode)cache[c] ||
				    b.hazardTrackingMode != (h == 0 ? MTLHazardTrackingModeTracked : (MTLHazardTrackingMode)(haz[h] >> MTLResourceHazardTrackingModeShift)))
					ok = NO;
			}
			result(8, ok, @"18 combinations with bit 24");
		}
		if (want(only, 9)) {
			size_t len = 64 * 1024;
			uint32_t *mem = mmap(NULL, len, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1, 0);
			for (int i = 0; i < (int)(len / 4); i++) mem[i] = i;
			__block int deallocs = 0;
			__block BOOL completed = NO, deallocAfter = NO;
			@autoreleasepool {
				id<MTLBuffer> b = [dev newBufferWithBytesNoCopy:mem length:len options:MTLResourceStorageModeShared deallocator:^(void *p, NSUInteger l) {
					deallocs++;
					deallocAfter = completed;
				}];
				id<MTLCommandBuffer> cb = [queue commandBuffer];
				id<MTLComputeCommandEncoder> en = [cb computeCommandEncoder];
				[en setComputePipelineState:pso(@"inc")];
				[en setBuffer:b offset:0 atIndex:0];
				[en dispatchThreads:MTLSizeMake(len / 4, 1, 1) threadsPerThreadgroup:MTLSizeMake(256, 1, 1)];
				[en endEncoding];
				[cb addCompletedHandler:^(id<MTLCommandBuffer> c) { completed = YES; }];
				[cb commit];
				[cb waitUntilCompleted];
				b = nil;
				cb = nil;
			}
			[NSThread sleepForTimeInterval:0.2];
			int bad = 0;
			for (int i = 0; i < (int)(len / 4); i++) if (mem[i] != (uint32_t)i + 1) bad++;
			result(9, !bad && deallocs == 1 && deallocAfter, @"wrong values %d, deallocator ran %d time(s), after completion %d", bad, deallocs, deallocAfter);
		}
		if (want(only, 10)) {
			id<MTLBuffer> o = buf(4 << 20);
			id<MTLCommandBuffer> cb = run1(@"mul3", @[o], MTLSizeMake(1 << 20, 1, 1), MTLSizeMake(256, 1, 1), YES);
			int bad = 0;
			for (uint32_t i = 0; i < (1u << 20); i++) if (((uint32_t *)o.contents)[i] != i * 3) bad++;
			result(10, !bad && cb.status == MTLCommandBufferStatusCompleted, @"wrong %d of 1048576", bad);
		}
		if (want(only, 11)) {
			id<MTLBuffer> o = buf(1024 * 8 * 16);
			memset(o.contents, 0xff, o.length);
			run1(@"tptg", @[o], MTLSizeMake(1000, 7, 1), MTLSizeMake(64, 4, 1), YES);
			uint32_t *v = o.contents;
			int written = 0, badT = 0;
			for (int y = 0; y < 8; y++)
				for (int x = 0; x < 1024; x++) {
					uint32_t *r = v + 4 * (y * 1024 + x);
					if (r[0] == 0xffffffff) continue;
					written++;
					uint32_t tx = x >= 960 ? 40 : 64, ty = y >= 4 ? 3 : 4;
					if (x >= 1000 || y >= 7 || r[0] != tx || r[1] != ty || r[2] != (uint32_t)x || r[3] != (uint32_t)y) badT++;
				}
			result(11, written == 7000 && !badT, @"%d entries written, %d wrong", written, badT);
		}
		if (want(only, 12)) {
			MTLSize sizes[] = {{1, 1, 1}, {32, 1, 1}, {33, 1, 1}, {80, 1, 1}, {256, 1, 1}, {1024, 1, 1}, {32, 32, 1}, {16, 8, 8}};
			NSMutableString *s = [NSMutableString string];
			BOOL ok = pso(@"mul3_3d").maxTotalThreadsPerThreadgroup >= 256;
			for (int k = 0; k < 8; k++) {
				MTLSize tg = sizes[k];
				if (tg.width * tg.height * tg.depth > pso(@"mul3_3d").maxTotalThreadsPerThreadgroup) { [s appendString:@"(skipped) "]; continue; }
				MTLSize grid = MTLSizeMake(tg.width * 3 + 1, tg.height * 2, tg.depth);
				id<MTLBuffer> o = buf(grid.width * grid.height * grid.depth * 4);
				run1(@"mul3_3d", @[o], grid, tg, YES);
				int bad = 0;
				for (NSUInteger i = 0; i < grid.width * grid.height * grid.depth; i++) if (((uint32_t *)o.contents)[i] != i * 3) bad++;
				if (bad) ok = NO;
				[s appendFormat:@"%lux%lux%lu:%d ", (unsigned long)tg.width, (unsigned long)tg.height, (unsigned long)tg.depth, bad];
			}
			result(12, ok, @"max %lu, wrong per size: %@", (unsigned long)pso(@"mul3_3d").maxTotalThreadsPerThreadgroup, s);
		}
		if (want(only, 13)) {
			id<MTLBuffer> o = buf(256);
			run1(@"simdw", @[o], MTLSizeMake(64, 1, 1), MTLSizeMake(64, 1, 1), YES);
			result(13, pso(@"simdw").threadExecutionWidth == 32 && ((uint32_t *)o.contents)[0] == 32 && ((uint32_t *)o.contents)[63] == 32,
			       @"threadExecutionWidth %lu, kernel %u", (unsigned long)pso(@"simdw").threadExecutionWidth, ((uint32_t *)o.contents)[0]);
		}
		if (want(only, 14)) {
			NSUInteger groups = 200000;
			id<MTLBuffer> o = buf(groups * 32 * 4);
			run1(@"mul3", @[o], MTLSizeMake(groups, 1, 1), MTLSizeMake(32, 1, 1), NO);
			int bad = 0;
			for (NSUInteger i = 0; i < groups * 32; i++) if (((uint32_t *)o.contents)[i] != i * 3) bad++;
			result(14, !bad, @"200000 groups, wrong %d", bad);
		}
		if (want(only, 15)) {
			id<MTLBuffer> ind = buf(64), cnt = buf(4), ids = buf(64 * 8);
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			id<MTLComputeCommandEncoder> en = [cb computeCommandEncoder];
			[en setComputePipelineState:pso(@"write_ind")];
			[en setBuffer:ind offset:0 atIndex:0];
			[en dispatchThreads:MTLSizeMake(1, 1, 1) threadsPerThreadgroup:MTLSizeMake(1, 1, 1)];
			[en setComputePipelineState:pso(@"group_ids")];
			[en setBuffer:cnt offset:0 atIndex:0];
			[en setBuffer:ids offset:0 atIndex:1];
			[en dispatchThreadgroupsWithIndirectBuffer:ind indirectBufferOffset:16 threadsPerThreadgroup:MTLSizeMake(8, 1, 1)];
			[en endEncoding];
			[cb commit];
			[cb waitUntilCompleted];
			uint32_t n = *(uint32_t *)cnt.contents;
			int seen[17][3] = {{0}}, bad = 0;
			for (uint32_t i = 0; i < n && i < 64; i++) {
				uint32_t gx = ((uint32_t *)ids.contents)[2 * i], gy = ((uint32_t *)ids.contents)[2 * i + 1];
				if (gx < 17 && gy < 3) seen[gx][gy]++; else bad++;
			}
			for (int x = 0; x < 17; x++) for (int y = 0; y < 3; y++) if (seen[x][y] != 1) bad++;
			result(15, n == 51 && !bad, @"%u groups ran, %d wrong", n, bad);
		}
		if (want(only, 16)) {
			int bad = 0;
			for (int rep = 0; rep < 1000 && !bad; rep++) {
				uint32_t n = 1 + arc4random_uniform(4096), k1 = 3, k2 = 5;
				id<MTLBuffer> x = buf(n * 4), y = buf(n * 4), z = buf(n * 4);
				for (uint32_t i = 0; i < n; i++) ((uint32_t *)x.contents)[i] = i;
				id<MTLCommandBuffer> cb = [queue commandBuffer];
				id<MTLComputeCommandEncoder> en = [cb computeCommandEncoder];
				[en setComputePipelineState:pso(@"affine")];
				[en setBuffer:x offset:0 atIndex:0]; [en setBuffer:y offset:0 atIndex:1]; [en setBytes:&k1 length:4 atIndex:2];
				[en dispatchThreads:MTLSizeMake(n, 1, 1) threadsPerThreadgroup:MTLSizeMake(64, 1, 1)];
				[en setBuffer:y offset:0 atIndex:0]; [en setBuffer:z offset:0 atIndex:1]; [en setBytes:&k2 length:4 atIndex:2];
				[en dispatchThreads:MTLSizeMake(n, 1, 1) threadsPerThreadgroup:MTLSizeMake(64, 1, 1)];
				[en setBuffer:z offset:0 atIndex:0]; [en setBuffer:x offset:0 atIndex:1]; [en setBytes:&k1 length:4 atIndex:2];
				[en dispatchThreads:MTLSizeMake(n, 1, 1) threadsPerThreadgroup:MTLSizeMake(64, 1, 1)];
				[en endEncoding];
				[cb commit];
				[cb waitUntilCompleted];
				for (uint32_t i = 0; i < n; i++) if (((uint32_t *)x.contents)[i] != ((i * 3 + 1) * 5 + 1) * 3 + 1) bad++;
			}
			result(16, !bad, @"1000 chains, wrong %d", bad);
		}
		if (want(only, 17)) {
			id<MTLBuffer> x = buf(4096), y = buf(4096), z = buf(4096), w = buf(4096);
			for (int i = 0; i < 1024; i++) ((uint32_t *)x.contents)[i] = i, ((uint32_t *)z.contents)[i] = 2 * i;
			uint32_t k = 2;
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			id<MTLComputeCommandEncoder> en = [cb computeCommandEncoderWithDispatchType:MTLDispatchTypeConcurrent];
			[en setComputePipelineState:pso(@"affine")];
			[en setBytes:&k length:4 atIndex:2];
			[en setBuffer:x offset:0 atIndex:0]; [en setBuffer:y offset:0 atIndex:1];
			[en dispatchThreads:MTLSizeMake(1024, 1, 1) threadsPerThreadgroup:MTLSizeMake(64, 1, 1)];
			[en setBuffer:z offset:0 atIndex:0]; [en setBuffer:w offset:0 atIndex:1];
			[en dispatchThreads:MTLSizeMake(1024, 1, 1) threadsPerThreadgroup:MTLSizeMake(64, 1, 1)];
			[en memoryBarrierWithScope:MTLBarrierScopeBuffers];
			[en setBuffer:y offset:0 atIndex:0]; [en setBuffer:x offset:0 atIndex:1];
			[en dispatchThreads:MTLSizeMake(1024, 1, 1) threadsPerThreadgroup:MTLSizeMake(64, 1, 1)];
			[en endEncoding];
			[cb commit];
			[cb waitUntilCompleted];
			int bad = 0;
			for (int i = 0; i < 1024; i++) if (((uint32_t *)x.contents)[i] != (uint32_t)((i * 2 + 1) * 2 + 1) || ((uint32_t *)w.contents)[i] != (uint32_t)(4 * i + 1)) bad++;
			result(17, !bad, @"wrong %d", bad);
		}
		if (want(only, 18)) {
			id<MTLBuffer> a = buf(4096), bb = buf(4096), c = buf(4096);
			for (int i = 0; i < 1024; i++) ((uint32_t *)a.contents)[i] = i;
			uint32_t k = 3;
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			id<MTLComputeCommandEncoder> en = [cb computeCommandEncoder];
			[en setComputePipelineState:pso(@"affine")];
			[en setBuffer:a offset:0 atIndex:0]; [en setBuffer:a offset:0 atIndex:1]; [en setBytes:&k length:4 atIndex:2];
			[en dispatchThreads:MTLSizeMake(1024, 1, 1) threadsPerThreadgroup:MTLSizeMake(64, 1, 1)];
			[en endEncoding];
			id<MTLBlitCommandEncoder> bl = [cb blitCommandEncoder];
			[bl copyFromBuffer:a sourceOffset:0 toBuffer:bb destinationOffset:0 size:4096];
			[bl endEncoding];
			en = [cb computeCommandEncoder];
			[en setComputePipelineState:pso(@"affine")];
			[en setBuffer:bb offset:0 atIndex:0]; [en setBuffer:c offset:0 atIndex:1]; [en setBytes:&k length:4 atIndex:2];
			[en dispatchThreads:MTLSizeMake(1024, 1, 1) threadsPerThreadgroup:MTLSizeMake(64, 1, 1)];
			[en endEncoding];
			[cb commit];
			[cb waitUntilCompleted];
			int bad = 0;
			for (int i = 0; i < 1024; i++) if (((uint32_t *)c.contents)[i] != (uint32_t)((i * 3 + 1) * 3 + 1)) bad++;
			result(18, !bad, @"wrong %d", bad);
		}
		if (want(only, 19)) {
			NSUInteger lens[] = {4, 4096, 65536, 1 << 20};
			NSMutableString *s = [NSMutableString string];
			BOOL ok = YES;
			for (int k = 0; k < 4; k++) {
				NSUInteger n = lens[k] / 4;
				uint32_t *data = malloc(lens[k]);
				uint64_t want = 0;
				for (NSUInteger i = 0; i < n; i++) { data[i] = (uint32_t)(i % 7); want += data[i]; }
				id<MTLBuffer> sum = buf(4);
				uint32_t nn = (uint32_t)n;
				id<MTLCommandBuffer> cb = [queue commandBuffer];
				id<MTLComputeCommandEncoder> en = [cb computeCommandEncoder];
				[en setComputePipelineState:pso(@"sum_words")];
				[en setBytes:data length:lens[k] atIndex:0];
				[en setBuffer:sum offset:0 atIndex:1];
				[en setBytes:&nn length:4 atIndex:2];
				[en dispatchThreads:MTLSizeMake(n, 1, 1) threadsPerThreadgroup:MTLSizeMake(64, 1, 1)];
				[en endEncoding];
				[cb commit];
				[cb waitUntilCompleted];
				uint32_t got = *(uint32_t *)sum.contents;
				if (got != (uint32_t)want) ok = NO;
				[s appendFormat:@"%lu:%u/%llu ", (unsigned long)lens[k], got, want];
				free(data);
			}
			result(19, ok, @"%@", s);
		}
		if (want(only, 20)) {
			id<MTLBuffer> o = buf(16);
			id<MTLCommandBuffer> cb = run1(@"read_nil", @[o], MTLSizeMake(1, 1, 1), MTLSizeMake(1, 1, 1), YES);
			result(20, ((uint32_t *)o.contents)[0] == 1 && cb.status == MTLCommandBufferStatusCompleted, @"read %u (want 1), status %ld",
			       ((uint32_t *)o.contents)[0] - 1, (long)cb.status);
		}
		if (want(only, 21)) {
			id<MTLBuffer> o = buf(1024), never = buf(4);
			memset(o.contents, 0xff, 1024);
			*(uint32_t *)never.contents = 0xffffffff;
			run1(@"tg_initial", @[o, never], MTLSizeMake(1, 1, 1), MTLSizeMake(256, 1, 1), NO);
			int nz = 0;
			for (int i = 0; i < 256; i++) if (((uint32_t *)o.contents)[i]) nz++;
			result(21, nz == 0, @"non-zero %d", nz);
		}
		if (want(only, 22)) {
			id<MTLBuffer> a = buf(2048), bb = buf(2048);
			for (int i = 0; i < 2048; i++) ((uint8_t *)a.contents)[i] = (uint8_t)i, ((uint8_t *)bb.contents)[i] = 0x11;
			uint8_t want[2048];
			memset(want, 0x11, 2048);
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			id<MTLBlitCommandEncoder> bl = [cb blitCommandEncoder];
			[bl copyFromBuffer:a sourceOffset:1 toBuffer:bb destinationOffset:5 size:1]; want[5] = 1;
			[bl copyFromBuffer:a sourceOffset:7 toBuffer:bb destinationOffset:11 size:3]; want[11] = 7; want[12] = 8; want[13] = 9;
			[bl copyFromBuffer:a sourceOffset:100 toBuffer:bb destinationOffset:201 size:5]; for (int i = 0; i < 5; i++) want[201 + i] = (uint8_t)(100 + i);
			[bl fillBuffer:bb range:NSMakeRange(1027, 1021) value:0xA5]; for (int i = 1027; i < 2048; i++) want[i] = 0xA5;
			[bl fillBuffer:bb range:NSMakeRange(3, 2) value:0xA5]; want[3] = want[4] = 0xA5;
			[bl fillBuffer:bb range:NSMakeRange(300, 700) value:0x5A]; for (int i = 300; i < 1000; i++) want[i] = 0x5A;
			[bl endEncoding];
			[cb commit];
			[cb waitUntilCompleted];
			int bad = 0;
			for (int i = 0; i < 2048; i++) if (((uint8_t *)bb.contents)[i] != want[i]) bad++;
			result(22, !bad, @"wrong bytes %d", bad);
		}
		calibrate();
		if (want(only, 23)) {
			id<MTLBuffer> o = buf(64);
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			encodeBusy(cb, o, busy());
			__block _Atomic int stop = 0;
			__block NSMutableArray *seen = [NSMutableArray array];
			NSThread *th = [[NSThread alloc] initWithBlock:^{
				long last = -1;
				while (!atomic_load(&stop)) {
					long s = cb.status;
					if (s != last) { @synchronized(seen) { [seen addObject:@(s)]; } last = s; }
				}
			}];
			[th start];
			[NSThread sleepForTimeInterval:0.01];
			[cb enqueue];
			[NSThread sleepForTimeInterval:0.01];
			[cb commit];
			[cb waitUntilCompleted];
			[NSThread sleepForTimeInterval:0.01];
			atomic_store(&stop, 1);
			BOOL ok = YES;
			long prev = -1;
			@synchronized(seen) {
				for (NSNumber *n in seen) { if (n.longValue < prev) ok = NO; prev = n.longValue; }
			}
			result(23, ok && prev == MTLCommandBufferStatusCompleted, @"observed %@", [seen componentsJoinedByString:@","]);
		}
		if (want(only, 24)) {
			id<MTLBuffer> o = buf(64);
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			encodeBusy(cb, o, busy() / 5);
			NSMutableArray *log = [NSMutableArray array];
			for (int i = 0; i < 3; i++) {
				[cb addScheduledHandler:^(id<MTLCommandBuffer> c) { @synchronized(log) { [log addObject:[NSString stringWithFormat:@"s%d:%ld", i, (long)c.status]]; } }];
				[cb addCompletedHandler:^(id<MTLCommandBuffer> c) { @synchronized(log) { [log addObject:[NSString stringWithFormat:@"c%d:%ld", i, (long)c.status]]; } }];
			}
			[cb commit];
			[cb waitUntilCompleted];
			NSString *s = [log componentsJoinedByString:@" "];
			BOOL ok = log.count == 6;
			for (int i = 0; i < 6 && ok; i++) {
				NSString *e = log[i];
				ok = [e hasPrefix:[NSString stringWithFormat:@"%c%d", i < 3 ? 's' : 'c', i % 3]] &&
				     (i < 3 ? [e substringFromIndex:3].intValue >= 3 : [e substringFromIndex:3].intValue == 4);
			}
			result(24, ok, @"%@", s);
		}
		if (want(only, 25)) {
			id<MTLBuffer> cnt = buf(4), log = buf(400);
			NSMutableArray *order = [NSMutableArray array];
			id<MTLCommandBuffer> last = nil;
			for (uint32_t i = 0; i < 50; i++) {
				id<MTLCommandBuffer> cb = [queue commandBuffer];
				id<MTLComputeCommandEncoder> en = [cb computeCommandEncoder];
				[en setComputePipelineState:pso(@"append")];
				[en setBuffer:cnt offset:0 atIndex:0]; [en setBuffer:log offset:0 atIndex:1]; [en setBytes:&i length:4 atIndex:2];
				[en dispatchThreads:MTLSizeMake(1, 1, 1) threadsPerThreadgroup:MTLSizeMake(1, 1, 1)];
				[en endEncoding];
				[cb addCompletedHandler:^(id<MTLCommandBuffer> c) { @synchronized(order) { [order addObject:@(i)]; } }];
				[cb commit];
				last = cb;
			}
			[last waitUntilCompleted];
			int bad = 0;
			for (uint32_t i = 0; i < 50; i++) if (((uint32_t *)log.contents)[i] != i || [order[i] unsignedIntValue] != i) bad++;
			result(25, !bad && order.count == 50, @"out of order %d", bad);
		}
		if (want(only, 26)) {
			id<MTLBuffer> cnt = buf(4), log = buf(64);
			id<MTLCommandBuffer> A = [queue commandBuffer], B = [queue commandBuffer];
			NSMutableArray *order = [NSMutableArray array];
			uint32_t ia = 1, ib = 2;
			for (int k = 0; k < 2; k++) {
				id<MTLCommandBuffer> cb = k ? B : A;
				id<MTLComputeCommandEncoder> en = [cb computeCommandEncoder];
				[en setComputePipelineState:pso(@"append")];
				[en setBuffer:cnt offset:0 atIndex:0]; [en setBuffer:log offset:0 atIndex:1]; [en setBytes:k ? &ib : &ia length:4 atIndex:2];
				[en dispatchThreads:MTLSizeMake(1, 1, 1) threadsPerThreadgroup:MTLSizeMake(1, 1, 1)];
				[en endEncoding];
				[cb addCompletedHandler:^(id<MTLCommandBuffer> c) { @synchronized(order) { [order addObject:k ? @"B" : @"A"]; } }];
			}
			[A enqueue];
			[B enqueue];
			[B commit];
			[NSThread sleepForTimeInterval:0.02];
			[A commit];
			[B waitUntilCompleted];
			uint32_t *l = log.contents;
			result(26, l[0] == 1 && l[1] == 2 && [[order componentsJoinedByString:@""] isEqualToString:@"AB"], @"GPU order %u,%u handlers %@",
			       l[0], l[1], [order componentsJoinedByString:@""]);
		}
		if (want(only, 27)) {
			__block BOOL flag = NO;
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			encodeBusy(cb, buf(64), 1000);
			[cb addCompletedHandler:^(id<MTLCommandBuffer> c) { [NSThread sleepForTimeInterval:0.05]; flag = YES; }];
			[cb commit];
			[cb waitUntilCompleted];
			result(27, flag, @"flag set when the wait returned: %d", flag);
		}
		if (want(only, 28)) {
			__block BOOL inner = NO, made = NO;
			id<MTLCommandQueue> q2 = [dev newCommandQueue];
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			encodeBusy(cb, buf(64), 1000);
			[cb addScheduledHandler:^(id<MTLCommandBuffer> c) {
				id<MTLCommandBuffer> other = [q2 commandBuffer];
				encodeBusy(other, buf(64), 1000);
				[other commit];
				[other waitUntilCompleted];
				inner = other.status == MTLCommandBufferStatusCompleted;
			}];
			[cb addCompletedHandler:^(id<MTLCommandBuffer> c) {
				id<MTLCommandBuffer> more = [q2 commandBuffer];
				encodeBusy(more, buf(64), 1000);
				[more commit];
				made = YES;
			}];
			[cb commit];
			[cb waitUntilCompleted];
			result(28, inner && made, @"handler committed and waited %d, completed handler committed %d", inner, made);
		}
		if (want(only, 29)) {
			id<MTLCommandQueue> q2 = [dev newCommandQueue];
			id<MTLCommandBuffer> A = [queue commandBuffer];
			encodeBusy(A, buf(64), 1000);
			__block CFTimeInterval handlerEnd = 0;
			[A addCompletedHandler:^(id<MTLCommandBuffer> c) { [NSThread sleepForTimeInterval:0.5]; handlerEnd = CACurrentMediaTime(); }];
			[A commit];
			NSMutableArray *others = [NSMutableArray array];
			for (int i = 0; i < 4; i++) {
				id<MTLCommandBuffer> c = [q2 commandBuffer];
				encodeBusy(c, buf(64), 1000);
				[c commit];
				[others addObject:c];
			}
			CFTimeInterval doneAt = 0;
			for (id<MTLCommandBuffer> c in others) { [c waitUntilCompleted]; doneAt = CACurrentMediaTime(); }
			[A waitUntilCompleted];
			result(29, doneAt < handlerEnd - 0.2, @"others done %.0f ms before A's handler returned", (handlerEnd - doneAt) * 1e3);
		}
		if (want(only, 30)) {
			id<MTLCommandQueue> q = [dev newCommandQueueWithMaxCommandBufferCount:2];
			id<MTLCommandBuffer> c1 = [q commandBuffer], c2 = [q commandBuffer];
			(void)c2;
			__block CFTimeInterval got3 = 0;
			dispatch_semaphore_t done = dispatch_semaphore_create(0);
			dispatch_async(dispatch_get_global_queue(0, 0), ^{
				id<MTLCommandBuffer> c3 = [q commandBuffer];
				got3 = CACurrentMediaTime();
				(void)c3;
				dispatch_semaphore_signal(done);
			});
			[NSThread sleepForTimeInterval:0.1];
			BOOL blocked = got3 == 0;
			CFTimeInterval commitAt = CACurrentMediaTime();
			encodeBusy(c1, buf(64), 1000);
			[c1 commit];
			long w = dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC));
			result(30, blocked && !w && got3 >= commitAt, @"third blocked %d, unblocked after the completion %d", blocked, !w && got3 >= commitAt);
		}
		if (want(only, 31)) {
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			encodeBusy(cb, buf(64), busy() * 2 / 5);
			__block CFTimeInterval s = 0, en = 0, now = 0;
			[cb addCompletedHandler:^(id<MTLCommandBuffer> c) { s = c.GPUStartTime; en = c.GPUEndTime; now = CACurrentMediaTime(); }];
			[cb commit];
			[cb waitUntilCompleted];
			result(31, s > 0 && s <= en && en <= now && cb.kernelStartTime <= cb.kernelEndTime, @"GPU %.1f ms (start %.3f end %.3f now %.3f)",
			       (en - s) * 1e3, s, en, now);
		}
		if (want(only, 32) || want(only, 33)) {
			for (int retained = 0; retained < 2; retained++) {
				__weak id<MTLBuffer> weakB = nil;
				__block BOOL aliveAtCompletion = NO;
				id<MTLBuffer> o = buf(4096);
				id<MTLCommandBuffer> cb = retained ? [queue commandBuffer] : [queue commandBufferWithUnretainedReferences];
				@autoreleasepool {
					id<MTLBuffer> b = buf(4096);
					weakB = b;
					id<MTLComputeCommandEncoder> en = [cb computeCommandEncoder];
					[en setComputePipelineState:pso(@"mul3")];
					[en setBuffer:retained ? b : o offset:0 atIndex:0];
					[en dispatchThreads:MTLSizeMake(1024, 1, 1) threadsPerThreadgroup:MTLSizeMake(64, 1, 1)];
					[en endEncoding];
					b = nil;
				}
				__weak id<MTLBuffer> *wp = &weakB;
				[cb addCompletedHandler:^(id<MTLCommandBuffer> c) { aliveAtCompletion = *wp != nil; }];
				BOOL aliveBeforeCommit = weakB != nil;
				[cb commit];
				[cb waitUntilCompleted];
				cb = nil;
				[NSThread sleepForTimeInterval:0.05];
				if (retained)
					result(33, aliveBeforeCommit && aliveAtCompletion && weakB == nil, @"retained: alive before commit %d, at completion %d, gone after %d",
					       aliveBeforeCommit, aliveAtCompletion, weakB == nil);
				else
					result(32, !aliveBeforeCommit, @"unretained: the buffer the command buffer does not use was freed at once %d", !aliveBeforeCommit);
			}
		}
		if (want(only, 34)) {
			id<MTLCommandQueue> q1 = [dev newCommandQueue], q2 = [dev newCommandQueue];
			id<MTLFence> f = [dev newFence];
			id<MTLBuffer> x = buf(4096), y = buf(4096);
			uint32_t k = 2;
			id<MTLCommandBuffer> writer = [q1 commandBuffer], reader = [q2 commandBuffer];
			id<MTLComputeCommandEncoder> en = [writer computeCommandEncoder];
			[en setComputePipelineState:pso(@"mul3")];
			[en setBuffer:x offset:0 atIndex:0];
			[en dispatchThreads:MTLSizeMake(1024, 1, 1) threadsPerThreadgroup:MTLSizeMake(64, 1, 1)];
			[en updateFence:f];
			[en endEncoding];
			en = [reader computeCommandEncoder];
			[en waitForFence:f];
			[en setComputePipelineState:pso(@"affine")];
			[en setBuffer:x offset:0 atIndex:0]; [en setBuffer:y offset:0 atIndex:1]; [en setBytes:&k length:4 atIndex:2];
			[en dispatchThreads:MTLSizeMake(1024, 1, 1) threadsPerThreadgroup:MTLSizeMake(64, 1, 1)];
			[en endEncoding];
			[reader commit];
			[writer commit];
			[reader waitUntilCompleted];
			[writer waitUntilCompleted];
			int bad = 0;
			for (int i = 0; i < 1024; i++) if (((uint32_t *)y.contents)[i] != (uint32_t)(i * 3 * 2 + 1)) bad++;
			result(34, !bad, @"reader wrong %d (fences across queues; reader committed first)", bad);
		}
		if (want(only, 35)) {
			id<MTLCommandQueue> q1 = [dev newCommandQueue], q2 = [dev newCommandQueue];
			id<MTLEvent> ev = [dev newEvent];
			id<MTLBuffer> cnt = buf(4), log = buf(64);
			uint32_t one = 1, two = 2;
			id<MTLCommandBuffer> c1 = [q1 commandBuffer], c2 = [q2 commandBuffer];
			[c1 encodeWaitForEvent:ev value:5];
			id<MTLComputeCommandEncoder> en = [c1 computeCommandEncoder];
			[en setComputePipelineState:pso(@"append")];
			[en setBuffer:cnt offset:0 atIndex:0]; [en setBuffer:log offset:0 atIndex:1]; [en setBytes:&one length:4 atIndex:2];
			[en dispatchThreads:MTLSizeMake(1, 1, 1) threadsPerThreadgroup:MTLSizeMake(1, 1, 1)];
			[en endEncoding];
			[c1 commit];
			[NSThread sleepForTimeInterval:0.05];
			en = [c2 computeCommandEncoder];
			[en setComputePipelineState:pso(@"append")];
			[en setBuffer:cnt offset:0 atIndex:0]; [en setBuffer:log offset:0 atIndex:1]; [en setBytes:&two length:4 atIndex:2];
			[en dispatchThreads:MTLSizeMake(1, 1, 1) threadsPerThreadgroup:MTLSizeMake(1, 1, 1)];
			[en endEncoding];
			[c2 encodeSignalEvent:ev value:5];
			[c2 commit];
			[c1 waitUntilCompleted];
			uint32_t *l = log.contents;
			result(35, l[0] == 2 && l[1] == 1, @"GPU order %u,%u", l[0], l[1]);
		}
		if (want(only, 36)) {
			BOOL ok = YES;
			NSMutableString *s = [NSMutableString string];
			for (int run = 0; run < 2; run++) {
				id<MTLSharedEvent> ev = [dev newSharedEvent];
				uint64_t a = run ? 7 : 10, b = run ? 10 : 7;
				id<MTLCommandBuffer> c1 = [queue commandBuffer], c2 = [queue commandBuffer];
				encodeBusy(c1, buf(64), 1000);
				[c1 encodeSignalEvent:ev value:a];
				encodeBusy(c2, buf(64), 1000);
				[c2 encodeSignalEvent:ev value:b];
				[c1 commit];
				[c2 commit];
				[c2 waitUntilCompleted];
				[s appendFormat:@"%llu ", ev.signaledValue];
				if (ev.signaledValue != 10) ok = NO;
			}
			result(36, ok, @"final values %@", s);
		}
		if (want(only, 37)) {
			id<MTLSharedEvent> ev = [dev newSharedEvent];
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			[cb encodeWaitForEvent:ev value:3];
			encodeBusy(cb, buf(64), 1000);
			__block CFTimeInterval startAt = 0;
			[cb addScheduledHandler:^(id<MTLCommandBuffer> c) { startAt = CACurrentMediaTime(); }];
			[cb commit];
			[NSThread sleepForTimeInterval:0.1];
			CFTimeInterval setAt = CACurrentMediaTime();
			ev.signaledValue = 3;
			[cb waitUntilCompleted];
			result(37, startAt >= setAt && ev.signaledValue == 3, @"work scheduled %.1f ms after the CPU set the value", (startAt - setAt) * 1e3);
		}
		if (want(only, 38)) {
			// Case 37 just left the GPU idle. Time the actual tail workload here:
			// clocks can more than double between the initial calibration and this event.
			uint32_t tail = (uint32_t)MIN((uint64_t)busyIters * 4, (uint64_t)UINT32_MAX);
			id<MTLBuffer> scratch = buf(64);
			double first = timeBusy(scratch, tail);
			double second = timeBusy(scratch, tail);
			double elapsed = MIN(first, second);
			if (elapsed > 0 && elapsed < 0.2)
				tail = (uint32_t)MIN(tail * (0.2 / elapsed), (double)UINT32_MAX);
			id<MTLSharedEvent> ev = [dev newSharedEvent];
			MTLSharedEventListener *l = [[MTLSharedEventListener alloc] init];
			__block CFTimeInterval fired = 0, done = 0;
			[ev notifyListener:l atValue:1 block:^(id<MTLSharedEvent> e, uint64_t v) { fired = CACurrentMediaTime(); }];
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			encodeBusy(cb, buf(64), 1000);
			[cb encodeSignalEvent:ev value:1];
			encodeBusy(cb, buf(64), tail);
			[cb encodeSignalEvent:ev value:2];
			[cb addCompletedHandler:^(id<MTLCommandBuffer> c) { done = CACurrentMediaTime(); }];
			[cb commit];
			[cb waitUntilCompleted];
			result(38, fired > 0 && fired < done - 0.1, @"listener fired %.0f ms before completion (tail %u iterations, trials %.0f and %.0f ms)", (done - fired) * 1e3, tail, first * 1e3, second * 1e3);
		}
		if (want(only, 39)) {
			id<MTLSharedEvent> ev = [dev newSharedEvent];
			CFTimeInterval t0 = CACurrentMediaTime();
			BOOL r = [ev waitUntilSignaledValue:5 timeoutMS:50];
			double t = (CACurrentMediaTime() - t0) * 1e3;
			result(39, !r && t >= 45 && t < 500, @"returned %d after %.0f ms", r, t);
		}
		if (want(only, 42)) {
			NSMutableArray *bs = [NSMutableArray array];
			NSUInteger len = MIN(dev.maxBufferLength, (NSUInteger)1 << 30);
			for (int i = 0; i < 64; i++) {
				id<MTLBuffer> b = [dev newBufferWithLength:len options:MTLResourceStorageModePrivate];
				if (!b) break;
				[bs addObject:b];
			}
			NSUInteger n = bs.count;
			[bs removeAllObjects];
			id<MTLBuffer> again = [dev newBufferWithLength:len options:MTLResourceStorageModePrivate];
			result(42, n < 64 && again != nil, @"%lu buffers of %lu MiB before nil, allocation after release %d", (unsigned long)n,
			       (unsigned long)(len >> 20), again != nil);
		}
		if (want(only, 44)) {
			NSUInteger lens[] = {1, 255, 256, 257, 10000};
			BOOL ok = YES;
			for (int i = 0; i < 5; i++) {
				MTLSizeAndAlign sa = [dev heapBufferSizeAndAlignWithLength:lens[i] options:MTLResourceStorageModePrivate];
				if (sa.size != ((lens[i] + 255) & ~(NSUInteger)255) || sa.align != 256) ok = NO;
			}
			result(44, ok, @"round up to 256, align 256");
		}
		if (want(only, 40)) {
			id<MTLSharedEvent> ev = [dev newSharedEvent];
			MTLSharedEventHandle *h = [ev newSharedEventHandle];
			NSError *e = nil;
			NSData *d = h ? [NSKeyedArchiver archivedDataWithRootObject:h requiringSecureCoding:YES error:&e] : nil;
			NSMutableString *hex = [NSMutableString string];
			for (NSUInteger i = 0; i < d.length; i++) [hex appendFormat:@"%02x", ((const uint8_t *)d.bytes)[i]];
			__block int st = 0;
			__block double secs = 0;
			__block NSString *out = nil;
			dispatch_semaphore_t done = dispatch_semaphore_create(0);
			childSpoke = dispatch_semaphore_create(0);
			dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
				out = child(@[@"--child40", hex], @{}, 30, &st, &secs);
				dispatch_semaphore_signal(done);
			});
			dispatch_semaphore_wait(childSpoke, dispatch_time(DISPATCH_TIME_NOW, 30 * NSEC_PER_SEC)); // B has the event
			usleep(800 * 1000); // and waits on the GPU by now
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			[cb encodeSignalEvent:ev value:1];
			[cb commit];
			[cb waitUntilCompleted];
			dispatch_semaphore_wait(done, DISPATCH_TIME_FOREVER);
			childSpoke = nil;
			BOOL ok = h && d && WIFEXITED(st) && WEXITSTATUS(st) == 0 && ev.signaledValue == 1;
			result(40, ok, @"handle %d (%lu bytes NSSecureCoding; pipe, not XPC), A's value %llu; B: %@", h != nil, (unsigned long)d.length,
			       ev.signaledValue, [out stringByReplacingOccurrencesOfString:@"\n" withString:@" | "]);
		}
		if (want(only, 41)) {
			int st = 0, st2 = 0;
			double secs = 0, secs2 = 0;
			NSString *o1 = child(@[@"--child41"], @{@"ANATHEMA_METAL_TEST_LOSE": @"lose"}, 20, &st, &secs);
			NSString *o2 = child(@[@"--child41w", [NSString stringWithFormat:@"%u", busy() * 40]], @{@"ANATHEMA_METAL_WATCHDOG_MS": [dev.name hasPrefix:@"Processor"] ? @"80" : @"500"}, 20, &st2, &secs2); // the processor gets six times as long
			BOOL ok = WIFEXITED(st) && !WEXITSTATUS(st) && secs < 10 && WIFEXITED(st2) && !WEXITSTATUS(st2) && secs2 < 10;
			result(41, ok, @"loss (test hook): %.1f s, %@; watchdog 500 ms on a ~2 s kernel: %.1f s, %@", secs,
			       [o1 stringByReplacingOccurrencesOfString:@"\n" withString:@" "], secs2, [o2 stringByReplacingOccurrencesOfString:@"\n" withString:@" "]);
		}
		if (want(only, 45)) {
			int st = 0;
			double secs = 0;
			NSString *o = child(@[@"--child45"], @{@"ANATHEMA_METAL_TEST_CUT": @"cut"}, 30, &st, &secs);
			result(45, WIFEXITED(st) && !WEXITSTATUS(st), @"each command buffer answers for itself (test hook), %.1f s: %@", secs,
			       [o stringByReplacingOccurrencesOfString:@"\n" withString:@" "]);
		}
		if (want(only, 43)) {
			NSUInteger before = crashReports();
			int st = 0, st2 = 0;
			double secs = 0, secs2 = 0;
			NSString *o1 = child(@[@"--child43", [NSString stringWithFormat:@"%u", busy() * 40]], @{}, 30, &st, &secs);
			int st3 = 0;
			double secs3 = 0;
			(void)child(@[@"--child43s", [NSString stringWithFormat:@"%u", busy() * 10]], @{}, 30, &st3, &secs3);
			sleep(3); // crash reports are written after the fact
			double started = childSpokeAt, exitSecs = secs - started; // from "exiting" to gone
			NSUInteger after = crashReports();
			(void)child(@[@"--child43b"], @{}, 30, &st2, &secs2);
			BOOL ok = WIFEXITED(st) && !WEXITSTATUS(st) && secs < 5 && WIFEXITED(st3) && !WEXITSTATUS(st3) && after == before && WIFEXITED(st2) && !WEXITSTATUS(st2);
			result(43, ok, @"exit with ~2 s in flight: %s after %.2f s, with work that ends in the last exit handler: %s (%@), crash reports %lu -> %lu; next process %s",
			       WIFEXITED(st) ? "exited" : "killed/signalled", secs, WIFEXITED(st3) ? "exited" : "killed/signalled", [o1 stringByReplacingOccurrencesOfString:@"\n" withString:@" "],
			       (unsigned long)before, (unsigned long)after, WIFEXITED(st2) && !WEXITSTATUS(st2) ? "works" : "FAILS");
		}
		if (want(only, 60)) { // buffers over the program's own memory: pages it may only read, and both sides at work in one buffer
			const size_t len = 4 << 20, n = len / 4;
			char path[] = "/tmp/rttest60.XXXXXX";
			int fd = mkstemp(path);
			uint32_t *v = malloc(len);
			for (size_t i = 0; i < n; i++) v[i] = (uint32_t)i * 7;
			BOOL made = write(fd, v, len) == (ssize_t)len;
			close(fd);
			fd = open(path, O_RDONLY);
			unlink(path);
			uint32_t *ro = mmap(NULL, len, PROT_READ, MAP_SHARED, fd, 0), *priv = mmap(NULL, len, PROT_READ, MAP_PRIVATE, fd, 0);
			int bad[4] = {0};
			for (int k = 0; k < 2; k++) { // as llama.cpp gives its model; twice, since the first run may copy
				id<MTLBuffer> b = [dev newBufferWithBytesNoCopy:k ? priv : ro length:len options:MTLResourceStorageModeShared deallocator:nil], y = buf(len), kk = buf(4);
				*(uint32_t *)kk.contents = 5;
				for (int r = 0; r < 2; r++) {
					memset(y.contents, 0, len);
					id<MTLCommandBuffer> cb = run1(@"affine", @[b, y, kk], MTLSizeMake(n, 1, 1), MTLSizeMake(256, 1, 1), YES);
					id<MTLBuffer> want5 = buf(len);
					run1(@"affine", @[({ id<MTLBuffer> c = buf(len); memcpy(c.contents, v, len); c; }), want5, kk], MTLSizeMake(n, 1, 1), MTLSizeMake(256, 1, 1), YES);
					bad[k] += cb.status != MTLCommandBufferStatusCompleted || memcmp(y.contents, want5.contents, len) || !*(uint32_t *)((char *)y.contents + 4);
				}
			}
			// two command buffers one after the other without a wait, and the program writes to the other half meanwhile
			uint32_t *rw = mmap(NULL, len, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1, 0);
			id<MTLBuffer> b = [dev newBufferWithBytesNoCopy:rw length:len options:MTLResourceStorageModeShared deallocator:nil];
			for (int r = 0; r < 20; r++) {
				id<MTLCommandBuffer> last = nil;
				for (int c = 0; c < 4; c++) {
					id<MTLCommandBuffer> cb = last = [queue commandBuffer];
					id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
					[e setComputePipelineState:pso(@"inc")];
					[e setBuffer:b offset:0 atIndex:0];
					[e dispatchThreads:MTLSizeMake(n / 2, 1, 1) threadsPerThreadgroup:MTLSizeMake(256, 1, 1)];
					[e endEncoding];
					[cb commit];
					for (size_t i = n / 2 + c; i < n; i += 4) rw[i] = (uint32_t)(r * 4 + c);
				}
				[last waitUntilCompleted];
			}
			for (size_t i = 0; i < n / 2; i++) bad[2] += rw[i] != 80;
			for (size_t i = n / 2; i < n; i++) bad[3] += rw[i] != 76 + i % 4;
			result(60, made && !bad[0] && !bad[1] && !bad[2] && !bad[3], @"read-only pages: shared %d, private %d wrong; four command buffers in a row: %d of the GPU's, %d of the program's values wrong",
			       bad[0], bad[1], bad[2], bad[3]);
		}
		if (want(only, 61)) { // memory and types llama.cpp needs
			struct { uint16_t d; uint8_t q[4]; uint16_t h; } __attribute__((packed)) *in;
			id<MTLBuffer> a = buf(8 * 256), o = buf(4 * 256), back = buf(8 * 256);
			in = a.contents;
			for (uint32_t i = 0; i < 256; i++) { uint32_t q = i * 0x01020305u; in[i].d = 0; memcpy(in[i].q, &q, 4); in[i].h = i * 3; }
			id<MTLCommandBuffer> cb = [queue commandBuffer];
			id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
			[e setComputePipelineState:pso(@"odd_mem")];
			[e setBuffer:a offset:0 atIndex:0];
			[e setBuffer:o offset:0 atIndex:1];
			[e setBuffer:back offset:0 atIndex:2];
			[e setThreadgroupMemoryLength:512 atIndex:0];
			[e dispatchThreads:MTLSizeMake(256, 1, 1) threadsPerThreadgroup:MTLSizeMake(64, 1, 1)];
			[e endEncoding];
			[cb commit];
			[cb waitUntilCompleted];
			int bad = 0, badB = 0, small = 0;
			for (uint32_t i = 0; i < 256; i++) {
				uint32_t w = i * 0x01020305u + (i + 1) * 3 + 7, g;
				memcpy(&g, (char *)back.contents + 8 * i + 2, 4);
				bad += ((uint32_t *)o.contents)[i] != w || g != w;
			}
			id<MTLBuffer> x = buf(128), f = buf(256), bo = buf(512), g = buf(1280);
			uint16_t *xs = x.contents, *bs = bo.contents;
			float *fs = f.contents, *gs = g.contents;
			uint16_t (^brain)(float) = ^(float y) { uint32_t u; memcpy(&u, &y, 4); return (uint16_t)(isnan(y) ? u >> 16 | 0x40 : (u + 0x7fff + (u >> 16 & 1)) >> 16); };
			float (^wide)(uint16_t) = ^(uint16_t h) { uint32_t u = (uint32_t)h << 16; float y; memcpy(&y, &u, 4); return y; };
			for (uint32_t i = 0; i < 64; i++) {
				xs[i] = brain((i - 31.f) * 0.37f);
				uint32_t u = 0x3f800000 + i * 0x1357 + (i & 8 ? 0x8000 : 0);
				if (i >= 48) u = 0x40000000 + (i - 48) * 0x8000; // halfway: to the even one
				memcpy(&fs[i], &u, 4);
			}
			run1(@"brain", @[x, f, bo, g], MTLSizeMake(64, 1, 1), MTLSizeMake(32, 1, 1), YES);
			for (uint32_t i = 0; i < 64; i++) {
				float vx = wide(xs[i]), vy = wide(brain(fs[i]));
				badB += bs[i] != brain(fs[i]) || (bs[i + 64] != brain(wide(brain(vx * vy)) + 1.5f) && bs[i + 64] != brain(vx * vy + 1.5f)) || bs[i + 128] != (uint16_t)(i * 517) || bs[i + 192] != brain((float)(i * 257)) ||
				        gs[i] != vx || gs[i + 64] != (float)(__fp16)vy || fabsf(gs[i + 128] - (5 * vx + 10 * vy)) > 1e-4f || gs[i + 192] != (float)(xs[i] ^ 0x8000);
				if (i * 37 < 1024) small += gs[i + 256] != i * 37; // halves below the smallest normal one (llama.cpp's fp4 types)
			}
			result(61, !bad && !badB && !small, @"%d of 256 values at odd places wrong, %d of 64 bfloats, %d of 28 smallest halves", bad, badB, small);
		}
		if (want(only, 62)) { // SIMD-groups that go different ways in one threadgroup: each sees its own 32 lanes only
			enum { G = 6, T = 128 };
			id<MTLBuffer> o = buf(G * T * 64), m = buf(4);
			memset(o.contents, 0xff, o.length);
			run1(@"sg_ways", @[o, m], MTLSizeMake(G, 1, 1), MTLSizeMake(T, 1, 1), NO);
			int bad[16] = {0}, odd = 0;
			for (uint32_t g = 0; g < G; g++)
				for (uint32_t i = 0; i < T; i++) {
					const uint32_t *v = (uint32_t *)o.contents + (g * T + i) * 16, l = i % 32, b = i - l, n = g * 4 + i / 32, all = b * 32 + 496;
					uint32_t w[16] = {0}, x = 0;
					for (uint32_t k = 0; k <= n % 4; k++) w[0] = w[0] * 3 + all + 32 * k + (i ^ 1u << k);
					for (uint32_t k = 0; k < 32; k++) x ^= (b + k) * 7;
					w[1] = l * (l + 1) / 2; w[2] = (n + 1) * (l + 1); w[3] = 1u << MIN(l, 5u); w[4] = 0xffffffff; w[5] = (b + 31) * 1000 + b; w[6] = n & 1 ? 2 : 1;
					w[7] = (b + 7) * 1000 + b; w[8] = !l; w[9] = ((i & ~3u) * 4 + 6) * 2 + (i % 8 < 4); w[10] = l < 3 ? b + 29 + l + 1000 : i - 3; w[11] = all + x; w[12] = l < 30 ? i + 3 : 1;
					w[13] = -n; w[14] = l & 1 ? 25601 : 0xffffffff; w[15] = 1;
					for (int k = 0; k < 16; k++) if (v[k] != (n == 5 ? 0xffffffff : w[k])) k == 14 ? odd++ : bad[k]++;
				}
			NSMutableString *s = [NSMutableString string];
			int sum = 0;
			for (int k = 0; k < 16; k++) [s appendFormat:@" %d", bad[k]], sum += bad[k];
			result(62, !sum, @"wrong by function:%@; in a branch that half of the lanes take: %d of 368%@", s, odd, odd ? @" (known where SIMD-groups are emulated)" : @"");
		}
		if (want(only, 63)) { // pointers to functions as values: from a table and to the library's own, chosen, stored and handed on
			NSString *src = @"#include <metal_stdlib>\nusing namespace metal;\nusing fn_t = float(float, float); using fp_t = fn_t *;\n"
				"[[visible]] float add2(float a, float b) { return a + 2 * b; }\n[[visible]] float mul3(float a, float b) { return a * b * 3; }\n[[visible]] float sub(float a, float b) { return a - b; }\n"
				"struct Ops { fp_t f, g; int n; };\n"
				"static float fold(Ops o, float x) { for (int i = 0; i < o.n; i++) x = i & 1 ? o.g(x, i) : o.f(x, i); return x; }\n"
				"kernel void fnp(device float4 *o [[buffer(0)]], visible_function_table<fn_t> t [[buffer(1)]], uint i [[thread_position_in_grid]]) {\n"
				"  fp_t a = t[i % 3], own = i % 5 < 2 ? &sub : &add2; fp_t all[3] = {a, own, t[1]}; Ops s = {a, own, int(i % 4)};\n"
				"  o[i] = float4(fold(s, i), all[i % 3](i, 2), a == nullptr ? 100 : 200, (i & 1 ? a : own)(1, i)); }\n";
			NSError *e = nil;
			id<MTLLibrary> l = [dev newLibraryWithSource:src options:nil error:&e];
			MTLComputePipelineDescriptor *cd = [MTLComputePipelineDescriptor new];
			cd.computeFunction = [l newFunctionWithName:@"fnp"];
			MTLLinkedFunctions *lf = [MTLLinkedFunctions new];
			id<MTLFunction> f1 = [l newFunctionWithName:@"add2"], f2 = [l newFunctionWithName:@"mul3"];
			if (l) lf.functions = @[ f1, f2, [l newFunctionWithName:@"sub"] ]; // (a pointer to a visible function needs it linked, too)
			cd.linkedFunctions = lf;
			id<MTLComputePipelineState> p = l ? [dev newComputePipelineStateWithDescriptor:cd options:0 reflection:nil error:&e] : nil;
			int bad = 0;
			if (p) {
				MTLVisibleFunctionTableDescriptor *td = [MTLVisibleFunctionTableDescriptor new];
				td.functionCount = 3;
				id<MTLVisibleFunctionTable> t = [p newVisibleFunctionTableWithDescriptor:td];
				[t setFunction:[p functionHandleWithFunction:f1] atIndex:0];
				[t setFunction:[p functionHandleWithFunction:f2] atIndex:1];
				[t setFunction:[p functionHandleWithFunction:f2] atIndex:2];
				id<MTLBuffer> o = buf(64 * 16);
				id<MTLCommandBuffer> cb = [queue commandBuffer];
				id<MTLComputeCommandEncoder> en = [cb computeCommandEncoder];
				[en setComputePipelineState:p];
				[en setBuffer:o offset:0 atIndex:0];
				[en setVisibleFunctionTable:t atBufferIndex:1];
				[en dispatchThreads:MTLSizeMake(64, 1, 1) threadsPerThreadgroup:MTLSizeMake(32, 1, 1)];
				[en endEncoding];
				[cb commit];
				[cb waitUntilCompleted];
				float (^call)(int, float, float) = ^(int k, float a, float b) { return k == 0 ? a + 2 * b : k == 1 ? a * b * 3 : a - b; };
				for (int i = 0; i < 64; i++) {
					const int a = i % 3 ? 1 : 0, own = i % 5 < 2 ? 2 : 0, all[3] = {a, own, 1};
					float x = i, *g = (float *)o.contents + 4 * i;
					for (int k = 0; k < i % 4; k++) x = call(k & 1 ? own : a, x, k);
					bad += g[0] != x || g[1] != call(all[i % 3], i, 2) || g[2] != 200 || g[3] != call(i & 1 ? a : own, 1, i);
				}
			}
			result(63, p && !bad, @"%d of 64 wrong%@", bad, p ? @"" : [@", no pipeline: " stringByAppendingString:e.localizedDescription]);
		}
		if (want(only, 64)) { // a linked function that takes less than its caller hands over
			NSError *e = nil;
			id<MTLLibrary> a = [dev newLibraryWithSource:@"[[visible]] float outer(float a) { return a * a + 7; }" options:nil error:&e],
			               b = [dev newLibraryWithSource:@"[[visible]] float outer(float a, float b);\nkernel void user(device float *o [[buffer(0)]], uint i [[thread_position_in_grid]]) { o[i] = outer(i, 3 - float(i)) + 1; }" options:nil error:&e];
			MTLComputePipelineDescriptor *cd = [MTLComputePipelineDescriptor new];
			MTLLinkedFunctions *lf = [MTLLinkedFunctions new];
			if (a && b) lf.privateFunctions = @[ [a newFunctionWithName:@"outer"] ];
			cd.computeFunction = [b newFunctionWithName:@"user"];
			cd.linkedFunctions = lf;
			id<MTLComputePipelineState> p = a && b ? [dev newComputePipelineStateWithDescriptor:cd options:0 reflection:nil error:&e] : nil;
			id<MTLBuffer> o = buf(64 * 4);
			int bad = 0;
			if (p) {
				id<MTLCommandBuffer> cb = [queue commandBuffer];
				id<MTLComputeCommandEncoder> en = [cb computeCommandEncoder];
				[en setComputePipelineState:p];
				[en setBuffer:o offset:0 atIndex:0];
				[en dispatchThreads:MTLSizeMake(64, 1, 1) threadsPerThreadgroup:MTLSizeMake(32, 1, 1)];
				[en endEncoding];
				[cb commit];
				[cb waitUntilCompleted];
				for (int i = 0; i < 64; i++) bad += ((float *)o.contents)[i] != i * i + 8;
			}
			result(64, p && !bad, @"%d of 64 wrong%@", bad, p ? @"" : [@", no pipeline: " stringByAppendingString:e.localizedDescription]);
		}
		if (want(only, 65)) { // saturating arithmetic the compiler recognizes in ordinary code
			id<MTLBuffer> o = buf(1024 * 16);
			id<MTLCommandBuffer> cb = run1(@"sat", @[o], MTLSizeMake(1024, 1, 1), MTLSizeMake(64, 1, 1), YES);
			int bad = 0;
			for (uint32_t i = 0; i < 1024; i++) {
				uint32_t *v = (uint32_t *)o.contents + 4 * i, a = i * 0x01234567u, b = i * 0x89abcdefu;
				uint16_t h0 = a, h1 = b >> 7, k0 = b, k1 = a >> 9;
				int s = (int16_t)h0 + (int16_t)k0;
				bad += v[0] != (a > b ? a - b : 0) || v[1] != (a > ~b ? ~0u : a + b) || v[2] != ((h0 > k0 ? h0 - k0 : 0) | (uint32_t)(h1 > k1 ? h1 - k1 : 0) << 16) ||
				       v[3] != (uint32_t)MAX(-32768, MIN(32767, s));
			}
			result(65, !bad && cb.status == MTLCommandBufferStatusCompleted, @"%d of 1024 wrong", bad);
		}
		if (want(only, 66)) { // vectors at addresses that keep only their components' alignment: llama.cpp's norms of a view. NVIDIA's cards end the channel for it
			id<MTLBuffer> o = buf(25616), a = buf(25616), k = buf(4);
			int bad = 0, dead = 0;
			char at[97] = {0}; // which bytes of a row were ever wrong: tells the type
			memset(at, '.', 96);
			for (uint32_t off = 0; off < 16; off += 4) {
				for (int i = 0; i < 6404; i++) ((float *)a.contents)[i] = i + 1;
				memset(o.contents, 0, 25616);
				*(uint32_t *)k.contents = off;
				dead += run1(@"unal", @[o, a, k], MTLSizeMake(256, 1, 1), MTLSizeMake(64, 1, 1), YES).status != MTLCommandBufferStatusCompleted;
				for (int i = 0; i < 256; i++) {
					char w[100] = {0}, *x = (char *)a.contents + i * 100 + off, *y = (char *)o.contents + i * 100 + off;
					memcpy(w, x, 16);
					for (int j = 0; j < 4; j++) ((float *)w)[j] *= 2;
					memcpy(w + 18, x + 18, 8);
					memcpy(w + 28, x + 28, 32);
					((int *)w)[7]++, ((int *)w)[8]++;
					uint64_t l;
					memcpy(&l, x + 36, 8), l++, memcpy(w + 36, &l, 8);
					memset(w + 44, 0, 4);
					memcpy(w + 48, x + 48, 12), memcpy(w + 60, "\0\0\0", 4), memcpy(w + 64, x + 64, 32);
					bad += memcmp(w, y, 60) || memcmp(w + 64, y + 64, 32);
					for (int j = 0; j < 96; j++)
						if ((j < 60 || j >= 64) && w[j] != y[j]) at[j] = 'x';
				}
			}
			result(66, !bad && !dead, @"%d of 1024 wrong, %d of 4 command buffers failed%s%s", bad, dead, bad ? ", bytes " : "", bad ? at : "");
		}
		if (want(only, 67)) { // a kernel that needs more private memory than any before it is submitted while an earlier one still works on its own
			enum { N = 4096 };
			id<MTLBuffer> o = buf(4 * N), ref = buf(4 * N), big = buf(4 * N), n = buf(4);
			double t0 = 0;
			for (*(uint32_t *)n.contents = 1000; t0 < 0.02 && *(uint32_t *)n.contents < 1u << 26; *(uint32_t *)n.contents *= 4) { // alone: how long it takes
				double a = CACurrentMediaTime();
				run1(@"small_scratch", @[ref, n], MTLSizeMake(N, 1, 1), MTLSizeMake(64, 1, 1), YES);
				t0 = CACurrentMediaTime() - a;
			}
			run1(@"small_scratch", @[ref, n], MTLSizeMake(N, 1, 1), MTLSizeMake(64, 1, 1), YES);
			id<MTLComputePipelineState> ps[2];
			for (int k = 0; k < 2; k++) ps[k] = pso(k ? @"large_scratch" : @"small_scratch");
			id<MTLBuffer> few = buf(4);
			*(uint32_t *)few.contents = 5000;
			id<MTLCommandBuffer> cb[2];
			for (int k = 0; k < 2; k++) {
				cb[k] = [queue commandBuffer];
				id<MTLComputeCommandEncoder> c = [cb[k] computeCommandEncoder];
				[c setComputePipelineState:ps[k]];
				[c setBuffer:k ? big : o offset:0 atIndex:0];
				[c setBuffer:k ? few : n offset:0 atIndex:1];
				[c dispatchThreads:MTLSizeMake(N, 1, 1) threadsPerThreadgroup:MTLSizeMake(64, 1, 1)];
				[c endEncoding];
				[cb[k] commit];
				if (!k) usleep(5000);
			}
			for (int k = 0; k < 2; k++) [cb[k] waitUntilCompleted];
			int bad = 0, bigBad = 0;
			for (uint32_t i = 0; i < N; i++) {
				bad += ((uint32_t *)o.contents)[i] != ((uint32_t *)ref.contents)[i];
				uint32_t a[2048];
				for (uint32_t k = 0; k < 2048; k++) a[k] = k ^ i;
				for (uint32_t j = 0; j < 5000; j++) a[(j * 7 + i) & 2047] += a[(j * 13) & 2047];
				bigBad += ((uint32_t *)big.contents)[i] != a[i & 2047] + a[5000 & 2047];
			}
			result(67, !bad && !bigBad && cb[0].status == MTLCommandBufferStatusCompleted && cb[1].status == MTLCommandBufferStatusCompleted,
			       @"the small one (%.0f ms alone): %d of 4096 wrong, status %d; the large one: %d wrong, status %d", t0 * 4000, bad, (int)cb[0].status, bigBad, (int)cb[1].status);
		}
		if (want(only, 68)) { // barycentric coordinates: offered (Blender crashes at its start without them) and right, with a varying and the primitive id
			NSError *e = nil;
			id<MTLLibrary> l = [dev newLibraryWithSource:@"#include <metal_stdlib>\nusing namespace metal;\n"
				"struct V { float4 p [[position]]; float v; };\n"
				"vertex V vb(uint n [[vertex_id]]) { uint i = n % 3; return { float4(i == 1 ? 3 : -1, i == 2 ? 3 : -1, 0, 1), float(i) }; }\n"
				"fragment float4 fb(V in [[stage_in]], float3 b [[barycentric_coord]], uint p [[primitive_id]]) { return float4(b, in.v + 10 * p); }\n" options:nil error:&e];
			MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
			d.vertexFunction = [l newFunctionWithName:@"vb"];
			d.fragmentFunction = [l newFunctionWithName:@"fb"];
			d.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA32Float;
			id<MTLRenderPipelineState> p = d.fragmentFunction ? [dev newRenderPipelineStateWithDescriptor:d error:&e] : nil;
			BOOL says = dev.supportsShaderBarycentricCoordinates;
			int bad = 0;
			if (p) {
				MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA32Float width:4 height:4 mipmapped:NO];
				td.usage = MTLTextureUsageRenderTarget;
				td.storageMode = MTLStorageModePrivate;
				id<MTLTexture> t = [dev newTextureWithDescriptor:td];
				id<MTLBuffer> o = buf(4 * 256);
				MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
				rp.colorAttachments[0].texture = t;
				rp.colorAttachments[0].loadAction = MTLLoadActionClear;
				rp.colorAttachments[0].storeAction = MTLStoreActionStore;
				id<MTLCommandBuffer> cb = [[dev newCommandQueue] commandBuffer];
				id<MTLRenderCommandEncoder> r = [cb renderCommandEncoderWithDescriptor:rp];
				[r setRenderPipelineState:p];
				[r drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:6]; // the second triangle covers the first
				[r endEncoding];
				id<MTLBlitCommandEncoder> c = [cb blitCommandEncoder];
				[c copyFromTexture:t sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(4, 4, 1)
				          toBuffer:o destinationOffset:0 destinationBytesPerRow:256 destinationBytesPerImage:1024];
				[c endEncoding];
				[cb commit];
				[cb waitUntilCompleted];
				for (int y = 0; y < 4; y++) for (int x = 0; x < 4; x++) {
					const float *g = (const float *)((const char *)o.contents + y * 256) + x * 4;
					float b1 = (x + 0.5f) / 8, b2 = (3.5f - y) / 8;
					bad += !(fabsf(g[0] - (1 - b1 - b2)) < 1e-4f && fabsf(g[1] - b1) < 1e-4f && fabsf(g[2] - b2) < 1e-4f && fabsf(g[3] - (b1 + 2 * b2 + 10)) < 1e-3f);
				}
			}
			result(68, l && says && p && !bad, @"device says %d, pipeline %s, %d of 16 pixels wrong%@", says, p ? "built" : "refused", bad, p ? @"" : [@", " stringByAppendingString:e.localizedDescription ?: @"no error"]);
		}
		if (want(only, 69)) { // a program's own memory, given up under a buffer: Metal holds the pages until the GPU is done (genuine 27.3 passes all of it)
			const size_t pg = 16384, len = 3 * pg, W = 64, H = len / 256;
			static const char *const how[] = {"kept", "unmapped after the commit", "unmapped before the commit", "replaced after the commit", "unmapped before the encoding"};
			__block int freed = 0;
			int bad[5][2] = {{0}}, early = 0;
			for (int k = 0; k < 10; k++) @autoreleasepool {
				const int mode = k / 2, linear = k & 1; // copied as a buffer, or through a texture over the buffer
				uint32_t *m = mmap(NULL, len, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1, 0);
				for (size_t i = 0; i < len / 4; i++) m[i] = 0xff000000u | (uint32_t)(i * 5 + k);
				id<MTLBuffer> b = [dev newBufferWithBytesNoCopy:m length:len options:MTLResourceStorageModeShared deallocator:mode ? nil : ^(void *p, NSUInteger l) { freed++; munmap(p, l); }], o = buf(len);
				MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm width:W height:H mipmapped:NO];
				d.storageMode = MTLStorageModePrivate;
				id<MTLTexture> t = [dev newTextureWithDescriptor:d];
				d.storageMode = MTLStorageModeShared;
				d.usage = MTLTextureUsageShaderRead;
				id<MTLTexture> over = linear ? [b newTextureWithDescriptor:d offset:0 bytesPerRow:256] : nil;
				id<MTLSharedEvent> ev = [dev newSharedEvent];
				id<MTLCommandBuffer> cb = [queue commandBuffer];
				[cb encodeWaitForEvent:ev value:1];
				if (mode == 4) munmap(m, len);
				id<MTLBlitCommandEncoder> e = [cb blitCommandEncoder];
				const MTLSize sz = MTLSizeMake(W, H, 1);
				const MTLOrigin at = MTLOriginMake(0, 0, 0);
				if (linear)
					[e copyFromTexture:over sourceSlice:0 sourceLevel:0 sourceOrigin:at sourceSize:sz toTexture:t destinationSlice:0 destinationLevel:0 destinationOrigin:at];
				else
					[e copyFromBuffer:b sourceOffset:0 sourceBytesPerRow:256 sourceBytesPerImage:len sourceSize:sz toTexture:t destinationSlice:0 destinationLevel:0 destinationOrigin:at];
				[e copyFromTexture:t sourceSlice:0 sourceLevel:0 sourceOrigin:at sourceSize:sz toBuffer:o destinationOffset:0 destinationBytesPerRow:256 destinationBytesPerImage:len];
				[e endEncoding];
				if (mode == 2) munmap(m, len);
				[cb commit];
				b = nil;
				over = nil;
				if (mode == 1) munmap(m, len);
				if (mode == 3) memset(mmap(m, len, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE | MAP_FIXED, -1, 0), 0xee, len);
				usleep(50000);
				if (!mode) early += freed > linear;
				ev.signaledValue = 1;
				[cb waitUntilCompleted];
				const uint32_t *r = o.contents;
				for (size_t i = 0; i < len / 4; i++) bad[mode][linear] += r[i] != (0xff000000u | (uint32_t)(i * 5 + k));
				if (cb.status != MTLCommandBufferStatusCompleted) bad[mode][linear]++;
				if (mode == 3) munmap(m, len);
			}
			for (int i = 0; i < 100 && freed < 2; i++) usleep(10000);
			int sum = 0;
			NSMutableString *s = [NSMutableString string];
			for (int i = 0; i < 5; i++) { sum += bad[i][0] + bad[i][1]; [s appendFormat:@"%s: %d and %d wrong; ", how[i], bad[i][0], bad[i][1]]; }
			result(69, !sum && freed == 2 && !early, @"client memory, by buffer and by a texture over it: %@freed %d of 2, %d too early", s, freed, early);
		}
		if (want(only, 70)) { // small private buffers, more than one block of memory, then shared ones: each has contents, zeroed, its own
			enum { P = 400, S = 100, L = 65536 };
			NSMutableArray<id<MTLBuffer>> *all = [NSMutableArray array];
			for (int i = 0; i < P; i++) {
				id<MTLBuffer> b = [dev newBufferWithLength:L options:MTLResourceStorageModePrivate];
				if (b) [all addObject:b];
			}
			int none = 0, dirty = 0, mixed = 0;
			for (int i = 0; i < S; i++) {
				id<MTLBuffer> b = [dev newBufferWithLength:L options:MTLResourceStorageModeShared];
				uint32_t *c = b.contents;
				if (!c) { none++; continue; }
				for (int k = 0; k < L / 4; k++) dirty += c[k] != 0;
				for (int k = 0; k < L / 4; k++) c[k] = (uint32_t)i;
				[all addObject:b];
			}
			for (NSUInteger i = P; i < all.count; i++)
				for (int k = 0; k < L / 4; k++) mixed += ((uint32_t *)all[i].contents)[k] != ((uint32_t *)all[i].contents)[0];
			result(70, all.count == P + S && !none && !dirty && !mixed, @"%lu buffers, %d shared without contents, %d words not zero, %d overwritten", all.count, none, dirty, mixed);
		}
		if (want(only, 71)) { // a function table beside an argument buffer: a kernel's pipeline is made; in a fragment function: refused with an error, since render pipelines have no tables to bind
			NSError *e = nil, *pe = nil, *re = nil;
			id<MTLLibrary> l = [dev newLibraryWithSource:@"#include <metal_stdlib>\nusing namespace metal; using fn_t = float(float);\n[[visible]] float twice(float a) { return 2 * a; }\n"
				"struct Num { device float *f [[id(0)]]; };\n"
				"kernel void beside(device float *o [[buffer(0)]], constant Num &a [[buffer(1)]], visible_function_table<fn_t> t [[buffer(2)]], uint i [[thread_position_in_grid]]) { o[i] = t[0](a.f[i]); }\n"
				"vertex float4 vs(uint i [[vertex_id]]) { return float4(i & 1, i >> 1, 0, 1); }\n"
				"fragment float4 fs(float4 p [[position]], visible_function_table<fn_t> t [[buffer(0)]]) { return t[0](p.x); }" options:nil error:&e];
			id<MTLComputePipelineState> c = nil;
			id<MTLRenderPipelineState> r = nil;
			if (l) {
				MTLComputePipelineDescriptor *cd = [MTLComputePipelineDescriptor new];
				cd.computeFunction = [l newFunctionWithName:@"beside"];
				cd.linkedFunctions = [MTLLinkedFunctions new];
				cd.linkedFunctions.functions = @[ [l newFunctionWithName:@"twice"] ];
				c = [dev newComputePipelineStateWithDescriptor:cd options:0 reflection:nil error:&pe];
				MTLRenderPipelineDescriptor *rd = [MTLRenderPipelineDescriptor new];
				rd.vertexFunction = [l newFunctionWithName:@"vs"];
				rd.fragmentFunction = [l newFunctionWithName:@"fs"];
				rd.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
				r = [dev newRenderPipelineStateWithDescriptor:rd error:&re];
			}
			result(71, l && c && !r && re, @"kernel: %@; fragment: %@", c ? @"pipeline" : (pe ?: e).localizedDescription, r ? @"pipeline, with no way to bind the table" : re.localizedDescription);
		}
		if (want(only, 56)) { // T-AIR-56: reflection from the AIR metadata, air.arg_unused -> isUsed NO
			MTLComputePipelineReflection *r = nil;
			NSError *e = nil;
			id<MTLComputePipelineState> p = [dev newComputePipelineStateWithFunction:[lib newFunctionWithName:@"refl"]
			                                                                  options:MTLPipelineOptionBindingInfo | MTLPipelineOptionBufferTypeInfo
			                                                               reflection:&r error:&e];
			NSMutableString *s = [NSMutableString string];
			BOOL b0 = NO, b1 = NO, b2 = NO, t0 = NO;
			for (id<MTLBinding> b in r.bindings) {
				[s appendFormat:@"%@(type %ld idx %lu used %d access %ld) ", b.name, (long)b.type, (unsigned long)b.index, b.used, (long)b.access];
				if (b.type == MTLBindingTypeBuffer && b.index == 0 && b.used) b0 = YES;
				if (b.type == MTLBindingTypeBuffer && b.index == 1 && !b.used) b1 = YES;
				if (b.type == MTLBindingTypeBuffer && b.index == 2 && b.used && b.access == MTLBindingAccessReadOnly &&
				    [(id<MTLBufferBinding>)b bufferDataType] == MTLDataTypeUInt && [(id<MTLBufferBinding>)b bufferDataSize] == 4) b2 = YES;
				if (b.type == MTLBindingTypeThreadgroupMemory && b.index == 0) t0 = YES;
			}
			BOOL ok = p && b0 && b1 && b2 && t0;
			printf("%s T-AIR-56 %s\n", ok ? "PASS" : "FAIL", s.UTF8String);
			if (ok) passes++; else fails++;
		}
		printf("%d passed, %d failed\n", passes, fails);
		return fails;
	}
}
