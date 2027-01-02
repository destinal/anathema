// SPDX-License-Identifier: MIT
// texture.mm: MTLTexture on a VkImage (spec 04 §4.4, §4.11). Every image lives in VK_IMAGE_LAYOUT_GENERAL from its
// creation on, so encoders never track layouts (barriers at encoder boundaries order the accesses). Views share
// the image. IOSurface textures (CAMetalLayer drawables, T2-G1) are a device image plus the surface: the CPU
// contents go up before the first use after they changed (seed), and the image comes back into the surface when a
// command buffer that wrote it completes, before its completed handlers (R4.11.3; no host-pointer import on Venus).
#import "texture.h"
#include "astc.h"
#import "encoders.h"
#include "twin.h"
#include "twinkeep.h"
#include "surfacetally.h"
#include "calltimes.h"
#include <algorithm>

// linear textures over a buffer come and go with their buffers, one or two per command buffer while WindowServer
// scrolls a window; a new image cost a vkCreateImage, an allocation and a clear that waits for the queue (all the GPU
// work before it). Their images are kept by shape and handed out again. A kept image is in GENERAL already and is
// filled from the buffer before every use (uploadSurfaceIn), so nothing of its old contents shows.
struct RecImage {
	VkImage image;
	VkDeviceMemory mem;
	uint64_t bytes, at; // at: when it came (anaNow)
};
using RecKey = std::tuple<int, uint32_t, uint32_t, uint32_t, uint32_t>; // vk format, usage, create flags, width, height
static std::mutex gRecImagesLock;
static std::multimap<RecKey, RecImage> gRecImages;
static uint64_t gRecImageBytes;
static constexpr uint64_t kRecImageMax = 128ull << 20;
static std::atomic<uint32_t> gRecImageMade{0}, gRecImageReused{0};

static uint64_t anaNow() { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW); }

static bool dropImages(uint64_t before); // the kept images that came before then; false: none are left

static int anaStepClear()
{
	static const int id = anaStepId("texture: clear and wait (immediate)");
	return id;
}

static RecKey recKey(const AnaImage *im)
{
	return {(int)im->vkFormat, im->usage, im->createFlags, im->extent.width, im->extent.height};
}

AnaImage::~AnaImage()
{
	ANA_STEP("texture: image destroyed or kept");
	AnaVk *vk = AnaVk::get();
	if (recycle && image && mem && !surface) {
		std::lock_guard<std::mutex> g(gRecImagesLock);
		if (gRecImageBytes + bytes <= kRecImageMax) {
			gRecImages.insert({recKey(this), {image, mem, bytes, anaNow()}});
			gRecImageBytes += bytes;
			image = VK_NULL_HANDLE;
			mem = VK_NULL_HANDLE;
			anaSweepLater();
		}
	}
	if (image) vk->vkDestroyImage(vk->dev, image, nullptr);
	if (mem) vk->vkFreeMemory(vk->dev, mem, nullptr);
	if (readback.buf) vk->free(readback);
	if (twin.buf) vk->free(twin);
	if (pages.buf) vk->free(pages);
	if (surface) CFRelease(surface);
}

static VkImageViewType viewTypeOf(MTLTextureType t)
{
	switch (t) {
	case MTLTextureType1D: return VK_IMAGE_VIEW_TYPE_1D;
	case MTLTextureType1DArray: return VK_IMAGE_VIEW_TYPE_1D_ARRAY;
	case MTLTextureType2DArray:
	case MTLTextureType2DMultisampleArray: return VK_IMAGE_VIEW_TYPE_2D_ARRAY;
	case MTLTextureTypeCube: return VK_IMAGE_VIEW_TYPE_CUBE;
	case MTLTextureTypeCubeArray: return VK_IMAGE_VIEW_TYPE_CUBE_ARRAY;
	case MTLTextureType3D: return VK_IMAGE_VIEW_TYPE_3D;
	default: return VK_IMAGE_VIEW_TYPE_2D;
	}
}

static VkImageAspectFlags aspectsOf(const AnaFormat *f)
{
	VkImageAspectFlags a = 0;
	if (f->depth) a |= VK_IMAGE_ASPECT_DEPTH_BIT;
	if (f->stencil) a |= VK_IMAGE_ASPECT_STENCIL_BIT;
	return a ? a : VK_IMAGE_ASPECT_COLOR_BIT;
}

static VkComponentSwizzle swz(MTLTextureSwizzle s)
{
	switch (s) {
	case MTLTextureSwizzleZero: return VK_COMPONENT_SWIZZLE_ZERO;
	case MTLTextureSwizzleOne: return VK_COMPONENT_SWIZZLE_ONE;
	case MTLTextureSwizzleRed: return VK_COMPONENT_SWIZZLE_R;
	case MTLTextureSwizzleGreen: return VK_COMPONENT_SWIZZLE_G;
	case MTLTextureSwizzleBlue: return VK_COMPONENT_SWIZZLE_B;
	default: return VK_COMPONENT_SWIZZLE_A;
	}
}

static std::mutex gSurfaceImagesLock;
static std::map<std::tuple<uint32_t, uint32_t, int, uint32_t, NSUInteger, NSUInteger, NSUInteger>, std::weak_ptr<AnaImage>> gSurfaceImages;

// Images of surfaces nobody has a texture of any more, for a second: CoreAnimation wraps the surface of a flattened layer
// anew in every frame, and each time the image was made, filled from the pages and thrown away (six windows, one of them
// dragged: half the time WindowServer took to record a frame). Under gSurfaceImagesLock
struct KeptSurface { std::shared_ptr<AnaImage> im; uint64_t at; };
static std::vector<KeptSurface> gKeptSurfaces; // oldest use first
static constexpr uint64_t kKeptSurfaceMax = 256ull << 20, kKeptNs = 1000000000ull;

// what must go for it is returned: images are destroyed outside the lock
static std::vector<KeptSurface> keepSurfaceImage(const std::shared_ptr<AnaImage> &im)
{
	std::vector<KeptSurface> gone;
	auto it = std::find_if(gKeptSurfaces.begin(), gKeptSurfaces.end(), [&](const KeptSurface &k) { return k.im == im; });
	if (it != gKeptSurfaces.end()) gKeptSurfaces.erase(it);
	gKeptSurfaces.push_back({im, anaNow()});
	uint64_t sum = 0;
	for (auto &k : gKeptSurfaces) sum += k.im->bytes;
	while (sum > kKeptSurfaceMax && gKeptSurfaces.size() > 1) {
		sum -= gKeptSurfaces.front().im->bytes;
		gone.push_back(gKeptSurfaces.front());
		gKeptSurfaces.erase(gKeptSurfaces.begin());
	}
	anaSweepLater();
	return gone;
}

static bool dropImages(uint64_t before)
{
	std::vector<KeptSurface> gone;
	std::vector<RecImage> images;
	bool left;
	{
		std::lock_guard<std::mutex> g(gSurfaceImagesLock);
		auto it = std::find_if(gKeptSurfaces.begin(), gKeptSurfaces.end(), [&](const KeptSurface &k) { return k.at >= before; });
		gone.assign(gKeptSurfaces.begin(), it);
		gKeptSurfaces.erase(gKeptSurfaces.begin(), it);
		left = !gKeptSurfaces.empty();
	}
	{
		std::lock_guard<std::mutex> g(gRecImagesLock);
		for (auto it = gRecImages.begin(); it != gRecImages.end();)
			if (it->second.at < before) {
				images.push_back(it->second);
				gRecImageBytes -= it->second.bytes;
				it = gRecImages.erase(it);
			} else
				++it;
		left |= !gRecImages.empty();
	}
	AnaVk *vk = AnaVk::get();
	left |= vk->dropRecycled(before);
	for (auto &i : images) {
		vk->vkDestroyImage(vk->dev, i.image, nullptr);
		vk->vkFreeMemory(vk->dev, i.mem, nullptr);
	}
	return left;
}

void anaSweepLater() // an idle process gives its memory back
{
	static std::atomic<bool> pending{false};
	if (pending.exchange(true)) return;
	dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)kKeptNs), dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
		pending = false;
		if (dropImages(anaNow() - kKeptNs)) anaSweepLater();
	});
}

// ---- surfaces the display shows from video memory (twin.h) ----
// Their images are kept: the pages no longer have the picture, so a texture made later must find the image. The
// one that gives way (twinkeep.h) does so after its picture went back into the pages.
static std::mutex gTwinLock; // taken inside an image's surfaceLock, never the other way round
static AnaTwinKeep<std::shared_ptr<AnaImage>> gTwinned;

// WB-cached readback memory needs no movntdqa/mfence per row: plain memcpy runs at full DDR bandwidth.
static void copyReadback(uint8_t *base, size_t pitch, const AnaAlloc &rb, size_t row, uint32_t h)
{
	const uint8_t *src = (const uint8_t *)rb.map;
	if (!base || !src) return;
	if (rb.cached) {
		if (pitch == row)
			memcpy(base, src, row * h);
		else
			for (uint32_t y = 0; y < h; y++)
				memcpy(base + y * pitch, src + y * row, row);
	} else {
		for (uint32_t y = 0; y < h; y++)
			AnaVk::readMapped(base + y * pitch, src + y * row, row);
	}
}

// the pages hold the picture again. With the image's surfaceLock held.
static void untwin(AnaImage *im, const char *why)
{
	AnaVk *vk = AnaVk::get();
	uint32_t w = im->extent.width, h = im->extent.height;
	size_t row = (size_t)w * im->fmt->bytes;
	if (!im->twinSet) return;
	if (im->readback.buf || vk->allocReadback(row * h, im->readback, nullptr, vk->wantsStaging)) {
		vk->immediate([&](VkCommandBuffer cb) {
			VkMemoryBarrier mb{VK_STRUCTURE_TYPE_MEMORY_BARRIER, nullptr, VK_ACCESS_MEMORY_WRITE_BIT, VK_ACCESS_TRANSFER_READ_BIT};
			vk->vkCmdPipelineBarrier(cb, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT, 0, 1, &mb, 0, nullptr, 0, nullptr);
			VkBufferImageCopy c{};
			c.imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1};
			c.imageExtent = {w, h, 1};
			vk->vkCmdCopyImageToBuffer(cb, im->image, VK_IMAGE_LAYOUT_GENERAL, im->readback.buf, 1, &c);
		});
		IOSurfaceLock(im->surface, 0, nullptr);
		uint8_t *base = (uint8_t *)IOSurfaceGetBaseAddressOfPlane(im->surface, im->plane);
		size_t pitch = IOSurfaceGetBytesPerRowOfPlane(im->surface, im->plane);
		copyReadback(base, pitch, im->readback, row, h);
		IOSurfaceUnlock(im->surface, 0, nullptr);
		im->lastSeed = IOSurfaceGetSeed(im->surface);
	}
	anaTwinClear(IOSurfaceGetID(im->surface));
	im->twinSet = false;
	anaLog("surface %u: no longer shown from video memory (%s)", IOSurfaceGetID(im->surface), why);
}

