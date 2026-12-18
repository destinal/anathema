/* SPDX-License-Identifier: MIT */
#ifndef ANV_LINUX_CONTAINER_OF_H
#define ANV_LINUX_CONTAINER_OF_H
#include <linux/types.h>
#define container_of(ptr, type, member) ({ void *__mptr = (void *)(ptr); ((type *)((char *)__mptr - offsetof(type, member))); })
#define container_of_const(ptr, type, member) container_of(ptr, type, member)
#endif
