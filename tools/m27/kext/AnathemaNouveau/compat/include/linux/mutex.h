/* SPDX-License-Identifier: MIT */
#ifndef ANV_LINUX_MUTEX_H
#define ANV_LINUX_MUTEX_H
#include <linux/lk_sync.h>
#include <linux/lockdep.h>
struct mutex { struct lk_lock l; };
#define __MUTEX_INITIALIZER(name) { { 0 } }
#define DEFINE_MUTEX(name) struct mutex name = __MUTEX_INITIALIZER(name)
static inline void mutex_init(struct mutex *m) { m->l.state = 0; }
#define __mutex_init(m, name, key) mutex_init(m)
static inline void mutex_destroy(struct mutex *m) { (void)m; }
static inline void mutex_lock(struct mutex *m) { lk_lock(&m->l); }
static inline int mutex_lock_interruptible(struct mutex *m) { lk_lock(&m->l); return 0; }
static inline int mutex_lock_killable(struct mutex *m) { lk_lock(&m->l); return 0; }
#define mutex_lock_nested(m, sub) mutex_lock(m)
static inline int mutex_trylock(struct mutex *m) { return lk_trylock(&m->l); }
static inline void mutex_unlock(struct mutex *m) { lk_unlock(&m->l); }
static inline bool mutex_is_locked(struct mutex *m) { return lk_is_locked(&m->l); }
#define guard(type) __anv_guard_unsupported_##type
#endif
