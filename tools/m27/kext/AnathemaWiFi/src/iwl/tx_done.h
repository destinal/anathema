/* Which slots of a send queue (a ring of TFDs) are over, by what the firmware says. No I/O in here: test/test_tx_done.c */
#ifndef ANX_IWL_TX_DONE_H
#define ANX_IWL_TX_DONE_H
#include <stdbool.h>
#include <stdint.h>

/* TO, the first slot that is not over: only if it lies between what is over already and what was queued. Anything else (an old
 * notification, one for a queue made anew) would free frames that the card still reads */
static inline bool iwl_tx_moves(uint32_t read, uint32_t write, uint32_t to, uint32_t size)
{
	return ((to - read) & (size - 1)) <= ((write - read) & (size - 1));
}

enum { IWL_BA_HEAD = 32, IWL_BA_TFD = 8 };      /* struct iwx_compressed_ba_notif, iwx_compressed_ba_tfd */

/* entry I of a compressed block ack notification (one per queue the aggregate was from); false: there is none */
static inline bool iwl_ba_entry(const uint8_t *p, uint32_t len, uint32_t i, uint32_t *queue, uint32_t *to)
{
	if (len < IWL_BA_HEAD || i >= (uint32_t)(p[28] | p[29] << 8) || len < IWL_BA_HEAD + (i + 1) * IWL_BA_TFD)
		return false;
	p += IWL_BA_HEAD + i * IWL_BA_TFD;
	*queue = p[0] | (uint32_t)p[1] << 8;
	*to = p[2] | (uint32_t)p[3] << 8;
	return true;
}
#endif
