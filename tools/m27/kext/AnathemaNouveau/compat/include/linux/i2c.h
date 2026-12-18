/* SPDX-License-Identifier: MIT */
/* A minimal I2C core: adapters with an algorithm, i2c_transfer, and board-info probing. nvkm registers its buses
 * and aux channels as adapters and talks to them through i2c_transfer. Own implementation of the documented API. */
#ifndef ANV_LINUX_I2C_H
#define ANV_LINUX_I2C_H
#include <linux/types.h>
#include <linux/device.h>
#include <linux/mutex.h>
#define I2C_M_RD 0x0001
#define I2C_M_TEN 0x0010
#define I2C_M_RECV_LEN 0x0400
#define I2C_M_NO_RD_ACK 0x0800
#define I2C_M_IGNORE_NAK 0x1000
#define I2C_M_REV_DIR_ADDR 0x2000
#define I2C_M_NOSTART 0x4000
#define I2C_M_STOP 0x8000
#define I2C_FUNC_I2C 0x00000001
#define I2C_FUNC_10BIT_ADDR 0x00000002
#define I2C_FUNC_SMBUS_QUICK 0x00010000
#define I2C_FUNC_SMBUS_EMUL 0x0eff0008
#define I2C_NAME_SIZE 20
#define I2C_CLASS_DDC (1 << 3)
#define I2C_CLIENT_END 0xfffeU
struct i2c_msg {
	u16 addr;
	u16 flags;
	u16 len;
	u8 *buf;
};
struct i2c_adapter;
struct i2c_algorithm {
	int (*master_xfer)(struct i2c_adapter *, struct i2c_msg *, int);
	int (*xfer)(struct i2c_adapter *, struct i2c_msg *, int);
	int (*smbus_xfer)(struct i2c_adapter *, u16, unsigned short, char, u8, int, void *);
	u32 (*functionality)(struct i2c_adapter *);
};
struct i2c_adapter {
	struct module *owner;
	unsigned int class;
	const struct i2c_algorithm *algo;
	void *algo_data;
	int timeout;
	int retries;
	struct device dev;
	int nr;
	char name[48];
	struct mutex bus_lock;
	struct list_head head;		/* on the shim's adapter list */
};
struct i2c_board_info {
	char type[I2C_NAME_SIZE];
	unsigned short flags;
	unsigned short addr;
	void *platform_data;
	int irq;
};
#define I2C_BOARD_INFO(t, a) .type = t, .addr = (a)
struct i2c_client {
	unsigned short flags;
	unsigned short addr;
	char name[I2C_NAME_SIZE];
	struct i2c_adapter *adapter;
	struct device dev;
	int irq;
};
struct i2c_driver;
static inline void *i2c_get_adapdata(const struct i2c_adapter *a) { return a->dev.driver_data; }
static inline void i2c_set_adapdata(struct i2c_adapter *a, void *d) { a->dev.driver_data = d; }
int i2c_add_adapter(struct i2c_adapter *a);
void i2c_del_adapter(struct i2c_adapter *a);
int i2c_transfer(struct i2c_adapter *a, struct i2c_msg *msgs, int num);
int __i2c_transfer(struct i2c_adapter *a, struct i2c_msg *msgs, int num);
/* no client drivers exist in the shim: creating one fails (nvkm then treats the chip as absent) */
struct i2c_client *i2c_new_client_device(struct i2c_adapter *a, const struct i2c_board_info *info);
void i2c_unregister_device(struct i2c_client *c);
static inline int i2c_check_functionality(struct i2c_adapter *a, u32 f)
{ return a->algo && a->algo->functionality ? (a->algo->functionality(a) & f) == f : 0; }
static inline void i2c_lock_bus(struct i2c_adapter *a, unsigned int flags) { (void)flags; mutex_lock(&a->bus_lock); }
static inline void i2c_unlock_bus(struct i2c_adapter *a, unsigned int flags) { (void)flags; mutex_unlock(&a->bus_lock); }
#define I2C_LOCK_ROOT_ADAPTER 1
#define I2C_LOCK_SEGMENT 2
#endif
