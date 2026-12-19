/* as IOKitLib.h here: dictionaries are only handed on */
#pragma once
typedef void *CFMutableDictionaryRef; typedef const void *CFNumberRef;
static const int kCFTypeDictionaryKeyCallBacks, kCFTypeDictionaryValueCallBacks;
enum { kCFNumberIntType = 9 };
#define CFSTR(s) s
static inline void *CFDictionaryCreateMutable(void *a, long n, const void *k, const void *v) { static int d; (void)a; (void)n; (void)k; (void)v; return &d; }
static inline const void *CFNumberCreate(void *a, long t, const void *v) { (void)a; (void)t; return v; }
static inline void CFDictionarySetValue(void *d, const void *k, const void *v) { (void)d; (void)k; (void)v; }
#ifdef __cplusplus
extern "C"
#endif
void CFRelease(const void *);
