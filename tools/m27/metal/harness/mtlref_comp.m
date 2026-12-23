// SPDX-License-Identifier: MIT
// mtlref_comp.m: SIMD-group and quad-group functions per type, fast math, function constants, linked functions, dispatch.
#import "mtlref.h"

static NSString *const kSimd = @
"#define A uint i [[thread_position_in_grid]], uint l [[thread_index_in_simdgroup]], uint n [[threads_per_simdgroup]], uint q [[thread_index_in_quadgroup]]\n"
"kernel void red(const device T *a [[buffer(0)]], device T *o [[buffer(1)]], A) { T v = a[i]; device T *r = o + i * 16;\n"
"  r[0] = simd_sum(v); r[1] = simd_min(v); r[2] = simd_max(v); r[3] = simd_product(v % P); r[4] = simd_prefix_inclusive_sum(v); r[5] = simd_prefix_exclusive_sum(v);\n"
"  r[6] = simd_prefix_inclusive_product(v % P); r[7] = simd_prefix_exclusive_product(v % P); r[8] = quad_sum(v); r[9] = quad_min(v); r[10] = quad_max(v); r[11] = quad_product(v % P);\n"
"  if (l % 3 == 1) { r[12] = simd_sum(v); r[13] = simd_max(v); r[14] = simd_prefix_exclusive_sum(v); r[15] = simd_broadcast_first(v); } else { r[12] = r[13] = r[14] = r[15] = T(1); } }\n"
"kernel void shuf(const device T *a [[buffer(0)]], device T *o [[buffer(1)]], A) { T v = a[i]; device T *r = o + i * 16;\n"
"  r[0] = simd_broadcast(v, 5); r[1] = simd_broadcast_first(v); r[2] = simd_shuffle(v, (l * 7 + 3) % n); T w = simd_shuffle_down(v, 2); r[3] = l + 2 < n ? w : T(0);\n"
"  T u = simd_shuffle_up(v, 3); r[4] = l >= 3 ? u : T(0); r[5] = simd_shuffle_xor(v, 6); r[6] = simd_shuffle_rotate_down(v, 5); r[7] = simd_shuffle_rotate_up(v, 9);\n"
"  r[8] = quad_broadcast(v, 2); r[9] = quad_broadcast_first(v); r[10] = quad_shuffle(v, (q + 3) % 4); r[11] = quad_shuffle_xor(v, 3); r[12] = quad_shuffle_rotate_down(v, 1);\n"
"  r[13] = simd_shuffle_and_fill_down(v, a[i + 1], 4); r[14] = simd_shuffle_and_fill_up(v, a[i + 1], 4); r[15] = quad_shuffle_and_fill_down(v, a[i + 1], 1); }\n";
static NSString *const kBits = @
"kernel void bits(const device T *a [[buffer(0)]], device T *o [[buffer(1)]], uint i [[thread_position_in_grid]], uint l [[thread_index_in_simdgroup]]) { T v = a[i]; device T *r = o + i * 16;\n"
"  r[0] = simd_and(v | T(1)); r[1] = simd_or(v & T(0x55)); r[2] = simd_xor(v); r[3] = quad_and(v); r[4] = quad_or(v); r[5] = quad_xor(v); if (l & 1) r[6] = simd_xor(v); else r[6] = simd_or(v); }\n";
static NSString *const kVote = @
"kernel void vote(const device uint *a [[buffer(0)]], device uint *o [[buffer(1)]], uint i [[thread_position_in_grid]], uint l [[thread_index_in_simdgroup]]) { device uint *r = o + i * 16; bool b = a[i] % 3 == 0;\n"
"  r[0] = simd_all(b); r[1] = simd_any(b); r[2] = simd_is_first(); r[3] = uint(simd_vote::vote_t(simd_active_threads_mask())); r[4] = uint(simd_vote::vote_t(simd_ballot(b))); r[5] = quad_all(b); r[6] = quad_any(b); r[7] = quad_is_first();\n"
"  if (b) { r[8] = uint(simd_vote::vote_t(simd_active_threads_mask())); r[9] = simd_is_first(); r[10] = simd_all(l > 3); } r[11] = simd_all(a[0] == a[0]); r[12] = simd_any(l == 40); }\n";

// a vector indexed by a comparison: the compiler leaves a one-bit index (Weather's sky)
static NSString *const kPick = @
"kernel void pick(const device float *a [[buffer(0)]], device float *o [[buffer(1)]], uint i [[thread_position_in_grid]]) { half4 v = half4(a[i], a[i] * 2, 3, 4); bool b = abs(a[i]) > 7.5; o[i * 2] = v[b]; v[b] = 9; o[i * 2 + 1] = v.x + v.y * 100; }\n";

