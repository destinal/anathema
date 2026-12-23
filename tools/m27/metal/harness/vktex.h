// SPDX-License-Identifier: MIT
// vktex.h: textures and samplers for vkrun and vkdraw, bound as the runtime binds them (air2spv/abi.h): by index in
// the bindless arrays of set 0, or, for a shader translated with fixed bindings, as descriptors of their own that are
// pushed for the dispatch or draw. air2spv's OUT.json.bind says which descriptors those are.
#pragma once
#include <vulkan/vulkan.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "../air2spv/abi.h"
#include "manifest.h"

#define VT_CK(x) do { VkResult r_ = (x); if (r_ != VK_SUCCESS) { fprintf(stderr, "vktex: %s = %d (line %d)\n", #x, r_, __LINE__); exit(3); } } while (0)
enum { VT_SAMPLED, VT_STORAGE, VT_SAMPLER, VT_UTEXEL, VT_STEXEL }; // KernelInfo's Binding::Kind = the bindless binding number
#define VT_LEVELS 16

struct vt_image { VkImage img; void *map; VkBuffer buf; VkImageView sampled, storage[VT_LEVELS]; VkBufferView texel; uint32_t layers, bytes; const struct mf_texture *t; };
struct vt_binding { uint32_t binding, kind, index, level, variant, constant, def, stage; };
struct vt {
	VkPhysicalDevice phys;
	VkDevice dev;
	VkQueue q;
	uint32_t family;
	struct vt_image im[16];
	int n;
	int slot[ANA_MAX_TEXTURES + 1];                           // -> im, -1: nothing bound
	VkSampler smp[ANA_MAX_SAMPLERS + 1][ANA_SAMPLER_VARIANTS]; // the last one: the default sampler
	VkSampler csmp[2][8][ANA_SAMPLER_VARIANTS];               // constexpr samplers by stage
	int ncsmp[2];
	struct vt_binding b[64];
	int nb;
	int fixed;
	VkDescriptorSetLayout layout;
	VkDescriptorSet set;
};

static uint32_t vt_mem(VkPhysicalDevice p, uint32_t bits, VkMemoryPropertyFlags want)
{
	VkPhysicalDeviceMemoryProperties mp;
	vkGetPhysicalDeviceMemoryProperties(p, &mp);
	for (uint32_t i = 0; i < mp.memoryTypeCount; i++)
		if ((bits & (1u << i)) && (mp.memoryTypes[i].propertyFlags & want) == want) return i;
	fprintf(stderr, "vktex: no memory type\n");
	exit(3);
}

static VkBuffer vt_buffer(struct vt *v, size_t size, VkBufferUsageFlags usage, VkDeviceMemory *m, void **map)
{
	VkBufferCreateInfo bi = {VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO};
	bi.size = size;
	bi.usage = usage;
	VkBuffer b;
	VT_CK(vkCreateBuffer(v->dev, &bi, NULL, &b));
	VkMemoryRequirements r;
	vkGetBufferMemoryRequirements(v->dev, b, &r);
	VkMemoryAllocateInfo ai = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO};
	ai.allocationSize = r.size;
	ai.memoryTypeIndex = vt_mem(v->phys, r.memoryTypeBits, VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT);
	VT_CK(vkAllocateMemory(v->dev, &ai, NULL, m));
	VT_CK(vkBindBufferMemory(v->dev, b, *m, 0));
	VT_CK(vkMapMemory(v->dev, *m, 0, VK_WHOLE_SIZE, 0, map));
	return b;
}

