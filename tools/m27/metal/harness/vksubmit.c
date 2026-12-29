// vksubmit.c: what a Vulkan driver may not lose between submits: pictures copied into the program's memory, and what the
// program writes right before it hands a submit over. Written for the vmsvga driver, which brings pictures back beside its
// queue (ANASVGA_LATE) and compares the program's memory once for all submits that wait (ANASVGA_SEEN) and leaves out pictures
// nobody can see any more (ANASVGA_OVERTAKEN); works with any.
// usage: vksubmit DRIVER.dylib [ROUNDS]     clang -O2 -I MESA/include vksubmit.c -o vksubmit
// Red on purpose with ANASVGA_LATE=2 or 3 and with ANASVGA_SEEN=2 or 3, and with ANASVGA_OVERTAKEN=2.
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan.h>

#define FUNCTIONS(X) \
	X(vkEnumeratePhysicalDevices) X(vkCreateDevice) X(vkGetDeviceQueue) X(vkCreateImage) X(vkGetImageMemoryRequirements) X(vkAllocateMemory) \
	X(vkBindImageMemory) X(vkCreateBuffer) X(vkGetBufferMemoryRequirements) X(vkBindBufferMemory) X(vkCreateCommandPool) X(vkAllocateCommandBuffers) \
	X(vkBeginCommandBuffer) X(vkEndCommandBuffer) X(vkCmdClearColorImage) X(vkCmdCopyImageToBuffer) X(vkCmdCopyBufferToImage) X(vkCmdCopyBuffer) \
	X(vkCmdSetEvent) X(vkCmdWaitEvents) X(vkSetEvent) X(vkCreateEvent) X(vkGetEventStatus) X(vkResetEvent) X(vkCreateFence) X(vkQueueSubmit) X(vkWaitForFences) X(vkResetFences) \
	X(vkMapMemory) X(vkGetPhysicalDeviceMemoryProperties) X(vkDestroyBuffer) X(vkFreeMemory)
#define X(n) static PFN_##n n;
FUNCTIONS(X)
#undef X

enum { K = 8, W = 1024, H = 768, WORDS = 1 << 16 };
static VkDevice dev;
static VkQueue queue;
static uint32_t visible; // the memory type the program can see
static VkCommandBuffer cb[K + 1];
static VkFence fence[K + 1];
static VkImage img[K];
static const VkImageSubresourceRange colour = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1};
static const VkBufferImageCopy whole = {.imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1}, .imageExtent = {W, H, 1}};
typedef struct { VkBuffer b; VkDeviceMemory m; uint32_t *p; } Buf;

static double ms(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1e3 + t.tv_nsec / 1e6; }
static void die(const char *what) { printf("VOID: %s\n", what); exit(4); }

static Buf buffer(size_t size, VkBufferUsageFlags more)
{
	Buf r;
	VkBufferCreateInfo bi = {VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .size = size, .usage = VK_BUFFER_USAGE_TRANSFER_DST_BIT | VK_BUFFER_USAGE_TRANSFER_SRC_BIT | more};
	if (vkCreateBuffer(dev, &bi, 0, &r.b)) die("no buffer");
	VkMemoryRequirements q;
	vkGetBufferMemoryRequirements(dev, r.b, &q);
	VkMemoryAllocateInfo ma = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, .allocationSize = q.size, .memoryTypeIndex = visible};
	if (vkAllocateMemory(dev, &ma, 0, &r.m) || vkBindBufferMemory(dev, r.b, r.m, 0) || vkMapMemory(dev, r.m, 0, VK_WHOLE_SIZE, 0, (void **)&r.p)) die("no memory");
	return r;
}
static void begin(int k) { VkCommandBufferBeginInfo bi = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO}; vkBeginCommandBuffer(cb[k], &bi); }
static void submit(int k, VkFence f) // k < 0: a submit without commands
{
	VkSubmitInfo si = {VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = k >= 0, .pCommandBuffers = k >= 0 ? &cb[k] : 0};
	if (k >= 0) vkEndCommandBuffer(cb[k]);
	if (vkQueueSubmit(queue, 1, &si, f)) die("submit refused");
}
static void finish(int k) { vkWaitForFences(dev, 1, &fence[k], 1, ~0ull); vkResetFences(dev, 1, &fence[k]); }
static void clear(int k, VkImage i, unsigned v)
{
	const float x = v / 255.f;
	vkCmdClearColorImage(cb[k], i, VK_IMAGE_LAYOUT_GENERAL, &(VkClearColorValue){{x, x, x, 1}}, 1, &colour);
}
static void out(int k, VkImage i, Buf b) { vkCmdCopyImageToBuffer(cb[k], i, VK_IMAGE_LAYOUT_GENERAL, b.b, 1, &whole); }
static void in(int k, Buf b, VkImage i) { vkCmdCopyBufferToImage(cb[k], b.b, i, VK_IMAGE_LAYOUT_GENERAL, 1, &whole); }
static void copy(int k, Buf from, Buf to, size_t n) { vkCmdCopyBuffer(cb[k], from.b, to.b, 1, &(VkBufferCopy){0, 0, n}); }
#define PIXEL(v) (0xff000000u | (v) << 16 | (v) << 8 | (v))
static int shows(Buf b, unsigned v) { for (int i = 0; i < W * H; i++) if (b.p[i] != PIXEL(v)) return 0; return 1; }
static void fill(Buf b, unsigned v) { for (int i = 0; i < WORDS; i++) b.p[i] = v * 0x1000193u + i; }
static int holds(Buf b, unsigned v) { for (int i = 0; i < WORDS; i++) if (b.p[i] != v * 0x1000193u + i) return 0; return 1; }