static NSString *const kFast = @
"kernel void fm(const device float *a [[buffer(0)]], const device float *b [[buffer(1)]], device T *o [[buffer(2)]], uint i [[thread_position_in_grid]]) { T x = T(a[i]), y = T(b[i]), p = abs(x) + T(.01); device T *r = o + i * 32;\n"
"  using namespace metal::fast; r[0] = fast::sin(x); r[1] = fast::cos(x); r[2] = fast::tan(x * T(.3)); r[3] = fast::exp(x); r[4] = fast::exp2(x); r[5] = fast::log(p); r[6] = fast::log2(p); r[7] = fast::pow(p, y); r[8] = fast::sqrt(p);\n"
"  r[9] = fast::rsqrt(p); r[10] = fast::atan(x); r[11] = fast::atan2(x, y); r[12] = fast::asin(x / 8); r[13] = fast::acos(x / 8); r[14] = fast::tanh(x); r[15] = fast::sinh(x); r[16] = fast::cosh(x); r[17] = fast::fmod(x, y);\n"
"  r[18] = fast::fract(x); r[19] = fast::floor(x); r[20] = fast::clamp(x, T(-1), T(1)); r[21] = fast::min(x, y); r[22] = fast::max(x, y); r[23] = fast::powr(p, y); r[24] = fast::exp10(x / 4); r[25] = fast::log10(p);\n"
"  r[26] = fast::length(vec<T, 3>(x, y, 1)); r[27] = fast::normalize(vec<T, 3>(x, y, 1)).y; r[28] = fast::distance(vec<T, 2>(x, y), vec<T, 2>(y, x)); r[29] = x / y; r[30] = fast::round(x); r[31] = fast::rint(x); }\n"
"kernel void vm(const device float *a [[buffer(0)]], const device float *b [[buffer(1)]], device T *o [[buffer(2)]], uint i [[thread_position_in_grid]]) { vec<T, 3> x(a[i], b[i], a[i] - b[i]), y(b[i], 1, a[i]); device T *r = o + i * 32;\n"
"  vec<T, 3> c = cross(x, y), f = reflect(x, normalize(y)), g = refract(normalize(x), normalize(y), T(.8)), h = mix(x, y, T(.3)), s = smoothstep(T(-1), T(2), x), t = faceforward(x, y, h);\n"
"  matrix<T, 3, 3> m(x, y, c + T(1)); vec<T, 3> mv = m * x, vm = x * m; T d = determinant(m); matrix<T, 3, 3> tr = transpose(m); T co; T si = sincos(x.x, co); T fr = modf(x.x, co);\n"
"  for (int k = 0; k < 3; k++) { r[k] = c[k]; r[3 + k] = f[k]; r[6 + k] = g[k]; r[9 + k] = h[k]; r[12 + k] = s[k]; r[15 + k] = t[k]; r[18 + k] = mv[k]; r[21 + k] = vm[k]; r[24 + k] = tr[1][k]; }\n"
"  r[27] = d; r[28] = si; r[29] = fr; r[30] = co; int e; r[31] = frexp(x.y, e) + T(e); }\n";

static NSString *const kFc = @
"constant bool cb [[function_constant(0)]]; constant int ci [[function_constant(1)]]; constant uint cu [[function_constant(2)]]; constant short cs [[function_constant(3)]]; constant uchar cc [[function_constant(4)]];\n"
"constant float cf [[function_constant(5)]]; constant half ch [[function_constant(6)]]; constant float3 cf3 [[function_constant(7)]]; constant uint2 cu2 [[function_constant(8)]]; constant bool2 cb2 [[function_constant(9)]];\n"
"constant int never [[function_constant(10)]]; constant bool useExtra = cb && ci > 3; constant int derived = is_function_constant_defined(never) ? never : 77; constant uint slot [[function_constant(11)]]; constant char4 cc4 [[function_constant(12)]];\n"
"constant bool noTex = !cb;\n"
"kernel void fc(device float *o [[buffer(0)]], const device float *extra [[buffer(1), function_constant(useExtra)]], const device float *miss [[buffer(2), function_constant(noTex)]], uint i [[thread_position_in_grid]]) {\n"
"  o[0] = cb; o[1] = ci; o[2] = cu; o[3] = cs; o[4] = cc; o[5] = cf; o[6] = ch; o[7] = cf3.y; o[8] = cu2.y; o[9] = cb2.x ? 1 : cb2.y ? 2 : 3; o[10] = derived; if (useExtra) o[11] = extra[2]; if (noTex) o[12] = miss[1];\n"
"  o[13] = cc4.z; switch (ci) { case 5: o[14] = 55; break; case 9: o[14] = 99; break; default: o[14] = -1; } o[15] = 2; }\n"
"kernel void fcslot(texture2d<float> t [[texture(slot)]], device float4 *o [[buffer(slot)]]) { o[0] = t.read(uint2(1, 0)); }\n";

static NSString *const kLink = @
"[[visible]] float add2(float a, float b) { return a + 2 * b; }\n[[visible]] float mul3(float a, float b) { return a * b * 3; }\n"
"kernel void lk(device float *o [[buffer(0)]], uint i [[thread_position_in_grid]]) { o[i] = add2(i, 1) + mul3(i, 2); }\n"
"using fn_t = float(float, float);\nkernel void tbl(visible_function_table<fn_t> t [[buffer(1)]], device float *o [[buffer(0)]], uint i [[thread_position_in_grid]]) { o[i] = t[i % 2](i, 5); }\n"
"[[visible]] float3 vec1(float3 a, thread int &n) { n += 2; return a.zyx * n; }\n[[visible]] float3 vec2(float3 a, thread int &n) { for (int i = 0; i < 3; i++) n += i; return a + n; }\n"
"struct TA { int first; visible_function_table<fn_t> a; visible_function_table<float3(float3, thread int &)> b; };\n"
"kernel void tba(constant TA &t [[buffer(1)]], device float *o [[buffer(0)]], uint i [[thread_position_in_grid]]) { int n = i; float3 v = float3(i, 1, 2); for (uint k = 0; k < t.b.size(); k++) v = t.b[(k + i) % t.b.size()](v, n); o[i] = t.a[(i + t.first) % 2](v.x + v.y * 2, v.z) + n + t.a.size() * 100; }\n";

