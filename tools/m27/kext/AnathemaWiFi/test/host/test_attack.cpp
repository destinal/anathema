/*
 * A stranger in radio range against the driver's own receive functions (host test on kit.h): forged and replayed frames around a block ack
 * session, a joined station that is not to lose what the access point really sends, take what it didn't, or be kept busy for ever.
 *
 * Copyright (c) 2026 the Anathema project. SPDX-License-Identifier: BSD-3-Clause
 */
#include "../../src/iwl/IwlBackend.cpp"
#include "fake_card.h"
#include "joined.h"

static int bad;
static const char *card;
#define T(c, what) do { if (!(c)) { bad++; printf("FAIL %s: %s\n", card, what); } } while (0)

static void session(Joined &j, uint16_t ssn, bool amsdu = true)
{
	j.addba(ssn, 0, amsdu);
	j.b->serveBlockAck();
}

static void ordinary(const FakeCard &c)
{
	Joined j(c);
	session(j, 10);
	T(j.b->rxBa.r.on && j.b->baMade && j.b->rxBaid == 3, "session made");
	T(j.got(10, 1, 1), "first frame");
	T(!j.got(12, 3, 3), "a frame after a hole waits");
	T(j.got(11, 2, 2) || j.cl.packets == 3, "hole filled");
	T(j.cl.packets == 3 && j.cl.last[14] == 3, "both came, in order");
	j.got(14, 5, 5);
	j.wait(200);
	T(j.cl.packets == 4, "a hole that is never filled is given up after 100 ms");
	T(j.got(4095 & 15, 6, 6), "next");
}

/* the sequence number is not protected: a replay of a frame that still waits may not take the place of a real one, nor move the window */
static void replayHeld(const FakeCard &c)
{
	Joined j(c);
	session(j, 10);
	j.got(10, 1, 1);
	j.got(12, 3, 3);                        /* waits for 11 */
	j.got(13, 3, 3);                        /* replayed as 13 */
	j.got(11, 2, 2);
	j.got(13, 4, 4);
	T(j.cl.packets == 4 && j.cl.last[14] == 4, "a replay of a waiting frame took the next one's place");
	j.got(15, 6, 6);
	j.got(1500, 6, 6);                      /* and far ahead */
	j.got(14, 5, 5);
	for (uint16_t i = 16; i < 40; i++)
		j.got(i, i - 9u, (uint8_t)i);
	T(j.cl.packets == 4 + 2 + 24, "a replay of a waiting frame moved the window: genuine frames lost");
}

/* one window further on it has the same place as the frame that waits, but it is not that frame */
static void replaySamePlace(const FakeCard &c)
{
	Joined j(c);
	session(j, 10);
	j.got(10, 1, 1);
	j.got(12, 3, 3);                        /* waits for 11 */
	j.got(12 + 64, 3, 3);
	j.got(12 + 20 * 64, 3, 3);
	j.got(11, 2, 2);
	for (uint16_t i = 13; i < 40; i++)
		j.got(i, i - 9u, (uint8_t)i);
	T(j.cl.packets == 30, "a replay of a waiting frame, a window further on, moved the window");
}

/* the same with a frame that macOS has already */
static void replayOld(const FakeCard &c)
{
	Joined j(c);
	session(j, 10);
	j.got(10, 1, 1);
	j.got(11, 2, 2);
	j.got(13, 2, 2);
	j.got(1500, 1, 1);
	unsigned n = 0;
	for (uint16_t i = 12; i < 40; i++)
		n += j.got(i, i, (uint8_t)i);
	T(n == 28 && j.cl.packets == 30, "a replay of an old frame moved the window or took a place");
}

/* before the keys anybody can write a frame in clear: it may not move the window of the session that the real frames use */
static void clearBeforeKeys(const FakeCard &c)
{
	Joined j(c);
	j.b->keysSet = false;
	j.b->linkState = kLinkKeying;
	session(j, 10);
	j.got(1200, 0, 9);
	j.got(1300, 0, 9);
	j.b->keysSet = true;
	j.b->linkState = kLinkUp;
	unsigned n = 0;
	for (uint16_t i = 10; i < 40; i++)
		n += j.got(i, i, (uint8_t)i);
	T(n == 30, "frames in clear before the keys moved the window: genuine frames lost");
	T(!j.got(40, 0, 9), "a frame in clear was taken in a protected network");
}

/* a frame sealed with a key that isn't ours: its number counts for nothing */
static void unsealed(const FakeCard &c)
{
	Joined j(c);
	session(j, 10);
	j.got(10, 1, 1);
	j.got(900, 5000, 9, false);
	j.got(11, 5001, 9, false);
	unsigned n = 0;
	for (uint16_t i = 11; i < 40; i++)
		n += j.got(i, i, (uint8_t)i);
	T(n == 29 && j.cl.packets == 30, "frames that did not decrypt moved the window or took a place");
}

/* a forged association answer and request after the network was left: nothing of it may reach the next join */
static void afterLeaving(const FakeCard &c)
{
	Joined j(c);
	j.b->doDisconnect(3, false);
	T(j.b->linkState == kLinkDown, "left");
	j.assocAnswer();
	T(!j.b->assocDone, "an association answer nobody asked for was taken");
	j.addba(77);
	T(!j.b->rxBa.r.on, "a block ack session without an association");
}