static int failed;
static void result(const char *name, int bad, int of) { printf("%-60s %s, wrong %d of %d\n", name, bad ? "FAIL" : "ok", bad, of); failed += !!bad; fflush(stdout); }

int main(int argc, char **argv)
{
	void *h = argc > 1 ? dlopen(argv[1], RTLD_NOW) : 0;
	PFN_vkGetInstanceProcAddr get = h ? (void *)dlsym(h, "vk_icdGetInstanceProcAddr") : 0;
	if (!get) die("no driver");
	const int N = argc > 2 ? atoi(argv[2]) : 12;
	VkInstance inst;
	VkApplicationInfo ai = {VK_STRUCTURE_TYPE_APPLICATION_INFO, .apiVersion = VK_API_VERSION_1_2};
	VkInstanceCreateInfo ii = {VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .pApplicationInfo = &ai};
	if (((PFN_vkCreateInstance)get(0, "vkCreateInstance"))(&ii, 0, &inst)) die("no instance");
#define X(n) if (!(n = (void *)get(inst, #n))) die(#n);
	FUNCTIONS(X)
#undef X
	uint32_t n = 1;
	VkPhysicalDevice card;
	if (vkEnumeratePhysicalDevices(inst, &n, &card) < 0 || !n) die("no card");
	const float one = 1;
	VkDeviceQueueCreateInfo qi = {VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, .queueCount = 1, .pQueuePriorities = &one};
	VkDeviceCreateInfo di = {VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, .queueCreateInfoCount = 1, .pQueueCreateInfos = &qi};
	if (vkCreateDevice(card, &di, 0, &dev)) die("no device");
	vkGetDeviceQueue(dev, 0, 0, &queue);
	VkPhysicalDeviceMemoryProperties mp;
	vkGetPhysicalDeviceMemoryProperties(card, &mp);
	for (uint32_t i = 0; i < mp.memoryTypeCount; i++)
		if (mp.memoryTypes[i].propertyFlags & VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT) visible = i;
	VkCommandPool pool;
	VkCommandPoolCreateInfo pi = {VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO, .flags = VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT};
	vkCreateCommandPool(dev, &pi, 0, &pool);
	VkCommandBufferAllocateInfo ca = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, .commandPool = pool, .commandBufferCount = K + 1};
	vkAllocateCommandBuffers(dev, &ca, cb);
	for (int k = 0; k <= K; k++) vkCreateFence(dev, &(VkFenceCreateInfo){VK_STRUCTURE_TYPE_FENCE_CREATE_INFO}, 0, &fence[k]);
	VkEvent event, go;
	vkCreateEvent(dev, &(VkEventCreateInfo){VK_STRUCTURE_TYPE_EVENT_CREATE_INFO}, 0, &event);
	vkCreateEvent(dev, &(VkEventCreateInfo){VK_STRUCTURE_TYPE_EVENT_CREATE_INFO}, 0, &go);

	Buf pic[K], from[K], to[K]; // pic is only ever copied to and from (staging); the others could also be drawn from
	for (int k = 0; k < K; k++) {
		VkImageCreateInfo ic = {VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .imageType = VK_IMAGE_TYPE_2D, .format = VK_FORMAT_B8G8R8A8_UNORM, .extent = {W, H, 1}, .mipLevels = 1,
			.arrayLayers = 1, .samples = 1, .usage = VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT | VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT};
		if (vkCreateImage(dev, &ic, 0, &img[k])) die("no image");
		VkMemoryRequirements q;
		vkGetImageMemoryRequirements(dev, img[k], &q);
		VkMemoryAllocateInfo ma = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, .allocationSize = q.size};
		while (!(q.memoryTypeBits >> ma.memoryTypeIndex & 1)) ma.memoryTypeIndex++;
		VkDeviceMemory m;
		if (vkAllocateMemory(dev, &ma, 0, &m) || vkBindImageMemory(dev, img[k], m, 0)) die("no image memory");
		pic[k] = buffer(W * H * 4, 0);
		from[k] = buffer(WORDS * 4, VK_BUFFER_USAGE_VERTEX_BUFFER_BIT);
		to[k] = buffer(WORDS * 4, VK_BUFFER_USAGE_VERTEX_BUFFER_BIT);
	}
	unsigned v = 1;
	int bad;

	for (int oneByOne = 0; oneByOne < 2; oneByOne++) {
		bad = 0;
		const double t0 = ms();
		for (int i = 0; i < N; i++, v = v % 200 + 1) {
			for (int k = 0; k < K; k++) {
				begin(k), clear(k, img[k], v + k), out(k, img[k], pic[k]), submit(k, fence[k]);
				if (oneByOne) finish(k), bad += !shows(pic[k], v + k);
			}
			for (int k = 0; k < K && !oneByOne; k++) finish(k), bad += !shows(pic[k], v + k);
		}
		printf("%6.2f ms a picture: ", (ms() - t0) / N / K);
		result(oneByOne ? "one picture at a time" : "8 pictures under way", bad, N * K);
	}
	bad = 0;
	for (int i = 0; i < N; i++, v = v % 200 + 1) {
		begin(0), clear(0, img[0], v), out(0, img[0], pic[0]), in(0, pic[0], img[1]), out(0, img[1], pic[1]), copy(0, pic[1], pic[2], W * H * 4), submit(0, fence[0]);
		finish(0), bad += !(shows(pic[0], v) && shows(pic[1], v) && shows(pic[2], v));
	}
	result("a picture read by the submit that wrote it", bad, N);
	bad = 0;
	for (int i = 0; i < N; i++, v = v % 200 + 1) {
		begin(0), clear(0, img[0], v), out(0, img[0], pic[0]), submit(0, fence[0]);
		begin(1), in(1, pic[0], img[1]), out(1, img[1], pic[1]), submit(1, fence[1]);
		finish(1), bad += !shows(pic[1], v), finish(0);
	}
	result("a picture read by the next submit", bad, N);
	bad = 0;
	for (int i = 0; i < N; i++, v = v % 200 + 1) {
		begin(0), clear(0, img[0], v), out(0, img[0], pic[0]), submit(0, 0), submit(-1, fence[1]);
		finish(1), bad += !shows(pic[0], v), submit(-1, fence[2]), finish(2);
	}
	result("the fence of a later, empty submit", bad, N);
	bad = 0;
	for (int i = 0; i < N; i++, v = v % 200 + 1) {
		VkBufferImageCopy part = whole;
		part.imageOffset = (VkOffset3D){13, 17, 0}, part.imageExtent = (VkExtent3D){101, 55, 1}, part.bufferRowLength = W, part.bufferOffset = 4 * (W * 20 + 300);
		begin(0), clear(0, img[0], v), out(0, img[0], pic[0]), clear(0, img[0], v + 7);
		vkCmdCopyImageToBuffer(cb[0], img[0], VK_IMAGE_LAYOUT_GENERAL, pic[0].b, 1, &part);
		submit(0, fence[0]), finish(0);
		int good = 1;
		for (int y = 0; y < H; y++)
			for (int x = 0; x < W; x++) good &= pic[0].p[y * W + x] == PIXEL(v + (x >= 300 && x < 401 && y >= 20 && y < 75 ? 7 : 0));
		bad += !good;
	}
	result("a piece over a whole picture", bad, N);
	bad = 0;
	for (int i = 0; i < N; i++, v = v % 200 + 1) {
		vkResetEvent(dev, event);
		begin(0), clear(0, img[0], v), out(0, img[0], pic[0]), vkCmdSetEvent(cb[0], event, VK_PIPELINE_STAGE_TRANSFER_BIT), submit(0, fence[0]);
		while (vkGetEventStatus(dev, event) != VK_EVENT_SET) usleep(20);
		bad += !shows(pic[0], v), finish(0);
	}
	result("an event after the copy", bad, N);

	// From here on `from` is changed while an earlier submit (number K) still runs. The card copies between `from` and `to` by itself.