static NSString *const kDisp = @
"kernel void pos(device uint *o [[buffer(0)]], uint3 g [[thread_position_in_grid]], uint3 t [[thread_position_in_threadgroup]], uint3 tg [[threadgroup_position_in_grid]], uint ti [[thread_index_in_threadgroup]],\n"
"  uint3 gs [[threads_per_grid]], uint3 ts [[threads_per_threadgroup]], uint3 tgs [[threadgroups_per_grid]], uint3 dt [[dispatch_threads_per_threadgroup]], uint3 org [[grid_origin]], uint3 gsz [[grid_size]]) {\n"
"  uint k = ((g.z * gs.y + g.y) * gs.x + g.x) * 12; if (k + 12 > 4096) return; o[k] = g.x | g.y << 8 | g.z << 16; o[k + 1] = t.x | t.y << 8 | t.z << 16; o[k + 2] = tg.x | tg.y << 8 | tg.z << 16; o[k + 3] = ti; o[k + 4] = gs.x | gs.y << 8 | gs.z << 16;\n"
"  o[k + 5] = ts.x | ts.y << 8 | ts.z << 16; o[k + 6] = tgs.x | tgs.y << 8 | tgs.z << 16; o[k + 7] = dt.x | dt.y << 8 | dt.z << 16; o[k + 8] = org.x | org.y << 8; o[k + 9] = gsz.x | gsz.y << 8; o[k + 10] = o[k + 11] = 1; }\n"
"struct SI { float4 a [[attribute(0)]]; float2 b [[attribute(1)]]; };\n"
"kernel void sin_(SI in [[stage_in]], device float4 *o [[buffer(0)]], uint i [[thread_position_in_grid]]) { o[i] = in.a + in.b.xyxy; }\n"
"struct SJ { float3 a [[attribute(0)]]; uint2 b [[attribute(1)]]; float4 c [[attribute(2)]]; half2 d [[attribute(3)]]; int e [[attribute(4)]]; float4 f [[attribute(5)]]; float4 g [[attribute(6)]]; };\n"
"kernel void sin2(SJ in [[stage_in]], device float4 *o [[buffer(0)]], uint2 p [[thread_position_in_grid]]) { uint i = (p.y * 4 + p.x) * 5; o[i] = float4(in.a, in.e); o[i + 1] = float4(float2(in.b), float2(in.d)); o[i + 2] = in.c; o[i + 3] = in.f; o[i + 4] = in.g; }\n"
"kernel void tgm(threadgroup uint *m [[threadgroup(0)]], threadgroup float4 *n [[threadgroup(1)]], device float4 *o [[buffer(0)]], uint i [[thread_index_in_threadgroup]], uint g [[thread_position_in_grid]]) {\n"
"  m[i] = g * 3; n[i] = float4(i); threadgroup_barrier(mem_flags::mem_threadgroup); o[g] = n[(i + 1) % 16] + m[(i + 5) % 16]; }\n";

static void simd(void)
{
	static const struct { const char *t, *p, *e; int b; char k; } T[] = {
		{"char", "T(3)", "u8", 1, 'i'}, {"uchar", "T(3)", "u8", 1, 'i'}, {"short", "T(3)", "u16", 2, 'i'}, {"ushort", "T(3)", "u16", 2, 'i'}, {"int", "T(5)", "u32", 4, 'i'}, {"uint", "T(5)", "u32", 4, 'i'},
		{"half", "", "f16:0.02:0.004", 2, 'h'}, {"float", "", "f32:1e-4:1e-5", 4, 'f'}, {"float4", "", "f32:1e-4:1e-5", 16, 'f'}, {"uint2", "uint2(5)", "u32", 8, 'i'}, {"half2", "", "f16:0.02:0.004", 4, 'h'}, {"uchar4", "uchar4(3)", "u8", 4, 'i'}};
	for (unsigned k = 0; k < sizeof T / sizeof *T; k++)
		for (int op = 0; op < 3; op++) {
			if (op == 2 && T[k].k != 'i') continue;
			static NSString *const fn[] = {@"red", @"shuf", @"bits"};
			if (!begin("simd.%s.%s", fn[op].UTF8String, T[k].t)) continue;
			NSString *body = op == 2 ? kBits : kSimd;
			if (T[k].k != 'i') body = [[body stringByReplacingOccurrencesOfString:@"v % P" withString:@"v"] copy];
			NSString *src = [NSString stringWithFormat:@"typedef %s T;\n#define P %s\n%@", T[k].t, T[k].p, body];
			uint8_t in[65 * 16];
			for (int i = 0; i < 65 * 16; i++) in[i] = (uint8_t)((i * 2654435761u) >> 13);
			if (T[k].k == 'f') for (int i = 0; i < 65 * 4; i++) ((float *)in)[i] = 0.75f + (float)(i * 7 % 33) / 64;
			if (T[k].k == 'h') for (int i = 0; i < 65 * 8; i++) ((__fp16 *)in)[i] = 0.75f + (float)(i * 7 % 33) / 64;
			id<MTLBuffer> o = buf(NULL, 64 * 16 * T[k].b);
			if (run1(kern(src, fn[op]), MTLSizeMake(64, 1, 1), @[], @[], @[ buf(in, sizeof in), o ])) emit("", T[k].e, o.contents, o.length);
		}
	if (begin("vec.boolindex")) {
		float a[32];
		for (int i = 0; i < 32; i++) a[i] = i * .5f;
		id<MTLBuffer> o = buf(NULL, 256);
		if (run1(kern(kPick, @"pick"), MTLSizeMake(32, 1, 1), @[], @[], @[ buf(a, 128), o ])) emit("", "f32", o.contents, o.length);
	}
	if (begin("simd.vote")) {
		uint32_t a[64];
		for (int i = 0; i < 64; i++) a[i] = (uint32_t)(i * i + i / 32);
		id<MTLBuffer> o = buf(NULL, 64 * 64);
		if (run1(kern(kVote, @"vote"), MTLSizeMake(64, 1, 1), @[], @[], @[ buf(a, 256), o ])) emit("", "u32", o.contents, o.length);
	}
}

