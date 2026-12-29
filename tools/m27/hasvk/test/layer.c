// layer: what the Metal layer switches on by itself where the chip has it (vk.mm, device.mm), one job each. On Gen8 and not on Haswell: stores in vertex functions, half and
// double floats in them and in fragment functions, 2 samples, depth and stencil resolved to min and max, images of 16384. On both: every format the driver offers, sampled (with a border), drawn into, written.
// usage: layer [WORD]: only the jobs whose name has WORD in it. Right values are looked at only where a buffer can show them; without a chip they are wrong and the exit code is 1
#include <vulkan/vulkan.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "layer.h"
#define OK(x) do { VkResult r_ = (x); if (r_) { printf("%s: %s: %d\n", job, #x, r_); fflush(stdout); exit(2); } } while (0)
#define S(t, v, ...) v = {VK_STRUCTURE_TYPE_##t, __VA_ARGS__}
#define CODE(x) x, sizeof x
static const char *job = "start", *only; static VkPhysicalDevice pd; static VkDevice d; static VkQueue q; static VkCommandPool pool; static VkCommandBuffer c;
static VkDescriptorSetLayout dl; static VkPipelineLayout pl; static VkBuffer buf; static uint32_t *map; static VkDeviceAddress at; static VkSampler smp[2]; static int jobs, wrong, absent;
static PFN_vkCmdPushDescriptorSetKHR pushSet;
typedef struct { VkImage i; VkImageView v; VkDeviceMemory m; VkFormat f; int w, h, s; VkImageAspectFlags a; } Img;
static uint32_t mem(uint32_t bits, VkMemoryPropertyFlags f) { VkPhysicalDeviceMemoryProperties m; vkGetPhysicalDeviceMemoryProperties(pd, &m); for (uint32_t i = 0; i < m.memoryTypeCount; i++) if (bits >> i & 1 && (m.memoryTypes[i].propertyFlags & f) == f) return i; exit(2); }
static VkImageAspectFlags aspect(int f) { return f < 124 || f > 130 ? VK_IMAGE_ASPECT_COLOR_BIT : f == 127 ? VK_IMAGE_ASPECT_STENCIL_BIT : f > 127 ? VK_IMAGE_ASPECT_DEPTH_BIT | VK_IMAGE_ASPECT_STENCIL_BIT : VK_IMAGE_ASPECT_DEPTH_BIT; }
static int kind(int f) { // 0 float, 1 uint, 2 int
	if (f >= 9 && f <= 57) return (f - 9) % 7 == 4 ? 1 : (f - 9) % 7 == 5 ? 2 : 0;
	if (f >= 58 && f <= 69) return (f - 58) % 6 == 4 ? 1 : (f - 58) % 6 == 5 ? 2 : 0;
	if (f >= 70 && f <= 97) return (f - 70) % 7 == 4 ? 1 : (f - 70) % 7 == 5 ? 2 : 0;
	return f >= 98 && f <= 121 ? (f - 98) % 3 == 0 ? 1 : (f - 98) % 3 == 1 ? 2 : 0 : 0;
}
static Img image(int f, int w, int h, int s, VkImageUsageFlags u) {
	Img m = {0, 0, 0, f, w, h, s, aspect(f)}; VkImageCreateInfo S(IMAGE_CREATE_INFO, ii, 0, 0, VK_IMAGE_TYPE_2D, f, {w, h, 1}, 1, 1, s, VK_IMAGE_TILING_OPTIMAL, u); OK(vkCreateImage(d, &ii, 0, &m.i));
	VkMemoryRequirements r; vkGetImageMemoryRequirements(d, m.i, &r); VkMemoryAllocateInfo S(MEMORY_ALLOCATE_INFO, ai, 0, r.size, mem(r.memoryTypeBits, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT)); OK(vkAllocateMemory(d, &ai, 0, &m.m)); OK(vkBindImageMemory(d, m.i, m.m, 0));
	VkImageViewCreateInfo S(IMAGE_VIEW_CREATE_INFO, vi, 0, 0, m.i, VK_IMAGE_VIEW_TYPE_2D, f, {0}, {m.a, 0, 1, 0, 1});
	if (u & ~(VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT)) OK(vkCreateImageView(d, &vi, 0, &m.v));
	return m;
}
static VkImageView part(Img *m, VkImageAspectFlags a) { VkImageView v; VkImageViewCreateInfo S(IMAGE_VIEW_CREATE_INFO, vi, 0, 0, m->i, VK_IMAGE_VIEW_TYPE_2D, m->f, {0}, {a, 0, 1, 0, 1}); OK(vkCreateImageView(d, &vi, 0, &v)); return v; }
static void barrier(void) { VkMemoryBarrier S(MEMORY_BARRIER, b, 0, VK_ACCESS_MEMORY_WRITE_BIT, VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT); vkCmdPipelineBarrier(c, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 1, &b, 0, 0, 0, 0); }
static void general(Img *m) { VkImageMemoryBarrier S(IMAGE_MEMORY_BARRIER, b, 0, 0, VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT, 0, VK_IMAGE_LAYOUT_GENERAL, -1, -1, m->i, {m->a, 0, 1, 0, 1}); vkCmdPipelineBarrier(c, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 0, 0, 0, 0, 1, &b); }
static int begin(const char *n) { if (only && !strstr(n, only)) return 0; job = strdup(n); jobs++; VkCommandBufferBeginInfo S(COMMAND_BUFFER_BEGIN_INFO, bi, 0, VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT); OK(vkBeginCommandBuffer(c, &bi)); return 1; }
static void end(int bad) { barrier(); OK(vkEndCommandBuffer(c)); VkSubmitInfo S(SUBMIT_INFO, si, 0, 0, 0, 0, 1, &c); OK(vkQueueSubmit(q, 1, &si, 0)); OK(vkQueueWaitIdle(q)); (void)bad; }
static void check(int good) { if (!good) { wrong++; printf("%s: wrong value\n", job); } }
static VkPipeline pipe(const uint32_t *v, size_t vn, const uint32_t *f, size_t fn, int cf, int df, int s, int perSample) {
	VkShaderModule m[2]; VkShaderModuleCreateInfo S(SHADER_MODULE_CREATE_INFO, a, 0, 0, vn, v), S(SHADER_MODULE_CREATE_INFO, b, 0, 0, fn, f); OK(vkCreateShaderModule(d, &a, 0, m)); OK(vkCreateShaderModule(d, &b, 0, m + 1));
	VkPipelineShaderStageCreateInfo st[2] = {{VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, 0, 0, VK_SHADER_STAGE_VERTEX_BIT, m[0], "main"}, {VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, 0, 0, VK_SHADER_STAGE_FRAGMENT_BIT, m[1], "main"}};
	VkPipelineVertexInputStateCreateInfo S(PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO, vi, 0); VkPipelineInputAssemblyStateCreateInfo S(PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO, ia, 0, 0, VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST);
	VkPipelineViewportStateCreateInfo S(PIPELINE_VIEWPORT_STATE_CREATE_INFO, vp, 0, 0, 1, 0, 1); VkPipelineRasterizationStateCreateInfo S(PIPELINE_RASTERIZATION_STATE_CREATE_INFO, rs, 0); rs.lineWidth = 1;
	VkPipelineMultisampleStateCreateInfo S(PIPELINE_MULTISAMPLE_STATE_CREATE_INFO, ms, 0, 0, s, perSample, 1);
	VkPipelineDepthStencilStateCreateInfo S(PIPELINE_DEPTH_STENCIL_STATE_CREATE_INFO, ds, 0); ds.depthTestEnable = ds.depthWriteEnable = df && df != 127; ds.depthCompareOp = VK_COMPARE_OP_ALWAYS;
	ds.stencilTestEnable = df >= 127; ds.front = ds.back = (VkStencilOpState){VK_STENCIL_OP_REPLACE, VK_STENCIL_OP_REPLACE, VK_STENCIL_OP_REPLACE, VK_COMPARE_OP_ALWAYS, 255, 255, 5};
	VkPipelineColorBlendAttachmentState ba = {0}; ba.colorWriteMask = 15; VkPipelineColorBlendStateCreateInfo S(PIPELINE_COLOR_BLEND_STATE_CREATE_INFO, cb, 0, 0, 0, 0, !!cf, &ba);
	VkDynamicState dy[2] = {VK_DYNAMIC_STATE_VIEWPORT, VK_DYNAMIC_STATE_SCISSOR}; VkPipelineDynamicStateCreateInfo S(PIPELINE_DYNAMIC_STATE_CREATE_INFO, dyi, 0, 0, 2, dy);
	VkFormat c0 = cf; VkPipelineRenderingCreateInfo S(PIPELINE_RENDERING_CREATE_INFO, ri, 0, 0, !!cf, &c0, df && df != 127 ? df : 0, df >= 127 ? df : 0);
	VkGraphicsPipelineCreateInfo S(GRAPHICS_PIPELINE_CREATE_INFO, gi, &ri, 0, 2, st, &vi, &ia, 0, &vp, &rs, &ms, &ds, &cb, &dyi, pl); VkPipeline p; OK(vkCreateGraphicsPipelines(d, 0, 1, &gi, 0, &p)); return p;
}
static void bind(VkPipelineBindPoint bp, Img *from, VkImageView fv, int s, Img *to) {
	VkDescriptorImageInfo a = {smp[s], fv ? fv : from ? from->v : 0, VK_IMAGE_LAYOUT_GENERAL}, b = {0, to ? to->v : 0, VK_IMAGE_LAYOUT_GENERAL}; VkWriteDescriptorSet w[2]; int n = 0;
	if (from) w[n++] = (VkWriteDescriptorSet){VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, 0, 0, 0, 0, 1, VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, &a};
	if (to) w[n++] = (VkWriteDescriptorSet){VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, 0, 0, 1, 0, 1, VK_DESCRIPTOR_TYPE_STORAGE_IMAGE, &b};
	if (n) pushSet(c, bp, pl, 0, n, w);
}
static void push(float v) { struct { uint64_t a; float v; uint32_t n; } x = {at, v, 0}; vkCmdPushConstants(c, pl, VK_SHADER_STAGE_ALL, 0, 16, &x); }
static void draw(VkPipeline p, Img *col, Img *dep, Img *cres, Img *dres, int mode, float v) {
	Img *m = col ? col : dep; int up = cres ? kind(col->f) ? VK_RESOLVE_MODE_SAMPLE_ZERO_BIT : VK_RESOLVE_MODE_AVERAGE_BIT : 0; VkRect2D sc = {{0, 0}, {m->w, m->h}}; VkViewport vp = {0, 0, m->w, m->h, 0, 1};
	VkRenderingAttachmentInfo S(RENDERING_ATTACHMENT_INFO, a, 0, col ? col->v : 0, VK_IMAGE_LAYOUT_GENERAL, up, cres ? cres->v : 0, VK_IMAGE_LAYOUT_GENERAL, VK_ATTACHMENT_LOAD_OP_CLEAR, VK_ATTACHMENT_STORE_OP_STORE);
	VkRenderingAttachmentInfo S(RENDERING_ATTACHMENT_INFO, z, 0, dep ? dep->v : 0, VK_IMAGE_LAYOUT_GENERAL, dres ? mode : 0, dres ? dres->v : 0, VK_IMAGE_LAYOUT_GENERAL, VK_ATTACHMENT_LOAD_OP_CLEAR, VK_ATTACHMENT_STORE_OP_STORE);
	VkRenderingInfo S(RENDERING_INFO, ri, 0, 0, sc, 1, 0, !!col, &a, dep && dep->a & VK_IMAGE_ASPECT_DEPTH_BIT ? &z : 0, dep && dep->a & VK_IMAGE_ASPECT_STENCIL_BIT ? &z : 0);
	vkCmdBeginRendering(c, &ri); vkCmdBindPipeline(c, VK_PIPELINE_BIND_POINT_GRAPHICS, p); vkCmdSetViewport(c, 0, 1, &vp); vkCmdSetScissor(c, 0, 1, &sc); push(v); vkCmdDraw(c, 3, 1, 0, 0); vkCmdEndRendering(c); barrier();
}
static void out(Img *m) { VkBufferImageCopy r = {4096, 0, 0, {VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1}, {m->w - 1, m->h - 1, 0}, {1, 1, 1}}; vkCmdCopyImageToBuffer(c, m->i, VK_IMAGE_LAYOUT_GENERAL, buf, 1, &r); }
static const struct { const uint32_t *p; size_t n; } FS[3] = {{CODE(fs_f)}, {CODE(fs_u)}, {CODE(fs_i)}}, TX[3] = {{CODE(tx_f)}, {CODE(tx_u)}, {CODE(tx_i)}}, MS[3] = {{CODE(ms_f)}, {CODE(ms_u)}, {CODE(ms_i)}}, CS[3] = {{CODE(cs_f)}, {CODE(cs_u)}, {CODE(cs_i)}};
int main(int ac, char **av) {
	only = ac > 1 ? av[1] : 0; char n[96]; VkApplicationInfo S(APPLICATION_INFO, ai, 0); ai.apiVersion = VK_API_VERSION_1_3; VkInstanceCreateInfo S(INSTANCE_CREATE_INFO, ii, 0, 0, &ai); VkInstance in; OK(vkCreateInstance(&ii, 0, &in));
	uint32_t np = 1; vkEnumeratePhysicalDevices(in, &np, &pd); if (!pd) { puts("no device"); return 2; }
	VkPhysicalDeviceDepthStencilResolveProperties S(PHYSICAL_DEVICE_DEPTH_STENCIL_RESOLVE_PROPERTIES, dr, 0); VkPhysicalDeviceProperties2 S(PHYSICAL_DEVICE_PROPERTIES_2, pp, &dr); vkGetPhysicalDeviceProperties2(pd, &pp); const VkPhysicalDeviceLimits *l = &pp.properties.limits; printf("%s\n", pp.properties.deviceName);
	VkPhysicalDeviceVulkan13Features S(PHYSICAL_DEVICE_VULKAN_1_3_FEATURES, f3, 0); VkPhysicalDeviceVulkan12Features S(PHYSICAL_DEVICE_VULKAN_1_2_FEATURES, f2, &f3); VkPhysicalDeviceVulkan11Features S(PHYSICAL_DEVICE_VULKAN_1_1_FEATURES, f1, &f2);
	VkPhysicalDeviceFeatures2 S(PHYSICAL_DEVICE_FEATURES_2, f, &f1); vkGetPhysicalDeviceFeatures2(pd, &f); f.features.robustBufferAccess = 0;
	float pr = 1; VkDeviceQueueCreateInfo S(DEVICE_QUEUE_CREATE_INFO, qi, 0, 0, 0, 1, &pr); const char *xe[] = {"VK_KHR_push_descriptor"}; VkDeviceCreateInfo S(DEVICE_CREATE_INFO, di, &f, 0, 1, &qi, 0, 0, 1, xe); OK(vkCreateDevice(pd, &di, 0, &d));
	pushSet = (void *)vkGetDeviceProcAddr(d, "vkCmdPushDescriptorSetKHR"); vkGetDeviceQueue(d, 0, 0, &q); VkCommandPoolCreateInfo S(COMMAND_POOL_CREATE_INFO, pi, 0, VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT); OK(vkCreateCommandPool(d, &pi, 0, &pool));
	VkCommandBufferAllocateInfo S(COMMAND_BUFFER_ALLOCATE_INFO, ci, 0, pool, 0, 1); OK(vkAllocateCommandBuffers(d, &ci, &c));
	VkBufferCreateInfo S(BUFFER_CREATE_INFO, bi, 0, 0, 1 << 20, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT | VK_BUFFER_USAGE_SHADER_DEVICE_ADDRESS_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT | VK_BUFFER_USAGE_TRANSFER_SRC_BIT); OK(vkCreateBuffer(d, &bi, 0, &buf));
	VkMemoryRequirements mr; vkGetBufferMemoryRequirements(d, buf, &mr); VkMemoryAllocateFlagsInfo S(MEMORY_ALLOCATE_FLAGS_INFO, fl, 0, VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT); VkMemoryAllocateInfo S(MEMORY_ALLOCATE_INFO, mi, &fl, mr.size, mem(mr.memoryTypeBits, 6)); VkDeviceMemory bm;
	OK(vkAllocateMemory(d, &mi, 0, &bm)); OK(vkBindBufferMemory(d, buf, bm, 0)); OK(vkMapMemory(d, bm, 0, -1, 0, (void **)&map)); memset(map, 0, 1 << 20); VkBufferDeviceAddressInfo S(BUFFER_DEVICE_ADDRESS_INFO, da, 0, buf); at = vkGetBufferDeviceAddress(d, &da);
	VkDescriptorSetLayoutBinding lb[2] = {{0, VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, 1, VK_SHADER_STAGE_ALL}, {1, VK_DESCRIPTOR_TYPE_STORAGE_IMAGE, 1, VK_SHADER_STAGE_ALL}}; VkDescriptorSetLayoutCreateInfo S(DESCRIPTOR_SET_LAYOUT_CREATE_INFO, dli, 0, VK_DESCRIPTOR_SET_LAYOUT_CREATE_PUSH_DESCRIPTOR_BIT_KHR, 2, lb);
	OK(vkCreateDescriptorSetLayout(d, &dli, 0, &dl)); VkPushConstantRange pc = {VK_SHADER_STAGE_ALL, 0, 16}; VkPipelineLayoutCreateInfo S(PIPELINE_LAYOUT_CREATE_INFO, pli, 0, 0, 1, &dl, 1, &pc); OK(vkCreatePipelineLayout(d, &pli, 0, &pl));
	for (int i = 0; i < 2; i++) { VkSamplerCreateInfo S(SAMPLER_CREATE_INFO, si, 0); si.addressModeU = si.addressModeV = si.addressModeW = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_BORDER; si.borderColor = i ? VK_BORDER_COLOR_INT_OPAQUE_WHITE : VK_BORDER_COLOR_FLOAT_OPAQUE_WHITE; OK(vkCreateSampler(d, &si, 0, smp + i)); }
	enum { CA = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT, DA = VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT, SA = VK_IMAGE_USAGE_SAMPLED_BIT, ST = VK_IMAGE_USAGE_STORAGE_BIT, SR = VK_IMAGE_USAGE_TRANSFER_SRC_BIT, DS = VK_IMAGE_USAGE_TRANSFER_DST_BIT, RGBA8 = 37 };
	Img t = image(RGBA8, 16, 16, 1, CA | SA | ST | SR), t2 = image(RGBA8, 16, 16, 1, ST | SR);

	if (!f.features.vertexPipelineStoresAndAtomics) absent++, puts("vertex-stores: not on this chip"); else if (begin("vertex-stores")) {
		general(&t); general(&t2); VkPipeline p = pipe(CODE(vs_store), CODE(fs_f), RGBA8, 0, 1, 0); bind(VK_PIPELINE_BIND_POINT_GRAPHICS, 0, 0, 0, &t2); draw(p, &t, 0, 0, 0, 0, 1); out(&t); end(0);
		check(map[0] == 3 && map[1] + map[2] + map[3] == 7 + 8 + 9 && map[1024] == ~0u); }
	if (!f2.shaderFloat16 || !f.features.shaderFloat64) absent++, puts("small-types: not on this chip"); else if (begin("small-types")) { general(&t); draw(pipe(CODE(vs_small), CODE(fs_small), RGBA8, 0, 1, 0), &t, 0, 0, 0, 0, 0.5); map[1024] = 0; out(&t); end(0); check(map[1024] == ~0u); }
	for (int s = 2; s <= 16; s *= 2) { const int F[] = {RGBA8, 97, 98, 99, 109, 124, 126, 129, 130, 127};
		for (int k = 0; k < 10; k++) { int fo = F[k], z = fo >= 124; snprintf(n, sizeof n, "samples-%d-format-%d", s, fo); VkImageFormatProperties ip;
			if (vkGetPhysicalDeviceImageFormatProperties(pd, fo, VK_IMAGE_TYPE_2D, VK_IMAGE_TILING_OPTIMAL, (z ? DA : CA) | SA, 0, &ip) || !(ip.sampleCounts & s)) { absent++; printf("%s: not on this chip\n", n); continue; }
			if (!begin(n)) continue;
			Img a = image(fo, 32, 32, s, (z ? DA : CA) | SA), r = image(fo, 32, 32, 1, (z ? DA : CA) | SA | SR); general(&a); general(&r); general(&t);
			if (!z) draw(pipe(CODE(vs), FS[kind(fo)].p, FS[kind(fo)].n, fo, 0, s, 0), &a, 0, &r, 0, 0, 1);
			else for (int m = 1; m <= 8; m *= 2) if ((!(a.a & 2) || dr.supportedDepthResolveModes & m) && (!(a.a & 4) || dr.supportedStencilResolveModes & m)) draw(pipe(CODE(vs), CODE(fs_none), 0, fo, s, 0), 0, &a, 0, &r, m, 0.5);
			int kk = z ? a.a == 4 ? 1 : 0 : kind(fo); bind(VK_PIPELINE_BIND_POINT_GRAPHICS, &a, part(&a, z ? a.a == 4 ? 4 : 2 : 1), !!kk, 0); draw(pipe(CODE(vs), MS[kk].p, MS[kk].n, RGBA8, 0, 1, 0), &t, 0, 0, 0, 0, 0);
			if (a.a == 6) { bind(VK_PIPELINE_BIND_POINT_GRAPHICS, &a, part(&a, 4), 1, 0); draw(pipe(CODE(vs), CODE(ms_u), RGBA8, 0, 1, 0), &t, 0, 0, 0, 0, 0); }
			map[1024] = 0; out(&t); end(0); check(map[1024]); } }
	for (int k = 0; k < 2; k++) { int m = l->maxImageDimension2D, w = k ? 16 : m, h = k ? m : 16; snprintf(n, sizeof n, "large-%dx%d", w, h); if (!begin(n)) continue;
		Img a = image(RGBA8, w, h, 1, CA | SA | SR), z = image(126, w, h, 1, DA | SA); general(&a); general(&z); general(&t); draw(pipe(CODE(vs), CODE(fs_f), RGBA8, 126, 1, 0), &a, &z, 0, 0, 0, 1); map[1024] = 0; out(&a);
		bind(VK_PIPELINE_BIND_POINT_GRAPHICS, &a, 0, 0, 0); draw(pipe(CODE(vs), CODE(tx_f), RGBA8, 0, 1, 0), &t, 0, 0, 0, 0, 0); end(0); check(map[1024] == ~0u); }
	int fm = 0; for (int fo = 1; fo <= 184; fo++) { VkFormatProperties p; vkGetPhysicalDeviceFormatProperties(pd, fo, &p); VkFormatFeatureFlags o = p.optimalTilingFeatures; if (!(o & VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT)) continue; fm++;
		snprintf(n, sizeof n, "format-%d", fo); if (!begin(n)) continue; int k = kind(fo), z = aspect(fo) != 1, zk = fo == 127, hc = o & VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BIT, hs = o & VK_FORMAT_FEATURE_STORAGE_IMAGE_BIT, hz = o & VK_FORMAT_FEATURE_DEPTH_STENCIL_ATTACHMENT_BIT;
		Img a = image(fo, 16, 16, 1, SA | DS | SR | (hc ? CA : 0) | (hs ? ST : 0) | (hz ? DA : 0)); general(&a); general(&t);
		VkBufferImageCopy r = {65536, 0, 0, {z ? zk ? 4 : 2 : 1, 0, 0, 1}, {0}, {16, 16, 1}}; vkCmdCopyBufferToImage(c, buf, a.i, VK_IMAGE_LAYOUT_GENERAL, 1, &r); barrier();
		if (hc) draw(pipe(CODE(vs), FS[k].p, FS[k].n, fo, 0, 1, 0), &a, 0, 0, 0, 0, 1);
		if (hz) draw(pipe(CODE(vs), CODE(fs_none), 0, fo, 1, 0), 0, &a, 0, 0, 0, 0.5);
		if (hs) { VkShaderModule m; VkShaderModuleCreateInfo S(SHADER_MODULE_CREATE_INFO, sm, 0, 0, CS[k].n, CS[k].p); OK(vkCreateShaderModule(d, &sm, 0, &m)); VkComputePipelineCreateInfo S(COMPUTE_PIPELINE_CREATE_INFO, cp, 0, 0, {VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, 0, 0, VK_SHADER_STAGE_COMPUTE_BIT, m, "main"}, pl);
			VkPipeline pc_; OK(vkCreateComputePipelines(d, 0, 1, &cp, 0, &pc_)); vkCmdBindPipeline(c, VK_PIPELINE_BIND_POINT_COMPUTE, pc_); bind(VK_PIPELINE_BIND_POINT_COMPUTE, 0, 0, 0, &a); push(1); vkCmdDispatch(c, 2, 2, 1); barrier(); }
		int tk = z ? zk : k; bind(VK_PIPELINE_BIND_POINT_GRAPHICS, &a, z ? part(&a, zk ? 4 : 2) : 0, !!tk, 0); draw(pipe(CODE(vs), TX[tk].p, TX[tk].n, RGBA8, 0, 1, 0), &t, 0, 0, 0, 0, 0); map[1024] = 0; out(&t); end(0); check((map[1024] & 0xff0000ff) == 0xff0000ff); /* the last pixel is border: white, but 0 where the format has no such channel */ }
	printf("%d jobs, %d formats, %d wrong, %d not on this chip\n", jobs, fm, wrong, absent); return !!wrong;
}