#define SLOW() (begin(K), clear(K, img[7], 9), out(K, img[7], pic[7]), copy(K, from[7], to[7], WORDS * 4), submit(K, fence[K]))
#define SEND(k, src) (begin(k), copy(k, src, to[k], WORDS * 4), submit(k, fence[k]))
	bad = 0;
	for (int i = 0; i < N; i++) {
		SLOW();
		for (int k = 0; k < 7; k++) fill(from[k], ++v), SEND(k, from[k]);
		finish(K);
		for (int k = 0; k < 7; k++) finish(k), bad += !holds(to[k], v - 6 + k);
	}
	result("7 submits, each buffer written just before its own", bad, N * 7);
	bad = 0;
	for (int i = 0; i < N; i++, v += 7) {
		for (int k = 0; k < 7; k++) fill(from[k], v + k);
		SLOW();
		for (int k = 0; k < 7; k++) SEND(k, from[k]);
		finish(K);
		for (int k = 0; k < 7; k++) finish(k), bad += !holds(to[k], v + k);
	}
	result("7 submits, all written before the first", bad, N * 7);
	bad = 0;
	for (int i = 0; i < N; i++) fill(from[0], ++v), SEND(0, from[0]), finish(0), bad += !holds(to[0], v);
	result("one buffer, written again after each wait", bad, N);
	bad = 0;
	for (int i = 0; i < N; i++) {
		SLOW();
		for (int k = 0; k < 3; k++) {
			Buf fresh = buffer(WORDS * 4, VK_BUFFER_USAGE_VERTEX_BUFFER_BIT);
			fill(fresh, ++v), SEND(k, fresh), SEND(k + 3, from[0]);
			finish(k), finish(k + 3), bad += !holds(to[k], v);
			vkDestroyBuffer(dev, fresh.b, 0), vkFreeMemory(dev, fresh.m, 0);
		}
		finish(K);
	}
	result("a new buffer while the queue is behind", bad, N * 3);
	bad = 0;
	for (int i = 0; i < N; i++) {
		fill(from[0], ++v), SLOW(), SEND(0, from[0]);
		begin(1), copy(1, to[0], to[1], WORDS * 4), submit(1, fence[1]);
		finish(1), bad += !holds(to[1], v), finish(0), finish(K);
	}
	result("what the submit before wrote on the card", bad, N);

	// The same place written by several submits that wait together: only the last picture counts, unless somebody looks before.
