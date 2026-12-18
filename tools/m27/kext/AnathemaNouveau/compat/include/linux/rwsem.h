/* SPDX-License-Identifier: MIT */
#ifndef ANV_LINUX_RWSEM_H
#define ANV_LINUX_RWSEM_H
#include <linux/lk_sync.h>
#include <linux/lockdep.h>
struct rw_semaphore { struct lk_rwlock l; };
#define DECLARE_RWSEM(name) struct rw_semaphore name = { { 0, 0 } }
#define init_rwsem(s) ((s)->l.state = 0, (s)->l.seq = 0)
#define down_read(s) lk_read_lock(&(s)->l)
#define up_read(s) lk_read_unlock(&(s)->l)
#define down_write(s) lk_write_lock(&(s)->l)
#define up_write(s) lk_write_unlock(&(s)->l)
#define down_read_trylock(s) lk_read_trylock(&(s)->l)
#define down_write_trylock(s) lk_write_trylock(&(s)->l)
#define down_read_nested(s, n) down_read(s)
#define down_write_nested(s, n) down_write(s)
#endif
