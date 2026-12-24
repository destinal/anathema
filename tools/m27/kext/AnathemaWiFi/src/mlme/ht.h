/*
 * What an access point and we have to tell each other for WMM and 802.11n (IEEE 802.11-2016 9.4.2.56, 9.4.2.57, 9.6.5; WMM 1.2):
 * the elements of its beacon and association answer, ours for the association request, and the block ack action frames.
 * Shared by the drivers whose chip leaves this to the host; no chip in here, nothing allocated.
 */
#ifndef ANX_MLME_HT_H
#define ANX_MLME_HT_H
#include <stdint.h>
#include <string.h>

#define ANX_HT_CAPS_LEN 28          /* element with its 2-byte header */
#define ANX_WMM_INFO_LEN 9
#define ANX_ADDBA_LEN 9             /* request and answer, from the category on */
#define ANX_DELBA_LEN 6
#define ANX_BA_WINDOW 64

enum { ANX_AC_BE, ANX_AC_BK, ANX_AC_VI, ANX_AC_VO };    /* the order in the WMM element */

struct anx_ht_peer {
	uint8_t ht;                 /* has HT capabilities AND an HT operation element */
	uint8_t wmm;                /* does WMM (QoS data frames) */
	uint8_t edca;               /* ac[] is the access point's, not the defaults */
	uint8_t mcs[2];             /* MCS 0-7 and 8-15 it receives */
	uint8_t sgi20, sgi40, w40;
	uint8_t ampdu_exp;          /* the longest aggregate it takes: 8 KiB << exp */
	uint8_t density;            /* the field as it is: 0 none, 5 = 4 us */
	uint8_t rx_stbc;
	uint8_t primary;            /* channel */
	int8_t second;              /* the other 20 MHz: 1 above, -1 below, 0 none */
	uint8_t protect;            /* HT protection 0-3 */
	struct { uint8_t aifsn, ecw_min, ecw_max; uint16_t txop; } ac[4];
};

/* From the elements of a beacon, probe answer or association answer. Anything cut short or of a wrong length counts as not there */
static inline void anx_ht_parse(struct anx_ht_peer *p, const uint8_t *ies, uint32_t n)
{
	static const uint8_t def[4][3] = { { 3, 4, 10 }, { 7, 4, 10 }, { 2, 3, 4 }, { 2, 2, 3 } };
	static const uint16_t txop[4] = { 0, 0, 94, 47 };
	int caps = 0, oper = 0;

	memset(p, 0, sizeof *p);
	for (int i = 0; i < 4; i++) {
		p->ac[i].aifsn = def[i][0]; p->ac[i].ecw_min = def[i][1]; p->ac[i].ecw_max = def[i][2]; p->ac[i].txop = txop[i];
	}
	for (uint32_t i = 0; i + 2 <= n && i + 2 + ies[i + 1] <= n; i += 2 + ies[i + 1]) {
		const uint8_t *e = ies + i + 2;
		uint8_t l = ies[i + 1];
		if (ies[i] == 45 && l == 26 && !caps) {
			caps = 1;
			p->w40 = e[0] >> 1 & 1;
			p->sgi20 = e[0] >> 5 & 1;
			p->sgi40 = e[0] >> 6 & 1;
			p->rx_stbc = e[1] & 3;
			p->ampdu_exp = e[2] & 3;
			p->density = e[2] >> 2 & 7;
			p->mcs[0] = e[3];
			p->mcs[1] = e[4];
		} else if (ies[i] == 61 && l == 22 && !oper) {
			oper = 1;
			p->primary = e[0];
			p->second = (e[1] & 3) == 1 ? 1 : (e[1] & 3) == 3 ? -1 : 0;
			if (!(e[1] & 4))
				p->second = 0;          /* 20 MHz only for now, whatever the offset says */
			p->protect = e[2] & 3;
		} else if (ies[i] == 221 && l >= 7 && !memcmp(e, "\x00\x50\xf2\x02", 4) && e[5] == 1 && e[4] <= 1) {
			p->wmm = 1;
			if (e[4] == 1 && l == 24)
				for (int k = 0; k < 4; k++) {
					const uint8_t *a = e + 8 + 4 * k;
					int ac = a[0] >> 5 & 3;
					/* nonsense would stop the queue or the firmware: the default stays */
					if ((a[0] & 15) < 2 || (a[1] & 15) > (a[1] >> 4))
						continue;
					p->edca = 1;
					p->ac[ac].aifsn = a[0] & 15;
					p->ac[ac].ecw_min = a[1] & 15;
					p->ac[ac].ecw_max = a[1] >> 4;
					p->ac[ac].txop = (uint16_t)(a[2] | a[3] << 8);
				}
		}
	}
	p->ht = caps && oper;
}

/* 802.11n needs WMM and all of MCS 0-7, and no other cipher than CCMP (or none) */
static inline int anx_ht_usable(const struct anx_ht_peer *p, int ccmp_or_open)
{
	return p->ht && p->wmm && p->mcs[0] == 0xff && ccmp_or_open;
}