// the features this needs, read from and written to the structures the caller passes to vkCreateDevice
static void vt_features(int fixed, const VkPhysicalDeviceVulkan12Features *have, VkPhysicalDeviceVulkan12Features *want, const VkPhysicalDeviceFeatures *hf, VkPhysicalDeviceFeatures *wf)
{
	wf->shaderStorageImageWriteWithoutFormat = hf->shaderStorageImageWriteWithoutFormat;
	wf->shaderStorageImageReadWithoutFormat = hf->shaderStorageImageReadWithoutFormat;
	wf->imageCubeArray = hf->imageCubeArray;
	wf->shaderSampledImageArrayDynamicIndexing = hf->shaderSampledImageArrayDynamicIndexing;
	wf->shaderStorageImageArrayDynamicIndexing = hf->shaderStorageImageArrayDynamicIndexing;
	if (fixed) return;
	want->descriptorIndexing = have->descriptorIndexing;
	want->runtimeDescriptorArray = have->runtimeDescriptorArray;
	want->descriptorBindingPartiallyBound = have->descriptorBindingPartiallyBound;
	want->shaderSampledImageArrayNonUniformIndexing = have->shaderSampledImageArrayNonUniformIndexing;
	want->shaderStorageImageArrayNonUniformIndexing = have->shaderStorageImageArrayNonUniformIndexing;
	want->shaderUniformTexelBufferArrayDynamicIndexing = have->shaderUniformTexelBufferArrayDynamicIndexing;
	want->shaderStorageTexelBufferArrayDynamicIndexing = have->shaderStorageTexelBufferArrayDynamicIndexing;
}

static VkSampler vt_sampler(struct vt *v, int minl, int magl, int mip, const uint32_t addr[3], uint32_t cmp, int variant)
{
	static const VkSamplerAddressMode am[] = {VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE, VK_SAMPLER_ADDRESS_MODE_MIRROR_CLAMP_TO_EDGE, VK_SAMPLER_ADDRESS_MODE_REPEAT, VK_SAMPLER_ADDRESS_MODE_MIRRORED_REPEAT,
	                                          VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_BORDER, VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_BORDER};
	int kind = variant % ANA_SAMPLER_UNCLAMPED;
	VkSamplerCreateInfo si = {VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO};
	si.minFilter = minl && kind != ANA_SAMPLER_INTEGER;
	si.magFilter = magl && kind != ANA_SAMPLER_INTEGER;
	si.mipmapMode = mip == 2;
	si.addressModeU = am[addr[0]]; si.addressModeV = am[addr[1]]; si.addressModeW = am[addr[2]];
	si.maxLod = VK_LOD_CLAMP_NONE;
	si.compareEnable = kind == ANA_SAMPLER_COMPARE;
	si.compareOp = (VkCompareOp)cmp;
	VkSampler s;
	VT_CK(vkCreateSampler(v->dev, &si, NULL, &s));
	return s;
}

static int vt_isfixed(const char *path) // a shader translated with fixed bindings
{
	char line[256];
	int r = 0;
	FILE *f = path ? fopen(path, "r") : NULL;
	while (f && fgets(line, sizeof line, f)) r |= !strncmp(line, "binding", 7);
	if (f) fclose(f);
	return r;
}

static int vt_bindfile(struct vt *v, const char *path, int stage)
{
	FILE *f = path ? fopen(path, "r") : NULL;
	if (!f) return 0;
	char line[256];
	while (fgets(line, sizeof line, f)) {
		uint32_t a[7];
		if (sscanf(line, "constsampler %u %u %u %u %u %u %u", a, a + 1, a + 2, a + 3, a + 4, a + 5, a + 6) == 7 && v->ncsmp[stage] < 8) {
			for (int k = 0; k < ANA_SAMPLER_VARIANTS; k++) v->csmp[stage][v->ncsmp[stage]][k] = vt_sampler(v, a[0], a[1], a[2], a + 3, a[6], k);
			v->ncsmp[stage]++;
		} else if (sscanf(line, "binding %u %u %u %u %u %u %u", a, a + 1, a + 2, a + 3, a + 4, a + 5, a + 6) == 7 && v->nb < 64) {
			v->b[v->nb++] = (struct vt_binding){a[0], a[1], a[2], a[3], a[4], a[5], a[6], stage};
			v->fixed = 1;
		}
	}
	fclose(f);
	return 1;
}

static uint32_t vt_mip(uint32_t x, uint32_t l) { return x >> l ? x >> l : 1; }

