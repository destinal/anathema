/* SPDX-License-Identifier: MIT */
/*
 * Clean-room replacement for nvkm/subdev/mmu/vmm.h, which carries no licence notice upstream.
 * Written from its uses in the MIT files of upstream/ only, without reading the original.
 *
 * Derived from: subdev/mmu/vmm.c (page-table walker: nvkm_vmm_pt fields and refcount/flag bytes, desc and page
 * tables terminated by a zero bits/shift entry, desc_func callbacks and their call shapes, VMM_TRACE/VMM_DEBUG,
 * NVKM_VMM_PDE_* and NVKM_VMM_PFN_* tests, nvkm_vmm_in_managed_range, the functions it exports),
 * subdev/mmu/vmmgf100.c, vmmgk104.c, vmmgm200.c (positional desc and page initialisers, the nvkm_vmm_func members
 * they fill, VMM_WO064/VMM_FO064/VMM_SPAM and the VMM_MAP_ITER_* macros with their per-run PTE writers, the gf100/
 * gk104/gm200 functions and tables they share), subdev/mmu/gf100.c, gm200.c (vmm constructors placed in
 * nvkm_mmu_func.vmm.ctor), subdev/mmu/vmmgp100.c (NVKM_VMM_PFN_* bit uses, VMM_WO128/VMM_FO128),
 * subdev/mmu/vmmnv41.c, vmmnv44.c (VMM_WO032/VMM_FO032, VMM_MAP_ITER_DMA when kernel pages are not 4KiB),
 * subdev/mmu/vmmnv04.c (nv04_vmm_new_, nv04_vmm_new, nv04_vmm_valid signatures), engine/dma/usernv04.c (mmu->vmm->pd->pt[0]->memory).
 */
#ifndef ANV_CLEANROOM_NVKM_MMU_VMM_H
#define ANV_CLEANROOM_NVKM_MMU_VMM_H
#include <subdev/mmu/priv.h>
#include <core/memory.h>
#include <subdev/fb.h>	/* NVKM_RAM_MM_SHIFT for the VRAM map iterator */

struct nvkm_vmm_pt;

/*
 * Callback shapes. vmm.c hands every callback the hardware page table it is working on (struct nvkm_mmu_pt) and a
 * run of entries [ptei, ptei + ptes). Writers of real mappings also get the nvkm_vmm_map describing the backing
 * memory; vmm.c passes these through one function-pointer variable each (MAP_PTES / CLR_PTES in nvkm_vmm_iter).
 */
typedef void (*nvkm_vmm_pxe_func)(struct nvkm_vmm *, struct nvkm_mmu_pt *, u32 ptei, u32 ptes);
typedef void (*nvkm_vmm_pte_func)(struct nvkm_vmm *, struct nvkm_mmu_pt *, u32 ptei, u32 ptes,
				  struct nvkm_vmm_map *);

/*
 * Per-level operations (vmmgf100.c/vmmgk104.c/vmmgm200.c fill them with designated initialisers; vmm.c calls
 * them). invalid/unmap/sparse clear a run in one of three "not mapped" states; pde rewrites one directory entry
 * from the software tree; mem/dma/sgl/pfn map a run from the four kinds of backing nvkm_vmm_map can describe;
 * pfn_clear reports whether pfn_unmap has DMA mappings to undo.
 */
struct nvkm_vmm_desc_func {
	nvkm_vmm_pxe_func invalid;
	nvkm_vmm_pxe_func unmap;
	nvkm_vmm_pxe_func sparse;

	void (*pde)(struct nvkm_vmm *, struct nvkm_vmm_pt *pgd, u32 pdei);

	nvkm_vmm_pte_func mem;
	nvkm_vmm_pte_func dma;
	nvkm_vmm_pte_func sgl;

	nvkm_vmm_pte_func pfn;
	bool (*pfn_clear)(struct nvkm_vmm *, struct nvkm_mmu_pt *, u32 ptei, u32 ptes);
	nvkm_vmm_pxe_func pfn_unmap;
};

