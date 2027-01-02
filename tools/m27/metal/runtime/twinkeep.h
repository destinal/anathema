// twinkeep.h: which images keep a twin on the display (twin.h). At most kMax; the one written longest ago gives way, and only when
// it was not written for kLive: with more surfaces on the screens than that, the others are shown from their pages and ask for no
// twin, else the surfaces would take it from each other at every frame. The caller holds the lock. Tested by tests/twinkeep.cpp.
#pragma once
#include <stddef.h>
#include <stdint.h>
#include <algorithm>
#include <utility>
#include <vector>

template <class Image> class AnaTwinKeep {
	static const size_t kMax = 4;
	static const uint64_t kLive = 1000000000; // ns
	std::vector<std::pair<Image, uint64_t>> kept; // written longest ago first
	auto find(const Image &im)
	{
		return std::find_if(kept.begin(), kept.end(), [&](const auto &e) { return e.first == im; });
	}

public:
	bool room(const Image &im, uint64_t now) { return kept.size() < kMax || find(im) != kept.end() || now - kept.front().second >= kLive; }
	void wrote(const Image &im, uint64_t now)
	{
		auto it = find(im);
		if (it == kept.end()) return;
		it->second = now;
		std::rotate(it, it + 1, kept.end());
	}
	// it has a twin now; returns the one that must give its own up, or nothing
	Image add(const Image &im, uint64_t now)
	{
		auto it = find(im);
		if (it != kept.end()) kept.erase(it);
		kept.emplace_back(im, now);
		if (kept.size() <= kMax) return Image();
		Image old = kept.front().first;
		kept.erase(kept.begin());
		return old;
	}
};
