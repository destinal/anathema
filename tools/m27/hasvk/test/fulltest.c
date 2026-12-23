/* A program that fills its address space on Haswell (2 GB, of which 1 GB for buffers with addresses) gets VK_ERROR_OUT_OF_DEVICE_MEMORY,
 * and never memory that somebody else has: every buffer is filled by the GPU with a number of its own, and all are read back at the
 * end. Then the same for the state pools (buffer views until they are full). SPDX-License-Identifier: MIT */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <vulkan/vulkan.h>

static VkDevice dev; static VkQueue q; static VkCommandPool cp; static uint32_t mt;
static int bad;
#define VK(x) do { VkResult r_ = (x); if (r_) { printf("FAIL %s = %d\n", #x, r_); exit(1); } } while (0)
struct Buf { VkBuffer b; VkDeviceMemory m; VkDeviceAddress a; uint32_t *map; };
enum { MAX = 4096 };
static struct Buf bufs[MAX];

static VkResult make(struct Buf *o, VkDeviceSize size, int addr)
{
	VkBufferCreateInfo bi = { VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .size = size, .usage = VK_BUFFER_USAGE_TRANSFER_DST_BIT | VK_BUFFER_USAGE_UNIFORM_TEXEL_BUFFER_BIT | (addr ? VK_BUFFER_USAGE_SHADER_DEVICE_ADDRESS_BIT : 0) };
	VK(vkCreateBuffer(dev, &bi, NULL, &o->b));
	VkMemoryRequirements mr; vkGetBufferMemoryRequirements(dev, o->b, &mr);
	VkMemoryAllocateFlagsInfo fi = { VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_FLAGS_INFO, .flags = addr ? VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT : 0 };
	VkMemoryAllocateInfo ai = { VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, &fi, mr.size, mt };
	VkResult r = vkAllocateMemory(dev, &ai, NULL, &o->m);
	if (r) { vkDestroyBuffer(dev, o->b, NULL); o->b = 0; return r; }
	VK(vkBindBufferMemory(dev, o->b, o->m, 0));
	VK(vkMapMemory(dev, o->m, 0, VK_WHOLE_SIZE, 0, (void **)&o->map));
	if (addr) o->a = vkGetBufferDeviceAddress(dev, &(VkBufferDeviceAddressInfo){ VK_STRUCTURE_TYPE_BUFFER_DEVICE_ADDRESS_INFO, .buffer = o->b });
	return r;
}
static void drop(struct Buf *o) { vkUnmapMemory(dev, o->m); vkDestroyBuffer(dev, o->b, NULL); vkFreeMemory(dev, o->m, NULL); *o = (struct Buf){0}; }
static void fill(struct Buf *o, uint32_t v)
{
	VkCommandBuffer c;
	VK(vkAllocateCommandBuffers(dev, &(VkCommandBufferAllocateInfo){ VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, .commandPool = cp, .commandBufferCount = 1 }, &c));
	VK(vkBeginCommandBuffer(c, &(VkCommandBufferBeginInfo){ VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO }));
	vkCmdFillBuffer(c, o->b, 0, VK_WHOLE_SIZE, v);
	vkCmdPipelineBarrier(c, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_HOST_BIT, 0, 1, &(VkMemoryBarrier){ VK_STRUCTURE_TYPE_MEMORY_BARRIER, .srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT, .dstAccessMask = VK_ACCESS_HOST_READ_BIT }, 0, 0, 0, 0);
	VK(vkEndCommandBuffer(c));
	VK(vkQueueSubmit(q, 1, &(VkSubmitInfo){ VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = 1, .pCommandBuffers = &c }, 0));
	VK(vkQueueWaitIdle(q));
	vkFreeCommandBuffers(dev, cp, 1, &c);
}
static uint32_t fillAll(VkDeviceSize size, int addr, const char *what)
{
	uint32_t n = 0; VkResult r = 0;
	while (n < MAX && !(r = make(&bufs[n], size, addr))) { fill(&bufs[n], 0x1000000 + n); n++; }
	uint32_t wrong = 0, over = 0;
	for (uint32_t i = 0; i < n; i++) {
		for (VkDeviceSize k = 0; k < size / 4; k += 1021) wrong += bufs[i].map[k] != 0x1000000 + i;
		wrong += bufs[i].map[size / 4 - 1] != 0x1000000 + i;
		if (addr) for (uint32_t k = 0; k < i; k++) over += bufs[i].a < bufs[k].a + size && bufs[k].a < bufs[i].a + size;
	}
	int ok = r == VK_ERROR_OUT_OF_DEVICE_MEMORY && !wrong && !over;
	printf("%s: %s: %u buffers of %lu KB (%lu MB), then result %d; %u wrong words, %u overlap\n", ok ? "ok" : "FAIL", what, n, (unsigned long)size >> 10, (unsigned long)(n * size) >> 20, r, wrong, over);
	bad |= !ok;
	return n;
}
int main(void)
{
	VkInstance in; uint32_t n = 1; VkPhysicalDevice pd;
	VkApplicationInfo app = { VK_STRUCTURE_TYPE_APPLICATION_INFO, .apiVersion = VK_API_VERSION_1_3 };
	VK(vkCreateInstance(&(VkInstanceCreateInfo){ VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .pApplicationInfo = &app }, NULL, &in));
	VkResult r = vkEnumeratePhysicalDevices(in, &n, &pd);
	if (r < 0 || !n) { printf("FAIL no device\n"); return 1; }
	VkPhysicalDeviceProperties pp; vkGetPhysicalDeviceProperties(pd, &pp); printf("%s, Vulkan %u.%u\n", pp.deviceName, VK_API_VERSION_MAJOR(pp.apiVersion), VK_API_VERSION_MINOR(pp.apiVersion));
	VkPhysicalDeviceVulkan12Features f = { VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES, .bufferDeviceAddress = 1 };
	float p = 1;
	VkDeviceQueueCreateInfo qi = { VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, .queueCount = 1, .pQueuePriorities = &p };
	VK(vkCreateDevice(pd, &(VkDeviceCreateInfo){ VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, &f, .queueCreateInfoCount = 1, .pQueueCreateInfos = &qi }, NULL, &dev));
	vkGetDeviceQueue(dev, 0, 0, &q);
	VK(vkCreateCommandPool(dev, &(VkCommandPoolCreateInfo){ VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO }, NULL, &cp));
	VkPhysicalDeviceMemoryProperties mp; vkGetPhysicalDeviceMemoryProperties(pd, &mp);
	for (mt = 0; !(mp.memoryTypes[mt].propertyFlags & VK_MEMORY_PROPERTY_HOST_CACHED_BIT); mt++) {}

	for (int round = 0; round < 2; round++) {
		uint32_t a = fillAll(32 << 20, 1, "with addresses");
		for (uint32_t i = 0; i < a; i++) drop(&bufs[i]);
		a = fillAll(32 << 20, 0, "without addresses");
		for (uint32_t i = 0; i < a; i++) drop(&bufs[i]);
	}
	struct Buf b;
	VK(make(&b, 1 << 20, 1));
	enum { VIEWS = 4 << 20 };
	VkBufferView *v = malloc(VIEWS * sizeof *v);
	VkBufferViewCreateInfo vi = { VK_STRUCTURE_TYPE_BUFFER_VIEW_CREATE_INFO, .buffer = b.b, .format = VK_FORMAT_R32_UINT, .range = VK_WHOLE_SIZE };
	for (int round = 0; round < 2; round++) {
		uint32_t k = 0;
		while (k < VIEWS && !(r = vkCreateBufferView(dev, &vi, NULL, &v[k]))) k++;
		int ok = r == VK_ERROR_OUT_OF_DEVICE_MEMORY && k > 1 << 20;
		printf("%s: %u buffer views, then result %d\n", ok ? "ok" : "FAIL", k, r);
		bad |= !ok;
		/* a full pool must not break recording: this one needs surface states */
		VkCommandBuffer c;
		VK(vkAllocateCommandBuffers(dev, &(VkCommandBufferAllocateInfo){ VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, .commandPool = cp, .commandBufferCount = 1 }, &c));
		VK(vkBeginCommandBuffer(c, &(VkCommandBufferBeginInfo){ VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO }));
		for (int i = 0; i < 1000; i++) vkCmdFillBuffer(c, b.b, 0, VK_WHOLE_SIZE, 1);
		r = vkEndCommandBuffer(c);
		printf("%s: recording with a full pool: result %d\n", r == VK_ERROR_OUT_OF_DEVICE_MEMORY ? "ok" : "FAIL", r);
		bad |= r != VK_ERROR_OUT_OF_DEVICE_MEMORY;
		vkFreeCommandBuffers(dev, cp, 1, &c);
		while (k) vkDestroyBufferView(dev, v[--k], NULL);
	}
	drop(&b); free(v);
	vkDestroyCommandPool(dev, cp, NULL); vkDestroyDevice(dev, NULL); vkDestroyInstance(in, NULL);
	printf(bad ? "FAILED\n" : "all right\n");
	return bad;
}
