/* SPDX-License-Identifier: MIT */
/* String functions, formatted output (on mk_vsnprintf) and number parsing for the shim. Own implementations. */
#include <linux/kernel.h>
#include <linux/slab.h>
#include <linux/ctype.h>

void *lk_memchr(const void *s, int c, size_t n)
{
	const unsigned char *p = s;
	for (; n; n--, p++)
		if (*p == (unsigned char)c)
			return (void *)p;
	return NULL;
}

void *lk_memchr_inv(const void *s, int c, size_t n)
{
	const unsigned char *p = s;
	for (; n; n--, p++)
		if (*p != (unsigned char)c)
			return (void *)p;
	return NULL;
}

size_t lk_strlen(const char *s)
{
	size_t n = 0;
	while (s[n])
		n++;
	return n;
}

size_t lk_strnlen(const char *s, size_t max)
{
	size_t n = 0;
	while (n < max && s[n])
		n++;
	return n;
}

int lk_strcmp(const char *a, const char *b)
{
	while (*a && *a == *b) {
		a++;
		b++;
	}
	return (unsigned char)*a - (unsigned char)*b;
}

int lk_strncmp(const char *a, const char *b, size_t n)
{
	for (; n; n--, a++, b++) {
		if (*a != *b)
			return (unsigned char)*a - (unsigned char)*b;
		if (!*a)
			break;
	}
	return 0;
}

int lk_strncasecmp(const char *a, const char *b, size_t n)
{
	for (; n; n--, a++, b++) {
		int ca = tolower((unsigned char)*a), cb = tolower((unsigned char)*b);
		if (ca != cb)
			return ca - cb;
		if (!ca)
			break;
	}
	return 0;
}

int lk_strcasecmp(const char *a, const char *b)
{
	return lk_strncasecmp(a, b, (size_t)-1);
}

char *lk_strcpy(char *d, const char *s)
{
	char *r = d;
	while ((*d++ = *s++))
		;
	return r;
}

char *lk_strncpy(char *d, const char *s, size_t n)
{
	size_t i = 0;
	for (; i < n && s[i]; i++)
		d[i] = s[i];
	for (; i < n; i++)
		d[i] = 0;
	return d;
}

size_t lk_strlcpy(char *d, const char *s, size_t n)
{
	size_t len = lk_strlen(s);
	if (n) {
		size_t c = len >= n ? n - 1 : len;
		mk_memcpy(d, s, c);
		d[c] = 0;
	}
	return len;
}

/* copies up to n-1 characters and terminates; the length copied, or -E2BIG if s did not fit */
ssize_t lk_strscpy(char *d, const char *s, size_t n)
{
	size_t i;
	if (!n)
		return -E2BIG;
	for (i = 0; i < n - 1 && s[i]; i++)
		d[i] = s[i];
	d[i] = 0;
	return s[i] ? -E2BIG : (ssize_t)i;
}

char *lk_strcat(char *d, const char *s)
{
	lk_strcpy(d + lk_strlen(d), s);
	return d;
}

size_t lk_strlcat(char *d, const char *s, size_t n)
{
	size_t dl = lk_strnlen(d, n);
	if (dl == n)
		return n + lk_strlen(s);
	return dl + lk_strlcpy(d + dl, s, n - dl);
}

char *lk_strchr(const char *s, int c)
{
	for (;; s++) {
		if (*s == (char)c)
			return (char *)s;
		if (!*s)
			return NULL;
	}
}

char *lk_strnchr(const char *s, size_t n, int c)
{
	for (; n && *s; n--, s++)
		if (*s == (char)c)
			return (char *)s;
	return NULL;
}

char *lk_strrchr(const char *s, int c)
{
	const char *r = NULL;
	for (;; s++) {
		if (*s == (char)c)
			r = s;
		if (!*s)
			return (char *)r;
	}
}

char *lk_strstr(const char *h, const char *n)
{
	size_t nl = lk_strlen(n);
	if (!nl)
		return (char *)h;
	for (; *h; h++)
		if (*h == *n && !lk_strncmp(h, n, nl))
			return (char *)h;
	return NULL;
}

size_t lk_strspn(const char *s, const char *accept)
{
	size_t n = 0;
	while (s[n] && lk_strchr(accept, s[n]))
		n++;
	return n;
}

size_t lk_strcspn(const char *s, const char *reject)
{
	size_t n = 0;
	while (s[n] && !lk_strchr(reject, s[n]))
		n++;
	return n;
}

char *lk_strsep(char **sp, const char *delim)
{
	char *s = *sp, *e;
	if (!s)
		return NULL;
	e = s + lk_strcspn(s, delim);
	if (*e)
		*e++ = 0;
	else
		e = NULL;
	*sp = e;
	return s;
}

char *lk_strim(char *s)
{
	size_t n;
	while (isspace((unsigned char)*s))
		s++;
	n = lk_strlen(s);
	while (n && isspace((unsigned char)s[n - 1]))
		s[--n] = 0;
	return s;
}

char *lk_kstrndup(const char *s, size_t max, gfp_t gfp)
{
	size_t n;
	char *d;
	if (!s)
		return NULL;
	n = lk_strnlen(s, max);
	if ((d = lk_kmalloc(n + 1, gfp))) {
		mk_memcpy(d, s, n);
		d[n] = 0;
	}
	return d;
}

char *lk_kstrdup(const char *s, gfp_t gfp)
{
	return lk_kstrndup(s, (size_t)-1, gfp);
}

