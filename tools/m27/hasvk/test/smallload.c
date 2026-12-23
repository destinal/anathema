/* smallload: vectors of 1 to 4 halves, floats and shorts loaded through a buffer address at every offset, constant and computed, in a vertex and in a fragment shader (smallload.sh).
 * One line for each type with wrong values; ends with their number. SPDX-License-Identifier: MIT */
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <vulkan/vulkan.h>
#include "smallload.inc"
#define CK(x) do { VkResult r_ = (x); if (r_) { fprintf(stderr, "smallload: %s = %d\n", #x, r_); exit(3); } } while (0)
static VkDevice d; static VkPhysicalDeviceMemoryProperties mp;
static VkDeviceMemory mem(VkMemoryRequirements r, VkMemoryPropertyFlags w)
{
    VkMemoryAllocateFlagsInfo fi = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_FLAGS_INFO, .flags = VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT}; VkMemoryAllocateInfo a = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, &fi, r.size}; VkDeviceMemory m;
    while (!((r.memoryTypeBits >> a.memoryTypeIndex & 1) && (mp.memoryTypes[a.memoryTypeIndex].propertyFlags & w) == w)) a.memoryTypeIndex++;
    CK(vkAllocateMemory(d, &a, 0, &m)); return m;
}
static VkBuffer buf(size_t n, VkBufferUsageFlags u, void **map)
{
    VkBufferCreateInfo c = {VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .size = n, .usage = u}; VkBuffer b; VkMemoryRequirements r; CK(vkCreateBuffer(d, &c, 0, &b)); vkGetBufferMemoryRequirements(d, b, &r);
    VkDeviceMemory m = mem(r, VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT); CK(vkBindBufferMemory(d, b, m, 0)); CK(vkMapMemory(d, m, 0, VK_WHOLE_SIZE, 0, map)); return b;
}
int main(void)
{
    VkApplicationInfo ai = {VK_STRUCTURE_TYPE_APPLICATION_INFO, .apiVersion = VK_API_VERSION_1_3}; VkInstanceCreateInfo ic = {VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .pApplicationInfo = &ai};
    VkInstance in; CK(vkCreateInstance(&ic, 0, &in)); uint32_t one = 1; VkPhysicalDevice pd; VkResult er = vkEnumeratePhysicalDevices(in, &one, &pd); if (er < 0 || !one) { fprintf(stderr, "smallload: no device\n"); return 3; }
    VkPhysicalDeviceProperties pp; vkGetPhysicalDeviceProperties(pd, &pp); vkGetPhysicalDeviceMemoryProperties(pd, &mp); printf("%s\n", pp.deviceName);
    float pr = 1; VkDeviceQueueCreateInfo qc = {VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, .queueCount = 1, .pQueuePriorities = &pr};
    VkPhysicalDeviceVulkan11Features f1 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_FEATURES, .storageBuffer16BitAccess = 1}; VkPhysicalDeviceVulkan12Features f2 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES, &f1, .scalarBlockLayout = 1, .bufferDeviceAddress = 1};
    VkPhysicalDeviceVulkan13Features f3 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES, &f2, .synchronization2 = 1, .dynamicRendering = 1}; VkPhysicalDeviceFeatures f = {.shaderInt16 = 1};
    VkDeviceCreateInfo dc = {VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, &f3, .queueCreateInfoCount = 1, .pQueueCreateInfos = &qc, .pEnabledFeatures = &f}; CK(vkCreateDevice(pd, &dc, 0, &d)); VkQueue q; vkGetDeviceQueue(d, 0, 0, &q);
    VkImageCreateInfo tc = {VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .imageType = VK_IMAGE_TYPE_2D, .format = VK_FORMAT_R32G32B32A32_SFLOAT, .extent = {32, 16, 1}, .mipLevels = 1, .arrayLayers = 1, .samples = 1, .usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT};
    VkImage ti; VkMemoryRequirements r; CK(vkCreateImage(d, &tc, 0, &ti)); vkGetImageMemoryRequirements(d, ti, &r); CK(vkBindImageMemory(d, ti, mem(r, 0), 0)); VkImageViewCreateInfo tv = {VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO, .image = ti, .viewType = VK_IMAGE_VIEW_TYPE_2D, .format = tc.format, .subresourceRange = {1, 0, 1, 0, 1}};
    VkImageView tiv; CK(vkCreateImageView(d, &tv, 0, &tiv)); uint16_t *up; float *down; VkBuffer ub = buf(4096, VK_BUFFER_USAGE_SHADER_DEVICE_ADDRESS_BIT | VK_BUFFER_USAGE_STORAGE_BUFFER_BIT, (void **)&up), db = buf(32 * 16 * 16, VK_BUFFER_USAGE_TRANSFER_DST_BIT, (void **)&down);
    for (int i = 0; i < 1024; i++) up[i] = 0x3c00 + i;
    VkBufferDeviceAddressInfo ba = {VK_STRUCTURE_TYPE_BUFFER_DEVICE_ADDRESS_INFO, 0, ub}; uint64_t addr = vkGetBufferDeviceAddress(d, &ba); if ((uint32_t)addr > 0xfffff000u) { fprintf(stderr, "smallload: the address carries\n"); return 3; }
    VkPushConstantRange pr2 = {VK_SHADER_STAGE_VERTEX_BIT | VK_SHADER_STAGE_FRAGMENT_BIT, 0, 8}; VkPipelineLayoutCreateInfo plc = {VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .pushConstantRangeCount = 1, .pPushConstantRanges = &pr2}; VkPipelineLayout pl; CK(vkCreatePipelineLayout(d, &plc, 0, &pl));
    VkCommandPoolCreateInfo cp = {VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO}; VkCommandPool pool; CK(vkCreateCommandPool(d, &cp, 0, &pool)); int bad = 0;
    const struct { const uint32_t *p; size_t n; } code[2][2] = {{{vs0, sizeof vs0}, {fs0, sizeof fs0}}, {{vs1, sizeof vs1}, {fs1, sizeof fs1}}};
    for (int k = 0; k < 2; k++) {
        VkShaderModule m[2]; for (int s = 0; s < 2; s++) { VkShaderModuleCreateInfo sm = {VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO, 0, 0, code[k][s].n, code[k][s].p}; CK(vkCreateShaderModule(d, &sm, 0, &m[s])); }
        VkPipelineShaderStageCreateInfo st[2] = {{VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_VERTEX_BIT, .module = m[0], .pName = "main"}, {VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_FRAGMENT_BIT, .module = m[1], .pName = "main"}};
        VkPipelineVertexInputStateCreateInfo vi = {VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO}; VkPipelineInputAssemblyStateCreateInfo ia = {VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO, .topology = VK_PRIMITIVE_TOPOLOGY_POINT_LIST};
        VkViewport vp = {0, 0, 32, 16, 0, 1}; VkRect2D sc = {{0, 0}, {32, 16}}; VkPipelineViewportStateCreateInfo vs = {VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO, 0, 0, 1, &vp, 1, &sc};
        VkPipelineRasterizationStateCreateInfo rs = {VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO, .lineWidth = 1}; VkPipelineMultisampleStateCreateInfo ms = {VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO, .rasterizationSamples = 1};
        VkPipelineColorBlendAttachmentState at = {.colorWriteMask = 15}; VkPipelineColorBlendStateCreateInfo bs = {VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO, .attachmentCount = 1, .pAttachments = &at}; VkPipelineRenderingCreateInfo rn = {VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO, .colorAttachmentCount = 1, .pColorAttachmentFormats = &tc.format};
        VkGraphicsPipelineCreateInfo gp = {VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO, &rn, .stageCount = 2, .pStages = st, .pVertexInputState = &vi, .pInputAssemblyState = &ia, .pViewportState = &vs, .pRasterizationState = &rs, .pMultisampleState = &ms, .pColorBlendState = &bs, .layout = pl}; VkPipeline pi; CK(vkCreateGraphicsPipelines(d, 0, 1, &gp, 0, &pi));
        VkCommandBufferAllocateInfo ca = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, 0, pool, 0, 1}; VkCommandBuffer cb; CK(vkAllocateCommandBuffers(d, &ca, &cb)); VkCommandBufferBeginInfo bi = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO}; CK(vkBeginCommandBuffer(cb, &bi));
        VkImageMemoryBarrier2 ib = {VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2, 0, VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT, 0, VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT, VK_ACCESS_2_COLOR_ATTACHMENT_WRITE_BIT, 0, VK_IMAGE_LAYOUT_GENERAL, 0, 0, ti, {1, 0, 1, 0, 1}}; VkDependencyInfo di = {VK_STRUCTURE_TYPE_DEPENDENCY_INFO, .imageMemoryBarrierCount = 1, .pImageMemoryBarriers = &ib}; vkCmdPipelineBarrier2(cb, &di);
        VkRenderingAttachmentInfo ra = {VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO, .imageView = tiv, .imageLayout = VK_IMAGE_LAYOUT_GENERAL, .loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR, .clearValue = {{{-99, -99, -99, -99}}}}; VkRenderingInfo ri = {VK_STRUCTURE_TYPE_RENDERING_INFO, .renderArea = sc, .layerCount = 1, .colorAttachmentCount = 1, .pColorAttachments = &ra};
        vkCmdBeginRendering(cb, &ri); vkCmdBindPipeline(cb, 0, pi); vkCmdPushConstants(cb, pl, pr2.stageFlags, 0, 8, &addr); vkCmdDraw(cb, 12 * 32, 1, 0, 0); vkCmdEndRendering(cb);
        VkMemoryBarrier2 mb = {VK_STRUCTURE_TYPE_MEMORY_BARRIER_2, 0, VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT, VK_ACCESS_2_MEMORY_WRITE_BIT, VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT | VK_PIPELINE_STAGE_2_HOST_BIT, VK_ACCESS_2_MEMORY_READ_BIT | VK_ACCESS_2_HOST_READ_BIT}; VkDependencyInfo d2 = {VK_STRUCTURE_TYPE_DEPENDENCY_INFO, .memoryBarrierCount = 1, .pMemoryBarriers = &mb}; vkCmdPipelineBarrier2(cb, &d2);
        VkBufferImageCopy bc = {.imageSubresource = {1, 0, 0, 1}, .imageExtent = {32, 16, 1}}; vkCmdCopyImageToBuffer(cb, ti, VK_IMAGE_LAYOUT_GENERAL, db, 1, &bc); vkCmdPipelineBarrier2(cb, &d2); CK(vkEndCommandBuffer(cb));
        VkSubmitInfo si = {VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = 1, .pCommandBuffers = &cb}; CK(vkQueueSubmit(q, 1, &si, 0)); CK(vkQueueWaitIdle(q));
        for (int i = 0; i < 12 * 32; i += 16) {
            int t = i / 32, wrong = 0, first = -1; float fw = 0; char *base = (char *)up;
            for (int n = 0; n < 64; n++) { int c = n & 3, o = (n >> 2) * (t / 4 == 1 ? 4 : 2); float w = 0; if (c <= t % 4) { if (t / 4 == 1) memcpy(&w, base + o + 4 * c, 4); else { uint16_t h; memcpy(&h, base + o + 2 * c, 2); w = t / 4 ? (int16_t)h : ldexpf(1024 + (h & 1023), (h >> 10 & 31) - 25); } }
                if (down[(i + (n >> 2)) * 4 + c] != w) { wrong++; if (first < 0) first = n, fw = w; } }
            static const char *nm[] = {"half", "float", "short"}; if (wrong) printf("%s shader, %s offset, %s%d: %d of 64 wrong, first offset %d component %d: %g, want %g\n", k ? "fragment" : "vertex", i & 16 ? "computed" : "constant", nm[t / 4], t % 4 + 1, wrong, (first >> 2) * (t / 4 == 1 ? 4 : 2), first & 3, down[i * 4 + first], fw); bad += wrong;
        }
    }
    printf("smallload: %d wrong\n", bad); return bad != 0;
}
