// SPDX-License-Identifier: MIT
// exittest: how programs end while the GPU and the Metal layer's threads still work for them. Every way out runs in
// processes of its own (this binary with --WAY); each has GPU work in flight on two queues, completion handlers, and a
// thread that goes on committing command buffers until the process is gone. A case fails if a program ends in another way than
// it asked for, hangs (10 s), or if no program of the case had work in flight (then nothing was tested).
//   exittest [-n TIMES] [-t SHORT-PROGRAMS] [WAY...]
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <dlfcn.h>
#include <mach-o/dyld.h>
#include <signal.h>
#include <spawn.h>
#include <stdatomic.h>
#include <sys/wait.h>
#include <time.h>

extern char **environ;

static NSString *const kSource = @"#include <metal_stdlib>\n"
	"using namespace metal;\n"
	"kernel void busy(device uint *out [[buffer(0)]], constant uint &iters [[buffer(1)]], uint gid [[thread_position_in_grid]]) {\n"
	"  uint x = gid; for (uint i = 0; i < iters; i++) x = x * 1664525u + 1013904223u; out[gid] = x; }\n"
	"kernel void mul3(device uint *out [[buffer(0)]], uint gid [[thread_position_in_grid]]) { out[gid] = gid * 3; }\n";

// the way, and how such a program has to end: exit code, or minus the signal
static const struct Way { const char *name; int end; } kWays[] = {
	{"exit", 0},     // exit() on the main thread
	{"last", 0},     // the same, and an exit handler that runs after everybody else's waits until the work is over
	{"return", 0},   // return from main
	{"thread", 0},   // exit() on another thread while main waits for a command buffer
	{"handler", 0},  // exit() in a completion handler
	{"abort", -SIGABRT},
	{"kill", -SIGKILL},
	{"term", -SIGTERM},
	{"crash", -SIGSEGV},   // the layer reads a pointer that leads nowhere
	{"crashexit", 9},      // the same, and the program's signal handler calls exit()
	{"fork", 0},           // a child without exec calls exit(), the parent works on
	{"fork_", 0},          // the same with _exit()
	{"quick", 0},          // exit() some milliseconds after the start: shaders and pipelines are being made
	{"quicklast", 0},      // the same, and the last exit handler lets them go on
	{"dlclose", 0},        // the layer's library is closed while it works, then exit()
};

static id<MTLDevice> dev;
static id<MTLComputePipelineState> busy, mul3;
static atomic_int committed, completed;
static int report = 1;
static int waitLast;

static uint64_t now(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW); }

// "end TIME FLIGHT": the last thing a program says before it ends; safe in a signal handler
static void ending(void)
{
	char s[64];
	int n = snprintf(s, sizeof s, "end %llu %d\n", now(), atomic_load(&committed) - atomic_load(&completed));
	write(report, s, (size_t)n);
}

static void lastHandler(void)
{
	if (!waitLast) return;
	int before = atomic_load(&completed);
	usleep(400000);
	char s[64];
	int n = snprintf(s, sizeof s, "late %d\n", atomic_load(&completed) - before);
	write(report, s, (size_t)n);
	n = snprintf(s, sizeof s, "end %llu -1\n", now());
	write(report, s, (size_t)n);
}

static void onCrash(int sig) { (void)sig; ending(); exit(9); }

static id<MTLCommandBuffer> commitBusy(id<MTLCommandQueue> q, uint32_t iters, void (^then)(void))
{
	id<MTLCommandBuffer> cb = [q commandBuffer];
	id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
	[e setComputePipelineState:busy];
	[e setBuffer:[dev newBufferWithLength:64 options:MTLResourceStorageModeShared] offset:0 atIndex:0];
	[e setBytes:&iters length:4 atIndex:1];
	[e dispatchThreads:MTLSizeMake(1, 1, 1) threadsPerThreadgroup:MTLSizeMake(1, 1, 1)];
	[e endEncoding];
	[cb addCompletedHandler:^(id<MTLCommandBuffer> c) {
		atomic_fetch_add(&completed, 1);
		if (then) then();
	}];
	atomic_fetch_add(&committed, 1);
	[cb commit];
	return cb;
}

static BOOL works(id<MTLCommandQueue> q)
{
	id<MTLBuffer> b = [dev newBufferWithLength:4096 options:MTLResourceStorageModeShared];
	id<MTLCommandBuffer> cb = [q commandBuffer];
	id<MTLComputeCommandEncoder> e = [cb computeCommandEncoder];
	[e setComputePipelineState:mul3];
	[e setBuffer:b offset:0 atIndex:0];
	[e dispatchThreads:MTLSizeMake(1024, 1, 1) threadsPerThreadgroup:MTLSizeMake(64, 1, 1)];
	[e endEncoding];
	[cb commit];
	[cb waitUntilCompleted];
	const uint32_t *p = b.contents;
	return cb.status == MTLCommandBufferStatusCompleted && p[1] == 3 && p[1023] == 3069;
}

