/* SPDX-License-Identifier: MIT
 * What a storing draw leaves bound for writing: the next draw reads the same memory, a dispatch stores into it, and a storing
 * draw comes again. Direct3D 11 binds nothing for reading that is still bound for writing, and takes a view away from the draws
 * when a dispatch gets it; the driver has to know both. */
#include "vkt.h"
#include "targets.vert.h"
#include "targets.frag.h"
#include "after.vert.h"
#include "after.frag.h"
#include "after.comp.h"
enum { W = 16, H = 16, R = 4 };
static const VkFormat fmt = VK_FORMAT_R8G8B8A8_UNORM;

int main(void)
{
   start();
   float *t; uint8_t *o;
   VkBuffer bt = buffer(R * W * 4, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT, &t), bo = buffer(W * H * 4, VK_BUFFER_USAGE_TRANSFER_DST_BIT, &o);
   memset(t, 0, R * W * 4);
   VkImage im[1]; VkImageView v[1];
   VkCommandBuffer c = begin();
   for (int i = 0; i < 1; i++) {
      VkImageCreateInfo ic = { VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .imageType = VK_IMAGE_TYPE_2D, .format = fmt, .extent = { W, H, 1 }, .mipLevels = 1, .arrayLayers = 1, .samples = 1,
         .usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT };
      VkMemoryRequirements r;
      OK(vkCreateImage(d, &ic, 0, &im[i]));
      vkGetImageMemoryRequirements(d, im[i], &r);
      OK(vkBindImageMemory(d, im[i], mem(r, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT), 0));
      VkImageViewCreateInfo vi = { VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO, .image = im[i], .viewType = VK_IMAGE_VIEW_TYPE_2D, .format = fmt, .subresourceRange = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1 } };
      OK(vkCreateImageView(d, &vi, 0, &v[i]));
      VkImageMemoryBarrier b = { VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER, .dstAccessMask = VK_ACCESS_MEMORY_WRITE_BIT, .newLayout = VK_IMAGE_LAYOUT_GENERAL, .image = im[i], .subresourceRange = vi.subresourceRange };
      vkCmdPipelineBarrier(c, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 0, 0, 0, 0, 1, &b);
   }
   VkPushConstantRange pr = { VK_SHADER_STAGE_ALL, 0, 16 };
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
   VkMemoryBarrier all = { VK_STRUCTURE_TYPE_MEMORY_BARRIER, .srcAccessMask = VK_ACCESS_MEMORY_WRITE_BIT, .dstAccessMask = VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT };
   VkPipelineShaderStageCreateInfo st[2][2] = {
      { stage(VK_SHADER_STAGE_VERTEX_BIT, targets_vert, sizeof targets_vert), stage(VK_SHADER_STAGE_FRAGMENT_BIT, targets_frag, sizeof targets_frag) },
      { stage(VK_SHADER_STAGE_VERTEX_BIT, after_vert, sizeof after_vert), stage(VK_SHADER_STAGE_FRAGMENT_BIT, after_frag, sizeof after_frag) } };
   VkPipeline draw[2], comp;
   VkPipelineColorBlendStateCreateInfo cb = { VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO, .attachmentCount = 1, .pAttachments = cba };
   VkPipelineRenderingCreateInfo ri = { VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO, .colorAttachmentCount = 1, .pColorAttachmentFormats = &fmt };
   for (int i = 0; i < 2; i++) {
      VkGraphicsPipelineCreateInfo gp = { VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO, .pNext = &ri, .stageCount = 2, .pStages = st[i], .pVertexInputState = &vi, .pInputAssemblyState = &ia,
         .pViewportState = &vps, .pRasterizationState = &rs, .pMultisampleState = &ms, .pColorBlendState = &cb, .layout = lay };
      OK(vkCreateGraphicsPipelines(d, 0, 1, &gp, 0, &draw[i]));
   }
   VkComputePipelineCreateInfo cp = { VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO, .stage = stage(VK_SHADER_STAGE_COMPUTE_BIT, after_comp, sizeof after_comp), .layout = lay };
   OK(vkCreateComputePipelines(d, 0, 1, &cp, 0, &comp));
   /* store row 0; draw with it; store row 1; row 2 = 2 * row 1; store row 3 */
   static const char step[] = "sdscs";
   static const int row[] = { 0, 0, 1, 2, 3 };
   for (int i = 0; step[i]; i++) {
      struct { VkDeviceAddress t; float a; uint32_t at; } k = { address(bt), step[i] == 'd' ? .5f : row[i], row[i] * W };
      vkCmdPushConstants(c, lay, VK_SHADER_STAGE_ALL, 0, 16, &k);
      if (step[i] == 'c') {
         vkCmdBindPipeline(c, VK_PIPELINE_BIND_POINT_COMPUTE, comp);
         vkCmdDispatch(c, 1, 1, 1);
      } else {
         VkRenderingAttachmentInfo at = { VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO, .imageView = v[0], .imageLayout = VK_IMAGE_LAYOUT_GENERAL,
            .loadOp = step[i] == 'd' ? VK_ATTACHMENT_LOAD_OP_CLEAR : VK_ATTACHMENT_LOAD_OP_LOAD };
         VkRenderingInfo r = { VK_STRUCTURE_TYPE_RENDERING_INFO, .renderArea = sr, .layerCount = 1, .colorAttachmentCount = 1, .pColorAttachments = &at };
         vkCmdBeginRendering(c, &r);
         vkCmdBindPipeline(c, VK_PIPELINE_BIND_POINT_GRAPHICS, draw[step[i] == 'd']);
         vkCmdDraw(c, 3, 1, 0, 0);
         vkCmdEndRendering(c);
         if (step[i] == 'd') {
            VkBufferImageCopy cr = { .imageSubresource = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1 }, .imageExtent = { W, H, 1 } };
            vkCmdPipelineBarrier(c, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 1, &all, 0, 0, 0, 0);
            vkCmdCopyImageToBuffer(c, im[0], VK_IMAGE_LAYOUT_GENERAL, bo, 1, &cr);
         }
      }
      vkCmdPipelineBarrier(c, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 1, &all, 0, 0, 0, 0);
   }
   run(c);
   if (recording()) return 0;

   int bad = 0;
   for (int i = 0; i < R; i++) {
      int wrong = 0;
      for (int x = 0; x < W; x++) wrong += t[i * W + x] != (i == 2 ? 2 * (1 + x + .5f) : i + x + .5f);
      printf("row %d, stored by a %s: %d of %d wrong\n", i, i == 2 ? "dispatch" : "draw", wrong, W);
      bad += wrong;
   }
   int px = 0;
   for (int i = 0; i < W * H; i++) px += abs(o[i * 4] - 64) > 1;
   printf("drawn with row 0: %d of %d pixels wrong\n", px, W * H);
   puts(bad + px ? "FAIL" : "pass");
   return bad + px != 0;
}
