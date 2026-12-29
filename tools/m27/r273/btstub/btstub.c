// Bluetooth's job. With an adapter in the PC it becomes Apple's own bluetoothd, unchanged; without one it holds bluetoothd's
// service names and answers as bluetoothd does on a Mac without a Bluetooth controller.
//
// Why not bluetoothd alone: without an adapter it ends itself every 15 to 20 s for good. Why one job for both: a name belongs
// to one job, and launchd's jobs can't be switched while macOS runs (SIP). So launchd starts this program, which looks before
// it touches a name: an adapter bluetoothd can use, and it executes bluetoothd in its own place (same process, same job).
// Otherwise it gives up root, answers, and ends when an adapter comes; launchd starts it again. bluetoothd stays when its last
// adapter is pulled out, and says "On" for good: a second copy of this program beside it ("watch") ends it then, as an
// ordinary SIGTERM, and the next start finds no adapter and answers again. btpick.h says which adapters count, and when a bluetoothd
// that keeps ending is left alone.
//
// Only the job that starts it as root names it /usr/libexec/anathema-bluetooth; both come and go with the same update of the system. Up to
// 0.1.4 the job started /Library/Anathema/anathema-btstub as nobody, with the first three names: an update of the app puts
// this program there, and so it has to do that job too. Never let a job without UserName name the old path: the old program
// there would keep root.
//
// "bluetool" answers in the place of Apple's BlueTool: bluetoothd asks it to run the scripts "boot" and "init" for a Mac's
// built-in Bluetooth chip and waits for the answer. A PC has no such chip and no scripts; an empty answer means "done".
//
// general.xpc: with nobody behind it, ContextStoreAgent and sharingd look the name up again without a pause, thousands of
// times a second, and keep launchd and logd busy with it (about 3 cores). Given a connection, they ask once and stop.
// Every message that wants an answer gets an empty one at once, because clients wait for it synchronously (WindowServer
// too); anything else is dropped. The connection stays open: closing it would make the client start over.
//
// le.att.xpc and classic.xpc: CoreBluetooth. A manager tells its program nothing before the first state message, and
// IOBluetooth waits for that without a time limit (System Settings > Siri never drew). What a program's own CoreBluetooth
// is sent on macOS 27.3 (26C62) in a VM without a controller: the state "unsupported" after the check-in, 12 as the
// result of message 12, and a controller that is off, without address or name, for message 7. No device is ever named,
// so there is nothing for a program without the user's Bluetooth permission to learn here.
//
// Nothing from the messages is stored or logged. No SDK needed: the few declarations are written out here, and
// the .tbd files list the symbols (build.sh).
#include "btpick.h"
typedef void *xpc_object_t;
struct _xpc_type_s;
extern const struct _xpc_type_s _xpc_type_connection, _xpc_type_dictionary;
extern struct dispatch_queue_s _dispatch_main_q;
const struct _xpc_type_s *xpc_get_type(xpc_object_t);
xpc_object_t xpc_connection_create_mach_service(const char *, struct dispatch_queue_s *, unsigned long long);
void xpc_connection_set_event_handler(xpc_object_t, void (^)(xpc_object_t));
void xpc_connection_resume(xpc_object_t);
void xpc_connection_send_message(xpc_object_t, xpc_object_t);
xpc_object_t xpc_dictionary_create_reply(xpc_object_t);
void xpc_release(xpc_object_t);
void dispatch_main(void) __attribute__((noreturn));
xpc_object_t xpc_dictionary_create(const char *const *, const xpc_object_t *, unsigned long);
long long xpc_dictionary_get_int64(xpc_object_t, const char *);
void xpc_dictionary_set_int64(xpc_object_t, const char *, long long);
void xpc_dictionary_set_bool(xpc_object_t, const char *, _Bool);
void xpc_dictionary_set_string(xpc_object_t, const char *, const char *);
void xpc_dictionary_set_value(xpc_object_t, const char *, xpc_object_t);
enum { LISTENER = 1 }; // XPC_CONNECTION_MACH_SERVICE_LISTENER
enum { CHECK_IN = 1, STATE = 6, CONTROLLER = 7, QUERY = 12 }; // kCBMsgId
enum { UNSUPPORTED = 2 };                                    // CBManagerState

