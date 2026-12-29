/* SPDX-License-Identifier: MIT
 * One triangle through Vulkan on the svga3d front: vertex buffer, clear, draw, copy of the picture into a buffer.
 * vktri [OUT.ppm]: on a card (or the simulated one) the pixels are checked; into a recording there are none, only the calls are. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <vulkan/vulkan.h>
#include "tri.vert.h"
#include "tri.frag.h"
#define OK(x) do { VkResult r_ = (x); if (r_) { fprintf(stderr, "vktri: line %d: %s = %d\n", __LINE__, #x, r_); return 1; } } while (0)
enum { W = 256, H = 256 };
static VkDevice d;
static VkPhysicalDeviceMemoryProperties mp;

static VkDeviceMemory mem(VkMemoryRequirements r, VkMemoryPropertyFlags f)
{
   VkDeviceMemory m = 0;
   for (uint32_t i = 0; i < mp.memoryTypeCount; i++)
      if ((r.memoryTypeBits >> i & 1) && (mp.memoryTypes[i].propertyFlags & f) == f) {
         VkMemoryAllocateInfo a = { VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, 0, r.size, i };
         if (!vkAllocateMemory(d, &a, 0, &m)) return m;
      }
   fprintf(stderr, "vktri: no memory for bits %x flags %x\n", r.memoryTypeBits, f);
   exit(1);
}

static VkBuffer buffer(VkDeviceSize n, VkBufferUsageFlags u, void **map)
{
   VkBufferCreateInfo c = { VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .size = n, .usage = u };
   VkBuffer b; VkMemoryRequirements r;
   if (vkCreateBuffer(d, &c, 0, &b)) exit(1);
   vkGetBufferMemoryRequirements(d, b, &r);
   VkDeviceMemory m = mem(r, VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT);
   if (vkBindBufferMemory(d, b, m, 0) || vkMapMemory(d, m, 0, VK_WHOLE_SIZE, 0, map)) exit(1);
   return b;
}

static VkShaderModule module(const uint32_t *w, size_t n)
{
   VkShaderModuleCreateInfo c = { VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO, .codeSize = n, .pCode = w };
   VkShaderModule m = 0;
   vkCreateShaderModule(d, &c, 0, &m);
   return m;
}

int main(int ac, char **av)
{
   VkApplicationInfo ai = { VK_STRUCTURE_TYPE_APPLICATION_INFO, .apiVersion = VK_API_VERSION_1_3 };
   VkInstanceCreateInfo ici = { VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .pApplicationInfo = &ai };
   VkInstance in; VkPhysicalDevice p; uint32_t n = 1;
   OK(vkCreateInstance(&ici, 0, &in));
   vkEnumeratePhysicalDevices(in, &n, &p);
   if (!n) { fprintf(stderr, "vktri: no device\n"); return 1; }
   VkPhysicalDeviceProperties pr;
   vkGetPhysicalDeviceProperties(p, &pr);
   vkGetPhysicalDeviceMemoryProperties(p, &mp);
   printf("%s, Vulkan %u.%u, %u vertex buffers, heap %llu MB\n", pr.deviceName, VK_API_VERSION_MAJOR(pr.apiVersion), VK_API_VERSION_MINOR(pr.apiVersion),
          pr.limits.maxVertexInputBindings, (unsigned long long)mp.memoryHeaps[0].size >> 20);
   float one = 1;
   VkDeviceQueueCreateInfo qi = { VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, .queueCount = 1, .pQueuePriorities = &one };
   VkPhysicalDeviceVulkan13Features f13 = { VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES, .dynamicRendering = 1, .synchronization2 = 1 };
   VkDeviceCreateInfo di = { VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, .pNext = &f13, .queueCreateInfoCount = 1, .pQueueCreateInfos = &qi };
   OK(vkCreateDevice(p, &di, 0, &d));
   VkQueue q; vkGetDeviceQueue(d, 0, 0, &q);

   static const float v[3][5] = { { 0, -.8f, 1, 0, 0 }, { .8f, .8f, 0, 1, 0 }, { -.8f, .8f, 0, 0, 1 } };
   void *vm, *om;
   VkBuffer vb = buffer(sizeof v, VK_BUFFER_USAGE_VERTEX_BUFFER_BIT, &vm), out = buffer(W * H * 4, VK_BUFFER_USAGE_TRANSFER_DST_BIT, &om);
   memcpy(vm, v, sizeof v);
   memset(om, 0xee, W * H * 4);

   VkImageCreateInfo ic = { VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .imageType = VK_IMAGE_TYPE_2D, .format = VK_FORMAT_B8G8R8A8_UNORM, .extent = { W, H, 1 },
      .mipLevels = 1, .arrayLayers = 1, .samples = 1, .usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT };
   VkImage im; VkMemoryRequirements r;
   OK(vkCreateImage(d, &ic, 0, &im));
   vkGetImageMemoryRequirements(d, im, &r);
   OK(vkBindImageMemory(d, im, mem(r, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT), 0));
   VkImageSubresourceRange all = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1 };
   VkImageViewCreateInfo vi = { VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO, .image = im, .viewType = VK_IMAGE_VIEW_TYPE_2D, .format = ic.format, .subresourceRange = all };
   VkImageView iv;
   OK(vkCreateImageView(d, &vi, 0, &iv));

   VkPipelineLayoutCreateInfo pl = { VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO };
   VkPipelineLayout lay;
   OK(vkCreatePipelineLayout(d, &pl, 0, &lay));
   VkPipelineShaderStageCreateInfo st[2] = {
      { VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_VERTEX_BIT, .module = module(tri_vert, sizeof tri_vert), .pName = "main" },
      { VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_FRAGMENT_BIT, .module = module(tri_frag, sizeof tri_frag), .pName = "main" } };
   VkVertexInputBindingDescription vbd = { 0, 20, 0 };
   VkVertexInputAttributeDescription va[2] = { { 0, 0, VK_FORMAT_R32G32_SFLOAT, 0 }, { 1, 0, VK_FORMAT_R32G32B32_SFLOAT, 8 } };
   VkPipelineVertexInputStateCreateInfo vs = { VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO, .vertexBindingDescriptionCount = 1,
      .pVertexBindingDescriptions = &vbd, .vertexAttributeDescriptionCount = 2, .pVertexAttributeDescriptions = va };
   VkPipelineInputAssemblyStateCreateInfo ia = { VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO, .topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST };
   VkViewport vp = { 0, 0, W, H, 0, 1 }; VkRect2D sc = { { 0, 0 }, { W, H } };
   VkPipelineViewportStateCreateInfo vps = { VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO, .viewportCount = 1, .pViewports = &vp, .scissorCount = 1, .pScissors = &sc };
   VkPipelineRasterizationStateCreateInfo rs = { VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO, .lineWidth = 1 };
   VkPipelineMultisampleStateCreateInfo ms = { VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO, .rasterizationSamples = 1 };
   VkPipelineColorBlendAttachmentState cba = { .colorWriteMask = 15 };
   VkPipelineColorBlendStateCreateInfo cb = { VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO, .attachmentCount = 1, .pAttachments = &cba };
   VkPipelineRenderingCreateInfo ri = { VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO, .colorAttachmentCount = 1, .pColorAttachmentFormats = &ic.format };
   VkGraphicsPipelineCreateInfo gp = { VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO, .pNext = &ri, .stageCount = 2, .pStages = st, .pVertexInputState = &vs,
      .pInputAssemblyState = &ia, .pViewportState = &vps, .pRasterizationState = &rs, .pMultisampleState = &ms, .pColorBlendState = &cb, .layout = lay };
   VkPipeline pipe;
   OK(vkCreateGraphicsPipelines(d, 0, 1, &gp, 0, &pipe));

   VkCommandPoolCreateInfo pc = { VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO };
   VkCommandPool pool;
   OK(vkCreateCommandPool(d, &pc, 0, &pool));
   VkCommandBufferAllocateInfo ca = { VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, 0, pool, 0, 1 };
   VkCommandBuffer c;
   OK(vkAllocateCommandBuffers(d, &ca, &c));
   VkCommandBufferBeginInfo bi = { VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO };
   OK(vkBeginCommandBuffer(c, &bi));
   VkImageMemoryBarrier b1 = { VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER, .dstAccessMask = VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT,
      .newLayout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL, .image = im, .subresourceRange = all };
   vkCmdPipelineBarrier(c, VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT, VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT, 0, 0, 0, 0, 0, 1, &b1);
   VkRenderingAttachmentInfo at = { VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO, .imageView = iv, .imageLayout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
      .loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR, .storeOp = VK_ATTACHMENT_STORE_OP_STORE, .clearValue.color.float32 = { .25f, .25f, .25f, 1 } };
   VkRenderingInfo rn = { VK_STRUCTURE_TYPE_RENDERING_INFO, .renderArea = sc, .layerCount = 1, .colorAttachmentCount = 1, .pColorAttachments = &at };
   vkCmdBeginRendering(c, &rn);
   VkDeviceSize zero = 0;
   /* counted, clipped away, any, counted again, not at all: like a Metal pass with visibility results */
   VkQueryPoolCreateInfo qc = { VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO, .queryType = VK_QUERY_TYPE_OCCLUSION, .queryCount = 64 }; VkQueryPool qp;
   OK(vkCreateQueryPool(d, &qc, 0, &qp));
   vkResetQueryPool(d, qp, 0, 64);
   for (int i = 0; i < 4; i++) {
      VkRect2D none = { { 0, 0 }, { 1, 1 } };
      vkCmdSetScissor(c, 0, 1, i == 1 ? &none : &sc);
      vkCmdBeginQuery(c, qp, i, i == 2 ? 0 : VK_QUERY_CONTROL_PRECISE_BIT);
      if (!i) {
         /* only now, as the Metal layer does it: the query begins before there is anything to draw with */
         vkCmdBindPipeline(c, VK_PIPELINE_BIND_POINT_GRAPHICS, pipe);
         vkCmdBindVertexBuffers(c, 0, 1, &vb, &zero);
      }
      vkCmdDraw(c, 3, 1, 0, 0);
      vkCmdEndQuery(c, qp, i);
   }
   vkCmdDraw(c, 3, 1, 0, 0);
   vkCmdEndRendering(c);
   uint64_t *qm; VkBuffer qb = buffer(4096, VK_BUFFER_USAGE_TRANSFER_DST_BIT, (void *)&qm);
   vkCmdCopyQueryPoolResults(c, qp, 0, 4, qb, 0, 8, VK_QUERY_RESULT_64_BIT | VK_QUERY_RESULT_WAIT_BIT);
   b1.srcAccessMask = b1.dstAccessMask; b1.dstAccessMask = VK_ACCESS_TRANSFER_READ_BIT;
   b1.oldLayout = b1.newLayout; b1.newLayout = VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
   vkCmdPipelineBarrier(c, VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT, 0, 0, 0, 0, 0, 1, &b1);
   VkBufferImageCopy cp = { .imageSubresource = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1 }, .imageExtent = { W, H, 1 } };
   vkCmdCopyImageToBuffer(c, im, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, out, 1, &cp);
   OK(vkEndCommandBuffer(c));
   VkSubmitInfo si = { VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = 1, .pCommandBuffers = &c };
   OK(vkQueueSubmit(q, 1, &si, 0));
   OK(vkQueueWaitIdle(q));

   const uint8_t *o = om;
