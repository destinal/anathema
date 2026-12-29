/* SPDX-License-Identifier: MIT
 * vkneed: what our Metal runtime asks of a Vulkan device (vk.mm) and what this one answers; and the formats r2test uses. */
#include <stdio.h>
#include <string.h>
#include <vulkan/vulkan.h>
int main(void)
{
   VkApplicationInfo ai = { VK_STRUCTURE_TYPE_APPLICATION_INFO, .apiVersion = VK_API_VERSION_1_3 };
   VkInstanceCreateInfo ici = { VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .pApplicationInfo = &ai };
   VkInstance in; VkPhysicalDevice p; uint32_t n = 1;
   if (vkCreateInstance(&ici, 0, &in)) return 1;
   vkEnumeratePhysicalDevices(in, &n, &p);
   VkPhysicalDeviceRobustness2FeaturesEXT r2 = { VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ROBUSTNESS_2_FEATURES_EXT };
   VkPhysicalDeviceVulkan13Features f13 = { VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES, &r2 };
   VkPhysicalDeviceVulkan12Features f12 = { VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES, &f13 };
   VkPhysicalDeviceVulkan11Features f11 = { VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_FEATURES, &f12 };
   VkPhysicalDeviceFeatures2 f = { VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2, &f11 };
   vkGetPhysicalDeviceFeatures2(p, &f);
#define S(s, x) printf("%s%s", s.x ? "" : "NO ", #x "\n")
   puts("must be there:"); S(f12, bufferDeviceAddress); S(f.features, shaderInt64); S(f12, vulkanMemoryModel); S(f12, timelineSemaphore);
   puts("fixed bindings (else no textures at all):"); S(r2, nullDescriptor);
   VkExtensionProperties x[300]; n = 300; vkEnumerateDeviceExtensionProperties(p, 0, &n, x);
   const char *w[] = { "VK_KHR_push_descriptor", "VK_KHR_dynamic_rendering_local_read", "VK_KHR_vertex_attribute_divisor", "VK_EXT_robustness2", "VK_EXT_external_memory_host", "VK_EXT_attachment_feedback_loop_layout", "VK_EXT_shader_stencil_export", "VK_KHR_fragment_shader_barycentric", "VK_EXT_memory_budget" };
   for (int i = 0; i < 9; i++) { int h = 0; for (uint32_t k = 0; k < n; k++) h |= !strcmp(x[k].extensionName, w[i]); printf("%s%s\n", h ? "" : "NO ", w[i]); }
   puts("used when there:"); S(f12, runtimeDescriptorArray); S(f12, descriptorBindingSampledImageUpdateAfterBind); S(f13, dynamicRendering); S(f13, subgroupSizeControl);
   S(f12, shaderInt8); S(f12, shaderFloat16); S(f12, storageBuffer8BitAccess); S(f11, storageBuffer16BitAccess); S(f.features, shaderInt16); S(f.features, shaderFloat64); S(f12, shaderBufferInt64Atomics);
   S(f.features, geometryShader); S(f.features, fragmentStoresAndAtomics); S(f.features, vertexPipelineStoresAndAtomics); S(f.features, independentBlend); S(f.features, dualSrcBlend); S(f.features, textureCompressionBC); S(f.features, occlusionQueryPrecise); S(f.features, robustBufferAccess); S(f.features, sampleRateShading);
   static const struct { VkFormat f; const char *n; } t[] = { { 37, "RGBA8" }, { 44, "BGRA8" }, { 43, "RGBA8 sRGB" }, { 9, "R8" }, { 97, "RGBA16F" }, { 83, "RG16F" }, { 109, "RGBA32F" }, { 100, "R32F" }, { 98, "R32U" }, { 101, "RG32U" }, { 107, "RGBA32U" }, { 58, "BGR10A2" }, { 126, "D32F" }, { 130, "D32F S8" }, { 127, "S8" }, { 133, "BC1" }, { 137, "BC3" }, { 145, "BC7" }, { 143, "BC6H" }, { 157, "ASTC 4x4" } };
   for (unsigned i = 0; i < sizeof t / sizeof *t; i++) {
      VkFormatProperties q; vkGetPhysicalDeviceFormatProperties(p, t[i].f, &q); VkFormatFeatureFlags o = q.optimalTilingFeatures;
      printf("%-10s %s %s %s %s %s\n", t[i].n, o & 1 ? "sample" : "-", o & 2 ? "image" : "-", o & 0x80 ? "target" : "-", o & 0x100 ? "blend" : "-", o & 0x200 ? "depth" : "-");
   }
   VkPhysicalDeviceProperties pr; vkGetPhysicalDeviceProperties(p, &pr);
   printf("push %u, samplers %u, textures %u, images %u, samples %x, shared %u, texture %u\n", pr.limits.maxPushConstantsSize, pr.limits.maxPerStageDescriptorSamplers, pr.limits.maxPerStageDescriptorSampledImages, pr.limits.maxPerStageDescriptorStorageImages, pr.limits.framebufferColorSampleCounts, pr.limits.maxComputeSharedMemorySize, pr.limits.maxImageDimension2D);
   return 0;
}