static void fast(void)
{
	float a[64], b[64];
	for (int i = 0; i < 64; i++) { a[i] = -6.3f + (float)i * .2031f; b[i] = 3.1f - (float)(i * 11 % 64) * .1013f; }
	for (int h = 0; h < 2; h++)
		for (int v = 0; v < 2; v++) {
			if (!begin("fast.%s.%s", v ? "vector" : "scalar", h ? "half" : "float")) continue;
			NSString *src = [NSString stringWithFormat:@"typedef %s T;\n%@", h ? "half" : "float", h ? [kFast stringByReplacingOccurrencesOfString:@"fast::" withString:@"metal::"] : kFast];
			src = [src stringByReplacingOccurrencesOfString:@"using namespace metal::metal::;" withString:@""];
			if (h) src = [src stringByReplacingOccurrencesOfString:@"using namespace metal::fast;" withString:@""];
			id<MTLBuffer> o = buf(NULL, 64 * 32 * (h ? 2 : 4));
			if (!run1(kern(src, v ? @"vm" : @"fm"), MTLSizeMake(64, 1, 1), @[], @[], @[ buf(a, 256), buf(b, 256), o ])) continue;
			for (int f = 0; f < 32; f++) { // per function
				uint8_t col[256];
				int w = h ? 2 : 4;
				for (int i = 0; i < 64; i++) memcpy(col + i * w, (uint8_t *)o.contents + (i * 32 + f) * w, w);
				char n[8];
				snprintf(n, 8, "%d", f);
				emit(n, h ? "f16:0.04:0.01" : "f32:3e-5:1e-4", col, 64 * w);
			}
		}
}

