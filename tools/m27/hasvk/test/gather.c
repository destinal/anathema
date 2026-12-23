/* gather: textureGather() of every component, of a plain view and of one with swapped channels, in one array of two images. On Haswell the green channel of 32-bit two-channel formats
 * comes back as red without the patch for it. One line a format; ends with the number of wrong values. SPDX-License-Identifier: MIT */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <vulkan/vulkan.h>
#include "gather.inc"
#define CK(x) do { VkResult r_ = (x); if (r_) { fprintf(stderr, "gather: %s = %d\n", #x, r_); exit(3); } } while (0)
static VkDevice d; static VkPhysicalDeviceMemoryProperties mp;
enum { F, U, I };
static const struct { const char *name; VkFormat f; int kind, comps; } cases[] = {
    {"rg32f", VK_FORMAT_R32G32_SFLOAT, F, 2}, {"rg32ui", VK_FORMAT_R32G32_UINT, U, 2}, {"rg32i", VK_FORMAT_R32G32_SINT, I, 2},
    {"r32f", VK_FORMAT_R32_SFLOAT, F, 1}, {"rgba32f", VK_FORMAT_R32G32B32A32_SFLOAT, F, 4}, {"rgba32ui", VK_FORMAT_R32G32B32A32_UINT, U, 4},
};
static VkDeviceMemory mem(VkMemoryRequirements r, VkMemoryPropertyFlags w)
{
    VkMemoryAllocateInfo a = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, 0, r.size}; VkDeviceMemory m;
    while (!((r.memoryTypeBits >> a.memoryTypeIndex & 1) && (mp.memoryTypes[a.memoryTypeIndex].propertyFlags & w) == w)) a.memoryTypeIndex++;
    CK(vkAllocateMemory(d, &a, 0, &m)); return m;
}
static VkBuffer buf(size_t n, VkBufferUsageFlags u, void **map)
{
    VkBufferCreateInfo c = {VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .size = n, .usage = u}; VkBuffer b; VkMemoryRequirements r; CK(vkCreateBuffer(d, &c, 0, &b)); vkGetBufferMemoryRequirements(d, b, &r);
    VkDeviceMemory m = mem(r, VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT); CK(vkBindBufferMemory(d, b, m, 0)); CK(vkMapMemory(d, m, 0, VK_WHOLE_SIZE, 0, map)); return b;
}
/* channel c (4: zero, 5: one) of texel n */
static uint32_t texel(int kind, int comps, int n, int c)
{
    if (c == 3 && comps < 4) c = 5; if (c == 5) { float one = 1; uint32_t u; memcpy(&u, &one, 4); return kind == F ? u : 1; }
    if (c >= comps) return 0; if (kind == F) { float v = (n * 4 + c) * .375f - 11; uint32_t u; memcpy(&u, &v, 4); return u; } return (n * 4 + c) * 40503u * (kind == I && n & 1 ? -1u : 1u);
}
int main(void)
{
    VkApplicationInfo ai = {VK_STRUCTURE_TYPE_APPLICATION_INFO, .apiVersion = VK_API_VERSION_1_0}; VkInstanceCreateInfo ic = {VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .pApplicationInfo = &ai};
    VkInstance in; CK(vkCreateInstance(&ic, 0, &in)); uint32_t one = 1; VkPhysicalDevice pd; VkResult er = vkEnumeratePhysicalDevices(in, &one, &pd); if (er < 0 || !one) { fprintf(stderr, "gather: no device\n"); return 3; }
    VkPhysicalDeviceProperties pp; vkGetPhysicalDeviceProperties(pd, &pp); vkGetPhysicalDeviceMemoryProperties(pd, &mp); printf("%s\n", pp.deviceName);
    float pr = 1; VkDeviceQueueCreateInfo qc = {VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, .queueCount = 1, .pQueuePriorities = &pr};
    VkDeviceCreateInfo dc = {VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, .queueCreateInfoCount = 1, .pQueueCreateInfos = &qc}; CK(vkCreateDevice(pd, &dc, 0, &d)); VkQueue q; vkGetDeviceQueue(d, 0, 0, &q);
    uint32_t *up, *out; const size_t on = 2 * 4 * 49 * 16; VkBuffer ub = buf(64 * 16, VK_BUFFER_USAGE_TRANSFER_SRC_BIT, (void **)&up), ob = buf(on, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT, (void **)&out);
    VkSamplerCreateInfo sc = {VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO, .addressModeU = 2, .addressModeV = 2, .addressModeW = 2}; VkSampler sa; CK(vkCreateSampler(d, &sc, 0, &sa));
    VkDescriptorSetLayoutBinding lb[2] = {{0, VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, 2, VK_SHADER_STAGE_COMPUTE_BIT}, {1, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 1, VK_SHADER_STAGE_COMPUTE_BIT}};
    VkDescriptorSetLayoutCreateInfo lc = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO, .bindingCount = 2, .pBindings = lb}; VkDescriptorSetLayout sl; CK(vkCreateDescriptorSetLayout(d, &lc, 0, &sl));
    VkPipelineLayoutCreateInfo plc = {VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .setLayoutCount = 1, .pSetLayouts = &sl}; VkPipelineLayout pl; CK(vkCreatePipelineLayout(d, &plc, 0, &pl));
    VkCommandPoolCreateInfo cp = {VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO}; VkCommandPool pool; CK(vkCreateCommandPool(d, &cp, 0, &pool)); int bad = 0;
    static const struct { const uint32_t *p; size_t n; } cs[] = {{cs_f, sizeof cs_f}, {cs_u, sizeof cs_u}, {cs_i, sizeof cs_i}};
    static const int sw[2][4] = {{0, 1, 2, 3}, {1, 5, 1, 0}};   /* what each component of the view is */
    for (size_t k = 0; k < sizeof cases / sizeof *cases; k++) {
        const int kind = cases[k].kind, comps = cases[k].comps; uint32_t *p = up; for (int n = 0; n < 64; n++) for (int c = 0; c < comps; c++) *p++ = texel(kind, comps, n, c); memset(out, 0xee, on);
        VkImageCreateInfo c = {VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .imageType = VK_IMAGE_TYPE_2D, .format = cases[k].f, .extent = {8, 8, 1}, .mipLevels = 1, .arrayLayers = 1, .samples = 1, .usage = VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT};
        VkImage im; VkMemoryRequirements r; CK(vkCreateImage(d, &c, 0, &im)); vkGetImageMemoryRequirements(d, im, &r); CK(vkBindImageMemory(d, im, mem(r, 0), 0));
        VkImageViewCreateInfo vc = {VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO, .image = im, .viewType = VK_IMAGE_VIEW_TYPE_2D, .format = c.format, .subresourceRange = {1, 0, 1, 0, 1}}; VkDescriptorImageInfo ii[2] = {{sa, 0, VK_IMAGE_LAYOUT_GENERAL}, {sa, 0, VK_IMAGE_LAYOUT_GENERAL}};
        CK(vkCreateImageView(d, &vc, 0, &ii[0].imageView)); vc.components = (VkComponentMapping){VK_COMPONENT_SWIZZLE_G, VK_COMPONENT_SWIZZLE_ONE, VK_COMPONENT_SWIZZLE_G, VK_COMPONENT_SWIZZLE_R}; CK(vkCreateImageView(d, &vc, 0, &ii[1].imageView));
        VkDescriptorPoolSize ps[2] = {{lb[0].descriptorType, 2}, {lb[1].descriptorType, 1}}; VkDescriptorPoolCreateInfo pc = {VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO, .maxSets = 1, .poolSizeCount = 2, .pPoolSizes = ps}; VkDescriptorPool dp; CK(vkCreateDescriptorPool(d, &pc, 0, &dp));
        VkDescriptorSetAllocateInfo aa = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO, 0, dp, 1, &sl}; VkDescriptorSet ds; CK(vkAllocateDescriptorSets(d, &aa, &ds)); VkDescriptorBufferInfo bi2 = {ob, 0, VK_WHOLE_SIZE};
        VkWriteDescriptorSet w[2] = {{VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, 0, ds, 0, 0, 2, lb[0].descriptorType, ii}, {VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, 0, ds, 1, 0, 1, lb[1].descriptorType, .pBufferInfo = &bi2}}; vkUpdateDescriptorSets(d, 2, w, 0, 0);
        VkShaderModuleCreateInfo sm = {VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO, 0, 0, cs[kind].n, cs[kind].p}; VkShaderModule m; CK(vkCreateShaderModule(d, &sm, 0, &m)); VkComputePipelineCreateInfo pi = {VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO, .stage = {VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_COMPUTE_BIT, .module = m, .pName = "main"}, .layout = pl}; VkPipeline pp2; CK(vkCreateComputePipelines(d, 0, 1, &pi, 0, &pp2));
        VkCommandBufferAllocateInfo ca = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, 0, pool, 0, 1}; VkCommandBuffer cb; CK(vkAllocateCommandBuffers(d, &ca, &cb)); VkCommandBufferBeginInfo bi = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO}; CK(vkBeginCommandBuffer(cb, &bi));
        VkImageMemoryBarrier ib = {VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER, 0, 0, VK_ACCESS_TRANSFER_WRITE_BIT, 0, VK_IMAGE_LAYOUT_GENERAL, 0, 0, im, {1, 0, 1, 0, 1}}; vkCmdPipelineBarrier(cb, 1, VK_PIPELINE_STAGE_TRANSFER_BIT, 0, 0, 0, 0, 0, 1, &ib);
        VkBufferImageCopy bc = {.imageSubresource = {1, 0, 0, 1}, .imageExtent = {8, 8, 1}}; vkCmdCopyBufferToImage(cb, ub, im, VK_IMAGE_LAYOUT_GENERAL, 1, &bc);
        ib.srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT; ib.dstAccessMask = VK_ACCESS_SHADER_READ_BIT; ib.oldLayout = VK_IMAGE_LAYOUT_GENERAL; vkCmdPipelineBarrier(cb, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, 0, 0, 0, 0, 0, 1, &ib);
        vkCmdBindPipeline(cb, VK_PIPELINE_BIND_POINT_COMPUTE, pp2); vkCmdBindDescriptorSets(cb, VK_PIPELINE_BIND_POINT_COMPUTE, pl, 0, 1, &ds, 0, 0); vkCmdDispatch(cb, 1, 1, 1);
        VkMemoryBarrier mb = {VK_STRUCTURE_TYPE_MEMORY_BARRIER, 0, VK_ACCESS_SHADER_WRITE_BIT, VK_ACCESS_HOST_READ_BIT}; vkCmdPipelineBarrier(cb, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, VK_PIPELINE_STAGE_HOST_BIT, 0, 1, &mb, 0, 0, 0, 0); CK(vkEndCommandBuffer(cb));
        VkSubmitInfo si = {VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = 1, .pCommandBuffers = &cb}; CK(vkQueueSubmit(q, 1, &si, 0)); CK(vkQueueWaitIdle(q));
        printf("%-9s", cases[k].name);
        for (int v = 0; v < 2; v++) for (int comp = 0; comp < 4; comp++) {
            int wrong = 0; for (int i = 0; i < 49; i++) for (int t = 0; t < 4; t++) { static const int o[4][2] = {{0, 1}, {1, 1}, {1, 0}, {0, 0}}; int n = (i / 7 + o[t][1]) * 8 + i % 7 + o[t][0]; wrong += out[((v * 4 + comp) * 49 + i) * 4 + t] != texel(kind, comps, n, sw[v][comp]); }
            printf("  %s%c %3d", v ? "swapped " : "", "rgba"[comp], wrong); bad += wrong;
        }
        puts("");
    }
    printf("gather: %d wrong\n", bad); return bad != 0;
}
