/*
 * joined.h: the Intel driver on a card that answers its commands, joined to an access point with 802.11n, and frames from the air for it.
 * Everything goes through the driver's own functions from the card's packet on. Include after fake_card.h.
 *
 * Copyright (c) 2026 the Anathema project. SPDX-License-Identifier: BSD-3-Clause
 */
struct Joined {
	FakeClient cl;
	IwlBackend *b;
	unsigned commands = 0, baids = 0;
	void (*meanwhile)(Joined &) = nullptr;          /* what the air brings while the driver waits */
	static Joined *it;
	uint8_t pkt[4096 + 64];
	bool dry = false; uint32_t dryLen = 0;          /* build the card's packet, don't deliver it */
	uint8_t frame[4096];

	explicit Joined(const FakeCard &c, bool secured = true)
	{
		IOPCIDevice *pci = fakePci(c);
		it = this;
		b = (IwlBackend *)anxwifi_intel_create((IOService *)pci, (OSObject *)pci, &cl);
		KIT_CHECK(b, "no backend: %s", kitLastLog);
		kitOnSleep = [] { it->answer(); if (it->meanwhile) it->meanwhile(*it); };
		b->fw.capa[IWL_UCODE_TLV_CAPA_BAID_ML_SUPPORT / 32] |= 1u << (IWL_UCODE_TLV_CAPA_BAID_ML_SUPPORT % 32);
		if (!b->rxBa.hold)
			b->rxBa.hold = (uint8_t *)IOMalloc(ANX_HOLD_PLACES * ANX_HOLD_SIZE);
		memcpy(b->mac, "\x02\x11\x22\x33\x44\x55", 6);
		memcpy(b->cur.r.bssid, "\x0a\xaa\xaa\xaa\xaa\xaa", 6);
		b->cur.r.channel = 6;
		b->up = true;
		b->openNet = !secured;
		b->staAdded = b->macAdded = b->htAsked = b->htOn = b->qosOn = b->assocDone = true;
		b->keysSet = secured;
		b->linkState = kLinkUp;
		KIT_CHECK(b->allocRings(), "no rings");
		b->txq[0].id = 1; b->txq[1].id = 2; b->txClosed = false;
		for (auto &q : b->lastSeq) q = 0xffff;
	}
	~Joined() { kitOnSleep = nullptr; delete b; }

	void card(const uint8_t *p, uint32_t n) { b->wl->closeGate(); b->handlePacket(p, n); b->wl->openGate(); }

	/* the firmware's answer to the command the driver waits for */
	void answer()
	{
		if (!b->cmdWaiting || b->fwDead)
			return;
		const uint8_t *c = b->cmdBuf.va + (size_t)((b->cmdWrite - 1) & (b->cmdQueueSize - 1)) * kCmdBufSize;
		uint8_t a[16] = { c[0], c[1], c[2], c[3] };
		if (WIDE_ID(c[1], c[0]) == WIDE_ID(LONG_GROUP, ADD_STA)) a[4] = 1;
		if (WIDE_ID(c[1], c[0]) == WIDE_ID(DATA_PATH_GROUP, RX_BAID_ALLOCATION_CONFIG_CMD)) { a[4] = 3; baids++; }
		uint32_t n = 8;
		if (WIDE_ID(c[1], c[0]) == WIDE_ID(DATA_PATH_GROUP, SCD_QUEUE_CONFIG_CMD)) { a[4] = b->txq[0].id < 0 ? 1 : 2; a[6] = 1; n = 12; }
		commands++;
		card(a, n);
	}

