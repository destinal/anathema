/* SPDX-License-Identifier: MIT */
/* Block copies to and from MMIO: 32-bit accesses where both sides allow it, bytes otherwise. */
#include <linux/kernel.h>
#include <linux/io.h>

void lk_memcpy_fromio(void *d, const volatile void __iomem *s, size_t n)
{
	u8 *dp = d;
	const volatile u8 *sp = s;
	while (n && ((uintptr_t)sp & 3)) {
		*dp++ = ioread8(sp++);
		n--;
	}
	for (; n >= 4; n -= 4, dp += 4, sp += 4) {
		u32 v = ioread32(sp);
		mk_memcpy(dp, &v, 4);
	}
	while (n--)
		*dp++ = ioread8(sp++);
}

void lk_memcpy_toio(volatile void __iomem *d, const void *s, size_t n)
{
	volatile u8 *dp = d;
	const u8 *sp = s;
	while (n && ((uintptr_t)dp & 3)) {
		iowrite8(*sp++, dp++);
		n--;
	}
	for (; n >= 4; n -= 4, dp += 4, sp += 4) {
		u32 v;
		mk_memcpy(&v, sp, 4);
		iowrite32(v, dp);
	}
	while (n--)
		iowrite8(*sp++, dp++);
}

void lk_memset_io(volatile void __iomem *d, int c, size_t n)
{
	volatile u8 *dp = d;
	u32 v = (u8)c * 0x01010101u;
	while (n && ((uintptr_t)dp & 3)) {
		iowrite8((u8)c, dp++);
		n--;
	}
	for (; n >= 4; n -= 4, dp += 4)
		iowrite32(v, dp);
	while (n--)
		iowrite8((u8)c, dp++);
}
