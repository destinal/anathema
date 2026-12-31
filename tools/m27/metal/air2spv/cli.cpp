// SPDX-License-Identifier: MIT
// air2spv CLI: translate a kernel from an AIR file (bitcode or bitcode wrapper) to SPIR-V, for tests on Linux.
//   air2spv FILE.air                         lists the kernels
//   air2spv FILE.air --stitch FUNCTION       a [[stitchable]] function's result and arguments, one per line
//   air2spv FILE.air KERNEL -o OUT.spv [-i OUT.json] [--subgroup N]
#include "air2spv.h"
#include <cstdio>
#include <cstring>
#include <fstream>
#include <iterator>
#include <sstream>

static std::string esc(const std::string &s)
{
	std::string o;
	for (char c : s) {
		if (c == '"' || c == '\\') o += '\\';
		o += c;
	}
	return o;
}

static std::string show(const air2spv::StitchType &t)
{
	using T = air2spv::StitchType;
	std::string s;
	switch (t.kind) {
	case T::Scalar: s = t.name; break;
	case T::Vector: s = t.name + std::to_string(t.rows); break;
	case T::Matrix: s = t.name + std::to_string(t.columns) + "x" + std::to_string(t.rows); break;
	case T::Struct:
		s = "struct " + t.name + " {";
		for (auto &m : t.members) s += " " + m.name + "@" + std::to_string(m.offset) + " " + show(m.type) + ";";
		return s + " } " + std::to_string(t.size);
	case T::Pointer: s = "pointer(" + std::to_string(t.addressSpace) + ") to " + show(t.element[0]); break;
	case T::Texture: s = t.name + "<" + show(t.element[0]) + ", " + t.access + ">"; break;
	case T::Sampler: s = "sampler"; break;
	default: s = "unknown";
	}
	return s;
}

