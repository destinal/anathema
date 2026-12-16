// probe (stage 2, zero copy): build like anvgpu-test, plus -framework IOSurface for ioswrap. MIT.
// black box: does IOSurfaceCreate wrap memory the caller already has (the old "IOSurfaceAddress" property)?
#include "AnathemaVirtGPU.h"
#include <IOSurface/IOSurface.h>
#include <CoreFoundation/CoreFoundation.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
static void num(CFMutableDictionaryRef d, const char *k, long long v)
{
	CFStringRef key = CFStringCreateWithCString(NULL, k, kCFStringEncodingUTF8);
	CFNumberRef n = CFNumberCreate(NULL, kCFNumberLongLongType, &v);
	CFDictionarySetValue(d, key, n);
}
static void try(const char *what, void *mem, int w, int h)
{
	CFMutableDictionaryRef d = CFDictionaryCreateMutable(NULL, 0, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
	num(d, "IOSurfaceWidth", w); num(d, "IOSurfaceHeight", h); num(d, "IOSurfaceBytesPerElement", 4);
	num(d, "IOSurfaceBytesPerRow", w * 4); num(d, "IOSurfacePixelFormat", 'BGRA'); num(d, "IOSurfaceAllocSize", (long long)w * h * 4);
	num(d, "IOSurfaceAddress", (long long)(uintptr_t)mem);
	IOSurfaceRef s = IOSurfaceCreate(d);
	if (!s) { printf("%s: IOSurfaceCreate refused\n", what); return; }
	IOSurfaceLock(s, 0, NULL);
	uint32_t *b = IOSurfaceGetBaseAddress(s);
	((volatile uint32_t *)mem)[5] = 0x12345678;
	printf("%s: surface %p base %p (mem %p), sees caller's write: %s, id %u\n", what, (void *)s, (void *)b, mem,
	       b[5] == 0x12345678 ? "YES" : "no", IOSurfaceGetID(s));
	IOSurfaceUnlock(s, 0, NULL);
	CFRelease(s);
}
int main(void)
{
	void *m = NULL;
	posix_memalign(&m, 16384, 640 * 480 * 4);
	memset(m, 0, 640 * 480 * 4);
	try("malloc", m, 640, 480);
	io_connect_t c;
	struct anvgpu_ctx_param p[2] = {{ANVGPU_CTX_CAPSET_ID, ANVGPU_CAPSET_VENUS}, {ANVGPU_CTX_NUM_RINGS, 64}};
	if (anvgpu_open(&c) || anvgpu_context_init(c, p, 2)) { printf("no venus\n"); return 1; }
	struct anvgpu_create_blob b = {ANVGPU_BLOB_MEM_HOST3D, ANVGPU_BLOB_FLAG_MAPPABLE, 640 * 480 * 4 + 4096 * 0, 0, 0, 0, 0};
	b.size = (b.size + 16383) & ~16383ull;
	struct anvgpu_create_blob_out o;
	if (anvgpu_create_blob(c, &b, &o)) { printf("no blob\n"); return 1; }
	void *hm = anvgpu_map(c, o.handle, NULL);
	try("host blob", hm, 640, 480);
	anvgpu_resource_destroy(c, o.handle);
	printf("quarantined after destroy: %llu\n", anvgpu_getparam(c, ANVGPU_PARAM_QUARANTINED));
	return 0;
}
