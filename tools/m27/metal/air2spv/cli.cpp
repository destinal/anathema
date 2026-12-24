// SPDX-License-Identifier: MIT
// air2spv CLI: translate a kernel from an AIR file (bitcode or bitcode wrapper) to SPIR-V, for tests on Linux.
//   air2spv FILE.air                         lists the kernels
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
		else if (!strcmp(argv[i], "--branch-checks")) opt.branchChecks = true;
		else if (!strcmp(argv[i], "--copy-calls")) opt.copyCalls = true;
		else if (!strcmp(argv[i], "--keep-flow")) opt.keepFlow = true;
		else if (!strcmp(argv[i], "--any-vs")) anyVs = true; // fragment, for measuring: as if a vertex function had every output it asks for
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
		j << ",\"stage\":" << (int)ki.stage << ",\"depth\":" << ki.writesDepth << ",\"discard\":" << ki.usesDiscard << "}\n";
		std::ofstream o(info);
		o << j.str();
		if (!ki.constantData.empty()) {
			std::ofstream c(info + ".const", std::ios::binary);
			c.write((const char *)ki.constantData.data(), ki.constantData.size());
		}
	}
	fprintf(stderr, "air2spv: %s: %zu words, accesses %u checked, %u without a known buffer\n", kernel.c_str(), spv.size(), ki.checkedAccesses,
	        ki.uncheckedAccesses);
	return 0;
}
