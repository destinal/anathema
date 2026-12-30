// clang -fblocks -Wall -Wextra -Werror -fsanitize=address,undefined test_btstub.c && ./a.out
// The launcher's main() on the host, with macOS's calls played here: who it is when it answers, and what it starts.
#include <setjmp.h>
#include <stdio.h>
#include <string.h>
#define open t_open
#define close t_close
#define read t_read
#define pwrite t_pwrite
#define execv t_execv
#define setuid t_setuid
#define setgid t_setgid
#define setgroups t_setgroups
#define getuid t_getuid
#define geteuid t_geteuid
#define getgid t_getgid
#define getegid t_getegid
#define fstat t_fstat
#define exit t_exit
#define kill t_kill
#define waitpid t_waitpid
#define getppid t_getppid
#define posix_spawn t_posix_spawn
#define environ t_environ
#define __asm(x)
#define main launcher
#include "btstub.c"
#undef main
#undef exit
#undef __asm
void exit(int) __attribute__((noreturn));
#define OK(x) ((x) ? (void)count++ : (printf("line %d: %s\n", __LINE__, #x), exit(1)))
static int count;
static jmp_buf out;
const struct _xpc_type_s { int x; } _xpc_type_connection, _xpc_type_dictionary;
struct dispatch_queue_s { int x; } _dispatch_main_q;
const CFTypeRef kCFAllocatorDefault, kCFBooleanTrue = "yes";
void *_NSConcreteStackBlock[32], *_NSConcreteGlobalBlock[32];
void _Block_object_assign(void *d, const void *s, const int f) { (void)d; (void)s; (void)f; }
void _Block_object_dispose(const void *o, const int f) { (void)o; (void)f; }
char **t_environ;

static struct { _Bool adapter, exec_works, sticky, sticky_gid, no_file; struct stat file; } pc;
static unsigned uid, gid;
static int names, spawned, killed, waited, notices, opened, execs, groups;
static _Bool as_root; // a name was served by root
static char program[64];

xpc_object_t xpc_connection_create_mach_service(const char *n, struct dispatch_queue_s *q, unsigned long long f) { (void)n; (void)q; (void)f; names++; as_root |= !uid; return &names; }
const struct _xpc_type_s *xpc_get_type(xpc_object_t o) { (void)o; return 0; }
void xpc_connection_set_event_handler(xpc_object_t o, void (^h)(xpc_object_t)) { (void)o; (void)h; }
void xpc_connection_resume(xpc_object_t o) { (void)o; }
void xpc_connection_send_message(xpc_object_t o, xpc_object_t m) { (void)o; (void)m; }
xpc_object_t xpc_dictionary_create_reply(xpc_object_t o) { return o; }
void xpc_release(xpc_object_t o) { (void)o; }
void dispatch_main(void) { longjmp(out, 1); }
xpc_object_t xpc_dictionary_create(const char *const *k, const xpc_object_t *v, unsigned long n) { (void)k; (void)v; (void)n; return 0; }
long long xpc_dictionary_get_int64(xpc_object_t o, const char *k) { (void)o; (void)k; return 0; }
void xpc_dictionary_set_int64(xpc_object_t o, const char *k, long long v) { (void)o; (void)k; (void)v; }
void xpc_dictionary_set_bool(xpc_object_t o, const char *k, _Bool v) { (void)o; (void)k; (void)v; }
void xpc_dictionary_set_string(xpc_object_t o, const char *k, const char *v) { (void)o; (void)k; (void)v; }
void xpc_dictionary_set_value(xpc_object_t o, const char *k, xpc_object_t v) { (void)o; (void)k; (void)v; }

// one adapter that our driver marked: object 1, its iterator 2, no children
static int left;
CFTypeRef CFStringCreateWithCString(CFTypeRef a, const char *s, unsigned e) { (void)a; (void)e; return s; }
unsigned long CFGetTypeID(CFTypeRef v) { return v == kCFBooleanTrue ? 1 : 2; }
unsigned long CFNumberGetTypeID(void) { return 2; }
unsigned long CFDataGetTypeID(void) { return 3; }
const char *CFDataGetBytePtr(CFTypeRef v) { return v; }
long CFDataGetLength(CFTypeRef v) { (void)v; return 0; }
void CFRelease(CFTypeRef v) { (void)v; }
unsigned char CFNumberGetValue(CFTypeRef v, long t, void *to) { (void)t; memcpy(to, v, 8); return 1; }
void *IOServiceMatching(const char *c) { return (void *)(uintptr_t)c; }
void *IONotificationPortCreate(unsigned p) { (void)p; return &left; }
void IONotificationPortSetDispatchQueue(void *p, struct dispatch_queue_s *q) { (void)p; (void)q; }
int IOServiceAddMatchingNotification(void *p, const char *t, void *m, void (*f)(void *, io_object_t), void *c, io_object_t *it) { (void)p; (void)t; (void)m; (void)f; (void)c; notices++; *it = 0; return 0; }
int IOServiceGetMatchingServices(unsigned p, void *m, io_object_t *it) { (void)p; *it = 2; left = pc.adapter && !strcmp(m, "IOUSBHostDevice"); return 0; }
io_object_t IOIteratorNext(io_object_t it) { return it == 2 && left ? left--, 1 : 0; }
int IOObjectRelease(io_object_t o) { (void)o; return 0; }
int IOObjectConformsTo(io_object_t o, const char *c) { (void)o; (void)c; return 0; }
int IORegistryEntryGetRegistryEntryID(io_object_t o, uint64_t *id) { *id = o + 99; return 0; }
int IORegistryEntryGetChildIterator(io_object_t o, const char *p, io_object_t *it) { (void)o; (void)p; *it = 3; return 0; }
CFTypeRef IORegistryEntryCreateCFProperty(io_object_t o, CFTypeRef k, CFTypeRef a, unsigned f) {
	(void)o; (void)a; (void)f;
	static const struct { const char *k; long long v; } is[] = { { "idVendor", 0x0a12 }, { "idProduct", 1 }, { "bDeviceClass", 0xe0 }, { "bDeviceSubClass", 1 }, { "bDeviceProtocol", 1 } };
	for (unsigned i = 0; i < 5; i++) if (!strcmp(k, is[i].k)) return &is[i].v;
	return strcmp(k, "AnathemaBTBoard") ? 0 : kCFBooleanTrue;
}

