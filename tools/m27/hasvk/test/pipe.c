/* pipe (needs pipe.inc: plainvs[], an empty vertex shader) FRAGMENT.spv [VERTEX.spv]: builds one graphics pipeline from a fragment shader and says how long that took: for shaders that a driver's compiler refuses or is slow with (works on Mesa's
 * fake device, too). Descriptors are taken from the module's own decorations; without a vertex shader the inputs are undefined. SPDX-License-Identifier: MIT */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <vulkan/vulkan.h>
#include "pipe.inc"
#define CK(x) do { VkResult r_ = (x); if (r_) { fprintf(stderr, "pipe: %s = %d\n", #x, r_); exit(3); } } while (0)
static uint32_t *rd(const char *p, size_t *n) { FILE *f = fopen(p, "rb"); if (!f) { perror(p); exit(2); } fseek(f, 0, SEEK_END); *n = ftell(f); rewind(f); uint32_t *b = malloc(*n); if (fread(b, 1, *n, f) != *n) exit(2); fclose(f); return b; }
static VkDescriptorSetLayoutBinding lb[4][256]; static uint32_t nb[4];
static void bindings(const uint32_t *w, size_t n, VkShaderStageFlags st)
{
    uint32_t max = w[3]; struct id { uint32_t op, a, b, c, set, bind, has; } *id = calloc(max, sizeof *id); n /= 4;
    for (size_t i = 5; i < n && w[i] >> 16; i += w[i] >> 16) { const uint32_t *o = w + i; uint32_t op = o[0] & 0xffff;
        if (op == 71 && o[2] == 33) id[o[1]].bind = o[3], id[o[1]].has = 1; if (op == 71 && o[2] == 34) id[o[1]].set = o[3];   /* OpDecorate Binding, DescriptorSet */
        if (op == 25) id[o[1]] = (struct id){op, o[3], o[7]}; if (op == 26) id[o[1]].op = op; if (op == 27) id[o[1]] = (struct id){op, o[2]}; if (op == 28) id[o[1]] = (struct id){op, o[2], o[3]}; if (op == 32) id[o[1]] = (struct id){op, o[3], o[2]}; if (op == 43) id[o[2]].a = o[3];
        if (op == 59 && id[o[2]].has) { struct id *v = &id[o[2]], *t = &id[id[o[1]].a]; uint32_t count = 1; if (t->op == 28) { count = id[t->b].a; t = &id[t->a]; }
            VkDescriptorType k = t->op == 26 ? VK_DESCRIPTOR_TYPE_SAMPLER : t->op == 27 ? VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER : t->op == 25 ? t->a == 5 ? t->b == 2 ? VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER : VK_DESCRIPTOR_TYPE_UNIFORM_TEXEL_BUFFER : t->b == 2 ? VK_DESCRIPTOR_TYPE_STORAGE_IMAGE : VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE : id[o[1]].b == 2 ? VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER : VK_DESCRIPTOR_TYPE_STORAGE_BUFFER;
            uint32_t s = v->set & 3, j = 0; while (j < nb[s] && lb[s][j].binding != v->bind) j++; if (j == nb[s]) lb[s][nb[s]++] = (VkDescriptorSetLayoutBinding){v->bind, k, count, 0}; lb[s][j].stageFlags |= st; } }
    free(id);
}
int main(int argc, char **argv)
{
    if (argc < 2) return 2; size_t fn, vn = sizeof plainvs; uint32_t *fs = rd(argv[1], &fn); const uint32_t *vs = plainvs; if (argc > 2) vs = rd(argv[2], &vn); bindings(fs, fn, VK_SHADER_STAGE_FRAGMENT_BIT); bindings(vs, vn, VK_SHADER_STAGE_VERTEX_BIT);
    VkApplicationInfo ai = {VK_STRUCTURE_TYPE_APPLICATION_INFO, .apiVersion = VK_API_VERSION_1_3}; VkInstanceCreateInfo ic = {VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .pApplicationInfo = &ai}; VkInstance in; CK(vkCreateInstance(&ic, 0, &in));
    uint32_t one = 1; VkPhysicalDevice pd; if (vkEnumeratePhysicalDevices(in, &one, &pd) < 0 || !one) { fprintf(stderr, "pipe: no device\n"); return 3; } VkPhysicalDeviceProperties pp; vkGetPhysicalDeviceProperties(pd, &pp); printf("%s\n", pp.deviceName);
    VkPhysicalDeviceVulkan13Features f3 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES}; VkPhysicalDeviceVulkan12Features f2 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES, &f3}; VkPhysicalDeviceVulkan11Features f1 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_FEATURES, &f2}; VkPhysicalDeviceFeatures2 f = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2, &f1}; vkGetPhysicalDeviceFeatures2(pd, &f);
    float pr = 1; VkDeviceQueueCreateInfo qc = {VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, .queueCount = 1, .pQueuePriorities = &pr}; VkDeviceCreateInfo dc = {VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, &f, .queueCreateInfoCount = 1, .pQueueCreateInfos = &qc}; VkDevice d; CK(vkCreateDevice(pd, &dc, 0, &d));
    VkDescriptorSetLayout sl[4]; for (int s = 0; s < 4; s++) { VkDescriptorSetLayoutCreateInfo lc = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO, .bindingCount = nb[s], .pBindings = lb[s]}; CK(vkCreateDescriptorSetLayout(d, &lc, 0, &sl[s])); }
    VkPushConstantRange pc = {VK_SHADER_STAGE_ALL, 0, 128}; VkPipelineLayoutCreateInfo plc = {VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .setLayoutCount = 4, .pSetLayouts = sl, .pushConstantRangeCount = 1, .pPushConstantRanges = &pc}; VkPipelineLayout pl; CK(vkCreatePipelineLayout(d, &plc, 0, &pl));
    VkShaderModule m[2]; VkShaderModuleCreateInfo sm = {VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO, 0, 0, vn, vs}; CK(vkCreateShaderModule(d, &sm, 0, &m[0])); sm.codeSize = fn; sm.pCode = fs; CK(vkCreateShaderModule(d, &sm, 0, &m[1])); VkFormat cf = VK_FORMAT_B8G8R8A8_UNORM;
    /* the entry point's name: OpEntryPoint = 15 */ const char *name[2] = {"main", "main"}; for (int k = 0; k < 2; k++) { const uint32_t *w = k ? fs : vs; for (size_t i = 5; i < (k ? fn : vn) / 4; i += w[i] >> 16) if ((w[i] & 0xffff) == 15) { name[k] = (const char *)(w + i + 3); break; } }
    VkPipelineShaderStageCreateInfo st[2] = {{VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_VERTEX_BIT, .module = m[0], .pName = name[0]}, {VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, .stage = VK_SHADER_STAGE_FRAGMENT_BIT, .module = m[1], .pName = name[1]}};
    VkPipelineVertexInputStateCreateInfo vi = {VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO}; VkPipelineInputAssemblyStateCreateInfo ia = {VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO, .topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST}; VkViewport vp = {0, 0, 16, 16, 0, 1}; VkRect2D sc = {{0, 0}, {16, 16}}; VkPipelineViewportStateCreateInfo vs2 = {VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO, 0, 0, 1, &vp, 1, &sc};
    VkPipelineRasterizationStateCreateInfo rs = {VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO, .lineWidth = 1}; VkPipelineMultisampleStateCreateInfo ms = {VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO, .rasterizationSamples = 1}; VkPipelineColorBlendAttachmentState at = {.colorWriteMask = 15}; VkPipelineColorBlendStateCreateInfo bs = {VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO, .attachmentCount = 1, .pAttachments = &at};
    VkPipelineRenderingCreateInfo rn = {VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO, .colorAttachmentCount = 1, .pColorAttachmentFormats = &cf}; VkGraphicsPipelineCreateInfo gp = {VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO, &rn, .stageCount = 2, .pStages = st, .pVertexInputState = &vi, .pInputAssemblyState = &ia, .pViewportState = &vs2, .pRasterizationState = &rs, .pMultisampleState = &ms, .pColorBlendState = &bs, .layout = pl};
    struct timespec a, b; clock_gettime(CLOCK_MONOTONIC, &a); VkPipeline p; VkResult r = vkCreateGraphicsPipelines(d, 0, 1, &gp, 0, &p); clock_gettime(CLOCK_MONOTONIC, &b); printf("pipe: result %d after %.2f s, %u bindings\n", r, b.tv_sec - a.tv_sec + (b.tv_nsec - a.tv_nsec) / 1e9, nb[0] + nb[1] + nb[2] + nb[3]); return r != 0;
}
