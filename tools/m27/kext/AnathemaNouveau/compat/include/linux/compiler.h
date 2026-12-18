/* SPDX-License-Identifier: MIT */
/* Anathema Linux API shim: compiler annotations. Written from the documented meaning of each name. */
#ifndef ANV_LINUX_COMPILER_H
#define ANV_LINUX_COMPILER_H

/* sparse annotations: no meaning to the compiler */
#define __iomem
#define __user
#define __kernel
#define __force
#define __rcu
#define __bitwise
#define __private
#define __acquires(x)
#define __releases(x)
#define __must_hold(x)

#define __must_check        __attribute__((warn_unused_result))
#define __always_inline     inline __attribute__((always_inline))
#define noinline            __attribute__((noinline))
#define __noinline          __attribute__((noinline))
#define __maybe_unused      __attribute__((unused))
#define __always_unused     __attribute__((unused))
#define __used              __attribute__((used))
#define __packed            __attribute__((packed))
#define __aligned(x)        __attribute__((aligned(x)))
#define __printf(a, b)      __attribute__((format(printf, a, b)))
#define __scanf(a, b)       __attribute__((format(scanf, a, b)))
#define __cold              __attribute__((cold))
#define __pure              __attribute__((pure))
#define __attribute_const__ __attribute__((const))
#undef __weak	/* the Darwin target predefines it (Objective-C) */
#define __weak              __attribute__((weak))
#define __section(s)        __attribute__((section(s)))
#define __noreturn          __attribute__((noreturn))
#define __counted_by(m)
#define __nonstring
#define __init
#define __exit
#define __initdata
#define __read_mostly
#define __ro_after_init
#define notrace
#define fallthrough         __attribute__((fallthrough))
#define __diag_push()
#define __diag_pop()
#define __diag_ignore_all(a, b)

#define likely(x)   __builtin_expect(!!(x), 1)
#define unlikely(x) __builtin_expect(!!(x), 0)

#define barrier() __asm__ __volatile__("" ::: "memory")
#define READ_ONCE(x)     (*(const volatile __typeof__(x) *)&(x))
#define WRITE_ONCE(x, v) do { *(volatile __typeof__(x) *)&(x) = (v); } while (0)

#define __same_type(a, b) __builtin_types_compatible_p(__typeof__(a), __typeof__(b))
#define __must_be_array(a) 0

#define ___PASTE(a, b) a##b
#define __PASTE(a, b) ___PASTE(a, b)
#define __UNIQUE_ID(p) __PASTE(__PASTE(__anv_uid_, p), __COUNTER__)
#define __stringify_1(x...) #x
#define __stringify(x...) __stringify_1(x)

/* an expression that fails to compile when c is true (usable in expressions and statements) */
#define BUILD_BUG_ON_ZERO(c) ((int)(sizeof(struct { int : (-!!(c)); })))
#define BUILD_BUG_ON(c) ((void)BUILD_BUG_ON_ZERO(c))
#define BUILD_BUG_ON_MSG(c, m) BUILD_BUG_ON(c)
#define BUILD_BUG() do { } while (0)
#define static_assert(e, ...) _Static_assert(e, "" __VA_ARGS__)

#define unreachable() __builtin_unreachable()
#define OPTIMIZER_HIDE_VAR(v) __asm__("" : "=r"(v) : "0"(v))
#define data_race(x) (x)
#endif
