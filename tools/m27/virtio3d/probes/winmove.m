// winmove: three of its own windows (with shadows, one see-through) moving over the desktop, a repeatable load for
// WindowServer and the display pipe. No Apple events, so no permission is asked for. MIT.
//   winmove SECONDS    (as the console user: launchctl asuser UID sudo -u '#UID' winmove 130)
//   build: clang -target x86_64-apple-macos13 -isysroot SDK -fuse-ld=lld -fobjc-arc winmove.m -framework AppKit -o winmove
#import <AppKit/AppKit.h>

int main(int argc, char **argv)
{
	@autoreleasepool {
		double secs = argc > 1 ? atof(argv[1]) : 60;
		[NSApplication sharedApplication];
		[NSApp setActivationPolicy:NSApplicationActivationPolicyRegular];
		NSMutableArray<NSWindow *> *ws = [NSMutableArray array];
		NSArray *colours = @[NSColor.whiteColor, NSColor.systemTealColor, [NSColor.systemPinkColor colorWithAlphaComponent:0.5]];
		for (int i = 0; i < 3; i++) {
			NSWindow *w = [[NSWindow alloc] initWithContentRect:NSMakeRect(100 + 60 * i, 200 + 60 * i, 520, 340)
			                                          styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable
			                                            backing:NSBackingStoreBuffered defer:NO];
			w.title = [NSString stringWithFormat:@"winmove %d", i + 1];
			w.backgroundColor = colours[i];
			w.opaque = i != 2;
			w.releasedWhenClosed = NO;
			[w makeKeyAndOrderFront:nil];
			[ws addObject:w];
		}
		[NSApp activateIgnoringOtherApps:YES];
		NSDate *start = [NSDate date];
		__block int moves = 0;
		[NSTimer scheduledTimerWithTimeInterval:1.0 / 60 repeats:YES block:^(NSTimer *t) {
			double s = -start.timeIntervalSinceNow;
			if (s > secs) { printf("winmove: %d moves in %.1f s\n", moves, s); exit(0); }
			for (int i = 0; i < 3; i++)
				[ws[i] setFrameOrigin:NSMakePoint(680 + 620 * cos(s * (0.9 + 0.2 * i) + 2 * i), 380 + 280 * sin(s * (1.1 + 0.15 * i) + i))];
			moves++;
		}];
		[NSApp run];
	}
	return 0;
}
