/* SPDX-License-Identifier: MIT
 * Texel buffers of ten formats: a dispatch reads 20 elements and four behind the end, says how many there are, and stores
 * what it read into another texel buffer. Compared with this program's own decoding; the copy must be the same bytes. */
#include <math.h>
#include <string.h>
#include "vkt.h"
#include "sh/texel.comp.h"
enum { N = 20, ROOM = 24, AT = 16, UN, SN, FL };
static const struct { VkFormat f; const char *name; int bits, channels, type, swap; } fmt[] = {
   { VK_FORMAT_R8_UNORM, "r8", 8, 1, UN }, { VK_FORMAT_R8G8_UNORM, "rg8", 8, 2, UN }, { VK_FORMAT_R8G8B8A8_UNORM, "rgba8", 8, 4, UN },
   { VK_FORMAT_B8G8R8A8_UNORM, "bgra8", 8, 4, UN, 1 }, { VK_FORMAT_R8G8B8A8_SNORM, "rgba8 snorm", 8, 4, SN }, { VK_FORMAT_R16_SFLOAT, "r16f", 16, 1, FL },
   { VK_FORMAT_R16G16B16A16_SFLOAT, "rgba16f", 16, 4, FL }, { VK_FORMAT_R16G16_UNORM, "rg16", 16, 2, UN }, { VK_FORMAT_R32_SFLOAT, "r32f", 32, 1, FL },
   { VK_FORMAT_R32G32B32A32_SFLOAT, "rgba32f", 32, 4, FL } };
enum { F = sizeof fmt / sizeof *fmt };

static float half(uint16_t h)
{
   int e = h >> 10 & 31;
   float m = ldexpf((h & 1023) + (e ? 1024 : 0), (e ? e : 1) - 25);
   return h & 0x8000 ? -m : m;
}

