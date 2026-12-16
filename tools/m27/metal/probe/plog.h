// plog.h: logging shared by the Metal probe's bundle, its IOKit call logger and its test program (each includes
// its own static copy). One line per write(2) with O_APPEND, so several images and threads can share a file.
// Logs go to /var/tmp/metalprobe/<process>.<pid>.log, and to the unified log (subsystem net.summyt.anathema,
// category metalprobe) for processes whose sandbox refuses the file. METALPROBE_STDERR=1 copies to stderr.
#pragma once
#include <dlfcn.h>
#include <execinfo.h>
#include <fcntl.h>
#include <os/log.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>
#include <objc/runtime.h>

#ifndef PLOG_TAG
#define PLOG_TAG "probe"
#endif

static int plog_fd = -2;
static int plog_stderr;
static os_log_t plog_os;
static pthread_mutex_t plog_lock = PTHREAD_MUTEX_INITIALIZER;

static void plog_open(void)
{
	if (plog_fd != -2)
		return;
	const char *e = getenv("METALPROBE_STDERR");
	plog_stderr = e && *e == '1';
	plog_os = os_log_create("net.summyt.anathema", "metalprobe");
	mode_t old = umask(0);
	mkdir("/var/tmp/metalprobe", 01777);
	umask(old);
	char path[256];
	const char *prog = getprogname();
	snprintf(path, sizeof path, "/var/tmp/metalprobe/%s.%d.log", prog ? prog : "unknown", getpid());
	plog_fd = open(path, O_WRONLY | O_CREAT | O_APPEND | O_CLOEXEC, 0666);
}

__attribute__((format(printf, 1, 2))) static void plog(const char *fmt, ...)
{
	char line[2048];
	int n = snprintf(line, sizeof line, "[%s %llx] ", PLOG_TAG, (unsigned long long)pthread_mach_thread_np(pthread_self()));
	va_list ap;
	va_start(ap, fmt);
	if (n > 0 && n < (int)sizeof line)
		n += vsnprintf(line + n, sizeof line - n, fmt, ap);
	va_end(ap);
	if (n >= (int)sizeof line - 1)
		n = sizeof line - 2;
	line[n++] = '\n';
	line[n] = 0;
	pthread_mutex_lock(&plog_lock);
	plog_open();
	pthread_mutex_unlock(&plog_lock);
	if (plog_fd >= 0)
		write(plog_fd, line, n);
	if (plog_stderr)
		write(2, line, n);
	if (plog_os)
		os_log(plog_os, "%{public}s", line);
}

// ---- symbolizing return addresses: names only -----------------------------------------------------------
// dladdr gives the nearest exported symbol; Objective-C methods have none in the shared cache, so the nearest
// method implementation of the classes in the same image is found through the runtime's class lists. A frame is
// shown as "image!name+off"; "~" marks a guess (the nearest method below the address, which may be a C function
// between methods).

struct plog_imp { uintptr_t imp; const char *name; };
struct plog_image { const char *path; struct plog_imp *imps; size_t n; };
static struct plog_image plog_images[64];
static size_t plog_nimages;

static int plog_imp_cmp(const void *a, const void *b)
{
	uintptr_t x = ((const struct plog_imp *)a)->imp, y = ((const struct plog_imp *)b)->imp;
	return x < y ? -1 : x > y;
}

static void plog_add_methods(struct plog_imp **v, size_t *n, size_t *cap, Class c, char kind)
{
	unsigned count = 0;
	Method *m = class_copyMethodList(c, &count);
	for (unsigned i = 0; i < count; i++) {
		if (*n == *cap) {
			*cap = *cap ? *cap * 2 : 1024;
			*v = (struct plog_imp *)realloc(*v, *cap * sizeof **v);
		}
		char buf[512];
		snprintf(buf, sizeof buf, "%c[%s %s]", kind, class_getName(c), sel_getName(method_getName(m[i])));
		(*v)[*n].imp = (uintptr_t)method_getImplementation(m[i]);
		(*v)[*n].name = strdup(buf);
		(*n)++;
	}
	free(m);
}

static struct plog_image *plog_image_for(const char *path)
{
	for (size_t i = 0; i < plog_nimages; i++)
		if (!strcmp(plog_images[i].path, path))
			return &plog_images[i];
	if (plog_nimages == sizeof plog_images / sizeof plog_images[0])
		return NULL;
	struct plog_image *im = &plog_images[plog_nimages++];
	im->path = strdup(path);
	unsigned nc = 0;
	const char **names = objc_copyClassNamesForImage(path, &nc);
	size_t cap = 0;
	for (unsigned i = 0; i < nc; i++) {
		Class c = objc_getClass(names[i]);
		if (!c)
			continue;
		plog_add_methods(&im->imps, &im->n, &cap, c, '-');
		plog_add_methods(&im->imps, &im->n, &cap, object_getClass((id)c), '+');
	}
	free(names);
	if (im->n)
		qsort(im->imps, im->n, sizeof *im->imps, plog_imp_cmp);
	return im;
}

// writes a symbolized frame into buf
static void plog_symbol(void *addr, char *buf, size_t len)
{
	Dl_info info;
	if (!dladdr(addr, &info) || !info.dli_fname) {
		snprintf(buf, len, "?");
		return;
	}
	const char *img = strrchr(info.dli_fname, '/');
	img = img ? img + 1 : info.dli_fname;
	uintptr_t a = (uintptr_t)addr, best = 0;
	const char *bestName = NULL;
	pthread_mutex_lock(&plog_lock);
	struct plog_image *im = plog_image_for(info.dli_fname);
	if (im && im->n) {
		size_t lo = 0, hi = im->n;
		while (lo < hi) {
			size_t mid = (lo + hi) / 2;
			if (im->imps[mid].imp <= a) lo = mid + 1; else hi = mid;
		}
		if (lo > 0) {
			best = im->imps[lo - 1].imp;
			bestName = im->imps[lo - 1].name;
		}
	}
	pthread_mutex_unlock(&plog_lock);
	uintptr_t sym = (uintptr_t)info.dli_saddr;
	if (info.dli_sname && sym && sym >= best && strcmp(info.dli_sname, "<redacted>"))
		snprintf(buf, len, "%s!%s+%lu", img, info.dli_sname, (unsigned long)(a - sym));
	else if (bestName && a - best < 0x10000)
		snprintf(buf, len, "%s!~%s+%lu", img, bestName, (unsigned long)(a - best));
	else
		snprintf(buf, len, "%s!?+%lx", img, (unsigned long)(a - (uintptr_t)info.dli_fbase));
}

// the call stack from `skip` frames up, at most `max` frames, frames of our own image and of the Objective-C
// forwarding machinery left out
static void plog_stack(char *out, size_t len, int skip, int max)
{
	void *frames[48];
	int n = backtrace(frames, 48);
	Dl_info self;
	dladdr((void *)plog_stack, &self);
	size_t used = 0;
	int shown = 0;
	out[0] = 0;
	for (int i = skip; i < n && shown < max; i++) {
		Dl_info info;
		if (dladdr(frames[i], &info) && info.dli_fbase == self.dli_fbase)
			continue;
		char sym[600];
		plog_symbol(frames[i], sym, sizeof sym);
		if (strstr(sym, "forwarding") || strstr(sym, "__invoking") || strstr(sym, "NSInvocation invoke"))
			continue;
		int w = snprintf(out + used, len - used, "%s%s", shown ? " < " : "", sym);
		if (w < 0 || (size_t)w >= len - used)
			break;
		used += w;
		shown++;
	}
}