static void vt_texel(uint8_t *p, const char *fmt, uint32_t v0)
{
	int n = strncmp(fmt, "rgba", 4) ? 1 : 4;
	for (int c = 0; c < n; c++) {
		uint32_t x = (v0 + 71 * c) & 255;
		if (!strcmp(fmt, "rgba8")) p[c] = (uint8_t)x;
		else if (!strcmp(fmt, "r32ui")) { x = v0; memcpy(p, &x, 4); }
		else if (!strcmp(fmt, "rgba16f")) { // x / 256, exact in a half
			uint16_t h = 0;
			if (x) { int e = 31 - __builtin_clz(x); h = (uint16_t)((e - 8 + 15) << 10 | ((x << (10 - e)) & 1023)); }
			memcpy(p + 2 * c, &h, 2);
		} else { float f = x / 256.0f; memcpy(p + 4 * c, &f, 4); }
	}
}

static size_t vt_size(const struct vt_image *i)
{
	size_t s = 0;
	for (uint32_t l = 0; l < i->t->levels; l++) s += (size_t)vt_mip(i->t->w, l) * vt_mip(i->t->h, l) * vt_mip(i->t->d, l) * i->layers * i->bytes;
	return s;
}

static void vt_copy(struct vt *v, struct vt_image *i, VkBuffer b, int toImage)
{
	VkCommandPoolCreateInfo pi = {VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO};
	pi.queueFamilyIndex = v->family;
	VkCommandPool pool;
	VT_CK(vkCreateCommandPool(v->dev, &pi, NULL, &pool));
	VkCommandBufferAllocateInfo ci = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO};
	ci.commandPool = pool;
	ci.commandBufferCount = 1;
	VkCommandBuffer c;
	VT_CK(vkAllocateCommandBuffers(v->dev, &ci, &c));
	VkCommandBufferBeginInfo bi = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};
	VT_CK(vkBeginCommandBuffer(c, &bi));
	VkImageAspectFlags asp = strcmp(i->t->format, "depth32f") ? VK_IMAGE_ASPECT_COLOR_BIT : VK_IMAGE_ASPECT_DEPTH_BIT;
	VkImageMemoryBarrier mb = {VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER};
	mb.srcAccessMask = mb.dstAccessMask = VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT;
	mb.oldLayout = toImage ? VK_IMAGE_LAYOUT_UNDEFINED : VK_IMAGE_LAYOUT_GENERAL;
	mb.newLayout = VK_IMAGE_LAYOUT_GENERAL;
	mb.srcQueueFamilyIndex = mb.dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
	mb.image = i->img;
	mb.subresourceRange = (VkImageSubresourceRange){asp, 0, i->t->levels, 0, i->layers};
	vkCmdPipelineBarrier(c, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 0, NULL, 0, NULL, 1, &mb);
	size_t off = 0;
	for (uint32_t l = 0; l < i->t->levels; l++) {
		VkBufferImageCopy r = {off, 0, 0, {asp, l, 0, i->layers}, {0, 0, 0}, {vt_mip(i->t->w, l), vt_mip(i->t->h, l), vt_mip(i->t->d, l)}};
		if (toImage) vkCmdCopyBufferToImage(c, b, i->img, VK_IMAGE_LAYOUT_GENERAL, 1, &r);
		else vkCmdCopyImageToBuffer(c, i->img, VK_IMAGE_LAYOUT_GENERAL, b, 1, &r);
		off += (size_t)r.imageExtent.width * r.imageExtent.height * r.imageExtent.depth * i->layers * i->bytes;
	}
	mb.oldLayout = VK_IMAGE_LAYOUT_GENERAL;
	vkCmdPipelineBarrier(c, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 0, NULL, 0, NULL, 1, &mb);
	VT_CK(vkEndCommandBuffer(c));
	VkSubmitInfo si = {VK_STRUCTURE_TYPE_SUBMIT_INFO};
	si.commandBufferCount = 1;
	si.pCommandBuffers = &c;
	VT_CK(vkQueueSubmit(v->q, 1, &si, VK_NULL_HANDLE));
	VT_CK(vkQueueWaitIdle(v->q));
	vkDestroyCommandPool(v->dev, pool, NULL);
}

