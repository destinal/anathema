/* SPDX-License-Identifier: MIT */
/* Spinlocks are the shim's sleeping lock (lk_sync.h); the irq variants do not touch interrupts, which nvkm never
 * runs in (its handler is on the kext's interrupt thread). flags is set to 0. */
#ifndef ANV_LINUX_SPINLOCK_H
#define ANV_LINUX_SPINLOCK_H
#include <linux/lk_sync.h>
#include <linux/lockdep.h>
#include <linux/atomic.h>
typedef struct lk_lock spinlock_t;
typedef struct lk_lock raw_spinlock_t;
typedef struct lk_rwlock rwlock_t;
#define __SPIN_LOCK_UNLOCKED(name) { 0 }
#define DEFINE_SPINLOCK(name) spinlock_t name = { 0 }
#define DEFINE_RAW_SPINLOCK(name) raw_spinlock_t name = { 0 }
#define spin_lock_init(l) ((l)->state = 0)
#define raw_spin_lock_init(l) ((l)->state = 0)
#define spin_lock(l) lk_lock(l)
#define spin_unlock(l) lk_unlock(l)
#define spin_trylock(l) lk_trylock(l)
#define spin_is_locked(l) lk_is_locked(l)
#define spin_lock_bh(l) lk_lock(l)
#define spin_unlock_bh(l) lk_unlock(l)
#define spin_lock_irq(l) lk_lock(l)
#define spin_unlock_irq(l) lk_unlock(l)
#define spin_lock_irqsave(l, f) do { (f) = 0; lk_lock(l); } while (0)
#define spin_unlock_irqrestore(l, f) do { (void)(f); lk_unlock(l); } while (0)
#define spin_lock_nested(l, s) lk_lock(l)
#define spin_lock_irqsave_nested(l, f, s) spin_lock_irqsave(l, f)
#define raw_spin_lock(l) lk_lock(l)
#define raw_spin_unlock(l) lk_unlock(l)
#define raw_spin_lock_irqsave(l, f) spin_lock_irqsave(l, f)
#define raw_spin_unlock_irqrestore(l, f) spin_unlock_irqrestore(l, f)
#define assert_spin_locked(l) do { (void)(l); } while (0)

#define DEFINE_RWLOCK(name) rwlock_t name = { 0, 0 }
#define rwlock_init(l) ((l)->state = 0, (l)->seq = 0)
#define read_lock(l) lk_read_lock(l)
#define read_unlock(l) lk_read_unlock(l)
#define write_lock(l) lk_write_lock(l)
#define write_unlock(l) lk_write_unlock(l)
#define read_lock_irqsave(l, f) do { (f) = 0; lk_read_lock(l); } while (0)
#define read_unlock_irqrestore(l, f) do { (void)(f); lk_read_unlock(l); } while (0)
#define write_lock_irqsave(l, f) do { (f) = 0; lk_write_lock(l); } while (0)
#define write_unlock_irqrestore(l, f) do { (void)(f); lk_write_unlock(l); } while (0)
#define read_lock_irq(l) lk_read_lock(l)
#define read_unlock_irq(l) lk_read_unlock(l)
#define write_lock_irq(l) lk_write_lock(l)
#define write_unlock_irq(l) lk_write_unlock(l)

#define local_irq_save(f) do { (f) = 0; } while (0)
#define local_irq_restore(f) do { (void)(f); } while (0)
#define local_irq_disable() do { } while (0)
#define local_irq_enable() do { } while (0)
#define preempt_disable() do { } while (0)
#define preempt_enable() do { } while (0)
#endif
