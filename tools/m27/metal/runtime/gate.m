// SPDX-License-Identifier: MIT
// gate.m: AnathemaMetal.bundle's only code. Metal loads this bundle into every process that asks for a device once
// the kernel names it on our accelerator: by default where the GPU has a working 3D side, or with boot-arg anametal=1
// or 2 (AnathemaAccel/metal_policy.h; anametal=0: never). Who gets the device:
//   no anametal (the default, owner decision 2026-12-21): every process, as with anametal=2, but only when the Vulkan
//     device the layer would draw on is hardware (Venus on a host GPU, NVK, ANV, hasvk; vulkanHardware below). On a CPU
//     device (the host's lavapipe through Venus) every process is turned away, WindowServer too, which then
//     composites in software as before. Only the programs of kOnProcessor, which don't work without Metal, get the
//     processor's device then: also on a PC whose card has no Metal of ours, where the layer is only named for programs.
//   anametal=1 (normal builds, the "UI gate"): only processes that opt in: ANATHEMA_METAL=1 in their environment, or
//     their name in /Library/Preferences/net.summyt.anathema.metal.plist (array "Processes"); the desktop's own
//     processes (kNever) never get it, whatever they say.
//   anametal=2 (the lite profile only, owner decision 2026-12-16): every process, WindowServer and UI apps included,
//     except those named in the same plist's array "Never" or started with ANATHEMA_METAL=0 (to bisect crashes
//     without a new stick).
//   the video decoder's service (kPicturesInMemory), in every mode: never, unless named in the plist's "Processes".
//   WindowServer, in every mode: only when the GPU display path is on (gpuDisplayPath below), since 2026-12-16 (owner
//     decision). With a device but a software-composited display it draws window contents beside their frames, with
//     solid black boxes for shadows; without one it is fully in software and draws them right. Apps are not affected.
// Processes that get it load the real implementation (Contents/Frameworks/libanametal.dylib: the translator, LLVM's
// bitcode reader, the Vulkan runtime); everyone else stays as light as before.
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <dlfcn.h>
#include <execinfo.h>
#include <os/log.h>
#include <string.h>
#include <IOKit/IOKitLib.h>
#include <objc/message.h>
#include <objc/runtime.h>
#include <sys/sysctl.h>
#include <stdlib.h>
#include "drivers.h"
#include "films.h"
#include "fits.h"
#include "onprocessor.h"
#include "../../kext/AnathemaAccel/metal_switch.h"
#include "agpu.h"

@interface _MTLDevice : NSObject <MTLDevice>
@end

@interface NSObject (AnaDevice)
+ (NSString *)anaWhyNoDevice; // libanametal's class (device.mm)
+ (void)anaProcessorOnly;     // the same: before the first device, no card's driver is opened
@end

@interface AnathemaMetalDevice : _MTLDevice
@end

static os_log_t gateLog(void)
{
	static os_log_t l;
	if (!l) l = os_log_create("net.summyt.anathema", "metal");
	return l;
}

// the desktop's own Metal users: no device for them before T2, whatever the opt-in says
static const char *const kNever[] = {"loginwindow", "SecurityAgent", "Dock", "SystemUIServer",
	"ControlCenter", "NotificationCenter", "Finder", "WallpaperAgent", "coreautha", "universalaccessd",
	"UserNotificationCenter", "CoreServicesUIAgent", "Spotlight", "TextInputMenuAgent", "screencaptureui",
	"AXVisualSupportAgent", "talagentd", "chronod", "WindowManager", NULL};

// Does a graphics card's accelerator name the layer? If not, it is only named for programs (kext/AnathemaAccel/MetalApps.cpp), and
// there is no card worth asking its Vulkan driver.
static BOOL cardHasMetal(void)
{
	BOOL has = NO;
	io_iterator_t it = 0;
	if (IOServiceGetMatchingServices(kIOMainPortDefault, IOServiceMatching("AnathemaGA"), &it) != KERN_SUCCESS)
		return NO;
	for (io_service_t s; (s = IOIteratorNext(it)); IOObjectRelease(s)) {
		CFTypeRef name = IORegistryEntryCreateCFProperty(s, CFSTR("MetalPluginName"), NULL, 0);
		CFTypeRef apps = IORegistryEntryCreateCFProperty(s, CFSTR(kAnaMetalAppsKey), NULL, 0);
		has |= name && !apps;
		if (name) CFRelease(name);
		if (apps) CFRelease(apps);
	}
	IOObjectRelease(it);
	return has;
}

