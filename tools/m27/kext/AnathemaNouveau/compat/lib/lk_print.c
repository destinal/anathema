/* SPDX-License-Identifier: MIT */
/* printk/dev_printk/WARN/BUG on mk_log. The KERN_<n> prefix becomes a short level tag. */
#include <linux/kernel.h>
#include <linux/device.h>

static int mk_vsnprintf_wrap(char *b, size_t n, const char *f, ...)
{
	va_list ap;
	int r;
	va_start(ap, f);
	r = mk_vsnprintf(b, n, f, ap);
	va_end(ap);
	return r;
}

static const char *lk_level_tag(const char **fmt)
{
	static const char *const tags[] = { "emerg", "alert", "crit", "error", "warn", "notice", "info", "debug" };
	const char *f = *fmt;
	if (f[0] == KERN_SOH[0] && f[1]) {
		*fmt = f + 2;
		if (f[1] >= '0' && f[1] <= '7')
			return tags[f[1] - '0'];
		return "";
	}
	return "";
}

int lk_vprintk(const char *fmt, va_list ap)
{
	char buf[512];
	const char *tag = lk_level_tag(&fmt);
	int n = mk_vsnprintf(buf, sizeof(buf), fmt, ap);
	if (*tag)
		mk_log("anv: %s: %s", tag, buf);
	else
		mk_log("anv: %s", buf);
	return n;
}

int lk_printk(const char *fmt, ...)
{
	va_list ap;
	int n;
	va_start(ap, fmt);
	n = lk_vprintk(fmt, ap);
	va_end(ap);
	return n;
}

int lk_dev_printk(const char *level, const struct device *dev, const char *fmt, ...)
{
	char buf[512];
	const char *tag = lk_level_tag(&level);
	va_list ap;
	int n;
	va_start(ap, fmt);
	n = mk_vsnprintf(buf, sizeof(buf), fmt, ap);
	va_end(ap);
	mk_log("anv %s: %s: %s", dev_name(dev), tag, buf);
	return n;
}

void lk_warn(const char *file, int line, const char *cond)
{
	mk_log("anv: WARNING at %s:%d: %s", file, line, cond);
	mk_backtrace();
}

void lk_warn_fmt(const char *file, int line, const char *fmt, ...)
{
	char buf[256];
	va_list ap;
	va_start(ap, fmt);
	mk_vsnprintf(buf, sizeof(buf), fmt, ap);
	va_end(ap);
	mk_log("anv: WARNING at %s:%d: %s", file, line, buf);
	mk_backtrace();
}

void lk_bug(const char *file, int line, const char *cond)
{
	mk_log("anv: BUG at %s:%d: %s", file, line, cond);
	mk_backtrace();
	__builtin_trap();
}

void lk_hex_dump(const char *prefix, const void *buf, size_t len)
{
	const u8 *p = buf;
	for (size_t o = 0; o < len; o += 16) {
		char line[80];
		int n = 0;
		for (size_t i = o; i < len && i < o + 16; i++)
			n += mk_vsnprintf_wrap(line + n, sizeof(line) - n, "%02x ", p[i]);
		mk_log("anv: %s%04zx: %s", prefix ? prefix : "", o, line);
	}
}