// the format shaders write `f` through: itself, or one of the same size the device can store to, with what the shader
// must do then (abi.h): red and blue change places, linear colours are encoded; UNDEFINED when there is none
static VkFormat anaStorageFormat(AnaVk *vk, VkFormat f, uint32_t *flags = nullptr)
{
	auto can = [&](VkFormat x) {
		VkFormatProperties p{};
		vk->vkGetPhysicalDeviceFormatProperties(vk->phys, x, &p);
		return (p.optimalTilingFeatures & VK_FORMAT_FEATURE_STORAGE_IMAGE_BIT) != 0;
	};
	uint32_t fl = 0;
	if (!can(f)) {
		const VkFormat l = f == VK_FORMAT_R8_SRGB ? VK_FORMAT_R8_UNORM : f == VK_FORMAT_R8G8_SRGB ? VK_FORMAT_R8G8_UNORM
		                 : f == VK_FORMAT_R8G8B8A8_SRGB ? VK_FORMAT_R8G8B8A8_UNORM : f == VK_FORMAT_B8G8R8A8_SRGB ? VK_FORMAT_B8G8R8A8_UNORM : f;
		if (l != f) fl |= ANA_STORAGE_SRGB;
		f = l;
	}
	if (!can(f)) {
		f = f == VK_FORMAT_A2R10G10B10_UNORM_PACK32 ? VK_FORMAT_A2B10G10R10_UNORM_PACK32 : f == VK_FORMAT_B8G8R8A8_UNORM ? VK_FORMAT_R8G8B8A8_UNORM : VK_FORMAT_UNDEFINED;
		fl |= ANA_STORAGE_SWAP;
		if (f == VK_FORMAT_UNDEFINED || !can(f)) return VK_FORMAT_UNDEFINED;
	}
	if (flags) *flags = fl;
	return f;
}

// Vulkan clears no block-compressed image (an NVIDIA card stops with "WIDTH CT Violation" on it): the zeroes are copied in, from
// one buffer that is kept, in strips of block rows
static void zeroBlocks(AnaVk *vk, VkCommandBuffer cb, const AnaImage *im)
{
	static const uint64_t kBytes = 1 << 20;
	static AnaAlloc zero;
	static std::once_flag once;
	std::call_once(once, [vk] {
		if (vk->alloc(kBytes, true, zero)) memset(zero.map, 0, kBytes);
	});
	if (!zero.map) return;
	const uint32_t bw = im->fmt->blockW, bh = im->fmt->blockH;
	std::vector<VkBufferImageCopy> regions;
	for (uint32_t l = 0; l < im->levels; l++) {
		const uint32_t w = std::max(1u, im->extent.width >> l), h = std::max(1u, im->extent.height >> l), d = std::max(1u, im->extent.depth >> l);
		const uint32_t strip = (uint32_t)(kBytes / ((w + bw - 1) / bw * im->fmt->bytes)) * bh; // texel rows
		for (uint32_t a = 0; a < im->layers; a++)
			for (uint32_t z = 0; z < d; z++)
				for (uint32_t y = 0; y < h; y += strip) {
					VkBufferImageCopy c{};
					c.imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, l, a, 1};
					c.imageOffset = {0, (int32_t)y, (int32_t)z};
					c.imageExtent = {w, std::min(strip, h - y), 1};
					regions.push_back(c);
				}
	}
	vk->vkCmdCopyBufferToImage(cb, zero.buf, im->image, VK_IMAGE_LAYOUT_GENERAL, (uint32_t)regions.size(), regions.data());
}

// sizes of blocks may reach past the edge of a level that is no multiple of the block; Vulkan wants the texels that exist
bool anaClampCopy(AnaTexture *t, NSUInteger slice, NSUInteger level, MTLOrigin o, MTLSize *s)
{
	if (level >= t.mipmapLevelCount) return false;
	const bool is3D = t.textureType == MTLTextureType3D, cube = t.textureType == MTLTextureTypeCube || t.textureType == MTLTextureTypeCubeArray;
	const NSUInteger w = MAX(1, t.width >> level), h = MAX(1, t.height >> level);
	const NSUInteger d = is3D ? MAX(1, t.depth >> level) : t.arrayLength * (cube ? 6 : 1), z = is3D ? o.z : slice;
	if (o.x >= w || o.y >= h || z >= d) return false;
	*s = MTLSizeMake(MIN(s->width, w - o.x), MIN(s->height, h - o.y), MIN(s->depth, d - z));
	return true;
}

bool anaWholeBlocks(AnaTexture *t, NSUInteger level, MTLOrigin o, MTLSize s)
{
	const NSUInteger w = MAX(1, t.width >> level), h = MAX(1, t.height >> level);
	return (s.width % t.format->blockW == 0 || o.x + s.width == w) && (s.height % t.format->blockH == 0 || o.y + s.height == h);
}

void anaAstcDecode(const AnaFormat *f, const uint8_t *src, size_t srcRow, size_t w, size_t h, uint8_t *dst)
{
	const int bw = f->blockW, bh = f->blockH;
	const bool srgb = f->srgb;
	const size_t rows = (h + bh - 1) / bh, part = std::max<size_t>(1, 32768 / (w * bh)); // block rows of about 32K texels
	auto some = ^(size_t i) {
		const size_t a = i * part, b = std::min(rows, a + part);
		anaAstcImage(src + a * srcRow, srcRow, w, std::min(h, b * bh) - a * bh, bw, bh, srgb, dst + a * bh * w * 4, w * 4);
	};
	const size_t n = (rows + part - 1) / part;
	if (n > 1) dispatch_apply(n, DISPATCH_APPLY_AUTO, some);
	else some(0);
}

// a texture made with usage Unknown (CAMetalLayer's drawables with framebufferOnly off, CVMetalTextureCache without
// attributes) says it can do everything, whatever its format: 23 on macOS 27.3. Core Image refuses a destination without ShaderWrite
static MTLTextureUsage anaUsage(MTLTextureUsage asked)
{
	return asked != MTLTextureUsageUnknown ? asked : MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite | MTLTextureUsageRenderTarget |
	                                                     MTLTextureUsagePixelFormatView;
}

// The surface's pages as a buffer to copy from and to, with the copy that covers the plane; false: through the processor's
// copies as everywhere else. With the image's surfaceLock held.
static bool surfacePages(AnaImage *im, VkBufferImageCopy *c)
{
	AnaVk *vk = AnaVk::get();
	if (!vk->hostImport)
		return false;
	const size_t pitch = IOSurfaceGetBytesPerRowOfPlane(im->surface, im->plane), px = im->fmt->bytes;
	if (!im->pagesTried) {
		im->pagesTried = true;
		const uintptr_t base = (uintptr_t)IOSurfaceGetBaseAddressOfPlane(im->surface, im->plane), whole = vk->hostImport - 1;
		const uintptr_t start = base & ~whole, end = (base + pitch * im->extent.height + whole) & ~whole; // a surface has whole pages
		im->pagesOff = base - start;
		if (base && pitch >= im->extent.width * px && !(pitch % px) && !(im->pagesOff % std::max<size_t>(4, px)))
			vk->importHost((void *)start, end - start, im->pages);
	}
	if (!im->pages.buf)
		return false;
	*c = {};
	c->bufferOffset = im->pagesOff;
	c->bufferRowLength = (uint32_t)(pitch / px);
	c->imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1};
	c->imageExtent = {im->extent.width, im->extent.height, 1};
	return true;
}

// Once per image: what surface it is whose every new picture goes into its pages, for the display does not show it or has no twin
// for it. Its name (kIOSurfaceName; anaSurfaceNameForLog) and who else holds it tell what the copies are for.
static void tellCopied(AnaImage *im, uint32_t twinState)
{
	std::lock_guard<std::mutex> g(im->surfaceLock);
	if (im->pagesTold) return;
	im->pagesTold = true;
	if (!anaSurfaceTally().mayTell(anaNow())) return;
	const uint32_t f = IOSurfaceGetPixelFormat(im->surface);
	char cc[5] = {(char)(f >> 24), (char)(f >> 16), (char)(f >> 8), (char)f, 0};
	for (char &c : cc) if (c && (c < 32 || c > 126)) c = '.';
	id name = CFBridgingRelease(IOSurfaceCopyValue(im->surface, kIOSurfaceName));
	anaLog("surface %u: %ux%u '%s' (%s), used %d times: its pictures go into its pages (twin %u)", IOSurfaceGetID(im->surface), im->extent.width, im->extent.height, cc,
	       anaSurfaceNameForLog([name isKindOfClass:[NSString class]] ? [name UTF8String] : nullptr), (int)IOSurfaceGetUseCount(im->surface), twinState);
}

