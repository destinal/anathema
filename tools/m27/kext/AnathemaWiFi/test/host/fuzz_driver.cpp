/*
 * The driver's own receive functions under what a stranger or a broken access point can send, while the station joins, transfers, gets new keys,
 * leaves, sleeps and loses its card: ./fuzz_driver ROUNDS SEED. Packets lie in buffers of exactly their length, so the address sanitizer sees every
 * byte too far; kit.h ends the program over a wait or an allocation under a spin lock. And every packet that reaches macOS in a protected network
 * is asked for its papers: encrypted by the access point, whole, not in several pieces, and never seen before.
 *
 * Copyright (c) 2026 the Anathema project. SPDX-License-Identifier: BSD-3-Clause
 */
#include "../../src/iwl/IwlBackend.cpp"
#include "fake_card.h"
#include "joined.h"
#include <vector>

static uint32_t r32() { return (uint32_t)rand() << 16 ^ (uint32_t)rand(); }
static bool one(uint32_t n) { return r32() % n == 0; }

struct Paper { uint16_t sn; uint64_t pn; bool genuine, taken; };
static std::vector<Paper> papers;
static unsigned long handed, joins, sessions, rekeys, ringPasses, linkUps;

struct Air {
	Joined &j; IwlBackend *b;
	uint16_t sn = 100; uint64_t pn = 1;
	const char *what = "";
	explicit Air(Joined &x) : j(x), b(x.b) {}

