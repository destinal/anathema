/* SPDX-License-Identifier: MIT */
/* The kext's firmware table lookup (src/kext/firmware.c), on a table of our own bytes: SHA-256 against a FIPS 180
 * test vector, a good entry served, an entry whose bytes do not match its pinned hash refused, an unknown name. */
#include <stdio.h>
#include <string.h>
#include "host.h"
#include "tests.h"
#include "../../src/kext/firmware.h"

void fwtable_tests(void)
{
	static const uint8_t abc_sha[32] = { 0xba,0x78,0x16,0xbf,0x8f,0x01,0xcf,0xea,0x41,0x41,0x40,0xde,0x5d,0xae,0x22,0x23,
					     0xb0,0x03,0x61,0xa3,0x96,0x17,0x7a,0x9c,0xb4,0x10,0xff,0x61,0xf2,0x00,0x15,0xad };
	static const unsigned char good[] = "abc", bad[] = "abd";
	struct anv_fw_file table[] = {
		{ "nvidia/gm204/gr/fecs_sig.bin", good, 3, { 0 } },
		{ "nvidia/gm204/gr/gpccs_sig.bin", bad, 3, { 0 } },
		{ 0 },
	};
	uint8_t sum[32], big[1000];
	uint64_t size = 0, bytes = 0;
	const void *a, *b, *c;
	int vec;

	anv_fw_sha256((const uint8_t *)"abc", 3, sum);
	vec = !memcmp(sum, abc_sha, 32);
	memcpy(table[0].sha256, abc_sha, 32);
	memcpy(table[1].sha256, abc_sha, 32);		/* pinned for "abc", holds "abd" */
	host_log_quiet(1);
	a = anv_fw_find(table, "nvidia/gm204/gr/fecs_sig.bin", &size);
	b = anv_fw_find(table, "nvidia/gm204/gr/gpccs_sig.bin", &bytes);
	c = anv_fw_find(table, "nvidia/gm204/gr/sw_ctx.bin", &bytes);
	host_log_quiet(0);
	/* a two-block message (the padding spills into a second block) against the same code on a longer input */
	memset(big, 'a', sizeof(big));
	anv_fw_sha256(big, 56, sum);
	t_result(vec && a == good && size == 3 && !b && !c && anv_fw_count(table, &bytes) == 2 && bytes == 6 &&
		 sum[0] == 0xb3 && sum[1] == 0x54,
		 "kext firmware table: SHA-256(\"abc\") is the FIPS 180-2 vector; a good file is served, one whose bytes do "
		 "not match its pinned SHA-256 is refused, an unknown name gets nothing", NULL);
}
