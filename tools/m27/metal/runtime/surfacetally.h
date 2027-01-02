// SPDX-License-Identifier: MIT
// surfacetally.h: what the large surfaces cost, as one log line a minute and none while nothing happens: how often a picture went
// into a surface's pages (by the processor, with its time, or by the GPU) and which surfaces these were, and how many twins and
// busy marks (twin.h) the display driver refused. The log's other lines about them stop after the first few or show 1 in 64.
// A minute ends with the first thing counted after it; the line says how long it really was. Tested by tests/surfacetally.cpp.
#pragma once
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <algorithm>
#include <mutex>
#include <string>
#include <vector>

class AnaSurfaceTally {
	static const uint64_t kEvery = 60000000000; // ns
	static const size_t kNamed = 6, kKept = 64;  // a program that makes a new surface for every picture: only their count
	static const uint32_t kTold = 12;
	struct One { uint32_t sid, w, h; uint64_t n; };
	std::mutex lock;
	struct List : std::vector<One> { uint64_t more = 0; } copied, unmarked; // more: pictures of surfaces beyond kKept
	static void count(List &v, uint32_t sid, uint32_t w, uint32_t h)
	{
		auto it = std::find_if(v.begin(), v.end(), [&](const One &o) { return o.sid == sid && o.w == w && o.h == h; });
		if (it != v.end()) it->n++;
		else if (v.size() < kKept) v.push_back({sid, w, h, 1});
		else v.more++;
	}
	static std::string names(List &v)   // the busiest first, the rest as a count; v is empty afterwards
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
		if (v.more) s += ", and " + std::to_string(v.more) + " times further ones";
		v.clear();
		v.more = 0;
		return s;
	}
	uint64_t start = 0, cpu = 0, ns = 0, longest = 0, gpu = 0, twins = 0, marks = 0;
	uint64_t toldFrom = 0;
	uint32_t told = 0;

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
	// whether another surface may still get its own line: kTold a minute
	bool mayTell(uint64_t now)
	{
		std::lock_guard<std::mutex> g(lock);
		if (!toldFrom || now - toldFrom >= kEvery) toldFrom = now, told = 0;
		return told < kTold && ++told;
	}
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

// The one of this program. It stays: GPU work may still finish while the program ends.
inline AnaSurfaceTally &anaSurfaceTally()
{
	static AnaSurfaceTally &t = *new AnaSurfaceTally;
	return t;
}

// What the log may say about a surface's name. Programs choose it, so it can be a window's title or a file's name: only the
// window server's own two are written out ("SL.205:CaptureSurface": the number is anything).
static inline const char *anaSurfaceNameForLog(const char *name)
{
	if (!name || !*name) return "no name";
	if (!strcmp(name, "CoreDisplay Scanout")) return "CoreDisplay Scanout";
	if (!strncmp(name, "SL.", 3)) {
		const char *p = name + 3;
		while (*p >= '0' && *p <= '9') p++;
		if (p > name + 3 && !strcmp(p, ":CaptureSurface")) return "CaptureSurface";
	}
	return "another name";
}
