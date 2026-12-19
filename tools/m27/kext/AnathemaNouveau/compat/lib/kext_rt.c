/* SPDX-License-Identifier: MIT */
/* The kext flavour only: the code generator may still call memcpy/memset/memmove/memcmp/bzero for block copies and
 * clears (even with -fno-builtin). These forward to mk.h. build/nvkm.mk keeps them through dead-code removal, then
 * internalizes them like everything else, so those calls bind to these local copies inside anv-nvkm.o and the kext
 * neither exports nor imports the names. The host links libc's instead. */
#include <mk.h>
void *memcpy(void *d, const void *s, size_t n) { return mk_memcpy(d, s, n); }
void *memmove(void *d, const void *s, size_t n) { return mk_memmove(d, s, n); }
void *memset(void *d, int c, size_t n) { return mk_memset(d, c, n); }
int memcmp(const void *a, const void *b, size_t n) { return mk_memcmp(a, b, n); }
void bzero(void *d, size_t n) { mk_memset(d, 0, n); }
/* the Darwin code generator also calls __bzero for large zeroed locals (the gr context tables) */
void __bzero(void *d, size_t n) { mk_memset(d, 0, n); }
