// SPDX-License-Identifier: MIT
// extprobe: what a Vulkan device can do with memory it did not allocate itself (the Apple-style zero copy, where the
// GPU renders into the guest's own IOSurface pages). Runs on the macOS guest (Venus, lavapipe) and on the Linux host
// (the real driver), so the two can be compared.
//   extprobe [-d DEVICE]
// Reports: VK_EXT_external_memory_host / _dma_buf / _fd exposure; for host-pointer imports the memory types allowed and
// whether a buffer, an OPTIMAL and a LINEAR 1920x1080 B8G8R8A8 image (colour attachment + sampled) can be bound and
// written by the GPU; dma-buf import capabilities; timings: clear of an optimal image, and its copy into an imported
// buffer vs into a device-local buffer.
#include <vulkan/vulkan.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>

#define W 1920
#define H 1080

static VkPhysicalDevice phys;
static VkDevice dev;
static VkQueue q;
static VkCommandPool pool;
static VkPhysicalDeviceMemoryProperties mp;
static PFN_vkGetMemoryHostPointerPropertiesEXT getHostProps;

static double now(void)
{
	struct timespec t;
	clock_gettime(CLOCK_MONOTONIC, &t);
	return t.tv_sec + t.tv_nsec * 1e-9;
}

static int hasExt(VkExtensionProperties *e, uint32_t n, const char *name)
{
	for (uint32_t i = 0; i < n; i++)
		if (!strcmp(e[i].extensionName, name)) return 1;
	return 0;
}

static VkCommandBuffer begin(void)
{
	VkCommandBufferAllocateInfo ai = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, NULL, pool, VK_COMMAND_BUFFER_LEVEL_PRIMARY, 1};
	VkCommandBuffer cb;
	vkAllocateCommandBuffers(dev, &ai, &cb);
	VkCommandBufferBeginInfo bi = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};
	bi.flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT;
	vkBeginCommandBuffer(cb, &bi);
	return cb;
}

static double endWait(VkCommandBuffer cb)
{
	vkEndCommandBuffer(cb);
	VkSubmitInfo si = {VK_STRUCTURE_TYPE_SUBMIT_INFO};
	si.commandBufferCount = 1;
	si.pCommandBuffers = &cb;
	double t0 = now();
	vkQueueSubmit(q, 1, &si, VK_NULL_HANDLE);
	vkQueueWaitIdle(q);
	double t = now() - t0;
	vkFreeCommandBuffers(dev, pool, 1, &cb);
	return t;
}

static void barrier(VkCommandBuffer cb)
{
	VkMemoryBarrier b = {VK_STRUCTURE_TYPE_MEMORY_BARRIER, NULL, VK_ACCESS_MEMORY_WRITE_BIT, VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT};
	vkCmdPipelineBarrier(cb, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 1, &b, 0, NULL, 0, NULL);
}

static void toGeneral(VkCommandBuffer cb, VkImage img)
{
	VkImageMemoryBarrier b = {VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER};
	b.srcAccessMask = 0;
	b.dstAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT | VK_ACCESS_TRANSFER_READ_BIT;
	b.oldLayout = VK_IMAGE_LAYOUT_UNDEFINED;
	b.newLayout = VK_IMAGE_LAYOUT_GENERAL;
	b.srcQueueFamilyIndex = b.dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
	b.image = img;
	b.subresourceRange = (VkImageSubresourceRange){VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1};
	vkCmdPipelineBarrier(cb, VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT, 0, 0, NULL, 0, NULL, 1, &b);
}

static const char *typeFlags(uint32_t i)
{
	static char s[64];
	VkMemoryPropertyFlags f = mp.memoryTypes[i].propertyFlags;
	snprintf(s, sizeof s, "%s%s%s%s", f & VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT ? "local " : "", f & VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT ? "visible " : "",
	         f & VK_MEMORY_PROPERTY_HOST_COHERENT_BIT ? "coherent " : "", f & VK_MEMORY_PROPERTY_HOST_CACHED_BIT ? "cached" : "");
	return s;
}

static int firstType(uint32_t bits)
{
	for (uint32_t i = 0; i < mp.memoryTypeCount; i++)
		if (bits >> i & 1) return (int)i;
	return -1;
}