@implementation AnaTexture {
	std::shared_ptr<AnaImage> _img;
	MTLTextureType _type;
	MTLPixelFormat _pf;
	const AnaFormat *_fmt;
	NSUInteger _width, _height, _depth, _levels, _arrayLength, _samples;
	NSUInteger _baseLevel, _baseLayer, _layers; // the view's part of the image (layers: cube faces counted)
	MTLTextureUsage _usage;
	MTLResourceOptions _options;
	MTLTextureSwizzleChannels _swizzle;
	AnaTexture *_parent;
	VkImageView _sampledView, _storageView;
	uint32_t _sampledSlot, _storageSlot;
	std::vector<VkImageView> _levelViews; // storage views of the levels after the first
	uint32_t _loopSlot; // 0: not made yet
	std::mutex _viewLock;
	std::map<std::tuple<uint32_t, uint32_t, uint32_t>, VkImageView> _attachViews; // (level, layer, layers) -> attachment view
	BOOL _framebufferOnly;
	AnaBuffer *_linearBuf; // linear texture over a buffer
	NSUInteger _linearOff, _linearBpr;
	BOOL _linearInit; // made by initLinearWithDevice with gRecycle: its image may come from the pool and goes back to it
}

- (instancetype)initLinearWithDevice:(AnaDevice *)d descriptor:(MTLTextureDescriptor *)desc
{
	_linearInit = gRecycle;
	return [self initWithDevice:d descriptor:desc surface:nullptr plane:0];
}

- (instancetype)initWithDevice:(AnaDevice *)d descriptor:(MTLTextureDescriptor *)desc surface:(IOSurfaceRef)surf plane:(NSUInteger)plane
{
	if (!(self = [super initWithDevice:d]))
		return nil;
	AnaVk *vk = d.vk;
	_type = desc.textureType;
	_pf = desc.pixelFormat;
	_fmt = anaFormat(_pf);
	if (!_fmt) {
		anaLog("newTexture: pixel format %lu is not supported (%s)", (unsigned long)_pf, getprogname());
		return nil;
	}
	if (_fmt->astc && surf) {
		anaLog("newTexture: no ASTC over an IOSurface (%lu)", (unsigned long)_pf);
		return nil;
	}
	if (_fmt->blockW > 1 && !_fmt->astc && !vk->features.textureCompressionBC) {
		anaLog("newTexture: no block-compressed formats on this device (%lu)", (unsigned long)_pf);
		return nil;
	}
	_width = desc.width;
	_height = desc.height;
	_depth = desc.depth;
	_levels = desc.mipmapLevelCount;
	_arrayLength = desc.arrayLength;
	_samples = desc.sampleCount;
	_usage = anaUsage(desc.usage);
	_swizzle = desc.swizzle;
	_options = desc.resourceOptions;
	_sampledSlot = _storageSlot = UINT32_MAX;
	// refuse where Metal refuses (R4.4.2)
	if (!_width || !_height || !_depth || !_levels || !_arrayLength || _arrayLength > 2048 || !_samples) {
		anaLog("newTexture: invalid extent/levels/array length");
		return nil;
	}
	NSUInteger maxDim = MAX(_width, MAX(_height, _type == MTLTextureType3D ? _depth : 1));
	NSUInteger maxLevels = 1;
	while (maxDim >> maxLevels) maxLevels++;
	if (_levels > maxLevels) {
		anaLog("newTexture: %lu levels for %lu texels", (unsigned long)_levels, (unsigned long)maxDim);
		return nil;
	}
	if ((_type == MTLTextureTypeCube || _type == MTLTextureTypeCubeArray) && _width != _height) {
		anaLog("newTexture: cube not square");
		return nil;
	}
	auto img = std::make_shared<AnaImage>();
	img->fmt = _fmt;
	img->vkFormat = _fmt->vk;
	img->aspects = aspectsOf(_fmt);
	bool cube = _type == MTLTextureTypeCube || _type == MTLTextureTypeCubeArray;
	uint32_t layers = (uint32_t)(_type == MTLTextureType3D ? 1 : _arrayLength * (cube ? 6 : 1));
	if (_type == MTLTextureType1D || _type == MTLTextureType2D || _type == MTLTextureType2DMultisample || _type == MTLTextureType3D)
		layers = cube ? 6 : 1;
	img->layers = layers;
	img->levels = (uint32_t)_levels;
	img->samples = (uint32_t)_samples;
	img->extent = {(uint32_t)_width, (uint32_t)_height, (uint32_t)(_type == MTLTextureType3D ? _depth : 1)};
	_baseLevel = 0;
	_baseLayer = 0;
	_layers = layers;

	VkFormatProperties fp{};
	{
		ANA_STEP("texture: vkGetPhysicalDeviceFormatProperties");
		vk->vkGetPhysicalDeviceFormatProperties(vk->phys, _fmt->vk, &fp);
	}
	VkFormatFeatureFlags ff = fp.optimalTilingFeatures;
	if (!ff) {
		anaLog("newTexture: %s cannot hold pixel format %lu", vk->props.deviceName, (unsigned long)_pf);
		return nil;
	}
	// usage (R4.4.3): Unknown = everything the format allows; transfers always
	VkImageUsageFlags u = VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT;
	// an IOSurface's image is shared by every texture that wraps the surface (below), whatever usage each asks for:
	// it gets all the format allows. Keyed per usage before, a render target and a shader-read wrap of the same
	// display surface (CompositorMetal vs CoreDisplay) were two images whose write-backs overwrote each other's
	// frames (black and partial frames on the display pipe, results/blackpages-1)
	VkFormat otherStore = VK_FORMAT_UNDEFINED; // shader writes go through a view of this format
	bool wantAll = desc.usage == MTLTextureUsageUnknown || surf;
	if ((wantAll || (_usage & MTLTextureUsageShaderRead)) && (ff & VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT))
		u |= VK_IMAGE_USAGE_SAMPLED_BIT;
	if ((wantAll || (_usage & (MTLTextureUsageShaderWrite | MTLTextureUsageShaderAtomic))) && _samples == 1) {
		const VkFormat sf = _fmt->blockW == 1 && !_fmt->depth && !_fmt->stencil ? anaStorageFormat(vk, _fmt->vk) : VK_FORMAT_UNDEFINED;
		if (sf != VK_FORMAT_UNDEFINED) u |= VK_IMAGE_USAGE_STORAGE_BIT;
		otherStore = sf != VK_FORMAT_UNDEFINED && sf != _fmt->vk ? sf : VK_FORMAT_UNDEFINED;
	}
	if ((wantAll || (_usage & MTLTextureUsageRenderTarget)) && !_fmt->astc) {
		if ((_fmt->depth || _fmt->stencil) && (ff & VK_FORMAT_FEATURE_DEPTH_STENCIL_ATTACHMENT_BIT))
			u |= VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT;
		else if (!_fmt->depth && !_fmt->stencil && (ff & VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BIT))
			u |= VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | (vk->localRead ? VK_IMAGE_USAGE_INPUT_ATTACHMENT_BIT : 0); // framebuffer fetch
	}
	// a pass may sample its own target (R4.8: with textureBarrier); without this usage NVIDIA reads stale tiles
	if (vk->feedbackLoop && (u & VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT) && (u & VK_IMAGE_USAGE_SAMPLED_BIT))
		u |= VK_IMAGE_USAGE_ATTACHMENT_FEEDBACK_LOOP_BIT_EXT;
	if ((desc.usage & MTLTextureUsageShaderWrite) && !(u & VK_IMAGE_USAGE_STORAGE_BIT))
		anaLog("newTexture: pixel format %lu has no shader writes on this device", (unsigned long)_pf);
	img->usage = u;
	// an IOSurface wrapped again (CoreAnimation and WindowServer make a new texture per use) shares the image the
	// earlier texture made: no new VkImage, no clear-and-wait, and the surface's seed is tracked once
	std::tuple<uint32_t, uint32_t, int, uint32_t, NSUInteger, NSUInteger, NSUInteger> skey;
	std::vector<KeptSurface> gone;
	if (surf) {
		skey = {IOSurfaceGetID(surf), (uint32_t)plane, (int)_fmt->vk, (uint32_t)u, _width, _height, _levels};
		std::lock_guard<std::mutex> g(gSurfaceImagesLock);
		auto it = gSurfaceImages.find(skey);
		if (it != gSurfaceImages.end())
			if (auto shared = it->second.lock()) {
				_img = shared;
				gone = keepSurfaceImage(shared);
				return self;
			}
		// kept ones of another kind that nobody uses would only be in the way below
		for (auto k = gKeptSurfaces.begin(); k != gKeptSurfaces.end();)
			if (k->im.use_count() == 1 && IOSurfaceGetID(k->im->surface) == IOSurfaceGetID(surf) && k->im->plane == plane) {
				for (auto e = gSurfaceImages.begin(); e != gSurfaceImages.end();)
					e = e->second.lock() == k->im ? gSurfaceImages.erase(e) : std::next(e);
				gone.push_back(*k);
				k = gKeptSurfaces.erase(k);
			} else
				++k;
		// another live image of the same surface under a different key (format, size, levels): they do not see each
		// other's GPU writes until a write-back and re-upload; worth knowing when a client does that
		for (auto &e : gSurfaceImages)
			if (std::get<0>(e.first) == IOSurfaceGetID(surf) && std::get<1>(e.first) == (uint32_t)plane && !e.second.expired()) {
				anaLog("IOSurface %u: a second image (vk format %d, %lux%lu, %lu levels) besides (vk format %d, %lux%lu)", IOSurfaceGetID(surf),
				       (int)_fmt->vk, (unsigned long)_width, (unsigned long)_height, (unsigned long)_levels, std::get<2>(e.first),
				       (unsigned long)std::get<4>(e.first), (unsigned long)std::get<5>(e.first));
				if (auto other = e.second.lock()) { // the new image is filled from the pages: they must be right, and stay so
					std::lock_guard<std::mutex> o(other->surfaceLock);
					untwin(other.get(), "a second image reads it");
					other->noTwin = true;
				}
				img->noTwin = true;
				break;
			}
	}
	VkImageCreateInfo ii{VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO};
	VkImageFormatListCreateInfo fl{VK_STRUCTURE_TYPE_IMAGE_FORMAT_LIST_CREATE_INFO};
	VkFormat list[3] = {_fmt->vk, VK_FORMAT_UNDEFINED, otherStore};
	if (otherStore != VK_FORMAT_UNDEFINED) // the image's own format has no storage usage, only its views' (extended usage)
		ii.flags |= VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT | VK_IMAGE_CREATE_EXTENDED_USAGE_BIT;
	// a surface's image is shared, and a later texture of it may ask for views in other formats
	if ((_usage & MTLTextureUsagePixelFormatView) || surf)
		ii.flags |= VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT;
	else if (_fmt->sibling != MTLPixelFormatInvalid && anaFormat(_fmt->sibling)) {
		// sRGB <-> linear views are allowed without PixelFormatView (R4.4.4)
		list[1] = anaFormat(_fmt->sibling)->vk;
		fl.viewFormatCount = otherStore != VK_FORMAT_UNDEFINED && otherStore != list[1] ? 3 : 2;
		fl.pViewFormats = list;
		ii.pNext = &fl;
		ii.flags |= VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT;
	}
	if (cube)
		ii.flags |= VK_IMAGE_CREATE_CUBE_COMPATIBLE_BIT;
	if (_type == MTLTextureType3D && (u & VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT))
		ii.flags |= VK_IMAGE_CREATE_2D_ARRAY_COMPATIBLE_BIT; // a slice of a 3D texture as a render target
	ii.imageType = _type == MTLTextureType3D ? VK_IMAGE_TYPE_3D
	             : (_type == MTLTextureType1D || _type == MTLTextureType1DArray) ? VK_IMAGE_TYPE_1D : VK_IMAGE_TYPE_2D;
	ii.format = _fmt->vk;
	ii.extent = img->extent;
	ii.mipLevels = img->levels;
	ii.arrayLayers = layers;
	ii.samples = (VkSampleCountFlagBits)_samples;
	ii.tiling = VK_IMAGE_TILING_OPTIMAL;
	ii.usage = u;
	ii.initialLayout = VK_IMAGE_LAYOUT_UNDEFINED;
	bool reused = false;
	// render targets and the like too: WindowServer makes and drops one in nearly every frame, and the driver's memory
	// calls for it took 0.5 to 1 ms
	if (_type == MTLTextureType2D && !surf && img->levels == 1 && img->layers == 1 && img->samples == 1 && img->extent.depth == 1) {
		img->recycle = true;
		img->createFlags = (uint32_t)ii.flags;
		std::lock_guard<std::mutex> g(gRecImagesLock);
		auto it = gRecImages.find(recKey(img.get()));
		if (it != gRecImages.end()) {
			img->image = it->second.image;
			img->mem = it->second.mem;
			img->bytes = it->second.bytes;
			gRecImageBytes -= it->second.bytes;
			gRecImages.erase(it);
			reused = true;
		}
	}
	if (img->recycle) {
		const uint32_t k = reused ? ++gRecImageReused : ++gRecImageMade;
		if (!reused && (k & (k - 1)) == 0) // 1, 2, 4, ...: a pool that does not fit the client shows here
			anaLog("texture images: %u made, %u used again (%llu KiB kept)", k, gRecImageReused.load(),
			       (unsigned long long)(gRecImageBytes >> 10));
	}
	if (!reused) {
		bool created;
		{
			ANA_STEP("texture: vkCreateImage");
			created = vk->vkCreateImage(vk->dev, &ii, nullptr, &img->image) == VK_SUCCESS;
		}
		if (!created) {
			anaLog("newTexture: vkCreateImage failed (%lux%lux%lu format %lu, %lu samples)", (unsigned long)_width, (unsigned long)_height,
			       (unsigned long)_depth, (unsigned long)_pf, (unsigned long)_samples);
			return nil;
		}
		VkMemoryRequirements req;
		{
			ANA_STEP("texture: vkGetImageMemoryRequirements");
			vk->vkGetImageMemoryRequirements(vk->dev, img->image, &req);
		}
		int type = -1;
		for (uint32_t i = 0; i < vk->memProps.memoryTypeCount; i++)
			if ((req.memoryTypeBits & (1u << i)) && (vk->memProps.memoryTypes[i].propertyFlags & VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT)) {
				type = (int)i;
				break;
			}
		for (uint32_t i = 0; type < 0 && i < vk->memProps.memoryTypeCount; i++)
			if (req.memoryTypeBits & (1u << i))
				type = (int)i;
		VkMemoryAllocateInfo mai{VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO};
		mai.allocationSize = req.size;
		mai.memoryTypeIndex = (uint32_t)type;
		bool got;
		{
			ANA_STEP("texture: vkAllocateMemory");
			got = vk->vkAllocateMemory(vk->dev, &mai, nullptr, &img->mem) == VK_SUCCESS;
			if (!got) { // what is kept for later goes first
				dropImages(UINT64_MAX);
				got = vk->vkAllocateMemory(vk->dev, &mai, nullptr, &img->mem) == VK_SUCCESS;
			}
		}
		if (!got) {
			anaLog("newTexture: out of memory (%llu bytes)", (unsigned long long)req.size);
			return nil;
		}
		// refused too when the card's memory is full: an image has page tables of its own on NVIDIA, and they count. Drawn into
		// anyway, the card read an address nobody had mapped and its channel was ended (Xid 31, seen on the RTX 3050 Ti)
		VkResult bound;
		{
			ANA_STEP("texture: vkBindImageMemory");
			bound = vk->vkBindImageMemory(vk->dev, img->image, img->mem, 0);
		}
		if (bound != VK_SUCCESS) {
			anaLog("newTexture: the image got no address for its memory (%d, %llu bytes)", bound, (unsigned long long)req.size);
			img->recycle = false; // never kept for another texture
			return nil;
		}
		img->bytes = req.size;
	}
	if (surf) {
		img->surface = (IOSurfaceRef)CFRetain(surf);
		img->plane = (uint32_t)plane;
		img->lastSeed = UINT32_MAX; // the surface's contents go up at the first use
	}
	VkImage image = img->image;
	VkImageAspectFlags asp = img->aspects;
	// one layout for the image's whole life; new textures read as zero (deterministic, like new buffers), also when the
	// image had another life before. One over a buffer is in that layout already and is overwritten before any use
	AnaStepTimer clearStep(anaStepClear());
	const auto clear = [&](VkCommandBuffer cb) {
		VkImageMemoryBarrier b{VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER};
		b.dstAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT;
		b.oldLayout = VK_IMAGE_LAYOUT_UNDEFINED;
		b.newLayout = VK_IMAGE_LAYOUT_GENERAL;
		b.srcQueueFamilyIndex = b.dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
		b.image = image;
		b.subresourceRange = {asp | (anaHasUnusedDepth(img->fmt) ? VK_IMAGE_ASPECT_DEPTH_BIT : 0u), 0, VK_REMAINING_MIP_LEVELS, 0, VK_REMAINING_ARRAY_LAYERS};
		vk->vkCmdPipelineBarrier(cb, VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT, 0, 0, nullptr, 0, nullptr, 1, &b);
		VkImageSubresourceRange r{asp, 0, VK_REMAINING_MIP_LEVELS, 0, VK_REMAINING_ARRAY_LAYERS};
		if (img->fmt->blockW > 1 && !img->fmt->astc)
			zeroBlocks(vk, cb, img.get());
		else if (asp & VK_IMAGE_ASPECT_COLOR_BIT) {
			VkClearColorValue z{};
			vk->vkCmdClearColorImage(cb, image, VK_IMAGE_LAYOUT_GENERAL, &z, 1, &r);
		} else {
			VkClearDepthStencilValue z{};
			vk->vkCmdClearDepthStencilImage(cb, image, VK_IMAGE_LAYOUT_GENERAL, &z, 1, &r);
		}
		VkMemoryBarrier mb{VK_STRUCTURE_TYPE_MEMORY_BARRIER, nullptr, VK_ACCESS_TRANSFER_WRITE_BIT, VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT};
		vk->vkCmdPipelineBarrier(cb, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 1, &mb, 0, nullptr, 0, nullptr);
	};
	// nobody has to wait for it: every command buffer that uses the image is submitted after it. (WindowServer makes a
	// texture in nearly every frame, and the wait was for all the GPU still had to do, the frame before included.)
	if (!reused || !_linearInit) vk->later(clear, img);
	_img = img;
	if (surf) {
		std::lock_guard<std::mutex> g(gSurfaceImagesLock);
		for (auto it = gSurfaceImages.begin(); it != gSurfaceImages.end();) // drop the dead ones as we go
			it = it->second.expired() ? gSurfaceImages.erase(it) : std::next(it);
		gSurfaceImages[skey] = img;
		auto more = keepSurfaceImage(img);
		gone.insert(gone.end(), more.begin(), more.end());
	}
	return self;
}

