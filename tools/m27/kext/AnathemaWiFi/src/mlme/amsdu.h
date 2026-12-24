/*
 * An A-MSDU, several packets in one frame (IEEE 802.11-2016 9.3.2.2), taken apart. Everything in it is data from the air: it is looked through to
 * its end before the first packet is handed on, and one thing wrong drops all of it.
 *
 * The bit that says "this is an A-MSDU" is not protected by the encryption. An attacker who sets it on somebody's ordinary packet has its contents
 * read as subframes (CVE-2020-24588). Such a packet begins with the LLC header AA AA 03 00 00 00, which is then the first receiver address.
 */
#ifndef ANX_MLME_AMSDU_H
#define ANX_MLME_AMSDU_H
#include <stdint.h>
#include <string.h>

#define ANX_MSDU_MAX 2304           /* the longest packet 802.11 allows, LLC header included */

static const uint8_t anx_llc_snap[6] = { 0xaa, 0xaa, 0x03, 0x00, 0x00, 0x00 };

/* The subframe at AT of the N bytes at P. 1: DATA has LEN bytes, the LLC header first; DA is at P + AT, SA behind it; *NEXT is the one after it.
 * 0: there are no more. -1: broken */
static inline int anx_amsdu_next(const uint8_t *p, uint32_t n, uint32_t at, const uint8_t **data, uint32_t *len, uint32_t *next)
{
	uint32_t l;

	if (at >= n)
		return 0;
	if (n - at < 14)
		return -1;
	l = (uint32_t)p[at + 12] << 8 | p[at + 13];
	if (l < 8 || l > ANX_MSDU_MAX || l > n - at - 14)
		return -1;
	*data = p + at + 14;
	*len = l;
	*next = at + ((14 + l + 3) & ~3u);  /* the last one may come without its padding: then this is past N */
	return 1;
}

/* How many packets are in it, or 0: drop the whole frame. OWN: our address */
static inline int anx_amsdu_check(const uint8_t *p, uint32_t n, const uint8_t own[6])
{
	const uint8_t *d;
	uint32_t l, at = 0;
	int k = 0, r;

	while ((r = anx_amsdu_next(p, n, at, &d, &l, &at)) > 0) {
		const uint8_t *da = d - 14;
		if (!(da[0] & 1) && memcmp(da, own, 6))        /* so not the attack's AA AA 03 00 00 00 either */
			return 0;
		if (memcmp(d, anx_llc_snap, 6) || ((da[0] & 1) && d[6] == 0x88 && d[7] == 0x8e))
			return 0;               /* no Ethernet packet, or a key message that is not for us alone */
		k++;
	}
	return r < 0 ? 0 : k;
}

/*
 * A chip that takes them apart itself gives each packet the frame's 802.11 header, with the packet's source as addr3; the receiver address is gone.
 * Then the same attack shows in the source address of the first one: the packet's type and the first four bytes of its IPv4, IPv6 or ARP header.
 */
static inline int anx_amsdu_forged_sa(const uint8_t sa[6])
{
	return (sa[0] == 0x08 && sa[1] == 0x00 && sa[2] == 0x45) || (sa[0] == 0x86 && sa[1] == 0xdd && (sa[2] & 0xf0) == 0x60) ||
	    (sa[0] == 0x08 && sa[1] == 0x06 && !sa[2] && sa[3] == 0x01 && sa[4] == 0x08 && !sa[5]);
}
#endif
