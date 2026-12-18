/* SPDX-License-Identifier: MIT */
/* Unaligned little/big-endian loads and stores (x86 is little-endian and allows unaligned access; going through a
 * packed struct keeps the compiler from assuming alignment). */
#ifndef ANV_LINUX_UNALIGNED_H
#define ANV_LINUX_UNALIGNED_H
#include <linux/types.h>
#include <linux/byteorder.h>
#define __ANV_UNALIGNED(t) struct __attribute__((packed)) { t v; }
#define get_unaligned(p) (((const __ANV_UNALIGNED(__typeof__(*(p))) *)(p))->v)
#define put_unaligned(val, p) do { ((__ANV_UNALIGNED(__typeof__(*(p))) *)(p))->v = (val); } while (0)
static inline u16 get_unaligned_le16(const void *p) { return le16_to_cpu(get_unaligned((const u16 *)p)); }
static inline u32 get_unaligned_le32(const void *p) { return le32_to_cpu(get_unaligned((const u32 *)p)); }
static inline u64 get_unaligned_le64(const void *p) { return le64_to_cpu(get_unaligned((const u64 *)p)); }
static inline u16 get_unaligned_be16(const void *p) { return be16_to_cpu(get_unaligned((const u16 *)p)); }
static inline u32 get_unaligned_be32(const void *p) { return be32_to_cpu(get_unaligned((const u32 *)p)); }
static inline u64 get_unaligned_be64(const void *p) { return be64_to_cpu(get_unaligned((const u64 *)p)); }
static inline void put_unaligned_le16(u16 v, void *p) { put_unaligned(cpu_to_le16(v), (u16 *)p); }
static inline void put_unaligned_le32(u32 v, void *p) { put_unaligned(cpu_to_le32(v), (u32 *)p); }
static inline void put_unaligned_le64(u64 v, void *p) { put_unaligned(cpu_to_le64(v), (u64 *)p); }
static inline void put_unaligned_be16(u16 v, void *p) { put_unaligned(cpu_to_be16(v), (u16 *)p); }
static inline void put_unaligned_be32(u32 v, void *p) { put_unaligned(cpu_to_be32(v), (u32 *)p); }
static inline void put_unaligned_be64(u64 v, void *p) { put_unaligned(cpu_to_be64(v), (u64 *)p); }
#endif