/*
 * Kinds of table level. vmm.c only needs PGD/PGT to sort below SPT/LPT ("desc->type > PGT" marks the levels
 * whose software table carries a per-entry state byte); SPT and LPT are the small- and large-page halves of a
 * dual page table that share one directory entry.
 */
enum nvkm_vmm_level {
	PGD,
	PGT,
	SPT,
	LPT,
};

/*
 * One level of a page-table layout, positional in vmmgf100.c and friends: { type, bits, size, align, func }.
 * bits is the number of virtual-address bits indexed at this level (a zero entry ends a layout); size is the
 * bytes per entry (vmm.c allocates size << bits); align goes to nvkm_mmu_ptc_get(). Arrays run from the leaf
 * level up to the top directory.
 */
struct nvkm_vmm_desc {
	enum nvkm_vmm_level type;
	u8 bits;
	u8 size;
	u32 align;
	const struct nvkm_vmm_desc_func *func;
};

extern const struct nvkm_vmm_desc_func gf100_vmm_pgt;
extern const struct nvkm_vmm_desc_func gf100_vmm_pgd;

extern const struct nvkm_vmm_desc gk104_vmm_desc_16_12[];
extern const struct nvkm_vmm_desc gk104_vmm_desc_16_16[];
extern const struct nvkm_vmm_desc gk104_vmm_desc_17_12[];
extern const struct nvkm_vmm_desc gk104_vmm_desc_17_17[];

extern const struct nvkm_vmm_desc gm200_vmm_desc_16_12[];
extern const struct nvkm_vmm_desc gm200_vmm_desc_16_16[];
extern const struct nvkm_vmm_desc gm200_vmm_desc_17_12[];
extern const struct nvkm_vmm_desc gm200_vmm_desc_17_17[];

/*
 * One supported page size, positional: { shift, desc, type }. A table of them sits inline in nvkm_vmm_func,
 * largest first, ended by a zero shift. type says what the size may be used for: vmm.c tests SPARSE, VRAM and
 * HOST, vmmgf100.c tests COMP. The four-letter names spell S(parse) V(RAM) H(ost) C(ompression), x = absent.
 */
#define NVKM_VMM_PAGE_SPARSE                                               0x01
#define NVKM_VMM_PAGE_VRAM                                                 0x02
#define NVKM_VMM_PAGE_HOST                                                 0x04
#define NVKM_VMM_PAGE_COMP                                                 0x08

#define NVKM_VMM_PAGE_Sxxx  (NVKM_VMM_PAGE_SPARSE)
#define NVKM_VMM_PAGE_xVxx  (NVKM_VMM_PAGE_VRAM)
#define NVKM_VMM_PAGE_xxHx  (NVKM_VMM_PAGE_HOST)
#define NVKM_VMM_PAGE_SxHx  (NVKM_VMM_PAGE_SPARSE | NVKM_VMM_PAGE_HOST)
#define NVKM_VMM_PAGE_xVHx  (NVKM_VMM_PAGE_VRAM | NVKM_VMM_PAGE_HOST)
#define NVKM_VMM_PAGE_SVHx  (NVKM_VMM_PAGE_SPARSE | NVKM_VMM_PAGE_xVHx)
#define NVKM_VMM_PAGE_xVxC  (NVKM_VMM_PAGE_VRAM | NVKM_VMM_PAGE_COMP)
#define NVKM_VMM_PAGE_SVxC  (NVKM_VMM_PAGE_SPARSE | NVKM_VMM_PAGE_xVxC)
#define NVKM_VMM_PAGE_xxHC  (NVKM_VMM_PAGE_HOST | NVKM_VMM_PAGE_COMP)
#define NVKM_VMM_PAGE_SxHC  (NVKM_VMM_PAGE_SPARSE | NVKM_VMM_PAGE_xxHC)