// the value of the boot-arg anametal: -1 when absent (the default mode)
static int bootMode(void)
{
	static int mode = -2;
	if (mode >= -1)
		return mode;
	char args[1024] = {0};
	size_t n = sizeof args - 1;
	mode = -1;
	if (sysctlbyname("kern.bootargs", args, &n, NULL, 0) == 0)
		for (char *t = strtok(args, " "); t; t = strtok(NULL, " "))
			if (!strncmp(t, "anametal=", 9))
				mode = atoi(t + 9);
	return mode;
}

// Is the GPU display path really on? WindowServer composites the display with Metal only when both hold:
//   - display pipes: AnathemaGA leaves IOAccelDisplayPipeCapabilities in the registry only where it makes pipes
//     (virtio-gpu with Metal on, anaiop not 0), so this is what the kernel decided, not what a boot-arg asked for;
//   - IOPresentment: CoreDisplay's preferences useIOP and useIOP_onIG are on unless set to NO (gpu-cleanroom spec 02, 05;
//     fix39 sets both to NO). The file is read directly, like ours: cfprefsd may not answer this early.
// Not seen here: a shared cache with fix40's patch, which turns IOPresentment off in code; such images carry fix39 too.
static BOOL displayPathNow(const char **why)
{
	// every card: with two unequal ones, one may have pipes and the other none, and WindowServer draws through those there are
	BOOL pipes = NO, any = NO;
	io_iterator_t it = 0;
	if (IOServiceGetMatchingServices(kIOMainPortDefault, IOServiceMatching("AnathemaGA"), &it) != KERN_SUCCESS)
		it = 0;
	for (io_service_t ga; it && (ga = IOIteratorNext(it)); IOObjectRelease(ga)) {
		any = YES;
		CFTypeRef c = IORegistryEntryCreateCFProperty(ga, CFSTR("IOAccelDisplayPipeCapabilities"), NULL, 0);
		if (c) {
			id sup = CFGetTypeID(c) == CFDictionaryGetTypeID() ? ((__bridge NSDictionary *)c)[@"DisplayPipeSupported"] : nil;
			pipes |= [sup respondsToSelector:@selector(boolValue)] && [sup boolValue];
			CFRelease(c);
		}
	}
	if (it)
		IOObjectRelease(it);
	if (!pipes) {
		*why = any ? "GPU display path off: AnathemaGA has no display pipes" : "GPU display path off: no AnathemaGA";
		return NO;
	}
	NSDictionary *cd = [NSDictionary dictionaryWithContentsOfFile:@"/Library/Preferences/com.apple.CoreDisplay.plist"];
	for (NSString *k in @[@"useIOP", @"useIOP_onIG"]) {
		id v = cd[k];
		if (v && [v respondsToSelector:@selector(boolValue)] && ![v boolValue]) {
			*why = [k isEqualToString:@"useIOP"] ? "GPU display path off: useIOP=NO in com.apple.CoreDisplay"
			                                     : "GPU display path off: useIOP_onIG=NO in com.apple.CoreDisplay";
			return NO;
		}
	}
	*why = "GPU display path on: display pipes present, IOPresentment not turned off";
	return YES;
}
// as it was when this process first asked: what it holds doesn't change any more
static BOOL gpuDisplayPath(const char **why)
{
	static BOOL on;
	static const char *reason;
	static dispatch_once_t once;
	dispatch_once(&once, ^{ on = displayPathNow(&reason); });
	*why = reason;
	return on;
}

// anametalfault=1, a test: the card's small job below counts as not done
static BOOL faultAsked(void)
{
	char args[1024] = {0};
	size_t n = sizeof args - 1;
	return sysctlbyname("kern.bootargs", args, &n, NULL, 0) == 0 && strstr(args, "anametalfault=1") != NULL;
}

