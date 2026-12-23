// One user's programs together leave something of every limit to other users. SPDX-License-Identifier: MIT
#include "../../NVClean/src/kext/gpulimit.cpp"
uint32_t testUser;
void mk_log(const char *, ...) {}
void mk_trace_error(const char *, ...) { abort(); }
static int fails;
#define CHECK(c) do { if (!(c)) { printf("FAIL line %d %s\n", __LINE__, #c); fails++; } } while (0)
static GAccount *open(uintptr_t task, uint32_t uid) { testUser = uid; return glimit_open((task_t)task); }
int main()
{
	const uint64_t G = 1ull << 30;
	glimit_init(); glimit_set(GL_SYSTEM, 4 * G, 8 * G); glimit_set(GL_VIDEO, 1, 1); glimit_set(GL_CHANNELS, 16, 256); glimit_set(GL_CLIENTS, 8, 120);    // a PC with 16 GB
	GAccount *a = open(16, 501), *b = open(32, 501), *w = open(48, 88);
	CHECK(a && b && w && glimit_take(a, GL_SYSTEM, 4 * G) && !glimit_take(a, GL_SYSTEM, 1));
	CHECK(!glimit_take(b, GL_SYSTEM, 3 * G) && glimit_take(b, GL_SYSTEM, 2 * G) && !glimit_take(b, GL_SYSTEM, 4096));        // 6 GB for the user
	CHECK(glimit_take(w, GL_SYSTEM, 2 * G) && !glimit_take(w, GL_SYSTEM, 1));       // WindowServer has the rest
	glimit_give(a, GL_SYSTEM, G); CHECK(glimit_take(b, GL_SYSTEM, G)); glimit_give(b, GL_SYSTEM, 3 * G); glimit_give(a, GL_SYSTEM, 3 * G); glimit_give(w, GL_SYSTEM, 2 * G);
	GAccount *many[200]; int n = 0; for (uintptr_t t = 100; t < 300; t++) if (GAccount *x = open(t * 16, 501)) many[n++] = x;
	CHECK(n == 90 - 2); GAccount *w2 = open(48, 88); CHECK(w2 == w);
	while (n) glimit_close(many[--n]);
	glimit_close(w2); glimit_close(w); glimit_close(a); glimit_close(b);
	for (int k = 0; k < GL_KINDS; k++) CHECK(!glimit_used((GLimit)k));
	CHECK(!accounts);
	puts(fails ? "limit: FAILED" : "limit: all passed");
	return fails != 0;
}