static void vt_texture(struct vt *v, const struct mf_texture *t)
{
	struct vt_image *i = &v->im[v->n];
	v->slot[t->slot] = v->n++;
	i->t = t;
	const char *F = t->format;
	int depth = !strcmp(F, "depth32f"), cube = !strcmp(t->type, "cube"), array = !strcmp(t->type, "2darray"), vol = !strcmp(t->type, "3d");
	VkFormat f = !strcmp(F, "rgba8") ? VK_FORMAT_R8G8B8A8_UNORM : !strcmp(F, "rgba16f") ? VK_FORMAT_R16G16B16A16_SFLOAT : !strcmp(F, "rgba32f") ? VK_FORMAT_R32G32B32A32_SFLOAT
	           : !strcmp(F, "r32ui") ? VK_FORMAT_R32_UINT : depth ? VK_FORMAT_D32_SFLOAT : VK_FORMAT_R32_SFLOAT;
	i->bytes = !strcmp(F, "rgba16f") ? 8 : !strcmp(F, "rgba32f") ? 16 : 4;
	i->layers = cube ? 6 : array ? t->d : 1;
	struct mf_texture *mt = (struct mf_texture *)t;
	if (array || cube) mt->d = 1;
	size_t size = vt_size(i), off = 0;
	VkDeviceMemory m;
	uint8_t *map;
	int texel = !strcmp(t->type, "buffer");
	i->buf = vt_buffer(v, size, VK_BUFFER_USAGE_TRANSFER_SRC_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT | (texel ? VK_BUFFER_USAGE_UNIFORM_TEXEL_BUFFER_BIT | VK_BUFFER_USAGE_STORAGE_TEXEL_BUFFER_BIT : 0), &m, (void **)&map);
	i->map = map;
	for (uint32_t l = 0; l < t->levels; l++)
		for (uint32_t a = 0; a < i->layers; a++)
			for (uint32_t z = 0; z < vt_mip(t->d, l); z++)
				for (uint32_t y = 0; y < vt_mip(t->h, l); y++)
					for (uint32_t x = 0; x < vt_mip(t->w, l); x++, off += i->bytes)
						vt_texel(map + off, F, x * 37 + y * 59 + z * 83 + a * 101 + l * 29 + t->slot * 13);
	if (texel) {
		VkBufferViewCreateInfo vi = {VK_STRUCTURE_TYPE_BUFFER_VIEW_CREATE_INFO};
		vi.buffer = i->buf;
		vi.format = f;
		vi.range = VK_WHOLE_SIZE;
		VT_CK(vkCreateBufferView(v->dev, &vi, NULL, &i->texel));
		return;
	}
	VkImageCreateInfo ii = {VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO};
	ii.flags = cube ? VK_IMAGE_CREATE_CUBE_COMPATIBLE_BIT : 0;
	ii.imageType = vol ? VK_IMAGE_TYPE_3D : VK_IMAGE_TYPE_2D;
	ii.format = f;
	ii.extent = (VkExtent3D){t->w, t->h, t->d};
	ii.mipLevels = t->levels;
	ii.arrayLayers = i->layers;
	ii.samples = VK_SAMPLE_COUNT_1_BIT;
	ii.usage = VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT | (depth ? 0 : VK_IMAGE_USAGE_STORAGE_BIT);
	VT_CK(vkCreateImage(v->dev, &ii, NULL, &i->img));
	VkMemoryRequirements r;
	vkGetImageMemoryRequirements(v->dev, i->img, &r);
	VkMemoryAllocateInfo ai = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO};
	ai.allocationSize = r.size;
	ai.memoryTypeIndex = vt_mem(v->phys, r.memoryTypeBits, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT);
	VkDeviceMemory im;
	VT_CK(vkAllocateMemory(v->dev, &ai, NULL, &im));
	VT_CK(vkBindImageMemory(v->dev, i->img, im, 0));
	vt_copy(v, i, i->buf, 1);
	VkImageViewCreateInfo vi = {VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO};
	vi.image = i->img;
	vi.viewType = cube ? VK_IMAGE_VIEW_TYPE_CUBE : array ? VK_IMAGE_VIEW_TYPE_2D_ARRAY : vol ? VK_IMAGE_VIEW_TYPE_3D : VK_IMAGE_VIEW_TYPE_2D;
	vi.format = f;
	vi.subresourceRange = (VkImageSubresourceRange){depth ? VK_IMAGE_ASPECT_DEPTH_BIT : VK_IMAGE_ASPECT_COLOR_BIT, 0, t->levels, 0, i->layers};
	VT_CK(vkCreateImageView(v->dev, &vi, NULL, &i->sampled));
	if (cube) vi.viewType = VK_IMAGE_VIEW_TYPE_2D_ARRAY;
	vi.subresourceRange.levelCount = 1;
	for (uint32_t l = 0; l < t->levels && !depth; l++) {
		vi.subresourceRange.baseMipLevel = l;
		VT_CK(vkCreateImageView(v->dev, &vi, NULL, &i->storage[l]));
	}
}