int t_open(const char *p, int f, ...) { (void)p; opened = f; return pc.no_file ? -1 : 7; }
int t_close(int f) { (void)f; return 0; }
long t_read(int f, void *b, unsigned long n) { (void)f; (void)b; (void)n; return 0; }
long t_pwrite(int f, const void *b, unsigned long n, long long o) { (void)f; (void)b; (void)o; return (long)n; }
int t_fstat(int f, struct stat *s) { (void)f; *s = pc.file; return 0; }
int t_execv(const char *p, char *const *v) { (void)p; (void)v; execs++; if (pc.exec_works) longjmp(out, 2); return -1; }
int t_posix_spawn(int *pid, const char *p, const void *a, const void *b, char *const *v, char *const *e) { (void)a; (void)b; (void)v; (void)e; *pid = 42; spawned++; strcpy(program, p); return 0; }
int t_kill(int p, int s) { killed += p == 42 && s == 9 && !uid; return 0; }
int t_waitpid(int p, int *s, int o) { (void)s; (void)o; waited += p == 42; return p; }
int t_getppid(void) { return 1; }
int t_setgroups(int n, const unsigned *g) { (void)n; (void)g; groups++; return uid ? -1 : 0; }
int t_setgid(unsigned g) { if (uid) return -1; if (!pc.sticky_gid) gid = g; return 0; }
int t_setuid(unsigned u) { if (uid && u != uid) return -1; if (!pc.sticky) uid = u; return 0; }
unsigned t_getuid(void) { return uid; }
unsigned t_geteuid(void) { return uid; }
unsigned t_getgid(void) { return gid; }
unsigned t_getegid(void) { return gid; }
void t_exit(int c) { (void)c; longjmp(out, 3); }
uint64_t clock_gettime_nsec_np(int c) { (void)c; return 5000000000000ull; }
void dispatch_after_f(uint64_t t, struct dispatch_queue_s *q, void *c, void (*f)(void *)) { (void)t; (void)q; (void)c; (void)f; }
uint64_t dispatch_time(uint64_t a, int64_t d) { return a + (uint64_t)d; }

// 1: it answers, 2: it is bluetoothd now, 3: it ended, 0: main returned
static int start(unsigned who, char *arg) {
	char *argv[] = { "x", arg, 0 };
	uid = gid = who;
	names = spawned = killed = waited = notices = opened = execs = groups = as_root = 0;
	int how = setjmp(out);
	if (!how) launcher(arg ? 2 : 1, argv);
	return how;
}

int main(void) {
	const unsigned nobody = NOBODY;
	const struct stat good = { .mode = 0100600, .nlink = 1 };
	pc.file = good;
	// the job of this version, as root
	OK(start(0, 0) == 1 && names == 15 && !as_root && uid == nobody && gid == nobody && notices == 2 && !spawned);
	OK(opened == 0x1000306);
	pc.adapter = pc.exec_works = 1;
	OK(start(0, 0) == 2 && spawned == 1 && !names && !strcmp(program, "/usr/libexec/anathema-bluetooth"));
	pc.exec_works = 0;
	OK(start(0, 0) == 1 && execs == 1 && killed == 1 && waited == 1 && names == 15 && !as_root);
	pc.exec_works = 1;
	// a job up to 0.1.4, as nobody: its three names, with and without an adapter, and nothing that ends it
	for (int i = 0; i < 2; i++) {
		pc.adapter = i;
		OK(start(nobody, 0) == 1 && names == 3 && !notices && !opened && !execs && !groups);
	}
	OK(start(nobody, "bluetool") == 1 && names == 1);
	// somebody else's file: no bluetoothd, the names all the same
	struct stat odd[] = { good, good, good, good, good };
	odd[0].uid = 1, odd[1].nlink = 2, odd[2].mode = 0010600, odd[3].mode = 0100620, odd[4].mode = 0040700;
	for (int i = 0; i < 5; i++) {
		pc.file = odd[i];
		OK(start(0, 0) == 1 && !execs && names == 15 && !as_root);
	}
	pc.file = good, pc.no_file = 1;
	OK(start(0, 0) == 1 && !execs && names == 15);
	pc.no_file = 0, pc.adapter = 0;
	// root that didn't go: no name at all
	pc.sticky = 1;
	OK(start(0, 0) == 0 && !names);
	pc.sticky = 0, pc.sticky_gid = 1;
	OK(start(0, 0) == 0 && !names);
	printf("%d checks passed\n", count);
}
