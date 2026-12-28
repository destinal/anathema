/* SPDX-License-Identifier: MIT
 * Two textured rectangles: left a combined picture and sampler, nearest; right picture and sampler apart, linear, times a
 * uniform buffer. The picture is copied from a buffer. EVERY pixel is compared with what the processor computes.
 * vkquad [OUT.ppm] */
#include "vkt.h"
#include "quad.vert.h"
#include "quad1.frag.h"
#include "quad2.frag.h"
enum { W = 256, H = 128, T = 16 };
static uint8_t tex[T][T][4];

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

static int clampi(int v, int hi) { return v < 0 ? 0 : v > hi ? hi : v; }

int main(int ac, char **av)
{
   start();
   for (int y = 0; y < T; y++)
      for (int x = 0; x < T; x++) {
         uint8_t t[4] = { x * 16 + 7, y * 16 + 3, ((x ^ y) & 1) * 200 + 20, 255 };
         memcpy(tex[y][x], t, 4);
      }
   void *in; uint8_t *o; float *u;
   VkBuffer bi = buffer(sizeof tex, VK_BUFFER_USAGE_TRANSFER_SRC_BIT, &in), bo = buffer(W * H * 4, VK_BUFFER_USAGE_TRANSFER_DST_BIT, &o), bu = buffer(64, VK_BUFFER_USAGE_UNIFORM_BUFFER_BIT, &u);
   memcpy(in, tex, sizeof tex);
   memset(o, 0xee, W * H * 4);
   u[0] = 1; u[1] = .5f; u[2] = 1; u[3] = 1;
   VkImageView tv, cv;
   VkImage ti = image(T, T, VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT, &tv), ci = image(W, H, VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT, &cv);
   VkSampler sm[2];
   for (int i = 0; i < 2; i++) {
      VkFilter f = i ? VK_FILTER_LINEAR : VK_FILTER_NEAREST;
      VkSamplerCreateInfo si = { VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO, .magFilter = f, .minFilter = f, .addressModeU = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
         .addressModeV = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE, .addressModeW = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE };
      OK(vkCreateSampler(d, &si, 0, &sm[i]));
   }

   VkDescriptorType ty[4] = { VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE, VK_DESCRIPTOR_TYPE_SAMPLER, VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER };
   VkDescriptorSetLayoutBinding lb[4]; VkDescriptorPoolSize ps[4]; VkWriteDescriptorSet w[4];
   for (int i = 0; i < 4; i++) {
      lb[i] = (VkDescriptorSetLayoutBinding){ i, ty[i], 1, VK_SHADER_STAGE_FRAGMENT_BIT };
      ps[i] = (VkDescriptorPoolSize){ ty[i], 1 };
   }
   VkDescriptorSetLayoutCreateInfo lc = { VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO, .bindingCount = 4, .pBindings = lb };
   VkDescriptorPoolCreateInfo dp = { VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO, .maxSets = 1, .poolSizeCount = 4, .pPoolSizes = ps };
   VkDescriptorSetLayout sl; VkDescriptorPool dpool; VkDescriptorSet set;
   OK(vkCreateDescriptorSetLayout(d, &lc, 0, &sl));
   OK(vkCreateDescriptorPool(d, &dp, 0, &dpool));
   VkDescriptorSetAllocateInfo da = { VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO, .descriptorPool = dpool, .descriptorSetCount = 1, .pSetLayouts = &sl };
   OK(vkAllocateDescriptorSets(d, &da, &set));
   VkDescriptorImageInfo ii[3] = { { sm[0], tv, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL }, { 0, tv, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL }, { sm[1] } };
   VkDescriptorBufferInfo ub = { bu, 0, 16 };
   for (int i = 0; i < 4; i++)
      w[i] = (VkWriteDescriptorSet){ VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, .dstSet = set, .dstBinding = i, .descriptorCount = 1, .descriptorType = ty[i], .pImageInfo = i < 3 ? &ii[i] : 0, .pBufferInfo = i == 3 ? &ub : 0 };
   vkUpdateDescriptorSets(d, 4, w, 0, 0);

   VkPushConstantRange pr = { VK_SHADER_STAGE_VERTEX_BIT, 0, 16 };
   VkPipelineLayoutCreateInfo pl = { VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .setLayoutCount = 1, .pSetLayouts = &sl, .pushConstantRangeCount = 1, .pPushConstantRanges = &pr };
   VkPipelineLayout lay;
   OK(vkCreatePipelineLayout(d, &pl, 0, &lay));
   VkPipelineVertexInputStateCreateInfo vs = { VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO };
   VkPipelineInputAssemblyStateCreateInfo ia = { VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO, .topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_STRIP };
   VkViewport vp = { 0, 0, W, H, 0, 1 }; VkRect2D sc = { { 0, 0 }, { W, H } };
   VkPipelineViewportStateCreateInfo vps = { VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO, .viewportCount = 1, .pViewports = &vp, .scissorCount = 1, .pScissors = &sc };
   VkPipelineRasterizationStateCreateInfo rs = { VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO, .lineWidth = 1 };
   VkPipelineMultisampleStateCreateInfo ms = { VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO, .rasterizationSamples = 1 };
   VkPipelineColorBlendAttachmentState cba = { .colorWriteMask = 15 };
   VkPipelineColorBlendStateCreateInfo cb = { VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO, .attachmentCount = 1, .pAttachments = &cba };
   VkFormat fmt = VK_FORMAT_R8G8B8A8_UNORM;
   VkPipelineRenderingCreateInfo ri = { VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO, .colorAttachmentCount = 1, .pColorAttachmentFormats = &fmt };
   VkPipelineShaderStageCreateInfo st[2][2] = {
      { stage(VK_SHADER_STAGE_VERTEX_BIT, quad_vert, sizeof quad_vert), stage(VK_SHADER_STAGE_FRAGMENT_BIT, quad1_frag, sizeof quad1_frag) },
      { stage(VK_SHADER_STAGE_VERTEX_BIT, quad_vert, sizeof quad_vert), stage(VK_SHADER_STAGE_FRAGMENT_BIT, quad2_frag, sizeof quad2_frag) } };
   VkPipeline pipe[2];
   for (int i = 0; i < 2; i++) {
      VkGraphicsPipelineCreateInfo gp = { VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO, .pNext = &ri, .stageCount = 2, .pStages = st[i], .pVertexInputState = &vs,
         .pInputAssemblyState = &ia, .pViewportState = &vps, .pRasterizationState = &rs, .pMultisampleState = &ms, .pColorBlendState = &cb, .layout = lay };
      OK(vkCreateGraphicsPipelines(d, 0, 1, &gp, 0, &pipe[i]));
   }

   VkCommandBuffer c = begin();
   barrier(c, ti, VK_IMAGE_LAYOUT_UNDEFINED, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
   VkBufferImageCopy cp = { .imageSubresource = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1 }, .imageExtent = { T, T, 1 } };
   vkCmdCopyBufferToImage(c, bi, ti, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &cp);
   barrier(c, ti, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL);
   barrier(c, ci, VK_IMAGE_LAYOUT_UNDEFINED, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL);
   VkRenderingAttachmentInfo at = { VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO, .imageView = cv, .imageLayout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
      .loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR, .storeOp = VK_ATTACHMENT_STORE_OP_STORE, .clearValue.color.float32 = { 1, 0, 1, 1 } };
   VkRenderingInfo rn = { VK_STRUCTURE_TYPE_RENDERING_INFO, .renderArea = sc, .layerCount = 1, .colorAttachmentCount = 1, .pColorAttachments = &at };
   vkCmdBeginRendering(c, &rn);
   vkCmdBindDescriptorSets(c, VK_PIPELINE_BIND_POINT_GRAPHICS, lay, 0, 1, &set, 0, 0);
   static const float rect[2][4] = { { -1, -1, 0, 1 }, { 0, -1, 1, 1 } };
   for (int i = 0; i < 2; i++) {
      vkCmdBindPipeline(c, VK_PIPELINE_BIND_POINT_GRAPHICS, pipe[i]);
      vkCmdPushConstants(c, lay, VK_SHADER_STAGE_VERTEX_BIT, 0, 16, rect[i]);
      vkCmdDraw(c, 4, 1, 40 + i * 3, i * 3);
   }
   vkCmdEndRendering(c);
   barrier(c, ci, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL);
   cp.imageExtent = (VkExtent3D){ W, H, 1 };
   vkCmdCopyImageToBuffer(c, ci, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, bo, 1, &cp);
   run(c);
   if (recording()) { puts("recording: pixels not checked"); return 0; }

   int bad[2] = { 0 }, worst[2] = { 0 };
   for (int y = 0; y < H; y++)
      for (int x = 0; x < W; x++) {
         int right = x >= W / 2, e = 0;
         float s = (x % (W / 2) + .5f) / (W / 2) * T, t = (y + .5f) / H * T;
         for (int k = 0; k < 4; k++) {
            float want = tex[(int)t][(int)s][k];
            if (right) {
               float fs = s - .5f + T, ft = t - .5f + T; /* + T: never below zero */
               int x0 = (int)fs - T, y0 = (int)ft - T;
               fs -= (int)fs; ft -= (int)ft;
#define TX(X, Y) tex[clampi(Y, T - 1)][clampi(X, T - 1)][k]
               want = (TX(x0, y0) * (1 - fs) + TX(x0 + 1, y0) * fs) * (1 - ft) + (TX(x0, y0 + 1) * (1 - fs) + TX(x0 + 1, y0 + 1) * fs) * ft;
               if (k == 1) want *= .5f;
            }
            int diff = abs((int)o[(y * W + x) * 4 + k] - (int)(want + .5f));
            if (diff > e) e = diff;
         }
         if (e > worst[right]) worst[right] = e;
         if (e > (right ? 2 : 0) && bad[right]++ < 3)
            printf("pixel %d,%d: %d %d %d %d\n", x, y, o[(y * W + x) * 4], o[(y * W + x) * 4 + 1], o[(y * W + x) * 4 + 2], o[(y * W + x) * 4 + 3]);
      }
   if (ac > 1) {
      FILE *f = fopen(av[1], "wb");
      fprintf(f, "P6 %d %d 255\n", W, H);
      for (int i = 0; i < W * H; i++) fwrite(o + i * 4, 1, 3, f);
      fclose(f);
   }
   printf("nearest: %d of %d pixels wrong (worst %d, 0 allowed); linear: %d of %d wrong (worst %d, 2 allowed): %s\n", bad[0], W * H / 2, worst[0],
          bad[1], W * H / 2, worst[1], bad[0] + bad[1] ? "FAIL" : "pass");
   return bad[0] + bad[1] != 0;
}
