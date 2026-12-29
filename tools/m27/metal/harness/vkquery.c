// vkquery.c: does a Vulkan driver lose results of occlusion queries? Every span counts another number of samples, so a wrong result also
// says whose it is, and the picture says whether the span was drawn: "0, want 594, painted 594" = drawn, but the card counted nothing.
// Written for the vmsvga driver (r2test's visibility case lost a result now and then on the simulated card); works with any.
// usage: vkquery DRIVER.dylib [ROUNDS] [CASES, e.g. 01]     VKQ_INSIDE=1: no span is outside     clang -O2 -I MESA/include vkquery.c -o vkquery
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
	X(vkBeginCommandBuffer) X(vkEndCommandBuffer) X(vkCreateFence) X(vkQueueSubmit) X(vkWaitForFences) X(vkResetFences) X(vkMapMemory) \
	X(vkGetPhysicalDeviceMemoryProperties) X(vkCreateImageView) X(vkCreateRenderPass) X(vkCreateFramebuffer) X(vkCreateShaderModule) \
	X(vkCreatePipelineLayout) X(vkCreateGraphicsPipelines) X(vkCreateQueryPool) X(vkDestroyQueryPool) X(vkResetQueryPool) X(vkCmdResetQueryPool) \
	X(vkCmdBeginQuery) X(vkCmdEndQuery) X(vkCmdCopyQueryPoolResults) X(vkCmdBeginRenderPass) X(vkCmdEndRenderPass) X(vkCmdBindPipeline) \
	X(vkCmdSetScissor) X(vkCmdPushConstants) X(vkCmdDraw) X(vkCmdPipelineBarrier) X(vkCmdCopyImageToBuffer)
#define X(n) static PFN_##n n;
FUNCTIONS(X)
#undef X

