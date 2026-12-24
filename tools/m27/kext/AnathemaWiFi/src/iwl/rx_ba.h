/*
 * The receiving side of a block ack session on a card that gives its host the frames as they come, with their numbers: the frames that wait for an
 * earlier one, in memory of the driver's, and the parts of an A-MSDU, which the card has taken apart (each part is a frame of its own with the same
 * number and packet number). Who gets the frames checks them for duplicates and replays: that comes after the order, IEEE 802.11-2016 fig. 5-1.
 * No I/O, no locks, nothing allocated in here: test/test_rx_ba.c
 */
#ifndef ANX_IWL_RX_BA_H
#define ANX_IWL_RX_BA_H
#include "../mlme/reorder.h"

/* Notifications that the frames before *NSSN have come or never will: 0xc2 (BAR, after a block ack request: struct iwx_bar_frame_release) and 0xc3
 * (struct iwx_frame_release). 0: too short, or for another TID or station than ours (0) */
static inline int iwl_frame_release(int bar, const uint8_t *p, uint32_t n, uint32_t *baid, uint32_t *nssn)
{
	if (n < (bar ? 8 : 4) || (bar && ((p[0] | p[1] << 8) & 0x1ff)))
		return 0;
	*baid = bar ? p[7] & 0x3f : p[0];
	*nssn = (bar ? p[4] | p[5] << 8 : p[2] | p[3] << 8) & 0xfff;
	return 1;
}

enum { ANX_HOLD_PLACES = 64, ANX_HOLD_SIZE = 8192 };    /* a place takes an A-MSDU of 3839 bytes, even one of tiny packets */
enum { ANX_PART_LAST = 0x80, ANX_PART_INDEX = 0x7f };   /* PART: -1 a whole frame, else a packet's index in its A-MSDU, and whether it is the last */

typedef void (*anx_rx_fn)(void *ctx, const uint8_t *f, uint32_t len, uint32_t status, int part);

struct anx_rx_ba {
	struct anx_reorder r;
	uint8_t *hold;                      /* ANX_HOLD_PLACES * ANX_HOLD_SIZE, the driver's */
	uint16_t fill[ANX_HOLD_PLACES];
	uint8_t bad[ANX_HOLD_PLACES];       /* did not fit: all of this frame is lost */
	uint64_t pns[ANX_HOLD_PLACES];      /* the packet number of the frame in this place */
	uint16_t sns[ANX_HOLD_PLACES];      /* and its sequence number: the place says it only up to whole windows */
	/* the A-MSDU whose parts are coming in */
	uint8_t open, idx;
	int at;
	uint16_t sn;
	uint64_t pn;
	uint32_t waited, twice, orphans, holes, replays;
};

static inline void anx_rx_ba_start(struct anx_rx_ba *b, uint16_t ssn, uint16_t window)
{
	anx_reorder_start(&b->r, ssn, window > ANX_HOLD_PLACES ? ANX_HOLD_PLACES : window);
	b->open = 0;
}

static inline void anx_rx_ba_drain(struct anx_rx_ba *b, uint64_t now, anx_rx_fn fn, void *ctx)
{
	int at;

	while ((at = anx_reorder_pop(&b->r, now)) >= 0) {
		const uint8_t *p = b->hold + (uint32_t)at * ANX_HOLD_SIZE;
		uint32_t off = 0, fill = b->bad[at] ? 0 : b->fill[at];
		while (off < fill) {
			uint32_t h[3];          /* length, status, part */
			memcpy(h, p + off, sizeof h);
			fn(ctx, p + off + sizeof h, h[0], h[1], (int32_t)h[2]);
			off += (uint32_t)(sizeof h + h[0] + 3) & ~3u;
		}
	}
}

/* the last part of the A-MSDU before is missing: it won't come any more */
static inline void anx_rx_ba_close(struct anx_rx_ba *b, uint64_t now, anx_rx_fn fn, void *ctx)
{
	if (b->open) {
		b->open = 0;
		anx_rx_ba_drain(b, now, fn, ctx);
	}
}

/* the frames before NSSN have come or never will */
static inline void anx_rx_ba_release(struct anx_rx_ba *b, uint16_t nssn, uint64_t now, anx_rx_fn fn, void *ctx)
{
	b->open = 0;
	anx_reorder_move(&b->r, nssn);
	anx_rx_ba_drain(b, now, fn, ctx);
}

/* Is a frame with this packet number waiting? The sequence number is not protected: whoever repeats a waiting frame under another one would take a
 * genuine frame's place with it, or move the window far ahead. What was handed on already is the caller's to know */
static inline int anx_rx_ba_waits(const struct anx_rx_ba *b, uint16_t sn, uint64_t pn)
{
	if (!pn || !b->r.kept)
		return 0;
	for (uint32_t i = 0; i < ANX_HOLD_PLACES; i++)
		if ((b->r.have[i / 32] >> (i % 32) & 1) && b->pns[i] == pn)
			return b->sns[i] != sn;   /* sent again as it was: a duplicate like any other */
	return 0;
}

static inline void anx_rx_ba_refuse(struct anx_rx_ba *b, uint64_t now, int part, uint16_t sn, uint64_t pn, anx_rx_fn fn, void *ctx);

