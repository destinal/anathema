/* SPDX-License-Identifier: MIT */
/* struct device: just what nvkm uses: a name for log lines, the DMA address width, and the PCI function. */
#ifndef ANV_LINUX_DEVICE_H
#define ANV_LINUX_DEVICE_H
#include <linux/types.h>
#include <linux/kernel.h>
#include <linux/list.h>
#include <linux/kref.h>
#include <linux/mutex.h>
#include <mk.h>
struct device_driver { const char *name; };
struct device {
	const char *init_name;
	struct device *parent;
	u64 dma_mask_store;
	u64 *dma_mask;
	u64 coherent_dma_mask;
	void *driver_data;
	void *platform_data;
	struct device_driver *driver;
	void *of_node;
	void *iommu_group;
	mk_pci *mk;		/* the PCI function for DMA/irq; NULL for none */
	char name[32];
};
static inline const char *dev_name(const struct device *d) { return d ? d->name : "(nodev)"; }
static inline void *dev_get_drvdata(const struct device *d) { return d->driver_data; }
static inline void dev_set_drvdata(struct device *d, void *p) { d->driver_data = p; }
static inline int dev_to_node(struct device *d) { (void)d; return -1; }
#define get_device(d) (d)
#define put_device(d) do { } while (0)

int lk_dev_printk(const char *level, const struct device *dev, const char *fmt, ...) __printf(3, 4);
#define dev_emerg(d, f, ...) lk_dev_printk(KERN_EMERG, (d), f, ##__VA_ARGS__)
#define dev_crit(d, f, ...) lk_dev_printk(KERN_CRIT, (d), f, ##__VA_ARGS__)
#define dev_alert(d, f, ...) lk_dev_printk(KERN_ALERT, (d), f, ##__VA_ARGS__)
#define dev_err(d, f, ...) lk_dev_printk(KERN_ERR, (d), f, ##__VA_ARGS__)
#define dev_warn(d, f, ...) lk_dev_printk(KERN_WARNING, (d), f, ##__VA_ARGS__)
#define dev_notice(d, f, ...) lk_dev_printk(KERN_NOTICE, (d), f, ##__VA_ARGS__)
#define dev_info(d, f, ...) lk_dev_printk(KERN_INFO, (d), f, ##__VA_ARGS__)
#define dev_dbg(d, f, ...) lk_dev_printk(KERN_DEBUG, (d), f, ##__VA_ARGS__)
#define dev_printk(l, d, f, ...) lk_dev_printk(l, (d), f, ##__VA_ARGS__)
#define dev_err_once dev_err
#define dev_warn_once dev_warn
#define dev_info_once dev_info
#define dev_err_ratelimited dev_err
#define dev_warn_ratelimited dev_warn
#define dev_info_ratelimited dev_info
#define dev_dbg_ratelimited dev_dbg
#define dev_WARN(d, f, ...) lk_warn_fmt(__FILE__, __LINE__, f, ##__VA_ARGS__)
#define dev_WARN_ONCE(d, c, f, ...) WARN_ONCE(c, f, ##__VA_ARGS__)
#define dev_err_probe(d, err, f, ...) ({ dev_err(d, f, ##__VA_ARGS__); (err); })
#endif
