// SPDX-License-Identifier: MIT
// formats.h: Metal pixel and vertex formats on Vulkan (spec 04 §4.4.3, 03 §14.1)
#pragma once
#import <Metal/Metal.h>
#include <vulkan/vulkan.h>
#include <cstdint>

struct AnaFormat {
	MTLPixelFormat mtl = MTLPixelFormatInvalid;
	VkFormat vk = VK_FORMAT_UNDEFINED;
	uint8_t bytes = 0;      // per texel (per block for compressed formats)
	uint8_t blockW = 1, blockH = 1;
	char kind = 'f';        // what a shader reads: 'f' float/unorm/snorm, 'i' sint, 'u' uint
	bool depth = false, stencil = false, srgb = false, alpha = true;
	MTLPixelFormat sibling = MTLPixelFormatInvalid; // the sRGB / linear twin a view may use (R4.4.4)
	bool astc = false;      // `vk` is RGBA8: the CPU decodes the blocks on their way into the texture (astc.h)
};

// nullptr for formats the layer does not map (yet); unknown values are logged by the caller (R4.4.21)
const AnaFormat *anaFormat(MTLPixelFormat f);
void anaStencil8In(VkFormat f); // the format Stencil8 is kept in on this card; S8_UINT unless told otherwise
bool anaHasUnusedDepth(const AnaFormat *f); // stencil only, in a format that has depth too: layout changes must name both
VkFormat anaVertexFormat(MTLVertexFormat f);
VkFormat anaScaledFormat(VkFormat f); // an 8- or 16-bit integer format whose numbers a shader reads as floats; VK_FORMAT_UNDEFINED for others
