/* SPDX-License-Identifier: MIT */
#ifndef ANV_LINUX_MODULE_H
#define ANV_LINUX_MODULE_H
/* Linux's module.h pulls in most of the core API; nvkm relies on that through nvif/os.h, so this does too. */
#include <linux/kernel.h>
#include <linux/list.h>
#include <linux/slab.h>
#include <linux/mutex.h>
#include <linux/spinlock.h>
#include <linux/rwsem.h>
#include <linux/wait.h>
#include <linux/completion.h>
#include <linux/workqueue.h>
#include <linux/ktime.h>
#include <linux/delay.h>
#include <linux/jiffies.h>
#include <linux/kref.h>
#include <linux/refcount.h>
#include <linux/rbtree.h>
#include <linux/mm.h>
#include <linux/vmalloc.h>
#include <linux/io.h>
#include <linux/firmware.h>
#include <linux/interrupt.h>
#include <linux/bitmap.h>
#include <linux/bitfield.h>
#include <linux/unaligned.h>
#include <linux/sizes.h>
#include <linux/notifier.h>
#include <linux/idr.h>
/* modules: nvkm is linked into the kext, so these declare nothing */
#define THIS_MODULE ((void *)0)
#define MODULE_LICENSE(x)
#define MODULE_AUTHOR(x)
#define MODULE_DESCRIPTION(x)
#define MODULE_FIRMWARE(x)
#define MODULE_PARM_DESC(a, b)
#define MODULE_DEVICE_TABLE(a, b)
#define MODULE_ALIAS(x)
#define EXPORT_SYMBOL(x)
#define EXPORT_SYMBOL_GPL(x)
#define module_param(a, b, c)
#define module_param_named(a, b, c, d)
#define module_init(x)
#define module_exit(x)
struct module;
#endif