struct nvkm_vmm_page {
	u8 shift;
	const struct nvkm_vmm_desc *desc;
	u8 type;
};

/*
 * Per-chip address-space operations, filled by designated initialiser in vmmgf100.c, vmmgk104.c and
 * vmmgm200.c. page is an inline array: those files initialise it with a braced list, vmm.c walks it as a pointer
 * and indexes it with a vma's 3-bit page index (NVKM_VMA_PAGE_NONE, 7, is only ever used to form an address), so
 * seven sizes plus the terminator fit. page_block is the address-space granularity at which the page size may
 * change (0 when it can change per PTE).
 */
struct nvkm_vmm_func {
	int (*join)(struct nvkm_vmm *, struct nvkm_memory *inst);
	void (*part)(struct nvkm_vmm *, struct nvkm_memory *inst);

	int (*aper)(enum nvkm_memory_target);
	int (*valid)(struct nvkm_vmm *, void *argv, u32 argc, struct nvkm_vmm_map *);
	void (*flush)(struct nvkm_vmm *, int depth);
	void (*invalidate_pdb)(struct nvkm_vmm *, u64 addr);

	u64 page_block;
	const struct nvkm_vmm_page page[NVKM_VMA_PAGE_NONE + 1];
};

/*
 * Software shadow of one hardware table (vmm.c). pt[0]/pt[1] are the hardware tables (large/small halves of a
 * dual table; only pt[0] otherwise) and refs[] their reference counts; pde[] holds the child tables of a
 * directory; page is the shift of the page size it was created for; sparse marks a table created for a sparse
 * range. pte[] has one state byte per entry of an SPT/LPT level, sized at allocation time.
 */
struct nvkm_vmm_pt {
	struct nvkm_mmu_pt *pt[2];
	u32 refs[2];

	u8 page;
	bool sparse;

	struct nvkm_vmm_pt **pde;

	/*
	 * State byte per large-page entry: the low bits count the valid small-page entries below it (up to
	 * 1 << (LPT bits - SPT bits), 32 for the 128KiB/4KiB layout), then two flags.
	 */
#define NVKM_VMM_PTE_SPTES                                                 0x3f
#define NVKM_VMM_PTE_VALID                                                 0x40
#define NVKM_VMM_PTE_SPARSE                                                0x80
	u8 pte[];
};

/*
 * Directory slots hold a child pointer, NULL, or a marker for "sparse, no table yet" (vmm.c stores it, tests it
 * with SPARSED when it creates the child, and treats both NULL and the marker as INVALID). The marker is never
 * dereferenced.
 */
#define NVKM_VMM_PDE_SPARSE ((struct nvkm_vmm_pt *)(uintptr_t)~(uintptr_t)0)
#define NVKM_VMM_PDE_SPARSED(p) ((p) == NVKM_VMM_PDE_SPARSE)
#define NVKM_VMM_PDE_INVALID(p) (!(p) || NVKM_VMM_PDE_SPARSED(p))

/*
 * Entries of the u64 pfn[] array of nvkm_vmm_pfn_map(), one per page: flags in the bits below the 4KiB page
 * offset and the page's byte address above it. vmmgp100.c turns (pfn & ADDR) >> 4 into a VRAM PTE address and
 * pfn >> ADDR_SHIFT into a host page frame for pfn_to_page(); vmm.c writes NONE back for pages it failed on.
 */
#define NVKM_VMM_PFN_ADDR_SHIFT                                              12
#define NVKM_VMM_PFN_ADDR                                    (~0ULL << NVKM_VMM_PFN_ADDR_SHIFT)
#define NVKM_VMM_PFN_V                                                   0x0001ULL
#define NVKM_VMM_PFN_W                                                   0x0002ULL
#define NVKM_VMM_PFN_A                                                   0x0004ULL
#define NVKM_VMM_PFN_VRAM                                                0x0008ULL
#define NVKM_VMM_PFN_NONE                                                0x0000ULL

