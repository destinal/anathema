/* SPDX-License-Identifier: MIT */
/* Freestanding <stddef.h> for the shim (see stdint.h). */
#ifndef ANV_COMPAT_STDDEF_H
#define ANV_COMPAT_STDDEF_H
typedef __SIZE_TYPE__ size_t;
typedef __PTRDIFF_TYPE__ ptrdiff_t;
#ifndef NULL
#define NULL ((void *)0)
#endif
#define offsetof(t, m) __builtin_offsetof(t, m)
#endif