// the image, texel buffer or sampler behind one binding; nothing bound: null descriptors, the default sampler
static void vt_contents(struct vt *v, const struct vt_binding *b, VkDescriptorImageInfo *ii, VkBufferView *bv)
{
	struct vt_image *i = b->kind != VT_SAMPLER && v->slot[b->index] >= 0 ? &v->im[v->slot[b->index]] : NULL;
	*ii = (VkDescriptorImageInfo){VK_NULL_HANDLE, VK_NULL_HANDLE, VK_IMAGE_LAYOUT_GENERAL};
	*bv = i ? i->texel : VK_NULL_HANDLE;
	if (b->kind == VT_SAMPLER) {
		VkSampler *g = b->constant ? v->csmp[b->stage][b->index] : v->smp[b->def ? ANA_MAX_SAMPLERS : b->index];
		ii->sampler = g[b->variant] ? g[b->variant] : v->smp[ANA_MAX_SAMPLERS][b->variant];
	} else if (i)
		ii->imageView = b->kind == VT_SAMPLED ? i->sampled : b->level < VT_LEVELS ? i->storage[b->level] : VK_NULL_HANDLE;
}

static VkDescriptorType vt_type(uint32_t kind)
{
	return kind == VT_SAMPLED ? VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE : kind == VT_STORAGE ? VK_DESCRIPTOR_TYPE_STORAGE_IMAGE : kind == VT_SAMPLER ? VK_DESCRIPTOR_TYPE_SAMPLER
	       : kind == VT_UTEXEL ? VK_DESCRIPTOR_TYPE_UNIFORM_TEXEL_BUFFER : VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER;
}

static void vt_write(struct vt *v, VkDescriptorSet set, uint32_t binding, uint32_t elem, uint32_t kind, VkDescriptorImageInfo ii, VkBufferView bv)
{
	VkWriteDescriptorSet w = {VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, NULL, set, binding, elem, 1, vt_type(kind), &ii, NULL, &bv};
	vkUpdateDescriptorSets(v->dev, 1, &w, 0, NULL);
}

