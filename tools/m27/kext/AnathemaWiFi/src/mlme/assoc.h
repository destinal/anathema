/* The end of an association request: 802.11n and WMM of ours, and the elements the system above gave us. No chip in here */
#ifndef ANX_MLME_ASSOC_H
#define ANX_MLME_ASSOC_H
#include "ht.h"

/* Appends to BODY (O bytes used, MOST in all) our HT capabilities and WMM element when OWN is given, then EXTRA. An element of
 * EXTRA that we send ourselves is left out: never two. Returns the new length, or 0 when it does not fit or EXTRA is cut short:
 * a request without its RSN element would only be refused by the access point, and nobody would know why */
static inline uint32_t anx_assoc_put(uint8_t *body, uint32_t o, uint32_t most, const struct anx_ht_own *own,
    const uint8_t *extra, uint32_t n)
{
	if (own) {
		if (o + ANX_HT_CAPS_LEN + ANX_WMM_INFO_LEN > most)
			return 0;
		o += anx_ht_put_caps(body + o, own);
		o += anx_wmm_put_info(body + o);
	}
	for (uint32_t i = 0, l; extra && i < n; i += l) {
		if (i + 2 > n || i + (l = 2u + extra[i + 1]) > n)
			return 0;
		if (own && (extra[i] == 45 || (extra[i] == 221 && l >= 7 && !memcmp(extra + i + 2, "\x00\x50\xf2\x02", 4))))
			continue;
		if (o + l > most)
			return 0;
		memcpy(body + o, extra + i, l);
		o += l;
	}
	return o;
}
#endif