static int childMain(const char *way, uint32_t step)
{
#define WAY(x) (!strcmp(way, x))
	report = dup(1);
	waitLast = WAY("last") || WAY("quicklast");
	dev = MTLCreateSystemDefaultDevice();
	if (!dev) return 100;
	if (WAY("quick") || WAY("quicklast")) {
		int pid = getpid();
		for (int i = 0; i < 6; i++) { // each program has texts of its own, so nothing comes out of a cache
			NSString *s = [kSource stringByAppendingFormat:@"kernel void k%d_%d(device uint *o [[buffer(0)]], uint g [[thread_position_in_grid]]) { o[g] = g * %d + %d; }\n", i, pid, i, pid];
			atomic_fetch_add(&committed, 1);
			[dev newLibraryWithSource:s options:nil completionHandler:^(id<MTLLibrary> l, NSError *e) {
				[dev newComputePipelineStateWithFunction:[l newFunctionWithName:[NSString stringWithFormat:@"k%d_%d", i, pid]]
				                       completionHandler:^(id<MTLComputePipelineState> p, NSError *e2) { atomic_fetch_add(&completed, 1); }];
			}];
		}
		usleep(step * 1500);
		ending();
		exit(0);
	}
	NSError *e = nil;
	id<MTLLibrary> lib = [dev newLibraryWithSource:kSource options:nil error:&e];
	busy = [dev newComputePipelineStateWithFunction:[lib newFunctionWithName:@"busy"] error:&e];
	mul3 = [dev newComputePipelineStateWithFunction:[lib newFunctionWithName:@"mul3"] error:&e];
	if (!busy || !mul3) return 101;
	id<MTLCommandQueue> q = [dev newCommandQueue], q2 = [dev newCommandQueue], q3 = [dev newCommandQueue];
	if (WAY("short")) {
		BOOL ok = works(q);
		ending();
		return ok ? 0 : 1;
	}
	uint32_t iters = 1 << 16; // how many are 10 ms here
	for (;; iters *= 2) {
		uint64_t t = now();
		[commitBusy(q, iters, nil) waitUntilCompleted];
		if (now() - t > 10000000 || iters >= 1u << 30) break;
	}
	id<MTLCommandBuffer> last = nil;
	for (int i = 0; i < 8; i++) last = commitBusy(i & 1 ? q2 : q, iters + iters / 20 * step, nil);
	[NSThread detachNewThreadWithBlock:^{
		for (;;) @autoreleasepool {
			if (atomic_load(&committed) - atomic_load(&completed) < 24) commitBusy(q3, 1000, nil);
			else usleep(200);
		}
	}];
	usleep(step * 1000);
	if (WAY("return")) { ending(); return 0; }
	if (WAY("thread")) {
		[NSThread detachNewThreadWithBlock:^{ ending(); exit(0); }];
		[last waitUntilCompleted];
		for (;;) pause();
	}
	if (WAY("handler")) {
		commitBusy(q, iters, ^{ ending(); exit(0); });
		for (;;) pause();
	}
	if (WAY("abort")) { ending(); abort(); }
	if (WAY("kill")) { ending(); kill(getpid(), SIGKILL); pause(); }
	if (WAY("term")) { ending(); kill(getpid(), SIGTERM); pause(); }
	if (WAY("crash") || WAY("crashexit")) {
		if (WAY("crashexit")) signal(SIGSEGV, onCrash), signal(SIGBUS, onCrash);
		else ending();
		(void)[dev newBufferWithBytes:(const void *)0x7f0000001000 length:65536 options:MTLResourceStorageModeShared];
		return 102; // it did not crash
	}
	if (WAY("fork") || WAY("fork_")) {
		pid_t p = fork();
		if (!p) {
			if (WAY("fork_")) _exit(7);
			exit(7);
		}
		int st = -1, i = 0;
		for (; i < 500 && waitpid(p, &st, WNOHANG) != p; i++) usleep(10000);
		if (i == 500) {
			kill(p, SIGKILL);
			waitpid(p, &st, 0);
			return 103; // the child hung
		}
		if (!WIFEXITED(st) || WEXITSTATUS(st) != 7) return 104;
		if (!works(q)) return 105;
	}
	if (WAY("dlclose")) {
		Dl_info di;
		if (!dladdr((__bridge const void *)[(id)dev class], &di)) return 106;
		void *h = dlopen(di.dli_fname, RTLD_NOLOAD | RTLD_NOW);
		if (!h) return 107;
		for (int i = 0; i < 20; i++) dlclose(h); // more often than it was opened
		if (!works(q)) return 105;
	}
	ending();
	exit(0);
}

struct Run { int end, flight, late; double endMs, allMs; BOOL hung; };