/* vmm.c */
int nvkm_vmm_new_(const struct nvkm_vmm_func *, struct nvkm_mmu *, u32 pd_header, bool managed, u64 addr,
		  u64 size, struct lock_class_key *, const char *name, struct nvkm_vmm **);
struct nvkm_vma *nvkm_vma_new(u64 addr, u64 size);
struct nvkm_vma *nvkm_vma_tail(struct nvkm_vma *, u64 tail);
struct nvkm_vma *nvkm_vmm_node_search(struct nvkm_vmm *, u64 addr);
struct nvkm_vma *nvkm_vmm_node_split(struct nvkm_vmm *, struct nvkm_vma *, u64 addr, u64 size);
int nvkm_vmm_get_locked(struct nvkm_vmm *, bool getref, bool mapref, bool sparse, u8 shift, u8 align, u64 size,
			struct nvkm_vma **);
void nvkm_vmm_put_locked(struct nvkm_vmm *, struct nvkm_vma *);
void nvkm_vmm_unmap_locked(struct nvkm_vmm *, struct nvkm_vma *, bool pfn);
void nvkm_vmm_unmap_region(struct nvkm_vmm *, struct nvkm_vma *);
int nvkm_vmm_pfn_map(struct nvkm_vmm *, u8 shift, u64 addr, u64 size, u64 *pfn);
int nvkm_vmm_pfn_unmap(struct nvkm_vmm *, u64 addr, u64 size);
int nvkm_vmm_raw_get(struct nvkm_vmm *, u64 addr, u64 size, u8 refd);
void nvkm_vmm_raw_put(struct nvkm_vmm *, u64 addr, u64 size, u8 refd);
void nvkm_vmm_raw_unmap(struct nvkm_vmm *, u64 addr, u64 size, bool sparse, u8 refd);
int nvkm_vmm_raw_sparse(struct nvkm_vmm *, u64 addr, u64 size, bool ref);

/* GSP-RM address spaces (vmm.c tears one down when vmm->rm.client.gsp is set); not built for GM20x. */
void r535_mmu_vaspace_del(struct nvkm_vmm *);

/*
 * True when [addr, addr + size) lies wholly inside one of the two client-managed ranges a managed address space
 * keeps around its NVKM-managed window (vmm->managed.p before it, vmm->managed.n after it; see nvkm_vmm_ctor).
 */
static inline bool
nvkm_vmm_in_managed_range(struct nvkm_vmm *vmm, u64 addr, u64 size)
{
	const u64 end = addr + size;

	if (end < addr)
		return false;
	if (vmm->managed.p.size &&
	    addr >= vmm->managed.p.addr && end <= vmm->managed.p.addr + vmm->managed.p.size)
		return true;
	if (vmm->managed.n.size &&
	    addr >= vmm->managed.n.addr && end <= vmm->managed.n.addr + vmm->managed.n.size)
		return true;
	return false;
}

/* vmmnv04.c: the common constructor (also consumes an empty argument block), the argument check reused by
 * other pre-Fermi layouts, and the NV04 address space itself. */
int nv04_vmm_valid(struct nvkm_vmm *, void *argv, u32 argc, struct nvkm_vmm_map *);
int nv04_vmm_new(struct nvkm_mmu *, bool managed, u64 addr, u64 size, void *argv, u32 argc,
		 struct lock_class_key *, const char *name, struct nvkm_vmm **);
int nv04_vmm_new_(const struct nvkm_vmm_func *, struct nvkm_mmu *, u32 pd_header, bool managed, u64 addr,
		  u64 size, void *argv, u32 argc, struct lock_class_key *, const char *name, struct nvkm_vmm **);