// an image of the display surface's shape bound to imported host memory: allowed? written right by a clear?
static void probeHostImage(VkImageTiling tiling, uint32_t hostBits, size_t align)
{
	const char *tn = tiling == VK_IMAGE_TILING_OPTIMAL ? "optimal" : "linear";
	VkPhysicalDeviceExternalImageFormatInfo ei = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_IMAGE_FORMAT_INFO};
	ei.handleType = VK_EXTERNAL_MEMORY_HANDLE_TYPE_HOST_ALLOCATION_BIT_EXT;
	VkPhysicalDeviceImageFormatInfo2 fi = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_IMAGE_FORMAT_INFO_2, &ei};
	fi.format = VK_FORMAT_B8G8R8A8_UNORM;
	fi.type = VK_IMAGE_TYPE_2D;
	fi.tiling = tiling;
	fi.usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT;
	VkExternalImageFormatProperties ep = {VK_STRUCTURE_TYPE_EXTERNAL_IMAGE_FORMAT_PROPERTIES};
	VkImageFormatProperties2 fp = {VK_STRUCTURE_TYPE_IMAGE_FORMAT_PROPERTIES_2, &ep};
	VkResult r = vkGetPhysicalDeviceImageFormatProperties2(phys, &fi, &fp);
	printf("  %s image, host-pointer import, colour attachment + sampled: format query %d, external features 0x%x (importable %d)\n", tn, r,
	       ep.externalMemoryProperties.externalMemoryFeatures,
	       !!(ep.externalMemoryProperties.externalMemoryFeatures & VK_EXTERNAL_MEMORY_FEATURE_IMPORTABLE_BIT));
	VkExternalMemoryImageCreateInfo xi = {VK_STRUCTURE_TYPE_EXTERNAL_MEMORY_IMAGE_CREATE_INFO};
	xi.handleTypes = VK_EXTERNAL_MEMORY_HANDLE_TYPE_HOST_ALLOCATION_BIT_EXT;
	VkImageCreateInfo ii = {VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, &xi};
	ii.imageType = VK_IMAGE_TYPE_2D;
	ii.format = VK_FORMAT_B8G8R8A8_UNORM;
	ii.extent = (VkExtent3D){W, H, 1};
	ii.mipLevels = ii.arrayLayers = 1;
	ii.samples = VK_SAMPLE_COUNT_1_BIT;
	ii.tiling = tiling;
	ii.usage = fi.usage;
	VkImage img;
	r = vkCreateImage(dev, &ii, NULL, &img);
	if (r) { printf("    vkCreateImage: %d\n", r); return; }
	VkMemoryRequirements req;
	vkGetImageMemoryRequirements(dev, img, &req);
	uint32_t both = req.memoryTypeBits & hostBits;
	printf("    needs %llu bytes align %llu, types 0x%x; host-pointer types 0x%x -> usable 0x%x\n", (unsigned long long)req.size,
	       (unsigned long long)req.alignment, req.memoryTypeBits, hostBits, both);
	if (!both) { printf("    -> NOT possible: no memory type both allow\n"); vkDestroyImage(dev, img, NULL); return; }
	size_t sz = (req.size + align - 1) / align * align;
	void *p = mmap(NULL, sz, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
	memset(p, 0x11, sz);
	VkImportMemoryHostPointerInfoEXT hi = {VK_STRUCTURE_TYPE_IMPORT_MEMORY_HOST_POINTER_INFO_EXT};
	hi.handleType = VK_EXTERNAL_MEMORY_HANDLE_TYPE_HOST_ALLOCATION_BIT_EXT;
	hi.pHostPointer = p;
	VkMemoryAllocateInfo ai = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, &hi};
	ai.allocationSize = sz;
	ai.memoryTypeIndex = (uint32_t)firstType(both);
	VkDeviceMemory mem;
	r = vkAllocateMemory(dev, &ai, NULL, &mem);
	if (r) { printf("    import: %d\n", r); vkDestroyImage(dev, img, NULL); munmap(p, sz); return; }
	r = vkBindImageMemory(dev, img, mem, 0);
	VkCommandBuffer cb = begin();
	toGeneral(cb, img);
	VkClearColorValue c = {.float32 = {0.0f, 0.5f, 1.0f, 1.0f}};
	VkImageSubresourceRange rg = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1};
	vkCmdClearColorImage(cb, img, VK_IMAGE_LAYOUT_GENERAL, &c, 1, &rg);
	barrier(cb);
	double t = endWait(cb);
	const uint8_t *px = p;
	printf("    bind %d, GPU clear %.2f ms; first bytes in the host pages %02x %02x %02x %02x (linear expects ff 80 00 ff)\n", r, t * 1e3, px[0],
	       px[1], px[2], px[3]);
	// as a COLOUR ATTACHMENT: a render pass whose clear load writes it (what rendering into the pages needs)
	VkFormatProperties fpr;
	vkGetPhysicalDeviceFormatProperties(phys, VK_FORMAT_B8G8R8A8_UNORM, &fpr);
	VkFormatFeatureFlags feat = tiling == VK_IMAGE_TILING_LINEAR ? fpr.linearTilingFeatures : fpr.optimalTilingFeatures;
	VkImageViewCreateInfo vci = {VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO};
	vci.image = img;
	vci.viewType = VK_IMAGE_VIEW_TYPE_2D;
	vci.format = VK_FORMAT_B8G8R8A8_UNORM;
	vci.subresourceRange = rg;
	VkImageView view;
	r = vkCreateImageView(dev, &vci, NULL, &view);
	if (!r) {
		cb = begin();
		VkRenderingAttachmentInfo at = {VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO};
		at.imageView = view;
		at.imageLayout = VK_IMAGE_LAYOUT_GENERAL;
		at.loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR;
		at.storeOp = VK_ATTACHMENT_STORE_OP_STORE;
		at.clearValue.color = (VkClearColorValue){.float32 = {1.0f, 0.0f, 0.0f, 1.0f}}; // red: bytes 00 00 ff ff
		VkRenderingInfo ri = {VK_STRUCTURE_TYPE_RENDERING_INFO};
		ri.renderArea.extent = (VkExtent2D){W, H};
		ri.layerCount = 1;
		ri.colorAttachmentCount = 1;
		ri.pColorAttachments = &at;
		PFN_vkCmdBeginRendering beginR = (PFN_vkCmdBeginRendering)vkGetDeviceProcAddr(dev, "vkCmdBeginRendering");
		PFN_vkCmdEndRendering endR = (PFN_vkCmdEndRendering)vkGetDeviceProcAddr(dev, "vkCmdEndRendering");
		beginR(cb, &ri);
		endR(cb);
		barrier(cb);
		t = endWait(cb);
		printf("    format feature colour attachment %d; render pass (clear load) %.2f ms; host pages now %02x %02x %02x %02x (want 00 00 ff ff)\n",
		       !!(feat & VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BIT), t * 1e3, px[0], px[1], px[2], px[3]);
		vkDestroyImageView(dev, view, NULL);
	} else
		printf("    image view: %d\n", r);
	vkFreeMemory(dev, mem, NULL);
	vkDestroyImage(dev, img, NULL);
	munmap(p, sz);
}