// #version 450: layout(push_constant) uniform P { float x; }; void main() { vec2 p = vec2((gl_VertexIndex << 1) & 2, gl_VertexIndex & 2);
// gl_Position = vec4(p * 2.0 - 1.0 + vec2(x, 0), 0.5, 1); }  and a fragment shader that writes (1, 0, 1, 1)
static const uint32_t vert[] = {
	0x07230203, 0x00010000, 0x0008000b, 0x00000034, 0x00000000, 0x00020011, 0x00000001, 0x0006000b, 0x00000001, 0x4c534c47, 0x6474732e, 0x3035342e, 0x00000000, 0x0003000e,
	0x00000000, 0x00000001, 0x0007000f, 0x00000000, 0x00000004, 0x6e69616d, 0x00000000, 0x0000000c, 0x0000001d, 0x00030003, 0x00000002, 0x000001c2, 0x00040005, 0x00000004,
	0x6e69616d, 0x00000000, 0x00030005, 0x00000009, 0x00000070, 0x00060005, 0x0000000c, 0x565f6c67, 0x65747265, 0x646e4978, 0x00007865, 0x00060005, 0x0000001b, 0x505f6c67,
	0x65567265, 0x78657472, 0x00000000, 0x00060006, 0x0000001b, 0x00000000, 0x505f6c67, 0x7469736f, 0x006e6f69, 0x00070006, 0x0000001b, 0x00000001, 0x505f6c67, 0x746e696f,
	0x657a6953, 0x00000000, 0x00070006, 0x0000001b, 0x00000002, 0x435f6c67, 0x4470696c, 0x61747369, 0x0065636e, 0x00070006, 0x0000001b, 0x00000003, 0x435f6c67, 0x446c6c75,
	0x61747369, 0x0065636e, 0x00030005, 0x0000001d, 0x00000000, 0x00030005, 0x00000025, 0x00000050, 0x00040006, 0x00000025, 0x00000000, 0x00000078, 0x00030005, 0x00000027,
	0x00000000, 0x00040047, 0x0000000c, 0x0000000b, 0x0000002a, 0x00030047, 0x0000001b, 0x00000002, 0x00050048, 0x0000001b, 0x00000000, 0x0000000b, 0x00000000, 0x00050048,
	0x0000001b, 0x00000001, 0x0000000b, 0x00000001, 0x00050048, 0x0000001b, 0x00000002, 0x0000000b, 0x00000003, 0x00050048, 0x0000001b, 0x00000003, 0x0000000b, 0x00000004,
	0x00030047, 0x00000025, 0x00000002, 0x00050048, 0x00000025, 0x00000000, 0x00000023, 0x00000000, 0x00020013, 0x00000002, 0x00030021, 0x00000003, 0x00000002, 0x00030016,
	0x00000006, 0x00000020, 0x00040017, 0x00000007, 0x00000006, 0x00000002, 0x00040020, 0x00000008, 0x00000007, 0x00000007, 0x00040015, 0x0000000a, 0x00000020, 0x00000001,
	0x00040020, 0x0000000b, 0x00000001, 0x0000000a, 0x0004003b, 0x0000000b, 0x0000000c, 0x00000001, 0x0004002b, 0x0000000a, 0x0000000e, 0x00000001, 0x0004002b, 0x0000000a,
	0x00000010, 0x00000002, 0x00040017, 0x00000017, 0x00000006, 0x00000004, 0x00040015, 0x00000018, 0x00000020, 0x00000000, 0x0004002b, 0x00000018, 0x00000019, 0x00000001,
	0x0004001c, 0x0000001a, 0x00000006, 0x00000019, 0x0006001e, 0x0000001b, 0x00000017, 0x00000006, 0x0000001a, 0x0000001a, 0x00040020, 0x0000001c, 0x00000003, 0x0000001b,
	0x0004003b, 0x0000001c, 0x0000001d, 0x00000003, 0x0004002b, 0x0000000a, 0x0000001e, 0x00000000, 0x0004002b, 0x00000006, 0x00000020, 0x40000000, 0x0004002b, 0x00000006,
	0x00000022, 0x3f800000, 0x0003001e, 0x00000025, 0x00000006, 0x00040020, 0x00000026, 0x00000009, 0x00000025, 0x0004003b, 0x00000026, 0x00000027, 0x00000009, 0x00040020,
	0x00000028, 0x00000009, 0x00000006, 0x0004002b, 0x00000006, 0x0000002b, 0x00000000, 0x0004002b, 0x00000006, 0x0000002e, 0x3f000000, 0x00040020, 0x00000032, 0x00000003,
	0x00000017, 0x00050036, 0x00000002, 0x00000004, 0x00000000, 0x00000003, 0x000200f8, 0x00000005, 0x0004003b, 0x00000008, 0x00000009, 0x00000007, 0x0004003d, 0x0000000a,
	0x0000000d, 0x0000000c, 0x000500c4, 0x0000000a, 0x0000000f, 0x0000000d, 0x0000000e, 0x000500c7, 0x0000000a, 0x00000011, 0x0000000f, 0x00000010, 0x0004006f, 0x00000006,
	0x00000012, 0x00000011, 0x0004003d, 0x0000000a, 0x00000013, 0x0000000c, 0x000500c7, 0x0000000a, 0x00000014, 0x00000013, 0x00000010, 0x0004006f, 0x00000006, 0x00000015,
	0x00000014, 0x00050050, 0x00000007, 0x00000016, 0x00000012, 0x00000015, 0x0003003e, 0x00000009, 0x00000016, 0x0004003d, 0x00000007, 0x0000001f, 0x00000009, 0x0005008e,
	0x00000007, 0x00000021, 0x0000001f, 0x00000020, 0x00050050, 0x00000007, 0x00000023, 0x00000022, 0x00000022, 0x00050083, 0x00000007, 0x00000024, 0x00000021, 0x00000023,
	0x00050041, 0x00000028, 0x00000029, 0x00000027, 0x0000001e, 0x0004003d, 0x00000006, 0x0000002a, 0x00000029, 0x00050050, 0x00000007, 0x0000002c, 0x0000002a, 0x0000002b,
	0x00050081, 0x00000007, 0x0000002d, 0x00000024, 0x0000002c, 0x00050051, 0x00000006, 0x0000002f, 0x0000002d, 0x00000000, 0x00050051, 0x00000006, 0x00000030, 0x0000002d,
	0x00000001, 0x00070050, 0x00000017, 0x00000031, 0x0000002f, 0x00000030, 0x0000002e, 0x00000022, 0x00050041, 0x00000032, 0x00000033, 0x0000001d, 0x0000001e, 0x0003003e,
	0x00000033, 0x00000031, 0x000100fd, 0x00010038};