	/* what reached macOS since the last look */
	void look()
	{
		for (auto &p : j.cl.all) {
			if (p.size() < 18 || p[12] != 0x08 || p[13] != 0x00) continue;
			uint32_t id; memcpy(&id, &p[14], 4);
			handed++;
			if (b->openNet) continue;
			KIT_CHECK(id < papers.size() && papers[id].genuine, "a packet the access point never sealed was handed on (%u of %zu, link %u, keys %d, %s, last pn %lu, now %lu; %s)", id,
			    papers.size(), b->linkState, b->keysSet, what, (unsigned long)b->rxPtk.last[0], (unsigned long)pn, kitLastLog);
			KIT_CHECK(!papers[id].taken, "packet %u was handed on twice", id);
			papers[id].taken = true;
		}
		j.cl.all.clear();
	}
	void deliver(uint32_t n, bool good, int part = -1, int nssn = -1)
	{
		if (!one(6)) { j.rx(n, good, part, nssn); return; }
		/* through the ring, with a buffer number that may be nonsense */
		uint8_t frame[4096]; memcpy(frame, j.frame, sizeof frame);
		j.dry = true; j.rx(n, good, part, nssn); j.dry = false;
		uint32_t slot = b->rxRead & (kRxQueueSize - 1), vid = slot + 1, len = j.dryLen;
		if (len + 4 > kRbSize) return;
		uint8_t *rb = b->rxBufs.va + (size_t)(vid - 1) * kRbSize;
		memset(rb, 0xff, kRbSize);
		memcpy(rb, &len, 4); memcpy(rb + 4, j.pkt, len);
		if (one(8)) vid = one(2) ? 0 : kRxQueueSize + 1 + r32() % 3000;
		if (b->gen3) { auto *d = (iwl_rx_completion_desc *)b->rxUsed.va + slot; memset(d, 0, sizeof *d); d->rbid = (uint16_t)vid; }
		else ((uint32_t *)b->rxUsed.va)[slot] = vid;
		((iwl_rb_status *)b->rxStatus.va)->closed_rb_num = (uint16_t)(slot + 1);
		b->wl->closeGate(); b->rxHandle(); b->wl->openGate();
		ringPasses++;
	}
	uint32_t seal(uint16_t s, uint64_t p, uint32_t id)
	{
		uint32_t n = j.data(s, p, 0, 20 + r32() % 1400);
		memcpy(j.frame + (p ? 42 : 34), &id, 4);
		return n;
	}
	void genuine()
	{
		uint32_t id = (uint32_t)papers.size();
		papers.push_back({ sn, pn, true, false });
		uint32_t n = seal(sn, pn, id);
		sn = (sn + 1) & 0xfff; pn++;
		if (one(30)) return;            /* lost on the way */
		deliver(n, true, -1, one(3) ? sn : -1);
	}
	void forged()
	{
		uint32_t id = (uint32_t)papers.size(), n;
		uint32_t kind = r32() % 9;
		static const char *const names[] = { "replay", "replay", "replay", "clear", "unsealed", "a-msdu", "fragment", "addba", "delba" };
		what = names[kind];
		switch (kind) {
		case 0: case 1: case 2: {       /* a replay, its number and flags changed: nothing of that is protected */
			if (papers.empty()) return;
			uint32_t back = r32() % (papers.size() < 80 ? (uint32_t)papers.size() : 80u);
			id = (uint32_t)papers.size() - 1 - back;
			Paper p = papers[id];
			if (!p.genuine || p.pn >= pn || p.pn + 200 < pn) return;        /* of an older key: would not decrypt */
			n = seal(one(2) ? p.sn : (uint16_t)(r32() & 0xfff), p.pn, id);
			if (one(3)) j.frame[1] |= 8;
			deliver(n, true);
			return;
		}
		case 3:                         /* in clear */
			papers.push_back({ 0, 0, false, false });
			deliver(seal((uint16_t)r32() & 0xfff, 0, id), true); return;
		case 4:                         /* sealed with nothing we know */
			papers.push_back({ 0, 0, false, false });
			deliver(seal((uint16_t)r32() & 0xfff, r32(), id), false); return;
		case 5:                         /* an A-MSDU, whole or in parts */
			papers.push_back({ 0, 0, false, false });
			n = seal(sn, pn + 5, id);
			if (one(2)) { j.frame[24] |= 0x80; deliver(n, true); }
			else deliver(n, true, (int)(r32() & 0x83));
			return;
		case 6:                         /* a fragment */
			papers.push_back({ 0, 0, false, false });
			n = seal(sn, pn + 5, id);
			if (one(2)) j.frame[1] |= 4; else j.frame[22] |= 1 + (r32() % 15);
			deliver(n, true); return;
		case 7: j.addba((uint16_t)r32() & 0xfff, one(4) ? (uint8_t)(r32() % 16) : 0, one(2), (uint16_t)(r32() % 1024)); return;
		default: {
			uint8_t d[6] = { 3, 2, 0, (uint8_t)(one(2) ? 8 : r32()), 1, 0 };
			j.action(d, one(3) ? r32() % 7 : 6);
		}
		}
	}
	/* a management frame or a notification with a few bytes spoiled or cut */
	void junk()
	{
		uint8_t *f = j.frame;
		uint32_t n;
		static const uint8_t subs[] = { 0x80, 0x50, 0xb0, 0x10, 0x30, 0xc0, 0xa0, 0xd0, 0x88, 0x08, 0xc8, 0x40 };
		if (one(6)) {                   /* the card's own messages: another baid, numbers from a forged request */
			uint8_t a[4 + 32] = {};
			a[0] = one(2) ? FRAME_RELEASE : BAR_FRAME_RELEASE; a[3] = 0x80;
			for (auto i = 4u; i < sizeof a; i++) a[i] = one(3) ? (uint8_t)r32() : 0;
			if (one(2)) a[4] = a[4 + 7] = 3;
			uint32_t k = one(4) ? 4 + r32() % 12 : 4 + 8;
			std::vector<uint8_t> x(a, a + k);
			j.card(x.data(), k);
			return;
		}
		n = beacon(subs[r32() % sizeof subs]);
		if (one(3)) memcpy(f + 4, "\xff\xff\xff\xff\xff\xff", 6);
		for (int k = (int)(r32() % 6); k--;) f[one(3) ? r32() % 40 : r32() % n] = (uint8_t)r32();
		if ((f[0] & 0x0c) == 8 && !b->openNet && (f[1] & 0x40)) { deliver(n, false); return; }
		if (one(4)) n = r32() % (n + 1);
		if (n > 4000) n = 4000;
		deliver(n, false);
	}
	/* the access point's beacon, or the same elements behind another header */
	uint32_t beacon(uint8_t sub)
	{
		static const uint8_t tail[] = { 0, 4, 'n', 'a', 'm', 'e', 1, 8, 0x82, 0x84, 0x8b, 0x96, 0x24, 0x30, 0x48, 0x6c, 3, 1, 6,
			5, 4, 0, 1, 0, 0, 45, 26, 0x2c, 1, 0x17, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
			61, 22, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
			221, 24, 0, 0x50, 0xf2, 2, 1, 1, 0, 0, 3, 0xa4, 0, 0, 0x27, 0xa4, 0, 0, 0x42, 0x43, 0x5e, 0, 0x62, 0x32, 0x2f, 0 };
		uint8_t *f = j.frame;
		memset(f, 0, 48);
		f[0] = sub;
		memcpy(f + 4, b->mac, 6); memcpy(f + 10, bssid, 6); memcpy(f + 16, bssid, 6);
		uint32_t o = sub == 0x80 || sub == 0x50 ? 36 : 30;
		f[32] = 100; f[34] = 0x21;
		if (sub == 0xb0) f[26] = 2;
		if (o == 30) memset(f + 24, 0, 6), f[26] = sub == 0xb0 ? 2 : 0, f[28] = sub == 0xb0 ? 0 : 1;
		memcpy(f + o, tail, sizeof tail);
		return o + sizeof tail;
	}
	uint8_t bssid[6] = { 0x0a, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa };
	void some() { uint32_t k = r32() % 4; while (k--) { if (one(3)) forged(); else if (one(3)) junk(); else genuine(); } look(); }
};
static Air *air;

