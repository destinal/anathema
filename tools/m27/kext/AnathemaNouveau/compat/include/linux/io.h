/* SPDX-License-Identifier: MIT */
/* MMIO. In the kext a register access is one volatile load or store (x86 keeps uncached accesses in order; the
 * compiler barrier keeps the compiler from moving memory accesses across it). In the host tests (ANV_HOST) every
 * access goes through lk_host_mmio_*, which tests/host routes to the fake GPU and logs. ioremap maps with
 * mk_map_phys. */
#ifndef ANV_LINUX_IO_H
#define ANV_LINUX_IO_H
#include <linux/types.h>
#include <linux/compiler.h>
#include <linux/byteorder.h>
#include <mk.h>

#ifdef ANV_HOST
u64 lk_host_mmio_rd(const volatile void *addr, int width);
void lk_host_mmio_wr(volatile void *addr, u64 val, int width);
#define __ANV_RD(t, w, a) ((t)lk_host_mmio_rd((a), (w)))
#define __ANV_WR(t, w, a, v) lk_host_mmio_wr((a), (u64)(t)(v), (w))
#else
#define __ANV_RD(t, w, a) ({ t __v; barrier(); __v = *(const volatile t *)(a); barrier(); __v; })
#define __ANV_WR(t, w, a, v) do { barrier(); *(volatile t *)(a) = (v); barrier(); } while (0)
#endif

static inline u8 ioread8(const volatile void __iomem *a) { return __ANV_RD(u8, 1, a); }
static inline u16 ioread16(const volatile void __iomem *a) { return __ANV_RD(u16, 2, a); }
static inline u32 ioread32(const volatile void __iomem *a) { return __ANV_RD(u32, 4, a); }
static inline u64 ioread64(const volatile void __iomem *a) { return __ANV_RD(u64, 8, a); }
static inline void iowrite8(u8 v, volatile void __iomem *a) { __ANV_WR(u8, 1, a, v); }
static inline void iowrite16(u16 v, volatile void __iomem *a) { __ANV_WR(u16, 2, a, v); }
static inline void iowrite32(u32 v, volatile void __iomem *a) { __ANV_WR(u32, 4, a, v); }
static inline void iowrite64(u64 v, volatile void __iomem *a) { __ANV_WR(u64, 8, a, v); }
static inline u16 ioread16be(const volatile void __iomem *a) { return swab16(ioread16(a)); }
static inline u32 ioread32be(const volatile void __iomem *a) { return swab32(ioread32(a)); }
static inline void iowrite16be(u16 v, volatile void __iomem *a) { iowrite16(swab16(v), a); }
static inline void iowrite32be(u32 v, volatile void __iomem *a) { iowrite32(swab32(v), a); }
#define readb(a) ioread8(a)
#define readw(a) ioread16(a)
#define readl(a) ioread32(a)
#define readq(a) ioread64(a)
#define writeb(v, a) iowrite8((v), (a))
#define writew(v, a) iowrite16((v), (a))
#define writel(v, a) iowrite32((v), (a))
#define writeq(v, a) iowrite64((v), (a))
#define readl_relaxed readl
#define writel_relaxed writel
#define mmiowb() barrier()

void lk_memcpy_fromio(void *d, const volatile void __iomem *s, size_t n);
void lk_memcpy_toio(volatile void __iomem *d, const void *s, size_t n);
void lk_memset_io(volatile void __iomem *d, int c, size_t n);
#define memcpy_fromio lk_memcpy_fromio
#define memcpy_toio lk_memcpy_toio
#define memset_io lk_memset_io

static inline void __iomem *ioremap(phys_addr_t p, size_t n) { return mk_map_phys(p, n, MK_CACHE_UNCACHED); }
static inline void __iomem *ioremap_uc(phys_addr_t p, size_t n) { return mk_map_phys(p, n, MK_CACHE_UNCACHED); }
static inline void __iomem *ioremap_wc(phys_addr_t p, size_t n) { return mk_map_phys(p, n, MK_CACHE_WC); }
static inline void __iomem *ioremap_cache(phys_addr_t p, size_t n) { return mk_map_phys(p, n, MK_CACHE_DEFAULT); }
static inline void iounmap(volatile void __iomem *va) { if (va) mk_unmap((void *)va); }
/* write-combining ranges are set per mapping (mk_map_phys) on macOS: nothing to reserve */
static inline int arch_phys_wc_add(unsigned long base, unsigned long size) { (void)base; (void)size; return 0; }
static inline void arch_phys_wc_del(int h) { (void)h; }
static inline int arch_io_reserve_memtype_wc(resource_size_t b, resource_size_t s) { (void)b; (void)s; return 0; }
static inline void arch_io_free_memtype_wc(resource_size_t b, resource_size_t s) { (void)b; (void)s; }
#endif
