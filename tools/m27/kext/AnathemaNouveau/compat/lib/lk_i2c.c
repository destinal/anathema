/* SPDX-License-Identifier: MIT */
/* The I2C core: adapters serialise transfers with their bus lock and pass them to their algorithm. */
#include <linux/kernel.h>
#include <linux/i2c.h>
#include <linux/i2c-algo-bit.h>
#include <linux/jiffies.h>

static LIST_HEAD(lk_i2c_adapters);
static DEFINE_MUTEX(lk_i2c_mutex);
static int lk_i2c_next_nr;

int i2c_add_adapter(struct i2c_adapter *a)
{
	mutex_init(&a->bus_lock);
	if (!a->timeout)
		a->timeout = HZ;
	mutex_lock(&lk_i2c_mutex);
	a->nr = lk_i2c_next_nr++;
	list_add_tail(&a->head, &lk_i2c_adapters);
	mutex_unlock(&lk_i2c_mutex);
	lk_snprintf(a->dev.name, sizeof(a->dev.name), "i2c-%d", a->nr);
	return 0;
}

void i2c_del_adapter(struct i2c_adapter *a)
{
	mutex_lock(&lk_i2c_mutex);
	list_del_init(&a->head);
	mutex_unlock(&lk_i2c_mutex);
}

int __i2c_transfer(struct i2c_adapter *a, struct i2c_msg *msgs, int num)
{
	int (*xfer)(struct i2c_adapter *, struct i2c_msg *, int);
	int ret = -EAGAIN, tries;
	if (!a->algo)
		return -EOPNOTSUPP;
	xfer = a->algo->master_xfer ? a->algo->master_xfer : a->algo->xfer;
	if (!xfer)
		return -EOPNOTSUPP;
	for (tries = 0; tries <= a->retries; tries++) {
		ret = xfer(a, msgs, num);
		if (ret != -EAGAIN)
			break;
	}
	return ret;
}

int i2c_transfer(struct i2c_adapter *a, struct i2c_msg *msgs, int num)
{
	int ret;
	mutex_lock(&a->bus_lock);
	ret = __i2c_transfer(a, msgs, num);
	mutex_unlock(&a->bus_lock);
	return ret;
}

struct i2c_client *i2c_new_client_device(struct i2c_adapter *a, const struct i2c_board_info *info)
{
	(void)a; (void)info;
	return ERR_PTR(-ENODEV);
}

void i2c_unregister_device(struct i2c_client *c)
{
	(void)c;
}

static int lk_i2c_bit_xfer(struct i2c_adapter *a, struct i2c_msg *m, int n)
{
	(void)a; (void)m; (void)n;
	return -ENODEV;
}
const struct i2c_algorithm i2c_bit_algo = { .master_xfer = lk_i2c_bit_xfer };
