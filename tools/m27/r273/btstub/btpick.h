// Which program answers for Bluetooth: Apple's bluetoothd, or this stub. No macOS calls here: test_btpick.c runs it on the host.
#pragma once
#include <stdbool.h>
#include <stdint.h>

// bluetoothd (26C62) drives a USB adapter only when the vendor and product its node shows are on this list; AnathemaBTFirmware
// shows every other adapter it has made ready under a number from it (btid.h there has the same list).
static inline bool btpick_listed(uint32_t vendor, uint32_t product) {
	static const uint32_t one[] = { 0x0b05190e, 0x0489e0d8, 0x0489e0e0, 0x0489e0f1, 0x0489e0f2, 0x0489e0f6, 0x0e8d7922, 0x13d33568 };
	if (vendor == 0x0a12 || vendor == 0x0a5c) return true;
	for (unsigned i = 0; i < sizeof one / sizeof *one; i++)
		if (one[i] == (vendor << 16 | product)) return true;
	return false;
}

// Bluetooth by its class, or in the same place of the maker's own class, as many Broadcom adapters say. The vendors above also
// make fingerprint and card readers.
static inline bool btpick_class(uint32_t class, uint32_t subclass, uint32_t protocol) {
	return (class == 0xe0 || class == 0xff) && subclass == 1 && protocol == 1;
}

// It takes the way to its controller from the board-id. Without one, or with a PC's own, it looks for a built-in PCIe one only,
// and starts again every 90 s for good whatever is plugged in. Says nothing about a Mac's id: some of those don't work either.
static inline bool btpick_board(const char *id, long len) {
	return len > 4 && id[0] == 'M' && id[1] == 'a' && id[2] == 'c' && id[3] == '-';
}

// bluetoothd ends itself when it can't use what is there, and launchd would start it again for good: about every 15 s, each
// time with a burst of work and log lines. After TRIES short runs in a row with the same adapters the stub answers until
// another adapter comes.
enum { BTPICK_SHORT = 120, BTPICK_TRIES = 4 }; // seconds (some of its failed starts take 90), runs

struct btpick {
	uint64_t adapters; // which ones were there: a sum over their registry ids, which are never used twice
	uint64_t started;  // seconds since the start of the PC
	uint32_t fails;    // short runs in a row
	uint32_t given_up;
};

// `was`: as left by the run before, all 0 = none. true: start bluetoothd. *was becomes what to leave for the next run.
static inline bool btpick_start(struct btpick *was, uint64_t adapters, uint64_t now) {
	bool same = was->started && was->started <= now && was->adapters == adapters;
	if (!same) *was = (struct btpick){ 0 };
	if (!adapters) return false;
	was->adapters = adapters;
	if (was->given_up) return false;
	was->fails = same && now - was->started < BTPICK_SHORT ? was->fails + 1 : 0;
	was->started = now ? now : 1;
	was->given_up = was->fails >= BTPICK_TRIES;
	return !was->given_up;
}
