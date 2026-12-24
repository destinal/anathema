#include "../src/iwl/tx_done.h"
#include "../src/mlme/assoc.h"
#include <assert.h>
#include <stdio.h>
int main(void)
{
	/* the ring of 256 */
	assert(iwl_tx_moves(10, 20, 10, 256) && iwl_tx_moves(10, 20, 20, 256) && !iwl_tx_moves(10, 20, 21, 256) && !iwl_tx_moves(10, 20, 9, 256));
	assert(iwl_tx_moves(250, 260, 2, 256) && !iwl_tx_moves(250, 260, 5, 256) && !iwl_tx_moves(7, 7, 8, 256));
	/* the block ack notification */
	uint8_t p[48] = { 0 };
	uint32_t q = 0, to = 0;
	p[28] = 2; p[32] = 3; p[34] = 0x21; p[35] = 1; p[40] = 4; p[42] = 9;
	assert(iwl_ba_entry(p, 48, 0, &q, &to) && q == 3 && to == 0x121);
	assert(iwl_ba_entry(p, 48, 1, &q, &to) && q == 4 && to == 9);
	assert(!iwl_ba_entry(p, 48, 2, &q, &to) && !iwl_ba_entry(p, 47, 1, &q, &to) && !iwl_ba_entry(p, 31, 0, &q, &to));
	/* the association request */
	struct anx_ht_own own = { 2, 1, 0, 0, 3, 5, 1 };
	uint8_t b[1024], x[300] = { 0 };
	x[0] = 48; x[1] = 200;                          /* an RSN element that the old buffer of 256 bytes lost */
	assert(anx_assoc_put(b, 80, sizeof b, 0, x, 202) == 282 && b[80] == 48);
	assert(anx_assoc_put(b, 80, 256, 0, x, 202) == 0);
	assert(anx_assoc_put(b, 80, sizeof b, 0, x, 201) == 0);
	assert(anx_assoc_put(b, 80, sizeof b, 0, 0, 0) == 80);
	uint8_t e[] = { 45, 2, 1, 1, 221, 7, 0, 0x50, 0xf2, 2, 0, 1, 0, 221, 5, 0, 0x50, 0xf2, 1, 9 };
	uint32_t n = anx_assoc_put(b, 4, sizeof b, &own, e, sizeof e);
	assert(n == 4 + ANX_HT_CAPS_LEN + ANX_WMM_INFO_LEN + 7 && b[4] == 45 && b[5] == 26 && b[n - 1] == 9);
	assert(anx_assoc_put(b, 4, sizeof b, 0, e, sizeof e) == 4 + sizeof e);
	puts("tx_done, assoc: ok");
}
