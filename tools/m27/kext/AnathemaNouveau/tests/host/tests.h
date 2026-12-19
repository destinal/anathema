/* SPDX-License-Identifier: MIT */
#ifndef ANV_TEST_TESTS_H
#define ANV_TEST_TESTS_H
/* directive: NULL, or "TODO ..." / "SKIP ..." (an expected failure or a skipped test) */
void t_result(int ok, const char *what, const char *directive);
int compat_tests(int *nchecks);	/* shim/compat_tests.c, built like nvkm */
void device_tests(const char *trace_path);
struct anv_device;
struct fake_gpu;
void disp_tests(struct anv_device *dev, struct fake_gpu *g);	/* test_disp.c, after anv_device_init */
void gpu_tests(struct anv_device *dev, struct fake_gpu *g);	/* test_gpu.c, after the display tests */
void gr_tests(void);		/* test_gr.c: gr with secure boot on fresh fakes, after the main device */
void fwload_tests(void);	/* test_fwload.c: the kext's firmware store (src/kext/firmware.c), after the device tests */
#endif
