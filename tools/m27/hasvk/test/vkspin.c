/* vkspin FRAMES [OUT.rgba [EVERY]]: turning cubes, drawn off screen (640 x 480, colour and depth, tiled), copied to memory each frame. Every EVERYth
 * frame is appended to OUT as raw RGBA. Prints a checksum of all frames and the time. Shaders: ../../virtio3d/vktri/cube.vert, cube.frag. SPDX-License-Identifier: MIT */
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <vulkan/vulkan.h>
static const uint32_t vsc[] = {
#include "cube.vert.inc"
}, fsc[] = {
#include "cube.frag.inc"
};
#define W 640
#define H 480
#define CK(x) do { VkResult r_ = (x); if (r_) { fprintf(stderr, "vkspin: %s = %d\n", #x, r_); exit(3); } } while (0)
static VkDevice d; static VkPhysicalDeviceMemoryProperties mp;
static VkDeviceMemory mem(VkMemoryRequirements r, VkMemoryPropertyFlags w)
{
    VkMemoryAllocateInfo a = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, 0, r.size}; VkDeviceMemory m;
    while (!((r.memoryTypeBits >> a.memoryTypeIndex & 1) && (mp.memoryTypes[a.memoryTypeIndex].propertyFlags & w) == w)) a.memoryTypeIndex++;
    CK(vkAllocateMemory(d, &a, 0, &m)); return m;
}
static VkImageView img(VkFormat f, VkImageUsageFlags u, VkImageAspectFlags as, VkImage *im)
{
    VkImageCreateInfo c = {VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .imageType = VK_IMAGE_TYPE_2D, .format = f, .extent = {W, H, 1}, .mipLevels = 1, .arrayLayers = 1, .samples = 1, .usage = u};
    VkMemoryRequirements r; VkImageView v; CK(vkCreateImage(d, &c, 0, im)); vkGetImageMemoryRequirements(d, *im, &r); CK(vkBindImageMemory(d, *im, mem(r, 0), 0));
    VkImageViewCreateInfo vc = {VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO, .image = *im, .viewType = VK_IMAGE_VIEW_TYPE_2D, .format = f, .subresourceRange = {as, 0, 1, 0, 1}};
    CK(vkCreateImageView(d, &vc, 0, &v)); return v;
}
static void mul(const float *a, const float *b, float *o) { for (int c = 0; c < 4; c++) for (int r = 0; r < 4; r++) { o[c * 4 + r] = 0; for (int k = 0; k < 4; k++) o[c * 4 + r] += a[k * 4 + r] * b[c * 4 + k]; } }
static void matrices(double t, float x, float *m)
{
    float ca = cosf(t), sa = sinf(t), cb = cosf(.6 * t + .4), sb = sinf(.6 * t + .4), f = 1.8f, n = .1f, z = 10;
    float ry[16] = {ca, 0, -sa, 0, 0, 1, 0, 0, sa, 0, ca, 0, 0, 0, 0, 1}, rx[16] = {1, 0, 0, 0, 0, cb, sb, 0, 0, -sb, cb, 0, 0, 0, 0, 1};
    float p[16] = {f * H / W, 0, 0, 0, 0, f, 0, 0, 0, 0, z / (n - z), -1, 0, 0, n * z / (n - z), 0}, tr[16] = {1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, x, 0, -3.2f, 1}, a[16];
    mul(ry, rx, m + 16); mul(tr, m + 16, a); mul(p, a, m);
}
int main(int c, char **v)
{
    int n = c > 1 ? atoi(v[1]) : 60, every = c > 3 ? atoi(v[3]) : 1; FILE *o = c > 2 ? fopen(v[2], "wb") : 0;
    VkApplicationInfo ai = {VK_STRUCTURE_TYPE_APPLICATION_INFO, .apiVersion = VK_API_VERSION_1_1}; VkInstanceCreateInfo ic = {VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .pApplicationInfo = &ai};
    VkInstance in; CK(vkCreateInstance(&ic, 0, &in)); uint32_t one = 1; VkPhysicalDevice pd; VkResult er = vkEnumeratePhysicalDevices(in, &one, &pd); if (er < 0 || !one) { fprintf(stderr, "vkspin: no device\n"); return 3; }
    VkPhysicalDeviceProperties pp; vkGetPhysicalDeviceProperties(pd, &pp); vkGetPhysicalDeviceMemoryProperties(pd, &mp);
    float pr = 1; VkDeviceQueueCreateInfo qc = {VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, .queueCount = 1, .pQueuePriorities = &pr}; VkDeviceCreateInfo dc = {VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, .queueCreateInfoCount = 1, .pQueueCreateInfos = &qc};
    CK(vkCreateDevice(pd, &dc, 0, &d)); VkQueue q; vkGetDeviceQueue(d, 0, 0, &q);
    VkImage ci, zi; VkImageView iv[2] = {img(VK_FORMAT_R8G8B8A8_UNORM, VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT, VK_IMAGE_ASPECT_COLOR_BIT, &ci), img(VK_FORMAT_D32_SFLOAT, VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT, VK_IMAGE_ASPECT_DEPTH_BIT, &zi)};
    VkBufferCreateInfo bc = {VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .size = W * H * 4, .usage = VK_BUFFER_USAGE_TRANSFER_DST_BIT}; VkBuffer b; VkMemoryRequirements r; CK(vkCreateBuffer(d, &bc, 0, &b)); vkGetBufferMemoryRequirements(d, b, &r);
    VkDeviceMemory bm = mem(r, VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT); uint8_t *map; CK(vkBindBufferMemory(d, b, bm, 0)); CK(vkMapMemory(d, bm, 0, VK_WHOLE_SIZE, 0, (void **)&map));
    VkAttachmentDescription at[2] = {{0, VK_FORMAT_R8G8B8A8_UNORM, 1, VK_ATTACHMENT_LOAD_OP_CLEAR, VK_ATTACHMENT_STORE_OP_STORE, 2, 1, 0, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL}, {0, VK_FORMAT_D32_SFLOAT, 1, VK_ATTACHMENT_LOAD_OP_CLEAR, VK_ATTACHMENT_STORE_OP_DONT_CARE, 2, 1, 0, VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL}};
    VkAttachmentReference cr = {0, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL}, zr = {1, VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL}; VkSubpassDescription sp = {.colorAttachmentCount = 1, .pColorAttachments = &cr, .pDepthStencilAttachment = &zr};
    VkSubpassDependency dep = {0, VK_SUBPASS_EXTERNAL, VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT, VK_ACCESS_TRANSFER_READ_BIT};
    VkRenderPassCreateInfo rc = {VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO, 0, 0, 2, at, 1, &sp, 1, &dep}; VkRenderPass rp; CK(vkCreateRenderPass(d, &rc, 0, &rp));
    VkFramebufferCreateInfo fc = {VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO, 0, 0, rp, 2, iv, W, H, 1}; VkFramebuffer fb; CK(vkCreateFramebuffer(d, &fc, 0, &fb));
    VkPushConstantRange pcr = {VK_SHADER_STAGE_VERTEX_BIT, 0, 128}; VkPipelineLayoutCreateInfo lc = {VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .pushConstantRangeCount = 1, .pPushConstantRanges = &pcr}; VkPipelineLayout pl; CK(vkCreatePipelineLayout(d, &lc, 0, &pl));
    VkShaderModuleCreateInfo sm = {VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO, 0, 0, sizeof vsc, vsc}; VkShaderModule ms[2]; CK(vkCreateShaderModule(d, &sm, 0, ms)); sm.codeSize = sizeof fsc; sm.pCode = fsc; CK(vkCreateShaderModule(d, &sm, 0, ms + 1));
    VkPipelineShaderStageCreateInfo st[2] = {{VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_VERTEX_BIT, .module = ms[0], .pName = "main"}, {VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_FRAGMENT_BIT, .module = ms[1], .pName = "main"}};
    VkPipelineVertexInputStateCreateInfo vi = {VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO}; VkPipelineInputAssemblyStateCreateInfo ia = {VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO, .topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST};
    VkViewport vp = {0, 0, W, H, 0, 1}; VkRect2D sc = {{0, 0}, {W, H}}; VkPipelineViewportStateCreateInfo vs = {VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO, 0, 0, 1, &vp, 1, &sc};
    VkPipelineRasterizationStateCreateInfo rs = {VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO, .lineWidth = 1}; VkPipelineMultisampleStateCreateInfo mss = {VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO, .rasterizationSamples = 1};
    VkPipelineDepthStencilStateCreateInfo ds = {VK_STRUCTURE_TYPE_PIPELINE_DEPTH_STENCIL_STATE_CREATE_INFO, .depthTestEnable = 1, .depthWriteEnable = 1, .depthCompareOp = VK_COMPARE_OP_LESS};
    VkPipelineColorBlendAttachmentState ba = {.colorWriteMask = 15}; VkPipelineColorBlendStateCreateInfo bs = {VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO, .attachmentCount = 1, .pAttachments = &ba};
    VkGraphicsPipelineCreateInfo gp = {VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO, .stageCount = 2, .pStages = st, .pVertexInputState = &vi, .pInputAssemblyState = &ia, .pViewportState = &vs, .pRasterizationState = &rs, .pMultisampleState = &mss, .pDepthStencilState = &ds, .pColorBlendState = &bs, .layout = pl, .renderPass = rp};
    VkPipeline pi; CK(vkCreateGraphicsPipelines(d, 0, 1, &gp, 0, &pi));
    VkCommandPoolCreateInfo cp = {VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO, .flags = VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT}; VkCommandPool pool; CK(vkCreateCommandPool(d, &cp, 0, &pool));
    VkCommandBufferAllocateInfo ca = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, 0, pool, 0, 1}; VkCommandBuffer cb; CK(vkAllocateCommandBuffers(d, &ca, &cb)); VkFenceCreateInfo fci = {VK_STRUCTURE_TYPE_FENCE_CREATE_INFO}; VkFence fe; CK(vkCreateFence(d, &fci, 0, &fe));
    struct timespec t0, t1; clock_gettime(CLOCK_MONOTONIC, &t0); uint64_t sum = 1469598103934665603ull;
    for (int i = 0; i < n; i++) {
        VkCommandBufferBeginInfo bi = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO}; CK(vkBeginCommandBuffer(cb, &bi)); VkClearValue cv[2] = {{{{.06f, .07f, .1f, 1}}}, {.depthStencil = {1, 0}}};
        VkRenderPassBeginInfo rb = {VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO, 0, rp, fb, sc, 2, cv}; vkCmdBeginRenderPass(cb, &rb, 0); vkCmdBindPipeline(cb, 0, pi);
        for (int k = 0; k < 3; k++) { float m[32]; matrices(i * .035 + k * 1.3, (k - 1) * .75f, m); vkCmdPushConstants(cb, pl, 1, 0, 128, m); vkCmdDraw(cb, 36, 1, 0, 0); }
        vkCmdEndRenderPass(cb); VkBufferImageCopy bic = {.imageSubresource = {1, 0, 0, 1}, .imageExtent = {W, H, 1}}; vkCmdCopyImageToBuffer(cb, ci, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, b, 1, &bic);
        VkMemoryBarrier mb = {VK_STRUCTURE_TYPE_MEMORY_BARRIER, 0, VK_ACCESS_TRANSFER_WRITE_BIT, VK_ACCESS_HOST_READ_BIT}; vkCmdPipelineBarrier(cb, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_HOST_BIT, 0, 1, &mb, 0, 0, 0, 0); CK(vkEndCommandBuffer(cb));
        VkSubmitInfo si = {VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = 1, .pCommandBuffers = &cb}; CK(vkQueueSubmit(q, 1, &si, fe)); CK(vkWaitForFences(d, 1, &fe, 1, 10000000000ull)); CK(vkResetFences(d, 1, &fe));
        for (int k = 0; k < W * H; k++) sum = (sum ^ ((uint32_t *)map)[k]) * 1099511628211ull;
        if (o && i % every == 0) fwrite(map, 4, W * H, o);
    }
    clock_gettime(CLOCK_MONOTONIC, &t1); double s = t1.tv_sec - t0.tv_sec + (t1.tv_nsec - t0.tv_nsec) / 1e9;
    printf("vkspin: %s: %d frames, sum %016llx, %.2f s, %.0f frames a second\n", pp.deviceName, n, (unsigned long long)sum, s, n / s); if (o) fclose(o);
    vkDestroyDevice(d, 0); vkDestroyInstance(in, 0); return 0;
}
