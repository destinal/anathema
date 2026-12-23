/*
 * rtw89_watch.c: does the firmware still live? One that has stopped without an assertion says nothing at all, and rtw89
 * doesn't notice (nor does Linux): beacons still come in, so the network looks fine while nothing goes through.
 *
 * The card fetches commands by itself, so an empty command ring proves nothing. What does: the driver asks for an
 * acknowledgement with every fourth command, and sends several commands a second while associated. How long this firmware
 * leaves commands without a word is learnt as it goes (Linux's traces: 2.4 seconds at most), so that a firmware that is
 * sparing with them isn't taken for dead.
 *
 * Copyright (c) 2026 the Anathema project. SPDX-License-Identifier: BSD-3-Clause
 */
#include "linux/core.h"

#define SILENT_NS (8 * NSEC_PER_SEC)
#define WORDS_MIN 16		/* messages heard before anything is concluded */
#define COMMANDS_MIN 16		/* commands without any */

static struct { u32 words, unanswered; u8 seq; u64 since, longest; } W;	/* SINCE: the first unanswered command */

void rtw_watch_start(struct ieee80211_hw *hw)
{
	struct rtw89_dev *dev = hw->priv;
	memset(&W, 0, sizeof W);
	W.seq = dev->fw.h2c_seq;
}

static void count(struct rtw89_dev *dev)
{
	u8 n = (u8)(dev->fw.h2c_seq - W.seq);
	if (n && !W.unanswered)
		W.since = rtw_os_now_ns();
	W.unanswered += n;
	W.seq = dev->fw.h2c_seq;
}

/* fw.c, with each message of the firmware */
void rtw_firmware_spoke(struct rtw89_dev *dev)
{
	count(dev);
	if (W.unanswered)
		W.longest = max(W.longest, rtw_os_now_ns() - W.since);
	W.unanswered = 0;
	W.words++;
}

/* every second */
bool rtw_firmware_silent(struct ieee80211_hw *hw)
{
	count(hw->priv);
	return W.words >= WORDS_MIN && W.unanswered >= COMMANDS_MIN && rtw_os_now_ns() - W.since >= max_t(u64, SILENT_NS, 4 * W.longest);
}
