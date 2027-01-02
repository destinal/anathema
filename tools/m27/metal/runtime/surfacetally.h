// SPDX-License-Identifier: MIT
// surfacetally.h: what the large surfaces cost, as one log line a minute and none while nothing happens: how often a picture went
// into a surface's pages (by the processor, with its time, or by the GPU) and which surfaces these were, and how many twins and
// busy marks (twin.h) the display driver refused. The log's other lines about them stop after the first few or show 1 in 64.
// A minute ends with the first thing counted after it; the line says how long it really was. Tested by tests/surfacetally.cpp.
#pragma once
#include <stdint.h>
#include <stdio.h>
#include <algorithm>
#include <mutex>
#include <string>
#include <vector>

class AnaSurfaceTally {
	static const uint64_t kEvery = 60000000000; // ns
	static const size_t kNamed = 6;
	struct One { uint32_t sid, w, h; uint64_t n; };
	std::mutex lock;
	std::vector<One> copied, unmarked;
	static void count(std::vector<One> &v, uint32_t sid, uint32_t w, uint32_t h)
	{
		auto it = std::find_if(v.begin(), v.end(), [&](const One &o) { return o.sid == sid && o.w == w && o.h == h; });
		if (it != v.end()) it->n++;
		else v.push_back({sid, w, h, 1});
	}
	static std::string names(std::vector<One> &v)   // the busiest first, the rest as a count; v is empty afterwards
	{
		std::string s;
		char b[96];
		std::stable_sort(v.begin(), v.end(), [](const One &a, const One &b) { return a.n > b.n; });
		for (size_t i = 0; i < v.size() && i < kNamed; i++) {
			if (v[i].w) snprintf(b, sizeof b, "%s surface %u %ux%u %llu times", i ? "," : ":", v[i].sid, v[i].w, v[i].h, (unsigned long long)v[i].n);
			else snprintf(b, sizeof b, "%s surface %u %llu times", i ? "," : ":", v[i].sid, (unsigned long long)v[i].n);
			s += b;
		}
		if (v.size() > kNamed) s += ", " + std::to_string(v.size() - kNamed) + " others";
		v.clear();
		return s;
	}
	uint64_t start = 0, cpu = 0, ns = 0, longest = 0, gpu = 0, twins = 0, marks = 0;

	std::string due(uint64_t now)   // with the lock held, after counting
	{
		if (!start) start = now;
		if (now - start < kEvery) return std::string();
		char b[160];
		snprintf(b, sizeof b, "surfaces, last %llu s: %llu copied into their pages by the processor (%.1f ms, longest %.2f ms), %llu by the GPU",
		         (unsigned long long)((now - start) / 1000000000), (unsigned long long)cpu, ns / 1e6, longest / 1e6, (unsigned long long)gpu);
		std::string s = b;
		s += names(copied);
		snprintf(b, sizeof b, "; refused: %llu twins, %llu busy marks", (unsigned long long)twins, (unsigned long long)marks);
		s += b;
		s += names(unmarked);
		start = now, cpu = ns = longest = gpu = twins = marks = 0;
		return s;
	}

public:
	// each returns the line to log, mostly an empty one. took: the processor's time, 0 for a copy by the GPU
	std::string copy(uint32_t sid, uint32_t w, uint32_t h, uint64_t took, uint64_t now)
	{
		std::lock_guard<std::mutex> g(lock);
		count(copied, sid, w, h);
		if (took) cpu++, ns += took, longest = std::max(longest, took);
		else gpu++;
		return due(now);
	}
	std::string refusedTwin(uint64_t now)
	{
		std::lock_guard<std::mutex> g(lock);
		twins++;
		return due(now);
	}
	std::string refusedMark(uint32_t sid, uint64_t now)
	{
		std::lock_guard<std::mutex> g(lock);
		marks++;
		count(unmarked, sid, 0, 0);
		return due(now);
	}
};
