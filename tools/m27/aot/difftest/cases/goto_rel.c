// difftest: flags=-Os known="A10:a computed goto over label differences is not resolved"
// Interpreters use the form (a table without a bounds check).
#include <stdio.h>
#define N __attribute__((noinline))
N static long rel(int k, long a) { static const int t[] = {&&x - &&x, &&y - &&x, &&z - &&x}; goto *(&&x + t[k]); x: a++; y: a += 20; z: return a * 2; }
int main(void) { for (volatile int i = 0; i < 3; i++) printf("%ld\n", rel(i, 5)); }
