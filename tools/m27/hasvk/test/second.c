/* second: secondary command buffers with compute work: a short one, one longer than a batch buffer, one that is used twice at the
 * same time by two primaries, one that only calls barriers. Then the sums, unless NOCHIP=1: there only the kernel's (or the
 * stand-in's) yes to every batch counts. 0: right. SPDX-License-Identifier: MIT */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <vulkan/vulkan.h>
#include "second.inc"
#define CK(x) do { VkResult r_ = (x); if (r_) { fprintf(stderr, "second: %s = %d\n", #x, r_); exit(3); } } while (0)
#define S(t) .sType = VK_STRUCTURE_TYPE_##t
enum { LONG = 3000, PLACES = 4 };
static VkDevice d; static VkPipelineLayout pl; static VkPipeline pi; static VkDescriptorSet ds; static VkCommandPool pool;
static VkCommandBuffer begin(VkCommandBufferLevel l, VkCommandBufferUsageFlags f)
{
	VkCommandBufferAllocateInfo a = {S(COMMAND_BUFFER_ALLOCATE_INFO), .commandPool = pool, .level = l, .commandBufferCount = 1};
	VkCommandBufferInheritanceInfo h = {S(COMMAND_BUFFER_INHERITANCE_INFO)};
	VkCommandBufferBeginInfo b = {S(COMMAND_BUFFER_BEGIN_INFO), .flags = f, .pInheritanceInfo = &h}; VkCommandBuffer c;
	CK(vkAllocateCommandBuffers(d, &a, &c)); CK(vkBeginCommandBuffer(c, &b)); return c;
}
static void work(VkCommandBuffer c, uint32_t place, uint32_t add, int times)
{
	VkMemoryBarrier m = {S(MEMORY_BARRIER), .srcAccessMask = VK_ACCESS_SHADER_WRITE_BIT, .dstAccessMask = VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT};
	const uint32_t p[2] = {place, add};
	vkCmdBindPipeline(c, VK_PIPELINE_BIND_POINT_COMPUTE, pi); vkCmdBindDescriptorSets(c, VK_PIPELINE_BIND_POINT_COMPUTE, pl, 0, 1, &ds, 0, 0);
	while (times--) {
		vkCmdPushConstants(c, pl, VK_SHADER_STAGE_COMPUTE_BIT, 0, 8, p); vkCmdDispatch(c, 1, 1, 1);
		vkCmdPipelineBarrier(c, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, 0, 1, &m, 0, 0, 0, 0);
	}
}
int main(void)
{
	VkApplicationInfo ai = {S(APPLICATION_INFO), .apiVersion = VK_API_VERSION_1_1}; VkInstanceCreateInfo ic = {S(INSTANCE_CREATE_INFO), .pApplicationInfo = &ai};
	VkInstance in; CK(vkCreateInstance(&ic, 0, &in)); uint32_t one = 1; VkPhysicalDevice pd; if (vkEnumeratePhysicalDevices(in, &one, &pd) < 0 || !one) { fprintf(stderr, "second: no device\n"); return 2; }
	VkPhysicalDeviceProperties pp; vkGetPhysicalDeviceProperties(pd, &pp); printf("%s\n", pp.deviceName);
	float pr = 1; VkDeviceQueueCreateInfo qc = {S(DEVICE_QUEUE_CREATE_INFO), .queueCount = 1, .pQueuePriorities = &pr};
	VkDeviceCreateInfo dc = {S(DEVICE_CREATE_INFO), .queueCreateInfoCount = 1, .pQueueCreateInfos = &qc}; CK(vkCreateDevice(pd, &dc, 0, &d)); VkQueue q; vkGetDeviceQueue(d, 0, 0, &q);
	VkBufferCreateInfo bc = {S(BUFFER_CREATE_INFO), .size = PLACES * 128, .usage = VK_BUFFER_USAGE_STORAGE_BUFFER_BIT}; VkBuffer b; CK(vkCreateBuffer(d, &bc, 0, &b));
	VkMemoryRequirements r; vkGetBufferMemoryRequirements(d, b, &r); VkPhysicalDeviceMemoryProperties mp; vkGetPhysicalDeviceMemoryProperties(pd, &mp);
	const uint32_t want = VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT; VkMemoryAllocateInfo ma = {S(MEMORY_ALLOCATE_INFO), .allocationSize = r.size};
	while (!(r.memoryTypeBits >> ma.memoryTypeIndex & 1) || (mp.memoryTypes[ma.memoryTypeIndex].propertyFlags & want) != want) ma.memoryTypeIndex++;
	VkDeviceMemory m; uint32_t *w; CK(vkAllocateMemory(d, &ma, 0, &m)); CK(vkBindBufferMemory(d, b, m, 0)); CK(vkMapMemory(d, m, 0, VK_WHOLE_SIZE, 0, (void **)&w));
	for (int i = 0; i < PLACES * 32; i++) w[i] = 0;
	VkDescriptorSetLayoutBinding lb = {0, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 1, VK_SHADER_STAGE_COMPUTE_BIT, 0}; VkDescriptorSetLayoutCreateInfo lc = {S(DESCRIPTOR_SET_LAYOUT_CREATE_INFO), .bindingCount = 1, .pBindings = &lb};
	VkDescriptorSetLayout sl; CK(vkCreateDescriptorSetLayout(d, &lc, 0, &sl)); VkDescriptorPoolSize ps = {VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 1};
	VkDescriptorPoolCreateInfo dp = {S(DESCRIPTOR_POOL_CREATE_INFO), .maxSets = 1, .poolSizeCount = 1, .pPoolSizes = &ps}; VkDescriptorPool dpool; CK(vkCreateDescriptorPool(d, &dp, 0, &dpool));
	VkDescriptorSetAllocateInfo da = {S(DESCRIPTOR_SET_ALLOCATE_INFO), .descriptorPool = dpool, .descriptorSetCount = 1, .pSetLayouts = &sl}; CK(vkAllocateDescriptorSets(d, &da, &ds));
	VkDescriptorBufferInfo bi = {b, 0, VK_WHOLE_SIZE}; VkWriteDescriptorSet wr = {S(WRITE_DESCRIPTOR_SET), .dstSet = ds, .descriptorCount = 1, .descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, .pBufferInfo = &bi};
	vkUpdateDescriptorSets(d, 1, &wr, 0, 0);
	VkPushConstantRange pc = {VK_SHADER_STAGE_COMPUTE_BIT, 0, 8}; VkPipelineLayoutCreateInfo pc2 = {S(PIPELINE_LAYOUT_CREATE_INFO), .setLayoutCount = 1, .pSetLayouts = &sl, .pushConstantRangeCount = 1, .pPushConstantRanges = &pc};
	CK(vkCreatePipelineLayout(d, &pc2, 0, &pl)); VkShaderModuleCreateInfo sm = {S(SHADER_MODULE_CREATE_INFO), .codeSize = sizeof code, .pCode = code}; VkShaderModule mod; CK(vkCreateShaderModule(d, &sm, 0, &mod));
	VkComputePipelineCreateInfo cp = {S(COMPUTE_PIPELINE_CREATE_INFO), .stage = {S(PIPELINE_SHADER_STAGE_CREATE_INFO), .stage = VK_SHADER_STAGE_COMPUTE_BIT, .module = mod, .pName = "main"}, .layout = pl}; CK(vkCreateComputePipelines(d, 0, 1, &cp, 0, &pi));
	VkCommandPoolCreateInfo cc = {S(COMMAND_POOL_CREATE_INFO)}; CK(vkCreateCommandPool(d, &cc, 0, &pool));

	const VkCommandBufferUsageFlags twice = VK_COMMAND_BUFFER_USAGE_SIMULTANEOUS_USE_BIT;
	VkCommandBuffer s[4]; const struct { uint32_t add; int times; } job[4] = {{5, 1}, {1, LONG}, {7, 2}, {0, 0}};
	for (int i = 0; i < 4; i++) { s[i] = begin(VK_COMMAND_BUFFER_LEVEL_SECONDARY, i == 2 ? twice : 0); work(s[i], i, job[i].add, job[i].times); CK(vkEndCommandBuffer(s[i])); }
	VkCommandBuffer p[2]; for (int i = 0; i < 2; i++) p[i] = begin(VK_COMMAND_BUFFER_LEVEL_PRIMARY, 0);
	vkCmdExecuteCommands(p[0], 3, s); vkCmdExecuteCommands(p[0], 1, &s[2]); work(p[0], 3, 9, 1); vkCmdExecuteCommands(p[0], 1, &s[3]);       // the third one runs twice here
	work(p[1], 3, 4, 1); vkCmdExecuteCommands(p[1], 1, &s[2]); for (int i = 0; i < 2; i++) CK(vkEndCommandBuffer(p[i]));                     // and once more in the other primary
	VkSubmitInfo si = {S(SUBMIT_INFO), .commandBufferCount = 1}; for (int i = 0; i < 2; i++) { si.pCommandBuffers = &p[i]; CK(vkQueueSubmit(q, 1, &si, 0)); }
	CK(vkQueueWaitIdle(q));
	if (getenv("NOCHIP")) { printf("second: taken, nothing computed\n"); return 0; }
	int bad = 0; const uint32_t sum[PLACES][2] = {{5, 1}, {LONG, LONG}, {42, 6}, {13, 2}};         // of the adds, of the (31 - i)s
	for (int k = 0; k < PLACES; k++) for (uint32_t i = 0; i < 32; i++) if (w[k * 32 + i] != sum[k][0] + sum[k][1] * (31 - i)) { if (!bad++) printf("place %d, %u: %u, want %u\n", k, i, w[k * 32 + i], sum[k][0] + sum[k][1] * (31 - i)); }
	printf("second: %d wrong\n", bad); return bad != 0;
}
