/* SPDX-License-Identifier: MIT
 * A fragment shader that stores into a buffer, drawn into one target, then two, then one, in one command buffer. The card counts
 * writable views and colour targets in the same slots, so the view has to move each time. */
#include "vkt.h"
#include "targets.vert.h"
#include "targets.frag.h"
enum { W = 16, H = 16, N = 3 };
static const uint32_t targets[N] = { 1, 2, 1 };
static const VkFormat fmt[2] = { VK_FORMAT_R8G8B8A8_UNORM, VK_FORMAT_R8G8B8A8_UNORM };

int main(void)
{
   start();
   float *t; uint8_t *o;
   VkBuffer bt = buffer(N * W * 4, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT, &t), bo = buffer(2 * W * H * 4, VK_BUFFER_USAGE_TRANSFER_DST_BIT, &o);
   memset(t, 0, N * W * 4);
   VkImage im[2]; VkImageView v[2];
   VkCommandBuffer c = begin();
   for (int i = 0; i < 2; i++) {
      VkImageCreateInfo ic = { VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .imageType = VK_IMAGE_TYPE_2D, .format = fmt[i], .extent = { W, H, 1 }, .mipLevels = 1, .arrayLayers = 1, .samples = 1,
         .usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT };
      VkMemoryRequirements r;
      OK(vkCreateImage(d, &ic, 0, &im[i]));
      vkGetImageMemoryRequirements(d, im[i], &r);
      OK(vkBindImageMemory(d, im[i], mem(r, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT), 0));
      VkImageViewCreateInfo vi = { VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO, .image = im[i], .viewType = VK_IMAGE_VIEW_TYPE_2D, .format = fmt[i], .subresourceRange = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1 } };
      OK(vkCreateImageView(d, &vi, 0, &v[i]));
      VkImageMemoryBarrier b = { VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER, .dstAccessMask = VK_ACCESS_MEMORY_WRITE_BIT, .newLayout = VK_IMAGE_LAYOUT_GENERAL, .image = im[i], .subresourceRange = vi.subresourceRange };
      vkCmdPipelineBarrier(c, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 0, 0, 0, 0, 1, &b);
   }
   VkPushConstantRange pr = { VK_SHADER_STAGE_FRAGMENT_BIT, 0, 16 };
   VkPipelineLayoutCreateInfo pl = { VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .pushConstantRangeCount = 1, .pPushConstantRanges = &pr };
   VkPipelineLayout lay;
   OK(vkCreatePipelineLayout(d, &pl, 0, &lay));
   VkPipelineVertexInputStateCreateInfo vi = { VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO };
   VkPipelineInputAssemblyStateCreateInfo ia = { VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO, .topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST };
   VkViewport vp = { 0, 0, W, H, 0, 1 }; VkRect2D sr = { { 0, 0 }, { W, H } };
   VkPipelineViewportStateCreateInfo vps = { VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO, .viewportCount = 1, .pViewports = &vp, .scissorCount = 1, .pScissors = &sr };
   VkPipelineRasterizationStateCreateInfo rs = { VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO, .lineWidth = 1 };
   VkPipelineMultisampleStateCreateInfo ms = { VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO, .rasterizationSamples = 1 };
   VkPipelineColorBlendAttachmentState cba[2] = { { .colorWriteMask = 15 }, { .colorWriteMask = 15 } };
   VkPipelineShaderStageCreateInfo st[2] = { stage(VK_SHADER_STAGE_VERTEX_BIT, targets_vert, sizeof targets_vert), stage(VK_SHADER_STAGE_FRAGMENT_BIT, targets_frag, sizeof targets_frag) };
   VkMemoryBarrier all = { VK_STRUCTURE_TYPE_MEMORY_BARRIER, .srcAccessMask = VK_ACCESS_MEMORY_WRITE_BIT, .dstAccessMask = VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT };
   for (int i = 0; i < N; i++) {
      VkPipelineColorBlendStateCreateInfo cb = { VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO, .attachmentCount = targets[i], .pAttachments = cba };
      VkPipelineRenderingCreateInfo ri = { VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO, .colorAttachmentCount = targets[i], .pColorAttachmentFormats = fmt };
      VkGraphicsPipelineCreateInfo gp = { VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO, .pNext = &ri, .stageCount = 2, .pStages = st, .pVertexInputState = &vi, .pInputAssemblyState = &ia,
         .pViewportState = &vps, .pRasterizationState = &rs, .pMultisampleState = &ms, .pColorBlendState = &cb, .layout = lay };
      VkPipeline draw;
      OK(vkCreateGraphicsPipelines(d, 0, 1, &gp, 0, &draw));
      struct { VkDeviceAddress t; float a; uint32_t at; } k = { address(bt), (i + 1) * .2f, i * W };
      VkRenderingAttachmentInfo at[2];
      for (int j = 0; j < 2; j++)
         at[j] = (VkRenderingAttachmentInfo){ VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO, .imageView = v[j], .imageLayout = VK_IMAGE_LAYOUT_GENERAL, .loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR };
      VkRenderingInfo r = { VK_STRUCTURE_TYPE_RENDERING_INFO, .renderArea = sr, .layerCount = 1, .colorAttachmentCount = targets[i], .pColorAttachments = at };
      vkCmdBeginRendering(c, &r);
      vkCmdBindPipeline(c, VK_PIPELINE_BIND_POINT_GRAPHICS, draw);
      vkCmdPushConstants(c, lay, VK_SHADER_STAGE_FRAGMENT_BIT, 0, 16, &k);
      vkCmdDraw(c, 3, 1, 0, 0);
      vkCmdEndRendering(c);
      vkCmdPipelineBarrier(c, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 1, &all, 0, 0, 0, 0);
   }
   for (int i = 0; i < 2; i++) {
      VkBufferImageCopy cr = { .bufferOffset = i * W * H * 4, .imageSubresource = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1 }, .imageExtent = { W, H, 1 } };
      vkCmdCopyImageToBuffer(c, im[i], VK_IMAGE_LAYOUT_GENERAL, bo, 1, &cr);
   }
   run(c);
   if (recording()) return 0;

   int bad = 0;
   for (int i = 0; i < N; i++) {
      int wrong = 0;
      for (int x = 0; x < W; x++) { float e = (i + 1) * .2f + x + .5f; wrong += t[i * W + x] < e - .001f || t[i * W + x] > e + .001f; }
      printf("draw %d, %u target%s: %d of %d stored values wrong\n", i, targets[i], targets[i] > 1 ? "s" : "", wrong, W);
      bad += wrong;
   }
   int c0 = 0, c1 = 0;
   for (int i = 0; i < W * H; i++) { c0 += abs(o[i * 4] - 153) > 1; c1 += abs(o[(W * H + i) * 4 + 1] - 102) > 1; }
   printf("first target %d of %d pixels wrong, second %d\n", c0, W * H, c1);
   bad += c0 + c1;
   puts(bad ? "FAIL" : "pass");
   return bad != 0;
}
