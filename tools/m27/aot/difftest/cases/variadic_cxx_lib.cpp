#include "variadic_cxx.h"
#include <stdarg.h>
#include <stdio.h>

static void say(const char *who, int n, const char *f, va_list ap) {
  printf("%s %d: ", who, n);
  vprintf(f, ap);
  printf("\n");
}
#define SAY(who, n, last) \
  va_list ap;             \
  va_start(ap, last);     \
  say(who, n, last, ap);  \
  va_end(ap)

void Stream::log(Level l, const char *f, ...) { SAY("log", id * 100 + l, f); }
void Stream::logIf(unsigned long long m, const char *f, ...) { SAY("logIf", id * 100 + (int)(m & 1), f); }
void Stream::seven(unsigned a, const char *b, unsigned c, const char *d, void *e, int g, const char *f, ...) {
  printf("%s %s %d ", b, d, e == nullptr);
  SAY("seven", (int)(id * 1000 + a * 100 + c * 10) + g, f);
}
void Stream::fixed(int n, const char *f, ...) { SAY("fixed", n, f); }
void Stream::virt(int n, const char *f, ...) { SAY("virt", id * 100 + n, f); }
void Stream::hand(const char *f, ...) { SAY("hand", id, f); }
void ns::log(int n, const char *f, ...) { SAY("ns", n, f); }
void print(Stream *s, Level l, unsigned a, char *p, unsigned long b, unsigned long c, const char *f, ...) {
  printf("%d ", p == nullptr);
  SAY("print", s->id * 1000 + l * 100 + (int)(a * 10 + b + c), f);
}
long sum(int n, ...) {
  va_list ap;
  va_start(ap, n);
  long s = 0;
  while (n--)
    s += va_arg(ap, long);
  va_end(ap);
  return s;
}
