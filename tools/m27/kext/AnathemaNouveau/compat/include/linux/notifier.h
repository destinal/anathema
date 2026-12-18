/* SPDX-License-Identifier: MIT */
#ifndef ANV_LINUX_NOTIFIER_H
#define ANV_LINUX_NOTIFIER_H
struct notifier_block {
	int (*notifier_call)(struct notifier_block *, unsigned long, void *);
	struct notifier_block *next;
	int priority;
};
#define NOTIFY_DONE 0x0000
#define NOTIFY_OK 0x0001
#define NOTIFY_BAD 0x8002
#endif
