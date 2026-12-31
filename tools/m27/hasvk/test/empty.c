/* empty: dispatches without groups (CTS: compute.pipeline.basic.empty_workgroup_*), and what a program sees when the kernel refuses a batch.
 *   empty zero              every way to say "no groups" is taken: vkCmdDispatch, vkCmdDispatchBase, vkCmdDispatchIndirect, with 0 in each place
 *   empty between           the same between two real jobs in one command buffer: the job before and the job after it must be done, once each
 *   empty lost [HOW]        the first job is refused (stand-in: HSW_REFUSE=2; job 1 is the one that sets up the device): the submit or the wait must say VK_ERROR_DEVICE_LOST, and everything ends.
 *                           HOW: fence, idle, sem (a second thread already waits for a value the job should bring), thread (Mesa
 *                           sends the jobs from its own thread; the fence is that of the job after the refused one)
 * NOCHIP=1: nothing is computed, so only the yes to each batch counts. 0: right, 1: wrong, 4: still waiting after 10 s.
 * SPDX-License-Identifier: MIT */
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <signal.h>
#include <stdbool.h>
#include <vulkan/vulkan.h>
#include "empty.inc"
#define CK(x) do { VkResult r_ = (x); if (r_) { fprintf(stderr, "empty: %s = %d\n", #x, r_); exit(3); } } while (0)
#define S(t) .sType = VK_STRUCTURE_TYPE_##t
static VkDevice d; static VkQueue q; static VkPipelineLayout pl; static VkPipeline pi; static VkDescriptorSet ds; static VkCommandPool pool; static VkBuffer b, ib; static uint32_t *w, *iw;
static const char *volatile at = "start";
static void late(int s) { (void)s; char t[128]; int n = snprintf(t, sizeof t, "empty: STILL WAITING in %s\n", at); (void)!write(2, t, n); _exit(4); }
#define AT(x) (at = #x, x)
static VkBuffer buffer(VkPhysicalDevice pd, VkBufferUsageFlags u, uint32_t **to)
{
	VkBufferCreateInfo bc = {S(BUFFER_CREATE_INFO), .size = 4096, .usage = u}; VkBuffer b; CK(vkCreateBuffer(d, &bc, 0, &b));
	VkMemoryRequirements r; vkGetBufferMemoryRequirements(d, b, &r); VkPhysicalDeviceMemoryProperties mp; vkGetPhysicalDeviceMemoryProperties(pd, &mp);
	const uint32_t want = VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT; VkMemoryAllocateInfo ma = {S(MEMORY_ALLOCATE_INFO), .allocationSize = r.size};
	while (!(r.memoryTypeBits >> ma.memoryTypeIndex & 1) || (mp.memoryTypes[ma.memoryTypeIndex].propertyFlags & want) != want) ma.memoryTypeIndex++;
	VkDeviceMemory m; CK(vkAllocateMemory(d, &ma, 0, &m)); CK(vkBindBufferMemory(d, b, m, 0)); CK(vkMapMemory(d, m, 0, VK_WHOLE_SIZE, 0, (void **)to)); memset(*to, 0, 4096); return b;
}
enum { DIRECT, BASE, INDIRECT };
static VkCommandBuffer begin(void)
{
	VkCommandBufferAllocateInfo a = {S(COMMAND_BUFFER_ALLOCATE_INFO), .commandPool = pool, .level = VK_COMMAND_BUFFER_LEVEL_PRIMARY, .commandBufferCount = 1}; VkCommandBufferBeginInfo bi = {S(COMMAND_BUFFER_BEGIN_INFO)}; VkCommandBuffer c;
	CK(vkAllocateCommandBuffers(d, &a, &c)); CK(vkBeginCommandBuffer(c, &bi));
	vkCmdBindPipeline(c, VK_PIPELINE_BIND_POINT_COMPUTE, pi); vkCmdBindDescriptorSets(c, VK_PIPELINE_BIND_POINT_COMPUTE, pl, 0, 1, &ds, 0, 0); return c;
}
static void one(VkCommandBuffer c, int how, const uint32_t *n, int k)
{
	if (how == DIRECT) vkCmdDispatch(c, n[0], n[1], n[2]);
	else if (how == BASE) vkCmdDispatchBase(c, 0, 0, 0, n[0], n[1], n[2]);
	else { memcpy(iw + 4 * k, n, 12); vkCmdDispatchIndirect(c, ib, 16 * k); }
}
static VkCommandBuffer dispatch(int how, const uint32_t *n, int k) { VkCommandBuffer c = begin(); one(c, how, n, k); CK(vkEndCommandBuffer(c)); return c; }
// group 4, the one under test, group 5: each group counts in a place of its own
static VkCommandBuffer between(int how, const uint32_t *n, int k)
{
	VkCommandBuffer c = begin(); VkMemoryBarrier mb = {S(MEMORY_BARRIER), .srcAccessMask = VK_ACCESS_SHADER_WRITE_BIT, .dstAccessMask = VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT};
	for (int j = 0; j < 3; j++) {
		if (j) vkCmdPipelineBarrier(c, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, 0, 1, &mb, 0, 0, 0, 0);
		if (j == 1) one(c, how, n, k); else vkCmdDispatchBase(c, j ? 5 : 4, 0, 0, 1, 1, 1);
	}
	CK(vkEndCommandBuffer(c)); return c;
}
static VkSemaphore sem;
static VkResult semr = 1000;
static void *waiter(void *x) { (void)x; const uint64_t v = 2; VkSemaphoreWaitInfo wi = {S(SEMAPHORE_WAIT_INFO), .semaphoreCount = 1, .pSemaphores = &sem, .pValues = &v}; semr = vkWaitSemaphores(d, &wi, UINT64_MAX); return 0; }
int main(int argc, char **argv)
{
	const char *what = argc > 1 ? argv[1] : "zero", *how = argc > 2 ? argv[2] : "fence"; const int lost = !strcmp(what, "lost"), mid = !strcmp(what, "between");
	signal(SIGALRM, late); alarm(10);
	VkApplicationInfo ai = {S(APPLICATION_INFO), .apiVersion = VK_API_VERSION_1_2}; VkInstanceCreateInfo ic = {S(INSTANCE_CREATE_INFO), .pApplicationInfo = &ai};
	VkInstance in; CK(vkCreateInstance(&ic, 0, &in)); uint32_t one = 1; VkPhysicalDevice pd; if (vkEnumeratePhysicalDevices(in, &one, &pd) < 0 || !one) { fprintf(stderr, "empty: no device\n"); return 2; }
	VkPhysicalDeviceProperties pp; vkGetPhysicalDeviceProperties(pd, &pp); printf("%s\n", pp.deviceName);
	float pr = 1; VkDeviceQueueCreateInfo qc = {S(DEVICE_QUEUE_CREATE_INFO), .queueCount = 1, .pQueuePriorities = &pr};
	VkPhysicalDeviceVulkan12Features f12 = {S(PHYSICAL_DEVICE_VULKAN_1_2_FEATURES), .timelineSemaphore = VK_TRUE};
	VkDeviceCreateInfo dc = {S(DEVICE_CREATE_INFO), .pNext = &f12, .queueCreateInfoCount = 1, .pQueueCreateInfos = &qc}; CK(vkCreateDevice(pd, &dc, 0, &d)); vkGetDeviceQueue(d, 0, 0, &q);
	b = buffer(pd, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT, &w); ib = buffer(pd, VK_BUFFER_USAGE_INDIRECT_BUFFER_BIT, &iw);
	VkDescriptorSetLayoutBinding lb = {0, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 1, VK_SHADER_STAGE_COMPUTE_BIT, 0}; VkDescriptorSetLayoutCreateInfo lc = {S(DESCRIPTOR_SET_LAYOUT_CREATE_INFO), .bindingCount = 1, .pBindings = &lb};
	VkDescriptorSetLayout sl; CK(vkCreateDescriptorSetLayout(d, &lc, 0, &sl)); VkDescriptorPoolSize ps = {VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 1};
	VkDescriptorPoolCreateInfo dp = {S(DESCRIPTOR_POOL_CREATE_INFO), .maxSets = 1, .poolSizeCount = 1, .pPoolSizes = &ps}; VkDescriptorPool dpool; CK(vkCreateDescriptorPool(d, &dp, 0, &dpool));
	VkDescriptorSetAllocateInfo da = {S(DESCRIPTOR_SET_ALLOCATE_INFO), .descriptorPool = dpool, .descriptorSetCount = 1, .pSetLayouts = &sl}; CK(vkAllocateDescriptorSets(d, &da, &ds));
	VkDescriptorBufferInfo bi = {b, 0, VK_WHOLE_SIZE}; VkWriteDescriptorSet wr = {S(WRITE_DESCRIPTOR_SET), .dstSet = ds, .descriptorCount = 1, .descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, .pBufferInfo = &bi}; vkUpdateDescriptorSets(d, 1, &wr, 0, 0);
	VkPipelineLayoutCreateInfo pc2 = {S(PIPELINE_LAYOUT_CREATE_INFO), .setLayoutCount = 1, .pSetLayouts = &sl}; CK(vkCreatePipelineLayout(d, &pc2, 0, &pl));
	VkShaderModuleCreateInfo sm = {S(SHADER_MODULE_CREATE_INFO), .codeSize = sizeof code, .pCode = code}; VkShaderModule mod; CK(vkCreateShaderModule(d, &sm, 0, &mod));
	VkComputePipelineCreateInfo cp = {S(COMPUTE_PIPELINE_CREATE_INFO), .flags = VK_PIPELINE_CREATE_DISPATCH_BASE_BIT, .stage = {S(PIPELINE_SHADER_STAGE_CREATE_INFO), .stage = VK_SHADER_STAGE_COMPUTE_BIT, .module = mod, .pName = "main"}, .layout = pl}; CK(vkCreateComputePipelines(d, 0, 1, &cp, 0, &pi));
	VkCommandPoolCreateInfo cc = {S(COMMAND_POOL_CREATE_INFO)}; CK(vkCreateCommandPool(d, &cc, 0, &pool));
	VkFenceCreateInfo fc = {S(FENCE_CREATE_INFO)}; VkFence f; CK(vkCreateFence(d, &fc, 0, &f)); int bad = 0;
	if (!lost) {
		static const char *const name[3] = {"vkCmdDispatch", "vkCmdDispatchBase", "vkCmdDispatchIndirect"};
		static const uint32_t n[5][3] = {{0, 2, 3}, {2, 0, 3}, {2, 3, 0}, {0, 0, 0}, {1, 1, 1}};    // the last one shows that the others don't pass because nothing is ever sent
		for (int h = 0; h < 3; h++) for (int k = 0; k < 5; k++) {
			memset(w, 0, 64); VkCommandBuffer c = mid ? between(h, n[k], k) : dispatch(h, n[k], k); VkSubmitInfo si = {S(SUBMIT_INFO), .commandBufferCount = 1, .pCommandBuffers = &c};
			VkResult r = AT(vkQueueSubmit(q, 1, &si, f)); if (!r) r = AT(vkWaitForFences(d, 1, &f, VK_TRUE, UINT64_MAX));
			const bool ran = w[0] != 0, wrong = r || (!getenv("NOCHIP") && (ran != (k == 4) || (mid && (w[4] != 1 || w[5] != 1))));
			if (wrong) printf("%s(%u, %u, %u): %d, shader %s\n", name[h], n[k][0], n[k][1], n[k][2], r, ran ? "ran" : "did not run"); if (wrong && mid) printf("  the job before it %u, after it %u (1 is right)\n", w[4], w[5]); bad += wrong;
			if (r) { if (mid) printf("  both real jobs are lost with it\n"); printf("empty: lost, the rest can't be tried\n"); return 1; }
			CK(vkResetFences(d, 1, &f));
		}
		CK(vkDeviceWaitIdle(d)); vkDestroyDevice(d, 0); printf("empty %s: %d wrong\n", mid ? "between" : "zero", bad); return bad != 0;
	}
	const uint32_t n[3] = {1, 1, 1}; VkCommandBuffer c = dispatch(DIRECT, n, 0), c2 = dispatch(DIRECT, n, 0); const uint64_t v1 = 1, v2 = 2; pthread_t t; VkResult r[4];
	const bool other = !strcmp(how, "sem"), behind = !strcmp(how, "thread");
	VkSemaphoreTypeCreateInfo st = {S(SEMAPHORE_TYPE_CREATE_INFO), .semaphoreType = VK_SEMAPHORE_TYPE_TIMELINE}; VkSemaphoreCreateInfo sc = {S(SEMAPHORE_CREATE_INFO), .pNext = &st}; CK(vkCreateSemaphore(d, &sc, 0, &sem));
	VkTimelineSemaphoreSubmitInfo ts = {S(TIMELINE_SEMAPHORE_SUBMIT_INFO), .waitSemaphoreValueCount = behind, .pWaitSemaphoreValues = &v1, .signalSemaphoreValueCount = 1, .pSignalSemaphoreValues = &v2}; const VkPipelineStageFlags all = VK_PIPELINE_STAGE_ALL_COMMANDS_BIT;
	VkSubmitInfo si = {S(SUBMIT_INFO), .pNext = &ts, .waitSemaphoreCount = behind, .pWaitSemaphores = &sem, .pWaitDstStageMask = &all, .commandBufferCount = 1, .pCommandBuffers = &c, .signalSemaphoreCount = 1, .pSignalSemaphores = &sem};
	VkSubmitInfo s2 = {S(SUBMIT_INFO), .commandBufferCount = 1, .pCommandBuffers = &c2};
	if (other) { CK(pthread_create(&t, 0, waiter, 0)); usleep(300000); }
	r[0] = AT(vkQueueSubmit(q, 1, &si, behind ? VK_NULL_HANDLE : f));
	if (behind) {   // the first job waits for a value that comes only now, so Mesa sends both from a thread of its own, after vkQueueSubmit has said yes
		CK(vkQueueSubmit(q, 1, &s2, f)); VkSemaphoreSignalInfo sg = {S(SEMAPHORE_SIGNAL_INFO), .semaphore = sem, .value = v1}; CK(vkSignalSemaphore(d, &sg));
	}
	r[1] = !strcmp(how, "idle") ? AT(vkQueueWaitIdle(q)) : AT(vkWaitForFences(d, 1, &f, VK_TRUE, UINT64_MAX));
	r[2] = AT(vkGetFenceStatus(d, f)); r[3] = AT(vkDeviceWaitIdle(d));
	if (other) { AT(pthread_join(t, 0)); bad += semr != VK_ERROR_DEVICE_LOST; printf("waiting thread: %d\n", semr); }
	printf("submit %d, wait %d, status %d, idle %d\n", r[0], r[1], r[2], r[3]);
	for (int i = 1; i < 4; i++) bad += r[i] != VK_ERROR_DEVICE_LOST;
	at = "vkDestroy*"; vkDestroyFence(d, f, 0); vkDestroySemaphore(d, sem, 0); vkDestroyCommandPool(d, pool, 0); vkDestroyPipeline(d, pi, 0); at = "vkDestroyDevice"; vkDestroyDevice(d, 0); vkDestroyInstance(in, 0);
	printf("empty lost %s: %d wrong\n", how, bad); return bad != 0;
}
