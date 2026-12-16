// probe (stage 2, zero copy): build like anvgpu-test, plus -framework IOSurface for ioswrap. MIT.
// black box: does the device scan out a HOST3D blob (Venus shmem, blob id 0)? fills it with a test pattern, shows it
// on output 0 for N seconds, gives the output back.
#include "AnathemaVirtGPU.h"
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>
int main(int argc, char **argv)
{
	int secs = argc > 1 ? atoi(argv[1]) : 5;
	uint32_t w = 1920, h = 1080, stride = w * 4;
	io_connect_t c;
	struct anvgpu_ctx_param p[2] = {{ANVGPU_CTX_CAPSET_ID, ANVGPU_CAPSET_VENUS}, {ANVGPU_CTX_NUM_RINGS, 64}};
	if (anvgpu_open(&c) || anvgpu_context_init(c, p, 2)) { printf("no venus\n"); return 1; }
	struct anvgpu_create_blob b = {ANVGPU_BLOB_MEM_HOST3D, ANVGPU_BLOB_FLAG_MAPPABLE,
	                               ((uint64_t)stride * h + 16383) & ~16383ull, 0, 0, 0, 0};
	struct anvgpu_create_blob_out o;
	kern_return_t kr = anvgpu_create_blob(c, &b, &o);
	if (kr) { printf("blob 0x%x\n", kr); return 1; }
	uint32_t *m = anvgpu_map(c, o.handle, NULL);
	for (uint32_t y = 0; y < h; y++)
		for (uint32_t x = 0; x < w; x++)
			m[y * w + x] = 0xff000000u | ((x * 255 / w) << 16) | ((y * 255 / h) << 8) | (((x / 64 + y / 64) & 1) ? 0xff : 0);
	struct anvgpu_scanout s = {o.handle, 0, w, h, ANVGPU_FORMAT_B8G8R8X8, stride, 0};
	kr = anvgpu_scanout(c, &s);
	printf("scanout of host blob (res %u): 0x%x\n", o.res_id, kr);
	for (int i = 0; i < secs * 10 && !kr; i++) { usleep(100000); anvgpu_scanout(c, &s); }
	s.handle = 0;
	printf("give back: 0x%x\n", anvgpu_scanout(c, &s));
	IOServiceClose(c);
	return 0;
}
