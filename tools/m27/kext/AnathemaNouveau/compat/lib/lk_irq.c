/* SPDX-License-Identifier: MIT */
/* request_irq on mk_irq_attach. Irq numbers are small indices into this table, handed out per pci_dev. */
#include <linux/kernel.h>
#include <linux/interrupt.h>
#include <linux/pci.h>

#define LK_IRQS 8
static struct lk_irq {
	struct pci_dev *pdev;
	irq_handler_t handler;
	void *dev;
	bool attached;
} lk_irqs[LK_IRQS];
static DEFINE_MUTEX(lk_irq_mutex);

/* irq n is lk_irqs[n - 1]: 0 stays invalid, as in Linux */
int lk_irq_number(struct pci_dev *p)
{
	int i, irq = -ENOSPC;
	mutex_lock(&lk_irq_mutex);
	for (i = 0; i < LK_IRQS; i++) {
		if (lk_irqs[i].pdev == p) {
			irq = i + 1;
			break;
		}
	}
	for (i = 0; irq < 0 && i < LK_IRQS; i++) {
		if (!lk_irqs[i].pdev) {
			lk_irqs[i].pdev = p;
			irq = i + 1;
		}
	}
	mutex_unlock(&lk_irq_mutex);
	return irq;
}

static int lk_irq_tramp(void *arg)
{
	struct lk_irq *e = arg;
	irq_handler_t h = READ_ONCE(e->handler);
	return h && h((int)(e - lk_irqs) + 1, e->dev) != IRQ_NONE;
}

int lk_request_irq(unsigned int irq, irq_handler_t h, unsigned long flags, const char *name, void *dev)
{
	struct lk_irq *e;
	int ret;
	(void)flags; (void)name;
	if (irq < 1 || irq > LK_IRQS || !lk_irqs[irq - 1].pdev)
		return -EINVAL;
	e = &lk_irqs[irq - 1];
	mutex_lock(&lk_irq_mutex);
	if (e->handler) {
		mutex_unlock(&lk_irq_mutex);
		return -EBUSY;
	}
	e->dev = dev;
	WRITE_ONCE(e->handler, h);
	ret = mk_irq_attach(e->pdev->mk, lk_irq_tramp, e);
	if (ret) {
		e->handler = NULL;
		ret = -EIO;
	} else {
		e->attached = true;
	}
	mutex_unlock(&lk_irq_mutex);
	return ret;
}

void lk_free_irq(unsigned int irq, void *dev)
{
	struct lk_irq *e;
	(void)dev;
	if (irq < 1 || irq > LK_IRQS)
		return;
	e = &lk_irqs[irq - 1];
	mutex_lock(&lk_irq_mutex);
	if (e->attached)
		mk_irq_detach(e->pdev->mk);
	e->attached = false;
	WRITE_ONCE(e->handler, NULL);
	e->pdev = NULL;
	mutex_unlock(&lk_irq_mutex);
}

int lk_irq_dispatch(unsigned int irq)
{
	if (irq < 1 || irq > LK_IRQS)
		return 0;
	return lk_irq_tramp(&lk_irqs[irq - 1]);
}