// Does the device do a small job at all: fill a buffer, within three seconds, with the right result? Asked by WindowServer
// only, before it draws its first picture with it: a card that is listed and does nothing would leave the screen black.
static BOOL gpuAnswers(PFN_vkGetInstanceProcAddr gipa, VkInstance inst, VkPhysicalDevice pd)
{
	if (faultAsked()) return NO;
#define F(n) PFN_##n n = (PFN_##n)gipa(inst, #n); if (!n) return NO
	F(vkGetPhysicalDeviceQueueFamilyProperties); F(vkGetPhysicalDeviceMemoryProperties); F(vkCreateDevice); F(vkGetDeviceQueue);
	F(vkCreateBuffer); F(vkGetBufferMemoryRequirements); F(vkAllocateMemory); F(vkBindBufferMemory); F(vkMapMemory);
	F(vkCreateCommandPool); F(vkAllocateCommandBuffers); F(vkBeginCommandBuffer); F(vkCmdFillBuffer); F(vkCmdPipelineBarrier);
	F(vkEndCommandBuffer); F(vkCreateFence); F(vkQueueSubmit); F(vkWaitForFences); F(vkDestroyFence); F(vkDestroyCommandPool);
	F(vkDestroyBuffer); F(vkFreeMemory); F(vkDestroyDevice);
#undef F
	uint32_t nf = 16, fam = UINT32_MAX, type = UINT32_MAX;
	VkQueueFamilyProperties fp[16];
	vkGetPhysicalDeviceQueueFamilyProperties(pd, &nf, fp);
	for (uint32_t i = 0; i < nf && fam == UINT32_MAX; i++)
		if (fp[i].queueFlags & VK_QUEUE_GRAPHICS_BIT) fam = i;
	if (fam == UINT32_MAX) return NO;
	const float prio = 1;
	VkDeviceQueueCreateInfo qi = {VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, .queueFamilyIndex = fam, .queueCount = 1, .pQueuePriorities = &prio};
	VkDeviceCreateInfo di = {VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, .queueCreateInfoCount = 1, .pQueueCreateInfos = &qi};
	VkDevice d;
	if (vkCreateDevice(pd, &di, NULL, &d) != VK_SUCCESS) return NO;
	VkQueue q;
	vkGetDeviceQueue(d, fam, 0, &q);
	const VkDeviceSize size = 65536;
	VkBufferCreateInfo bi = {VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .size = size, .usage = VK_BUFFER_USAGE_TRANSFER_DST_BIT};
	VkBuffer b = VK_NULL_HANDLE;
	VkDeviceMemory m = VK_NULL_HANDLE;
	VkCommandPool pool = VK_NULL_HANDLE;
	VkFence fence = VK_NULL_HANDLE;
	VkCommandBuffer cb;
	uint32_t *map = NULL;
	BOOL ok = NO, stuck = NO;
	do {
		if (vkCreateBuffer(d, &bi, NULL, &b) != VK_SUCCESS) break;
		VkMemoryRequirements req;
		vkGetBufferMemoryRequirements(d, b, &req);
		VkPhysicalDeviceMemoryProperties mp;
		vkGetPhysicalDeviceMemoryProperties(pd, &mp);
		const VkMemoryPropertyFlags want = VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
		for (uint32_t i = 0; i < mp.memoryTypeCount && type == UINT32_MAX; i++)
			if ((req.memoryTypeBits >> i & 1) && (mp.memoryTypes[i].propertyFlags & want) == want) type = i;
		if (type == UINT32_MAX) break;
		VkMemoryAllocateInfo ai = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, .allocationSize = req.size, .memoryTypeIndex = type};
		if (vkAllocateMemory(d, &ai, NULL, &m) != VK_SUCCESS || vkBindBufferMemory(d, b, m, 0) != VK_SUCCESS ||
		    vkMapMemory(d, m, 0, VK_WHOLE_SIZE, 0, (void **)&map) != VK_SUCCESS) break;
		memset(map, 0, size);
		VkCommandPoolCreateInfo pi = {VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO, .queueFamilyIndex = fam};
		if (vkCreateCommandPool(d, &pi, NULL, &pool) != VK_SUCCESS) break;
		VkCommandBufferAllocateInfo ci = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, .commandPool = pool, .commandBufferCount = 1};
		VkCommandBufferBeginInfo gi = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};
		if (vkAllocateCommandBuffers(d, &ci, &cb) != VK_SUCCESS || vkBeginCommandBuffer(cb, &gi) != VK_SUCCESS) break;
		vkCmdFillBuffer(cb, b, 0, size, 0x5aa5c33c);
		VkMemoryBarrier mb = {VK_STRUCTURE_TYPE_MEMORY_BARRIER, .srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT, .dstAccessMask = VK_ACCESS_HOST_READ_BIT};
		vkCmdPipelineBarrier(cb, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_HOST_BIT, 0, 1, &mb, 0, NULL, 0, NULL);
		VkFenceCreateInfo fi = {VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
		if (vkEndCommandBuffer(cb) != VK_SUCCESS || vkCreateFence(d, &fi, NULL, &fence) != VK_SUCCESS) break;
		VkSubmitInfo si = {VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = 1, .pCommandBuffers = &cb};
		if (vkQueueSubmit(q, 1, &si, fence) != VK_SUCCESS) break;
		const VkResult w = vkWaitForFences(d, 1, &fence, VK_TRUE, 3000000000ull);
		stuck = w == VK_TIMEOUT;
		ok = w == VK_SUCCESS;
		for (uint32_t i = 0; ok && i < size / 4; i++) ok = map[i] == 0x5aa5c33c;
	} while (0);
	if (stuck) return NO; // what still runs must not lose its memory; this WindowServer ends anyway
	if (fence) vkDestroyFence(d, fence, NULL);
	if (pool) vkDestroyCommandPool(d, pool, NULL);
	if (b) vkDestroyBuffer(d, b, NULL);
	if (m) vkFreeMemory(d, m, NULL);
	vkDestroyDevice(d, NULL);
	return ok;
}
static BOOL noAnswer; // the device is there and failed gpuAnswers