static void functions(void)
{
	for (int k = 0; k < 3; k++) {
		if (!begin("fconst.%d", k)) continue;
		id<MTLLibrary> l = lib(kFc);
		if (!l) continue;
		MTLFunctionConstantValues *cv = [MTLFunctionConstantValues new];
		bool cb = k != 1; int ci = k == 0 ? 5 : k == 1 ? 9 : 2; uint32_t cu = 4000000000u, cu2[2] = {7, 70}; short cs = -300; uint8_t cc = 200; float cf = 1.25f, cf3[4] = {1, 2.5f, 3}; __fp16 ch = .5f; bool cb2[2] = {false, k == 0}; int8_t cc4[4] = {1, 2, -3, 4};
		[cv setConstantValue:&cb type:MTLDataTypeBool atIndex:0]; [cv setConstantValue:&ci type:MTLDataTypeInt atIndex:1]; [cv setConstantValue:&cu type:MTLDataTypeUInt atIndex:2]; [cv setConstantValue:&cs type:MTLDataTypeShort withName:@"cs"];
		[cv setConstantValue:&cc type:MTLDataTypeUChar atIndex:4]; [cv setConstantValue:&cf type:MTLDataTypeFloat atIndex:5]; [cv setConstantValue:&ch type:MTLDataTypeHalf atIndex:6]; [cv setConstantValue:cf3 type:MTLDataTypeFloat3 atIndex:7];
		[cv setConstantValue:cu2 type:MTLDataTypeUInt2 atIndex:8]; [cv setConstantValue:cb2 type:MTLDataTypeBool2 atIndex:9]; [cv setConstantValue:cc4 type:MTLDataTypeChar4 atIndex:12];
		if (k == 2) { int n = 123; [cv setConstantValue:&n type:MTLDataTypeInt atIndex:10]; }
		NSError *e = nil;
		id<MTLFunction> f = [l newFunctionWithName:@"fc" constantValues:cv error:&e];
		id<MTLComputePipelineState> p = f ? [dev newComputePipelineStateWithFunction:f error:&e] : nil;
		if (!p) { note(e.localizedDescription); continue; }
		float x[4] = {10, 20, 30, 40};
		id<MTLBuffer> o = buf(NULL, 64), xb = buf(x, 16);
		if (run1(p, MTLSizeMake(1, 1, 1), @[], @[], @[ o, xb, xb ])) emit("", "f32", o.contents, 64);
	}
	if (begin("fconst.slot")) {
		MTLFunctionConstantValues *cv = [MTLFunctionConstantValues new];
		uint32_t s = 3;
		[cv setConstantValue:&s type:MTLDataTypeUInt atIndex:11];
		NSError *e = nil;
		id<MTLFunction> f = [lib(kFc) newFunctionWithName:@"fcslot" constantValues:cv error:&e];
		id<MTLComputePipelineState> p = f ? [dev newComputePipelineStateWithFunction:f error:&e] : nil;
		if (!p) note(e.localizedDescription);
		else {
			id<MTLTexture> t = tex(MTLTextureType2D, MTLPixelFormatRGBA8Unorm, 4, 1, 1, 1, 1, 1, 1);
			uint8_t r[16] = {0, 0, 0, 0, 51, 102, 153, 255};
			put(t, 0, 0, r, 16, 0);
			id<MTLBuffer> o = buf(NULL, 16);
			id n = NSNull.null;
			id<MTLCommandBuffer> cb = [queue commandBuffer]; id<MTLComputeCommandEncoder> en = [cb computeCommandEncoder];
			(void)n;
			[en setComputePipelineState:p]; [en setTexture:t atIndex:3]; [en setBuffer:o offset:0 atIndex:3];
			[en dispatchThreads:MTLSizeMake(1, 1, 1) threadsPerThreadgroup:MTLSizeMake(1, 1, 1)]; [en endEncoding];
			if (finish(cb)) emit("", "f32:1e-6", o.contents, 16);
		}
	}
	for (int k = 0; k < 3; k++) {
		if (!begin("linked.%s", k == 0 ? "samelib" : k == 1 ? "private" : "table")) continue;
		NSError *e = nil;
		id<MTLLibrary> l = lib(kLink);
		if (!l) continue;
		MTLComputePipelineDescriptor *cd = [MTLComputePipelineDescriptor new];
		cd.computeFunction = [l newFunctionWithName:k == 2 ? @"tbl" : @"lk"];
		if (k == 1) { // the callee from another library, privately linked
			id<MTLLibrary> a = lib(@"[[visible]] float outer(float a) { return a * a + 7; }\n"), b = lib(@"[[visible]] float outer(float a);\nkernel void user(device float *o [[buffer(0)]], uint i [[thread_position_in_grid]]) { o[i] = outer(i) + 1; }\n");
			if (!a || !b) continue;
			MTLLinkedFunctions *lf = [MTLLinkedFunctions new];
			lf.privateFunctions = @[ [a newFunctionWithName:@"outer"] ];
			cd.computeFunction = [b newFunctionWithName:@"user"];
			cd.linkedFunctions = lf;
		}
		id<MTLFunction> f1 = nil, f2 = nil;
		if (k == 2) {
			MTLLinkedFunctions *lf = [MTLLinkedFunctions new];
			f1 = [l newFunctionWithName:@"add2"]; f2 = [l newFunctionWithName:@"mul3"];
			lf.functions = @[ f1, f2 ];
			cd.linkedFunctions = lf;
		}
		id<MTLComputePipelineState> p = [dev newComputePipelineStateWithDescriptor:cd options:0 reflection:nil error:&e];
		if (!p) { note(e.localizedDescription); continue; }
		id<MTLBuffer> o = buf(NULL, 64);
		id<MTLCommandBuffer> cb = [queue commandBuffer]; id<MTLComputeCommandEncoder> en = [cb computeCommandEncoder];
		[en setComputePipelineState:p]; [en setBuffer:o offset:0 atIndex:0];
		if (k == 2) {
			MTLVisibleFunctionTableDescriptor *td = [MTLVisibleFunctionTableDescriptor new];
			td.functionCount = 2;
			id<MTLVisibleFunctionTable> t = [p newVisibleFunctionTableWithDescriptor:td];
			if (!t) { [en endEncoding]; note(@"no function table"); continue; }
			[t setFunction:[p functionHandleWithFunction:f1] atIndex:0]; [t setFunction:[p functionHandleWithFunction:f2] atIndex:1];
			[en setVisibleFunctionTable:t atBufferIndex:1];
		}
		[en dispatchThreads:MTLSizeMake(16, 1, 1) threadsPerThreadgroup:MTLSizeMake(16, 1, 1)]; [en endEncoding];
		if (finish(cb)) emit("", "f32", o.contents, 64);
	}
}

static NSString *const kRefl = @"#include <metal_stdlib>\nusing namespace metal;\n"
"struct In { float3 a; half2 h[3]; bool b; };\n"
"struct U { float4x4 m; packed_float3 p; float q; In in; In arr[2]; uint2 u; float ar[5]; float grid[2][3]; atomic_int at; enum E : int { A, B } e; packed_ushort2 us; half3x3 hm; uchar4 c4; long l; };\n"
"struct A { texture2d<float> t [[id(0)]]; sampler s [[id(1)]]; device U *u [[id(2)]]; constant float *f; array<texture2d<half, access::write>, 4> ts; float k; In in; depth2d<float> dt; };\n"
"kernel void rf(constant U &u [[buffer(0)]], device In *v [[buffer(1)]], constant A &a [[buffer(2)]], device float4 *o [[buffer(3)]], constant A *as [[buffer(4)]], constant float3 &f3 [[buffer(5)]], device atomic_uint *fa [[buffer(6)]],\n"
"  threadgroup float4 *tg [[threadgroup(0)]], texturecube_array<ushort> tc [[texture(3)]], array<texture2d<float>, 3> tt [[texture(5)]], sampler sm [[sampler(2)]], uint i [[thread_position_in_grid]]) {\n"
"  tg[0] = i; atomic_fetch_add_explicit(fa, 1u, memory_order_relaxed); o[i] = u.m[0] + v[i].a.xyzz + a.t.sample(a.s, float2(0), level(0)) + a.k + as[1].k + a.u->q + a.f[1] + f3.xyzz + u.grid[1][2] + tg[0] + float4(tc.read(uint2(0), 0, 0)) + tt[1].sample(sm, float2(0), level(0)); }\n"
"struct VO { float4 p [[position]]; };\n"
"vertex VO rv(constant U &u [[buffer(4)]], uint i [[vertex_id]]) { return {u.m[i]}; }\n"
"fragment float4 rfr(constant In *c [[buffer(1)]], texture2d_ms<float> m [[texture(0)]]) { return c[1].a.xyzz + m.read(uint2(0), 0); }\n";