- (instancetype)initViewOf:(AnaTexture *)parent format:(MTLPixelFormat)pf type:(MTLTextureType)type levels:(NSRange)levels
                    slices:(NSRange)slices swizzle:(MTLTextureSwizzleChannels)sw
{
	if (!(self = [super initWithDevice:parent.anaDevice]))
		return nil;
	_fmt = anaFormat(pf);
	if (!_fmt) {
		anaLog("newTextureView: pixel format %lu is not supported", (unsigned long)pf);
		return nil;
	}
	_img = parent->_img;
	_parent = parent;
	_type = type;
	_pf = pf;
	_baseLevel = parent->_baseLevel + levels.location;
	_levels = levels.length;
	bool cube = type == MTLTextureTypeCube || type == MTLTextureTypeCubeArray;
	_baseLayer = parent->_baseLayer + slices.location * (parent->_type == MTLTextureTypeCube || parent->_type == MTLTextureTypeCubeArray ? 1 : 1);
	_layers = slices.length;
	_arrayLength = cube ? std::max<NSUInteger>(1, slices.length / 6) : slices.length;
	_width = std::max<NSUInteger>(1, parent->_width >> levels.location);
	_height = std::max<NSUInteger>(1, parent->_height >> levels.location);
	_depth = std::max<NSUInteger>(1, parent->_depth >> levels.location);
	_samples = parent->_samples;
	_usage = parent->_usage;
	_options = parent->_options;
	_swizzle = sw;
	_sampledSlot = _storageSlot = UINT32_MAX;
	return self;
}