static void send_state(xpc_object_t peer) {
	xpc_object_t m = xpc_dictionary_create(0, 0, 0), a = xpc_dictionary_create(0, 0, 0);
	xpc_dictionary_set_int64(a, "kCBMsgArgState", UNSUPPORTED);
	xpc_dictionary_set_int64(m, "kCBMsgId", STATE);
	xpc_dictionary_set_value(m, "kCBMsgArgs", a);
	xpc_connection_send_message(peer, m);
	xpc_release(a);
	xpc_release(m);
}

static void fill(xpc_object_t r, long long id) {
	if (id == QUERY) xpc_dictionary_set_int64(r, "kCBMsgArgResult", 12);
	if (id != CONTROLLER) return;
	xpc_dictionary_set_bool(r, "kCBMsgArgConnectableState", 0);
	xpc_dictionary_set_bool(r, "kCBMsgArgDiscoverableState", 0);
	xpc_dictionary_set_bool(r, "kCBMsgArgInquiryState", 0);
	xpc_dictionary_set_int64(r, "kCBMsgArgBTPowerState", 0);
	xpc_dictionary_set_string(r, "kCBMsgArgAddressString", "00:00:00:00:00:00");
	xpc_dictionary_set_string(r, "kCBMsgArgName", "");
}

static void serve(const char *name, _Bool core_bluetooth) {
	xpc_object_t l = xpc_connection_create_mach_service(name, &_dispatch_main_q, LISTENER);
	xpc_connection_set_event_handler(l, ^(xpc_object_t peer) {
		if (xpc_get_type(peer) != &_xpc_type_connection) return;
		xpc_connection_set_event_handler(peer, ^(xpc_object_t m) {
			if (xpc_get_type(m) != &_xpc_type_dictionary) return;
			long long id = core_bluetooth ? xpc_dictionary_get_int64(m, "kCBMsgId") : 0;
			if (id == CHECK_IN) send_state(peer);
			xpc_object_t r = xpc_dictionary_create_reply(m);
			if (!r) return;
			fill(r, id);
			xpc_connection_send_message(peer, r);
			xpc_release(r);
		});
		xpc_connection_resume(peer);
	});
	xpc_connection_resume(l);
}

// the rest of the names in the job: programs that ask there get an empty answer, as at general.xpc
static const char *const others[] = {
	"com.apple.BTAudioHALPlugin.xpc", "com.apple.ExposureNotification", "com.apple.ULLAConcierge.xpc.diagnostics",
	"com.apple.bluetooth.BTPacketLogger", "com.apple.bluetooth.BTPacketLogger.ios", "com.apple.bluetooth.cloudkit.xpc",
	"com.apple.bluetooth.xpc", "com.apple.server.bluetooth", "com.apple.server.bluetooth.bbprovider.xpc",
	"com.apple.server.bluetooth.le.pipe.xpc", "com.apple.wirelessproxd",
	"com.apple.usernotifications.delegate.com.apple.ExposureNotification.UserNotification",
};

