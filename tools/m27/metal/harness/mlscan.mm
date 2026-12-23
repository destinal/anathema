// SPDX-License-Identifier: MIT
// mlscan: loads compiled Metal libraries (.metallib) with the system's Metal device and translates every function of them,
// to see which libraries do not load and which functions the translator refuses.
//   mlscan [-v] FILE.metallib...   one line per library that does not load, then each refusal reason with its count
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <map>
#include <signal.h>
#include <string>
#include <unistd.h>
#include <vector>
#include "../air2spv/air2spv.h"

static char gNow[512];
static void die(int s) { char b[640]; int n = snprintf(b, sizeof b, "CRASH signal %d in %s\n", s, gNow); write(1, b, n); _exit(42); }

// every function constant set to zero (false), so that specialized functions can be made
static id<MTLFunction> functionOf(id<MTLLibrary> l, NSString *n, NSError **e)
{
	id<MTLFunction> f = [l newFunctionWithName:n];
	NSDictionary<NSString *, MTLFunctionConstant *> *cs = f.functionConstantsDictionary;
	if (f && !cs.count) return f;
	MTLFunctionConstantValues *v = [MTLFunctionConstantValues new];
	uint8_t zero[64] = {};
	for (MTLFunctionConstant *c in cs.allValues) [v setConstantValue:zero type:c.type atIndex:c.index];
	return [l newFunctionWithName:n constantValues:v error:e];
}

int main(int argc, char **argv)
{
	for (int s : {SIGSEGV, SIGBUS, SIGILL, SIGABRT, SIGTRAP}) signal(s, die);
	bool verbose = argc > 1 && !strcmp(argv[1], "-v");
	std::map<std::string, std::pair<int, std::string>> why;
	int libs = 0, bad = 0, fns = 0, ok = 0, none = 0;
	id<MTLDevice> dev = MTLCreateSystemDefaultDevice();
	if (!dev) { fprintf(stderr, "mlscan: no Metal device\n"); return 1; }
	for (int i = 1 + verbose; i < argc; i++) @autoreleasepool {
		snprintf(gNow, sizeof gNow, "%s", argv[i]);
		NSError *e = nil;
		id<MTLLibrary> l = [dev newLibraryWithURL:[NSURL fileURLWithPath:@(argv[i])] error:&e];
		libs++;
		if (!l) { bad++; printf("NOLIB %s: %s\n", argv[i], e.localizedDescription.UTF8String); continue; }
		int lf = 0, lo = 0;
		for (NSString *n in l.functionNames) @autoreleasepool {
			snprintf(gNow, sizeof gNow, "%s %s", argv[i], n.UTF8String);
			e = nil;
			id<MTLFunction> f = functionOf(l, n, &e);
			id bc = [(NSObject *)f respondsToSelector:@selector(bitcodeData)] ? [(NSObject *)f performSelector:@selector(bitcodeData)] : nil;
			std::string err;
			fns++; lf++;
			const char *kind = f.functionType == MTLFunctionTypeVertex ? "vertex" : f.functionType == MTLFunctionTypeFragment ? "fragment" : f.functionType == MTLFunctionTypeKernel ? "kernel" : "other";
			if (!f) err = std::string("no function: ") + (e.localizedDescription.UTF8String ?: "?");
			else if (![bc isKindOfClass:[NSData class]]) { none++; err = "no AIR"; }
			else if (!strcmp(kind, "other")) err = "function type " + std::to_string((long)f.functionType);
			else {
				air2spv::Options o;
				o.unlinked = o.minLod = o.gatherExtended = o.geometry = o.layerOutput = o.viewportOutput = o.clipDistance = o.stencilExport = o.float64 = o.barycentric = o.fragmentSubgroups = true;
				std::vector<uint32_t> spv;
				air2spv::KernelInfo ki;
				if (air2spv::translate([bc bytes], [bc length], f.name.UTF8String, o, spv, ki, err)) { ok++; lo++; continue; }
				err = std::string(kind) + ": " + err;
			}
			if (verbose) printf("  %s %s: %s\n", strrchr(argv[i], '/') + 1, n.UTF8String, err.c_str());
			auto &w = why[err.substr(0, 170)];
			if (!w.first++) w.second = std::string(argv[i]) + " " + n.UTF8String;
		}
		if (lo != lf) printf("LIB %d of %d functions %s\n", lo, lf, argv[i]);
	}
	std::multimap<int, std::string> byCount;
	for (auto &w : why) byCount.insert({-w.second.first, w.first + "   [" + w.second.second + "]"});
	for (auto &w : byCount) printf("%5d  %s\n", -w.first, w.second.c_str());
	printf("%d libraries, %d not loaded; %d functions, %d translated\n", libs, bad, fns, ok);
	return 0;
}
