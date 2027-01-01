// difftest: lib=variadic_cxx_lib.cpp:libvcxx.dylib
// Variadic C++ functions of an x86_64 library, which no table knows: their names end in `z`, and say where the variable
// arguments begin. Apple's Wi-Fi drivers call CCLogStream's and IO80211's, passd PassKitCore's: each %s was whatever the
// register held, and strlen died on it.
#include <stdarg.h>
#include <stdio.h>
#include "variadic_cxx.h"

// Its table of virtual functions names the library's, as a driver's subclass of IO80211SkywalkInterface does; a virtual one
// of a class the program only calls is known to nobody (KNOWN-ISSUES).
struct Sub : Stream {
  explicit Sub(int i) : Stream(i) {}
  virtual void more();
};
void Sub::more() {}

int main(int argc, char **argv) {
  volatile int one = argc;
  const char *volatile s = "text";
  Stream st(7);
  st.log(Level(one + 1), "member %s %d %s %llx %g", s, one + 41, "end", 0x123456789abcULL, one + 0.5);
  st.logIf(~0ull, "a flag first: %s %c %s", s, 'x', "end");
  st.seven(1, "code", 2, "where", nullptr, one + 2, "eight fixed: %s %d %s", s, one + 3, "end");
  Stream::fixed(one + 4, "static member %s %d %s", s, one + 5, "end");
  ns::log(one + 6, "namespace %s %d %s", s, one + 7, "end");
  print(&st, Level(3), 4, nullptr, 5, 6, "free, seven fixed: %s %d %s", s, one + 8, "end");
  printf("sum %ld\n", sum(one + 2, 10L, 20L, 30L));
  Sub sub(8);
  Stream *volatile p = &sub;
  p->virt(one, "virtual %s %d %s", s, one + 9, "end");
  void (Stream::*volatile m)(Level, const char *, ...) = &Stream::log;
  (st.*m)(Level(one), "by pointer %s %d %s", s, one + 10, "end");
  st.hand("handed on %s %d %g %s", s, one + 11, one + 0.25, "end");
}