// The Vulkan device the layer would draw on, picked as runtime/vk.mm picks it (ANATHEMA_METAL_VK or the plist's
// VulkanDevice by name, else a Vulkan 1.3 GPU before a CPU device; guest-side lavapipe is not asked, so only what
// Venus forwards counts). Once per process, and only where the default mode would hand out the device.
// Returns YES for a hardware device; why says what was found.
static BOOL vulkanHardware(const char **why)
{
	static BOOL hw;
	static char reason[sizeof anaRefused + 100];
	static dispatch_once_t once;
	dispatch_once(&once, ^{
		anaCloseEnvironment();
		const char *want = getenv("ANATHEMA_METAL_VK");
		NSString *plistWant = nil;
		if (!want) {
			NSDictionary *d = [NSDictionary dictionaryWithContentsOfFile:@"/Library/Preferences/net.summyt.anathema.metal.plist"];
			plistWant = [d[@"VulkanDevice"] isKindOfClass:[NSString class]] ? d[@"VulkanDevice"] : nil;
			want = plistWant.UTF8String;
		}
		int bestScore = -1;
		VkPhysicalDeviceProperties best = {0};
		VkPhysicalDevice bestPd = VK_NULL_HANDLE; // with the instance it belongs to, which stays until it is known whether it is asked
		VkInstance bestInst = VK_NULL_HANDLE;
		PFN_vkGetInstanceProcAddr bestGipa = NULL;
		PFN_vkDestroyInstance bestDestroy = NULL;
		uint32_t newest = 0, np = 0;
		static char paths[ANA_MAX_DRIVERS][PATH_MAX];
		int drivers = anaDrivers(paths, false);
		if (anaRefused[0])
			os_log_error(gateLog(), "Vulkan driver left out: %{public}s", anaRefused);
		for (int k = 0; k < drivers; k++) {
			if (!anaDriverFits(paths[k]))
				continue;
			PFN_vkGetInstanceProcAddr gipa = anaOpenDriver(paths[k], NULL, NULL);
			PFN_vkCreateInstance create = gipa ? (PFN_vkCreateInstance)gipa(NULL, "vkCreateInstance") : NULL;
			VkApplicationInfo app = {VK_STRUCTURE_TYPE_APPLICATION_INFO};
			app.pApplicationName = "Anathema Metal gate";
			app.apiVersion = VK_API_VERSION_1_3;
			VkInstanceCreateInfo ici = {VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO};
			ici.pApplicationInfo = &app;
			VkInstance inst = VK_NULL_HANDLE;
			if (!create || create(&ici, NULL, &inst) != VK_SUCCESS)
				continue;
			PFN_vkEnumeratePhysicalDevices enumerate = (PFN_vkEnumeratePhysicalDevices)gipa(inst, "vkEnumeratePhysicalDevices");
			PFN_vkGetPhysicalDeviceProperties props = (PFN_vkGetPhysicalDeviceProperties)gipa(inst, "vkGetPhysicalDeviceProperties");
			PFN_vkDestroyInstance destroy = (PFN_vkDestroyInstance)gipa(inst, "vkDestroyInstance");
			uint32_t n = 16;
			VkPhysicalDevice pds[16];
			if (!enumerate || !props || enumerate(inst, &n, pds) < 0)
				n = 0;
			np += n;
			bool mine = false;
			for (uint32_t i = 0; i < n; i++) {
				VkPhysicalDeviceProperties p;
				props(pds[i], &p);
				if (p.apiVersion > newest) newest = p.apiVersion;
				if (p.apiVersion < VK_API_VERSION_1_3)
					continue;
				int score = p.deviceType == VK_PHYSICAL_DEVICE_TYPE_CPU ? 1 : 2;
				if (want && strstr(p.deviceName, want))
					score = 10;
				if (score > bestScore) {
					bestScore = score;
					best = p;
					bestPd = pds[i];
					mine = true;
				}
			}
			if (mine) {
				if (bestDestroy) bestDestroy(bestInst, NULL);
				bestInst = inst;
				bestGipa = gipa;
				bestDestroy = destroy;
			} else if (destroy) destroy(inst, NULL);
		}
		if (bestScore < 0 && !drivers && anaRefused[0]) {
			snprintf(reason, sizeof reason, "no Vulkan driver: %s", anaRefused);
			return;
		}
		if (bestScore < 0) {
			// (a GPU with only Vulkan 1.2, such as Haswell's hasvk, is hardware but the layer needs 1.3)
			snprintf(reason, sizeof reason, "no Vulkan 1.3 device (%d drivers, %u devices, newest Vulkan %u.%u)", drivers, np, VK_API_VERSION_MAJOR(newest),
			         VK_API_VERSION_MINOR(newest));
			return;
		}
		if (best.deviceType != VK_PHYSICAL_DEVICE_TYPE_CPU && !strcmp(getprogname(), "WindowServer") && !gpuAnswers(bestGipa, bestInst, bestPd)) {
			noAnswer = YES;
			snprintf(reason, sizeof reason, "Vulkan device %s did not do a small job", best.deviceName);
			return;
		}
		if (bestDestroy) bestDestroy(bestInst, NULL);
		hw = best.deviceType != VK_PHYSICAL_DEVICE_TYPE_CPU;
		snprintf(reason, sizeof reason, "%s Vulkan device %s", hw ? "hardware" : "CPU", best.deviceName);
	});
	*why = reason;
	return hw;
}

