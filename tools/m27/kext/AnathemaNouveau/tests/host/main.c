/* SPDX-License-Identifier: MIT */
/* Host test runner: prints TAP-style results. Exit status 0 when nothing failed (expected failures are not
 * failures). */
#include <stdio.h>
#include <string.h>
#include "host.h"
#include "tests.h"

static int n, failed;

void t_result(int ok, const char *what, const char *directive)
{
	n++;
	if (!ok && !directive)
		failed++;
	printf("%s %d - %s%s%s\n", ok ? "ok" : "not ok", n, what, directive ? " # " : "", directive ? directive : "");
	fflush(stdout);
}

int main(int argc, char **argv)
{
	int checks = 0, fails;
	host_init();
	printf("# anv host tests: compat shim + nvkm against a fake GM204\n");

	host_log_quiet(1);
	fails = compat_tests(&checks);
	host_log_quiet(0);
	{
		char what[160];
		snprintf(what, sizeof(what), "compat primitives (%d checks: list, rbtree, idr/ida, bitops, kref, locks, "
			 "waits, work, strings, alloc)", checks);
		t_result(fails == 0, what, NULL);
	}

	device_tests(argc > 1 ? argv[1] : "regtrace-gm204.txt");
	fwload_tests();
	power_tests();

	printf("1..%d\n# %d failed\n", n, failed);
	return failed ? 1 : 0;
}