#define PICTURE(k, v) (begin(k), clear(k, img[0], v), out(k, img[0], pic[0]))
	bad = 0;
	for (int i = 0; i < N; i++, v = v % 200 + 1) {
		SLOW();
		for (int k = 0; k < 5; k++) PICTURE(k, v + k), submit(k, fence[k]);
		for (int k = 0; k < 5; k++) finish(k);
		bad += !shows(pic[0], v + 4), finish(K);
	}
	result("5 pictures to one place, the last one stays", bad, N);
	bad = 0;
	for (int i = 0; i < N; i++, v = v % 200 + 1) {
		SLOW();
		PICTURE(0, v), submit(0, fence[0]);
		begin(1), in(1, pic[0], img[1]), out(1, img[1], pic[1]), submit(1, fence[1]);
		PICTURE(2, v + 1), submit(2, fence[2]);
		begin(3), copy(3, pic[0], pic[2], W * H * 4), submit(3, fence[3]);
		PICTURE(4, v + 2), submit(4, fence[4]);
		for (int k = 0; k < 5; k++) finish(k);
		bad += !(shows(pic[1], v) && shows(pic[2], v + 1) && shows(pic[0], v + 2)), finish(K);
	}
	result("the same, each read by the card before the next", bad, N);
	bad = 0;
	for (int i = 0; i < N; i++, v = v % 200 + 1) {
		vkResetEvent(dev, event), vkResetEvent(dev, go);
		SLOW();
		PICTURE(0, v), vkCmdSetEvent(cb[0], event, VK_PIPELINE_STAGE_TRANSFER_BIT), submit(0, fence[0]);
		begin(1), vkCmdWaitEvents(cb[1], 1, &go, VK_PIPELINE_STAGE_HOST_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT, 0, 0, 0, 0, 0, 0);
		clear(1, img[0], v + 1), out(1, img[0], pic[0]), submit(1, fence[1]);
		while (vkGetEventStatus(dev, event) != VK_EVENT_SET) usleep(20);
		bad += !shows(pic[0], v), vkSetEvent(dev, go);
		finish(0), finish(1), bad += !shows(pic[0], v + 1), finish(K);
	}
	result("the same, read by the program before it lets the next go", bad, N);
	printf("%s\n", failed ? "NOT GOOD" : "all good");
	fflush(stdout);
	_exit(failed != 0);
}