// everything of the manifest, then set 0's layout (v->layout) and, for the bindless arrays, the set. A stage's bind
// file must have been read before (vt_bindfile). One texture of the arrays: index im + 1, storage from 16 * im + 1 on
static void vt_init(struct vt *v, struct manifest *m)
{
	const uint32_t clamp[3] = {0, 0, 0}, repeat[3] = {2, 2, 2};
	for (int i = 0; i <= ANA_MAX_TEXTURES; i++) v->slot[i] = -1;
	for (int i = 0; i < m->ntex; i++) vt_texture(v, &m->tex[i]);
	for (int k = 0; k < ANA_SAMPLER_VARIANTS; k++) {
		v->smp[ANA_MAX_SAMPLERS][k] = vt_sampler(v, 0, 0, 0, clamp, VK_COMPARE_OP_NEVER, k);
		for (int i = 0; i < m->nsmp; i++) v->smp[m->smp[i].slot][k] = vt_sampler(v, m->smp[i].linear, m->smp[i].linear, 2 * m->smp[i].linear, m->smp[i].repeat ? repeat : clamp, VK_COMPARE_OP_NEVER, k);
	}
	VkDescriptorSetLayoutBinding lb[64];
	VkDescriptorBindingFlags bf[5];
	VkDescriptorSetLayoutCreateInfo li = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO};
	li.pBindings = lb;
	if (v->fixed) {
		for (int i = 0; i < v->nb; i++) lb[i] = (VkDescriptorSetLayoutBinding){v->b[i].binding, vt_type(v->b[i].kind), 1, VK_SHADER_STAGE_ALL, NULL};
		li.bindingCount = v->nb;
		li.flags = VK_DESCRIPTOR_SET_LAYOUT_CREATE_PUSH_DESCRIPTOR_BIT_KHR;
		VT_CK(vkCreateDescriptorSetLayout(v->dev, &li, NULL, &v->layout));
		return;
	}
	static const uint32_t count[5] = {32, 16 * 16 + 1, 32 * ANA_SAMPLER_VARIANTS, 32, 32};
	VkDescriptorPoolSize ps[5];
	for (uint32_t i = 0; i < 5; i++) {
		lb[i] = (VkDescriptorSetLayoutBinding){i, vt_type(i), count[i], VK_SHADER_STAGE_ALL, NULL};
		bf[i] = VK_DESCRIPTOR_BINDING_PARTIALLY_BOUND_BIT;
		ps[i] = (VkDescriptorPoolSize){vt_type(i), count[i]};
	}
	VkDescriptorSetLayoutBindingFlagsCreateInfo fi = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_BINDING_FLAGS_CREATE_INFO, NULL, 5, bf};
	li.pNext = &fi;
	li.bindingCount = 5;
	VT_CK(vkCreateDescriptorSetLayout(v->dev, &li, NULL, &v->layout));
	VkDescriptorPoolCreateInfo pi = {VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO, NULL, 0, 1, 5, ps};
	VkDescriptorPool pool;
	VT_CK(vkCreateDescriptorPool(v->dev, &pi, NULL, &pool));
	VkDescriptorSetAllocateInfo ai = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO, NULL, pool, 1, &v->layout};
	VT_CK(vkAllocateDescriptorSets(v->dev, &ai, &v->set));
	VkDescriptorImageInfo none = {VK_NULL_HANDLE, VK_NULL_HANDLE, VK_IMAGE_LAYOUT_GENERAL};
	for (uint32_t k = 0; k < 5; k++)
		if (k != VT_SAMPLER) vt_write(v, v->set, k, 0, k, none, VK_NULL_HANDLE);
	for (int i = 0; i < v->n; i++) {
		VkDescriptorImageInfo ii = {VK_NULL_HANDLE, v->im[i].sampled, VK_IMAGE_LAYOUT_GENERAL};
		if (v->im[i].texel) { vt_write(v, v->set, VT_UTEXEL, i + 1, VT_UTEXEL, ii, v->im[i].texel); vt_write(v, v->set, VT_STEXEL, i + 1, VT_STEXEL, ii, v->im[i].texel); continue; }
		vt_write(v, v->set, VT_SAMPLED, i + 1, VT_SAMPLED, ii, VK_NULL_HANDLE);
		for (int l = 0; l < VT_LEVELS && v->im[i].storage[l]; l++) {
			ii.imageView = v->im[i].storage[l];
			vt_write(v, v->set, VT_STORAGE, 16 * i + 1 + l, VT_STORAGE, ii, VK_NULL_HANDLE);
		}
	}
	// samplers: group 0 the default one, then the arguments', then the constexpr ones of both stages
	for (int k = 0; k < ANA_SAMPLER_VARIANTS; k++) {
		VkDescriptorImageInfo si = {v->smp[ANA_MAX_SAMPLERS][k], VK_NULL_HANDLE, 0};
		vt_write(v, v->set, VT_SAMPLER, k, VT_SAMPLER, si, VK_NULL_HANDLE);
		for (int s = 0; s < ANA_MAX_SAMPLERS; s++)
			if ((si.sampler = v->smp[s][k])) vt_write(v, v->set, VT_SAMPLER, (1 + s) * ANA_SAMPLER_VARIANTS + k, VT_SAMPLER, si, VK_NULL_HANDLE);
		for (int g = 0; g < 2; g++)
			for (int s = 0; s < v->ncsmp[g] && s < 7; s++) {
				si.sampler = v->csmp[g][s][k];
				vt_write(v, v->set, VT_SAMPLER, (17 + 7 * g + s) * ANA_SAMPLER_VARIANTS + k, VT_SAMPLER, si, VK_NULL_HANDLE);
			}
	}
}

