/* SPDX-License-Identifier: MIT
 * Draws that read the target they draw into, as a texture and as an input attachment, each after a barrier; then a dispatch that
 * reads this target and stores into it while the card may still have it bound, and one more such draw. */
#include "vkt.h"
#include "targets.vert.h"
#include "selftex.frag.h"
#include "selfin.frag.h"
#include "self.comp.h"
enum { W = 16, H = 16 };
static const VkFormat fmt = VK_FORMAT_R8G8B8A8_UNORM;

int main(void)
{
   start();
   uint8_t *o; uint32_t *seen;
   VkBuffer bo = buffer(W * H * 4, VK_BUFFER_USAGE_TRANSFER_DST_BIT, &o), bs = buffer(W * H * 4, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT, &seen);
   VkCommandBuffer c = begin();
   VkImage im; VkImageView v; VkMemoryRequirements r;
   VkImageCreateInfo ic = { VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .imageType = VK_IMAGE_TYPE_2D, .format = fmt, .extent = { W, H, 1 }, .mipLevels = 1, .arrayLayers = 1, .samples = 1,
      .usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_INPUT_ATTACHMENT_BIT | VK_IMAGE_USAGE_STORAGE_BIT };
   OK(vkCreateImage(d, &ic, 0, &im));
   vkGetImageMemoryRequirements(d, im, &r);
   OK(vkBindImageMemory(d, im, mem(r, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT), 0));
   VkImageViewCreateInfo ivi = { VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO, .image = im, .viewType = VK_IMAGE_VIEW_TYPE_2D, .format = fmt, .subresourceRange = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1 } };
   OK(vkCreateImageView(d, &ivi, 0, &v));
   VkImageMemoryBarrier b = { VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER, .dstAccessMask = VK_ACCESS_MEMORY_WRITE_BIT, .newLayout = VK_IMAGE_LAYOUT_GENERAL, .image = im, .subresourceRange = ivi.subresourceRange };
   vkCmdPipelineBarrier(c, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 0, 0, 0, 0, 1, &b);

   static const VkDescriptorType kind[4] = { VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, VK_DESCRIPTOR_TYPE_INPUT_ATTACHMENT, VK_DESCRIPTOR_TYPE_STORAGE_IMAGE, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER };
   VkSampler smp; VkSamplerCreateInfo si = { VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO };
   OK(vkCreateSampler(d, &si, 0, &smp));
   VkDescriptorSetLayoutBinding lb[4]; VkDescriptorPoolSize ps[4]; VkWriteDescriptorSet w[4];
   VkDescriptorImageInfo ii = { smp, v, VK_IMAGE_LAYOUT_GENERAL }; VkDescriptorBufferInfo bi = { bs, 0, VK_WHOLE_SIZE };
   for (int i = 0; i < 4; i++) {
      lb[i] = (VkDescriptorSetLayoutBinding){ i, kind[i], 1, i == 1 ? VK_SHADER_STAGE_FRAGMENT_BIT : VK_SHADER_STAGE_ALL };
      ps[i] = (VkDescriptorPoolSize){ kind[i], 1 };
      w[i] = (VkWriteDescriptorSet){ VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, .dstBinding = i, .descriptorCount = 1, .descriptorType = kind[i], .pImageInfo = &ii, .pBufferInfo = &bi };
   }
   VkDescriptorSetLayoutCreateInfo li = { VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO, .bindingCount = 4, .pBindings = lb };
   VkDescriptorSetLayout sl; OK(vkCreateDescriptorSetLayout(d, &li, 0, &sl));
   VkDescriptorPoolCreateInfo dp = { VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO, .maxSets = 1, .poolSizeCount = 4, .pPoolSizes = ps };
   VkDescriptorPool pl; OK(vkCreateDescriptorPool(d, &dp, 0, &pl));
   VkDescriptorSetAllocateInfo da = { VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO, .descriptorPool = pl, .descriptorSetCount = 1, .pSetLayouts = &sl };
   VkDescriptorSet set; OK(vkAllocateDescriptorSets(d, &da, &set));
   for (int i = 0; i < 4; i++) w[i].dstSet = set;
   vkUpdateDescriptorSets(d, 4, w, 0, 0);
   VkPipelineLayoutCreateInfo pli = { VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .setLayoutCount = 1, .pSetLayouts = &sl };
   VkPipelineLayout lay; OK(vkCreatePipelineLayout(d, &pli, 0, &lay));

   VkPipelineVertexInputStateCreateInfo vi = { VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO };
   VkPipelineInputAssemblyStateCreateInfo ia = { VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO, .topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST };
   VkViewport vp = { 0, 0, W, H, 0, 1 }; VkRect2D sr = { { 0, 0 }, { W, H } };
   VkPipelineViewportStateCreateInfo vps = { VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO, .viewportCount = 1, .pViewports = &vp, .scissorCount = 1, .pScissors = &sr };
   VkPipelineRasterizationStateCreateInfo rs = { VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO, .lineWidth = 1 };
   VkPipelineMultisampleStateCreateInfo ms = { VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO, .rasterizationSamples = 1 };
   VkPipelineColorBlendAttachmentState cba = { .colorWriteMask = 15 };
   VkPipelineColorBlendStateCreateInfo cb = { VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO, .attachmentCount = 1, .pAttachments = &cba };
   VkPipelineRenderingCreateInfo ri = { VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO, .colorAttachmentCount = 1, .pColorAttachmentFormats = &fmt };
   VkPipeline draw[2], comp;
   for (int i = 0; i < 2; i++) {
      VkPipelineShaderStageCreateInfo st[2] = { stage(VK_SHADER_STAGE_VERTEX_BIT, targets_vert, sizeof targets_vert),
         i ? stage(VK_SHADER_STAGE_FRAGMENT_BIT, selfin_frag, sizeof selfin_frag) : stage(VK_SHADER_STAGE_FRAGMENT_BIT, selftex_frag, sizeof selftex_frag) };
      VkGraphicsPipelineCreateInfo gp = { VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO, .pNext = &ri, .stageCount = 2, .pStages = st, .pVertexInputState = &vi, .pInputAssemblyState = &ia,
         .pViewportState = &vps, .pRasterizationState = &rs, .pMultisampleState = &ms, .pColorBlendState = &cb, .layout = lay };
      OK(vkCreateGraphicsPipelines(d, 0, 1, &gp, 0, &draw[i]));
   }
   VkComputePipelineCreateInfo cp = { VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO, .stage = stage(VK_SHADER_STAGE_COMPUTE_BIT, self_comp, sizeof self_comp), .layout = lay };
   OK(vkCreateComputePipelines(d, 0, 1, &cp, 0, &comp));
   VkMemoryBarrier all = { VK_STRUCTURE_TYPE_MEMORY_BARRIER, .srcAccessMask = VK_ACCESS_MEMORY_WRITE_BIT, .dstAccessMask = VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT };
