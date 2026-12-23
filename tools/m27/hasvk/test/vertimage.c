/* vertimage [PART OF A NAME]: storage images read in a vertex shader (patch 0005), uniform vectors across 16 bytes (patch 0006): formats, a mip level, a layer, 3D, cube, buffer and 1D, each filled twice with
 * other contents, so that a texture cache left as it was shows. One line a case; ends with the number of wrong pixels. SPDX-License-Identifier: MIT */
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <vulkan/vulkan.h>
#include "vertimage.inc"
#define CK(x) do { VkResult r_ = (x); if (r_) { fprintf(stderr, "vertimage: %s = %d\n", #x, r_); exit(3); } } while (0)
static VkDevice d; static VkPhysicalDeviceMemoryProperties mp;
enum { U32, UN8, F16, F32, S8, U16, S32 };
static const struct { const char *name; const uint32_t *vs; size_t len; VkFormat f; int enc, comps, w, h, z, layers; VkImageType t; VkImageViewType vt; int mip, layer; float size[4]; } cases[] = {
#define VS(n) vs_##n, sizeof vs_##n
    {"r32ui", VS(0), VK_FORMAT_R32_UINT, U32, 1, 8, 8, 1, 1, VK_IMAGE_TYPE_2D, VK_IMAGE_VIEW_TYPE_2D, 0, 0, {8, 8}},
    {"rgba8, mip level 1", VS(1), VK_FORMAT_R8G8B8A8_UNORM, UN8, 4, 8, 8, 1, 1, VK_IMAGE_TYPE_2D, VK_IMAGE_VIEW_TYPE_2D, 1, 0, {8, 8}},
    {"rgba16f, layers 2 and 3", VS(2), VK_FORMAT_R16G16B16A16_SFLOAT, F16, 4, 8, 8, 1, 2, VK_IMAGE_TYPE_2D, VK_IMAGE_VIEW_TYPE_2D_ARRAY, 0, 2, {8, 8, 2}},
    {"rgba32f, 3D", VS(3), VK_FORMAT_R32G32B32A32_SFLOAT, F32, 4, 8, 8, 3, 1, VK_IMAGE_TYPE_3D, VK_IMAGE_VIEW_TYPE_3D, 0, 0, {8, 8, 3}},
    {"r16f, mip level 2, layer 1", VS(4), VK_FORMAT_R16_SFLOAT, F16, 1, 8, 8, 1, 1, VK_IMAGE_TYPE_2D, VK_IMAGE_VIEW_TYPE_2D, 2, 1, {8, 8}},
    {"rgba8i", VS(5), VK_FORMAT_R8G8B8A8_SINT, S8, 4, 8, 8, 1, 1, VK_IMAGE_TYPE_2D, VK_IMAGE_VIEW_TYPE_2D, 0, 0, {8, 8}},
    {"r32f, buffer", VS(7), VK_FORMAT_R32_SFLOAT, F32, 1, 192, 1, 1, 0, 0, 0, 0, 0, {192}},
    {"r32i, 1D", VS(8), VK_FORMAT_R32_SINT, S32, 1, 8, 1, 1, 1, VK_IMAGE_TYPE_1D, VK_IMAGE_VIEW_TYPE_1D, 0, 0, {8}},
    {"uniform vec3 across 16 bytes", VS(9), VK_FORMAT_UNDEFINED, F32, 3, 8, 1, 1, -1, 0, 0, 0, 0, {8, 8}},
    {"rgba16ui, cube", VS(6), VK_FORMAT_R16G16B16A16_UINT, U16, 4, 8, 8, 1, 6, VK_IMAGE_TYPE_2D, VK_IMAGE_VIEW_TYPE_CUBE, 0, 0, {8, 8}},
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
    VkDeviceMemory m = mem(r, VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT); CK(vkBindBufferMemory(d, b, m, 0)); if (map) CK(vkMapMemory(d, m, 0, VK_WHOLE_SIZE, 0, map)); return b;
}
/* component c of texel n in round r: writes it to p, returns its size; *want = what the shader must read */
static int texel(int enc, int n, int c, int r, uint8_t *p, float *want)
{
    uint32_t k = (n * 4 + c) * 37 + r * 101 + 5;
    switch (enc) {
    case U32: case S32: { int32_t v = k * 3 + 70000; if (enc == S32 && n & 1) v = -v; memcpy(p, &v, 4); *want = v; return 4; }
    case UN8: *p = k; *want = *p / 255.f; return 1;
    case S8: *p = k; *want = (int8_t)*p; return 1;
    case U16: { uint16_t v = k; memcpy(p, &v, 2); *want = v; return 2; }
    case F32: { float v = k * .125f - 7; memcpy(p, &v, 4); *want = v; return 4; }
    default: { uint16_t v = (n + c & 1) << 15 | (10 + k % 9) << 10 | k * 7 % 1024; memcpy(p, &v, 2); *want = ldexpf(1024 + k * 7 % 1024, (int)(10 + k % 9) - 25) * (n + c & 1 ? -1 : 1); return 2; }
    }
}
int main(int argc, char **argv)
{
    VkApplicationInfo ai = {VK_STRUCTURE_TYPE_APPLICATION_INFO, .apiVersion = VK_API_VERSION_1_3}; VkInstanceCreateInfo ic = {VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .pApplicationInfo = &ai};
    VkInstance in; CK(vkCreateInstance(&ic, 0, &in)); uint32_t one = 1; VkPhysicalDevice pd; VkResult er = vkEnumeratePhysicalDevices(in, &one, &pd); if (er < 0 || !one) { fprintf(stderr, "vertimage: no device\n"); return 3; }
    VkPhysicalDeviceProperties pp; vkGetPhysicalDeviceProperties(pd, &pp); vkGetPhysicalDeviceMemoryProperties(pd, &mp); printf("%s\n", pp.deviceName);
    float pr = 1; VkDeviceQueueCreateInfo qc = {VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, .queueCount = 1, .pQueuePriorities = &pr};
    VkPhysicalDeviceVulkan12Features f2 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES, .scalarBlockLayout = 1}; VkPhysicalDeviceVulkan13Features f3 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES, &f2, .synchronization2 = 1, .dynamicRendering = 1};
    VkPhysicalDeviceFeatures f = {.shaderStorageImageExtendedFormats = 1};
    VkDeviceCreateInfo dc = {VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, &f3, .queueCreateInfoCount = 1, .pQueueCreateInfos = &qc, .pEnabledFeatures = &f}; CK(vkCreateDevice(pd, &dc, 0, &d)); VkQueue q; vkGetDeviceQueue(d, 0, 0, &q);
    VkImageCreateInfo tc = {VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .imageType = VK_IMAGE_TYPE_2D, .format = VK_FORMAT_R32G32B32A32_SFLOAT, .extent = {16, 16, 1}, .mipLevels = 1, .arrayLayers = 1, .samples = 1, .usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT};
    VkImage ti; VkMemoryRequirements r; CK(vkCreateImage(d, &tc, 0, &ti)); vkGetImageMemoryRequirements(d, ti, &r); CK(vkBindImageMemory(d, ti, mem(r, 0), 0)); VkImageViewCreateInfo tv = {VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO, .image = ti, .viewType = VK_IMAGE_VIEW_TYPE_2D, .format = tc.format, .subresourceRange = {1, 0, 1, 0, 1}};
    VkImageView tiv; CK(vkCreateImageView(d, &tv, 0, &tiv)); uint8_t *up; float *down; VkBuffer ub = buf(65536, VK_BUFFER_USAGE_TRANSFER_SRC_BIT, (void **)&up), db = buf(16 * 16 * 16, VK_BUFFER_USAGE_TRANSFER_DST_BIT, (void **)&down);
    VkShaderModuleCreateInfo sm = {VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO, 0, 0, sizeof fs, fs}; VkShaderModule fm; CK(vkCreateShaderModule(d, &sm, 0, &fm));
    VkCommandPoolCreateInfo cp = {VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO}; VkCommandPool pool; CK(vkCreateCommandPool(d, &cp, 0, &pool)); int bad = 0;
    for (size_t k = 0; k < sizeof cases / sizeof *cases; k++) {
        if (argc > 1 && !strstr(cases[k].name, argv[1])) continue;
        const int ubo = cases[k].layers < 0, isb = cases[k].layers <= 0, mip = cases[k].mip, n = cases[k].w * cases[k].h * cases[k].z * (isb ? 1 : cases[k].layers); const VkDescriptorType dt = ubo ? VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER : isb ? VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER : VK_DESCRIPTOR_TYPE_STORAGE_IMAGE;
        VkImage im = 0; VkImageView iv = 0; VkBuffer sb = 0; VkBufferView bv = 0;
        if (ubo) sb = buf(8 + n * 12, VK_BUFFER_USAGE_UNIFORM_BUFFER_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT, 0);
        else if (isb) { sb = buf(n * 4, VK_BUFFER_USAGE_STORAGE_TEXEL_BUFFER_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT, 0); VkBufferViewCreateInfo c = {VK_STRUCTURE_TYPE_BUFFER_VIEW_CREATE_INFO, .buffer = sb, .format = cases[k].f, .range = VK_WHOLE_SIZE}; CK(vkCreateBufferView(d, &c, 0, &bv)); }
        else {
            VkImageCreateInfo c = {VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .flags = cases[k].vt == VK_IMAGE_VIEW_TYPE_CUBE ? VK_IMAGE_CREATE_CUBE_COMPATIBLE_BIT : 0, .imageType = cases[k].t, .format = cases[k].f, .extent = {cases[k].w << mip, cases[k].h > 1 ? cases[k].h << mip : 1, cases[k].z}, .mipLevels = mip + 1, .arrayLayers = cases[k].layer + cases[k].layers, .samples = 1, .usage = VK_IMAGE_USAGE_STORAGE_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT};
            CK(vkCreateImage(d, &c, 0, &im)); vkGetImageMemoryRequirements(d, im, &r); CK(vkBindImageMemory(d, im, mem(r, 0), 0));
            VkImageViewCreateInfo vc = {VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO, .image = im, .viewType = cases[k].vt, .format = cases[k].f, .subresourceRange = {1, mip, 1, cases[k].layer, cases[k].layers}}; CK(vkCreateImageView(d, &vc, 0, &iv));
        }
        VkDescriptorSetLayoutBinding lb = {0, dt, 1, VK_SHADER_STAGE_VERTEX_BIT}; VkDescriptorSetLayoutCreateInfo lc = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO, .bindingCount = 1, .pBindings = &lb}; VkDescriptorSetLayout sl; CK(vkCreateDescriptorSetLayout(d, &lc, 0, &sl));
        VkDescriptorPoolSize ps = {dt, 1}; VkDescriptorPoolCreateInfo pc = {VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO, .maxSets = 1, .poolSizeCount = 1, .pPoolSizes = &ps}; VkDescriptorPool dp; CK(vkCreateDescriptorPool(d, &pc, 0, &dp));
        VkDescriptorSetAllocateInfo sa = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO, 0, dp, 1, &sl}; VkDescriptorSet ds; CK(vkAllocateDescriptorSets(d, &sa, &ds)); VkDescriptorImageInfo ii = {0, iv, VK_IMAGE_LAYOUT_GENERAL};
        VkDescriptorBufferInfo bi2 = {sb, 0, VK_WHOLE_SIZE}; VkWriteDescriptorSet w = {VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, .dstSet = ds, .descriptorCount = 1, .descriptorType = dt, .pImageInfo = &ii, .pTexelBufferView = &bv, .pBufferInfo = &bi2}; vkUpdateDescriptorSets(d, 1, &w, 0, 0);
        VkPipelineLayoutCreateInfo plc = {VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .setLayoutCount = 1, .pSetLayouts = &sl}; VkPipelineLayout pl; CK(vkCreatePipelineLayout(d, &plc, 0, &pl));
        sm.codeSize = cases[k].len; sm.pCode = cases[k].vs; VkShaderModule vm; CK(vkCreateShaderModule(d, &sm, 0, &vm));
        VkPipelineShaderStageCreateInfo st[2] = {{VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_VERTEX_BIT, .module = vm, .pName = "main"}, {VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_FRAGMENT_BIT, .module = fm, .pName = "main"}};
        VkPipelineVertexInputStateCreateInfo vi = {VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO}; VkPipelineInputAssemblyStateCreateInfo ia = {VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO, .topology = VK_PRIMITIVE_TOPOLOGY_POINT_LIST};
        VkViewport vp = {0, 0, 16, 16, 0, 1}; VkRect2D sc = {{0, 0}, {16, 16}}; VkPipelineViewportStateCreateInfo vs = {VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO, 0, 0, 1, &vp, 1, &sc};
        VkPipelineRasterizationStateCreateInfo rs = {VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO, .lineWidth = 1}; VkPipelineMultisampleStateCreateInfo ms = {VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO, .rasterizationSamples = 1};
        VkPipelineColorBlendAttachmentState ba = {.colorWriteMask = 15}; VkPipelineColorBlendStateCreateInfo bs = {VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO, .attachmentCount = 1, .pAttachments = &ba}; VkPipelineRenderingCreateInfo rn = {VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO, .colorAttachmentCount = 1, .pColorAttachmentFormats = &tc.format};
        VkGraphicsPipelineCreateInfo gp = {VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO, &rn, .stageCount = 2, .pStages = st, .pVertexInputState = &vi, .pInputAssemblyState = &ia, .pViewportState = &vs, .pRasterizationState = &rs, .pMultisampleState = &ms, .pColorBlendState = &bs, .layout = pl}; VkPipeline pi; CK(vkCreateGraphicsPipelines(d, 0, 1, &gp, 0, &pi));
        for (int round = 0; round < 3; round++) {
            float want[256][4]; uint8_t *p = up + 8 * ubo; for (int i = 0; i < 256; i++) { want[i][0] = want[i][1] = want[i][2] = 0; want[i][3] = 1; }
            for (int i = 0; i < n; i++) for (int c = 0; c < cases[k].comps; c++) { float v; p += texel(cases[k].enc, i, c, round, p, &v); if (i < 255) want[i][c] = v; }
            memcpy(want[255], cases[k].size, 16);
            VkCommandBufferAllocateInfo ca = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, 0, pool, 0, 1}; VkCommandBuffer cb; CK(vkAllocateCommandBuffers(d, &ca, &cb)); VkCommandBufferBeginInfo bi = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO}; CK(vkBeginCommandBuffer(cb, &bi));
            VkImageMemoryBarrier2 ib[2] = {{VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2, 0, VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT, 0, VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT, VK_ACCESS_2_COLOR_ATTACHMENT_WRITE_BIT, 0, VK_IMAGE_LAYOUT_GENERAL, 0, 0, ti, {1, 0, 1, 0, 1}},
                {VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2, 0, VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT, 0, VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT, VK_ACCESS_2_TRANSFER_WRITE_BIT, round ? VK_IMAGE_LAYOUT_GENERAL : 0, VK_IMAGE_LAYOUT_GENERAL, 0, 0, im, {1, 0, VK_REMAINING_MIP_LEVELS, 0, VK_REMAINING_ARRAY_LAYERS}}};
            VkDependencyInfo di = {VK_STRUCTURE_TYPE_DEPENDENCY_INFO, .imageMemoryBarrierCount = isb ? 1 : 2, .pImageMemoryBarriers = ib}; vkCmdPipelineBarrier2(cb, &di);
            if (isb) { VkBufferCopy bc = {0, 0, ubo ? 8 + n * 12 : n * 4}; vkCmdCopyBuffer(cb, ub, sb, 1, &bc); }
            else { VkBufferImageCopy bc = {.imageSubresource = {1, mip, cases[k].layer, cases[k].layers}, .imageExtent = {cases[k].w, cases[k].h, cases[k].z}}; vkCmdCopyBufferToImage(cb, ub, im, VK_IMAGE_LAYOUT_GENERAL, 1, &bc); }
            VkMemoryBarrier2 mb = {VK_STRUCTURE_TYPE_MEMORY_BARRIER_2, 0, VK_PIPELINE_STAGE_2_TRANSFER_BIT, VK_ACCESS_2_TRANSFER_WRITE_BIT, VK_PIPELINE_STAGE_2_VERTEX_SHADER_BIT, ubo ? VK_ACCESS_2_UNIFORM_READ_BIT : VK_ACCESS_2_SHADER_STORAGE_READ_BIT}; VkDependencyInfo d2 = {VK_STRUCTURE_TYPE_DEPENDENCY_INFO, .memoryBarrierCount = 1, .pMemoryBarriers = &mb}; vkCmdPipelineBarrier2(cb, &d2);
            VkRenderingAttachmentInfo ra = {VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO, .imageView = tiv, .imageLayout = VK_IMAGE_LAYOUT_GENERAL, .loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR, .clearValue = {{{-99, -99, -99, -99}}}}; VkRenderingInfo ri = {VK_STRUCTURE_TYPE_RENDERING_INFO, .renderArea = sc, .layerCount = 1, .colorAttachmentCount = 1, .pColorAttachments = &ra};
            vkCmdBeginRendering(cb, &ri); vkCmdBindPipeline(cb, 0, pi); vkCmdBindDescriptorSets(cb, 0, pl, 0, 1, &ds, 0, 0); vkCmdDraw(cb, n < 255 ? n : 255, 1, 0, 0); vkCmdDraw(cb, 1, 1, 255, 0); vkCmdEndRendering(cb);
            mb = (VkMemoryBarrier2){VK_STRUCTURE_TYPE_MEMORY_BARRIER_2, 0, VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT, VK_ACCESS_2_MEMORY_WRITE_BIT, VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT, VK_ACCESS_2_MEMORY_READ_BIT}; vkCmdPipelineBarrier2(cb, &d2);
            VkBufferImageCopy bc = {.imageSubresource = {1, 0, 0, 1}, .imageExtent = {16, 16, 1}}; vkCmdCopyImageToBuffer(cb, ti, VK_IMAGE_LAYOUT_GENERAL, db, 1, &bc); mb.dstStageMask = VK_PIPELINE_STAGE_2_HOST_BIT; mb.dstAccessMask = VK_ACCESS_2_HOST_READ_BIT; vkCmdPipelineBarrier2(cb, &d2); CK(vkEndCommandBuffer(cb));
            VkSubmitInfo si = {VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = 1, .pCommandBuffers = &cb}; CK(vkQueueSubmit(q, 1, &si, 0)); CK(vkQueueWaitIdle(q));
            int wrong = 0, first = -1; for (int i = 0; i < 256; i++) if (i < n || i == 255) for (int c = 0; c < 4; c++) if (fabsf(down[i * 4 + c] - want[i][c]) > 1e-6f * fabsf(want[i][c])) { wrong++; if (first < 0) first = i * 4 + c; }
            printf("%-28s round %d: %d wrong", cases[k].name, round, wrong); if (wrong) printf(", first texel %d.%d: %g, want %g", first / 4, first % 4, down[first], want[0][first]); puts(""); bad += wrong;
        }
    }
    printf("vertimage: %d wrong\n", bad); return bad != 0;
}
