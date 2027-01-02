// Host test of runtime/surfacetally.h: one line a minute, nothing while nothing happens, and the numbers of that minute only.
#include "surfacetally.h"
#include <stdlib.h>
#define CHECK(x) do { if (!(x)) { printf("surfacetally.cpp:%d: %s\n", __LINE__, #x); exit(1); } } while (0)
static const uint64_t kS = 1000000000;
// runs after everything that main's program has set up was taken down: a picture of the GPU's can still come then
static void late()
{
	std::string s;
	for (uint32_t i = 0; i < 40; i++) s = anaSurfaceTally().copy(i, 1280, 800, 1000, (2000 + 2 * i) * kS);
	CHECK(s.empty());
}
int main()
{
	atexit(late);
	CHECK(anaSurfaceTally().copy(1, 1280, 800, 1000, 1999 * kS).empty());
	AnaSurfaceTally t;
	uint64_t now = 1000 * kS;
	// 59 s of a refusal and two copies a second: silence, however many
	for (int i = 0; i < 59; i++, now += kS) {
		CHECK(t.copy(8, 1366, 768, i == 7 ? 19000000 : 400000, now).empty());
		if (i % 2) CHECK(t.copy(4, 1366, 768, 400000, now).empty());
		CHECK(t.refusedTwin(now).empty());
	}
	CHECK(t.refusedMark(3, now).empty());
	now += kS;
	std::string s = t.copy(5, 1366, 768, 0, now);
	CHECK(s == "surfaces, last 60 s: 88 copied into their pages by the processor (53.8 ms, longest 19.00 ms), 1 by the GPU: "
	           "surface 8 1366x768 59 times, surface 4 1366x768 29 times, surface 5 1366x768 1 times; refused: 59 twins, 1 busy marks: surface 3 1 times");
	// the next minute starts from nothing, and a quiet time is part of it
	CHECK(t.refusedMark(3, now + kS).empty());
	now += 200 * kS;
	s = t.refusedMark(3, now);
	CHECK(s == "surfaces, last 200 s: 0 copied into their pages by the processor (0.0 ms, longest 0.00 ms), 0 by the GPU; refused: 0 twins, 2 busy marks: surface 3 2 times");
	// one number in two sizes is two surfaces; the busiest come first, the rest only as a count
	for (uint32_t i = 1; i <= 8; i++)
		for (uint32_t k = 0; k < i; k++) CHECK(t.copy(i > 1 ? i : 6, i > 1 ? 1280 : 1366, 720, 1000, now).empty());
	s = t.refusedTwin(now + 60 * kS);
	CHECK(s.find(": surface 8 1280x720 8 times, surface 7 1280x720 7 times, surface 6 1280x720 6 times, surface 5 1280x720 5 times, surface 4 1280x720 4 times, surface 3 1280x720 3 times, 2 others;") != s.npos);
	// a new surface for every picture: the list stays short, nothing is lost from the count
	now += 100 * kS;
	for (uint32_t i = 0; i < 5000; i++) CHECK(t.copy(100 + i, 1920, 1080, 1000, now).empty());
	s = t.refusedTwin(now + 60 * kS);
	CHECK(s.find("5000 copied") != s.npos && s.find(", 58 others, and 4936 times further ones;") != s.npos);
	s = t.refusedTwin(now + 120 * kS);
	CHECK(s.find("further") == s.npos);
	// and at most 12 of them get a line of their own in a minute
	int told = 0;
	for (int i = 0; i < 59; i++) for (int k = 0; k < 60; k++) told += t.mayTell(now + i * kS);
	CHECK(told == 12 && t.mayTell(now + 60 * kS));
	// names: the window server's own two, never one that a program chose
	CHECK(!strcmp(anaSurfaceNameForLog("CoreDisplay Scanout"), "CoreDisplay Scanout"));
	CHECK(!strcmp(anaSurfaceNameForLog("SL.205:CaptureSurface"), "CaptureSurface"));
	for (const char *n : {"Letter to Ann.pages", "SL.205:CaptureSurface of Ann", "SL.:CaptureSurface", "SL.Ann:CaptureSurface", "CoreDisplay Scanout of Ann"})
		CHECK(!strcmp(anaSurfaceNameForLog(n), "another name"));
	CHECK(!strcmp(anaSurfaceNameForLog(nullptr), "no name") && !strcmp(anaSurfaceNameForLog(""), "no name"));
	printf("surfacetally: ok\n");
}