int main(int argc, char **argv)
{
	if (argc < 2) {
		fprintf(stderr, "usage: air2spv FILE.air [KERNEL -o OUT.spv [-i OUT.json] [--subgroup N]]\n");
		return 2;
	}
	std::ifstream in(argv[1], std::ios::binary);
	std::vector<char> data((std::istreambuf_iterator<char>(in)), {});
	std::string err;
	if (argc == 2) {
		std::vector<std::string> names;
		if (!air2spv::listKernels(data.data(), data.size(), names, err)) {
			fprintf(stderr, "air2spv: %s\n", err.c_str());
			return 1;
		}
		for (auto &n : names) printf("%s\n", n.c_str());
		return 0;
	}
	if (argc == 4 && !strcmp(argv[2], "--stitch")) {
		air2spv::StitchInfo si;
		if (!air2spv::stitchInfo(data.data(), data.size(), argv[3], si, err)) {
			fprintf(stderr, "air2spv: %s\n", err.c_str());
			return 1;
		}
		printf("%s\n", !si.stitchable ? "not stitchable" : si.returnsVoid ? "void" : show(si.result).c_str());
		for (auto &a : si.args) printf("%s: %s\n", a.first.c_str(), show(a.second).c_str());
		return 0;
	}
	std::string kernel = argv[2], out, info;
	air2spv::Options opt;
	bool anyVs = false;
	opt.validate = true;
	opt.float64 = true; // the host test devices have shaderFloat64; --no-float64 for those without
	for (int i = 3; i < argc; i++) {
		if (!strcmp(argv[i], "-o") && i + 1 < argc) out = argv[++i];
		else if (!strcmp(argv[i], "-i") && i + 1 < argc) info = argv[++i];
		else if (!strcmp(argv[i], "--subgroup") && i + 1 < argc) opt.subgroupSize = atoi(argv[++i]);
		else if (!strcmp(argv[i], "--no-bounds")) opt.boundsChecks = false;
		else if (!strcmp(argv[i], "--no-float64")) opt.float64 = false;
		else if (!strcmp(argv[i], "--no-float16")) opt.float16 = false;
		else if (!strcmp(argv[i], "--split-unaligned")) opt.splitUnaligned = 16;
		else if (!strcmp(argv[i], "--split-unaligned=4")) opt.splitUnaligned = 4;
		else if (!strcmp(argv[i], "--branch-checks")) opt.branchChecks = true;
		else if (!strcmp(argv[i], "--null-guard")) opt.nullGuard = true;
		else if (!strcmp(argv[i], "--copy-calls")) opt.copyCalls = true;
		else if (!strcmp(argv[i], "--keep-flow")) opt.keepFlow = true;
		else if (!strcmp(argv[i], "--any-vs")) anyVs = true; // fragment, for measuring: as if a vertex function had every output it asks for
		else if (!strcmp(argv[i], "--fixed")) opt.fixedBindings = true;
		else if (!strcmp(argv[i], "--no-storage-read")) opt.storageRead = false;
		else if (!strcmp(argv[i], "--vs") && i + 2 < argc) { // fragment: link against this vertex function
			std::ifstream vin(argv[i + 1], std::ios::binary);
			std::vector<char> vd((std::istreambuf_iterator<char>(vin)), {});
			std::vector<uint32_t> vspv;
			air2spv::KernelInfo vki;
			if (!air2spv::translate(vd.data(), vd.size(), argv[i + 2], opt, vspv, vki, err)) {
				fprintf(stderr, "air2spv: vertex %s: %s\n", argv[i + 2], err.c_str());
				return 1;
			}
			opt.link = vki.varyings;
			opt.firstBinding = (uint32_t)vki.bindings.size();
			i += 2;
		}
	}
	std::vector<uint32_t> spv;
	air2spv::KernelInfo ki;
	bool ok = air2spv::translate(data.data(), data.size(), kernel, opt, spv, ki, err);
	while (!ok && anyVs && err.rfind("link: fragment input '", 0) == 0 && opt.link.size() < 64) {
		std::string key = err.substr(22, err.find("' ", 22) - 22);
		bool there = false;
		for (auto &l : opt.link)
			if (l.key == key) { // there, but of the wrong type
				there = true;
				l.kind = l.kind == 'f' ? 'u' : 'i';
			}
		if (!there) {
			air2spv::IfaceVar v;
			v.key = key;
			v.location = (uint32_t)opt.link.size();
			opt.link.push_back(v);
		}
		ki = {};
		spv.clear();
		ok = air2spv::translate(data.data(), data.size(), kernel, opt, spv, ki, err);
	}
	if (!ok) {
		fprintf(stderr, "air2spv: %s: %s\n", kernel.c_str(), err.c_str());
		return 1;
	}
	if (!out.empty()) {
		std::ofstream o(out, std::ios::binary);
		o.write((const char *)spv.data(), spv.size() * 4);
	}
	if (!info.empty()) {
		std::ostringstream j;
		j << "{\"name\":\"" << esc(ki.name) << "\",\"buffers\":[";
		for (size_t i = 0; i < ki.buffers.size(); i++) {
			auto &bf = ki.buffers[i];
			j << (i ? "," : "") << "{\"index\":" << bf.index << ",\"space\":" << bf.addressSpace << ",\"read\":" << bf.read
			  << ",\"write\":" << bf.write << ",\"size\":" << bf.typeSize << ",\"align\":" << bf.typeAlign << ",\"type\":\""
			  << esc(bf.typeName) << "\",\"name\":\"" << esc(bf.argName) << "\"}";
		}
		j << "],\"threadgroup\":[";
		for (size_t i = 0; i < ki.threadgroupArgs.size(); i++)
			j << (i ? "," : "") << "{\"index\":" << ki.threadgroupArgs[i].index << ",\"align\":" << ki.threadgroupArgs[i].typeAlign << "}";
		j << "],\"static_tg\":" << ki.staticThreadgroupBytes << ",\"const_bytes\":" << ki.constantData.size()
		  << ",\"barrier\":" << ki.usesBarrier << ",\"simd\":" << ki.usesSimdgroup << ",\"simd_emulated\":" << ki.simdEmulated;
		auto list = [&](const char *name, const std::vector<air2spv::IfaceVar> &v) {
			j << ",\"" << name << "\":[";
			for (size_t i = 0; i < v.size(); i++)
				j << (i ? "," : "") << "{\"location\":" << v[i].location << ",\"comps\":" << v[i].comps << ",\"kind\":\"" << v[i].kind
				  << "\",\"key\":\"" << esc(v[i].key) << "\"}";
			j << "]";
		};
		list("vertex_inputs", ki.vertexInputs);
		list("varyings", ki.varyings);
		list("render_targets", ki.renderTargets);
		j << ",\"textures\":[";
		for (size_t i = 0; i < ki.textures.size(); i++)
			j << (i ? "," : "") << "{\"index\":" << ki.textures[i].index << ",\"count\":" << ki.textures[i].count << ",\"access\":"
			  << ki.textures[i].access << ",\"type\":\"" << esc(ki.textures[i].typeName) << "\"}";
		j << "],\"samplers\":[";
		for (size_t i = 0; i < ki.samplers.size(); i++) j << (i ? "," : "") << ki.samplers[i].index;
		j << "],\"const_samplers\":" << ki.constSamplers.size() << ",\"fetched_targets\":" << ki.fetchedTargets
		  << ",\"required_tg\":[" << ki.requiredThreadsPerThreadgroup[0] << "," << ki.requiredThreadsPerThreadgroup[1] << ","
		  << ki.requiredThreadsPerThreadgroup[2] << "],\"checked\":" << ki.checkedAccesses << ",\"unchecked\":" << ki.uncheckedAccesses;
		if (opt.fixedBindings) {
			j << ",\"bindings\":[";
			for (size_t i = 0; i < ki.bindings.size(); i++) {
				auto &x = ki.bindings[i];
				j << (i ? "," : "") << "{\"binding\":" << x.binding << ",\"kind\":" << (int)x.kind << ",\"index\":" << x.index << ",\"level\":" << x.level
				  << ",\"variant\":" << x.variant << ",\"const\":" << x.constSampler << ",\"default\":" << x.defaultSampler << ",\"buffer\":" << x.buffer << ",\"offset\":" << x.offset << "}";
			}
			j << "]";
		}
		j << ",\"stage\":" << (int)ki.stage << ",\"depth\":" << ki.writesDepth << ",\"discard\":" << ki.usesDiscard << "}\n";
		std::ofstream o(info);
		o << j.str();
		if (!ki.constSamplers.empty() || !ki.bindings.empty()) { // for the Linux harness (harness/vktex.h)
			std::ofstream t(info + ".bind");
			for (auto &c : ki.constSamplers)
				t << "constsampler " << c.minFilter << " " << c.magFilter << " " << c.mipFilter << " " << c.sAddress << " " << c.tAddress << " " << c.rAddress << " " << c.compare << "\n";
			for (auto &x : ki.bindings)
				t << "binding " << x.binding << " " << (int)x.kind << " " << x.index << " " << x.level << " " << x.variant << " " << x.constSampler << " " << x.defaultSampler << " " << x.buffer << " " << x.offset << "\n";
		}
		if (!ki.constantData.empty()) {
			std::ofstream c(info + ".const", std::ios::binary);
			c.write((const char *)ki.constantData.data(), ki.constantData.size());
		}
	}
	fprintf(stderr, "air2spv: %s: %zu words, accesses %u checked, %u without a known buffer\n", kernel.c_str(), spv.size(), ki.checkedAccesses,
	        ki.uncheckedAccesses);
	return 0;
}
