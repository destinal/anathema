// SPDX-License-Identifier: MIT
// drawbench_vk.c: drawbench's draws in plain Vulkan (vertex buffer, index buffer, 16 bytes of push constants, a small
// indexed draw): the least a layer above this driver can need. The shaders are tests/native/drawbench.vert and .frag.
#define VK_NO_PROTOTYPES 1
#include <vulkan/vulkan.h>
#include <dlfcn.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

uint64_t nowNs(void);
void benchReport(const char *who, const char *mode, double *v, int n, int draws, double commitUs, double freeUs);
#define CK(x) do { VkResult r_ = (x); if (r_ != VK_SUCCESS) { fprintf(stderr, "vkBench: %s = %d (line %d)\n", #x, r_, __LINE__); return; } } while (0)
#define FN(f) PFN_##f f = (PFN_##f)gdpa(dev, #f); if (!f) { fprintf(stderr, "vkBench: no " #f "\n"); return; }
static const uint32_t kVs[] = {
0x07230203,0x00010600,0x000d000b,0x00000030,
0x00000000,0x00020011,0x00000001,0x00020011,
0x000014e3,0x0006000b,0x00000001,0x4c534c47,
0x6474732e,0x3035342e,0x00000000,0x0003000e,
0x000014e4,0x00000001,0x000c000f,0x00000000,
0x00000004,0x6e69616d,0x00000000,0x0000000d,
0x00000012,0x00000018,0x00000029,0x0000002a,
0x0000002c,0x0000002e,0x00030047,0x0000000b,
0x00000002,0x00050048,0x0000000b,0x00000000,
0x0000000b,0x00000000,0x00050048,0x0000000b,
0x00000001,0x0000000b,0x00000001,0x00050048,
0x0000000b,0x00000002,0x0000000b,0x00000003,
0x00050048,0x0000000b,0x00000003,0x0000000b,
0x00000004,0x00040047,0x00000012,0x0000001e,
0x00000000,0x00030047,0x00000015,0x00000002,
0x00050048,0x00000015,0x00000000,0x00000023,
0x00000000,0x00050048,0x00000015,0x00000001,
0x00000023,0x00000008,0x00030047,0x00000016,
0x00000002,0x00050048,0x00000016,0x00000000,
0x00000023,0x00000000,0x00040047,0x00000029,
0x0000001e,0x00000000,0x00040047,0x0000002a,
0x0000001e,0x00000001,0x00040047,0x0000002c,
0x0000001e,0x00000001,0x00040047,0x0000002e,
0x0000001e,0x00000002,0x00020013,0x00000002,
0x00030021,0x00000003,0x00000002,0x00030016,
0x00000006,0x00000020,0x00040017,0x00000007,
0x00000006,0x00000004,0x00040015,0x00000008,
0x00000020,0x00000000,0x0004002b,0x00000008,
0x00000009,0x00000001,0x0004001c,0x0000000a,
0x00000006,0x00000009,0x0006001e,0x0000000b,
0x00000007,0x00000006,0x0000000a,0x0000000a,
0x00040020,0x0000000c,0x00000003,0x0000000b,
0x0004003b,0x0000000c,0x0000000d,0x00000003,
0x00040015,0x0000000e,0x00000020,0x00000001,
0x0004002b,0x0000000e,0x0000000f,0x00000000,
0x00040017,0x00000010,0x00000006,0x00000002,
0x00040020,0x00000011,0x00000001,0x00000010,
0x0004003b,0x00000011,0x00000012,0x00000001,
0x00030027,0x00000014,0x000014e5,0x0004001e,
0x00000015,0x00000014,0x00000014,0x0003001e,
0x00000016,0x00000007,0x00040020,0x00000014,
0x000014e5,0x00000016,0x00040020,0x00000017,
0x00000009,0x00000015,0x0004003b,0x00000017,
0x00000018,0x00000009,0x00040020,0x00000019,
0x00000009,0x00000014,0x0004002b,0x00000008,
0x0000001c,0x00000000,0x00040020,0x0000001d,
0x000014e5,0x00000006,0x0004002b,0x00000006,
0x00000021,0x00000000,0x0004002b,0x00000006,
0x00000022,0x3f800000,0x00040020,0x00000026,
0x00000003,0x00000007,0x00040020,0x00000028,
0x00000003,0x00000010,0x0004003b,0x00000028,
0x00000029,0x00000003,0x0004003b,0x00000011,
0x0000002a,0x00000001,0x0004003b,0x00000026,
0x0000002c,0x00000003,0x00040020,0x0000002d,
0x00000001,0x00000007,0x0004003b,0x0000002d,
0x0000002e,0x00000001,0x00050036,0x00000002,
0x00000004,0x00000000,0x00000003,0x000200f8,
0x00000005,0x0004003d,0x00000010,0x00000013,
0x00000012,0x00050041,0x00000019,0x0000001a,
0x00000018,0x0000000f,0x0004003d,0x00000014,
0x0000001b,0x0000001a,0x00060041,0x0000001d,
0x0000001e,0x0000001b,0x0000000f,0x0000001c,
0x0006003d,0x00000006,0x0000001f,0x0000001e,
0x00000002,0x00000004,0x0005008e,0x00000010,
0x00000020,0x00000013,0x0000001f,0x00050051,
0x00000006,0x00000023,0x00000020,0x00000000,
0x00050051,0x00000006,0x00000024,0x00000020,
0x00000001,0x00070050,0x00000007,0x00000025,
0x00000023,0x00000024,0x00000021,0x00000022,
0x00050041,0x00000026,0x00000027,0x0000000d,
0x0000000f,0x0003003e,0x00000027,0x00000025,
0x0004003d,0x00000010,0x0000002b,0x0000002a,
0x0003003e,0x00000029,0x0000002b,0x0004003d,
0x00000007,0x0000002f,0x0000002e,0x0003003e,
0x0000002c,0x0000002f,0x000100fd,0x00010038
};
static const uint32_t kFs[] = {
0x07230203,0x00010600,0x000d000b,0x00000024,
0x00000000,0x00020011,0x00000001,0x00020011,
0x000014e3,0x0006000b,0x00000001,0x4c534c47,
0x6474732e,0x3035342e,0x00000000,0x0003000e,
0x000014e4,0x00000001,0x0009000f,0x00000004,
0x00000004,0x6e69616d,0x00000000,0x00000009,
0x0000000b,0x00000011,0x0000001e,0x00030010,
0x00000004,0x00000007,0x00040047,0x00000009,
0x0000001e,0x00000000,0x00040047,0x0000000b,
0x0000001e,0x00000001,0x00030047,0x0000000e,
0x00000002,0x00050048,0x0000000e,0x00000000,
0x00000023,0x00000000,0x00050048,0x0000000e,
0x00000001,0x00000023,0x00000008,0x00030047,
0x0000000f,0x00000002,0x00050048,0x0000000f,
0x00000000,0x00000023,0x00000000,0x00040047,
0x0000001e,0x0000001e,0x00000000,0x00020013,
0x00000002,0x00030021,0x00000003,0x00000002,
0x00030016,0x00000006,0x00000020,0x00040017,
0x00000007,0x00000006,0x00000004,0x00040020,
0x00000008,0x00000003,0x00000007,0x0004003b,
0x00000008,0x00000009,0x00000003,0x00040020,
0x0000000a,0x00000001,0x00000007,0x0004003b,
0x0000000a,0x0000000b,0x00000001,0x00030027,
0x0000000d,0x000014e5,0x0004001e,0x0000000e,
0x0000000d,0x0000000d,0x0003001e,0x0000000f,
0x00000007,0x00040020,0x0000000d,0x000014e5,
0x0000000f,0x00040020,0x00000010,0x00000009,
0x0000000e,0x0004003b,0x00000010,0x00000011,
0x00000009,0x00040015,0x00000012,0x00000020,
0x00000001,0x0004002b,0x00000012,0x00000013,
0x00000001,0x00040020,0x00000014,0x00000009,
0x0000000d,0x0004002b,0x00000012,0x00000017,
0x00000000,0x00040020,0x00000018,0x000014e5,
0x00000007,0x00040017,0x0000001c,0x00000006,
0x00000002,0x00040020,0x0000001d,0x00000001,
0x0000001c,0x0004003b,0x0000001d,0x0000001e,
0x00000001,0x0004002b,0x00000006,0x00000021,
0x3a83126f,0x00050036,0x00000002,0x00000004,
0x00000000,0x00000003,0x000200f8,0x00000005,
0x0004003d,0x00000007,0x0000000c,0x0000000b,
0x00050041,0x00000014,0x00000015,0x00000011,
0x00000013,0x0004003d,0x0000000d,0x00000016,
0x00000015,0x00050041,0x00000018,0x00000019,
0x00000016,0x00000017,0x0006003d,0x00000007,
0x0000001a,0x00000019,0x00000002,0x00000010,
0x00050085,0x00000007,0x0000001b,0x0000000c,
0x0000001a,0x0004003d,0x0000001c,0x0000001f,
0x0000001e,0x0009004f,0x00000007,0x00000020,
0x0000001f,0x0000001f,0x00000000,0x00000001,
0x00000000,0x00000001,0x0005008e,0x00000007,
0x00000022,0x00000020,0x00000021,0x00050081,
0x00000007,0x00000023,0x0000001b,0x00000022,
0x0003003e,0x00000009,0x00000023,0x000100fd,
0x00010038
};
enum { kDraws = 128, kSize = 256 };

