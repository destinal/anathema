#include "../../rt/aot_swlayout.h"
swl_env *swl_test_env(void);
void swl_test_convert(const void *md, void *v, int from, int to, int *result, int *reason);
void swl_test_print(const void *md, char *out, size_t cap);
double swl_test_ns(const void *md, const void *v, int from, long loops);
double swl_test_build_ns(const void *md);
void swl_test_live(int through_program);
int swl_test_guard(void (*f)(void *), void *arg, char **out, size_t cap); // 0, or the signal f died of
