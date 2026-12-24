// SPDX-License-Identifier: MIT
// softicons: does RenderBox get a Metal device on the processor from libanasofticons.dylib? (runtime/softicons.m)
//   softicons [LIBRARY]     exit 0 with a device, 1 without. Without the library, and no GPU: "no device".
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <dlfcn.h>

@interface RBDevice : NSObject
+ (RBDevice *)sharedDefaultDevice;
@property(readonly) id<MTLDevice> device;
@end

int main(int argc, char **argv)
{
	@autoreleasepool {
		if (argc > 1 && !dlopen(argv[1], RTLD_NOW)) {
			printf("FAIL %s\n", dlerror());
			return 2;
		}
		if (!dlopen("/System/Library/PrivateFrameworks/RenderBox.framework/RenderBox", RTLD_NOW)) {
			printf("FAIL %s\n", dlerror());
			return 2;
		}
		NSDate *t = [NSDate date];
		id<MTLDevice> d = [[NSClassFromString(@"RBDevice") sharedDefaultDevice] device];
		printf("%s RenderBox: %s (%.0f ms)\n", d ? "ok  " : "FAIL", d ? d.name.UTF8String : "no device", -t.timeIntervalSinceNow * 1000);
		return d ? 0 : 1;
	}
}
