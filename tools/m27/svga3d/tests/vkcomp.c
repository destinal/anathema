/* SPDX-License-Identifier: MIT
 * Compute through Vulkan: 1. store by a buffer address (push constant), 2. read that buffer back through a descriptor in the
 * same command buffer and store into another one; every word, also those that must stay as they were, is compared. */
#include "vkt.h"
#include "addr.comp.h"
#include "desc.comp.h"
enum { N = 1024, ROOM = N + 64 };

int main(void)
{
   start();
   uint32_t *a, *b, *u, bad = 0;
   VkBuffer ba = buffer(ROOM * 4, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT, &a), bb = buffer(ROOM * 4, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT, &b),
            bu = buffer(256, VK_BUFFER_USAGE_UNIFORM_BUFFER_BIT, &u);
   for (int i = 0; i < ROOM; i++) a[i] = 0xeeee0000u + i, b[i] = 0x10000000u + i * 7;
   u[0] = 111; u[1] = 5; u[2] = 222; u[3] = 333;

   VkDescriptorSetLayoutBinding lb[3] = { { 0, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 1, VK_SHADER_STAGE_COMPUTE_BIT }, { 1, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 1, VK_SHADER_STAGE_COMPUTE_BIT },
      { 2, VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER, 1, VK_SHADER_STAGE_COMPUTE_BIT } };
   VkDescriptorSetLayoutCreateInfo lc = { VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO, .bindingCount = 3, .pBindings = lb };
   VkDescriptorSetLayout sl;
   OK(vkCreateDescriptorSetLayout(d, &lc, 0, &sl));
   VkDescriptorPoolSize ps[2] = { { VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 2 }, { VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER, 1 } };
   VkDescriptorPoolCreateInfo dp = { VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO, .maxSets = 1, .poolSizeCount = 2, .pPoolSizes = ps };
   VkDescriptorPool dpool; VkDescriptorSet set;
   OK(vkCreateDescriptorPool(d, &dp, 0, &dpool));
   VkDescriptorSetAllocateInfo da = { VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO, .descriptorPool = dpool, .descriptorSetCount = 1, .pSetLayouts = &sl };
   OK(vkAllocateDescriptorSets(d, &da, &set));
   VkDescriptorBufferInfo bi[3] = { { ba, 0, N * 4 }, { bb, 0, VK_WHOLE_SIZE }, { bu, 0, 16 } };
   VkWriteDescriptorSet w[3];
   for (int i = 0; i < 3; i++)
      w[i] = (VkWriteDescriptorSet){ VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, .dstSet = set, .dstBinding = i, .descriptorCount = 1, .descriptorType = lb[i].descriptorType, .pBufferInfo = &bi[i] };
   vkUpdateDescriptorSets(d, 3, w, 0, 0);

   VkPushConstantRange pr = { VK_SHADER_STAGE_COMPUTE_BIT, 0, 16 };
   VkPipelineLayoutCreateInfo pl = { VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .setLayoutCount = 1, .pSetLayouts = &sl, .pushConstantRangeCount = 1, .pPushConstantRanges = &pr };
   VkPipelineLayout lay;
   OK(vkCreatePipelineLayout(d, &pl, 0, &lay));
   VkComputePipelineCreateInfo cp[2] = {
      { VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO, .stage = stage(VK_SHADER_STAGE_COMPUTE_BIT, addr_comp, sizeof addr_comp), .layout = lay },
      { VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO, .stage = stage(VK_SHADER_STAGE_COMPUTE_BIT, desc_comp, sizeof desc_comp), .layout = lay } };
   VkPipeline pipe[2];
   OK(vkCreateComputePipelines(d, 0, 2, cp, 0, pipe));

   VkCommandBuffer c = begin();
   struct { VkDeviceAddress to; uint32_t mul, add; } push = { address(ba), 3, 17 };
   vkCmdBindPipeline(c, VK_PIPELINE_BIND_POINT_COMPUTE, pipe[0]);
   vkCmdPushConstants(c, lay, VK_SHADER_STAGE_COMPUTE_BIT, 0, 16, &push);
   vkCmdDispatch(c, N / 16, 1, 1);
   VkMemoryBarrier mb = { VK_STRUCTURE_TYPE_MEMORY_BARRIER, .srcAccessMask = VK_ACCESS_SHADER_WRITE_BIT, .dstAccessMask = VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT };
   vkCmdPipelineBarrier(c, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, 0, 1, &mb, 0, 0, 0, 0);
   vkCmdBindPipeline(c, VK_PIPELINE_BIND_POINT_COMPUTE, pipe[1]);
   vkCmdBindDescriptorSets(c, VK_PIPELINE_BIND_POINT_COMPUTE, lay, 0, 1, &set, 0, 0);
   vkCmdDispatch(c, 32, 2, 1);
   run(c);
   if (recording()) { puts("recording: nothing checked"); return 0; }

   for (int i = 0; i < ROOM; i++) {
      uint32_t wa = i < N ? i * 3 + 17 : 0xeeee0000u + i, wb = 0x10000000u + i * 7 + (i < N ? wa * 5 + N : 0);
      if (a[i] != wa && bad++ < 4) printf("a[%d] = %x, not %x\n", i, a[i], wa);
      if (b[i] != wb && bad++ < 8) printf("b[%d] = %x, not %x\n", i, b[i], wb);
   }
   printf("%d words compared, %u wrong: %s\n", 2 * ROOM, bad, bad ? "FAIL" : "pass");
   return bad != 0;
}