#define PX(x, y) o[((y) * W + (x)) * 4 + 2], o[((y) * W + (x)) * 4 + 1], o[((y) * W + (x)) * 4]
   printf("corner %d %d %d, middle %d %d %d, near the top %d %d %d\n", PX(2, 2), PX(128, 128), PX(128, 32));
   if (ac > 1) {
      FILE *f = fopen(av[1], "wb");
      fprintf(f, "P6 %d %d 255\n", W, H);
      for (int i = 0; i < W * H; i++) fwrite((uint8_t[]){ o[i * 4 + 2], o[i * 4 + 1], o[i * 4] }, 1, 3, f);
      fclose(f);
   }
   int good = o[2 * W * 4 + 8] == 64 && o[(32 * W + 128) * 4 + 2] > 200 && o[(128 * W + 128) * 4 + 1] > 40;
   uint64_t want = 0;
   for (int i = 0; i < W * H; i++) want += memcmp(o + 4 * i, o, 4) != 0;
   printf("counted %llu %llu %llu %llu of %llu pixels\n", (unsigned long long)qm[0], (unsigned long long)qm[1], (unsigned long long)qm[2], (unsigned long long)qm[3], (unsigned long long)want);
   good &= qm[0] == want && !qm[1] && qm[2] && qm[3] == want;
   if (getenv("ANASVGA_RECORD")) { puts("recording: pixels not checked"); return 0; }
   puts(good ? "vktri: pass" : "vktri: FAIL");
   return !good;
}