// the handles in an argument block; fixed bindings only ask them whether something is bound
static void vt_args(struct vt *v, struct ana_args *a)
{
	for (int s = 0; s < ANA_MAX_TEXTURES; s++) {
		if (v->slot[s] < 0) continue;
		struct vt_image *i = &v->im[v->slot[s]];
		a->texture[s] = v->slot[s] + 1;
		a->texture_storage[s] = i->texel ? v->slot[s] + 1 : i->storage[0] ? (uint32_t)(16 * v->slot[s] + 1) | (i->t->levels - 1) << ANA_STORAGE_LEVELS_SHIFT : 0;
	}
	for (int s = 0; s < ANA_MAX_SAMPLERS; s++) a->sampler[s] = v->smp[s][0] ? (1 + s) * ANA_SAMPLER_VARIANTS : 0;
}
static uint32_t vt_constslot(int stage, int k) { return (17 + 7 * stage + k) * ANA_SAMPLER_VARIANTS; } // ANA_SPEC_CONST_SAMPLER + k

static void vt_bind(struct vt *v, VkCommandBuffer c, VkPipelineBindPoint p, VkPipelineLayout l)
{
	if (!v->fixed) {
		vkCmdBindDescriptorSets(c, p, l, 0, 1, &v->set, 0, NULL);
		return;
	}
	VkDescriptorImageInfo ii[64];
	VkBufferView bv[64];
	VkWriteDescriptorSet w[64];
	for (int i = 0; i < v->nb; i++) {
		vt_contents(v, &v->b[i], &ii[i], &bv[i]);
		w[i] = (VkWriteDescriptorSet){VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, NULL, VK_NULL_HANDLE, v->b[i].binding, 0, 1, vt_type(v->b[i].kind), &ii[i], NULL, &bv[i]};
	}
	PFN_vkCmdPushDescriptorSetKHR push = (PFN_vkCmdPushDescriptorSetKHR)vkGetDeviceProcAddr(v->dev, "vkCmdPushDescriptorSetKHR");
	if (!push) { fprintf(stderr, "vktex: no push descriptors\n"); exit(3); }
	push(c, p, l, 0, v->nb, w);
}

// the contents of every texture with an EXPECT: compared, or written to DUMP.tSLOT; the number of wrong elements
static long vt_check(struct vt *v, struct manifest *m, const char *dump)
{
	long bad = 0;
	for (int i = 0; i < v->n; i++) {
		struct vt_image *t = &v->im[i];
		if (!t->t->expect[0]) continue;
		size_t n = vt_size(t);
		if (!t->texel) vt_copy(v, t, t->buf, 0);
		void *map = t->map;
		if (dump) {
			char path[1100];
			snprintf(path, sizeof path, "%s.t%d", dump, t->t->slot);
			FILE *f = fopen(path, "wb");
			if (f) { fwrite(map, 1, n, f); fclose(f); }
		}
		struct mf_buffer cmp = {t->t->slot, MF_OUT};
		strcpy(cmp.kind, !strcmp(t->t->format, "rgba8") ? "bytes" : !strcmp(t->t->format, "rgba16f") ? "f16" : !strcmp(t->t->format, "r32ui") ? "i32" : "f32");
		cmp.size = n;
		cmp.want = mf_read(m->dir, t->t->expect, &cmp.want_size);
		if (!cmp.want) { fprintf(stderr, "vktex: cannot read %s\n", t->t->expect); bad++; continue; }
		bad += mf_compare(&cmp, (uint8_t *)map, "texture");
	}
	return bad;
}
