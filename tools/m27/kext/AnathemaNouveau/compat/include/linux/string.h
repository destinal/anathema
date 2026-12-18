/* SPDX-License-Identifier: MIT */
/* Anathema Linux API shim: string and memory functions. The standard names are macros for lk_* functions (and the
 * mk_* memory primitives) so that the host test binary keeps libc's own versions apart from ours. */
#ifndef ANV_LINUX_STRING_H
#define ANV_LINUX_STRING_H
#include <linux/types.h>
#include <linux/err.h>
#include <mk.h>

#define memcpy(d, s, n) mk_memcpy((d), (s), (n))
#define memmove(d, s, n) mk_memmove((d), (s), (n))
#define memset(d, c, n) mk_memset((d), (c), (n))
#define memcmp(a, b, n) mk_memcmp((a), (b), (n))
void *lk_memchr(const void *s, int c, size_t n);
#define memchr lk_memchr
void *lk_memchr_inv(const void *s, int c, size_t n);
#define memchr_inv lk_memchr_inv

size_t lk_strlen(const char *s);
size_t lk_strnlen(const char *s, size_t n);
int lk_strcmp(const char *a, const char *b);
int lk_strncmp(const char *a, const char *b, size_t n);
int lk_strcasecmp(const char *a, const char *b);
int lk_strncasecmp(const char *a, const char *b, size_t n);
char *lk_strcpy(char *d, const char *s);
char *lk_strncpy(char *d, const char *s, size_t n);
size_t lk_strlcpy(char *d, const char *s, size_t n);
ssize_t lk_strscpy(char *d, const char *s, size_t n);
char *lk_strcat(char *d, const char *s);
size_t lk_strlcat(char *d, const char *s, size_t n);
char *lk_strchr(const char *s, int c);
char *lk_strnchr(const char *s, size_t n, int c);
char *lk_strrchr(const char *s, int c);
char *lk_strstr(const char *h, const char *n);
size_t lk_strspn(const char *s, const char *accept);
size_t lk_strcspn(const char *s, const char *reject);
char *lk_strsep(char **s, const char *delim);
char *lk_strim(char *s);
char *lk_kstrdup(const char *s, gfp_t gfp);
char *lk_kstrndup(const char *s, size_t n, gfp_t gfp);
void *lk_kmemdup(const void *s, size_t n, gfp_t gfp);
#define strlen lk_strlen
#define strnlen lk_strnlen
#define strcmp lk_strcmp
#define strncmp lk_strncmp
#define strcasecmp lk_strcasecmp
#define strncasecmp lk_strncasecmp
#define strcpy lk_strcpy
#define strncpy lk_strncpy
#define strlcpy lk_strlcpy
#define strscpy(d, s, ...) lk_strscpy((d), (s), __anv_strscpy_n((d), ##__VA_ARGS__, sizeof(d)))
#define __anv_strscpy_n(d, n, ...) (n)
#define strcat lk_strcat
#define strlcat lk_strlcat
#define strchr lk_strchr
#define strnchr lk_strnchr
#define strrchr lk_strrchr
#define strstr lk_strstr
#define strspn lk_strspn
#define strcspn lk_strcspn
#define strsep lk_strsep
#define strim lk_strim
#define kstrdup lk_kstrdup
#define kstrndup lk_kstrndup
#define kmemdup lk_kmemdup
#define kstrdup_const lk_kstrdup
#define kfree_const kfree

static inline bool str_has_prefix_(const char *s, const char *p) { return lk_strncmp(s, p, lk_strlen(p)) == 0; }
#define str_has_prefix(s, p) (str_has_prefix_((s), (p)) ? lk_strlen(p) : 0)
static inline bool sysfs_streq(const char *a, const char *b)
{
	while (*a && *a == *b) { a++; b++; }
	if (*a == *b) return true;
	if (!*a && *b == '\n' && !b[1]) return true;
	if (!*b && *a == '\n' && !a[1]) return true;
	return false;
}

/* formatted output (sprintf.h in newer kernels) */
int lk_vsnprintf(char *buf, size_t size, const char *fmt, va_list ap);
int lk_snprintf(char *buf, size_t size, const char *fmt, ...) __printf(3, 4);
int lk_scnprintf(char *buf, size_t size, const char *fmt, ...) __printf(3, 4);
int lk_vscnprintf(char *buf, size_t size, const char *fmt, va_list ap);
int lk_sprintf(char *buf, const char *fmt, ...) __printf(2, 3);
char *lk_kasprintf(gfp_t gfp, const char *fmt, ...) __printf(2, 3);
char *lk_kvasprintf(gfp_t gfp, const char *fmt, va_list ap);
#define vsnprintf lk_vsnprintf
#define snprintf lk_snprintf
#define scnprintf lk_scnprintf
#define vscnprintf lk_vscnprintf
#define sprintf lk_sprintf
#define kasprintf lk_kasprintf
#define kvasprintf lk_kvasprintf

/* number parsing (kstrtox.h); 0 or -EINVAL/-ERANGE */
int lk_kstrtoull(const char *s, unsigned int base, unsigned long long *res);
int lk_kstrtoll(const char *s, unsigned int base, long long *res);
static inline int kstrtoull(const char *s, unsigned int base, unsigned long long *res) { return lk_kstrtoull(s, base, res); }
static inline int kstrtoll(const char *s, unsigned int base, long long *res) { return lk_kstrtoll(s, base, res); }
#define __ANV_KSTRTO(name, type, wide, lo, hi)                                        \
static inline int name(const char *s, unsigned int base, type *res)                   \
{                                                                                     \
	wide v; int r = lk_kstrto##wide##_(s, base, &v);                               \
	if (r) return r;                                                               \
	if (v < (wide)(lo) || v > (wide)(hi)) return -ERANGE;                          \
	*res = (type)v; return 0;                                                      \
}
typedef unsigned long long ull;
typedef long long sll;
static inline int lk_kstrtoull_(const char *s, unsigned int b, ull *v) { return lk_kstrtoull(s, b, v); }
static inline int lk_kstrtosll_(const char *s, unsigned int b, sll *v) { return lk_kstrtoll(s, b, v); }
__ANV_KSTRTO(kstrtoul, unsigned long, ull, 0, ~0UL)
__ANV_KSTRTO(kstrtol, long, sll, (-0x7fffffffffffffffLL - 1), 0x7fffffffffffffffLL)
__ANV_KSTRTO(kstrtouint, unsigned int, ull, 0, 0xffffffffu)
__ANV_KSTRTO(kstrtoint, int, sll, -0x7fffffff - 1, 0x7fffffff)
__ANV_KSTRTO(kstrtou32, u32, ull, 0, 0xffffffffu)
__ANV_KSTRTO(kstrtos32, s32, sll, -0x7fffffff - 1, 0x7fffffff)
__ANV_KSTRTO(kstrtou16, u16, ull, 0, 0xffff)
__ANV_KSTRTO(kstrtou8, u8, ull, 0, 0xff)
__ANV_KSTRTO(kstrtou64, u64, ull, 0, ~0ULL)
int lk_kstrtobool(const char *s, bool *res);
#define kstrtobool lk_kstrtobool
unsigned long long lk_simple_strtoull(const char *s, char **end, unsigned int base);
long long lk_simple_strtoll(const char *s, char **end, unsigned int base);
#define simple_strtoull lk_simple_strtoull
#define simple_strtoul(s, e, b) ((unsigned long)lk_simple_strtoull((s), (e), (b)))
#define simple_strtoll lk_simple_strtoll
#define simple_strtol(s, e, b) ((long)lk_simple_strtoll((s), (e), (b)))
#endif