typedef unsigned int io_object_t; // a mach port name
typedef const void *CFTypeRef;
extern const CFTypeRef kCFAllocatorDefault, kCFBooleanTrue;
CFTypeRef CFStringCreateWithCString(CFTypeRef, const char *, unsigned);
unsigned long CFGetTypeID(CFTypeRef), CFNumberGetTypeID(void);
unsigned char CFNumberGetValue(CFTypeRef, long, void *);
unsigned long CFDataGetTypeID(void);
const char *CFDataGetBytePtr(CFTypeRef);
long CFDataGetLength(CFTypeRef);
void CFRelease(CFTypeRef);
void *IOServiceMatching(const char *);
void *IONotificationPortCreate(unsigned);
void IONotificationPortSetDispatchQueue(void *, struct dispatch_queue_s *);
int IOServiceAddMatchingNotification(void *, const char *, void *, void (*)(void *, io_object_t), void *, io_object_t *);
int IOServiceGetMatchingServices(unsigned, void *, io_object_t *);
io_object_t IOIteratorNext(io_object_t);
int IOObjectRelease(io_object_t), IOObjectConformsTo(io_object_t, const char *);
int IORegistryEntryGetRegistryEntryID(io_object_t, uint64_t *), IORegistryEntryGetChildIterator(io_object_t, const char *, io_object_t *);
CFTypeRef IORegistryEntryCreateCFProperty(io_object_t, CFTypeRef, CFTypeRef, unsigned);
enum { UTF8 = 0x08000100, SINT64 = 4 }; // kCFStringEncodingUTF8, kCFNumberSInt64Type

static uint32_t number(io_object_t o, const char *name) {
	CFTypeRef k = CFStringCreateWithCString(kCFAllocatorDefault, name, UTF8), v = k ? IORegistryEntryCreateCFProperty(o, k, kCFAllocatorDefault, 0) : 0;
	long long n = -1;
	if (v && (CFGetTypeID(v) != CFNumberGetTypeID() || !CFNumberGetValue(v, SINT64, &n))) n = -1;
	if (v) CFRelease(v);
	if (k) CFRelease(k);
	return n < 0 || n > 0xffffffffll ? 0xffffffffu : (uint32_t)n;
}

static _Bool class_of(io_object_t o, const char *c, const char *s, const char *p) { return btpick_class(number(o, c), number(o, s), number(o, p)); }

// ready for bluetoothd: a number it takes, Bluetooth by class, and AnathemaBTFirmware done with it (it stays attached while an
// adapter waits for its firmware, and for good when there is none)
static _Bool ready(io_object_t dev) {
	if (!btpick_listed(number(dev, "idVendor"), number(dev, "idProduct"))) return 0;
	_Bool bt = class_of(dev, "bDeviceClass", "bDeviceSubClass", "bDeviceProtocol"), busy = 0;
	io_object_t it, c;
	if (IORegistryEntryGetChildIterator(dev, "IOService", &it)) return bt;
	while ((c = IOIteratorNext(it))) {
		busy |= IOObjectConformsTo(c, "AnathemaBTFirmware");
		bt |= class_of(c, "bInterfaceClass", "bInterfaceSubClass", "bInterfaceProtocol");
		IOObjectRelease(c);
	}
	IOObjectRelease(it);
	return bt && !busy;
}

// a Bluetooth adapter in any state: also one that has no firmware yet, as after waking
static _Bool present(void) {
	io_object_t it, c;
	_Bool yes = 0;
	static const char *const cls[] = { "IOUSBHostDevice", "IOUSBHostInterface", "AnathemaBTFirmware" };
	for (int i = 0; i < 3 && !yes; i++) {
		if (IOServiceGetMatchingServices(0, IOServiceMatching(cls[i]), &it)) continue;
		while ((c = IOIteratorNext(it))) {
			// the driver is attached to an adapter only as long as it works on it
			yes |= i == 2 || (i == 1 ? class_of(c, "bInterfaceClass", "bInterfaceSubClass", "bInterfaceProtocol") : class_of(c, "bDeviceClass", "bDeviceSubClass", "bDeviceProtocol"));
			IOObjectRelease(c);
		}
		IOObjectRelease(it);
	}
	return yes;
}

static _Bool board(void) {
	io_object_t it, e;
	_Bool mac = 0;
	if (IOServiceGetMatchingServices(0, IOServiceMatching("IOPlatformExpertDevice"), &it)) return 0;
	while ((e = IOIteratorNext(it))) {
		CFTypeRef k = CFStringCreateWithCString(kCFAllocatorDefault, "board-id", UTF8), v = k ? IORegistryEntryCreateCFProperty(e, k, kCFAllocatorDefault, 0) : 0;
		if (v && CFGetTypeID(v) == CFDataGetTypeID()) mac |= btpick_board(CFDataGetBytePtr(v), CFDataGetLength(v));
		if (v) CFRelease(v);
		if (k) CFRelease(k);
		IOObjectRelease(e);
	}
	IOObjectRelease(it);
	return mac;
}

