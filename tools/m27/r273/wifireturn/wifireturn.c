// Starts airportd anew when our Wi-Fi interface has come back.
//
// When a Wi-Fi card leaves and returns while macOS runs (driver unloaded and loaded, card pulled out and plugged in), macOS 27.3's
// airportd keeps its connection to the interface that is gone: each request ends in 0xe00002c2 and none reaches the driver. Wi-Fi
// stays off until airportd starts anew. launchctl kickstart is refused for Apple's own services, so airportd is asked to end
// (SIGTERM, a fixed command). launchd starts it again only when a program asks it something: at once on a desktop, but seen not at
// all for 85 s without one, with Wi-Fi off all that time. So launchd is asked to start it a little later; if it runs, that does nothing.
//
// launchd starts this program when an AnxStaInterface appears, a class that only our driver has, and never on a PC without it.
// It then stays and waits for IOKit's messages; it never polls, takes no input, and keeps nothing on disk. When: see when.h.
//
// No SDK needed: the few declarations are written out here, and the .tbd files list the symbols (build.sh).
#include "when.h"

typedef unsigned int port_t;	// mach_port_t, io_object_t, io_iterator_t
typedef struct dispatch_queue_s *queue_t;
typedef void (*Matched)(void *info, port_t iterator);
struct notify_port;
struct notify_port *IONotificationPortCreate(port_t main);
void IONotificationPortSetDispatchQueue(struct notify_port *p, queue_t q);
void *IOServiceMatching(const char *name);
int IOServiceAddMatchingNotification(struct notify_port *p, const char type[128], void *matching, Matched f, void *info, port_t *iterator);
port_t IOIteratorNext(port_t iterator);
int IOObjectRelease(port_t o);
queue_t dispatch_queue_create(const char *label, void *attr);
unsigned long long dispatch_time(unsigned long long from, long long ns);
void dispatch_after_f(unsigned long long when, queue_t q, void *info, void (*f)(void *));
void dispatch_main(void) __attribute__((noreturn));
void xpc_set_event_stream_handler(const char *stream, queue_t q, void (^handler)(void *event));
unsigned long long clock_gettime_nsec_np(int clock);
int posix_spawn(int *pid, const char *path, const void *actions, const void *attr, char *const argv[], char *const envp[]);
int waitpid(int pid, int *status, int options);
void syslog(int priority, const char *format, ...) __attribute__((format(printf, 2, 3)));
enum { LOG_ERR = 3, LOG_NOTICE = 5, CLOCK_UPTIME_RAW = 8 };

#define CLASS "AnxStaInterface"
static struct when w;
static queue_t queue;

static double now(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW) / 1e9; }

static int run(char *const argv[]) {
	static char *const env[] = { 0 };
	int pid, status = -1;
	if (!posix_spawn(&pid, argv[0], 0, 0, argv, env)) waitpid(pid, &status, 0);
	return status;
}

enum { ENDED = 6 };	// launchd ends airportd by force 5 s after the request; asked while the old one still ends, it would do nothing

static void start_airportd(void *unused) {
	static char *const argv[] = { "/bin/launchctl", "kickstart", "system/com.apple.airportd", 0 };
	int status = run(argv);
	if (status) syslog(LOG_ERR, "airportd could not be started (%d)", status);
}

static void restart_airportd(void) {
	static char *const argv[] = { "/usr/bin/killall", "-TERM", "-u", "root", "airportd", 0 };
	int status = run(argv);
	dispatch_after_f(dispatch_time(0, ENDED * 1000000000LL), queue, 0, start_airportd);
	if (status) syslog(LOG_ERR, "the Wi-Fi interface is back, but airportd was not restarted (%d)", status);
	else syslog(LOG_NOTICE, "the Wi-Fi interface is back: airportd restarted (%d lately)", w.often);
}

// Each message sets its own look; one that comes too early sets none, or a restart is put off for ever by its own looks.
static void look(void *unused) {
	double t = now();
	if (wait_for(&w, t)) return;
	restarts(&w, t);
	restart_airportd();
}

static void changed(void *leaving, port_t iterator) {
	int n = 0;
	for (port_t o; (o = IOIteratorNext(iterator)); IOObjectRelease(o), n++)
		leaving ? leaves(&w, now()) : arrived(&w, now());
	double s = wait_for(&w, now());
	if (n && s >= 0) dispatch_after_f(dispatch_time(0, (long long)(s * 1e9) + 10000000), queue, 0, look);
}

int main(void) {
	port_t it;
	queue = dispatch_queue_create("wifi-return", 0);
	// launchd starts the program again and again for an event that nobody takes
	xpc_set_event_stream_handler("com.apple.iokit.matching", queue, ^(void *event) {});
	struct notify_port *p = IONotificationPortCreate(0);
	// The message that it is going to leave, not that it has left: the next one can be there before the old one is taken apart.
	static const char *const type[] = { "IOServiceWillTerminate", "IOServiceFirstMatch" };
	for (int i = 0; i < 2; i++) {
		if (!p || IOServiceAddMatchingNotification(p, type[i], IOServiceMatching(CLASS), changed, i ? 0 : &w, &it)) {
			syslog(LOG_ERR, "no messages from IOKit about the Wi-Fi interface");
			return 1;
		}
		changed(i ? 0 : &w, it);	// takes those that are there already, or no message comes
	}
	IONotificationPortSetDispatchQueue(p, queue);
	dispatch_main();
}
