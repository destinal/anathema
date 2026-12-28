/* vkcase: the shaders of our Metal suite (tools/m27/metal/fixtures/msl/render.metal, through our own translator)
 * drawn as r2test's cases do it, compared with r2test's own reference picture:
 *   g1       BGRA8 256x256, clear .2 .4 .6, vertices read by address; coverage exact to the pixel
 *   stagein  RGBA8 64x64, float2 + uchar4 normalized from a vertex buffer, a constant buffer (here the fixture's 80 bytes)
 * r2test itself needs macOS and Metal: this shows only what lies below it. */
#include <math.h>
#include <stdlib.h>
#include "vkt.h"
#include "checktri.h"
#include "tri_vs.spv.h"
#include "tri_fs.spv.h"
#include "stagein_vs.spv.h"
#include "stagein_fs.spv.h"

static VkPipelineLayout lay;
static struct { VkBuffer b; char *p; } args, data;
static VkPipelineShaderStageCreateInfo named(VkShaderStageFlagBits s, const uint32_t *w, size_t n, const char *name)
{
   VkPipelineShaderStageCreateInfo i = stage(s, w, n);
   i.pName = name;
   return i;
}

static int draw(const char *name, int W, int H, VkFormat f, const float *clear, VkPipelineShaderStageCreateInfo *st, int fetch)
{
   VkImageCreateInfo ic = { VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .imageType = VK_IMAGE_TYPE_2D, .format = f, .extent = { W, H, 1 }, .mipLevels = 1, .arrayLayers = 1, .samples = 1,
      .usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT };
   VkImage im; VkImageView v; VkMemoryRequirements r; uint8_t *o;
   OK(vkCreateImage(d, &ic, 0, &im));
   vkGetImageMemoryRequirements(d, im, &r);
   OK(vkBindImageMemory(d, im, mem(r, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT), 0));
   VkImageSubresourceRange all = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1 };
   VkImageViewCreateInfo vc = { VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO, .image = im, .viewType = VK_IMAGE_VIEW_TYPE_2D, .format = f, .subresourceRange = all };
   OK(vkCreateImageView(d, &vc, 0, &v));
   VkBuffer bo = buffer(W * H * 4, VK_BUFFER_USAGE_TRANSFER_DST_BIT, &o);
   memset(o, 0xee, W * H * 4);

   VkVertexInputBindingDescription bind = { 0, 12, VK_VERTEX_INPUT_RATE_VERTEX };
   VkVertexInputAttributeDescription at[2] = { { 0, 0, VK_FORMAT_R32G32_SFLOAT, 0 }, { 1, 0, VK_FORMAT_R8G8B8A8_UNORM, 8 } };
   VkPipelineVertexInputStateCreateInfo vi = { VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO, 0, 0, fetch, &bind, fetch * 2, at };
   VkPipelineInputAssemblyStateCreateInfo ia = { VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO, .topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST };
   VkViewport vp = { 0, H, W, -H, 0, 1 };   /* Metal's up is up */
   VkRect2D sr = { { 0, 0 }, { W, H } };
   VkPipelineViewportStateCreateInfo vps = { VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO, 0, 0, 1, &vp, 1, &sr };
   VkPipelineRasterizationStateCreateInfo rs = { VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO, .lineWidth = 1 };
   VkPipelineMultisampleStateCreateInfo ms = { VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO, .rasterizationSamples = 1 };
   VkPipelineColorBlendAttachmentState ba = { .colorWriteMask = 15 };
   VkPipelineColorBlendStateCreateInfo cb = { VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO, .attachmentCount = 1, .pAttachments = &ba };
   VkPipelineRenderingCreateInfo ri = { VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO, .colorAttachmentCount = 1, .pColorAttachmentFormats = &f };
   VkGraphicsPipelineCreateInfo gp = { VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO, .pNext = &ri, .stageCount = 2, .pStages = st, .pVertexInputState = &vi, .pInputAssemblyState = &ia,
      .pViewportState = &vps, .pRasterizationState = &rs, .pMultisampleState = &ms, .pColorBlendState = &cb, .layout = lay };
   VkPipeline pl;
   OK(vkCreateGraphicsPipelines(d, 0, 1, &gp, 0, &pl));

   VkCommandBuffer c = begin();
   VkImageMemoryBarrier b = { VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER, .dstAccessMask = VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT, .newLayout = VK_IMAGE_LAYOUT_GENERAL, .image = im, .subresourceRange = all };
   vkCmdPipelineBarrier(c, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 0, 0, 0, 0, 1, &b);
   VkRenderingAttachmentInfo ra = { VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO, .imageView = v, .imageLayout = VK_IMAGE_LAYOUT_GENERAL, .loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR };
   memcpy(ra.clearValue.color.float32, clear, 16);
   VkRenderingInfo rd = { VK_STRUCTURE_TYPE_RENDERING_INFO, .renderArea = sr, .layerCount = 1, .colorAttachmentCount = 1, .pColorAttachments = &ra };
   uint64_t pc[2] = { address(args.b), address(args.b) };
   VkDeviceSize zero = 0;
   vkCmdBeginRendering(c, &rd);
   vkCmdBindPipeline(c, VK_PIPELINE_BIND_POINT_GRAPHICS, pl);
   vkCmdPushConstants(c, lay, VK_SHADER_STAGE_VERTEX_BIT | VK_SHADER_STAGE_FRAGMENT_BIT, 0, 16, pc);
   if (fetch) vkCmdBindVertexBuffers(c, 0, 1, &data.b, &zero);
   vkCmdDraw(c, 3, 1, 0, 0);
   vkCmdEndRendering(c);
   b.oldLayout = b.newLayout; b.srcAccessMask = VK_ACCESS_MEMORY_WRITE_BIT;
   vkCmdPipelineBarrier(c, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 0, 0, 0, 0, 1, &b);
   VkBufferImageCopy cr = { .imageSubresource = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1 }, .imageExtent = ic.extent };
   vkCmdCopyImageToBuffer(c, im, VK_IMAGE_LAYOUT_GENERAL, bo, 1, &cr);
   run(c);
   if (recording()) return 0;
   int edge, checked, bad = checkTriangle(o, W, H, W * 4, f == VK_FORMAT_B8G8R8A8_UNORM, kPos, kCol, (float *)clear, &edge, &checked);
   printf("%s: %d of %d pixels wrong, %d coverage differences: %s\n", name, bad, checked, edge, bad || edge ? "FAIL" : "pass");
   return bad || edge;
}