// AnathemaBTFirmware tells bluetoothd, and nobody else, the name of a Mac with USB Bluetooth for this adapter (btboard.h there): we
// see no board-id then, only this mark
static _Bool told(io_object_t dev) {
	CFTypeRef k = CFStringCreateWithCString(kCFAllocatorDefault, "AnathemaBTBoard", UTF8), v = k ? IORegistryEntryCreateCFProperty(dev, k, kCFAllocatorDefault, 0) : 0;
	_Bool yes = v == kCFBooleanTrue;
	if (v) CFRelease(v);
	if (k) CFRelease(k);
	return yes;
}

// those bluetoothd can use, on this PC
static uint64_t adapters(void) {
	io_object_t it, d;
	uint64_t sum = 0, id;
	_Bool mac = board();
	if (IOServiceGetMatchingServices(0, IOServiceMatching("IOUSBHostDevice"), &it)) return 0;
	while ((d = IOIteratorNext(it))) {
		if (ready(d) && (mac || told(d)) && !IORegistryEntryGetRegistryEntryID(d, &id)) sum += id;
		IOObjectRelease(d);
	}
	IOObjectRelease(it);
	return sum;
}

int open(const char *, int, ...), close(int);
long read(int, void *, unsigned long), pwrite(int, const void *, unsigned long, long long);
int execv(const char *, char *const *), setuid(unsigned), setgid(unsigned), setgroups(int, const unsigned *);
void exit(int) __attribute__((noreturn));
uint64_t clock_gettime_nsec_np(int);
unsigned getuid(void), geteuid(void), getgid(void), getegid(void);
struct stat { // of 64 bit macOS
	int dev;
	uint16_t mode, nlink;
	uint64_t ino;
	uint32_t uid, gid;
	char rest[120];
};
int fstat(int, struct stat *) __asm("_fstat$INODE64");
enum { RDWR_CREAT_NOFOLLOW_CLOEXEC_NONBLOCK = 0x2 | 0x200 | 0x100 | 0x1000000 | 0x4, MONOTONIC_RAW = 4, NOBODY = -2 };

// group daemon may write in that folder too: only a file that root made, and nobody else can write or reach by another name
static _Bool roots_file(int f) {
	struct stat s;
	return !fstat(f, &s) && (s.mode & 0170000) == 0100000 && !(s.mode & 022) && !s.uid && s.nlink == 1;
}

static _Bool give_up_root(void) {
	unsigned n = NOBODY;
	if (setgroups(0, 0) || setgid(NOBODY) || setuid(NOBODY)) return 0;
	return getuid() == n && geteuid() == n && getgid() == n && getegid() == n && setuid(0);
}

static uint64_t given_up_with; // the adapters bluetoothd could do nothing with

static void came(void *ctx, io_object_t it) {
	(void)ctx;
	for (io_object_t o; (o = IOIteratorNext(it));) IOObjectRelease(o);
	uint64_t a = adapters();
	if (a && a != given_up_with) exit(0); // launchd starts us again, as root
}

// "watch": the child of the job's process, which is bluetoothd by now. Awake time only: after waking an adapter comes back
// a few seconds late. launchd ends this process with the job.
enum { GONE_S = 20, SIGTERM = 15, SIGKILL = 9 };
int getppid(void), kill(int, int), waitpid(int, int *, int), posix_spawn(int *, const char *, const void *, const void *, char *const *, char *const *);
extern char **environ;
void dispatch_after_f(uint64_t, struct dispatch_queue_s *, void *, void (*)(void *));
uint64_t dispatch_time(uint64_t, int64_t);

static void rested(void *ctx) {
	(void)ctx;
	if (adapters()) exit(0); // as above: one more try
}

