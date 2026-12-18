/* SPDX-License-Identifier: MIT */
#ifndef ANV_LINUX_KERNEL_H
#define ANV_LINUX_KERNEL_H
#include <linux/types.h>
#include <linux/compiler.h>
#include <linux/limits.h>
#include <linux/errno.h>
#include <linux/err.h>
#include <linux/bug.h>
#include <linux/math.h>
#include <linux/bits.h>
#include <linux/bitops.h>
#include <linux/log2.h>
#include <linux/container_of.h>
#include <linux/printk.h>
#include <linux/string.h>
#include <linux/byteorder.h>
#include <linux/overflow.h>
#include <linux/atomic.h>
#include <linux/ctype.h>
#include <mk.h>
#define ARRAY_SIZE(a) (sizeof(a) / sizeof((a)[0]))
#define typecheck(t, x) 1
#define might_sleep() do { } while (0)
#define might_sleep_if(c) do { } while (0)
#define cond_resched() mk_yield()
#define schedule() mk_yield()
#define cpu_relax() __builtin_ia32_pause()
#define in_interrupt() 0
#define in_atomic() 0
#define irqs_disabled() 0
#define num_online_cpus() mk_cpu_count()
#define smp_processor_id() mk_cpu_number()
#define _RET_IP_ ((unsigned long)__builtin_return_address(0))
#define _THIS_IP_ ({ __label__ __here; __here: (unsigned long)&&__here; })
#define dump_stack() mk_backtrace()
#define IS_ENABLED(opt) __anv_is_enabled(opt)
#define IS_BUILTIN(opt) IS_ENABLED(opt)
#define IS_REACHABLE(opt) IS_ENABLED(opt)
/* a CONFIG_ macro defined as 1 is enabled; anything else (undefined) is not */
#define __anv_is_enabled(x) ___anv_is_enabled(__ANV_ARG_PH##x)
#define __ANV_ARG_PH1 0,
#define ___anv_is_enabled(v) ____anv_is_enabled(v 1, 0)
#define ____anv_is_enabled(ignored, val, ...) val
#define struct_group(name, members...) union { struct { members }; struct { members } name; }
#define struct_group_tagged(tag, name, members...) union { struct { members }; struct tag { members } name; }
#define struct_group_attr(name, attrs, members...) union { struct { members } attrs; struct { members } attrs name; }
#define u64_to_user_ptr(x) ((void __user *)(uintptr_t)(x))
#define kmemleak_ignore(p) do { } while (0)
#define add_taint(a, b) do { } while (0)
#define panic(fmt, ...) lk_bug(__FILE__, __LINE__, fmt)
#define REPEAT_BYTE(x) ((~0ul / 0xff) * (x))
#define PTR_IF(c, p) ((c) ? (p) : NULL)
#define str_yes_no(v) ((v) ? "yes" : "no")
#define str_on_off(v) ((v) ? "on" : "off")
#define str_enabled_disabled(v) ((v) ? "enabled" : "disabled")
#define str_true_false(v) ((v) ? "true" : "false")
#endif