/* vmmgf100.c, shared with vmmgk104.c and vmmgm200.c */
void gf100_vmm_pgt_unmap(struct nvkm_vmm *, struct nvkm_mmu_pt *, u32 ptei, u32 ptes);
void gf100_vmm_pgt_mem(struct nvkm_vmm *, struct nvkm_mmu_pt *, u32 ptei, u32 ptes, struct nvkm_vmm_map *);
void gf100_vmm_pgt_dma(struct nvkm_vmm *, struct nvkm_mmu_pt *, u32 ptei, u32 ptes, struct nvkm_vmm_map *);
void gf100_vmm_pgt_sgl(struct nvkm_vmm *, struct nvkm_mmu_pt *, u32 ptei, u32 ptes, struct nvkm_vmm_map *);
void gf100_vmm_pgd_pde(struct nvkm_vmm *, struct nvkm_vmm_pt *pgd, u32 pdei);
int gf100_vmm_aper(enum nvkm_memory_target);
int gf100_vmm_valid(struct nvkm_vmm *, void *argv, u32 argc, struct nvkm_vmm_map *);
void gf100_vmm_flush(struct nvkm_vmm *, int depth);
void gf100_vmm_invalidate(struct nvkm_vmm *, u32 type);
void gf100_vmm_invalidate_pdb(struct nvkm_vmm *, u64 addr);
int gf100_vmm_join_(struct nvkm_vmm *, struct nvkm_memory *inst, u64 base);
int gf100_vmm_join(struct nvkm_vmm *, struct nvkm_memory *inst);
void gf100_vmm_part(struct nvkm_vmm *, struct nvkm_memory *inst);
int gf100_vmm_new_(const struct nvkm_vmm_func *func_16, const struct nvkm_vmm_func *func_17, struct nvkm_mmu *,
		   bool managed, u64 addr, u64 size, void *argv, u32 argc, struct lock_class_key *,
		   const char *name, struct nvkm_vmm **);
int gf100_vmm_new(struct nvkm_mmu *, bool managed, u64 addr, u64 size, void *argv, u32 argc,
		  struct lock_class_key *, const char *name, struct nvkm_vmm **);

/* vmmgk104.c */
void gk104_vmm_lpt_invalid(struct nvkm_vmm *, struct nvkm_mmu_pt *, u32 ptei, u32 ptes);
int gk104_vmm_new(struct nvkm_mmu *, bool managed, u64 addr, u64 size, void *argv, u32 argc,
		  struct lock_class_key *, const char *name, struct nvkm_vmm **);

/* vmmgm200.c */
int gm200_vmm_join_(struct nvkm_vmm *, struct nvkm_memory *inst, u64 base);
int gm200_vmm_join(struct nvkm_vmm *, struct nvkm_memory *inst);
int gm200_vmm_new_(const struct nvkm_vmm_func *func_16, const struct nvkm_vmm_func *func_17, struct nvkm_mmu *,
		   bool managed, u64 addr, u64 size, void *argv, u32 argc, struct lock_class_key *,
		   const char *name, struct nvkm_vmm **);
int gm200_vmm_new(struct nvkm_mmu *, bool managed, u64 addr, u64 size, void *argv, u32 argc,
		  struct lock_class_key *, const char *name, struct nvkm_vmm **);
int gm200_vmm_new_fixed(struct nvkm_mmu *, bool managed, u64 addr, u64 size, void *argv, u32 argc,
			struct lock_class_key *, const char *name, struct nvkm_vmm **);

/*
 * Logging against an address space (vmm.c, vmmgf100.c). The level is checked against vmm->debug, not the
 * subdev's: vmm.c zeroes vmm->debug to silence the probing in nvkm_vmm_map_choose(). Callers are inconsistent
 * about a trailing newline, so one is always added.
 */
