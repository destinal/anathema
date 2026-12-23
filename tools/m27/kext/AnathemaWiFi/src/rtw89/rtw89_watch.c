/*
 * rtw89_watch.c: does the firmware still take commands? One that has stopped without an assertion says nothing at all, and
 * rtw89 doesn't notice (nor does Linux): beacons still come in, so the network looks fine while nothing goes through.
 * The driver itself sends a command at least every two seconds while associated, so its command ring tells.
 *
 * Copyright (c) 2026 the Anathema project. SPDX-License-Identifier: BSD-3-Clause
 */
#include "linux/core.h"
#include "linux/pci.h"

/* are there commands in the ring, and has the card fetched none since the last call (LAST: where it was then) */
bool rtw_commands_stuck(struct ieee80211_hw *hw, u32 *last)
{
	struct rtw89_dev *dev = hw->priv;
	struct rtw89_pci *pci = (struct rtw89_pci *)dev->priv;
	struct rtw89_pci_dma_ring *r = &pci->tx.rings[RTW89_TXCH_CH12].bd_ring;
	u32 before = *last;
	rtw89_hci_check_and_reclaim_tx_resource(dev, RTW89_TXCH_CH12);	/* reads where the card is */
	*last = r->rp;
	return r->rp != r->wp && r->rp == before;
}