/* What this card can do, or is to use on this network */
struct anx_ht_own {
	uint8_t streams;            /* 1 or 2 */
	uint8_t sgi20, sgi40, w40;
	uint8_t ampdu_exp, density; /* of what we receive */
	uint8_t rx_stbc;            /* streams, 0 or 1 */
};

static inline uint32_t anx_ht_put_caps(uint8_t *o, const struct anx_ht_own *c)
{
	memset(o, 0, ANX_HT_CAPS_LEN);
	o[0] = 45;
	o[1] = 26;
	/* SM power save off (3): all our antennas listen */
	o[2] = (uint8_t)((c->w40 ? 2 : 0) | 3 << 2 | (c->sgi20 ? 0x20 : 0) | (c->w40 && c->sgi40 ? 0x40 : 0));
	o[3] = (uint8_t)(c->rx_stbc & 3);
	o[4] = (uint8_t)((c->ampdu_exp & 3) | (c->density & 7) << 2);
	o[5] = 0xff;
	o[6] = c->streams > 1 ? 0xff : 0;
	return ANX_HT_CAPS_LEN;
}

static inline uint32_t anx_wmm_put_info(uint8_t *o)
{
	static const uint8_t e[ANX_WMM_INFO_LEN] = { 221, 7, 0x00, 0x50, 0xf2, 0x02, 0x00, 0x01, 0x00 };
	memcpy(o, e, sizeof e);
	return sizeof e;
}

/* ---- block ack action frames (category 3) ---- */

enum { ANX_BA_NONE = -1, ANX_ADDBA_REQ = 0, ANX_ADDBA_RESP = 1, ANX_DELBA = 2 };
enum { ANX_BA_OK = 0, ANX_BA_DECLINED = 37 };

struct anx_ba {
	uint8_t token, tid;
	uint8_t immediate, amsdu;
	uint16_t window;            /* as asked for; 0: the receiver chooses */
	uint16_t ssn;
	uint16_t status;            /* answer: 0 accepted. DELBA: the reason */
	uint8_t initiator;          /* DELBA: the sender of the data ends the session */
};

/* B: a management frame's body from the category on. Which of the three it is, or ANX_BA_NONE */
static inline int anx_ba_parse(struct anx_ba *a, const uint8_t *b, uint32_t n)
{
	memset(a, 0, sizeof *a);
	if (n < 2 || b[0] != 3 || b[1] > 2 || n < (b[1] == ANX_DELBA ? ANX_DELBA_LEN : ANX_ADDBA_LEN))
		return ANX_BA_NONE;
	if (b[1] == ANX_DELBA) {
		a->initiator = b[3] >> 3 & 1;
		a->tid = b[3] >> 4;
		a->status = (uint16_t)(b[4] | b[5] << 8);
		return ANX_DELBA;
	}
	const uint8_t *q = b[1] == ANX_ADDBA_REQ ? b + 3 : b + 5;
	a->token = b[2];
	if (b[1] == ANX_ADDBA_RESP)
		a->status = (uint16_t)(b[3] | b[4] << 8);
	else
		a->ssn = (uint16_t)((b[7] | b[8] << 8) >> 4);
	a->amsdu = q[0] & 1;
	a->immediate = q[0] >> 1 & 1;
	a->tid = q[0] >> 2 & 15;
	a->window = (uint16_t)((q[0] | q[1] << 8) >> 6);
	return b[1];
}

/* The window for a request: what it asks for, no more than MOST */
static inline uint16_t anx_ba_window(const struct anx_ba *req, uint16_t most)
{
	return req->window && req->window < most ? req->window : most;
}

/* The answer to REQ, without an inactivity time-out. AMSDU: the driver takes A-MSDUs in the aggregates, if they were asked for */
static inline uint32_t anx_addba_answer(uint8_t *o, const struct anx_ba *req, uint16_t status, uint16_t window, int amsdu)
{
	uint16_t par = (uint16_t)((amsdu && req->amsdu ? 1u : 0) | 1u << 1 | (req->tid & 15u) << 2 | (uint32_t)window << 6);
	o[0] = 3; o[1] = ANX_ADDBA_RESP; o[2] = req->token;
	o[3] = (uint8_t)status; o[4] = (uint8_t)(status >> 8);
	o[5] = (uint8_t)par; o[6] = (uint8_t)(par >> 8);
	o[7] = o[8] = 0;
	return ANX_ADDBA_LEN;
}

static inline uint32_t anx_delba_put(uint8_t *o, uint8_t tid, int initiator, uint16_t reason)
{
	o[0] = 3; o[1] = ANX_DELBA; o[2] = 0;
	o[3] = (uint8_t)((initiator ? 8 : 0) | tid << 4);
	o[4] = (uint8_t)reason; o[5] = (uint8_t)(reason >> 8);
	return ANX_DELBA_LEN;
}
#endif