#define VMM_PRINT(l,v,p,f,a...) do {                                                               \
	struct nvkm_vmm *_anv_vmm = (v);                                                           \
	if (CONFIG_NOUVEAU_DEBUG >= (l) && _anv_vmm->debug >= (l))                                 \
		nvkm_printk_(&_anv_vmm->mmu->subdev, NV_DBG_FATAL, p, "%s: "f"\n",                 \
			     _anv_vmm->name, ##a);                                                 \
} while (0)
#define VMM_DEBUG(v,f,a...) VMM_PRINT(NV_DBG_DEBUG, (v), info, f, ##a)
#define VMM_TRACE(v,f,a...) VMM_PRINT(NV_DBG_TRACE, (v), info, f, ##a)
#define VMM_SPAM(v,f,a...)  VMM_PRINT(NV_DBG_SPAM, (v), dbg, f, ##a)

/*
 * Entry writers (vmmgf100.c, vmmgk104.c, vmmgm200.c; 32- and 128-bit forms for vmmnv41.c/vmmnv44.c and
 * vmmgp100.c). Offsets are bytes within the page table, which may be a slice of a shared allocation starting at
 * pt->base. The fill forms take a count of entries; nvkm_fo32/nvkm_fo64 map the object themselves.
 */
#define VMM_WO032(pt,vmm,o,d) nvkm_wo32((pt)->memory, (pt)->base + (o), (d))
#define VMM_WO064(pt,vmm,o,d) nvkm_wo64((pt)->memory, (pt)->base + (o), (d))
#define VMM_WO128(pt,vmm,o,lo,hi) do {                                                             \
	struct nvkm_mmu_pt *_anv_pt = (pt);                                                        \
	const u32 _anv_o = (o);                                                                    \
	const u64 _anv_hi = (hi);                                                                  \
	VMM_WO064(_anv_pt, (vmm), _anv_o + 0, (lo));                                               \
	VMM_WO064(_anv_pt, (vmm), _anv_o + 8, _anv_hi);                                            \
} while (0)

#define VMM_FO032(pt,vmm,o,d,c) nvkm_fo32((pt)->memory, (pt)->base + (o), (d), (c))
#define VMM_FO064(pt,vmm,o,d,c) nvkm_fo64((pt)->memory, (pt)->base + (o), (d), (c))
#define VMM_FO128(pt,vmm,o,lo,hi,c) do {                                                           \
	struct nvkm_mmu_pt *_anv_pt = (pt);                                                        \
	const u64 _anv_lo = (lo), _anv_hi = (hi);                                                  \
	u32 _anv_o = (o), _anv_c = (c);                                                            \
	nvkm_kmap(_anv_pt->memory);                                                                \
	while (_anv_c--) {                                                                         \
		VMM_WO128(_anv_pt, (vmm), _anv_o, _anv_lo, _anv_hi);                               \
		_anv_o += 16;                                                                      \
	}                                                                                          \
	nvkm_done(_anv_pt->memory);                                                                \
} while (0)

/*
 * Map iterators (vmmgf100.c and the other vmm*.c pgt_mem/pgt_dma/pgt_sgl callbacks). The backing of a mapping is
 * a chain of physically contiguous chunks: VRAM nvkm_mm_node runs (map->mem, length in NVKM_RAM_MM_SHIFT units),
 * scatterlist segments (map->sgl), or one kernel page per map->dma[] element. vmm.c positions map->mem/map->sgl
 * on the chunk holding map->offset and leaves the remainder in map->off; for dma it has already stepped map->dma
 * and only the in-page part of map->off counts. The iterator hands the per-chip writer FN(vmm, pt, ptei, n, map,
 * addr) the longest run of n entries that is contiguous at addr, and carries chunk position over to the next
 * page table of the same mapping. A page larger than one chunk (big pages over 4KiB dma pages) is taken from its
 * first chunk's address: the pages behind it are expected to be contiguous.
 */
typedef void (*nvkm_vmm_pte_run_func)(struct nvkm_vmm *, struct nvkm_mmu_pt *, u32 ptei, u32 ptes,
				      struct nvkm_vmm_map *, u64 addr);

