// The second image of calls.m: built and translated on its own.
#include <CoreGraphics/CoreGraphics.h>
long lib_int(long a, long b) { return a * 3 + b; }
CGRect lib_rect(CGRect r, double d) { r.origin.x += d; return r; }
long lib_cb(long (*f)(long), long x) { return f(x); }