int main(void)
{
   start();
   uint8_t *src, *dst;
   struct out { float v[ROOM][4]; int sizes[2]; char fill[120]; } *out;
   enum { STEP = 512 };
   VkBuffer bs = buffer(STEP * F, VK_BUFFER_USAGE_UNIFORM_TEXEL_BUFFER_BIT, &src), bd = buffer(STEP * F, VK_BUFFER_USAGE_STORAGE_TEXEL_BUFFER_BIT, &dst),
            bo = buffer(sizeof(struct out) * F, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT, &out);
   memset(dst, 0xaa, STEP * F);
   memset(out, 0, sizeof(struct out) * F);
   for (int f = 0; f < F; f++) for (int i = 0; i < STEP; i += fmt[f].bits / 8) {
      uint8_t *at = src + f * STEP + i;
      int k = (i * 37 + 11 + f) & 0xffff;
      float x = (k - 300) * 0.375f;
      if (fmt[f].bits == 8) *at = fmt[f].type == SN && (k & 255) == 128 ? 5 : k;
      else if (fmt[f].bits == 16) *(uint16_t *)at = fmt[f].type == FL ? (k * 97 & 0x83ff) | (k % 31) << 10 : k * 211;
      else memcpy(at, &x, 4);
   }

   VkDescriptorSetLayoutBinding lb[3] = { { 0, VK_DESCRIPTOR_TYPE_UNIFORM_TEXEL_BUFFER, 1, VK_SHADER_STAGE_COMPUTE_BIT }, { 1, VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER, 1, VK_SHADER_STAGE_COMPUTE_BIT },
      { 2, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 1, VK_SHADER_STAGE_COMPUTE_BIT } };
   VkDescriptorSetLayoutCreateInfo lc = { VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO, .bindingCount = 3, .pBindings = lb };
   VkDescriptorSetLayout sl;
   OK(vkCreateDescriptorSetLayout(d, &lc, 0, &sl));
   VkDescriptorPoolSize ps[3] = { { lb[0].descriptorType, F }, { lb[1].descriptorType, F }, { lb[2].descriptorType, F } };
   VkDescriptorPoolCreateInfo dp = { VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO, .maxSets = F, .poolSizeCount = 3, .pPoolSizes = ps };
   VkDescriptorPool dpool;
   OK(vkCreateDescriptorPool(d, &dp, 0, &dpool));
   VkPipelineLayoutCreateInfo pl = { VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .setLayoutCount = 1, .pSetLayouts = &sl };
   VkPipelineLayout lay;
   OK(vkCreatePipelineLayout(d, &pl, 0, &lay));
   VkComputePipelineCreateInfo cp = { VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO, .stage = stage(VK_SHADER_STAGE_COMPUTE_BIT, texel_comp, sizeof texel_comp), .layout = lay };
   VkPipeline pipe;
   OK(vkCreateComputePipelines(d, 0, 1, &cp, 0, &pipe));

   VkCommandBuffer c = begin();
   vkCmdBindPipeline(c, VK_PIPELINE_BIND_POINT_COMPUTE, pipe);
   for (int f = 0; f < F; f++) {
      VkDescriptorSet set;
      VkDescriptorSetAllocateInfo da = { VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO, .descriptorPool = dpool, .descriptorSetCount = 1, .pSetLayouts = &sl };
      OK(vkAllocateDescriptorSets(d, &da, &set));
      VkBufferView v[2];
      VkBufferViewCreateInfo vc = { VK_STRUCTURE_TYPE_BUFFER_VIEW_CREATE_INFO, .buffer = bs, .format = fmt[f].f, .offset = f * STEP + AT, .range = N * fmt[f].channels * fmt[f].bits / 8 };
      OK(vkCreateBufferView(d, &vc, 0, &v[0]));
      vc.buffer = bd;
      OK(vkCreateBufferView(d, &vc, 0, &v[1]));
      VkDescriptorBufferInfo bi = { bo, f * sizeof(struct out), sizeof(struct out) };
      VkWriteDescriptorSet w[3];
      for (int i = 0; i < 3; i++)
         w[i] = (VkWriteDescriptorSet){ VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, .dstSet = set, .dstBinding = i, .descriptorCount = 1, .descriptorType = lb[i].descriptorType, .pTexelBufferView = &v[i & 1], .pBufferInfo = &bi };
      vkUpdateDescriptorSets(d, 3, w, 0, 0);
      vkCmdBindDescriptorSets(c, VK_PIPELINE_BIND_POINT_COMPUTE, lay, 0, 1, &set, 0, 0);
      vkCmdDispatch(c, 1, 1, 1);
   }
   run(c);
   if (recording()) { puts("recording: nothing checked"); return 0; }

   int all = 0;
   for (int f = 0; f < F; f++) {
      int bad = 0, copy = 0, size = fmt[f].channels * fmt[f].bits / 8;
      for (int i = 0; i < ROOM; i++) for (int k = 0; k < 4; k++) {
         float want = i < N && k == 3 ? 1 : 0, got = out[f].v[i][k];
         int from = fmt[f].swap && k < 3 ? 2 - k : k;
         const uint8_t *at = src + f * STEP + AT + i * size + from * fmt[f].bits / 8;
         if (i < N && k < fmt[f].channels) {
            if (fmt[f].bits == 8) want = fmt[f].type == UN ? *at / 255.f : fmaxf(*(const int8_t *)at / 127.f, -1);
            else if (fmt[f].bits == 16) want = fmt[f].type == UN ? *(const uint16_t *)at / 65535.f : half(*(const uint16_t *)at);
            else memcpy(&want, at, 4);
         }
         if (fabsf(want - got) > (fmt[f].type == FL ? 0 : 1e-6f) || got != got)
            if (bad++ < 2) printf("%s element %d channel %d: %g, want %g\n", fmt[f].name, i, k, got, want);
      }
      for (int i = 0; i < STEP; i++)
         copy += dst[f * STEP + i] != (i >= AT && i < AT + N * size ? src[f * STEP + i] : 0xaa);
      int sizes = (out[f].sizes[0] != N) + (out[f].sizes[1] != N);
      printf("%-12s read: %d of %d wrong, stored: %d of %d bytes wrong, sizes %d %d\n", fmt[f].name, bad, ROOM * 4, copy, STEP, out[f].sizes[0], out[f].sizes[1]);
      all += bad + copy + sizes;
   }
   puts(all ? "FAIL" : "pass");
   return all != 0;
}
