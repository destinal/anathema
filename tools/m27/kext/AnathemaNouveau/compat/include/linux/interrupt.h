/* SPDX-License-Identifier: MIT */
/* request_irq: an irq number here is the one glue/anv.c gave the pci_dev (lk_irq_number); the handler then runs
 * from the kext's interrupt thread through mk_irq_attach. */
#ifndef ANV_LINUX_INTERRUPT_H
#define ANV_LINUX_INTERRUPT_H
#include <linux/types.h>
#include <linux/irqreturn.h>
#include <linux/spinlock.h>
#include <linux/workqueue.h>
struct pci_dev;
typedef irqreturn_t (*irq_handler_t)(int, void *);
#define IRQF_SHARED 0x80
#define IRQF_ONESHOT 0x2000
int lk_request_irq(unsigned int irq, irq_handler_t h, unsigned long flags, const char *name, void *dev);
void lk_free_irq(unsigned int irq, void *dev);
#define request_irq lk_request_irq
#define free_irq lk_free_irq
/* the irq number nvkm will ask for, for this PCI function (allocated once per pci_dev) */
int lk_irq_number(struct pci_dev *p);
/* run the handler registered on irq directly (anv_irq); 1 if it handled an interrupt */
int lk_irq_dispatch(unsigned int irq);
static inline void synchronize_irq(unsigned int irq) { (void)irq; }
static inline void disable_irq(unsigned int irq) { (void)irq; }
static inline void enable_irq(unsigned int irq) { (void)irq; }
#endif