int main(void)
{
   start();
   VkPushConstantRange pr = { VK_SHADER_STAGE_VERTEX_BIT | VK_SHADER_STAGE_FRAGMENT_BIT, 0, 16 };
   VkPipelineLayoutCreateInfo lc = { VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .pushConstantRangeCount = 1, .pPushConstantRanges = &pr };
   OK(vkCreatePipelineLayout(d, &lc, 0, &lay));
   args.b = buffer(1024, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT, &args.p);
   data.b = buffer(1024, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT | VK_BUFFER_USAGE_VERTEX_BUFFER_BIT, &data.p);

   /* data: 0 stagein's vertices, 256 its uniforms, 512 tri's places, 576 tri's colours */
   struct { float x, y; uint8_t c[4]; } v[3] = { { -.8f, -.8f, { 255, 0, 0, 255 } }, { .8f, -.8f, { 0, 255, 0, 255 } }, { 0, .8f, { 0, 0, 255, 255 } } };
   float u[20] = { [0] = 1, [5] = 1, [10] = 1, [15] = 1, [16] = .5f };
   memcpy(data.p, v, sizeof v); memcpy(data.p + 256, u, sizeof u); memcpy(data.p + 512, kPos, sizeof kPos); memcpy(data.p + 576, kCol, sizeof kCol);
   /* the table of the translator's shaders: 31 addresses, then 31 lengths */
   memset(args.p, 0, 1024);
   uint64_t *a = (uint64_t *)args.p; uint32_t *n = (uint32_t *)(args.p + 248);
   a[0] = address(data.b) + 512; n[0] = sizeof kPos; a[1] = address(data.b) + 576; n[1] = sizeof kCol; a[2] = address(data.b) + 256; n[2] = sizeof u;

   VkPipelineShaderStageCreateInfo tri[2] = { named(VK_SHADER_STAGE_VERTEX_BIT, tri_vs, sizeof tri_vs, "tri_vs"), named(VK_SHADER_STAGE_FRAGMENT_BIT, tri_fs, sizeof tri_fs, "tri_fs") },
      in[2] = { named(VK_SHADER_STAGE_VERTEX_BIT, stagein_vs, sizeof stagein_vs, "stagein_vs"), named(VK_SHADER_STAGE_FRAGMENT_BIT, stagein_fs, sizeof stagein_fs, "stagein_fs") };
   int bad = draw("g1", 256, 256, VK_FORMAT_B8G8R8A8_UNORM, (float[]){ .2f, .4f, .6f, 1 }, tri, 0);
   bad |= draw("stagein", 64, 64, VK_FORMAT_R8G8B8A8_UNORM, (float[]){ 0, 0, 0, 1 }, in, 1);
   return bad;
}