// what pipeline reflection says, as text: apps set uniforms by the names and offsets in it (SceneKit, VFX, MaterialX)
static void descType(NSMutableString *o, MTLDataType t, MTLStructType *st, MTLArrayType *ar, MTLPointerType *pt, MTLTextureReferenceType *tr, int depth)
{
	[o appendFormat:@"%lu", (unsigned long)t];
	if (st) {
		[o appendString:@"{"];
		for (MTLStructMember *m in depth < 5 ? st.members : @[]) {
			[o appendFormat:@"%@@%lu#%lu:", m.name, (unsigned long)m.offset, (unsigned long)m.argumentIndex];
			descType(o, m.dataType, m.structType, m.arrayType, m.pointerType, m.textureReferenceType, depth + 1);
			[o appendString:[st memberByName:m.name].offset == m.offset ? @" " : @"! "];
		}
		[o appendString:@"}"];
	}
	if (ar) {
		[o appendFormat:@"[%lu,%lu,%lu]", (unsigned long)ar.arrayLength, (unsigned long)ar.stride, (unsigned long)ar.argumentIndexStride];
		descType(o, ar.elementType, ar.elementStructType, ar.elementArrayType, ar.elementPointerType, ar.elementTextureReferenceType, depth + 1);
	}
	if (pt) {
		[o appendFormat:@"*(%lu,%lu,%lu,%d)", (unsigned long)pt.access, (unsigned long)pt.alignment, (unsigned long)pt.dataSize, pt.elementIsArgumentBuffer];
		descType(o, pt.elementType, pt.elementStructType, pt.elementArrayType, nil, nil, depth + 1);
	}
	if (tr) [o appendFormat:@"T(%lu,%lu,%lu,%d)", (unsigned long)tr.textureDataType, (unsigned long)tr.textureType, (unsigned long)tr.access, tr.isDepthTexture];
}
static void descBindings(const char *part, NSArray<id<MTLBinding>> *bs)
{
	for (id<MTLBinding> b in bs) {
		NSMutableString *o = [NSMutableString stringWithFormat:@"%@ type %ld index %lu access %lu used %d arg %d ", b.name, (long)b.type, (unsigned long)b.index, (unsigned long)b.access, b.isUsed, b.isArgument];
		if (b.type == MTLBindingTypeBuffer) {
			id<MTLBufferBinding> x = (id)b;
			[o appendFormat:@"align %lu size %lu ", (unsigned long)x.bufferAlignment, (unsigned long)x.bufferDataSize];
			descType(o, x.bufferDataType, x.bufferStructType, nil, x.bufferPointerType, nil, 0);
		} else if (b.type == MTLBindingTypeThreadgroupMemory) {
			id<MTLThreadgroupBinding> x = (id)b;
			[o appendFormat:@"align %lu size %lu", (unsigned long)x.threadgroupMemoryAlignment, (unsigned long)x.threadgroupMemoryDataSize];
		} else if (b.type == MTLBindingTypeTexture) {
			id<MTLTextureBinding> x = (id)b;
			[o appendFormat:@"texture %lu data %lu depth %d length %lu", (unsigned long)x.textureType, (unsigned long)x.textureDataType, x.isDepthTexture, (unsigned long)x.arrayLength];
		}
		fprintf(stderr, "%s.%s: %s\n", part, b.name.UTF8String, o.UTF8String);
		char n[64];
		snprintf(n, sizeof n, "%s.%s", part, b.name.UTF8String);
		emit(n, "u8", o.UTF8String, strlen(o.UTF8String));
	}
}
static void reflection(void)
{
	if (begin("reflect.kernel")) {
		MTLComputePipelineReflection *r = nil;
		NSError *e = nil;
		id<MTLComputePipelineState> p = [dev newComputePipelineStateWithFunction:[lib(kRefl) newFunctionWithName:@"rf"] options:MTLPipelineOptionBindingInfo | MTLPipelineOptionBufferTypeInfo reflection:&r error:&e];
		if (!p) note(e.localizedDescription);
		descBindings("", r.bindings);
	}
	if (begin("reflect.render")) {
		id<MTLLibrary> l = lib(kRefl);
		MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
		d.vertexFunction = [l newFunctionWithName:@"rv"], d.fragmentFunction = [l newFunctionWithName:@"rfr"];
		d.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
		MTLRenderPipelineReflection *r = nil;
		NSError *e = nil;
		id<MTLRenderPipelineState> p = [dev newRenderPipelineStateWithDescriptor:d options:MTLPipelineOptionBindingInfo | MTLPipelineOptionBufferTypeInfo reflection:&r error:&e];
		if (!p) note(e.localizedDescription);
		descBindings("v", r.vertexBindings);
		descBindings("f", r.fragmentBindings);
	}
}

