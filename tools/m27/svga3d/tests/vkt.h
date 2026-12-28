/* SPDX-License-Identifier: MIT
 * What the small Vulkan tests share: device, memory, buffers, modules, one command buffer that is run and waited for. */
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <vulkan/vulkan.h>
#define OK(x) do { VkResult r_ = (x); if (r_) { fprintf(stderr, "%s:%d: %s = %d\n", __FILE__, __LINE__, #x, r_); exit(1); } } while (0)
static VkDevice d;
static VkPhysicalDevice p;
static VkPhysicalDeviceMemoryProperties mp;
static VkQueue q;
static VkCommandPool pool;

static inline bool recording(void) { return getenv("ANASVGA_RECORD") != NULL; }

static void start(void)
{
   VkApplicationInfo ai = { VK_STRUCTURE_TYPE_APPLICATION_INFO, .apiVersion = VK_API_VERSION_1_3 };
   VkInstanceCreateInfo ici = { VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .pApplicationInfo = &ai };
   VkInstance in; uint32_t n = 1;
   OK(vkCreateInstance(&ici, 0, &in));
   vkEnumeratePhysicalDevices(in, &n, &p);
   if (!n) { fprintf(stderr, "no device\n"); exit(1); }
   VkPhysicalDeviceProperties pr;
   vkGetPhysicalDeviceProperties(p, &pr);
   vkGetPhysicalDeviceMemoryProperties(p, &mp);
   printf("%s\n", pr.deviceName);
   float one = 1;
   VkDeviceQueueCreateInfo qi = { VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, .queueCount = 1, .pQueuePriorities = &one };
   VkPhysicalDeviceRobustness2FeaturesEXT rb = { VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ROBUSTNESS_2_FEATURES_EXT, .nullDescriptor = 1 };
   const char *ext = VK_EXT_ROBUSTNESS_2_EXTENSION_NAME;
   VkPhysicalDeviceVulkan13Features f13 = { VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES, .pNext = &rb, .dynamicRendering = 1, .synchronization2 = 1 };
   VkPhysicalDeviceVulkan12Features f12 = { VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES, .pNext = &f13, .bufferDeviceAddress = 1, .hostQueryReset = 1 };
   VkPhysicalDeviceFeatures f = { .shaderInt64 = 1, .occlusionQueryPrecise = 1 };
   VkDeviceCreateInfo di = { VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, .pNext = &f12, .queueCreateInfoCount = 1, .pQueueCreateInfos = &qi, .pEnabledFeatures = &f, .enabledExtensionCount = 1, .ppEnabledExtensionNames = &ext };
   OK(vkCreateDevice(p, &di, 0, &d));
   vkGetDeviceQueue(d, 0, 0, &q);
   VkCommandPoolCreateInfo pc = { VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO };
   OK(vkCreateCommandPool(d, &pc, 0, &pool));
}

static VkDeviceMemory mem(VkMemoryRequirements r, VkMemoryPropertyFlags f)
{
   VkDeviceMemory m = 0;
   VkMemoryAllocateFlagsInfo fi = { VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_FLAGS_INFO, .flags = VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT };
   for (uint32_t i = 0; i < mp.memoryTypeCount; i++)
      if ((r.memoryTypeBits >> i & 1) && (mp.memoryTypes[i].propertyFlags & f) == f) {
         VkMemoryAllocateInfo a = { VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, &fi, r.size, i };
         if (!vkAllocateMemory(d, &a, 0, &m)) return m;
      }
   fprintf(stderr, "no memory for bits %x flags %x\n", r.memoryTypeBits, f);
   exit(1);
}

static inline VkBuffer buffer(VkDeviceSize n, VkBufferUsageFlags u, void *map)
{
   VkBufferCreateInfo c = { VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .size = n, .usage = u | VK_BUFFER_USAGE_SHADER_DEVICE_ADDRESS_BIT };
   VkBuffer b; VkMemoryRequirements r;
   OK(vkCreateBuffer(d, &c, 0, &b));
   vkGetBufferMemoryRequirements(d, b, &r);
   VkDeviceMemory m = mem(r, VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT);
   OK(vkBindBufferMemory(d, b, m, 0));
   OK(vkMapMemory(d, m, 0, VK_WHOLE_SIZE, 0, map));
   return b;
}

static inline VkDeviceAddress address(VkBuffer b)
{
   VkBufferDeviceAddressInfo i = { VK_STRUCTURE_TYPE_BUFFER_DEVICE_ADDRESS_INFO, .buffer = b };
   return vkGetBufferDeviceAddress(d, &i);
}

static inline VkPipelineShaderStageCreateInfo stage(VkShaderStageFlagBits s, const uint32_t *w, size_t n)
{
   VkShaderModuleCreateInfo c = { VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO, .codeSize = n, .pCode = w };
   VkShaderModule m;
   OK(vkCreateShaderModule(d, &c, 0, &m));
   return (VkPipelineShaderStageCreateInfo){ VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = s, .module = m, .pName = "main" };
}

static inline VkCommandBuffer begin(void)
{
   VkCommandBufferAllocateInfo ca = { VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, 0, pool, 0, 1 };
   VkCommandBufferBeginInfo bi = { VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO };
   VkCommandBuffer c;
   OK(vkAllocateCommandBuffers(d, &ca, &c));
   OK(vkBeginCommandBuffer(c, &bi));
   return c;
}

static inline void run(VkCommandBuffer c)
{
   VkSubmitInfo si = { VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = 1, .pCommandBuffers = &c };
   OK(vkEndCommandBuffer(c));
   OK(vkQueueSubmit(q, 1, &si, 0));
   OK(vkQueueWaitIdle(q));
}
