// wifireturn.c as it is, on a made-up IOKit and a clock that only this test moves. Counts the restarts and when they came.
#define main job
#include "wifireturn.c"
#undef main
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <setjmp.h>
#include <stdarg.h>

void *_NSConcreteGlobalBlock[32];
static double t;	// the clock
static struct { double at; void *info; void (*f)(void *); int used; } later[4096];
static struct { double at; int leaves; } plan[4096];
static int plans, runs, logs, consumed, started;
static double run_at[4096], start_at[4096], end, came;
static struct { Matched f; void *info; } on[2];	// [0] arrivals, [1] leaving
static jmp_buf done;
static int there, asked_first;

#define CHECK(x) do { if (!(x)) { printf("test.c:%d: not true: %s (restarts: %d)\n", __LINE__, #x, runs); exit(1); } } while (0)

struct notify_port *IONotificationPortCreate(port_t m) { return (void *)8; }
void IONotificationPortSetDispatchQueue(struct notify_port *p, queue_t q) { CHECK(q == queue); }
void *IOServiceMatching(const char *n) { CHECK(!strcmp(n, "AnxStaInterface")); return (void *)8; }
// iterators: 1000 + how many are in them
static int left_in;
int IOServiceAddMatchingNotification(struct notify_port *p, const char *type, void *m, Matched f, void *info, port_t *it) {
	int leaving = !strcmp(type, "IOServiceWillTerminate");
	CHECK(leaving || !strcmp(type, "IOServiceFirstMatch"));
	on[leaving].f = f; on[leaving].info = info;
	left_in = leaving ? 0 : there;
	return 0;
}
port_t IOIteratorNext(port_t it) { return left_in ? left_in-- : 0; }
int IOObjectRelease(port_t o) { return 0; }
queue_t dispatch_queue_create(const char *l, void *a) { return (void *)8; }
unsigned long long dispatch_time(unsigned long long from, long long ns) { CHECK(ns > 0); return (t * 1e9) + ns; }
void dispatch_after_f(unsigned long long when, queue_t q, void *info, void (*f)(void *)) {
	int i = 0;
	while (later[i].used) i++;
	later[i].at = when / 1e9; later[i].info = info; later[i].f = f; later[i].used = 1;
}
void xpc_set_event_stream_handler(const char *s, queue_t q, void (^h)(void *)) { consumed = !strcmp(s, "com.apple.iokit.matching"); h(0); }
unsigned long long clock_gettime_nsec_np(int c) { CHECK(c == 8); return t * 1e9; }
int posix_spawn(int *pid, const char *path, const void *a, const void *b, char *const argv[], char *const envp[]) {
	if (!strcmp(path, "/bin/launchctl")) {	// never "-k", which would end the new one again
		CHECK(!strcmp(argv[1], "kickstart") && !strcmp(argv[2], "system/com.apple.airportd") && !argv[3] && !envp[0]);
		start_at[started++] = t;
		return 0;
	}
	CHECK(!strcmp(path, "/usr/bin/killall") && !strcmp(argv[4], "airportd") && !argv[5] && !envp[0]);
	run_at[runs++] = t;
	return 0;
}
int waitpid(int pid, int *status, int o) { *status = 0; return pid; }
void syslog(int p, const char *f, ...) { CHECK(p == LOG_NOTICE); logs++; }

void dispatch_main(void) {
	for (int k = 0;;) {
		int next = -1;
		for (int i = 0; i < 4096; i++) if (later[i].used && (next < 0 || later[i].at < later[next].at)) next = i;
		double a = next < 0 ? 1e18 : later[next].at, b = k < plans ? plan[k].at : 1e18;
		if (a > end && b > end) longjmp(done, 1);
		if (a <= b) { t = a; later[next].used = 0; later[next].f(later[next].info); }
		else { t = b; left_in = 1; int l = plan[k++].leaves; there += l ? -1 : 1; on[l].f(on[l].info, 1); }
	}
}

static void start(int already) { plans = runs = logs = started = 0; there = already; t = 5; end = 1e6; memset(&w, 0, sizeof w); memset(later, 0, sizeof later); }
static void out(double at) { plan[plans].at = at; plan[plans++].leaves = 1; }
static void in(double at) { plan[plans].at = at; plan[plans++].leaves = 0; }
static void go(void) { if (!setjmp(done)) job(); CHECK(consumed && logs == runs);
	CHECK(started == runs);			// one start for each end, when the old one is surely gone (launchd waits 5 s)
	for (int i = 0; i < runs; i++) CHECK(start_at[i] > run_at[i] + 5 && start_at[i] < run_at[i] + 10);
}

int main(void) {
	start(1); go(); CHECK(runs == 0);			// the first start, interface there first
	start(0); in(9); go(); CHECK(runs == 0);		// the program there first
	start(2); go(); CHECK(runs == 0);			// two cards
	start(0); in(9); in(30); go(); CHECK(runs == 0);
	start(1); out(100); go(); CHECK(runs == 0);		// gone for good
	start(1); out(100); in(103); go(); CHECK(runs == 1 && run_at[0] > 105 && run_at[0] < 105.1);
	start(1); out(100); in(5000); go(); CHECK(runs == 1 && run_at[0] < 5002.1);
	start(2); out(100); in(103); go(); CHECK(runs == 1);	// one card of two
	start(2); out(100); in(103); out(500); go(); CHECK(runs == 1);	// then the other one leaves for good
	start(1); out(100); in(101); out(102); in(103); go(); CHECK(runs == 1 && run_at[0] > 105);	// too short to be there
	start(1); out(100); in(101); out(102); go(); CHECK(runs == 0);

	// five returns within a minute: the first at once, the others together
	start(1); for (int i = 0; i < 5; i++) { out(100 + 10 * i); in(105 + 10 * i); }
	go(); CHECK(runs == 2 && run_at[0] < 107.1 && run_at[1] >= run_at[0] + 60 && run_at[1] < run_at[0] + 60.1);

	// comes and goes all day: never two within a minute, and hardly any at all
	for (int period = 1; period < 1500; period = period * 3 / 2 + 1) {
		start(1);
		for (int i = 0; i < 2000 && i * period < 86400; i++) { out(100 + i * period); in(100 + i * period + period / 4.0); }
		go();
		for (int i = 1; i < runs; i++) CHECK(run_at[i] - run_at[i - 1] >= 60);
		if (period * 3 / 4.0 < CALM) CHECK(runs <= STAYS + 1);
		double stayed = plan[plans - 1].at + 600.1;	// when it stays at last, Wi-Fi comes back
		CHECK(runs >= 1 && run_at[runs - 1] > plan[plans - 1].at && run_at[runs - 1] <= stayed);
	}
	// calm for ten minutes: as quick as the first time
	start(1); for (int i = 0; i < 6; i++) { out(1000 + 1000 * i); in(1005 + 1000 * i); }
	go(); CHECK(runs == 6 && run_at[5] < 6007.1);
	puts("wifireturn: all rules hold");
	return 0;
}
