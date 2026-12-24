// SPDX-License-Identifier: MIT
// iconshaders.m: has the shaders of the app icons compiled before anybody logs in.
// Without a GPU iconservicesagent draws on lavapipe (softicons.m), and most of the time of the first icons goes into
// compiling: 30 to 60 s of processor time, once per login, while the Dock and the Finder wait. The machine code fits this
// processor, this macOS and this build of the layer only, and it is made from macOS's shaders, so it cannot come with the
// installation. launchd starts this program as root at every boot. If /Library/Anathema/Shaders/current is not from this
// system, root's own icon agent draws some icons at background priority and llvmpipe keeps the code in Shaders/new, which
// then takes current's place. When somebody logs in it stops, hands out what there is, and goes on a few minutes later.
// Only root writes there; the agents of users only read (softicons.m checks owner and modes).
#import <AppKit/AppKit.h>
#import <SystemConfiguration/SystemConfiguration.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#include <copyfile.h>
#include <libproc.h>
#include <os/log.h>
#include <signal.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <sys/sysctl.h>
#include <unistd.h>

#define TOP "/Library/Anathema/Shaders"
#define NEW TOP "/new"
#define CURRENT TOP "/current"
#define FRAMEWORKS "/System/Library/Extensions/AnathemaMetal.bundle/Contents/Frameworks/"

static os_log_t slog;

// what the code depends on. (Mesa checks its library's UUID and the processor by itself; this only says when to work again.)
static NSString *identity(void)
{
	NSMutableString *s = [NSMutableString string];
	for (const char *const *p = (const char *const[]){"kern.osversion", "machdep.cpu.brand_string", NULL}; *p; p++) {
		char b[256] = "";
		size_t n = sizeof b - 1;
		sysctlbyname(*p, b, &n, NULL, 0);
		[s appendFormat:@"%s\n", b];
	}
	[s appendFormat:@"%ld processors\n", sysconf(_SC_NPROCESSORS_CONF)];
	for (const char *const *p = (const char *const[]){"/Library/Anathema/Vulkan/lib/libvulkan_lvp.dylib", FRAMEWORKS "libanametal.dylib",
	                                                 FRAMEWORKS "libanasofticons.dylib", NULL}; *p; p++) {
		struct stat st;
		if (stat(*p, &st))
			return nil;
		[s appendFormat:@"%s %lld %ld %llu\n", *p, (long long)st.st_size, (long)st.st_mtimespec.tv_sec, (unsigned long long)st.st_ino];
	}
	return s;
}

static BOOL somebodyLoggedIn(void)
{
	uid_t uid = 0;
	NSString *who = CFBridgingRelease(SCDynamicStoreCopyConsoleUser(NULL, &uid, NULL));
	return who && uid >= 500 && ![who isEqualToString:@"loginwindow"];
}

static void eachRootAgent(void (^f)(pid_t))
{
	int n = proc_listpids(PROC_UID_ONLY, 0, NULL, 0);
	NSMutableData *d = [NSMutableData dataWithLength:(NSUInteger)MAX(n, 0) + 64 * sizeof(pid_t)];
	n = proc_listpids(PROC_UID_ONLY, 0, d.mutableBytes, (int)d.length) / (int)sizeof(pid_t);
	for (int i = 0; i < n; i++) {
		char path[PROC_PIDPATHINFO_MAXSIZE] = "";
		pid_t p = ((pid_t *)d.mutableBytes)[i];
		if (p > 0 && proc_pidpath(p, path, sizeof path) > 0 && !strcmp(path, "/System/Library/CoreServices/iconservicesagent"))
			f(p);
	}
}
static void endAgent(void)
{
	eachRootAgent(^(pid_t p) { kill(p, SIGKILL); });
	usleep(300000);
}