static struct Run run(const char *way, int step)
{
	struct Run r = {.flight = -1, .late = -1, .endMs = -1};
	char path[4096], w[32], s[16];
	uint32_t n = sizeof path;
	_NSGetExecutablePath(path, &n);
	snprintf(w, sizeof w, "--%s", way);
	snprintf(s, sizeof s, "%d", step);
	char *av[] = {path, w, s, NULL};
	int fds[2];
	pipe(fds);
	posix_spawn_file_actions_t fa;
	posix_spawn_file_actions_init(&fa);
	posix_spawn_file_actions_adddup2(&fa, fds[1], 1);
	posix_spawn_file_actions_addclose(&fa, fds[0]);
	posix_spawn_file_actions_addclose(&fa, fds[1]);
	pid_t pid;
	uint64_t t0 = now();
	int e = posix_spawn(&pid, path, &fa, NULL, av, environ);
	posix_spawn_file_actions_destroy(&fa);
	close(fds[1]);
	if (e) { close(fds[0]); r.end = 1000 + e; return r; }
	int st = 0;
	while (waitpid(pid, &st, WNOHANG) != pid) {
		if (now() - t0 > 10000000000ull) {
			r.hung = YES;
			kill(pid, SIGKILL);
			waitpid(pid, &st, 0);
			break;
		}
		usleep(200);
	}
	uint64_t t1 = now();
	r.allMs = (t1 - t0) / 1e6;
	r.end = WIFEXITED(st) ? WEXITSTATUS(st) : -WTERMSIG(st);
	char b[1024];
	ssize_t k = read(fds[0], b, sizeof b - 1);
	close(fds[0]);
	b[k > 0 ? k : 0] = 0;
	for (char *p = strtok(b, "\n"); p; p = strtok(NULL, "\n")) {
		unsigned long long t;
		int f;
		if (sscanf(p, "end %llu %d", &t, &f) == 2) {
			r.endMs = (t1 - t) / 1e6;
			if (f >= 0) r.flight = f;
		} else sscanf(p, "late %d", &r.late);
	}
	return r;
}

static int cmp(const void *a, const void *b) { return *(double *)a > *(double *)b ? 1 : -1; }

int main(int argc, char **argv)
{
	if (argc == 3 && !strncmp(argv[1], "--", 2)) {
		atexit(lastHandler); // registered before the layer is loaded, so it runs after the layer's own
		@autoreleasepool { return childMain(argv[1] + 2, (uint32_t)atoi(argv[2])); }
	}
	int times = 20, shorts = 100, fails = 0, a = 1;
	for (; a + 1 < argc && argv[a][0] == '-'; a += 2) {
		if (!strcmp(argv[a], "-n")) times = atoi(argv[a + 1]);
		if (!strcmp(argv[a], "-t")) shorts = atoi(argv[a + 1]);
	}
	double *ms = calloc((size_t)MAX(MAX(times, shorts), 1), sizeof *ms);
	for (size_t i = 0; i < sizeof kWays / sizeof *kWays; i++) {
		BOOL want = a == argc;
		for (int j = a; j < argc; j++) want |= !strcmp(argv[j], kWays[i].name);
		if (!want || times < 1) continue;
		int bad = 0, hung = 0, busyEnds = 0, late = 0, badEnd = 0;
		for (int k = 0; k < times; k++) {
			struct Run r = run(kWays[i].name, k);
			if (r.hung) hung++;
			else if (r.end != kWays[i].end) bad++, badEnd = r.end;
			busyEnds += r.flight > 0;
			late += r.late > 0;
			ms[k] = r.endMs;
		}
		qsort(ms, (size_t)times, sizeof *ms, cmp);
		BOOL ok = !bad && !hung && busyEnds;
		fails += !ok;
		printf("%s %s: %d of %d ended badly", ok ? "PASS" : "FAIL", kWays[i].name, bad, times);
		if (bad) printf(" (the last with %d)", badEnd);
		printf(", %d hung, %d had work in flight", hung, busyEnds);
		if (late) printf(", in %d it ended inside the last exit handler", late);
		printf("; the end took %.1f ms, at most %.1f\n", ms[times / 2], ms[times - 1]);
		fflush(stdout);
	}
	if (shorts > 0 && a == argc) {
		int bad = 0;
		double all = 0;
		for (int k = 0; k < shorts; k++) {
			struct Run r = run("short", k);
			bad += r.hung || r.end;
			all += r.allMs;
			ms[k] = r.endMs;
		}
		qsort(ms, (size_t)shorts, sizeof *ms, cmp);
		fails += bad > 0;
		printf("%s %d short programs: %d ended badly; %.1f ms each, the end took %.2f ms, at most %.2f\n", bad ? "FAIL" : "PASS", shorts, bad,
		       all / shorts, ms[shorts / 2], ms[shorts - 1]);
	}
	printf("exittest: %d failed\n", fails);
	return fails ? 1 : 0;
}
