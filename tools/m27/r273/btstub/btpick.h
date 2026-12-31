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
// another adapter comes, or a rest is over. Then one try; if that is short too, the next rest. The first ones are short: it also
// hangs now and then with a good adapter when Bluetooth is switched off and on, is ended three times in a row for that, and a
// built-in adapter can't be plugged in again. Later ones are long, for an adapter it can never use.
enum { BTPICK_SHORT = 120, BTPICK_TRIES = 4 }; // seconds (some of its failed starts take 90), runs
static const uint16_t btpick_rests[] = { 20, 60, 180, 600, 1800, 3600 }; // seconds; the last one for good

struct btpick {
	uint64_t adapters; // which ones were there: a sum over their registry ids, which are never used twice
	uint64_t started;  // seconds since the start of the PC
	uint32_t fails;    // short runs in a row; TRIES: at rest since `started`
	uint32_t given_up; // how often in a row
};

// at rest: seconds until the next try; else 0
static inline uint64_t btpick_left(const struct btpick *b, uint64_t now) {
	if (b->fails < BTPICK_TRIES) return 0;
	const uint32_t last = sizeof btpick_rests / sizeof *btpick_rests - 1, i = b->given_up ? b->given_up - 1 : 0;
	uint64_t over = b->started + btpick_rests[i < last ? i : last];
	return over > now ? over - now : 0;
}

// `was`: as left by the run before, all 0 = none. true: start bluetoothd. *was becomes what to leave for the next run.
static inline bool btpick_start(struct btpick *was, uint64_t adapters, uint64_t now) {
	bool same = was->started && was->started <= now && was->adapters == adapters;
	if (!same) *was = (struct btpick){ 0 };
	if (!adapters) return false;
	was->adapters = adapters;
	if (btpick_left(was, now)) return false;
	if (was->fails >= BTPICK_TRIES) was->fails = BTPICK_TRIES - 1; // rested: one try
	else if (same && now - was->started < BTPICK_SHORT) was->fails++;
	else was->fails = was->given_up = 0;
	was->started = now ? now : 1;
	if (was->fails < BTPICK_TRIES) return true;
	was->given_up++;
	return false;
}