/* requests without end: the driver's waits must end all the same */
static void flood(const FakeCard &c)
{
	Joined j(c);
	j.meanwhile = [](Joined &k) { static bool in; if (!in && !k.b->cmdWaiting) { in = true; k.addba((uint16_t)rand() & 0xfff); in = false; } };
	uint64_t t = nowMs();
	struct Stop {};
	static unsigned most; most = 0;
	kitOnSleep = [] { Joined &k = *Joined::it; k.answer(); if (++most > 20000) throw Stop(); if (k.meanwhile) k.meanwhile(k); };
	try { j.b->waitServing(EV_SCAN_DONE, 500); } catch (Stop &) { most = 0; }
	T(most && nowMs() - t < 1500, "requests without end keep the control thread from its other work");
}

/* log lines anybody can cause must have an end */
static void logs(const FakeCard &c)
{
	Joined j(c);
	kitLogLines = 0;
	for (int i = 0; i < 1000; i++) {
		j.addba(5, 3);
		const uint8_t d[6] = { 3, 2, 0, 8, 1, 0 };
		j.action(d, sizeof d);
		j.b->serveBlockAck();
		j.b->txq[0].read = j.b->txq[0].write & (kDataQueueSize - 1);
	}
	T(kitLogLines < 100, "forged block ack frames fill the log");
}

/* A-MSDUs are off (anx_amsdu_on): said so in the answer, and none is taken, in clear or encrypted, whole or in parts */
static void amsdu(const FakeCard &c)
{
	Joined j(c);
	j.b->txq[0].read = j.b->txq[0].write;
	session(j, 10);
	const uint8_t *s = j.sent();
	T(s[0] == 0xd0 && s[24 + 1] == 1 && !(s[24 + 5] & 1), "the answer promises to take A-MSDUs");
	j.got(10, 1, 1);
	uint32_t n = j.data(11, 2, 2);
	j.rx(n, true, 0);
	n = j.data(11, 2, 3);
	j.rx(n, true, 0x81);
	T(j.cl.packets == 1, "parts of an A-MSDU taken");
	T(j.b->stats.dropAmsdu == 1, "an A-MSDU is counted once");
	T(strstr(kitLastLog, "said no to: 1 dropped"), "nothing in the log while pages hang");
	j.got(12, 3, 4);
	j.wait(200);
	T(j.cl.packets == 2 && j.cl.last[14] == 4, "the frame after it");
	n = j.data(13, 4, 5);
	j.frame[24] |= 0x80;
	j.rx(n);
	T(j.cl.packets == 2, "a whole A-MSDU taken");
	T(j.b->stats.dropAmsdu == 2, "a whole one is counted");
	j.got(14, 5, 6);
	j.wait(200);
	T(j.cl.packets == 3 && j.cl.last[14] == 6, "the frame after that");
	n = j.data(15, 6, 7);
	j.frame[1] |= 4;
	j.rx(n);
	n = j.data(15, 6, 7);
	j.frame[22] |= 1;
	j.rx(n);
	T(j.cl.packets == 3, "a fragment taken");
}

/* a new pairwise key: the old key's frames before, the new one's from 1 on, and an old one replayed after it is not taken */
static void rekey(const FakeCard &c)
{
	Joined j(c);
	session(j, 10);
	j.got(10, 1000, 1);
	j.got(12, 1002, 3);
	uint8_t key[16] = { 5 };
	T(j.b->installKey(true, 0, key, 16, nullptr) == kWiFiOK, "new key");
	T(j.cl.packets == 2, "what waited came with the old key");
	T(j.got(13, 1, 4) && j.got(14, 2, 5), "frames of the new key");
	T(!j.got(15, 2, 6), "a replay under the new key");
}

/* everything ends while frames wait, and the card's software dies: no frame after it, no lock left */
static void ends(const FakeCard &c)
{
	for (int how = 0; how < 4; how++) {
		Joined j(c);
		session(j, 10);
		j.got(10, 1, 1);
		for (uint16_t i = 12; i < 40; i++)
			j.got(i, i, (uint8_t)i);
		T(j.cl.packets == 1 && j.b->rxBa.r.kept == 28, "28 wait");
		if (how == 0) j.b->doDisconnect(3, true);
		if (how == 1) j.b->powerOff();
		if (how == 2) { j.b->fwDead = true; j.b->dropDevice(kWiFiErrIO); }
		if (how == 3) IwlBackend::onSleepWake(j.b, nullptr, kIOMessageSystemWillSleep, nullptr, nullptr, 0);
		T(!j.b->rxBa.r.on && !j.b->rxBa.r.kept, "the session outlived its network");
		j.wait(300);
		T(j.cl.packets == 1, "waiting frames were handed on after the end");
	}
}

int main()
{
	for (auto &c : kCards) {
		if (c.device == 0x2526) continue;       /* no 802.11n there */
		card = c.name;
		ordinary(c); replayHeld(c); replaySamePlace(c); replayOld(c); clearBeforeKeys(c); unsealed(c); afterLeaving(c); flood(c); logs(c); amsdu(c); rekey(c); ends(c);
	}
	if (kitMallocLive || kitDmaLive) { bad++; printf("FAIL %ld pieces of memory, %ld DMA blocks left\n", kitMallocLive, kitDmaLive); }
	printf("test_attack: %s\n", bad ? "FAILED" : "ok");
	return bad != 0;
}
