// cc -Wall -Wextra -Werror -fsanitize=address,undefined test_btpick.c && ./a.out
#include "btpick.h"
#include <stdio.h>
#include <stdlib.h>
#define OK(x) ((x) ? (void)count++ : (printf("line %d: %s\n", __LINE__, #x), exit(1)))
static int count;
int main(void) {
	OK(btpick_listed(0x0a12, 1) && btpick_listed(0x0a5c, 0x21e8) && btpick_listed(0x0489, 0xe0e0));
	OK(!btpick_listed(0x2357, 0x0604) && !btpick_listed(0xffff, 0xffff) && !btpick_listed(0x0489, 0xe0e1)); // not made ready; held in a sleep
	OK(btpick_class(0xe0, 1, 1) && btpick_class(0xff, 1, 1));
	OK(!btpick_class(0xff, 0, 0) && !btpick_class(0x0b, 1, 1) && !btpick_class(0xe0, 1, 2) && !btpick_class(0, 0, 0)); // readers, RNDIS-like

	OK(btpick_board("Mac-F60DEB81FF30ACF6", 21) && !btpick_board("PRIME-B550M-A", 14) && !btpick_board("Mac-", 4) && !btpick_board(0, 0));

	struct btpick b = { 0 };
	OK(!btpick_start(&b, 0, 5));                       // no adapter
	OK(btpick_start(&b, 77, 9));                       // the first comes
	OK(!btpick_start(&b, 0, 100));                     // gone
	OK(btpick_start(&b, 78, 101) && b.fails == 0);     // another at once: counts from the beginning
	uint64_t t = 101;
	for (int i = 1; i < BTPICK_TRIES; i++) OK(btpick_start(&b, 78, t += 15) && b.fails == (uint32_t)i);
	OK(!btpick_start(&b, 78, t += 15) && b.given_up);
	OK(btpick_left(&b, t) == BTPICK_REST && btpick_left(&b, t + BTPICK_REST - 1) == 1 && !btpick_left(&b, t + BTPICK_REST));
	struct btpick c = b, d;
	OK(!btpick_start(&c, 78, t + BTPICK_REST - 1) && c.started == b.started && c.given_up == 1); // asked while at rest: not longer for it
	uint64_t u = t;
	for (uint32_t i = 1; i < 40; i++) { // never able to use it: one try after each rest, 10, 20, 40, then 60 minutes
		uint64_t rest = i == 1 ? 600 : i == 2 ? 1200 : i == 3 ? 2400 : 3600;
		OK(c.given_up == i && btpick_left(&c, u) == rest);
		d = c; // or the PC was only too busy: a long run, and all is as in the beginning
		OK(btpick_start(&d, 78, u + rest) && btpick_start(&d, 78, u + rest + BTPICK_SHORT) && !d.fails && !d.given_up);
		OK(btpick_start(&c, 78, u += rest) && !btpick_left(&c, u));
		OK(!btpick_start(&c, 78, u += 90));
	}
	OK(btpick_start(&b, 79, t += 1) && !b.given_up);   // plugged in again
	for (int i = 0; i < 50; i++) OK(btpick_start(&b, 79, t += BTPICK_SHORT)); // ended now and then: never given up
	OK(btpick_start(&b, 79, t += 15) && b.fails == 1);
	OK(btpick_start(&b, 79, t += 3600) && b.fails == 0); // a long run forgives the short ones
	OK(btpick_start(&b, 79, 3) && b.fails == 0);       // left by an earlier start of the PC
	struct btpick slow = { 0 };
	for (int i = 0; i < BTPICK_TRIES; i++) OK(btpick_start(&slow, 5, 1000 + 90 * i));
	OK(!btpick_start(&slow, 5, 1000 + 90 * BTPICK_TRIES)); // each run 90 s: given up too
	struct btpick odd = { 79, 5, 4000000000u, 0 };
	OK(!btpick_start(&odd, 79, 6) && btpick_start(&odd, 79, 605)); // odd file: a rest, not for good
	struct btpick far = { 79, 5, 4, 4000000000u };
	OK(btpick_left(&far, 5) == BTPICK_REST_MAX);
	struct btpick zero = { 0 };
	OK(btpick_start(&zero, 1, 0) && zero.started == 1);
	printf("btpick: %d checks\n", count);
	return 0;
}
