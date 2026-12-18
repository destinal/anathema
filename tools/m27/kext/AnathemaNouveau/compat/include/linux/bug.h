/* SPDX-License-Identifier: MIT */
/* Anathema Linux API shim: assertions. WARN* log a line and a backtrace and carry on; BUG* log and stop (a trap,
 * which on macOS panics: the same outcome as on Linux). */
#ifndef ANV_LINUX_BUG_H
#define ANV_LINUX_BUG_H
#include <linux/types.h>
void lk_warn(const char *file, int line, const char *cond);
void lk_warn_fmt(const char *file, int line, const char *fmt, ...) __printf(3, 4);
__noreturn void lk_bug(const char *file, int line, const char *cond);

#define WARN_ON(c) ({ int __c = !!(c); if (unlikely(__c)) lk_warn(__FILE__, __LINE__, #c); unlikely(__c); })
#define WARN_ON_ONCE(c) ({                                                       \
	static bool __warned;                                                    \
	int __c = !!(c);                                                         \
	if (unlikely(__c) && !__warned) { __warned = true; lk_warn(__FILE__, __LINE__, #c); } \
	unlikely(__c); })
#define WARN(c, fmt...) ({ int __c = !!(c); if (unlikely(__c)) lk_warn_fmt(__FILE__, __LINE__, fmt); unlikely(__c); })
#define WARN_ONCE(c, fmt...) ({                                                  \
	static bool __warned;                                                    \
	int __c = !!(c);                                                         \
	if (unlikely(__c) && !__warned) { __warned = true; lk_warn_fmt(__FILE__, __LINE__, fmt); } \
	unlikely(__c); })
#define BUG() lk_bug(__FILE__, __LINE__, "BUG")
#define BUG_ON(c) do { if (unlikely(c)) lk_bug(__FILE__, __LINE__, #c); } while (0)
#endif
