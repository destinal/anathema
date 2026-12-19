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
void gr_tests(void);
void fwtable_tests(void);	/* test_fwtable.c: the kext's firmware lookup (src/kext/firmware.c) */	/* test_gr.c: gr with secure boot on fresh fakes, after the main device */
#endif