int main(int argc, char **argv)
{
	const char *want = argc > 2 && !strcmp(argv[1], "-d") ? argv[2] : NULL;
	VkApplicationInfo app = {VK_STRUCTURE_TYPE_APPLICATION_INFO};
	app.apiVersion = VK_API_VERSION_1_3;
	VkInstanceCreateInfo ici = {VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO};
	ici.pApplicationInfo = &app;
#ifdef __APPLE__
	ici.flags = VK_INSTANCE_CREATE_ENUMERATE_PORTABILITY_BIT_KHR;
	const char *iext[] = {VK_KHR_PORTABILITY_ENUMERATION_EXTENSION_NAME};
	ici.enabledExtensionCount = 1;
	ici.ppEnabledExtensionNames = iext;
#endif
	VkInstance inst;
	if (vkCreateInstance(&ici, NULL, &inst)) { printf("no instance\n"); return 2; }
	uint32_t n = 16;
	VkPhysicalDevice pds[16];
	vkEnumeratePhysicalDevices(inst, &n, pds);
	VkPhysicalDeviceProperties props;
	for (uint32_t i = 0; i < n; i++) {
		vkGetPhysicalDeviceProperties(pds[i], &props);
		if (!want || strstr(props.deviceName, want)) { phys = pds[i]; break; }
	}
	if (!phys) { printf("no device %s\n", want ? want : ""); return 3; }
	vkGetPhysicalDeviceProperties(phys, &props);
	vkGetPhysicalDeviceMemoryProperties(phys, &mp);
	printf("device %s (driver version 0x%x)\n", props.deviceName, props.driverVersion);
	uint32_t ne = 0;
	vkEnumerateDeviceExtensionProperties(phys, NULL, &ne, NULL);
	VkExtensionProperties *ex = calloc(ne, sizeof *ex);
	vkEnumerateDeviceExtensionProperties(phys, NULL, &ne, ex);
	int hasHost = hasExt(ex, ne, VK_EXT_EXTERNAL_MEMORY_HOST_EXTENSION_NAME);
	int hasDma = hasExt(ex, ne, VK_EXT_EXTERNAL_MEMORY_DMA_BUF_EXTENSION_NAME);
	int hasFd = hasExt(ex, ne, VK_KHR_EXTERNAL_MEMORY_FD_EXTENSION_NAME);
	int hasMod = hasExt(ex, ne, VK_EXT_IMAGE_DRM_FORMAT_MODIFIER_EXTENSION_NAME);
	printf("extensions: external_memory_host %d, external_memory_dma_buf %d, external_memory_fd %d, image_drm_format_modifier %d\n", hasHost,
	       hasDma, hasFd, hasMod);
	for (uint32_t i = 0; i < mp.memoryTypeCount; i++) printf("  memory type %u heap %u: %s\n", i, mp.memoryTypes[i].heapIndex, typeFlags(i));

	const char *dext[4];
	uint32_t nd = 0;
	if (hasHost) dext[nd++] = VK_EXT_EXTERNAL_MEMORY_HOST_EXTENSION_NAME;
	if (hasDma) dext[nd++] = VK_EXT_EXTERNAL_MEMORY_DMA_BUF_EXTENSION_NAME;
	if (hasFd) dext[nd++] = VK_KHR_EXTERNAL_MEMORY_FD_EXTENSION_NAME;
	float prio = 1;
	VkDeviceQueueCreateInfo qci = {VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO};
	qci.queueCount = 1;
	qci.pQueuePriorities = &prio;
	VkDeviceCreateInfo dci = {VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO};
	dci.queueCreateInfoCount = 1;
	dci.pQueueCreateInfos = &qci;
	dci.enabledExtensionCount = nd;
	dci.ppEnabledExtensionNames = dext;
	if (vkCreateDevice(phys, &dci, NULL, &dev)) { printf("no device\n"); return 4; }
	vkGetDeviceQueue(dev, 0, 0, &q);
	VkCommandPoolCreateInfo pci = {VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO};
	vkCreateCommandPool(dev, &pci, NULL, &pool);

	// dma-buf: import capabilities for a buffer and an optimal image
	if (hasDma) {
		VkPhysicalDeviceExternalBufferInfo bi = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_BUFFER_INFO};
		bi.usage = VK_BUFFER_USAGE_TRANSFER_DST_BIT | VK_BUFFER_USAGE_TRANSFER_SRC_BIT;
		bi.handleType = VK_EXTERNAL_MEMORY_HANDLE_TYPE_DMA_BUF_BIT_EXT;
		VkExternalBufferProperties bp = {VK_STRUCTURE_TYPE_EXTERNAL_BUFFER_PROPERTIES};
		vkGetPhysicalDeviceExternalBufferProperties(phys, &bi, &bp);
		printf("dma-buf buffer: features 0x%x (import %d, export %d)\n", bp.externalMemoryProperties.externalMemoryFeatures,
		       !!(bp.externalMemoryProperties.externalMemoryFeatures & VK_EXTERNAL_MEMORY_FEATURE_IMPORTABLE_BIT),
		       !!(bp.externalMemoryProperties.externalMemoryFeatures & VK_EXTERNAL_MEMORY_FEATURE_EXPORTABLE_BIT));
		for (int t = 0; t < 2; t++) {
			VkPhysicalDeviceExternalImageFormatInfo ei = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_IMAGE_FORMAT_INFO};
			ei.handleType = VK_EXTERNAL_MEMORY_HANDLE_TYPE_DMA_BUF_BIT_EXT;
			VkPhysicalDeviceImageFormatInfo2 fi = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_IMAGE_FORMAT_INFO_2, &ei};
			fi.format = VK_FORMAT_B8G8R8A8_UNORM;
			fi.type = VK_IMAGE_TYPE_2D;
			fi.tiling = t ? VK_IMAGE_TILING_LINEAR : VK_IMAGE_TILING_OPTIMAL;
			fi.usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_SAMPLED_BIT;
			VkExternalImageFormatProperties ep = {VK_STRUCTURE_TYPE_EXTERNAL_IMAGE_FORMAT_PROPERTIES};
			VkImageFormatProperties2 fp = {VK_STRUCTURE_TYPE_IMAGE_FORMAT_PROPERTIES_2, &ep};
			VkResult r = vkGetPhysicalDeviceImageFormatProperties2(phys, &fi, &fp);
			printf("dma-buf %s image (colour attachment + sampled): query %d, features 0x%x\n", t ? "linear" : "optimal", r,
			       ep.externalMemoryProperties.externalMemoryFeatures);
		}
	}

	if (!hasHost) { printf("no VK_EXT_external_memory_host: host-pointer import not possible here\n"); return 0; }
	getHostProps = (PFN_vkGetMemoryHostPointerPropertiesEXT)vkGetDeviceProcAddr(dev, "vkGetMemoryHostPointerPropertiesEXT");
	VkPhysicalDeviceExternalMemoryHostPropertiesEXT hp = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_MEMORY_HOST_PROPERTIES_EXT};
	VkPhysicalDeviceProperties2 p2 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2, &hp};
	vkGetPhysicalDeviceProperties2(phys, &p2);
	size_t align = hp.minImportedHostPointerAlignment;
	printf("host-pointer import: min alignment %zu\n", align);
	size_t bsz = (size_t)W * H * 4;
	bsz = (bsz + align - 1) / align * align;
	void *hostp = mmap(NULL, bsz, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
	memset(hostp, 0x22, bsz);
	VkMemoryHostPointerPropertiesEXT mhp = {VK_STRUCTURE_TYPE_MEMORY_HOST_POINTER_PROPERTIES_EXT};
	VkResult r = getHostProps(dev, VK_EXTERNAL_MEMORY_HANDLE_TYPE_HOST_ALLOCATION_BIT_EXT, hostp, &mhp);
	printf("host pointer %p: properties %d, memory types 0x%x\n", hostp, r, mhp.memoryTypeBits);
	for (uint32_t i = 0; i < mp.memoryTypeCount; i++)
		if (mhp.memoryTypeBits >> i & 1) printf("  importable into type %u: %s\n", i, typeFlags(i));

	// a buffer over the host pages
	VkExternalMemoryBufferCreateInfo xb = {VK_STRUCTURE_TYPE_EXTERNAL_MEMORY_BUFFER_CREATE_INFO};
	xb.handleTypes = VK_EXTERNAL_MEMORY_HANDLE_TYPE_HOST_ALLOCATION_BIT_EXT;
	VkBufferCreateInfo bci = {VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, &xb};
	bci.size = (size_t)W * H * 4;
	bci.usage = VK_BUFFER_USAGE_TRANSFER_DST_BIT | VK_BUFFER_USAGE_TRANSFER_SRC_BIT;
	VkBuffer hbuf;
	vkCreateBuffer(dev, &bci, NULL, &hbuf);
	VkMemoryRequirements breq;
	vkGetBufferMemoryRequirements(dev, hbuf, &breq);
	uint32_t bboth = breq.memoryTypeBits & mhp.memoryTypeBits;
	printf("buffer over host pages: types 0x%x & 0x%x = 0x%x\n", breq.memoryTypeBits, mhp.memoryTypeBits, bboth);
	VkDeviceMemory hmem = VK_NULL_HANDLE;
	if (bboth) {
		VkImportMemoryHostPointerInfoEXT hi = {VK_STRUCTURE_TYPE_IMPORT_MEMORY_HOST_POINTER_INFO_EXT};
		hi.handleType = VK_EXTERNAL_MEMORY_HANDLE_TYPE_HOST_ALLOCATION_BIT_EXT;
		hi.pHostPointer = hostp;
		VkMemoryAllocateInfo ai = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, &hi};
		ai.allocationSize = bsz;
		ai.memoryTypeIndex = (uint32_t)firstType(bboth);
		r = vkAllocateMemory(dev, &ai, NULL, &hmem);
		printf("  import into type %d: %d\n", firstType(bboth), r);
		if (!r) vkBindBufferMemory(dev, hbuf, hmem, 0);
	}

	probeHostImage(VK_IMAGE_TILING_OPTIMAL, mhp.memoryTypeBits, align);
	probeHostImage(VK_IMAGE_TILING_LINEAR, mhp.memoryTypeBits, align);

	// timings: an optimal 1920x1080 target cleared on the GPU, then copied into (a) the imported host buffer,
	// (b) a device-local buffer: what render-to-optimal + GPU copy into the guest pages would cost per frame
	VkImageCreateInfo ii = {VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO};
	ii.imageType = VK_IMAGE_TYPE_2D;
	ii.format = VK_FORMAT_B8G8R8A8_UNORM;
	ii.extent = (VkExtent3D){W, H, 1};
	ii.mipLevels = ii.arrayLayers = 1;
	ii.samples = VK_SAMPLE_COUNT_1_BIT;
	ii.tiling = VK_IMAGE_TILING_OPTIMAL;
	ii.usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT;
	VkImage img;
	vkCreateImage(dev, &ii, NULL, &img);
	VkMemoryRequirements ir;
	vkGetImageMemoryRequirements(dev, img, &ir);
	int local = -1;
	for (uint32_t i = 0; i < mp.memoryTypeCount && local < 0; i++)
		if ((ir.memoryTypeBits >> i & 1) && (mp.memoryTypes[i].propertyFlags & VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT)) local = (int)i;
	if (local < 0) local = firstType(ir.memoryTypeBits);
	VkMemoryAllocateInfo iai = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO};
	iai.allocationSize = ir.size;
	iai.memoryTypeIndex = (uint32_t)local;
	VkDeviceMemory imem;
	vkAllocateMemory(dev, &iai, NULL, &imem);
	vkBindImageMemory(dev, img, imem, 0);
	VkBufferCreateInfo dbi = {VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO};
	dbi.size = (size_t)W * H * 4;
	dbi.usage = VK_BUFFER_USAGE_TRANSFER_DST_BIT;
	VkBuffer dbuf;
	vkCreateBuffer(dev, &dbi, NULL, &dbuf);
	VkMemoryRequirements dr;
	vkGetBufferMemoryRequirements(dev, dbuf, &dr);
	int dl = -1;
	for (uint32_t i = 0; i < mp.memoryTypeCount && dl < 0; i++)
		if ((dr.memoryTypeBits >> i & 1) && (mp.memoryTypes[i].propertyFlags & VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT)) dl = (int)i;
	VkMemoryAllocateInfo dai = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO};
	dai.allocationSize = dr.size;
	dai.memoryTypeIndex = (uint32_t)(dl < 0 ? firstType(dr.memoryTypeBits) : dl);
	VkDeviceMemory dmem;
	vkAllocateMemory(dev, &dai, NULL, &dmem);
	vkBindBufferMemory(dev, dbuf, dmem, 0);
	VkCommandBuffer cb = begin();
	toGeneral(cb, img);
	endWait(cb);
	VkBufferImageCopy c = {0};
	c.imageSubresource = (VkImageSubresourceLayers){VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1};
	c.imageExtent = (VkExtent3D){W, H, 1};
	VkClearColorValue cv = {.float32 = {0.0f, 0.5f, 1.0f, 1.0f}};
	VkImageSubresourceRange rg = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1};
	double tc = 0, th = 0, td = 0;
	const int N = 20;
	for (int i = 0; i < N; i++) {
		cb = begin();
		vkCmdClearColorImage(cb, img, VK_IMAGE_LAYOUT_GENERAL, &cv, 1, &rg);
		barrier(cb);
		tc += endWait(cb);
		if (hmem) {
			cb = begin();
			vkCmdCopyImageToBuffer(cb, img, VK_IMAGE_LAYOUT_GENERAL, hbuf, 1, &c);
			barrier(cb);
			th += endWait(cb);
		}
		cb = begin();
		vkCmdCopyImageToBuffer(cb, img, VK_IMAGE_LAYOUT_GENERAL, dbuf, 1, &c);
		barrier(cb);
		td += endWait(cb);
	}
	const uint8_t *px = hostp;
	printf("per frame (1920x1080, submit+wait each): clear %.2f ms; optimal -> imported host buffer %.2f ms%s; optimal -> device buffer %.2f ms\n",
	       tc / N * 1e3, hmem ? th / N * 1e3 : 0.0, hmem ? "" : " (no import)", td / N * 1e3);
	if (hmem)
		printf("host pages after the copy: %02x %02x %02x %02x (want ff 80 00 ff)\n", px[0], px[1], px[2], px[3]);
	return 0;
}