static const uint32_t frag[] = {
	0x07230203, 0x00010000, 0x0008000b, 0x0000000d, 0x00000000, 0x00020011, 0x00000001, 0x0006000b, 0x00000001, 0x4c534c47, 0x6474732e, 0x3035342e, 0x00000000, 0x0003000e,
	0x00000000, 0x00000001, 0x0006000f, 0x00000004, 0x00000004, 0x6e69616d, 0x00000000, 0x00000009, 0x00030010, 0x00000004, 0x00000007, 0x00030003, 0x00000002, 0x000001c2,
	0x00040005, 0x00000004, 0x6e69616d, 0x00000000, 0x00030005, 0x00000009, 0x00000063, 0x00040047, 0x00000009, 0x0000001e, 0x00000000, 0x00020013, 0x00000002, 0x00030021,
	0x00000003, 0x00000002, 0x00030016, 0x00000006, 0x00000020, 0x00040017, 0x00000007, 0x00000006, 0x00000004, 0x00040020, 0x00000008, 0x00000003, 0x00000007, 0x0004003b,
	0x00000008, 0x00000009, 0x00000003, 0x0004002b, 0x00000006, 0x0000000a, 0x3f800000, 0x0004002b, 0x00000006, 0x0000000b, 0x00000000, 0x0007002c, 0x00000007, 0x0000000c,
	0x0000000a, 0x0000000b, 0x0000000a, 0x0000000a, 0x00050036, 0x00000002, 0x00000004, 0x00000000, 0x00000003, 0x000200f8, 0x00000005, 0x0003003e, 0x00000009, 0x0000000c,
	0x000100fd, 0x00010038};

enum { K = 8, Q = 4, W = 64, H = 64 }; // submits under way, spans in each
static VkDevice dev;
static VkQueue queue;
static VkCommandBuffer cb[K];
static VkFence fence[K];
static VkQueryPool pool[K], keep;
static VkBuffer out;
static VkImage img;
static uint64_t *res;
static uint32_t *picture; // of each submit, after its results
static VkRenderPass pass;
static VkFramebuffer fb;
static VkPipeline paint;
static VkPipelineLayout layout;
static unsigned serial;
static int allInside; // VKQ_INSIDE=1: no span is outside, so every draw has the same constants

static void die(const char *what) { printf("VOID: %s\n", what); exit(4); }
static double ms(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1e3 + t.tv_nsec / 1e6; }
static VkQueryPool newPool(void)
{
	VkQueryPool p;
	VkQueryPoolCreateInfo qi = {VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO, .queryType = VK_QUERY_TYPE_OCCLUSION, .queryCount = K * Q};
	if (vkCreateQueryPool(dev, &qi, 0, &p)) die("no query pool");
	return p;
}
// samples the span counts: 1 to 16 wide (each span has its own stripe of the picture), 1 to 63 high, another number than its neighbours';
// every fourth span's triangle is outside: 0
static void size(unsigned n, unsigned *w, unsigned *h) { *w = n * 7 % (W / Q) + 1, *h = n * 13 % 63 + 1; }
static uint64_t want(unsigned n) { unsigned w, h; size(n, &w, &h); return n % Q == 1 && !allInside ? 0 : w * h; }

enum { NEWPOOL, HOSTRESET, CMDRESET, CASES };
static const char *const names[] = {"a new pool for each pass (as the Metal layer does)", "one pool, reset by the program after the wait", "one pool, reset by the commands, 8 passes under way"};