- (void)dealloc
{
	AnaVk *vk = AnaVk::get();
	vk->giveSlot(0, _sampledSlot);
	if (_storageSlot != UINT32_MAX) vk->giveSlot(1, _storageSlot & ANA_STORAGE_INDEX, (uint32_t)_levelViews.size() + 1);
	for (VkImageView v : _levelViews) vk->vkDestroyImageView(vk->dev, v, nullptr);
	vk->giveSlot(0, _loopSlot);
	if (_sampledView) vk->vkDestroyImageView(vk->dev, _sampledView, nullptr);
	if (_storageView) vk->vkDestroyImageView(vk->dev, _storageView, nullptr);
	for (auto &v : _attachViews)
		vk->vkDestroyImageView(vk->dev, v.second, nullptr);
}

- (std::shared_ptr<AnaImage>)img { return _img; }
- (const AnaFormat *)format { return _fmt; }
- (uint32_t)baseLevel { return (uint32_t)_baseLevel; }
- (uint32_t)baseLayer { return (uint32_t)_baseLayer; }

- (VkImageView)makeView:(VkImageViewType)vt format:(VkFormat)f aspects:(VkImageAspectFlags)asp levels:(uint32_t)l0 count:(uint32_t)nl
                 layers:(uint32_t)s0 count:(uint32_t)ns mapping:(VkComponentMapping)cm usage:(VkImageUsageFlags)usage
{
	AnaVk *vk = self.anaDevice.vk;
	VkImageViewUsageCreateInfo uci{VK_STRUCTURE_TYPE_IMAGE_VIEW_USAGE_CREATE_INFO};
	uci.usage = usage & _img->usage;
	VkImageViewCreateInfo vi{VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO, &uci};
	vi.image = _img->image;
	vi.viewType = vt;
	vi.format = f;
	vi.components = cm;
	vi.subresourceRange = {asp, l0, nl, s0, ns};
	VkImageView v = VK_NULL_HANDLE;
	if (vk->vkCreateImageView(vk->dev, &vi, nullptr, &v) != VK_SUCCESS)
		anaLog("vkCreateImageView failed (format %d, type %d)", f, vt);
	return v;
}

// one level and a layer (or `count` of them, for layered passes), for render attachments and resolves
- (VkImageView)attachmentView:(uint32_t)level layer:(uint32_t)layer count:(uint32_t)count
{
	std::lock_guard<std::mutex> g(_viewLock);
	auto key = std::make_tuple(level, layer, count);
	auto it = _attachViews.find(key);
	if (it != _attachViews.end())
		return it->second;
	VkImageAspectFlags asp = _fmt->depth || _fmt->stencil ? _img->aspects : VK_IMAGE_ASPECT_COLOR_BIT;
	VkImageView v = [self makeView:count > 1 ? VK_IMAGE_VIEW_TYPE_2D_ARRAY : VK_IMAGE_VIEW_TYPE_2D format:_fmt->vk aspects:asp levels:(uint32_t)_baseLevel + level count:1
	                        layers:(uint32_t)_baseLayer + layer count:count mapping:{} usage:VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT |
	                                                                     VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT |
	                                                                     VK_IMAGE_USAGE_INPUT_ATTACHMENT_BIT |
	                                                                     VK_IMAGE_USAGE_ATTACHMENT_FEEDBACK_LOOP_BIT_EXT];
	_attachViews[key] = v;
	return v;
}

// the bindless index of the sampled view (swizzle applied; depth reads (d, d, d, 1), R4.4.11)
- (uint32_t)sampledSlot
{
	std::lock_guard<std::mutex> g(_viewLock);
	if (_sampledSlot != UINT32_MAX || !(_img->usage & VK_IMAGE_USAGE_SAMPLED_BIT))
		return _sampledSlot == UINT32_MAX ? 0 : _sampledSlot;
	AnaVk *vk = self.anaDevice.vk;
	VkComponentMapping cm{swz(_swizzle.red), swz(_swizzle.green), swz(_swizzle.blue), swz(_swizzle.alpha)};
	VkImageAspectFlags asp = VK_IMAGE_ASPECT_COLOR_BIT;
	if (_pf == MTLPixelFormatA8Unorm) { // stored as R8: reads give (0, 0, 0, r), under the client's swizzle
		auto through = [&](VkComponentSwizzle s) {
			return s == VK_COMPONENT_SWIZZLE_ZERO || s == VK_COMPONENT_SWIZZLE_ONE ? s : s == VK_COMPONENT_SWIZZLE_A ? VK_COMPONENT_SWIZZLE_R : VK_COMPONENT_SWIZZLE_ZERO;
		};
		cm = {through(cm.r), through(cm.g), through(cm.b), through(cm.a)};
	}
	if (_fmt->depth || _fmt->stencil) {
		asp = _fmt->depth && _pf != MTLPixelFormatX32_Stencil8 ? VK_IMAGE_ASPECT_DEPTH_BIT : VK_IMAGE_ASPECT_STENCIL_BIT;
		auto through = [&](VkComponentSwizzle s) { // the client's swizzle over (d, d, d, 1)
			return s == VK_COMPONENT_SWIZZLE_ZERO || s == VK_COMPONENT_SWIZZLE_ONE ? s : s == VK_COMPONENT_SWIZZLE_A ? VK_COMPONENT_SWIZZLE_ONE : VK_COMPONENT_SWIZZLE_R;
		};
		cm = {through(cm.r), through(cm.g), through(cm.b), through(cm.a)};
	}
	_sampledView = [self makeView:viewTypeOf(_type) format:_fmt->vk aspects:asp levels:(uint32_t)_baseLevel count:(uint32_t)_levels
	                       layers:(uint32_t)_baseLayer count:(uint32_t)_layers mapping:cm usage:VK_IMAGE_USAGE_SAMPLED_BIT];
	if (_sampledView) {
		_sampledSlot = vk->takeSlot(0);
		vk->writeSlot(0, _sampledSlot, _sampledView, VK_NULL_HANDLE);
	}
	return _sampledSlot == UINT32_MAX ? 0 : _sampledSlot;
}

- (uint32_t)loopSlot
{
	uint32_t plain = self.sampledSlot;
	if (!plain || !(_img->usage & VK_IMAGE_USAGE_ATTACHMENT_FEEDBACK_LOOP_BIT_EXT))
		return plain;
	std::lock_guard<std::mutex> g(_viewLock);
	if (!_loopSlot) {
		AnaVk *vk = self.anaDevice.vk;
		uint32_t s = vk->takeSlot(0);
		if (s == UINT32_MAX) return plain;
		vk->writeSlot(0, s, _sampledView, VK_NULL_HANDLE, VK_IMAGE_LAYOUT_ATTACHMENT_FEEDBACK_LOOP_OPTIMAL_EXT);
		_loopSlot = s;
	}
	return _loopSlot;
}

- (uint32_t)storageSlot
{
	std::lock_guard<std::mutex> g(_viewLock);
	if (_storageSlot != UINT32_MAX || !(_img->usage & VK_IMAGE_USAGE_STORAGE_BIT))
		return _storageSlot == UINT32_MAX ? 0 : _storageSlot;
	AnaVk *vk = self.anaDevice.vk;
	VkImageViewType vt = viewTypeOf(_type);
	if (vt == VK_IMAGE_VIEW_TYPE_CUBE || vt == VK_IMAGE_VIEW_TYPE_CUBE_ARRAY)
		vt = VK_IMAGE_VIEW_TYPE_2D_ARRAY; // cube writes go through a 2D-array view (03 §10.7)
	// a view per level, in consecutive slots: shaders write to any level (abi.h)
	uint32_t how = 0;
	const VkFormat f = anaStorageFormat(vk, _fmt->vk, &how);
	const uint32_t n = std::min<uint32_t>(16, (uint32_t)_levels);
	std::vector<VkImageView> views;
	for (uint32_t l = 0; l < n; l++) {
		VkImageView v = [self makeView:vt format:f aspects:VK_IMAGE_ASPECT_COLOR_BIT levels:(uint32_t)_baseLevel + l count:1
		                       layers:(uint32_t)_baseLayer count:(uint32_t)_layers mapping:{} usage:VK_IMAGE_USAGE_STORAGE_BIT];
		if (!v) break;
		views.push_back(v);
	}
	if (!views.empty()) {
		const uint32_t s = vk->takeSlot(1, (uint32_t)views.size());
		if (s == UINT32_MAX) {
			for (VkImageView v : views) vk->vkDestroyImageView(vk->dev, v, nullptr);
			return 0;
		}
		for (uint32_t l = 0; l < views.size(); l++) vk->writeSlot(1, s + l, views[l], VK_NULL_HANDLE);
		_storageView = views[0];
		_levelViews.assign(views.begin() + 1, views.end());
		_storageSlot = s | (uint32_t)(views.size() - 1) << ANA_STORAGE_LEVELS_SHIFT | (_pf == MTLPixelFormatA8Unorm ? ANA_STORAGE_ALPHA : 0) | how;
	}
	return _storageSlot == UINT32_MAX ? 0 : _storageSlot;
}