#define BARRIER vkCmdPipelineBarrier(c, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 1, &all, 0, 0, 0, 0)
   vkCmdBindDescriptorSets(c, VK_PIPELINE_BIND_POINT_GRAPHICS, lay, 0, 1, &set, 0, 0);
   vkCmdBindDescriptorSets(c, VK_PIPELINE_BIND_POINT_COMPUTE, lay, 0, 1, &set, 0, 0);
   VkBufferImageCopy cr = { .imageSubresource = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1 }, .imageExtent = { W, H, 1 } };
   for (int pass = 0; pass < 2; pass++) {
      VkRenderingAttachmentInfo at = { VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO, .imageView = v, .imageLayout = VK_IMAGE_LAYOUT_GENERAL,
         .loadOp = pass ? VK_ATTACHMENT_LOAD_OP_LOAD : VK_ATTACHMENT_LOAD_OP_CLEAR, .clearValue.color.float32 = { 10 / 255.f, 10 / 255.f, 10 / 255.f, 10 / 255.f } };
      VkRenderingInfo rd = { VK_STRUCTURE_TYPE_RENDERING_INFO, .renderArea = sr, .layerCount = 1, .colorAttachmentCount = 1, .pColorAttachments = &at };
      vkCmdBeginRendering(c, &rd);
      for (int i = 0; i < (pass ? 1 : 4); i++) {
         BARRIER;
         vkCmdBindPipeline(c, VK_PIPELINE_BIND_POINT_GRAPHICS, draw[i / 2]);
         vkCmdDraw(c, 3, 1, 0, 0);
      }
      vkCmdEndRendering(c);
      BARRIER;
      if (!pass) {
         vkCmdBindPipeline(c, VK_PIPELINE_BIND_POINT_COMPUTE, comp);
         vkCmdDispatch(c, 1, 1, 1);
         BARRIER;
      }
   }
   vkCmdCopyImageToBuffer(c, im, VK_IMAGE_LAYOUT_GENERAL, bo, 1, &cr);
   run(c);
   if (recording()) return 0;
   int a = 0, e = 0;
   for (int i = 0; i < W * H; i++) { a += seen[i] != 50; e += abs(o[i * 4] - 70) > 1; }
   printf("after four draws, read by a dispatch: %d of %d wrong (first %u, want 50)\nafter its store and one more draw: %d wrong (first %u, want 70)\n", a, W * H, seen[0], e, o[0]);
   puts(a + e ? "FAIL" : "pass");
   return a + e != 0;
}
