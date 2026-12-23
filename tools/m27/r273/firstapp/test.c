// The cases of decide.h: cc -Wall -Wno-initializer-overrides test.c && ./a.out (build.sh runs it)
#include "decide.h"
#include <stdio.h>

static int bad;
// one login: look at it every half second for ten minutes; what happened, and when
static void login(const char *what, struct look (*at)(double), enum verdict want, double from, double to)
{
	struct state s = {0};
	for (double t = 0.5; t < 600; t += 0.5) {
		struct look l = at(t);
		l.t = t;
		enum verdict v = decide(&s, l);
		if (v == WAIT)
			continue;
		bool ok = v == want && t >= from && t <= to;
		printf("%s %-60s %s after %.1f s\n", ok ? "ok " : "BAD", what, v == ACT ? "acts" : "ends", t);
		bad += !ok;
		return;
	}
	printf("BAD %-60s never ends\n", what);
	bad++;
}
#define L(...) (struct look){ .console = true, .front = FRONT_OTHER, __VA_ARGS__ }
static struct look fast(double t) { return t < 3 ? L() : t < 4 ? L(.bar = true, .app = true) : L(.bar = true, .app = true, .front = FRONT_AXUI); }
static struct look stuck(double t) { return t < 4 ? L() : t < 20 ? L(.front = FRONT_AXUI) : L(.front = FRONT_AXUI, .app = true); }
static struct look slow(double t) { return t < 4 ? L() : t < 150 ? L(.front = FRONT_AXUI) : L(.front = FRONT_AXUI, .app = true); }
static struct look finder(double t) { return t < 20 ? L(.front = FRONT_AXUI) : t < 21 ? L(.front = FRONT_AXUI, .app = true) : L(.bar = true, .app = true); }
static struct look clicked(double t) { return t < 6 ? L(.front = FRONT_AXUI, .app = true, .bar = t >= 2) : L(.front = FRONT_AXUI, .app = true); }
static struct look password(double t) { (void)t; return L(.app = true); }
static struct look dialog(double t) { return t > 5 && t < 30 ? L(.app = true) : L(.app = true, .front = t < 5 ? FRONT_OTHER : FRONT_AXUI); }
static struct look other(double t) { (void)t; return L(.app = true, .front = FRONT_AXUI, .console = false); }
static struct look noapp(double t) { (void)t; return L(.front = FRONT_AXUI); }
int main(void)
{
	login("a normal login", fast, END, 3, 3);
	login("AccessibilityUIServer first, apps ready later", stuck, ACT, 23, 23);
	login("the same on a very slow disk", slow, ACT, 153, 153);
	login("nothing to restore, Finder takes the front late", finder, END, 21, 21);
	login("the user clicks an app at once", clicked, END, 2, 2);
	login("a login or password window stays in front", password, END, 60, 61);
	login("a dialog in front, then nobody", dialog, ACT, 33, 34);
	login("another user is on the screen", other, END, 60, 61);
	login("no app ever starts", noapp, END, 300, 300);
	return bad != 0;
}