// ---- MTLResource / MTLTexture properties ----
- (id<MTLDevice>)device { return self.anaDevice; }
- (MTLTextureType)textureType { return _type; }
- (MTLPixelFormat)pixelFormat { return _pf; }
- (NSUInteger)width { return _width; }
- (NSUInteger)height { return _height; }
- (NSUInteger)depth { return _depth; }
- (NSUInteger)mipmapLevelCount { return _levels; }
- (NSUInteger)sampleCount { return _samples; }
- (NSUInteger)arrayLength { return _arrayLength; }
- (MTLTextureUsage)usage { return _usage; }
- (BOOL)isShareable { return NO; }
- (BOOL)isFramebufferOnly { return _framebufferOnly; }
- (void)setAnaFramebufferOnly:(BOOL)f { _framebufferOnly = f; }
- (NSUInteger)firstMipmapInTail { return 0; }
- (NSUInteger)tailSizeInBytes { return 0; }
- (BOOL)isSparse { return NO; }
- (BOOL)allowGPUOptimizedContents { return YES; }
- (MTLTextureCompressionType)compressionType { return MTLTextureCompressionTypeLossless; }
- (MTLResourceID)gpuResourceID { MTLResourceID r; r._impl = ((uint64_t)self.storageSlot << 32) | self.sampledSlot; return r; }
- (id<MTLTexture>)rootResource { return _parent ? (id<MTLTexture>)_parent.rootResource : self; }
- (id<MTLTexture>)parentTexture { return _parent; }
- (NSUInteger)parentRelativeLevel { return _parent ? _baseLevel - _parent->_baseLevel : 0; }
- (NSUInteger)parentRelativeSlice { return _parent ? _baseLayer - _parent->_baseLayer : 0; }
- (id<MTLBuffer>)buffer { return nil; }
- (NSUInteger)bufferOffset { return 0; }
- (NSUInteger)bufferBytesPerRow { return 0; }
// texture buffers have no image (their storage is the MTLBuffer): no surface
- (IOSurfaceRef)iosurface { return _img ? _img->surface : nullptr; }
- (NSUInteger)iosurfacePlane { return _img ? _img->plane : 0; }
- (MTLTextureSwizzleChannels)swizzle { return _swizzle; }
- (MTLCPUCacheMode)cpuCacheMode { return (MTLCPUCacheMode)((_options & MTLResourceCPUCacheModeMask) >> MTLResourceCPUCacheModeShift); }
- (MTLStorageMode)storageMode { return (MTLStorageMode)((_options & MTLResourceStorageModeMask) >> MTLResourceStorageModeShift); }
- (MTLHazardTrackingMode)hazardTrackingMode { return MTLHazardTrackingModeTracked; }
- (MTLResourceOptions)resourceOptions { return _options; }
- (id<MTLHeap>)heap { return anaHeapOf(self); }
- (NSUInteger)heapOffset { return anaHeapOffset(self); }
- (NSUInteger)allocatedSize { return (NSUInteger)_img->bytes; }
- (void)makeAliasable { anaMakeAliasable(self); }
- (BOOL)isAliasable { return anaIsAliasable(self); }
- (MTLPurgeableState)setPurgeableState:(MTLPurgeableState)state { return MTLPurgeableStateNonVolatile; }

// ---- views ----
- (id<MTLTexture>)newTextureViewWithPixelFormat:(MTLPixelFormat)pf
{
	return [[AnaTexture alloc] initViewOf:self format:pf type:_type levels:NSMakeRange(0, _levels) slices:NSMakeRange(0, _layers) swizzle:_swizzle];
}
- (id<MTLTexture>)newTextureViewWithPixelFormat:(MTLPixelFormat)pf textureType:(MTLTextureType)t levels:(NSRange)l slices:(NSRange)s
{
	bool cube = t == MTLTextureTypeCube || t == MTLTextureTypeCubeArray;
	bool parentCube = _type == MTLTextureTypeCube || _type == MTLTextureTypeCubeArray;
	// slices count cube faces when either side is a cube (a cube's slices are its faces)
	(void)cube;
	(void)parentCube;
	return [[AnaTexture alloc] initViewOf:self format:pf type:t levels:l slices:s swizzle:_swizzle];
}
- (id<MTLTexture>)newTextureViewWithPixelFormat:(MTLPixelFormat)pf textureType:(MTLTextureType)t levels:(NSRange)l slices:(NSRange)s
                                        swizzle:(MTLTextureSwizzleChannels)sw
{
	return [[AnaTexture alloc] initViewOf:self format:pf type:t levels:l slices:s swizzle:sw];
}
- (id<MTLTexture>)newTextureViewWithDescriptor:(MTLTextureViewDescriptor *)d
{
	return [[AnaTexture alloc] initViewOf:self format:d.pixelFormat type:d.textureType levels:d.levelRange slices:d.sliceRange swizzle:d.swizzle];
}

// ---- CPU access (R4.4.6): through a staging buffer, synchronously ----
- (BOOL)copyRegion:(MTLRegion)region level:(NSUInteger)level slice:(NSUInteger)slice bytes:(void *)bytes
       bytesPerRow:(NSUInteger)bpr bytesPerImage:(NSUInteger)bpi toImage:(BOOL)up
{
	AnaVk *vk = self.anaDevice.vk;
	const bool astc = _fmt->astc;
	if (astc && !up) { // the image holds the decoded colours only
		anaLog("getBytes of an ASTC texture (%lu): its blocks are not kept", (unsigned long)_pf);
		return NO;
	}
	if (!bpi) bpi = bpr * ((region.size.height + _fmt->blockH - 1) / _fmt->blockH);
	if (_type != MTLTextureType3D) region.size.depth = MIN(region.size.depth, 1); // one slice
	if (!anaClampCopy(self, slice, level, region.origin, &region.size)) return YES;
	NSUInteger tb = _fmt->bytes;
	NSUInteger rows = (region.size.height + _fmt->blockH - 1) / _fmt->blockH; // of texels, or of blocks
	NSUInteger rowBytes = (region.size.width + _fmt->blockW - 1) / _fmt->blockW * tb;
	if (astc) rows = region.size.height, rowBytes = region.size.width * 4;
	NSUInteger tight = rowBytes * rows * region.size.depth;
	if (!tight)
		return YES;
	AnaAlloc st;
	if (!vk->takeRecycled(tight, st, vk->wantsStaging)) {
		anaLog("texture copy: no staging memory");
		return NO;
	}
	auto mem = std::make_shared<AnaMem>(st);
	mem->recycled = true;
	auto keep = std::make_shared<std::pair<AnaMemRef, std::shared_ptr<AnaImage>>>(mem, _img); // until the GPU has copied
	if (astc)
		for (NSUInteger z = 0; z < region.size.depth; z++)
			anaAstcDecode(_fmt, (const uint8_t *)bytes + z * bpi, bpr, region.size.width, region.size.height, (uint8_t *)st.map + z * rows * rowBytes);
	else if (up)
		for (NSUInteger z = 0; z < region.size.depth; z++)
			for (NSUInteger y = 0; y < rows; y++)
				memcpy((uint8_t *)st.map + (z * rows + y) * rowBytes, (const uint8_t *)bytes + z * bpi + y * bpr, rowBytes);
	VkBufferImageCopy c{};
	VkImageAspectFlags asp = _img->aspects;
	if (asp == (VK_IMAGE_ASPECT_DEPTH_BIT | VK_IMAGE_ASPECT_STENCIL_BIT))
		asp = _pf == MTLPixelFormatX32_Stencil8 ? VK_IMAGE_ASPECT_STENCIL_BIT : VK_IMAGE_ASPECT_DEPTH_BIT;
	bool is3D = _type == MTLTextureType3D;
	c.imageSubresource = {asp, (uint32_t)(_baseLevel + level), (uint32_t)(_baseLayer + (is3D ? 0 : slice)), 1};
	c.imageOffset = {(int32_t)region.origin.x, (int32_t)region.origin.y, (int32_t)(is3D ? region.origin.z : 0)};
	c.imageExtent = {(uint32_t)region.size.width, (uint32_t)region.size.height, (uint32_t)(is3D ? region.size.depth : 1)};
	VkImage image = _img->image;
	VkBuffer sb = st.buf;
	const auto copy = [&](VkCommandBuffer cb) {
		if (up)
			vk->vkCmdCopyBufferToImage(cb, sb, image, VK_IMAGE_LAYOUT_GENERAL, 1, &c);
		else
			vk->vkCmdCopyImageToBuffer(cb, image, VK_IMAGE_LAYOUT_GENERAL, sb, 1, &c);
		VkMemoryBarrier mb{VK_STRUCTURE_TYPE_MEMORY_BARRIER, nullptr, VK_ACCESS_TRANSFER_WRITE_BIT, VK_ACCESS_HOST_READ_BIT | VK_ACCESS_MEMORY_READ_BIT};
		vk->vkCmdPipelineBarrier(cb, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_HOST_BIT | VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 1, &mb, 0,
		                         nullptr, 0, nullptr);
	};
	// into the texture: the client's bytes are copied already and every later use is submitted later, so nobody waits for
	// what the GPU still has to do (WindowServer brings small textures in this way while it records a frame)
	const bool ok = up ? vk->later(copy, keep) : vk->immediate(copy);
	if (ok && !up)
		for (NSUInteger z = 0; z < region.size.depth; z++)
			for (NSUInteger y = 0; y < rows; y++)
				AnaVk::readMapped((uint8_t *)bytes + z * bpi + y * bpr, (const uint8_t *)st.map + (z * rows + y) * rowBytes, rowBytes);
	return ok;
}

- (void)replaceRegion:(MTLRegion)region mipmapLevel:(NSUInteger)level slice:(NSUInteger)slice withBytes:(const void *)bytes
          bytesPerRow:(NSUInteger)bpr bytesPerImage:(NSUInteger)bpi
{
	if (gTraceRes) anaTraceRes("replaceRegion %s (%ld,%ld %lux%lu) bpr %lu", anaTexDesc(self), (long)region.origin.x, (long)region.origin.y,
	                           (unsigned long)region.size.width, (unsigned long)region.size.height, (unsigned long)bpr);
	[self copyRegion:region level:level slice:slice bytes:(void *)bytes bytesPerRow:bpr bytesPerImage:bpi toImage:YES];
}
- (void)replaceRegion:(MTLRegion)region mipmapLevel:(NSUInteger)level withBytes:(const void *)bytes bytesPerRow:(NSUInteger)bpr
{
	if (gTraceRes) anaTraceRes("replaceRegion %s (%ld,%ld %lux%lu) bpr %lu", anaTexDesc(self), (long)region.origin.x, (long)region.origin.y,
	                           (unsigned long)region.size.width, (unsigned long)region.size.height, (unsigned long)bpr);
	[self copyRegion:region level:level slice:0 bytes:(void *)bytes bytesPerRow:bpr bytesPerImage:0 toImage:YES];
}
- (void)getBytes:(void *)bytes bytesPerRow:(NSUInteger)bpr bytesPerImage:(NSUInteger)bpi fromRegion:(MTLRegion)region
     mipmapLevel:(NSUInteger)level slice:(NSUInteger)slice
{
	if (gTraceRes) anaTraceRes("getBytes %s (%ld,%ld %lux%lu) bpr %lu", anaTexDesc(self), (long)region.origin.x, (long)region.origin.y,
	                           (unsigned long)region.size.width, (unsigned long)region.size.height, (unsigned long)bpr);
	[self copyRegion:region level:level slice:slice bytes:bytes bytesPerRow:bpr bytesPerImage:bpi toImage:NO];
}
- (void)getBytes:(void *)bytes bytesPerRow:(NSUInteger)bpr fromRegion:(MTLRegion)region mipmapLevel:(NSUInteger)level
{
	if (gTraceRes) anaTraceRes("getBytes %s (%ld,%ld %lux%lu) bpr %lu", anaTexDesc(self), (long)region.origin.x, (long)region.origin.y,
	                           (unsigned long)region.size.width, (unsigned long)region.size.height, (unsigned long)bpr);
	[self copyRegion:region level:level slice:0 bytes:bytes bytesPerRow:bpr bytesPerImage:0 toImage:NO];
}

