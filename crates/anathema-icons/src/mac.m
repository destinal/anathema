// mac.m: what the icon job asks of macOS itself. Everything returns 0 for "no" or "failed".
// AppKit is loaded only when something is drawn: this code is part of the update helper, which needs none of it.
#import <AppKit/AppKit.h>
#include <dlfcn.h>
#import <IOKit/ps/IOPSKeys.h>
#import <IOKit/ps/IOPowerSources.h>
#import <SystemConfiguration/SystemConfiguration.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

/// Has the icon service make a picture of `name`, a path or (is_type) a type, at a size in points and a screen scale. The
/// service stores it, and puts it into the index of the account this runs as.
int icons_draw(const char *name, int is_type, int points, int scale) {
  @autoreleasepool {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
      dlopen("/System/Library/Frameworks/AppKit.framework/AppKit", RTLD_LAZY);
      dlopen("/System/Library/Frameworks/UniformTypeIdentifiers.framework/UniformTypeIdentifiers", RTLD_LAZY);
    });
    Class workspace = NSClassFromString(@"NSWorkspace"), graphics = NSClassFromString(@"NSGraphicsContext");
    NSString *s = [NSString stringWithUTF8String:name];
    NSImage *im = nil;
    if (is_type) {
      UTType *t = [NSClassFromString(@"UTType") typeWithIdentifier:s];
      im = t ? [[workspace sharedWorkspace] iconForContentType:t] : nil;
    } else {
      im = [[workspace sharedWorkspace] iconForFile:s];
    }
    size_t px = (size_t)(points * scale);
    CGColorSpaceRef cs = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef c = im && cs ? CGBitmapContextCreate(NULL, px, px, 8, 0, cs, (CGBitmapInfo)kCGImageAlphaPremultipliedLast) : NULL;
    CGColorSpaceRelease(cs);
    if (!c) return 0;
    CGContextScaleCTM(c, scale, scale);
    [graphics saveGraphicsState];
    [graphics setCurrentContext:[graphics graphicsContextWithCGContext:c flipped:NO]];
    [im drawInRect:NSMakeRect(0, 0, points, points) fromRect:NSZeroRect operation:NSCompositingOperationCopy fraction:1];
    [graphics restoreGraphicsState];
    CGContextRelease(c);
    return 1;
  }
}

static int give(NSString *s, char *out, size_t n) {
  return [s isKindOfClass:NSString.class] && [s getCString:out maxLength:n encoding:NSUTF8StringEncoding];
}

/// A bundle's identifier, and the extension point it plugs into ("" when it is no extension).
int icons_bundle(const char *path, char *id, char *point, size_t n) {
  @autoreleasepool {
    NSDictionary *d = [NSBundle bundleWithPath:[NSString stringWithUTF8String:path]].infoDictionary;
    NSDictionary *ex = d[@"EXAppExtensionAttributes"], *ns = d[@"NSExtension"];
    NSString *p = [ex isKindOfClass:NSDictionary.class] ? ex[@"EXExtensionPointIdentifier"] : [ns isKindOfClass:NSDictionary.class] ? ns[@"NSExtensionPointIdentifier"] : nil;
    if (!give(p ?: @"", point, n)) point[0] = 0;
    return give(d[@"CFBundleIdentifier"], id, n);
  }
}

/// The file reference URL of a path, by which Finder names it: `file:///.file/id=VOLUME.INODE/`.
int icons_reference(const char *path, char *out, size_t n) {
  @autoreleasepool {
    NSURL *u = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path] isDirectory:YES].fileReferenceURL;
    return u.isFileReferenceURL && give(u.absoluteString, out, n);
  }
}

/// Whether somebody is logged in at the screen (the login window counts as nobody).
int icons_logged_in(void) {
  uid_t uid = 0;
  CFStringRef who = SCDynamicStoreCopyConsoleUser(NULL, &uid, NULL);
  int yes = who && uid != 0 && !CFEqual(who, CFSTR("loginwindow"));
  if (who) CFRelease(who);
  return yes;
}

int icons_on_battery(void) {
  CFTypeRef info = IOPSCopyPowerSourcesInfo();
  CFStringRef from = info ? IOPSGetProvidingPowerSourceType(info) : NULL;
  int yes = from && CFEqual(from, CFSTR(kIOPMBatteryPowerKey));
  if (info) CFRelease(info);
  return yes;
}

/// The system's first language: the icon services throw away what was drawn in another one.
int icons_language(char *out, size_t n) {
  @autoreleasepool {
    NSArray *l = CFBridgingRelease(CFPreferencesCopyValue(CFSTR("AppleLanguages"), kCFPreferencesAnyApplication, kCFPreferencesAnyUser, kCFPreferencesCurrentHost));
    if (!l) l = CFBridgingRelease(CFPreferencesCopyValue(CFSTR("AppleLanguages"), kCFPreferencesAnyApplication, kCFPreferencesAnyUser, kCFPreferencesAnyHost));
    return [l isKindOfClass:NSArray.class] && l.count && give(l[0], out, n);
  }
}
