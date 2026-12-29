/* SPDX-License-Identifier: MIT
 * The same indexed draw again and again with storing dispatches between, and nothing bound anew. The draw reads a vertex buffer
 * (red), an index buffer, a table through its address (green) and a picture (blue); the dispatches write the table and the
 * picture. Direct3D 11 takes a buffer or picture that is bound for writing away from every place that reads it. */
#include "vkt.h"
#include "mix.vert.h"
#include "mix.frag.h"
#include "mix.comp.h"
#include "mixread.comp.h"
enum { N = 6, S = 16, W = N * S, H = 32 };
static const struct { bool dispatch; float g, b; } step[N] = { { 1, .2f, .4f }, { 1, .8f, 1 }, { 0, .8f, 1 }, { 1, .4f, .2f }, { 1, 1, .6f }, { 0, 1, .6f } };

static VkImage image(uint32_t w, uint32_t h, VkImageUsageFlags u, VkImageView *v)
{
   VkImageCreateInfo ic = { VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .imageType = VK_IMAGE_TYPE_2D, .format = VK_FORMAT_R8G8B8A8_UNORM, .extent = { w, h, 1 },
      .mipLevels = 1, .arrayLayers = 1, .samples = 1, .usage = u };
   VkImage im; VkMemoryRequirements r;
   OK(vkCreateImage(d, &ic, 0, &im));
   vkGetImageMemoryRequirements(d, im, &r);
   OK(vkBindImageMemory(d, im, mem(r, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT), 0));
   VkImageViewCreateInfo vi = { VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO, .image = im, .viewType = VK_IMAGE_VIEW_TYPE_2D, .format = ic.format, .subresourceRange = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1 } };
   OK(vkCreateImageView(d, &vi, 0, v));
   return im;
}

static void barrier(VkCommandBuffer c, VkImage im, VkImageLayout from, VkImageLayout to)
{
   VkImageMemoryBarrier b = { VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER, .srcAccessMask = VK_ACCESS_MEMORY_WRITE_BIT, .dstAccessMask = VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT,
      .oldLayout = from, .newLayout = to, .image = im, .subresourceRange = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1 } };
   vkCmdPipelineBarrier(c, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 0, 0, 0, 0, 1, &b);
}


