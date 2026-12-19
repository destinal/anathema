/* SPDX-License-Identifier: MIT */
/* MMIO for nvkm: the bounds-checked register accessors and the mapping table they check against (linux/io.h), and
 * block copies to and from MMIO (32-bit accesses where both sides allow it, bytes otherwise). */
#include <linux/kernel.h>
#include <linux/io.h>
#include <linux/errno.h>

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

/* ---- bounds-checked MMIO (see linux/io.h) --------------------------------------------------------------------
 * A table of the live mappings. Readers take no lock: a slot is published by storing its end after its base and
 * retired by clearing its end first, so a reader racing an ioremap/iounmap can only miss a mapping nobody may use
 * yet or any more. Writers (ioremap, iounmap: rare, never in interrupt handlers) serialise on a spin flag. nv50
 * instmem maps each instance object separately, hence the size; a full table fails the ioremap (nvkm then takes
 * its slow path). Lookups try BAR0 (the mapping with a read filter) and the last hit before scanning. */
#define LK_IOMAP_MAX 4096
struct lk_iomap {
	uintptr_t base, end;		/* end == 0: free */
	lk_io_rd_filter *filter;
};
static struct lk_iomap lk_iomaps[LK_IOMAP_MAX];
static int lk_iomap_top;		/* slots in use are below this */
static int lk_iomap_hint, lk_iomap_pri = -1;
static int lk_iomap_lock;
static u64 lk_io_nrefused;

static void lk_iomap_take(void)
{
	while (__atomic_exchange_n(&lk_iomap_lock, 1, __ATOMIC_ACQUIRE))
		;
}
static void lk_iomap_drop(void) { __atomic_store_n(&lk_iomap_lock, 0, __ATOMIC_RELEASE); }

static inline int lk_iomap_has(int i, uintptr_t a, int width)
{
	uintptr_t end = __atomic_load_n(&lk_iomaps[i].end, __ATOMIC_ACQUIRE);
	return end && a >= lk_iomaps[i].base && a + width <= end && a + width > a;
}

static int lk_iomap_find(uintptr_t a, int width)
{
	int i, top;
	if ((i = __atomic_load_n(&lk_iomap_pri, __ATOMIC_RELAXED)) >= 0 && lk_iomap_has(i, a, width))
		return i;
	if (lk_iomap_has((i = __atomic_load_n(&lk_iomap_hint, __ATOMIC_RELAXED)), a, width))
		return i;
	top = __atomic_load_n(&lk_iomap_top, __ATOMIC_ACQUIRE);
	for (i = 0; i < top; i++)
		if (lk_iomap_has(i, a, width)) {
			__atomic_store_n(&lk_iomap_hint, i, __ATOMIC_RELAXED);
			return i;
		}
	return -1;
}

void __iomem *lk_ioremap(phys_addr_t p, size_t n, int cache)
{
	void *va;
	int i;
	if (!n || !(va = mk_map_phys(p, n, cache)))
		return NULL;
	lk_iomap_take();
	for (i = 0; i < LK_IOMAP_MAX && __atomic_load_n(&lk_iomaps[i].end, __ATOMIC_RELAXED); i++)
		;
	if (i == LK_IOMAP_MAX) {
		lk_iomap_drop();
		mk_unmap(va);
		mk_log("mmio: more than %d live mappings; ioremap of %#llx+%#zx refused", LK_IOMAP_MAX,
		       (unsigned long long)p, n);
		return NULL;
	}
	lk_iomaps[i].base = (uintptr_t)va;
	lk_iomaps[i].filter = NULL;
	__atomic_store_n(&lk_iomaps[i].end, (uintptr_t)va + n, __ATOMIC_RELEASE);
	if (i >= lk_iomap_top)
		__atomic_store_n(&lk_iomap_top, i + 1, __ATOMIC_RELEASE);
	lk_iomap_drop();
	return va;
}

void lk_iounmap(volatile void __iomem *va)
{
	int i;
	if (!va)
		return;
	lk_iomap_take();
	for (i = 0; i < lk_iomap_top; i++)
		if (lk_iomaps[i].end && lk_iomaps[i].base == (uintptr_t)va) {
			__atomic_store_n(&lk_iomaps[i].end, 0, __ATOMIC_RELEASE);
			lk_iomaps[i].filter = NULL;
			if (lk_iomap_pri == i)
				__atomic_store_n(&lk_iomap_pri, -1, __ATOMIC_RELAXED);
			break;
		}
	lk_iomap_drop();
	mk_unmap((void *)va);
}