static void tables(void) // two tables of different types in an argument buffer, by encoder and by gpuResourceID
{
	for (int k = 0; k < 2; k++) {
		if (!begin("linked.table.%s", k ? "bindless" : "argbuf")) continue;
		NSError *e = nil;
		id<MTLLibrary> l = lib(kLink);
		if (!l) continue;
		NSMutableArray *f = [NSMutableArray array];
		for (NSString *n in @[ @"vec1", @"add2", @"vec2", @"mul3" ]) [f addObject:[l newFunctionWithName:n]];
		MTLComputePipelineDescriptor *cd = [MTLComputePipelineDescriptor new];
		cd.computeFunction = [l newFunctionWithName:@"tba"];
		cd.linkedFunctions = [MTLLinkedFunctions new];
		cd.linkedFunctions.functions = f;
		id<MTLComputePipelineState> p = [dev newComputePipelineStateWithDescriptor:cd options:0 reflection:nil error:&e];
		if (!p) { note(e.localizedDescription); continue; }
		MTLVisibleFunctionTableDescriptor *td = [MTLVisibleFunctionTableDescriptor new];
		td.functionCount = 2;
		id<MTLVisibleFunctionTable> a = [p newVisibleFunctionTableWithDescriptor:td], b = [p newVisibleFunctionTableWithDescriptor:td];
		if (!a || !b) { note(@"no function table"); continue; }
		for (int i = 0; i < 2; i++) [a setFunction:[p functionHandleWithFunction:f[i * 2 + 1]] atIndex:i], [b setFunction:[p functionHandleWithFunction:f[i * 2]] atIndex:i];
		id<MTLBuffer> o = buf(NULL, 64), args = buf(NULL, 256);
		if (k) {
			struct { int first; MTLResourceID a, b; } t = {1, a.gpuResourceID, b.gpuResourceID};
			memcpy(args.contents, &t, sizeof t);
		} else {
			id<MTLArgumentEncoder> en = [cd.computeFunction newArgumentEncoderWithBufferIndex:1];
			[en setArgumentBuffer:args offset:0];
			*(int *)[en constantDataAtIndex:0] = 1;
			[en setVisibleFunctionTable:a atIndex:1];
			[en setVisibleFunctionTable:b atIndex:2];
		}
		id<MTLCommandBuffer> cb = [queue commandBuffer];
		id<MTLComputeCommandEncoder> en = [cb computeCommandEncoder];
		[en setComputePipelineState:p];
		[en setBuffer:o offset:0 atIndex:0];
		[en setBuffer:args offset:0 atIndex:1];
		[en useResource:a usage:MTLResourceUsageRead];
		[en useResource:b usage:MTLResourceUsageRead];
		[en dispatchThreads:MTLSizeMake(16, 1, 1) threadsPerThreadgroup:MTLSizeMake(16, 1, 1)];
		[en endEncoding];
		if (finish(cb)) emit("", "f32:1e-5:1e-5", o.contents, 64);
	}
}