static void record(int k, unsigned n, int how, VkQueryPool p, unsigned first)
{
	VkCommandBufferBeginInfo bi = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};
	vkBeginCommandBuffer(cb[k], &bi);
	if (how == CMDRESET) vkCmdResetQueryPool(cb[k], p, first, Q);
	const VkClearValue c = {0};
	VkRenderPassBeginInfo ri = {VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO, .renderPass = pass, .framebuffer = fb, .renderArea = {{0, 0}, {W, H}}, .clearValueCount = 1, .pClearValues = &c};
	vkCmdBeginRenderPass(cb[k], &ri, VK_SUBPASS_CONTENTS_INLINE);
	vkCmdBindPipeline(cb[k], VK_PIPELINE_BIND_POINT_GRAPHICS, paint);
	for (unsigned q = 0; q < Q; q++) {
		VkRect2D s = {0};
		const float x = q == 1 && !allInside ? 10 : 0;
		size(n + q, &s.extent.width, &s.extent.height);
		s.offset.x = q * W / Q;
		vkCmdSetScissor(cb[k], 0, 1, &s);
		vkCmdPushConstants(cb[k], layout, VK_SHADER_STAGE_VERTEX_BIT, 0, 4, &x);
		vkCmdBeginQuery(cb[k], p, first + q, VK_QUERY_CONTROL_PRECISE_BIT);
		vkCmdDraw(cb[k], 3, 1, 0, 0);
		vkCmdEndQuery(cb[k], p, first + q);
	}
	vkCmdEndRenderPass(cb[k]);
	vkCmdCopyQueryPoolResults(cb[k], p, first, Q, out, k * Q * 8, 8, VK_QUERY_RESULT_64_BIT | VK_QUERY_RESULT_WAIT_BIT);
	VkBufferImageCopy ic = {.bufferOffset = K * Q * 8 + k * W * H * 4, .imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1}, .imageExtent = {W, H, 1}};
	vkCmdCopyImageToBuffer(cb[k], img, VK_IMAGE_LAYOUT_GENERAL, out, 1, &ic);
	VkMemoryBarrier b = {VK_STRUCTURE_TYPE_MEMORY_BARRIER, .srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT, .dstAccessMask = VK_ACCESS_HOST_READ_BIT};
	vkCmdPipelineBarrier(cb[k], VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_HOST_BIT, 0, 1, &b, 0, 0, 0, 0);
	vkEndCommandBuffer(cb[k]);
}

static int shown;
static int check(int k, unsigned n, int how, int round)
{
	int bad = 0;
	for (unsigned q = 0; q < Q; q++) {
		const uint64_t got = res[k * Q + q];
		if (got == want(n + q)) continue;
		bad++;
		if (shown++ >= 24) continue;
		unsigned painted = 0;
		for (unsigned i = 0; i < W * H; i++) painted += i % W / (W / Q) == q && picture[k * W * H + i];
		printf("   case %d round %d span %u: %llu, want %llu, painted %u", how, round, q, (unsigned long long)got, (unsigned long long)want(n + q), painted);
		for (unsigned back = 1; got && back <= 4 * K * Q && back <= n + q; back++)
			if (want(n + q - back) == got) { printf(" (that is the span %u before)", back); break; }
		printf("\n");
	}
	return bad;
}