int lk_io_set_rd_filter(volatile void __iomem *base, lk_io_rd_filter *filter)
{
	int i, ret = -ENOENT;
	lk_iomap_take();
	for (i = 0; i < lk_iomap_top; i++)
		if (lk_iomaps[i].end && lk_iomaps[i].base == (uintptr_t)base) {
			lk_iomaps[i].filter = filter;
			__atomic_store_n(&lk_iomap_pri, filter ? i : -1, __ATOMIC_RELAXED);
			ret = 0;
			break;
		}
	lk_iomap_drop();
	return ret;
}

u64 lk_io_refused(void) { return __atomic_load_n(&lk_io_nrefused, __ATOMIC_RELAXED); }

/* The first 16 refusals are reported, then every 4096th. The caller is given as a raw address and relative to
 * this function, so it can be found in the linked binary's symbol table without knowing where the kext loaded. */
static noinline void lk_io_refuse(uintptr_t a, int width, int write, void *caller)
{
	u64 n = __atomic_add_fetch(&lk_io_nrefused, 1, __ATOMIC_RELAXED);
	int i, near = -1;
	if (n > 16 && (n & 4095))
		return;
	/* the mapping the address was most likely computed from: the nearest one below it, within 4 GiB (nvkm's
	 * register offsets are 32-bit) */
	for (i = 0; i < lk_iomap_top; i++)
		if (lk_iomaps[i].end && lk_iomaps[i].base <= a && a - lk_iomaps[i].base < (1ULL << 32) &&
		    (near < 0 || lk_iomaps[i].base > lk_iomaps[near].base))
			near = i;
	if (near >= 0)
		mk_log("mmio: refused %s%d at mapping %p + %#llx (mapping size %#llx), caller %p (lk_io_rd%+lld)%s",
		       write ? "write" : "read", width * 8, (void *)lk_iomaps[near].base,
		       (unsigned long long)(a - lk_iomaps[near].base),
		       (unsigned long long)(lk_iomaps[near].end - lk_iomaps[near].base), caller,
		       (long long)((char *)caller - (char *)lk_io_rd), n > 16 ? " (rate-limited)" : "");
	else
		mk_log("mmio: refused %s%d at %p (no mapping), caller %p (lk_io_rd%+lld)%s", write ? "write" : "read",
		       width * 8, (void *)a, caller, (long long)((char *)caller - (char *)lk_io_rd),
		       n > 16 ? " (rate-limited)" : "");
}

u64 lk_io_rd(const volatile void __iomem *a, int width)
{
	int i = lk_iomap_find((uintptr_t)a, width);
	u64 v;
	if (unlikely(i < 0)) {
		lk_io_refuse((uintptr_t)a, width, 0, __builtin_return_address(0));
		return width == 8 ? ~0ULL : (1ULL << (width * 8)) - 1;
	}
#ifdef ANV_HOST
	v = lk_host_mmio_rd(a, width);
#else
	barrier();
	switch (width) {
	case 1: v = *(const volatile u8 *)a; break;
	case 2: v = *(const volatile u16 *)a; break;
	case 4: v = *(const volatile u32 *)a; break;
	default: v = *(const volatile u64 *)a; break;
	}
	barrier();
#endif
	if (unlikely(lk_iomaps[i].filter) && width == 4)
		v = lk_iomaps[i].filter((u32)((uintptr_t)a - lk_iomaps[i].base), (u32)v);
	return v;
}

void lk_io_wr(volatile void __iomem *a, u64 v, int width)
{
	if (unlikely(lk_iomap_find((uintptr_t)a, width) < 0)) {
		lk_io_refuse((uintptr_t)a, width, 1, __builtin_return_address(0));
		return;
	}
#ifdef ANV_HOST
	lk_host_mmio_wr(a, v, width);
#else
	barrier();
	switch (width) {
	case 1: *(volatile u8 *)a = (u8)v; break;
	case 2: *(volatile u16 *)a = (u16)v; break;
	case 4: *(volatile u32 *)a = (u32)v; break;
	default: *(volatile u64 *)a = v; break;
	}
	barrier();
#endif
}