static void dispatch(void)
{
	tables();
	reflection();
	for (int k = 0; k < 4; k++) {
		static const char *n[] = {"threads", "groups", "indirect", "odd3d"};
		if (!begin("dispatch.%s", n[k])) continue;
		id<MTLComputePipelineState> p = kern(kDisp, @"pos");
		if (!p) continue;
		id<MTLBuffer> o = buf(NULL, 4096 * 4);
		uint32_t ind[4] = {99, 3, 2, 1};
		id<MTLCommandBuffer> cb = [queue commandBuffer]; id<MTLComputeCommandEncoder> en = [cb computeCommandEncoder];
		[en setComputePipelineState:p]; [en setBuffer:o offset:0 atIndex:0];
		if (k == 0) [en dispatchThreads:MTLSizeMake(13, 5, 1) threadsPerThreadgroup:MTLSizeMake(4, 4, 1)];
		if (k == 1) [en dispatchThreadgroups:MTLSizeMake(3, 2, 2) threadsPerThreadgroup:MTLSizeMake(4, 2, 1)];
		if (k == 2) [en dispatchThreadgroupsWithIndirectBuffer:buf(ind, 16) indirectBufferOffset:4 threadsPerThreadgroup:MTLSizeMake(5, 3, 1)];
		if (k == 3) [en dispatchThreads:MTLSizeMake(5, 3, 7) threadsPerThreadgroup:MTLSizeMake(2, 2, 3)];
		[en endEncoding];
		if (finish(cb)) emit("", "u32", o.contents, 4096 * 4);
	}
	if (begin("dispatch.stagein")) {
		MTLComputePipelineDescriptor *cd = [MTLComputePipelineDescriptor new];
		cd.computeFunction = [lib(kDisp) newFunctionWithName:@"sin_"];
		MTLStageInputOutputDescriptor *sd = [MTLStageInputOutputDescriptor stageInputOutputDescriptor];
		sd.attributes[0].format = MTLAttributeFormatUChar4Normalized; sd.attributes[0].bufferIndex = 1; sd.attributes[1].format = MTLAttributeFormatFloat2; sd.attributes[1].bufferIndex = 1; sd.attributes[1].offset = 4;
		sd.layouts[1].stride = 12; sd.layouts[1].stepFunction = MTLStepFunctionThreadPositionInGridX;
		cd.stageInputDescriptor = sd;
		NSError *e = nil;
		id<MTLComputePipelineState> p = [dev newComputePipelineStateWithDescriptor:cd options:0 reflection:nil error:&e];
		if (!p) note(e.localizedDescription);
		else {
			uint8_t in[8 * 12];
			for (int i = 0; i < 8; i++) { for (int c = 0; c < 4; c++) in[i * 12 + c] = (uint8_t)(i * 31 + c * 9); ((float *)(in + i * 12))[1] = (float)i; ((float *)(in + i * 12))[2] = (float)-i / 2; }
			id<MTLBuffer> o = buf(NULL, 128);
			if (run1(p, MTLSizeMake(8, 1, 1), @[], @[], @[ o, buf(in, sizeof in) ])) emit("", "f32:1e-5", o.contents, 128);
		}
	}
	for (int k = 0; k < 4; k++) { // every step function, narrow and packed formats, missing components
		static const char *N[] = {"x", "y", "xindexed", "yindexed32"};
		if (!begin("dispatch.stagein.%s", N[k])) continue;
		MTLComputePipelineDescriptor *cd = [MTLComputePipelineDescriptor new];
		cd.computeFunction = [lib(kDisp) newFunctionWithName:@"sin2"];
		MTLStageInputOutputDescriptor *sd = [MTLStageInputOutputDescriptor stageInputOutputDescriptor];
		static const MTLAttributeFormat F[7] = {MTLAttributeFormatShort2Normalized, MTLAttributeFormatUShort2, MTLAttributeFormatInt1010102Normalized, MTLAttributeFormatHalf2,
			MTLAttributeFormatChar, MTLAttributeFormatUChar4Normalized_BGRA, MTLAttributeFormatUInt1010102Normalized};
		static const int O[7] = {0, 4, 8, 12, 16, 20, 24};
		for (int i = 0; i < 7; i++) sd.attributes[i].format = F[i], sd.attributes[i].offset = O[i], sd.attributes[i].bufferIndex = i == 3 ? 3 : 1;
		sd.layouts[1].stride = 28; sd.layouts[1].stepFunction = MTLStepFunctionThreadPositionInGridX + k;
		sd.layouts[3].stride = 28; sd.layouts[3].stepFunction = MTLStepFunctionThreadPositionInGridY;
		sd.indexBufferIndex = 2;
		sd.indexType = k == 3 ? MTLIndexTypeUInt32 : MTLIndexTypeUInt16;
		cd.stageInputDescriptor = sd;
		NSError *e = nil;
		id<MTLComputePipelineState> p = [dev newComputePipelineStateWithDescriptor:cd options:0 reflection:nil error:&e];
		if (!p) { note(e.localizedDescription); continue; }
		uint8_t in[8 * 28];
		for (int i = 0; i < 8 * 28; i++) in[i] = (uint8_t)(i * 37 + i / 7 * 11);
		for (int i = 0; i < 8; i++) { __fp16 h[2] = {i * 1.5f, -i}; memcpy(in + i * 28 + 12, h, 4); }
		uint16_t i16[4] = {5, 0, 7, 2};
		uint32_t i32[4] = {6, 1, 3, 4};
		id<MTLBuffer> o = buf(NULL, 16 * 80);
		if (run1(p, MTLSizeMake(4, 4, 1), @[], @[], @[ o, buf(in, sizeof in), k == 3 ? buf(i32, sizeof i32) : buf(i16, sizeof i16), buf(in, sizeof in) ])) emit("", "f32:1e-5:1e-4", o.contents, 16 * 80);
	}
	if (begin("dispatch.tgmem")) {
		id<MTLComputePipelineState> p = kern(kDisp, @"tgm");
		if (p) {
			id<MTLBuffer> o = buf(NULL, 512);
			id<MTLCommandBuffer> cb = [queue commandBuffer]; id<MTLComputeCommandEncoder> en = [cb computeCommandEncoder];
			[en setComputePipelineState:p]; [en setBuffer:o offset:0 atIndex:0]; [en setThreadgroupMemoryLength:64 atIndex:0]; [en setThreadgroupMemoryLength:256 atIndex:1];
			[en dispatchThreads:MTLSizeMake(32, 1, 1) threadsPerThreadgroup:MTLSizeMake(16, 1, 1)]; [en endEncoding];
			if (finish(cb)) emit("", "f32", o.contents, 512);
		}
	}
}

// heaps used over and over, as Core Image and MPS do: what is released or made aliasable is room again
static void heaps(void)
{
	for (int k = 0; k < 3; k++) {
		if (!begin("heap.%s", (const char *[]){"released", "aliased", "full"}[k])) continue;
		MTLHeapDescriptor *hd = [MTLHeapDescriptor new];
		hd.size = 4 << 20;
		hd.storageMode = MTLStorageModePrivate;
		id<MTLHeap> h = [dev newHeapWithDescriptor:hd];
		if (!h) { note(@"no heap"); continue; }
		uint32_t r[6] = {0};
		NSMutableArray *keep = [NSMutableArray array];
		for (int i = 0; i < 40; i++) @autoreleasepool {
			MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:512 height:512 mipmapped:NO];
			td.storageMode = MTLStorageModePrivate;
			id<MTLTexture> t = [h newTextureWithDescriptor:td];
			if (!t) continue;
			r[0]++;
			r[1] += t.heap == h;
			if (k) [keep addObject:t];
			if (k == 1) { [t makeAliasable]; r[2] += t.isAliasable; }
		}
		r[0] = k == 2 ? r[0] <= 4 : r[0]; // how much a texture takes is the device's business
		r[1] = r[1] > 0;
		if (k == 0) r[3] = h.usedSize == 0;
		emit("", "u32", r, sizeof r);
	}
}

void computeGroups(void)
{
	heaps();
	simd();
	fast();
	functions();
	dispatch();
}