static _Bool looking;
static void look(void *ctx) {
	(void)ctx;
	looking = 0;
	if (getppid() <= 1) exit(0);
	if (!present()) kill(getppid(), SIGTERM); // it may take a while, or be ignored: once is enough, a new adapter helps it too
}

static void went(void *ctx, io_object_t it) {
	(void)ctx;
	for (io_object_t o; (o = IOIteratorNext(it));) IOObjectRelease(o);
	if (looking || present()) return;
	looking = 1;
	dispatch_after_f(dispatch_time(0, GONE_S * 1000000000ll), &_dispatch_main_q, 0, look);
}

static int watch(void) {
	io_object_t it;
	void *port = IONotificationPortCreate(0);
	if (!port) return 1;
	IONotificationPortSetDispatchQueue(port, &_dispatch_main_q);
	if (IOServiceAddMatchingNotification(port, "IOServiceTerminate", IOServiceMatching("IOUSBHostDevice"), went, 0, &it)) return 1;
	went(0, it);
	dispatch_main();
}

static void serve_first(void) {
	serve("com.apple.server.bluetooth.general.xpc", 0);
	serve("com.apple.server.bluetooth.le.att.xpc", 1);
	serve("com.apple.server.bluetooth.classic.xpc", 1);
}

int main(int argc, char **argv) {
	if (argc > 1 && argv[1][0] == 'b') { // "bluetool", as nobody (its job says so)
		serve("com.apple.BlueTool", 0);
		dispatch_main();
	}
	if (argc > 1) return watch();
	if (geteuid()) { // the job up to 0.1.4: no bluetoothd without root, so an adapter is nothing to end for
		serve_first();
		dispatch_main();
	}
	struct btpick was = { 0 };
	uint64_t a = adapters();
	int f = open("/private/var/run/anathema-bluetooth", RDWR_CREAT_NOFOLLOW_CLOEXEC_NONBLOCK, 0600); // empty after each start of macOS
	_Bool ours = f >= 0 && roots_file(f);
	if (ours && read(f, &was, sizeof was) != sizeof was) was = (struct btpick){ 0 };
	uint64_t now = clock_gettime_nsec_np(MONOTONIC_RAW) / 1000000000;
	_Bool go = btpick_start(&was, a, now);
	// without a place to count, a bluetoothd that keeps ending would do so for good
	if (!ours || pwrite(f, &was, sizeof was, 0) != sizeof was) go = 0;
	if (go) {
		char *const v[] = { "/usr/sbin/bluetoothd", 0 }, *const w[] = { "/usr/libexec/anathema-bluetooth", "watch", 0 };
		int pid, none = posix_spawn(&pid, w[0], 0, 0, w, environ); // without it bluetoothd only says "On" too long
		execv(v[0], v);
		if (!none && !kill(pid, SIGKILL)) waitpid(pid, 0, 0); // still here: it would watch us, as root
	}
	if (f >= 0) close(f);
	given_up_with = a;
	uint64_t left = ours && a ? btpick_left(&was, now) : 0; // awake time below: a sleep only makes it later
	if (left) dispatch_after_f(dispatch_time(0, (int64_t)(left + 1) * 1000000000ll), &_dispatch_main_q, 0, rested);
	if (!give_up_root()) return 1;

	serve_first();
	for (unsigned i = 0; i < sizeof others / sizeof *others; i++) serve(others[i], 0);

	// the interfaces too: those of a composite adapter come after it, and tell its class
	static const char *const what[] = { "IOUSBHostDevice", "IOUSBHostInterface" };
	void *port = IONotificationPortCreate(0);
	if (port) IONotificationPortSetDispatchQueue(port, &_dispatch_main_q);
	for (int i = 0; port && i < 2; i++) {
		io_object_t it;
		if (!IOServiceAddMatchingNotification(port, "IOServiceMatched", IOServiceMatching(what[i]), came, 0, &it)) came(0, it);
	}
	dispatch_main();
}