enum nvkm_vmm_map_src {
	NVKM_VMM_MAP_SRC_MEM,
	NVKM_VMM_MAP_SRC_SGL,
	NVKM_VMM_MAP_SRC_DMA,
};

static inline void
nvkm_vmm_map_chunk(struct nvkm_vmm_map *map, enum nvkm_vmm_map_src src, u64 *base, u64 *size, u64 *off)
{
	switch (src) {
	case NVKM_VMM_MAP_SRC_MEM:
		*base = (u64)map->mem->offset << NVKM_RAM_MM_SHIFT;
		*size = (u64)map->mem->length << NVKM_RAM_MM_SHIFT;
		*off = map->off;
		break;
	case NVKM_VMM_MAP_SRC_SGL:
		*base = sg_dma_address(map->sgl);
		*size = sg_dma_len(map->sgl);
		*off = map->off;
		break;
	case NVKM_VMM_MAP_SRC_DMA:
	default:
		*base = *map->dma;
		*size = PAGE_SIZE;
		*off = map->off & (PAGE_SIZE - 1);
		break;
	}
}

static inline void
nvkm_vmm_map_chunk_next(struct nvkm_vmm_map *map, enum nvkm_vmm_map_src src)
{
	switch (src) {
	case NVKM_VMM_MAP_SRC_MEM: map->mem = map->mem->next; break;
	case NVKM_VMM_MAP_SRC_SGL: map->sgl = sg_next(map->sgl); break;
	case NVKM_VMM_MAP_SRC_DMA:
	default:
		map->dma++;
		break;
	}
	map->off = 0;
}

/* Move the chunk position on by bytes, which may cross several chunks. */
static inline void
nvkm_vmm_map_advance(struct nvkm_vmm_map *map, enum nvkm_vmm_map_src src, u64 bytes)
{
	while (bytes) {
		u64 base, size, off, step;

		nvkm_vmm_map_chunk(map, src, &base, &size, &off);
		step = min_t(u64, bytes, size - off);
		bytes -= step;
		if (off + step == size)
			nvkm_vmm_map_chunk_next(map, src);
		else
			map->off = off + step;
	}
}

static inline void
nvkm_vmm_map_iter_run(struct nvkm_vmm *vmm, struct nvkm_mmu_pt *pt, u32 ptei, u32 ptes,
		      struct nvkm_vmm_map *map, enum nvkm_vmm_map_src src, nvkm_vmm_pte_run_func fn)
{
	const u8 shift = map->page->shift;

	nvkm_kmap(pt->memory);
	while (ptes) {
		u64 base, size, off, fit;
		u32 n;

		nvkm_vmm_map_chunk(map, src, &base, &size, &off);
		fit = (size - off) >> shift;
		n = fit ? (u32)min_t(u64, fit, ptes) : 1;

		VMM_SPAM(vmm, "MAP%d %08x %08x PTE(s) @ %016llx", (int)src, ptei, n, base + off);
		fn(vmm, pt, ptei, n, map, base + off);

		ptei += n;
		ptes -= n;
		nvkm_vmm_map_advance(map, src, (u64)n << shift);
	}
	nvkm_done(pt->memory);
}

#define VMM_MAP_ITER_MEM(vmm,pt,ptei,ptes,map,FN) \
	nvkm_vmm_map_iter_run((vmm), (pt), (ptei), (ptes), (map), NVKM_VMM_MAP_SRC_MEM, (FN))
#define VMM_MAP_ITER_SGL(vmm,pt,ptei,ptes,map,FN) \
	nvkm_vmm_map_iter_run((vmm), (pt), (ptei), (ptes), (map), NVKM_VMM_MAP_SRC_SGL, (FN))
#define VMM_MAP_ITER_DMA(vmm,pt,ptei,ptes,map,FN) \
	nvkm_vmm_map_iter_run((vmm), (pt), (ptei), (ptes), (map), NVKM_VMM_MAP_SRC_DMA, (FN))
#endif