int main(int argc, char **argv)
{
	void *h = argc > 1 ? dlopen(argv[1], RTLD_NOW) : 0;
	PFN_vkGetInstanceProcAddr get = h ? (void *)dlsym(h, "vk_icdGetInstanceProcAddr") : 0;
	if (!get) die("no driver");
	const int N = argc > 2 ? atoi(argv[2]) : 200;
	const char *which = argc > 3 ? argv[3] : "012";
	VkInstance inst;
	VkApplicationInfo ai = {VK_STRUCTURE_TYPE_APPLICATION_INFO, .apiVersion = VK_API_VERSION_1_2};
	VkInstanceCreateInfo ii = {VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .pApplicationInfo = &ai};
	if (((PFN_vkCreateInstance)get(0, "vkCreateInstance"))(&ii, 0, &inst)) die("no instance");
#define X(n) if (!(n = (void *)get(inst, #n))) die(#n);
	FUNCTIONS(X)
#undef X
	allInside = getenv("VKQ_INSIDE") != 0;
	uint32_t n = 1;
	VkPhysicalDevice card;
	if (vkEnumeratePhysicalDevices(inst, &n, &card) < 0 || !n) die("no card");
	const float one = 1;
	VkPhysicalDeviceFeatures f = {.occlusionQueryPrecise = 1};
	VkPhysicalDeviceVulkan12Features f12 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES, .hostQueryReset = 1};
	VkDeviceQueueCreateInfo qi = {VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, .queueCount = 1, .pQueuePriorities = &one};
	VkDeviceCreateInfo di = {VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, .pNext = &f12, .queueCreateInfoCount = 1, .pQueueCreateInfos = &qi, .pEnabledFeatures = &f};
	if (vkCreateDevice(card, &di, 0, &dev)) die("no device");
	vkGetDeviceQueue(dev, 0, 0, &queue);
	VkCommandPool cp;
	VkCommandPoolCreateInfo pi = {VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO, .flags = VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT};
	vkCreateCommandPool(dev, &pi, 0, &cp);
	VkCommandBufferAllocateInfo ca = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, .commandPool = cp, .commandBufferCount = K};
	vkAllocateCommandBuffers(dev, &ca, cb);
	for (int k = 0; k < K; k++) vkCreateFence(dev, &(VkFenceCreateInfo){VK_STRUCTURE_TYPE_FENCE_CREATE_INFO}, 0, &fence[k]);

	VkBufferCreateInfo bi = {VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .size = K * Q * 8 + K * W * H * 4, .usage = VK_BUFFER_USAGE_TRANSFER_DST_BIT};
	if (vkCreateBuffer(dev, &bi, 0, &out)) die("no buffer");
	VkMemoryRequirements r;
	vkGetBufferMemoryRequirements(dev, out, &r);
	VkPhysicalDeviceMemoryProperties mp;
	vkGetPhysicalDeviceMemoryProperties(card, &mp);
	VkMemoryAllocateInfo ma = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, .allocationSize = r.size};
	for (uint32_t i = 0; i < mp.memoryTypeCount; i++)
		if (mp.memoryTypes[i].propertyFlags & VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT && r.memoryTypeBits >> i & 1) ma.memoryTypeIndex = i;
	VkDeviceMemory m;
	if (vkAllocateMemory(dev, &ma, 0, &m) || vkBindBufferMemory(dev, out, m, 0) || vkMapMemory(dev, m, 0, VK_WHOLE_SIZE, 0, (void **)&res)) die("no memory");
	picture = (uint32_t *)(res + K * Q);

	VkImageCreateInfo ic = {VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .imageType = VK_IMAGE_TYPE_2D, .format = VK_FORMAT_B8G8R8A8_UNORM, .extent = {W, H, 1}, .mipLevels = 1,
		.arrayLayers = 1, .samples = 1, .usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT};
	if (vkCreateImage(dev, &ic, 0, &img)) die("no image");
	vkGetImageMemoryRequirements(dev, img, &r);
	ma.allocationSize = r.size, ma.memoryTypeIndex = 0;
	while (!(r.memoryTypeBits >> ma.memoryTypeIndex & 1)) ma.memoryTypeIndex++;
	if (vkAllocateMemory(dev, &ma, 0, &m) || vkBindImageMemory(dev, img, m, 0)) die("no image memory");
	VkImageView view;
	VkImageViewCreateInfo vi = {VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO, .image = img, .viewType = VK_IMAGE_VIEW_TYPE_2D, .format = ic.format, .subresourceRange = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1}};
	if (vkCreateImageView(dev, &vi, 0, &view)) die("no view");
	VkAttachmentDescription ad = {.format = ic.format, .samples = 1, .loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR, .storeOp = VK_ATTACHMENT_STORE_OP_STORE, .finalLayout = VK_IMAGE_LAYOUT_GENERAL};
	VkAttachmentReference ar = {0, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL};
	VkSubpassDescription sd = {.colorAttachmentCount = 1, .pColorAttachments = &ar};
	VkRenderPassCreateInfo rc = {VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO, .attachmentCount = 1, .pAttachments = &ad, .subpassCount = 1, .pSubpasses = &sd};
	if (vkCreateRenderPass(dev, &rc, 0, &pass)) die("no pass");
	VkFramebufferCreateInfo fi = {VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO, .renderPass = pass, .attachmentCount = 1, .pAttachments = &view, .width = W, .height = H, .layers = 1};
	if (vkCreateFramebuffer(dev, &fi, 0, &fb)) die("no framebuffer");
	VkPushConstantRange pr = {VK_SHADER_STAGE_VERTEX_BIT, 0, 4};
	VkPipelineLayoutCreateInfo li = {VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .pushConstantRangeCount = 1, .pPushConstantRanges = &pr};
	vkCreatePipelineLayout(dev, &li, 0, &layout);
	VkShaderModule vs, fs;
	vkCreateShaderModule(dev, &(VkShaderModuleCreateInfo){VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO, .codeSize = sizeof vert, .pCode = vert}, 0, &vs);
	vkCreateShaderModule(dev, &(VkShaderModuleCreateInfo){VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO, .codeSize = sizeof frag, .pCode = frag}, 0, &fs);
	VkPipelineShaderStageCreateInfo ss[] = {{VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_VERTEX_BIT, .module = vs, .pName = "main"},
		{VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_FRAGMENT_BIT, .module = fs, .pName = "main"}};
	VkPipelineVertexInputStateCreateInfo vin = {VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO};
	VkPipelineInputAssemblyStateCreateInfo ia = {VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO, .topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST};
	VkViewport vp = {0, 0, W, H, 0, 1};
	VkPipelineViewportStateCreateInfo vps = {VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO, .viewportCount = 1, .pViewports = &vp, .scissorCount = 1};
	VkPipelineRasterizationStateCreateInfo rs = {VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO, .lineWidth = 1};
	VkPipelineMultisampleStateCreateInfo mss = {VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO, .rasterizationSamples = 1};
	VkPipelineColorBlendAttachmentState ba = {.colorWriteMask = 15};
	VkPipelineColorBlendStateCreateInfo bs = {VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO, .attachmentCount = 1, .pAttachments = &ba};
	const VkDynamicState dyn = VK_DYNAMIC_STATE_SCISSOR;
	VkPipelineDynamicStateCreateInfo ds = {VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO, .dynamicStateCount = 1, .pDynamicStates = &dyn};
	VkGraphicsPipelineCreateInfo gp = {VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO, .stageCount = 2, .pStages = ss, .pVertexInputState = &vin, .pInputAssemblyState = &ia,
		.pViewportState = &vps, .pRasterizationState = &rs, .pMultisampleState = &mss, .pColorBlendState = &bs, .pDynamicState = &ds, .layout = layout, .renderPass = pass};
	if (vkCreateGraphicsPipelines(dev, 0, 1, &gp, 0, &paint)) die("no pipeline");

	int failed = 0;
	keep = newPool();
	for (int how = 0; how < CASES; how++) {
		if (!strchr(which, '0' + how)) continue;
		const int under = how == CMDRESET ? K : 1;
		int bad = 0;
		const double t0 = ms();
		for (int i = 0; i < N; i++) {
			unsigned at[K];
			memset(res, 0xee, K * Q * 8);
			for (int k = 0; k < under; k++, serial += Q) {
				at[k] = serial;
				VkQueryPool p = keep;
				if (how == NEWPOOL) p = pool[k] = newPool();
				if (how != CMDRESET) vkResetQueryPool(dev, p, 0, K * Q);
				record(k, serial, how, p, how == CMDRESET ? k % 2 * Q : 0); // two places in turn, so the card may still be busy with the last user
				VkSubmitInfo si = {VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = 1, .pCommandBuffers = &cb[k]};
				if (vkQueueSubmit(queue, 1, &si, fence[k])) die("submit refused");
			}
			for (int k = 0; k < under; k++) {
				vkWaitForFences(dev, 1, &fence[k], 1, ~0ull), vkResetFences(dev, 1, &fence[k]);
				bad += check(k, at[k], how, i);
				if (how == NEWPOOL) vkDestroyQueryPool(dev, pool[k], 0);
			}
		}
		printf("%-60s %s, wrong %d of %d, %.2f ms a pass\n", names[how], bad ? "FAIL" : "ok", bad, N * under * Q, (ms() - t0) / N / under);
		failed += !!bad;
		fflush(stdout);
	}
	printf("%s\n", failed ? "NOT GOOD" : "all good");
	fflush(stdout);
	_exit(failed != 0);
}
