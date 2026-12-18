/* SPDX-License-Identifier: MIT */
/* i2c-algo-bit is not provided: the build defines CONFIG_NOUVEAU_I2C_INTERNAL(_DEFAULT), so nvkm bit-bangs with its
 * own algorithm (nvkm/subdev/i2c/bit.c). i2c_bit_add_bus only fails, for a bus that would ask for it anyway. */
#ifndef ANV_LINUX_I2C_ALGO_BIT_H
#define ANV_LINUX_I2C_ALGO_BIT_H
#include <linux/i2c.h>
struct i2c_algo_bit_data {
	void *data;
	void (*setsda)(void *, int);
	void (*setscl)(void *, int);
	int (*getsda)(void *);
	int (*getscl)(void *);
	int (*pre_xfer)(struct i2c_adapter *);
	void (*post_xfer)(struct i2c_adapter *);
	int udelay;
	int timeout;
	bool can_do_atomic;
};
static inline int i2c_bit_add_bus(struct i2c_adapter *a) { (void)a; return -ENODEV; }
extern const struct i2c_algorithm i2c_bit_algo;
#endif