/* A frame of the session's, SN its number, PN its packet number (0 without encryption), NSSN what the card waits for next (-1: it did not say).
 * What can be handed on goes to FN, this frame or others */
static inline void anx_rx_ba_frame(struct anx_rx_ba *b, uint64_t now, const uint8_t *f, uint32_t len, uint32_t status, int part, uint16_t sn,
    uint64_t pn, int nssn, anx_rx_fn fn, void *ctx)
{
	int idx = part < 0 ? 0 : part & ANX_PART_INDEX;

	sn &= 0xfff;
	if (!idx && anx_rx_ba_waits(b, sn, pn)) {
		b->replays++;
		anx_rx_ba_refuse(b, now, part, sn, pn, fn, ctx);
		return;
	}
	if (idx) {
		if (!b->open || sn != b->sn || pn != b->pn || idx != b->idx + 1) {
			b->orphans++;           /* the parts before it did not come */
			return;
		}
		b->idx = (uint8_t)idx;
	} else {
		anx_rx_ba_close(b, now, fn, ctx);
		while ((b->at = anx_reorder_rx(&b->r, sn, now)) == ANX_REORDER_MOVED)
			anx_rx_ba_drain(b, now, fn, ctx);
		b->sn = sn;
		b->pn = pn;
		b->idx = 0;
		if (b->at >= 0) {
			b->fill[b->at] = b->bad[b->at] = 0;
			b->pns[b->at] = pn;
			b->sns[b->at] = sn;
			b->waited++;
		} else if (b->at == ANX_REORDER_DROP) {
			b->twice++;
		}
	}
	if (b->at == ANX_REORDER_PASS) {
		fn(ctx, f, len, status, part);
	} else if (b->at >= 0) {
		uint32_t h[3] = { len, status, (uint32_t)part }, off = b->fill[b->at];
		if (len > ANX_HOLD_SIZE || off + ((sizeof h + len + 3) & ~3u) > ANX_HOLD_SIZE) {
			b->bad[b->at] = 1;
		} else {
			uint8_t *p = b->hold + (uint32_t)b->at * ANX_HOLD_SIZE + off;
			memcpy(p, h, sizeof h);
			memcpy(p + sizeof h, f, len);
			b->fill[b->at] = (uint16_t)(off + ((sizeof h + len + 3) & ~3u));
		}
	}
	/* the card counts the frame at its first part: what comes after it must wait for the last one */
	b->open = part >= 0 && !(part & ANX_PART_LAST);
	if (b->open)
		return;
	if (nssn >= 0)
		anx_reorder_move(&b->r, (uint16_t)nssn);
	anx_rx_ba_drain(b, now, fn, ctx);
}

/* A frame (or a first part) that the driver itself refuses: no place, no number for it, and the parts after it go the same way */
static inline void anx_rx_ba_refuse(struct anx_rx_ba *b, uint64_t now, int part, uint16_t sn, uint64_t pn, anx_rx_fn fn, void *ctx)
{
	anx_rx_ba_close(b, now, fn, ctx);
	b->at = ANX_REORDER_DROP;
	b->sn = sn & 0xfff;
	b->pn = pn;
	b->idx = 0;
	b->open = part >= 0 && !(part & ANX_PART_LAST);
}

/* every few ms while something waits */
static inline void anx_rx_ba_tick(struct anx_rx_ba *b, uint64_t now, anx_rx_fn fn, void *ctx)
{
	if (!anx_reorder_tick(&b->r, now))
		return;
	b->holes++;
	b->open = 0;
	anx_rx_ba_drain(b, now, fn, ctx);
}

/* a new key: what waits still belongs to the old one, whose packet numbers are higher */
static inline void anx_rx_ba_flush(struct anx_rx_ba *b, uint64_t now, anx_rx_fn fn, void *ctx)
{
	b->open = 0;
	anx_reorder_flush(&b->r);
	anx_rx_ba_drain(b, now, fn, ctx);
}

/* the session is over; without FN what waits is thrown away */
static inline void anx_rx_ba_stop(struct anx_rx_ba *b, uint64_t now, anx_rx_fn fn, void *ctx)
{
	b->open = 0;
	if (!fn) {
		b->r.on = 0;
		b->r.kept = 0;
		return;
	}
	anx_reorder_stop(&b->r);
	anx_rx_ba_drain(b, now, fn, ctx);
}

/* The parts of an A-MSDU have one packet number and one sequence number. A later part is let past the duplicate and replay checks only right behind
 * the part before it, which passed them itself or behind one that did */
struct anx_rx_parts {
	uint8_t ok, idx;
	uint16_t seq;
	uint64_t pn;
};

/* PART > 0: may it follow? */
static inline int anx_rx_part_follows(struct anx_rx_parts *s, int part, uint16_t seq, uint64_t pn)
{
	if (!s->ok || seq != s->seq || pn != s->pn || (part & ANX_PART_INDEX) != s->idx + 1)
		return s->ok = 0;
	s->idx++;
	return 1;
}

/* a whole frame, or a first part, that passed the checks */
static inline void anx_rx_part_first(struct anx_rx_parts *s, int part, uint16_t seq, uint64_t pn)
{
	s->ok = part >= 0;
	s->idx = 0;
	s->seq = seq;
	s->pn = pn;
}
#endif