void *lk_kmemdup(const void *s, size_t n, gfp_t gfp)
{
	void *d = lk_kmalloc(n, gfp);
	if (d)
		mk_memcpy(d, s, n);
	return d;
}

/* ---- formatted output ---- */
int lk_vsnprintf(char *buf, size_t size, const char *fmt, va_list ap)
{
	return mk_vsnprintf(buf, size, fmt, ap);
}

int lk_snprintf(char *buf, size_t size, const char *fmt, ...)
{
	va_list ap;
	int r;
	va_start(ap, fmt);
	r = mk_vsnprintf(buf, size, fmt, ap);
	va_end(ap);
	return r;
}

/* like vsnprintf, but returns what was written (without the terminator), never more than size - 1 */
int lk_vscnprintf(char *buf, size_t size, const char *fmt, va_list ap)
{
	int r;
	if (!size)
		return 0;
	r = mk_vsnprintf(buf, size, fmt, ap);
	if (r < 0)
		return 0;
	return (size_t)r >= size ? (int)size - 1 : r;
}

int lk_scnprintf(char *buf, size_t size, const char *fmt, ...)
{
	va_list ap;
	int r;
	va_start(ap, fmt);
	r = lk_vscnprintf(buf, size, fmt, ap);
	va_end(ap);
	return r;
}

/* sprintf has no size: the callers in nvkm write short names into fixed arrays; 256 bounds it */
int lk_sprintf(char *buf, const char *fmt, ...)
{
	va_list ap;
	int r;
	va_start(ap, fmt);
	r = mk_vsnprintf(buf, 256, fmt, ap);
	va_end(ap);
	return r;
}

char *lk_kvasprintf(gfp_t gfp, const char *fmt, va_list ap)
{
	va_list aq;
	int n;
	char *s;
	va_copy(aq, ap);
	n = mk_vsnprintf(NULL, 0, fmt, aq);
	va_end(aq);
	if (n < 0 || !(s = lk_kmalloc(n + 1, gfp)))
		return NULL;
	mk_vsnprintf(s, n + 1, fmt, ap);
	return s;
}

char *lk_kasprintf(gfp_t gfp, const char *fmt, ...)
{
	va_list ap;
	char *s;
	va_start(ap, fmt);
	s = lk_kvasprintf(gfp, fmt, ap);
	va_end(ap);
	return s;
}

/* ---- number parsing ---- */
static int lk_digit(int c)
{
	if (c >= '0' && c <= '9')
		return c - '0';
	c = tolower(c);
	if (c >= 'a' && c <= 'z')
		return c - 'a' + 10;
	return 99;
}

/* base 0: 0x prefix hex, leading 0 octal, else decimal; base 16 accepts a 0x prefix */
static const char *lk_parse_base(const char *s, unsigned int *base)
{
	if (*base == 0) {
		if (s[0] == '0' && tolower(s[1]) == 'x' && isxdigit((unsigned char)s[2])) {
			*base = 16;
			return s + 2;
		}
		*base = s[0] == '0' ? 8 : 10;
		return s;
	}
	if (*base == 16 && s[0] == '0' && tolower(s[1]) == 'x')
		return s + 2;
	return s;
}

unsigned long long lk_simple_strtoull(const char *s, char **end, unsigned int base)
{
	unsigned long long v = 0;
	int d;
	s = lk_parse_base(s, &base);
	while ((d = lk_digit((unsigned char)*s)) < (int)base) {
		v = v * base + d;
		s++;
	}
	if (end)
		*end = (char *)s;
	return v;
}

long long lk_simple_strtoll(const char *s, char **end, unsigned int base)
{
	if (*s == '-')
		return -(long long)lk_simple_strtoull(s + 1, end, base);
	return (long long)lk_simple_strtoull(s, end, base);
}

/* the whole string must be a number, optionally followed by one newline */
int lk_kstrtoull(const char *s, unsigned int base, unsigned long long *res)
{
	unsigned long long v = 0;
	int d, any = 0;
	if (*s == '+')
		s++;
	s = lk_parse_base(s, &base);
	while ((d = lk_digit((unsigned char)*s)) < (int)base) {
		if (v > (~0ULL - d) / base)
			return -ERANGE;
		v = v * base + d;
		s++;
		any = 1;
	}
	if (*s == '\n')
		s++;
	if (!any || *s)
		return -EINVAL;
	*res = v;
	return 0;
}

int lk_kstrtoll(const char *s, unsigned int base, long long *res)
{
	unsigned long long v;
	int r;
	if (*s == '-') {
		if ((r = lk_kstrtoull(s + 1, base, &v)))
			return r;
		if (v > (1ULL << 63))
			return -ERANGE;
		*res = -(long long)v;
		return 0;
	}
	if ((r = lk_kstrtoull(s, base, &v)))
		return r;
	if (v > (unsigned long long)LLONG_MAX)
		return -ERANGE;
	*res = (long long)v;
	return 0;
}

int lk_kstrtobool(const char *s, bool *res)
{
	if (!s)
		return -EINVAL;
	switch (s[0]) {
	case 'y': case 'Y': case 't': case 'T': case '1':
		*res = true;
		return 0;
	case 'n': case 'N': case 'f': case 'F': case '0':
		*res = false;
		return 0;
	case 'o': case 'O':
		if (tolower(s[1]) == 'n') { *res = true; return 0; }
		if (tolower(s[1]) == 'f') { *res = false; return 0; }
		break;
	}
	return -EINVAL;
}