static uint32_t switchVersion(io_service_t ga) // 0: an AnathemaAccel from before the switch
{
	CFTypeRef c = IORegistryEntryCreateCFProperty(ga, CFSTR(kAnaMetalSwitchKey), NULL, 0);
	uint32_t v = c && CFGetTypeID(c) == CFNumberGetTypeID() ? [(__bridge NSNumber *)c unsignedIntValue] : 0;
	if (c) CFRelease(c);
	return v;
}
static bool switchOff(const char *why)
{
	bool off = false;
	io_iterator_t it = 0;
	if (IOServiceGetMatchingServices(kIOMainPortDefault, IOServiceMatching("AnathemaGA"), &it) != KERN_SUCCESS)
		return false;
	for (io_service_t s; (s = IOIteratorNext(it)); IOObjectRelease(s))
		off |= anaMetalSwitchFits(switchVersion(s)) &&
		        IORegistryEntrySetCFProperties(s, (__bridge CFTypeRef)@{@kAnaMetalOffWhyKey: @(why), @kAnaMetalOffKey: @YES}) == KERN_SUCCESS;
	IOObjectRelease(it);
	return off;
}

// The desktop on an NVIDIA card: NVClean puts the screen back and writes down for the next start that this one did not work out.
static void tellCard(void)
{
	io_service_t s = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching("NVCleanGPU"));
	if (!s) return;
	io_connect_t c = 0;
	const uint64_t why = noAnswer ? AGPU_METAL_NO_ANSWER : AGPU_METAL_NO_DEVICE, ask = AGPU_PARAM_ABI_VERSION;
	uint64_t abi = 0, now = 0;
	uint32_t n = 1;
	kern_return_t kr = IOServiceOpen(s, mach_task_self(), AGPU_CLIENT_TYPE, &c);
	IOObjectRelease(s);
	if (kr == KERN_SUCCESS) {
		kr = IOConnectCallScalarMethod(c, AGPU_GETPARAM, &ask, 1, &abi, &n);
		if (kr == KERN_SUCCESS && (abi >> 16 != AGPU_ABI_MAJOR || (abi & 0xffff) < 5)) // 1.5: AGPU_METAL_OFF
			kr = kIOReturnUnsupported;
		n = 1;
		if (kr == KERN_SUCCESS) kr = IOConnectCallScalarMethod(c, AGPU_METAL_OFF, &why, 1, &now, &n);
		IOServiceClose(c);
	}
	os_log(gateLog(), "the desktop leaves the card (interface %llu.%llu: 0x%x, now %llu)", abi >> 16, abi & 0xffff, kr, now);
}