	/* a received frame of N bytes at FRAME; STATUS bits besides the usual, PART as in rx_ba.h, NSSN with BAID 3 or -1 */
	void rx(uint32_t n, bool good = true, int part = -1, int nssn = -1)
	{
		const uint32_t dl = b->gen3 ? IWL_RX_DESC_SIZE_V3 : IWL_RX_DESC_SIZE_V1;
		memset(pkt, 0, 4 + dl);
		pkt[0] = REPLY_RX_MPDU_CMD; pkt[3] = 0x80;
		uint8_t *d = pkt + 4;
		wle16(d + RX_MPDU_LEN_OFF, (uint16_t)n);
		uint32_t st = IWL_RX_MPDU_STATUS_CRC_OK | IWL_RX_MPDU_STATUS_OVERRUN_OK;
		if (good && (frame[1] & 0x40)) st |= IWL_RX_MPDU_STATUS_DECRYPTED | IWL_RX_MPDU_STATUS_MIC_OK;
		memcpy(d + RX_MPDU_STATUS_OFF, &st, 4);
		uint32_t ro = nssn < 0 ? 0x7f000000u : 3u << 24 | (uint32_t)nssn;
		memcpy(d + RX_MPDU_REORDER_OFF, &ro, 4);
		if (part >= 0) { d[RX_MPDU_MAC_FLAGS2_OFF] |= IWL_RX_MPDU_MFLG2_AMSDU; d[RX_MPDU_AMSDU_INFO_OFF] = (uint8_t)part; }
		memcpy(d + dl, frame, n);
		dryLen = 4 + dl + n;
		if (dry) return;
		uint8_t *x = (uint8_t *)malloc(dryLen);         /* exactly as long as it is */
		memcpy(x, pkt, dryLen);
		card(x, dryLen);
		free(x);
	}

	/* QoS data on TID 0 with an IPv4 packet whose first byte after the header is MARK; PN 0: in clear. Returns its length */
	uint32_t data(uint16_t sn, uint64_t pn, uint8_t mark, uint32_t payload = 40)
	{
		uint8_t *f = frame;
		memset(f, 0, 26);
		f[0] = 0x88; f[1] = pn ? 0x42 : 0x02;
		memcpy(f + 4, b->mac, 6); memcpy(f + 10, b->cur.r.bssid, 6); memcpy(f + 16, "\x02\x99\x99\x99\x99\x99", 6);
		wle16(f + 22, (uint16_t)(sn << 4));
		uint32_t o = 26;
		if (pn) {
			const uint8_t h[8] = { (uint8_t)pn, (uint8_t)(pn >> 8), 0, 0x20, (uint8_t)(pn >> 16), (uint8_t)(pn >> 24), 0, 0 };
			memcpy(f + o, h, 8); o += 8;
		}
		memcpy(f + o, "\xaa\xaa\x03\x00\x00\x00\x08\x00", 8); o += 8;
		memset(f + o, mark, payload);
		return o + payload;
	}
	/* one frame, whole; true: a packet with its mark went to macOS just now */
	bool got(uint16_t sn, uint64_t pn, uint8_t mark, bool good = true)
	{
		unsigned was = cl.packets;
		uint32_t n = data(sn, pn, mark);
		rx(n, good);
		return cl.packets > was && cl.last[14] == mark;
	}
	/* an action frame of the access point, or of somebody who says so */
	void action(const uint8_t *body, uint32_t n)
	{
		uint8_t *f = frame;
		memset(f, 0, 24);
		f[0] = 0xd0;
		memcpy(f + 4, b->mac, 6); memcpy(f + 10, b->cur.r.bssid, 6); memcpy(f + 16, b->cur.r.bssid, 6);
		memcpy(f + 24, body, n);
		rx(24 + n);
	}
	void addba(uint16_t ssn, uint8_t tid = 0, bool amsdu = true, uint16_t window = 64)
	{
		uint16_t par = (uint16_t)((amsdu ? 1 : 0) | 2 | tid << 2 | window << 6), sc = (uint16_t)(ssn << 4);
		const uint8_t a[9] = { 3, 0, 7, (uint8_t)par, (uint8_t)(par >> 8), 0, 0, (uint8_t)sc, (uint8_t)(sc >> 8) };
		action(a, sizeof a);
	}
	void assocAnswer()
	{
		uint8_t *f = frame;
		memset(f, 0, 30);
		f[0] = 0x10;
		memcpy(f + 4, b->mac, 6); memcpy(f + 10, b->cur.r.bssid, 6); memcpy(f + 16, b->cur.r.bssid, 6);
		rx(30);
	}
	/* the last frame the driver sent on the management queue */
	const uint8_t *sent() const
	{
		const TxQueue &q = b->txq[0];
		return q.buf.va + (size_t)((q.write - 1) & (kDataQueueSize - 1)) * kTxBufSize + 4 + (b->gen3 ? sizeof(iwl_tx_cmd_gen3) : sizeof(iwl_tx_cmd_gen2));
	}
	void wait(uint32_t ms) { for (uint32_t i = 0; i < ms; i += 10) { kitNs += 10000000ull; b->wl->closeGate(); b->pollTick(b->poller); b->wl->openGate(); } }
};
Joined *Joined::it;
