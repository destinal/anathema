/* SPDX-License-Identifier: MIT */
#ifndef ANV_LINUX_BITFIELD_H
#define ANV_LINUX_BITFIELD_H
#include <linux/bits.h>
#define __bf_shf(m) __builtin_ctzll(m)
#define FIELD_PREP(mask, val) ((__typeof__(mask))(((u64)(val) << __bf_shf(mask)) & (mask)))
#define FIELD_GET(mask, reg) ((__typeof__(mask))(((reg) & (mask)) >> __bf_shf(mask)))
#define FIELD_MAX(mask) ((__typeof__(mask))((mask) >> __bf_shf(mask)))
#define FIELD_FIT(mask, val) (!((((u64)(val)) << __bf_shf(mask)) & ~(u64)(mask)))
#endif