// Where the layer can't draw (no driver may be used, none works, only the processor's) the kernel's default (Metal and display
// pipes on wherever the GPU has a 3D side) is wrong, and only this side can tell: a WindowServer without a Metal device never
// draws while the pipes are there. WindowServer, and no other program, has AnathemaGA turn both off for the rest of the boot
// (kext/AnathemaAccel/metal_switch.h), whatever the display's driver is, and other processes no longer load this bundle at all.
// CoreDisplay opens the display pipes before it asks for a Metal device, so the WindowServer that finds out already holds pipes
// and would stay black: it exits, and launchd starts one that finds no pipes and no plugin and composites in software exactly
// as with anametal=0. It cannot loop: it only comes here with the GPU display path on, and only exits once that reads as off.
static void drawInSoftware(const char *found)
{
	if (strcmp(getprogname(), "WindowServer") || (geteuid() != 0 && geteuid() != 88))
		return;
	const char *path;
	tellCard();
	bool off = switchOff(found);
	off = off && !displayPathNow(&path); // only what really is off lets the next one draw
	os_log_error(gateLog(), "%{public}s: %{public}s", found, off ? "the screen is drawn in software until the next start"
	                                                             : "and AnathemaGA could not be told to draw in software");
	if (off) {
		os_log(gateLog(), "WindowServer restarts without display pipes (it opened them before the Metal device)");
		_exit(75); // EX_TEMPFAIL; launchd keeps WindowServer alive
	}
}

// processor: it gets the processor's device and no other
static BOOL optedIn(const char **why, BOOL *processor)
{
	const char *me = getprogname();
	BOOL ws = !strcmp(me, "WindowServer");
	if (ws && !gpuDisplayPath(why))
		return NO;
	const char *e = getenv("ANATHEMA_METAL");
	NSDictionary *d = [NSDictionary dictionaryWithContentsOfFile:@"/Library/Preferences/net.summyt.anathema.metal.plist"];
	const int mode = bootMode();
	if (anaCopiesItself(me, (e && !strcmp(e, "1")) || ([d[@"Processes"] isKindOfClass:[NSArray class]] && [d[@"Processes"] containsObject:@(me)]))) {
		*why = "its pictures are in main memory: copied there, not by the card and back";
		return NO;
	}
	if (mode == 2 || mode == -1) { // lite, and the default: no UI gate
		NSArray *never = [d[@"Never"] isKindOfClass:[NSArray class]] ? d[@"Never"] : nil;
		if ([never containsObject:@(me)]) {
			*why = mode == 2 ? "anametal=2, listed under Never in net.summyt.anathema.metal.plist"
			                 : "listed under Never in net.summyt.anathema.metal.plist";
			return NO;
		}
		if (e && !strcmp(e, "0")) {
			*why = mode == 2 ? "anametal=2, ANATHEMA_METAL=0" : "ANATHEMA_METAL=0";
			return NO;
		}
		if (mode == -1) {
			static char line[sizeof anaRefused + 200];
			const char *vk = "no graphics card has Metal here";
			BOOL hw = cardHasMetal() && vulkanHardware(&vk);
			// the desktop never, whatever the plist says: only programs, and only those that need it
			NSArray *more = [d[@"Processes"] isKindOfClass:[NSArray class]] ? d[@"Processes"] : nil;
			int cpus = 0;
			size_t size = sizeof cpus;
			if (sysctlbyname("hw.logicalcpu", &cpus, &size, NULL, 0)) cpus = 0;
			*processor = anaProcessorDevice(hw, ws || anaListed(kNever, me), me, [more containsObject:@(me)], cpus);
			snprintf(line, sizeof line, "default mode, %s%s (%d processors)", vk, hw ? "" : *processor ? ": drawn by the processor" : ": turned away", cpus);
			*why = line;
			return hw || *processor;
		}
		if (!ws) *why = "anametal=2 (no UI gate)"; // WindowServer: gpuDisplayPath's reason
		return YES;
	}
	if (ws)
		return YES; // the display is composited on the GPU: it needs the device whatever the UI gate says
	if (anaListed(kNever, me)) {
		*why = "desktop process";
		return NO;
	}
	if (e && !strcmp(e, "1")) {
		*why = "ANATHEMA_METAL=1";
		return YES;
	}
	NSArray *procs = [d[@"Processes"] isKindOfClass:[NSArray class]] ? d[@"Processes"] : nil;
	if ([procs containsObject:@(me)]) {
		*why = "listed in net.summyt.anathema.metal.plist";
		return YES;
	}
	*why = "not opted in";
	return NO;
}

// Weather's panels without the capture of what is behind them (kPlainPanels says why): switched off, with a tint instead that keeps
// the white text readable under a white sky too. Their filters go as well, they would blur the tint's edges.
// CABackdropLayer isn't in the SDK's headers, and the gate doesn't link QuartzCore: everybody with a Metal device loads it.
static void (*oldSetGroup)(id, SEL, NSString *), (*oldSetEnabled)(id, SEL, BOOL), (*oldSetFilters)(id, SEL, NSArray *),
	(*oldSetColor)(id, SEL, CFTypeRef);
