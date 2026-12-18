/*
 * mk.h: the plain-C boundary between the OS-neutral driver code and the macOS kernel.
 *
 * Taken from NVClean (summythq/anathema, branch agent/nvclean, commit 4033433, tools/m27/kext/NVClean/src/mk.h, MIT),
 * which keeps NVIDIA's code and IOKit apart the same way. Here the code on the other side is nouveau's nvkm and
 * the Linux kernel API shim under it (compat/): it includes this header and never an Apple one. src/kext implements
 * it on IOKit and Mach; tests/host implements it on libc for the unit tests. Everything below the NVIDIA-specific
 * part of NVClean's header (firmware blobs, nvc_*) is left out; the additions for nouveau are at the end.
 * Meant to move into the shared GPU layer (docs/DESIGN.md, section 9) once NVClean and this driver both use it.
 *
 * SPDX-License-Identifier: MIT
 */
#ifndef ANV_MK_H
#define ANV_MK_H

#include <stdint.h>
#include <stddef.h>
#include <stdarg.h>

#ifdef __cplusplus
extern "C" {
#endif

/* ---- logging ------------------------------------------------------------------------------------------------- */
/* Every line goes to the kernel log with a timestamp since driver start. mk_console also prints it to the screen
 * console (seen with -v), for the short progress lines the person at the PC reads. */
void mk_log(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
void mk_vlog(const char *fmt, va_list ap);
void mk_console(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
int mk_vsnprintf(char *buf, size_t size, const char *fmt, va_list ap);
void mk_backtrace(void);
/* the boot argument value as a number, or def when absent */
uint64_t mk_boot_arg(const char *name, uint64_t def);
/* the boot argument as a string; 0 when absent */
int mk_boot_arg_str(const char *name, char *buf, size_t size);

/* ---- memory -------------------------------------------------------------------------------------------------- */
void *mk_alloc(size_t size);            /* zeroed, may block */
void mk_free(void *p, size_t size);
void *mk_memcpy(void *d, const void *s, size_t n);
void *mk_memmove(void *d, const void *s, size_t n);
void *mk_memset(void *d, int c, size_t n);
int mk_memcmp(const void *a, const void *b, size_t n);

/* Wired system memory the GPU reads and writes. contiguous: one physical range. cache: MK_CACHE_*. addr_bits: the
 * highest DMA address bit the device takes (32..64). The physical address of each 4 KiB page is in pages[]. */
enum { MK_CACHE_DEFAULT = 0, MK_CACHE_UNCACHED = 1, MK_CACHE_WC = 2 };
typedef struct mk_dma mk_dma;
mk_dma *mk_dma_alloc(uint64_t size, int contiguous, int cache, unsigned addr_bits);
void mk_dma_free(mk_dma *d);
void *mk_dma_va(mk_dma *d);
uint64_t mk_dma_page(mk_dma *d, uint64_t index);   /* physical address of 4 KiB page index */

/* Map a physical range (PCI window or RAM) into the kernel; mk_unmap with the same va. */
void *mk_map_phys(uint64_t phys, uint64_t size, int cache);
/* Map n 4 KiB pages at the given physical addresses into one contiguous kernel range; mk_unmap to undo. */
void *mk_map_pages(const uint64_t *phys, uint64_t n, int cache);
void mk_unmap(void *va);
/* The physical address behind a kernel virtual address that mk_map_phys returned (0 if unknown). */
uint64_t mk_mapped_phys(const void *va);

/* ---- time ---------------------------------------------------------------------------------------------------- */
uint64_t mk_now_ns(void);               /* monotonic */
void mk_wall_time(uint32_t *sec, uint32_t *usec);
/* Wait at least us microseconds. Sleeps (lets other threads run) unless the caller cannot block. */
void mk_delay_us(uint64_t us);
void mk_sleep_ms(uint32_t ms);
void mk_yield(void);
int mk_can_block(void);                 /* preemption and interrupts enabled */

/* ---- threads, locks ------------------------------------------------------------------------------------------ */
typedef void mk_thread_fn(void *arg);
int mk_thread_start(mk_thread_fn *fn, void *arg);   /* detached kernel thread; 0 on success */
uint64_t mk_thread_id(void);
uint32_t mk_cpu_number(void);
uint32_t mk_cpu_count(void);
/* The kernel stack is 16 KiB and the driver's calls nest deeply. mark fills the unused part of this thread's stack with a
 * pattern; low returns how many bytes never got used since (0: marked by another thread, or not at all). */
void mk_stack_mark(void);
uint32_t mk_stack_low(void);

typedef struct mk_mutex mk_mutex;       /* sleeping mutex */
mk_mutex *mk_mutex_alloc(void);
void mk_mutex_free(mk_mutex *m);
void mk_mutex_lock(mk_mutex *m);
int mk_mutex_trylock(mk_mutex *m);      /* 1 if taken */
void mk_mutex_unlock(mk_mutex *m);
/* sleep on ev with m held (released while asleep); 1 if woken, 0 on timeout (timeout_us 0: none) */
int mk_mutex_sleep(mk_mutex *m, void *ev, uint64_t timeout_us);
void mk_wakeup(void *ev, int all);

typedef struct mk_rwlock mk_rwlock;
mk_rwlock *mk_rw_alloc(void);
void mk_rw_free(mk_rwlock *l);
void mk_rw_read(mk_rwlock *l);
void mk_rw_write(mk_rwlock *l);
int mk_rw_try_read(mk_rwlock *l);
int mk_rw_try_write(mk_rwlock *l);
void mk_rw_unlock_read(mk_rwlock *l);
void mk_rw_unlock_write(mk_rwlock *l);

/* One-shot timer that runs fn(arg) on a thread after us microseconds. cancel does not wait for a callback that
 * already runs (callers may hold a lock the callback takes); free may be called from the callback itself. */
typedef struct mk_timer mk_timer;
mk_timer *mk_timer_alloc(mk_thread_fn *fn, void *arg);
void mk_timer_arm(mk_timer *t, uint64_t us);
int mk_timer_cancel(mk_timer *t);       /* 1 if it was pending and will not run */
void mk_timer_cancel_wait(mk_timer *t); /* also waits for a running callback; never from the callback itself */
void mk_timer_free(mk_timer *t);

/* ---- PCI ----------------------------------------------------------------------------------------------------- */
/* Handles are IOPCIDevice objects. mk_pci_find returns any PCI function by address (retained, mk_pci_put). */
typedef struct mk_pci mk_pci;
mk_pci *mk_pci_find(uint32_t domain, uint8_t bus, uint8_t dev, uint8_t fn);
void mk_pci_put(mk_pci *p);
/* width in bytes: 1, 2 or 4; off must be aligned to it */
uint32_t mk_pci_read(mk_pci *p, uint32_t off, int width);
void mk_pci_write(mk_pci *p, uint32_t off, uint32_t val, int width);

uint8_t mk_inb(uint16_t port);
uint16_t mk_inw(uint16_t port);
uint32_t mk_inl(uint16_t port);
void mk_outb(uint16_t port, uint8_t v);
void mk_outw(uint16_t port, uint16_t v);
void mk_outl(uint16_t port, uint32_t v);

/* ---- platform ------------------------------------------------------------------------------------------------ */
typedef struct {
    uint64_t base;      /* physical */
    uint32_t width, height, depth, pitch;
} mk_screen;
int mk_boot_screen(mk_screen *s);       /* the firmware framebuffer macOS booted with; 0 if none */
/* Stop everything that draws on the boot screen (kernel text and cursor, progress bar; a framebuffer open by
 * WindowServer waits), as Linux's console_lock does for RM. Counted: drawing resumes at the last release. Text printed
 * meanwhile still goes to the kernel log. From a thread that can block. */
void mk_screen_hold(void);
void mk_screen_release(void);
/* Drop every hold at once (the start's time limit); the releases still to come then do nothing. */
void mk_screen_force_release(void);
void mk_random(void *buf, size_t n);
void mk_os_version(uint32_t *major, uint32_t *minor, uint32_t *build);
/* The stage of the start, kept in the record that survives a reset (src/kext/persist.cpp). */
void mk_breadcrumb(const char *stage);

/* ---- trace: what the record shows after a hang --------------------------------------------------------------- */
/* One line per OS-layer call worth knowing about, with the time since the driver loaded, in a ring that a flusher
 * thread writes to the record every 250 ms while the GPU starts. A line with the same format as the one before it
 * replaces it and counts a repeat, and a line identical to one of the last four only counts there (polling loops
 * of several calls stay a few lines). mk_trace_error also keeps the line in a short list
 * of errors that the polling lines cannot push out. Never call from a primary interrupt. */
void mk_trace(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
void mk_trace_error(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
/* a line that is never merged with the one before (lists: windows, BARs) */
void mk_trace_all(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
/* 1 while a start is being watched (the console then gets a progress line every 2 s) */
void mk_trace_watch(int on);
/* Kept in the record's "pinned" section, which the trace cannot push out (BARs, windows, MCFG, state after start). */
void mk_trace_pin(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
void mk_trace_pin_error(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
/* 1: every new trace line is in the record before the thread that made it goes on (a writer thread writes it, so the
 * file system does not run on that thread's stack). 2: the drive has also been told to flush it (F_FULLFSYNC), so it
 * survives a reset. 0: the flusher alone. */
void mk_trace_sync(int on);

/* ---- additions for nouveau ------------------------------------------------------------------------------------ */
/* Firmware files, by the path nouveau asks for (e.g. "nvidia/gm204/acr/bl.bin"). The kext serves them from what the
 * build put in it; NULL when there is none. The data stays valid until mk_firmware_put. */
const void *mk_firmware_get(const char *name, uint64_t *size);
void mk_firmware_put(const void *data);
/* The GPU's interrupt: the kext calls the handler registered here on its interrupt thread (never in the primary
 * interrupt). 0 on success. */
typedef int mk_irq_fn(void *arg);       /* returns 1 if the GPU raised it */
int mk_irq_attach(mk_pci *p, mk_irq_fn *fn, void *arg);
void mk_irq_detach(mk_pci *p);

#ifdef __cplusplus
}
#endif
#endif