/* one join from the scan on; strangers talk all the while */
static void join(Air &a)
{
	Joined &j = a.j; IwlBackend *b = a.b;
	b->scanning = true;
	j.rx(a.beacon(0x80));
	b->scanning = false;
	WiFiJoinParams p{};
	memcpy(p.ssid, "name", 4); p.ssidLen = 4;
	bool sec = one(2);
	p.security = sec ? kWiFiSecWPA2PSK : kWiFiSecOpen;
	if (sec) p.flags = kJoinExternalSupplicant;
	kitOnSleep = [] {
		static bool in;
		Joined &k = *Joined::it;
		k.answer();
		if (in) return;
		in = true;
		if (one(4)) k.card((const uint8_t *)"\0\0\0\0", 4);
		if (k.b->answerWanted && one(6)) k.rx(air->beacon(k.b->answerWanted));
		else if (one(3)) air->junk();
		else if (one(5)) air->forged();
		uint8_t s[4 + 24] = { SESSION_PROTECTION_NOTIF, MAC_CONF_GROUP, 0, 0x80 };
		if (one(8)) { s[4 + 4] = 1; s[4 + 8] = 1; k.card(s, sizeof s); }
		air->look();
		in = false;
	};
	kitQuiet = !getenv("LOUD"); b->doJoin(p); kitQuiet = true;
	joins++;
	if (b->linkState >= kLinkKeying) linkUps++;
	kitOnSleep = [] { Joined::it->answer(); };
	if (b->fwDead) { b->dropDevice(kWiFiErrIO); b->fwDead = false; }
}

/* as if joined: the state the transfers run in */
static void settle(Air &a, bool sec)
{
	IwlBackend *b = a.b;
	b->up = true; b->fwDead = b->asleep = false;
	memcpy(b->cur.r.bssid, a.bssid, 6);
	b->staAdded = b->macAdded = b->htAsked = b->htOn = b->qosOn = b->assocDone = true;
	b->openNet = !sec; b->keysSet = sec; b->linkState = kLinkUp;
	b->txq[0].id = 1; b->txq[1].id = 2; b->txClosed = false;
	b->txq[0].read = b->txq[0].write = b->txq[1].read = b->txq[1].write = 0;
	for (auto &q : b->lastSeq) q = 0xffff;
	anx_ccmp_replay_reset(&b->rxPtk, 0);
	a.pn = 1; a.sn = (uint16_t)r32() & 0xfff;
	papers.clear();
}

int main(int argc, char **argv)
{
	uint32_t rounds = argc > 1 ? (uint32_t)atoi(argv[1]) : 40000;
	srand(argc > 2 ? (unsigned)atoi(argv[2]) : 1);
	for (auto &c : kCards) {
		Joined j(c);
		Air a(j);
		air = &a;
		j.cl.keep = true;
		settle(a, true);
		for (uint32_t i = 0; i < rounds; i++) {
			IwlBackend *b = j.b;
			a.some();
			b->txq[0].read = b->txq[0].write & (kDataQueueSize - 1);
			if (one(40)) { b->serveBlockAck(); sessions += b->baMade; }
			if (one(10)) j.wait(10 + r32() % 150);
			a.look();
			if (b->events & EV_BSS_CHANGED) { b->events &= ~EV_BSS_CHANGED; if (one(3)) b->followBeacon(); }
			if (one(400) && c.device != 0x2526) {
				uint8_t key[16]; read_random(key, sizeof key);
				b->installKey(true, 0, key, 16, nullptr);
				rekeys++; a.look(); a.pn = 1;
				for (auto &p : papers) p.genuine = p.genuine && p.taken;     /* the old key is gone */
			}
			if (one(500)) {
				switch (r32() % 8) {
				case 0: b->doDisconnect(3, one(2)); break;
				case 1: b->powerOff(); break;
				case 2: b->fwDead = true; b->dropDevice(kWiFiErrIO); break;
				case 3: IwlBackend::onSleepWake(b, nullptr, kIOMessageSystemWillSleep, nullptr, nullptr, 0);
					IwlBackend::onSleepWake(b, nullptr, kIOMessageSystemHasPoweredOn, nullptr, nullptr, 0); break;
				default: b->doDisconnect(8, true); b->up = true; if (c.device != 0x2526) join(a);
				}
				a.look();
				KIT_CHECK(b->linkState >= kLinkKeying || (!b->rxBa.r.on && !b->rxBa.r.kept), "a session outlived its network");
				for (int k = 0; k < 20; k++) { a.forged(); a.junk(); }
				a.look();
				if (b->linkState >= kLinkKeying) b->doDisconnect(3, false);
				settle(a, !one(5));
			}
			KIT_CHECK(b->rxBa.r.kept <= 64 && !kitSpin && !b->evLock->held && !b->cmdLock->held, "round %u: kept %u, a lock left held", i, b->rxBa.r.kept);
		}
	}
	KIT_CHECK(!kitMallocLive && !kitDmaLive, "%ld pieces of memory, %ld DMA blocks left", kitMallocLive, kitDmaLive);
	printf("fuzz_driver: ok, %lu packets handed on, %lu sessions, %lu new keys, %lu joins (%lu got past the association), %lu passes over the ring\n",
	    handed, sessions, rekeys, joins, linkUps, ringPasses);
	return 0;
}
