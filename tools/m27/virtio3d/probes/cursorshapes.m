// cursorshapes: a window over the first display that sets a different system cursor every second (arrow, I-beam,
// crosshair, pointing hand, resize left/right, resize up/down, closed hand), so the hardware cursor's shapes and hot
// spots can be checked from the host. Prints each one's size and hot spot as AppKit has it. MIT.
//   cursorshapes [SECONDS [PERIOD]]   (default 10 s, a new cursor every PERIOD s, default 1; in the GUI session)
//   build: clang -target x86_64-apple-macos13 -isysroot SDK -fuse-ld=lld -fobjc-arc cursorshapes.m -framework AppKit \
//          -o cursorshapes
#import <AppKit/AppKit.h>

@interface ShapeView : NSView
@property NSCursor *cursor;
@end
@implementation ShapeView
- (void)resetCursorRects { [self addCursorRect:self.bounds cursor:self.cursor ?: NSCursor.arrowCursor]; }
- (void)drawRect:(NSRect)r { [NSColor.whiteColor setFill]; NSRectFill(r); }
@end

int main(int argc, char **argv)
{
	@autoreleasepool {
		double seconds = argc > 1 ? atof(argv[1]) : 10, period = argc > 2 ? atof(argv[2]) : 1;
		NSApplication *app = NSApplication.sharedApplication;
		app.activationPolicy = NSApplicationActivationPolicyRegular;
		NSRect frame = NSScreen.screens[0].frame;
		NSWindow *w = [[NSWindow alloc] initWithContentRect:frame styleMask:NSWindowStyleMaskBorderless
		                                            backing:NSBackingStoreBuffered defer:NO];
		ShapeView *v = [[ShapeView alloc] initWithFrame:frame];
		w.contentView = v;
		w.level = NSMainMenuWindowLevel + 1;
		[w makeKeyAndOrderFront:nil];
		[app activateIgnoringOtherApps:YES];
		NSArray *names = @[@"arrow", @"IBeam", @"crosshair", @"pointingHand", @"resizeLeftRight", @"resizeUpDown",
		                   @"closedHand"];
		NSArray *cursors = @[NSCursor.arrowCursor, NSCursor.IBeamCursor, NSCursor.crosshairCursor,
		                     NSCursor.pointingHandCursor, NSCursor.resizeLeftRightCursor, NSCursor.resizeUpDownCursor,
		                     NSCursor.closedHandCursor];
		__block NSUInteger i = 0;
		CGFloat scale = w.backingScaleFactor;
		[NSTimer scheduledTimerWithTimeInterval:period repeats:YES block:^(NSTimer *t) {
			NSCursor *c = cursors[i % cursors.count];
			v.cursor = c;
			[w invalidateCursorRectsForView:v];
			[c set];
			printf("cursorshapes: %s: image %.0fx%.0f points (x%.0f), hot spot %.1f,%.1f\n", [names[i % names.count] UTF8String],
			       c.image.size.width, c.image.size.height, scale, c.hotSpot.x, c.hotSpot.y);
			fflush(stdout);
			i++;
		}];
		[NSTimer scheduledTimerWithTimeInterval:seconds repeats:NO block:^(NSTimer *t) { [app terminate:nil]; }];
		[app run];
	}
	return 0;
}