// ---- IOSurface contents (R4.11.3) ----
- (BOOL)hasSurface { return _img->surface != nullptr || _linearBuf != nil; }
// The texture's backing data was changed by the CPU behind Metal's back (a client drew into the IOSurface, then said
// so): what the GPU holds is stale, so the next command buffer that uses the texture uploads the surface again,
// whatever its seed says. Textures without a surface keep their contents on the GPU only (replaceRegion writes there
// at once), and a texture over a buffer is copied from it at every use, so for them there is nothing to do.
- (void)didModifyData
{
	if (!_img || !_img->surface) return;
	std::lock_guard<std::mutex> g(_img->surfaceLock);
	_img->lastSeed = UINT32_MAX;
	if (gTraceRes) anaTraceRes("didModifyData %s", anaTexDesc(self));
}
- (void)setLinearBuffer:(AnaBuffer *)b offset:(NSUInteger)off bytesPerRow:(NSUInteger)bpr
{
	_linearBuf = b;
	_linearOff = off;
	_linearBpr = bpr;
}

// before a command buffer uses the texture: the surface's CPU contents into the image if they changed
- (VkBufferImageCopy)linearCopy
{
	VkBufferImageCopy c{};
	c.bufferOffset = _linearOff;
	c.bufferRowLength = (uint32_t)(_linearBpr / _fmt->bytes * _fmt->blockW);
	c.imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, (uint32_t)_baseLevel, (uint32_t)_baseLayer, 1};
	c.imageExtent = {(uint32_t)_width, (uint32_t)_height, 1};
	return c;
}

- (void)uploadSurfaceIn:(VkCommandBuffer)cb staging:(uint8_t *(^)(size_t, VkBuffer *, uint64_t *))upload
{
	AnaImage *im = _img.get();
	if (_linearBuf) { // the buffer's bytes may have changed by CPU or GPU: copy them every time (GPU to GPU)
		VkBufferImageCopy c = [self linearCopy];
		self.anaDevice.vk->vkCmdCopyBufferToImage(cb, _linearBuf.mem->a.buf, im->image, VK_IMAGE_LAYOUT_GENERAL, 1, &c);
		return;
	}
	if (!im->surface)
		return;
	// The pages are being filled from this image right now: they have nothing it lacks. Waiting for the lock cost
	// WindowServer 1 ms in every frame of several windows.
	if (im->writingBack)
		return;
	std::lock_guard<std::mutex> g(im->surfaceLock);
	uint32_t seed = IOSurfaceGetSeed(im->surface);
	if (seed == im->lastSeed)
		return;
	if (im->twinSet) { // the processor wrote into pages that are not the picture any more: its change is all we have
		anaTwinClear(IOSurfaceGetID(im->surface));
		im->twinSet = false;
		im->noTwin = true;
		anaLog("surface %u: written by the processor while shown from video memory", IOSurfaceGetID(im->surface));
	}
	VkBufferImageCopy pc;
	if (surfacePages(im, &pc)) {
		self.anaDevice.vk->vkCmdCopyBufferToImage(cb, im->pages.buf, im->image, VK_IMAGE_LAYOUT_GENERAL, 1, &pc);
		im->lastSeed = seed;
		return;
	}
	IOSurfaceLock(im->surface, kIOSurfaceLockReadOnly, nullptr);
	const uint8_t *base = (const uint8_t *)IOSurfaceGetBaseAddressOfPlane(im->surface, im->plane);
	size_t pitch = IOSurfaceGetBytesPerRowOfPlane(im->surface, im->plane);
	uint32_t w = im->extent.width, h = im->extent.height;
	size_t row = (size_t)w * im->fmt->bytes;
	if (!base) { // protected surfaces read as NULL (R4.11.4): nothing to upload
		IOSurfaceUnlock(im->surface, kIOSurfaceLockReadOnly, nullptr);
		im->lastSeed = seed;
		return;
	}
	// straight from the surface into the command buffer's upload memory (one CPU copy)
	VkBuffer vb;
	uint64_t off;
	uint8_t *dst = upload(row * h, &vb, &off);
	if (!dst) {
		IOSurfaceUnlock(im->surface, kIOSurfaceLockReadOnly, nullptr);
		return;
	}
	if (pitch == row)
		memcpy(dst, base, row * h);
	else
		for (uint32_t y = 0; y < h; y++)
			memcpy(dst + y * row, base + y * pitch, row);
	IOSurfaceUnlock(im->surface, kIOSurfaceLockReadOnly, nullptr);
	AnaVk *vk = self.anaDevice.vk;
	VkBufferImageCopy c{};
	c.bufferOffset = off;
	c.imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1};
	c.imageExtent = {w, h, 1};
	vk->vkCmdCopyBufferToImage(cb, vb, im->image, VK_IMAGE_LAYOUT_GENERAL, 1, &c);
	im->lastSeed = seed;
}

// Without this a pass that loads the surface right after one that cleared it, before the first one's picture was in the
// pages, brought the pages' old bytes into the image, over that picture.
- (void)surfaceReplaced
{
	AnaImage *im = _img.get();
	if (_linearBuf || !im->surface || im->writingBack)
		return;
	std::lock_guard<std::mutex> g(im->surfaceLock);
	if (!im->twinSet)
		im->lastSeed = IOSurfaceGetSeed(im->surface);
}
- (uint64_t)lastWriteBack { return _img->wbSeq; }
- (void)displayWaitsFor:(uint64_t)writeBack
{
	uint64_t was = _img->wbHeld;
	while (was < writeBack && !_img->wbHeld.compare_exchange_weak(was, writeBack)) {}
}

