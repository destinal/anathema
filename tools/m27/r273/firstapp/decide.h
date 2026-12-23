// When anathema-first-app may act: no system calls here, so that test.c can go through every case on any computer.
#pragma once
#include <stdbool.h>

enum front { FRONT_AXUI, FRONT_OTHER };      // who has the front: AccessibilityUIServer, or anybody else (nobody known too)
struct look {
	double t;               // seconds since this program started
	bool bar;               // the menu bar is on the screen: a normal app has or had the front
	enum front front;
	bool console;           // this login is the one on the screen
	bool app;               // a normal app has finished launching
};
struct state { double app_since, stuck_since; bool begun, stuck; };
enum verdict { WAIT, ACT, END };

#define STUCK_FOR 3.0           // this long without a menu bar although an app is ready: the usual way in did not happen
#define AFTER_APP 60.0          // the end, counted from the first normal app being ready (a slow disk can need minutes to that)
#define LIMIT 300.0             // the end in any case

static inline enum verdict decide(struct state *s, struct look l)
{
	if (l.bar || l.t >= LIMIT)
		return END;
	if (l.app && !s->begun)
		s->begun = true, s->app_since = l.t;
	if (s->begun && l.t - s->app_since >= AFTER_APP)
		return END;
	// Only AccessibilityUIServer is ever sent back. A login or password window, a first-run dialog, a notification that
	// asks something: whatever else is in front stays there.
	if (!l.app || !l.console || l.front != FRONT_AXUI) {
		s->stuck = false;
		return WAIT;
	}
	if (!s->stuck)
		s->stuck = true, s->stuck_since = l.t;
	return l.t - s->stuck_since >= STUCK_FOR ? ACT : WAIT;
}