static CFTypeRef (*rgbColor)(double, double, double, double), (*withAlpha)(CFTypeRef, double);
static void (*dropColor)(CFTypeRef);
static const char *typeOf(id filter) // a CAFilter, or its name
{
	NSString *s = [filter isKindOfClass:[NSString class]] ? filter : [filter valueForKey:@"type"];
	return s.UTF8String ?: "";
}
static char kOwnKey; // set on a panel that had a blur: SwiftUI sets the colour again later, without the filter
static enum AnaPlain plainKind(id layer)
{
	NSString *group = [layer valueForKey:@"groupName"];
	return anaPlainKind(group.UTF8String, objc_getAssociatedObject(layer, &kOwnKey) != nil);
}
static void newSetColor(id layer, SEL sel, CFTypeRef color)
{
	if (!color || plainKind(layer) != kPlainOwn) {
		oldSetColor(layer, sel, color);
		return;
	}
	CFTypeRef c = withAlpha(color, 1);
	oldSetColor(layer, sel, c);
	dropColor(c);
}
static void makePlain(id layer)
{
	enum AnaPlain kind = plainKind(layer);
	if (kind == kSeeThrough) return;
	static CFTypeRef card, edge;
	static dispatch_once_t once;
	dispatch_once(&once, ^{
		card = rgbColor(0, 0, 0, 0.25);
		edge = rgbColor(0.3, 0.3, 0.3, 0.9);
		os_log(gateLog(), "%{public}s: its panels are plain, WindowServer draws in software", getprogname());
	});
	oldSetEnabled(layer, @selector(setEnabled:), NO);
	oldSetFilters(layer, @selector(setFilters:), nil);
	SEL set = @selector(setBackgroundColor:);
	if (kind == kPlainOwn)
		newSetColor(layer, set, ((CFTypeRef (*)(id, SEL))objc_msgSend)(layer, @selector(backgroundColor)));
	else if (kind == kPlainCard || ![[layer valueForKey:@"captureOnly"] boolValue]) // an edge is two layers, one only captures
		oldSetColor(layer, set, kind == kPlainCard ? card : edge);
}
static void newSetEnabled(id layer, SEL sel, BOOL on) { oldSetEnabled(layer, sel, on && plainKind(layer) == kSeeThrough); }
static void newSetFilters(id layer, SEL sel, NSArray *filters)
{
	for (id f in filters)
		if (!strcmp(typeOf(f), "gaussianBlur")) objc_setAssociatedObject(layer, &kOwnKey, @YES, OBJC_ASSOCIATION_RETAIN);
	oldSetFilters(layer, sel, filters);
	makePlain(layer);
}
static void newSetGroup(id layer, SEL sel, NSString *name)
{
	oldSetGroup(layer, sel, name);
	makePlain(layer);
}

// White boxes instead of small texts (anaLightBox says why). SwiftUI sets both properties, in either order, at every change.
static void (*oldLayerFilters)(id, SEL, NSArray *), (*oldLayerCompositing)(id, SEL, id);
static NSArray *withoutBox(id compositing, NSArray *filters)
{
	if (!compositing || !filters.count) return filters;
	const char *how = typeOf(compositing);
	return [filters filteredArrayUsingPredicate:[NSPredicate predicateWithBlock:^BOOL(id f, NSDictionary *b) {
		return !anaLightBox(how, typeOf(f));
	}]];
}
static void newLayerFilters(id layer, SEL sel, NSArray *filters)
{
	oldLayerFilters(layer, sel, withoutBox([layer valueForKey:@"compositingFilter"], filters));
}
static void newLayerCompositing(id layer, SEL sel, id compositing)
{
	oldLayerCompositing(layer, sel, compositing);
	NSArray *had = compositing ? [layer valueForKey:@"filters"] : nil, *now = withoutBox(compositing, had);
	if (now.count != had.count) oldLayerFilters(layer, @selector(setFilters:), now);
}