// after a command buffer wrote the texture: the image into the readback buffer (recorded in cb); returns the block
// that copies it into the surface when the command buffer has completed
- (dispatch_block_t)readbackSurfaceIn:(VkCommandBuffer)cb
{
	std::shared_ptr<AnaImage> keep = _img;
	AnaImage *im = keep.get();
	if (_linearBuf) { // back into the buffer's bytes, on the GPU
		VkBufferImageCopy c = [self linearCopy];
		self.anaDevice.vk->vkCmdCopyImageToBuffer(cb, im->image, VK_IMAGE_LAYOUT_GENERAL, _linearBuf.mem->a.buf, 1, &c);
		return nil;
	}
	if (!im->surface)
		return nil;
	AnaVk *vk = self.anaDevice.vk;
	uint32_t w = im->extent.width, h = im->extent.height;
	size_t row = (size_t)w * im->fmt->bytes;
	// A surface the display shows: its picture goes into its twin, card to card. The first time also into the pages, and
	// the display is told when that command buffer is done; from then on the twin alone.
	// On native GPUs (AnathemaXe/AnathemaFB gen12Flip), pitch must be 64-byte aligned (e.g. 1366*4 = 5464 -> 5504)
	// and the buffer address must be page-aligned (4096 bytes).
	const size_t twinRow = anaTwinMapped() ? row : ((row + 63ull) & ~63ull);
	const size_t twinSize = twinRow * h;
	bool tellTwin = false;
	uint32_t twinState = 0;
	const uint32_t sid = IOSurfaceGetID(im->surface);
	if (im->plane == 0 && im->fmt->bytes == 4 && w >= 640 && h >= 480 && IOSurfaceGetPixelFormat(im->surface) == 'BGRA' && anaTwinUsable()) {
		twinState = anaTwinState(sid);
		std::lock_guard<std::mutex> g(im->surfaceLock);
		if (im->twinSet && !(twinState & kTwinSet)) im->twinSet = false, im->twinLost = true; // the driver gave it up: the pages again
		if (twinState) {
			std::lock_guard<std::mutex> t(gTwinLock);
			if (im->twinSet) gTwinned.wrote(keep, anaNow());
			else if (!gTwinned.room(keep, anaNow())) twinState = 0; // all twins are on the screen: from the pages
		}
		if (!im->noTwin && twinState && (im->twin.buf || vk->alloc(twinSize, anaTwinMapped(), im->twin)) &&
		    (anaTwinMapped() || !(im->twin.addr & 4095))) {
			VkBufferImageCopy t{};
			t.bufferRowLength = (uint32_t)(twinRow / im->fmt->bytes);
			t.imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1};
			t.imageExtent = {w, h, 1};
			vk->vkCmdCopyImageToBuffer(cb, im->image, VK_IMAGE_LAYOUT_GENERAL, im->twin.buf, 1, &t);
			if (im->twinSet)
				return nil;
			tellTwin = true;
		}
	}
	const bool large = w >= 640 && h >= 480;
	if (large && !tellTwin) tellCopied(im, twinState);
	{
		std::lock_guard<std::mutex> g(im->surfaceLock);
		VkBufferImageCopy pc;
		if (!tellTwin && !im->twinLost && surfacePages(im, &pc)) {
			vk->vkCmdCopyImageToBuffer(cb, im->image, VK_IMAGE_LAYOUT_GENERAL, im->pages.buf, 1, &pc);
			++im->wbSeq;
			return ^{ // the pages have the picture; the others must see a new seed
				std::lock_guard<std::mutex> g(keep->surfaceLock);
				IOSurfaceLock(keep->surface, 0, nullptr);
				IOSurfaceUnlock(keep->surface, 0, nullptr);
				keep->lastSeed = IOSurfaceGetSeed(keep->surface);
				if (large) anaSurfaceCopied(sid, w, h, 0);
			};
		}
		if (!im->readback.buf && !vk->allocReadback(row * h, im->readback, nullptr, vk->wantsStaging)) {
			anaLog("IOSurface texture: no readback memory");
			return nil;
		}
	}
	VkBufferImageCopy c{};
	c.imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1};
	c.imageExtent = {w, h, 1};
	vk->vkCmdCopyImageToBuffer(cb, im->image, VK_IMAGE_LAYOUT_GENERAL, im->readback.buf, 1, &c);
	const uint64_t mine = ++im->wbSeq;
	return ^{
		if (tellTwin) {
			bool first = false;
			std::shared_ptr<AnaImage> old;
			{
				std::lock_guard<std::mutex> g(keep->surfaceLock);
				std::lock_guard<std::mutex> t(gTwinLock);
				const uint64_t now = anaNow();
				if (!keep->twinSet && !keep->noTwin && gTwinned.room(keep, now) && (anaTwinSet(sid, anaTwinMapped() ? (uint64_t)keep->twin.map : keep->twin.addr, twinSize, (uint32_t)twinRow) & kTwinSet)) {
					keep->twinSet = first = true;
					old = gTwinned.add(keep, now);
				}
			}
			if (first) anaLog("surface %u: shown from video memory from now on (pitch %zu)", sid, twinRow);
			if (old) {
				std::lock_guard<std::mutex> g(old->surfaceLock);
				untwin(old.get(), "others are shown");
			}
		}
		// WindowServer draws a frame in several command buffers into one surface. The display shows it when the last of
		// them is done, and that one fills the pages: until then nobody looks at them.
		if (keep->wbHeld > mine && !tellTwin && !keep->twinLost)
			return;
		struct Busy {
			std::atomic<uint32_t> &n;
			explicit Busy(std::atomic<uint32_t> &a) : n(a) { ++n; }
			~Busy() { --n; }
		} busy(keep->writingBack);
		std::lock_guard<std::mutex> g(keep->surfaceLock);
		uint64_t t0 = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
		IOSurfaceLock(keep->surface, 0, nullptr);
		uint64_t t1 = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
		uint8_t *base = (uint8_t *)IOSurfaceGetBaseAddressOfPlane(keep->surface, keep->plane);
		size_t pitch = IOSurfaceGetBytesPerRowOfPlane(keep->surface, keep->plane);
		copyReadback(base, pitch, keep->readback, row, h);
		uint64_t t2 = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
		IOSurfaceUnlock(keep->surface, 0, nullptr);
		uint64_t t3 = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
		keep->lastSeed = IOSurfaceGetSeed(keep->surface); // our own write: no upload next time
		if (large) anaSurfaceCopied(sid, w, h, t3 - t0);
		if (keep->twinLost && base) {
			if (!keep->twinSet) anaTwinClear(sid);
			keep->twinLost = false;
			anaLog("surface %u: the driver gave its twin up, shown from its pages again", sid);
		}
		// debug (plist DisplayTrace = 1): each write-back of a display-sized surface, how much of it is not black: a grid
		// over the frame, and a row through the Dock; to find the frame a flash comes from
		static const bool trace = [] {
			NSDictionary *pl = [NSDictionary dictionaryWithContentsOfFile:@"/Library/Preferences/net.summyt.anathema.metal.plist"];
			return [pl[@"DisplayTrace"] isKindOfClass:[NSNumber class]] && [pl[@"DisplayTrace"] boolValue];
		}();
		if (trace && base && w >= 1024 && h >= 600) {
			int lit = 0, dock = 0;
			auto on = [&](uint32_t x, uint32_t y) {
				const uint8_t *px = base + y * pitch + x * 4;
				return (px[0] | px[1] | px[2]) != 0;
			};
			for (int i = 0; i < 64; i++) {
				lit += on((uint32_t)((i % 8) * w / 8 + w / 16), (uint32_t)((i / 8) * h / 8 + h / 16));
				dock += on((uint32_t)(i * w / 64 + w / 128), h * 955 / 1000);
			}
			anaLog("display surface %u written back: %d of 64 lit, dock row %d of 64", IOSurfaceGetID(keep->surface), lit, dock);
		}
		static std::atomic<int> n{0};
		if ((++n & 63) == 1)
			anaLog("IOSurface write-back %ux%u (sid %u, twin %u, no %d, lost %d, wb %d): lock %.2f ms, copy %.2f ms, unlock %.2f ms",
			       w, h, sid, twinState, (int)keep->noTwin, (int)keep->twinLost, (int)keep->readback.cached,
			       (t1 - t0) / 1e6, (t2 - t1) / 1e6, (t3 - t2) / 1e6);
	};
}

@end

// ---- texture buffers ----
@implementation AnaBufferTexture {
	AnaBuffer *_buffer;
	NSUInteger _offset, _bpr, _w;
	MTLPixelFormat _fmtB;
	const AnaFormat *_fB;
	MTLTextureUsage _u;
	MTLResourceOptions _opt;
	VkBufferView _view;
	uint32_t _uSlot, _sSlot;
}
- (instancetype)initWithDevice:(AnaDevice *)d buffer:(AnaBuffer *)b offset:(NSUInteger)off bytesPerRow:(NSUInteger)bpr
                    descriptor:(MTLTextureDescriptor *)desc
{
	if (!(self = [super initWithDevice:d]))
		return nil;
	AnaVk *vk = d.vk;
	_fB = anaFormat(desc.pixelFormat);
	if (!b || !_fB || _fB->blockW != 1 || _fB->depth || _fB->stencil || !vk->maxTexel) {
		anaLog("texture buffer: format %lu or texel buffers unsupported", (unsigned long)desc.pixelFormat);
		return nil;
	}
	_buffer = b;
	_offset = off;
	_bpr = bpr;
	_w = desc.width;
	_fmtB = desc.pixelFormat;
	_u = anaUsage(desc.usage);
	_opt = desc.resourceOptions;
	uint64_t range = (uint64_t)_w * _fB->bytes;
	if (off + range > b.length || off % 16) { // Metal's minimum texture buffer alignment here is 16 or more
		anaLog("texture buffer: %lu texels at offset %lu do not fit a %lu-byte buffer", (unsigned long)_w, (unsigned long)off, (unsigned long)b.length);
		return nil;
	}
	VkFormatProperties fp{};
	vk->vkGetPhysicalDeviceFormatProperties(vk->phys, _fB->vk, &fp);
	bool canRead = fp.bufferFeatures & VK_FORMAT_FEATURE_UNIFORM_TEXEL_BUFFER_BIT;
	bool canWrite = fp.bufferFeatures & VK_FORMAT_FEATURE_STORAGE_TEXEL_BUFFER_BIT;
	if (!canRead && !canWrite) {
		anaLog("texture buffer: %s has no texel buffers of format %lu (03 §10.9 conversion path not done)", vk->props.deviceName,
		       (unsigned long)desc.pixelFormat);
		return nil;
	}
	VkBufferViewCreateInfo bvi{VK_STRUCTURE_TYPE_BUFFER_VIEW_CREATE_INFO};
	bvi.buffer = b.mem->a.buf;
	bvi.format = _fB->vk;
	bvi.offset = off;
	bvi.range = range;
	if (vk->vkCreateBufferView(vk->dev, &bvi, nullptr, &_view) != VK_SUCCESS)
		return nil;
	if (canRead) {
		_uSlot = vk->takeSlot(3);
		vk->writeTexelSlot(3, _uSlot, _view);
	}
	if (canWrite && (_u & MTLTextureUsageShaderWrite)) {
		_sSlot = vk->takeSlot(4);
		vk->writeTexelSlot(4, _sSlot, _view);
	}
	return self;
}
- (void)dealloc
{
	AnaVk *vk = AnaVk::get();
	if (_uSlot && _uSlot != UINT32_MAX) vk->giveSlot(3, _uSlot);
	if (_sSlot && _sSlot != UINT32_MAX) vk->giveSlot(4, _sSlot);
	if (_view) vk->vkDestroyBufferView(vk->dev, _view, nullptr);
}
- (uint32_t)sampledSlot { return _uSlot == UINT32_MAX ? 0 : _uSlot; }
- (uint32_t)storageSlot { return _sSlot == UINT32_MAX ? 0 : _sSlot; }
- (BOOL)hasSurface { return NO; }
- (MTLTextureType)textureType { return MTLTextureTypeTextureBuffer; }
- (MTLPixelFormat)pixelFormat { return _fmtB; }
- (const AnaFormat *)format { return _fB; }
- (NSUInteger)width { return _w; }
- (NSUInteger)height { return 1; }
- (NSUInteger)depth { return 1; }
- (NSUInteger)mipmapLevelCount { return 1; }
- (NSUInteger)arrayLength { return 1; }
- (NSUInteger)sampleCount { return 1; }
- (MTLTextureUsage)usage { return _u; }
- (id<MTLBuffer>)buffer { return _buffer; }
- (NSUInteger)bufferOffset { return _offset; }
- (NSUInteger)bufferBytesPerRow { return _bpr; }
- (MTLResourceOptions)resourceOptions { return _opt; }
- (NSUInteger)allocatedSize { return _w * _fB->bytes; }
- (MTLResourceID)gpuResourceID { MTLResourceID r; r._impl = ((uint64_t)self.storageSlot << 32) | self.sampledSlot; return r; }
// CPU access goes straight to the buffer's bytes
- (void)replaceRegion:(MTLRegion)region mipmapLevel:(NSUInteger)level withBytes:(const void *)bytes bytesPerRow:(NSUInteger)bpr
{
	if (region.origin.x + region.size.width <= _w && _buffer.contents)
		memcpy((uint8_t *)_buffer.contents + _offset + region.origin.x * _fB->bytes, bytes, region.size.width * _fB->bytes);
}
- (void)getBytes:(void *)bytes bytesPerRow:(NSUInteger)bpr fromRegion:(MTLRegion)region mipmapLevel:(NSUInteger)level
{
	if (region.origin.x + region.size.width <= _w && _buffer.contents)
		memcpy(bytes, (const uint8_t *)_buffer.contents + _offset + region.origin.x * _fB->bytes, region.size.width * _fB->bytes);
}
@end
