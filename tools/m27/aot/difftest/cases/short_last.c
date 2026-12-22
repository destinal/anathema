// difftest: flags=-O1 xlib=short_last_lib.c:libsl.dylib
// A last function of __text shorter than a stub was taken for the stub after it: a struct-return call of it made every
// call of that import one, and the import got its arguments shifted by one.
#include <stdio.h>
int f(int, const char *, const char *);
int main(void) { printf("%d %d %d\n", f(3, "abcde", "abcdz"), f(4, "abcde", "abcdz"), f(4, "abcdz", "abcde")); }