void vkBench(const char *lib, const char *name, const char *driver, int rounds)
{
	void *h = dlopen(lib, RTLD_NOW | RTLD_LOCAL);
	if (!h) { fprintf(stderr, "%s\n", dlerror()); return; }
	PFN_vkGetInstanceProcAddr gipa = (PFN_vkGetInstanceProcAddr)dlsym(h, "vkGetInstanceProcAddr");
	VkApplicationInfo app = {VK_STRUCTURE_TYPE_APPLICATION_INFO, .apiVersion = VK_API_VERSION_1_3};
	VkDirectDriverLoadingInfoLUNARG di = {VK_STRUCTURE_TYPE_DIRECT_DRIVER_LOADING_INFO_LUNARG};
	VkDirectDriverLoadingListLUNARG dl = {VK_STRUCTURE_TYPE_DIRECT_DRIVER_LOADING_LIST_LUNARG, NULL, VK_DIRECT_DRIVER_LOADING_MODE_INCLUSIVE_LUNARG, 1, &di};
	const char *ext[2];
	uint32_t next = 0, ne = 0;
	VkInstanceCreateInfo ici = {VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .pApplicationInfo = &app, .ppEnabledExtensionNames = ext};
	PFN_vkEnumerateInstanceExtensionProperties eip = (PFN_vkEnumerateInstanceExtensionProperties)gipa(NULL, "vkEnumerateInstanceExtensionProperties");
	eip(NULL, &ne, NULL);
	VkExtensionProperties *ep = calloc(ne + 1, sizeof *ep);
	eip(NULL, &ne, ep);
	for (uint32_t i = 0; i < ne; i++)
		if (!strcmp(ep[i].extensionName, VK_KHR_PORTABILITY_ENUMERATION_EXTENSION_NAME)) {
			ext[next++] = VK_KHR_PORTABILITY_ENUMERATION_EXTENSION_NAME;
			ici.flags = VK_INSTANCE_CREATE_ENUMERATE_PORTABILITY_BIT_KHR;
		}
	if (driver) {
		void *d = dlopen(driver, RTLD_NOW | RTLD_LOCAL);
		if (!d || !(di.pfnGetInstanceProcAddr = (PFN_vkGetInstanceProcAddrLUNARG)dlsym(d, "vk_icdGetInstanceProcAddr"))) { fprintf(stderr, "no driver %s\n", driver); return; }
		ici.pNext = &dl;
		ext[next++] = VK_LUNARG_DIRECT_DRIVER_LOADING_EXTENSION_NAME;
	}
	ici.enabledExtensionCount = next;
	VkInstance inst;
	CK(((PFN_vkCreateInstance)gipa(NULL, "vkCreateInstance"))(&ici, NULL, &inst));
	VkPhysicalDevice pds[16], pd = NULL;
	uint32_t n = 16;
	CK(((PFN_vkEnumeratePhysicalDevices)gipa(inst, "vkEnumeratePhysicalDevices"))(inst, &n, pds));
	VkPhysicalDeviceProperties pr;
	for (uint32_t i = 0; i < n && !pd; i++) {
		((PFN_vkGetPhysicalDeviceProperties)gipa(inst, "vkGetPhysicalDeviceProperties"))(pds[i], &pr);
		if (strstr(pr.deviceName, name)) pd = pds[i];
	}
	if (!pd) { fprintf(stderr, "vkBench: no device named %s\n", name); return; }
	printf("# plain Vulkan on %s\n", pr.deviceName);
	VkPhysicalDeviceMemoryProperties mp;
	((PFN_vkGetPhysicalDeviceMemoryProperties)gipa(inst, "vkGetPhysicalDeviceMemoryProperties"))(pd, &mp);
	float prio = 1;
	VkDeviceQueueCreateInfo qi = {VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, .queueCount = 1, .pQueuePriorities = &prio};
	VkPhysicalDeviceVulkan13Features f13 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES, .dynamicRendering = 1};
	VkPhysicalDeviceVulkan12Features f12 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES, &f13, .bufferDeviceAddress = 1};
	VkDeviceCreateInfo dci = {VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, &f12, .queueCreateInfoCount = 1, .pQueueCreateInfos = &qi};
	VkDevice dev;
	CK(((PFN_vkCreateDevice)gipa(inst, "vkCreateDevice"))(pd, &dci, NULL, &dev));
	PFN_vkGetDeviceProcAddr gdpa = (PFN_vkGetDeviceProcAddr)gipa(inst, "vkGetDeviceProcAddr");
	FN(vkGetDeviceQueue) FN(vkCreateBuffer) FN(vkGetBufferMemoryRequirements) FN(vkAllocateMemory) FN(vkBindBufferMemory) FN(vkMapMemory)
	FN(vkGetBufferDeviceAddress) FN(vkCreateImage) FN(vkGetImageMemoryRequirements) FN(vkBindImageMemory) FN(vkCreateImageView) FN(vkCreateShaderModule)
	FN(vkCreatePipelineLayout) FN(vkCreateGraphicsPipelines) FN(vkCreateCommandPool) FN(vkAllocateCommandBuffers) FN(vkResetCommandPool)
	FN(vkBeginCommandBuffer) FN(vkEndCommandBuffer) FN(vkCmdPipelineBarrier) FN(vkCmdBeginRendering) FN(vkCmdEndRendering) FN(vkCmdBindPipeline)
	FN(vkCmdPushConstants) FN(vkCmdBindVertexBuffers) FN(vkCmdBindIndexBuffer) FN(vkCmdDrawIndexed) FN(vkQueueSubmit) FN(vkCreateFence)
	FN(vkWaitForFences) FN(vkResetFences)
	VkQueue q;
	vkGetDeviceQueue(dev, 0, 0, &q);

	VkBufferCreateInfo bi = {VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .size = 1 << 20,
	                         .usage = VK_BUFFER_USAGE_VERTEX_BUFFER_BIT | VK_BUFFER_USAGE_INDEX_BUFFER_BIT | VK_BUFFER_USAGE_STORAGE_BUFFER_BIT | VK_BUFFER_USAGE_SHADER_DEVICE_ADDRESS_BIT};
	VkBuffer b;
	CK(vkCreateBuffer(dev, &bi, NULL, &b));
	VkMemoryRequirements req;
	vkGetBufferMemoryRequirements(dev, b, &req);
	uint32_t ty = 0;
	const VkMemoryPropertyFlags want = VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
	while (ty < mp.memoryTypeCount && !((req.memoryTypeBits >> ty & 1) && (mp.memoryTypes[ty].propertyFlags & want) == want)) ty++;
	VkMemoryAllocateFlagsInfo fl = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_FLAGS_INFO, .flags = VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT};
	VkMemoryAllocateInfo ai = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, &fl, req.size, ty};
	VkDeviceMemory mem;
	char *map;
	CK(vkAllocateMemory(dev, &ai, NULL, &mem));
	CK(vkBindBufferMemory(dev, b, mem, 0));
	CK(vkMapMemory(dev, mem, 0, VK_WHOLE_SIZE, 0, (void **)&map));
	memset(map, 0, 1 << 20);
	VkBufferDeviceAddressInfo dai = {VK_STRUCTURE_TYPE_BUFFER_DEVICE_ADDRESS_INFO, .buffer = b};
	VkDeviceAddress addr = vkGetBufferDeviceAddress(dev, &dai);
	memcpy(map, (uint16_t[]){0, 1, 2, 2, 1, 3}, 12);
	for (int i = 0; i < 2 * kDraws; i++) ((float *)(map + 65536 + 256 * i))[0] = 1;

	VkImageCreateInfo ii = {VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .imageType = VK_IMAGE_TYPE_2D, .format = VK_FORMAT_B8G8R8A8_UNORM, .extent = {kSize, kSize, 1},
	                        .mipLevels = 1, .arrayLayers = 1, .samples = 1, .usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT};
	VkImage img;
	CK(vkCreateImage(dev, &ii, NULL, &img));
	vkGetImageMemoryRequirements(dev, img, &req);
	for (ty = 0; !(req.memoryTypeBits >> ty & 1); ty++);
	VkMemoryAllocateInfo ai2 = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, NULL, req.size, ty};
	VkDeviceMemory im;
	CK(vkAllocateMemory(dev, &ai2, NULL, &im));
	CK(vkBindImageMemory(dev, img, im, 0));
	VkImageViewCreateInfo vi = {VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO, .image = img, .viewType = VK_IMAGE_VIEW_TYPE_2D, .format = ii.format,
	                            .subresourceRange = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1}};
	VkImageView view;
	CK(vkCreateImageView(dev, &vi, NULL, &view));

	VkPushConstantRange pr2 = {VK_SHADER_STAGE_ALL, 0, 16};
	VkPipelineLayoutCreateInfo li = {VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .pushConstantRangeCount = 1, .pPushConstantRanges = &pr2};
	VkPipelineLayout layout;
	CK(vkCreatePipelineLayout(dev, &li, NULL, &layout));
	VkShaderModuleCreateInfo mi[2] = {{VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO, .codeSize = sizeof kVs, .pCode = kVs},
	                                  {VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO, .codeSize = sizeof kFs, .pCode = kFs}};
	VkPipelineShaderStageCreateInfo st[2] = {{VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_VERTEX_BIT, .pName = "main"},
	                                         {VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_FRAGMENT_BIT, .pName = "main"}};
	CK(vkCreateShaderModule(dev, &mi[0], NULL, &st[0].module));
	CK(vkCreateShaderModule(dev, &mi[1], NULL, &st[1].module));
	VkVertexInputBindingDescription bd = {0, 32, VK_VERTEX_INPUT_RATE_VERTEX};
	VkVertexInputAttributeDescription at[3] = {{0, 0, VK_FORMAT_R32G32_SFLOAT, 0}, {1, 0, VK_FORMAT_R32G32_SFLOAT, 8}, {2, 0, VK_FORMAT_R32G32B32A32_SFLOAT, 16}};
	VkPipelineVertexInputStateCreateInfo vin = {VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO, NULL, 0, 1, &bd, 3, at};
	VkPipelineInputAssemblyStateCreateInfo ia = {VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO, .topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST};
	VkViewport vp = {0, 0, kSize, kSize, 0, 1};
	VkRect2D sc = {{0, 0}, {kSize, kSize}};
	VkPipelineViewportStateCreateInfo vps = {VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO, NULL, 0, 1, &vp, 1, &sc};
	VkPipelineRasterizationStateCreateInfo rs = {VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO, .lineWidth = 1};
	VkPipelineMultisampleStateCreateInfo ms = {VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO, .rasterizationSamples = 1};
	VkPipelineColorBlendAttachmentState ba = {.colorWriteMask = 15};
	VkPipelineColorBlendStateCreateInfo cbs = {VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO, .attachmentCount = 1, .pAttachments = &ba};
	VkPipelineRenderingCreateInfo rci = {VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO, .colorAttachmentCount = 1, .pColorAttachmentFormats = &ii.format};
	VkGraphicsPipelineCreateInfo gp = {VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO, &rci, .stageCount = 2, .pStages = st, .pVertexInputState = &vin,
	                                   .pInputAssemblyState = &ia, .pViewportState = &vps, .pRasterizationState = &rs, .pMultisampleState = &ms,
	                                   .pColorBlendState = &cbs, .layout = layout};
	VkPipeline p;
	CK(vkCreateGraphicsPipelines(dev, NULL, 1, &gp, NULL, &p));

	VkCommandPoolCreateInfo pi = {VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO};
	VkCommandPool pool;
	CK(vkCreateCommandPool(dev, &pi, NULL, &pool));
	VkCommandBufferAllocateInfo cai = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, NULL, pool, VK_COMMAND_BUFFER_LEVEL_PRIMARY, 1};
	VkCommandBuffer cb;
	CK(vkAllocateCommandBuffers(dev, &cai, &cb));
	VkFenceCreateInfo fi = {VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
	VkFence fence;
	CK(vkCreateFence(dev, &fi, NULL, &fence));
	double *v = malloc(rounds * sizeof *v);
	static const char *const modes[] = {"same", "offs", "pass"}; // the draw alone; new vertex offset and push constants; a rendering for every 4
	for (int m = 0; m < 3; m++) {
		for (int r = -5; r < rounds; r++) {
			CK(vkResetCommandPool(dev, pool, 0));
			uint64_t t0 = nowNs();
			VkCommandBufferBeginInfo cbi = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO, .flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT};
			vkBeginCommandBuffer(cb, &cbi);
			VkImageMemoryBarrier ib = {VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER, .dstAccessMask = VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT, .newLayout = VK_IMAGE_LAYOUT_GENERAL,
			                           .image = img, .subresourceRange = vi.subresourceRange};
			vkCmdPipelineBarrier(cb, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 0, NULL, 0, NULL, 1, &ib);
			VkRenderingAttachmentInfo ca = {VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO, .imageView = view, .imageLayout = VK_IMAGE_LAYOUT_GENERAL,
			                                .loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR, .storeOp = VK_ATTACHMENT_STORE_OP_STORE};
			VkRenderingInfo ri = {VK_STRUCTURE_TYPE_RENDERING_INFO, .renderArea = sc, .layerCount = 1, .colorAttachmentCount = 1, .pColorAttachments = &ca};
			for (int i = 0; i < kDraws; i++) {
				if (i % (m == 2 ? 4 : kDraws) == 0) {
					if (i) {
						vkCmdEndRendering(cb);
						VkMemoryBarrier mb = {VK_STRUCTURE_TYPE_MEMORY_BARRIER, NULL, VK_ACCESS_MEMORY_WRITE_BIT, VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT};
						vkCmdPipelineBarrier(cb, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 1, &mb, 0, NULL, 0, NULL);
						ca.loadOp = VK_ATTACHMENT_LOAD_OP_LOAD;
					}
					vkCmdBeginRendering(cb, &ri);
					vkCmdBindPipeline(cb, VK_PIPELINE_BIND_POINT_GRAPHICS, p);
				}
				if (m || !i) {
					VkDeviceAddress pc[2] = {addr + 65536 + 512 * i, addr + 65536 + 512 * i + 256};
					VkDeviceSize off = 4096 + 128 * i;
					vkCmdPushConstants(cb, layout, VK_SHADER_STAGE_ALL, 0, 16, pc);
					vkCmdBindVertexBuffers(cb, 0, 1, &b, &off);
					vkCmdBindIndexBuffer(cb, b, 0, VK_INDEX_TYPE_UINT16);
				}
				vkCmdDrawIndexed(cb, 6, 1, 0, 0, 0);
			}
			vkCmdEndRendering(cb);
			CK(vkEndCommandBuffer(cb));
			uint64_t t1 = nowNs();
			VkSubmitInfo si = {VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = 1, .pCommandBuffers = &cb};
			CK(vkQueueSubmit(q, 1, &si, fence));
			CK(vkWaitForFences(dev, 1, &fence, 1, UINT64_MAX));
			CK(vkResetFences(dev, 1, &fence));
			if (r >= 0) v[r] = (double)(t1 - t0) / kDraws;
		}
		benchReport("vulkan", modes[m], v, rounds, kDraws, -1, 0);
	}
	free(v);
}