static void draw(NSImage *im, int px)
{
	CGColorSpaceRef cs = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
	CGContextRef x = CGBitmapContextCreate(NULL, px, px, 8, 0, cs, (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
	NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithCGContext:x flipped:NO];
	[im drawInRect:NSMakeRect(0, 0, px, px) fromRect:NSZeroRect operation:NSCompositingOperationCopy fraction:1];
	NSGraphicsContext.currentContext = nil;
	CGContextRelease(x);
	CGColorSpaceRelease(cs);
}

static long long codeBytes(void)
{
	long long n = 0;
	for (NSString *f in [NSFileManager.defaultManager enumeratorAtPath:@NEW])
		if ([f.lastPathComponent isEqualToString:@"foz_cache.foz"]) {
			struct stat st;
			n += lstat([@NEW "/" stringByAppendingString:f].fileSystemRepresentation, &st) ? 0 : st.st_size;
		}
	return n;
}

// new takes current's place in one step; an agent that has the old files open goes on with them
static BOOL handOut(NSString *id, BOOL complete)
{
	NSFileManager *fm = NSFileManager.defaultManager;
	for (NSString *f in [fm enumeratorAtPath:@NEW]) {
		const char *p = [@NEW "/" stringByAppendingString:f].fileSystemRepresentation;
		struct stat st;
		if (lstat(p, &st))
			continue;
		if ([f.lastPathComponent isEqualToString:@"index"])
			unlink(p); // Mesa's list for keeping a cache small, 2 MB; readers do not use it
		else
			chmod(p, S_ISDIR(st.st_mode) ? 0755 : 0644);
	}
	NSString *note = [id stringByAppendingString:complete ? @"complete\n" : @"partial\n"];
	if (![note writeToFile:@NEW "/made-for" atomically:YES encoding:NSUTF8StringEncoding error:nil] || chmod(NEW "/made-for", 0644) || chmod(NEW, 0755))
		return NO;
	struct stat st;
	int r = lstat(CURRENT, &st) ? rename(NEW, CURRENT) : renamex_np(NEW, CURRENT, RENAME_SWAP);
	[fm removeItemAtPath:@NEW error:nil];
	return r == 0;
}

static BOOL begin(NSString *id)
{
	NSFileManager *fm = NSFileManager.defaultManager;
	[fm removeItemAtPath:@NEW error:nil];
	mkdir(TOP, 0755);
	NSString *old = [NSString stringWithContentsOfFile:@CURRENT "/made-for" encoding:NSUTF8StringEncoding error:nil];
	if ([old isEqualToString:[id stringByAppendingString:@"partial\n"]])
		return copyfile(CURRENT, NEW, NULL, COPYFILE_CLONE | COPYFILE_RECURSIVE) == 0;
	return mkdir(NEW, 0700) == 0;
}

int main(int argc, char **argv)
{
	@autoreleasepool {
		slog = os_log_create("net.summyt.anathema", "iconshaders");
		if (geteuid() != 0)
			return 1;
		umask(022);
		setpriority(PRIO_DARWIN_PROCESS, 0, PRIO_DARWIN_BG);
		NSString *id = identity();
		if (!id)
			return 0; // no Metal layer
		NSString *made = [NSString stringWithContentsOfFile:@CURRENT "/made-for" encoding:NSUTF8StringEncoding error:nil];
		if ([made isEqualToString:[id stringByAppendingString:@"complete\n"]])
			return 0;

		// what a login shows first comes first: a folder, documents, the Dock's programs, then the symbols of System Settings.
		// Small and large pictures take different shaders
		NSMutableArray<NSImage *(^)(void)> *icons = [NSMutableArray array];
		NSWorkspace *ws = NSWorkspace.sharedWorkspace;
		void (^file)(NSString *) = ^(NSString *p) {
			if ([NSFileManager.defaultManager fileExistsAtPath:p])
				[icons addObject:^{ return [ws iconForFile:p]; }];
		};
		void (^type)(NSString *) = ^(NSString *t) {
			UTType *u = [UTType typeWithIdentifier:t];
			if (u)
				[icons addObject:^{ return [ws iconForContentType:u]; }];
		};
		file(@"/System/Applications/Mail.app");
		type(@"public.folder");
		type(@"public.plain-text");
		type(@"public.zip-archive");
		type(@"com.apple.disk-image-udif");
		type(@"com.adobe.pdf");
		for (NSString *a in @[@"Apps", @"Maps", @"Photos", @"Calendar", @"Contacts", @"Reminders", @"Notes", @"Music", @"System Settings", @"Calculator", @"Weather"])
			file([NSString stringWithFormat:@"/System/Applications/%@.app", a]);
		file(@"/System/Library/CoreServices/Finder.app");
		file(@"/Applications/Safari.app");
		for (NSString *t in @[@"network", @"bluetooth", @"general", @"internal-storage", @"notifications"])
			type([@"com.apple.graphic-icon." stringByAppendingString:t]);

		BOOL complete = NO;
		int rounds = 0;
		while (!complete && rounds++ < 3) {
			if (argc == 1 && (rounds > 1 || somebodyLoggedIn()))
				sleep(300); // a login needs the processor itself (with an argument, for tests: at once, and it says what it does)
			BOOL atLogin = somebodyLoggedIn();
			endAgent(); // the next one finds "new" and fills it
			if (!begin(id))
				return 1;
			BOOL stopped = NO;
			NSDate *t = [NSDate date];
			int drawn = 0;
			for (NSNumber *px in @[@32, @64, @128, @16, @256, @512, @1024]) {
				for (NSImage *(^icon)(void) in icons) {
					@autoreleasepool {
						draw(icon(), px.intValue);
					}
					if (!drawn++ && !codeBytes()) { // the agent has a GPU, or Metal is turned off for it
						endAgent();
						[NSFileManager.defaultManager removeItemAtPath:@NEW error:nil];
						os_log(slog, "the icon agent does not draw on the processor; nothing to do");
						return 0;
					}
					eachRootAgent(^(pid_t p) { setpriority(PRIO_DARWIN_PROCESS, (id_t)p, PRIO_DARWIN_BG); });
					if (argc > 1)
						printf("%d px, icon %d: %.1f s, %lld bytes\n", px.intValue, drawn, -t.timeIntervalSinceNow, codeBytes());
					if ((stopped = !atLogin && somebodyLoggedIn()))
						break;
				}
				if (stopped)
					break;
			}
			usleep(500000); // the last code is written by a thread of its own
			endAgent();
			complete = !stopped;
			BOOL ok = handOut(id, complete);
			os_log(slog, "%d icons in %.0f s, %{public}s%{public}s", drawn, -t.timeIntervalSinceNow, stopped ? "stopped by a login" : "complete",
			       ok ? "" : ", but the files could not be handed out");
			if (!ok)
				return 1;
		}
	}
	return 0;
}