static void *swap(Class c, SEL sel, void *imp) // on the class itself, also where it only inherits the method
{
	Method m = class_getInstanceMethod(c, sel);
	void *old = (void *)method_getImplementation(m);
	class_replaceMethod(c, sel, (IMP)imp, method_getTypeEncoding(m));
	return old;
}
static void plainPanels(void)
{
	Class c = NSClassFromString(@"CABackdropLayer"), l = NSClassFromString(@"CALayer");
	rgbColor = dlsym(RTLD_DEFAULT, "CGColorCreateGenericRGB");
	withAlpha = dlsym(RTLD_DEFAULT, "CGColorCreateCopyWithAlpha");
	dropColor = dlsym(RTLD_DEFAULT, "CGColorRelease");
	for (NSString *s in @[@"setGroupName:", @"setEnabled:", @"setFilters:", @"setBackgroundColor:"])
		if (![c instancesRespondToSelector:NSSelectorFromString(s)]) c = nil;
	if (!c || !rgbColor || !withAlpha || !dropColor) {
		os_log_error(gateLog(), "no CABackdropLayer with a group and a switch: the panels stay as they are");
		return;
	}
	oldSetGroup = swap(c, @selector(setGroupName:), newSetGroup);
	oldSetEnabled = swap(c, @selector(setEnabled:), newSetEnabled);
	oldSetFilters = swap(c, @selector(setFilters:), newSetFilters);
	oldSetColor = swap(c, @selector(setBackgroundColor:), newSetColor);
	oldLayerFilters = swap(l, @selector(setFilters:), newLayerFilters);
	oldLayerCompositing = swap(l, @selector(setCompositingFilter:), newLayerCompositing);
}

@implementation AnathemaMetalDevice

// Metal makes the device with [[cls alloc] initWithAcceleratorPort:]. The decision is taken here, in +alloc: a
// process that did not opt in gets nil (Metal then has no device, as without the plugin), one that did gets an
// instance of the implementation's class, whose initializer Metal then calls. (Returning another object from -init
// would deallocate this one, and _MTLDevice's -dealloc expects its -init to have run.)
+ (id)allocWithZone:(NSZone *)zone
{
	// every instantiation is logged with its callers: CoreDisplay may ask for a device of its own
	{
		void *bt[10];
		int n = backtrace(bt, 10);
		char callers[400] = "";
		for (int i = 1; i < n && strlen(callers) < 300; i++) {
			Dl_info di;
			if (!dladdr(bt[i], &di) || !di.dli_fname) continue;
			const char *img = strrchr(di.dli_fname, '/');
			snprintf(callers + strlen(callers), sizeof callers - strlen(callers), "%s!%s < ", img ? img + 1 : di.dli_fname,
			         di.dli_sname ? di.dli_sname : "?");
		}
		os_log(gateLog(), "allocWithZone in %{public}s from %{public}s", getprogname(), callers);
	}
	const char *why = "", *path;
	const BOOL ws = !strcmp(getprogname(), "WindowServer");
	BOOL processor = NO;
	if (!ws) { // a program that gets the processor's device needs it as well: what counts is what WindowServer can draw
		const char *unused;
		anaFilms(cardHasMetal(), displayPathNow(&unused));
	}
	if (!optedIn(&why, &processor)) {
		os_log(gateLog(), "no Metal device for %{public}s: %{public}s", getprogname(), why);
		if (ws && gpuDisplayPath(&path)) drawInSoftware(why); // turned away for whatever reason, but the pipes are there
		return nil;
	}
	static dispatch_once_t closed; // the layer reads variables while it is loaded, before it makes its device
	dispatch_once(&closed, ^{ anaCloseEnvironment(); });
	NSBundle *me = [NSBundle bundleForClass:[AnathemaMetalDevice class]];
	NSString *lib = [me.bundlePath stringByAppendingPathComponent:@"Contents/Frameworks/libanametal.dylib"];
	void *h = dlopen(lib.fileSystemRepresentation, RTLD_NOW | RTLD_LOCAL);
	Class impl = h ? NSClassFromString(@"AnaDevice") : nil;
	char broken[sizeof anaRefused + 100] = "";
	if (!impl)
		snprintf(broken, sizeof broken, "the Metal layer can't be loaded: %s", h ? "libanametal.dylib has no AnaDevice" : dlerror());
	else if (ws) // with pipes and no device it would stay black, in every mode: ask before Metal does
		snprintf(broken, sizeof broken, "%s", [impl anaWhyNoDevice].UTF8String ?: "");
	if (broken[0]) {
		os_log_error(gateLog(), "%{public}s", broken);
		if (ws) drawInSoftware(broken);
		return nil;
	}
	if (processor) [impl anaProcessorOnly];
	if (anaPlainPanels(processor, getprogname())) {
		static dispatch_once_t once; // a program may make its device more than once
		dispatch_once(&once, ^{ plainPanels(); });
	}
	os_log(gateLog(), "Metal device for %{public}s (%{public}s)", getprogname(), why);
	return [impl allocWithZone:zone];
}
@end