int main(void)
{
   start();
   VkImageView tv, cv;
   VkImage ti = image(4, 4, VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_STORAGE_BIT, &tv), ci = image(W, H, VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT, &cv);
   float *v; uint16_t *x; float *t; uint8_t *o;
   VkBuffer bv = buffer(256, VK_BUFFER_USAGE_VERTEX_BUFFER_BIT, &v), bx = buffer(256, VK_BUFFER_USAGE_INDEX_BUFFER_BIT, &x), bt = buffer(256, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT, &t),
            bo = buffer(W * H * 4, VK_BUFFER_USAGE_TRANSFER_DST_BIT, &o);
   for (int i = 0; i < 4; i++) { v[6 + 3 * i] = -1 + (i & 1) * 2.f / N; v[7 + 3 * i] = i & 2 ? 1 : -1; v[8 + 3 * i] = .6f; }
   memcpy(x + 2, (uint16_t[]){ 0, 1, 2, 2, 1, 3 }, 12);
   memset(o, 0xee, W * H * 4);

   VkSamplerCreateInfo sc = { VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO };
   VkSampler sm;
   OK(vkCreateSampler(d, &sc, 0, &sm));
   VkShaderStageFlags every = VK_SHADER_STAGE_VERTEX_BIT | VK_SHADER_STAGE_FRAGMENT_BIT | VK_SHADER_STAGE_COMPUTE_BIT;
   VkDescriptorSetLayoutBinding lb[2] = { { 0, VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, 1, every }, { 1, VK_DESCRIPTOR_TYPE_STORAGE_IMAGE, 1, every } };
   VkDescriptorPoolSize ps[2] = { { lb[0].descriptorType, 1 }, { lb[1].descriptorType, 1 } };
   VkDescriptorSetLayoutCreateInfo lc = { VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO, .bindingCount = 2, .pBindings = lb };
   VkDescriptorPoolCreateInfo dc = { VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO, .maxSets = 1, .poolSizeCount = 2, .pPoolSizes = ps };
   VkDescriptorSetLayout sl; VkDescriptorPool dp; VkDescriptorSet set;
   OK(vkCreateDescriptorSetLayout(d, &lc, 0, &sl));
   OK(vkCreateDescriptorPool(d, &dc, 0, &dp));
   VkDescriptorSetAllocateInfo da = { VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO, .descriptorPool = dp, .descriptorSetCount = 1, .pSetLayouts = &sl };
   OK(vkAllocateDescriptorSets(d, &da, &set));
   VkDescriptorImageInfo ii = { sm, tv, VK_IMAGE_LAYOUT_GENERAL };
   VkWriteDescriptorSet w[2];
   for (int i = 0; i < 2; i++) w[i] = (VkWriteDescriptorSet){ VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, .dstSet = set, .dstBinding = i, .descriptorCount = 1, .descriptorType = lb[i].descriptorType, .pImageInfo = &ii };
   vkUpdateDescriptorSets(d, 2, w, 0, 0);
   VkPushConstantRange pr = { every, 0, 16 };
   VkPipelineLayoutCreateInfo pl = { VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .setLayoutCount = 1, .pSetLayouts = &sl, .pushConstantRangeCount = 1, .pPushConstantRanges = &pr };
   VkPipelineLayout lay;
   OK(vkCreatePipelineLayout(d, &pl, 0, &lay));

   VkVertexInputBindingDescription vb = { 0, 12, VK_VERTEX_INPUT_RATE_VERTEX };
   VkVertexInputAttributeDescription va[2] = { { 0, 0, VK_FORMAT_R32G32_SFLOAT, 0 }, { 1, 0, VK_FORMAT_R32_SFLOAT, 8 } };
   VkPipelineVertexInputStateCreateInfo vi = { VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO, .vertexBindingDescriptionCount = 1, .pVertexBindingDescriptions = &vb, .vertexAttributeDescriptionCount = 2, .pVertexAttributeDescriptions = va };
   VkPipelineInputAssemblyStateCreateInfo ia = { VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO, .topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST };
   VkViewport vp = { 0, 0, W, H, 0, 1 }; VkRect2D sr = { { 0, 0 }, { W, H } };
   VkPipelineViewportStateCreateInfo vps = { VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO, .viewportCount = 1, .pViewports = &vp, .scissorCount = 1, .pScissors = &sr };
   VkPipelineRasterizationStateCreateInfo rs = { VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO, .lineWidth = 1 };
   VkPipelineMultisampleStateCreateInfo ms = { VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO, .rasterizationSamples = 1 };
   VkPipelineColorBlendAttachmentState cba = { .colorWriteMask = 15 };
   VkPipelineColorBlendStateCreateInfo cb = { VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO, .attachmentCount = 1, .pAttachments = &cba };
   VkFormat fmt = VK_FORMAT_R8G8B8A8_UNORM;
   VkPipelineRenderingCreateInfo ri = { VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO, .colorAttachmentCount = 1, .pColorAttachmentFormats = &fmt };
   VkPipelineShaderStageCreateInfo st[2] = { stage(VK_SHADER_STAGE_VERTEX_BIT, mix_vert, sizeof mix_vert), stage(VK_SHADER_STAGE_FRAGMENT_BIT, mix_frag, sizeof mix_frag) };
   VkGraphicsPipelineCreateInfo gp = { VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO, .pNext = &ri, .stageCount = 2, .pStages = st, .pVertexInputState = &vi, .pInputAssemblyState = &ia,
      .pViewportState = &vps, .pRasterizationState = &rs, .pMultisampleState = &ms, .pColorBlendState = &cb, .layout = lay };
   VkComputePipelineCreateInfo cp = { VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO, .stage = stage(VK_SHADER_STAGE_COMPUTE_BIT, mix_comp, sizeof mix_comp), .layout = lay };
   VkPipeline draw, store, look;
   OK(vkCreateGraphicsPipelines(d, 0, 1, &gp, 0, &draw));
   OK(vkCreateComputePipelines(d, 0, 1, &cp, 0, &store));
   cp.stage = stage(VK_SHADER_STAGE_COMPUTE_BIT, mixread_comp, sizeof mixread_comp);
   OK(vkCreateComputePipelines(d, 0, 1, &cp, 0, &look));

   VkCommandBuffer c = begin();
   barrier(c, ti, VK_IMAGE_LAYOUT_UNDEFINED, VK_IMAGE_LAYOUT_GENERAL);
   barrier(c, ci, VK_IMAGE_LAYOUT_UNDEFINED, VK_IMAGE_LAYOUT_GENERAL);
   vkCmdBindPipeline(c, VK_PIPELINE_BIND_POINT_GRAPHICS, draw);
   vkCmdBindDescriptorSets(c, VK_PIPELINE_BIND_POINT_GRAPHICS, lay, 0, 1, &set, 0, 0);
   vkCmdBindDescriptorSets(c, VK_PIPELINE_BIND_POINT_COMPUTE, lay, 0, 1, &set, 0, 0);
   VkDeviceSize at = 24;
   vkCmdBindVertexBuffers(c, 0, 1, &bv, &at);
   vkCmdBindIndexBuffer(c, bx, 4, VK_INDEX_TYPE_UINT16);
   VkMemoryBarrier all = { VK_STRUCTURE_TYPE_MEMORY_BARRIER, .srcAccessMask = VK_ACCESS_MEMORY_WRITE_BIT, .dstAccessMask = VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT };
   for (int i = 0; i < N; i++) {
      struct { VkDeviceAddress t; float a, b; } k = { address(bt), step[i].g, step[i].b };
      if (step[i].dispatch) {
         vkCmdPushConstants(c, lay, every, 0, 16, &k);
         for (int j = 0; j < 2; j++) {   /* one stores into the heap, the next only reads it */
            vkCmdBindPipeline(c, VK_PIPELINE_BIND_POINT_COMPUTE, j ? look : store);
            vkCmdDispatch(c, 1, 1, 1);
            vkCmdPipelineBarrier(c, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 1, &all, 0, 0, 0, 0);
         }
      }
      k.a = i * 2.f / N;
      vkCmdPushConstants(c, lay, every, 0, 16, &k);
      VkRenderingAttachmentInfo at = { VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO, .imageView = cv, .imageLayout = VK_IMAGE_LAYOUT_GENERAL, .loadOp = i ? VK_ATTACHMENT_LOAD_OP_LOAD : VK_ATTACHMENT_LOAD_OP_CLEAR };
      VkRenderingInfo r = { VK_STRUCTURE_TYPE_RENDERING_INFO, .renderArea = sr, .layerCount = 1, .colorAttachmentCount = 1, .pColorAttachments = &at };
      vkCmdBeginRendering(c, &r);
      vkCmdDrawIndexed(c, 6, 1, 0, 0, 0);
      vkCmdEndRendering(c);
      vkCmdPipelineBarrier(c, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 1, &all, 0, 0, 0, 0);
   }
   VkBufferImageCopy cr = { .imageSubresource = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1 }, .imageExtent = { W, H, 1 } };
   vkCmdCopyImageToBuffer(c, ci, VK_IMAGE_LAYOUT_GENERAL, bo, 1, &cr);
   run(c);
   if (recording()) return 0;

   int bad = 0;
   for (int i = 0; i < N; i++) {
      int wrong = 0, e[3] = { 153, step[i].g * 255 + .5f, step[i].b * 255 + .5f };
      for (int y = 0; y < H; y++)
         for (int k = 0; k < S; k++)
            for (int j = 0; j < 3; j++) wrong += abs(o[(y * W + i * S + k) * 4 + j] - e[j]) > 1;
      uint8_t *m = o + ((H / 2) * W + i * S + S / 2) * 4;
      printf("draw %d%s: %d %d %d, want %d %d %d, %d values wrong\n", i, step[i].dispatch ? " after a dispatch" : "", m[0], m[1], m[2], e[0], e[1], e[2], wrong);
      bad += wrong;
   }
   puts(bad ? "FAIL" : "pass");
   return bad != 0;
}
