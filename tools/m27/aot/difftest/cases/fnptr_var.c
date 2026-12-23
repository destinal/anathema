// difftest: flags=-O1
// A function pointer variable that starts out as an import: calls through it went to the import whatever was stored later.
#include <stdio.h>
#include <stdlib.h>
#include <ctype.h>
int (*op)(int) = toupper;
static int mine(int c) { return c + 1; }
__attribute__((noinline)) void set(int k) { if (k) op = mine; }
__attribute__((noinline)) int call(int c) { return op(c); }
int main(int argc, char **argv) { printf("%d\n", call('a')); set(argc); printf("%d\n", call('a')); }
