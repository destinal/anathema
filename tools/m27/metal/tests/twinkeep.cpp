// Host test of runtime/twinkeep.h: surfaces that are drawn in turn, as readbackSurfaceIn does it, before and after a change of the
// resolution. A surface that is on the screen never loses its twin to another one.
#include "twinkeep.h"
#include <stdio.h>
#include <stdlib.h>
#include <memory>
#define CHECK(x) do { if (!(x)) { printf("twinkeep.cpp:%d: %s\n", __LINE__, #x); exit(1); } } while (0)
struct Surface { bool twin = false; int given = 0, lost = 0; };
typedef std::shared_ptr<Surface> Ref;
static AnaTwinKeep<Ref> keep;
static uint64_t now = 5000000000;
static void frame(const Ref &s)
{
	now += 16000000;
	if (s->twin) { keep.wrote(s, now); return; }
	if (!keep.room(s, now)) return;
	s->twin = true; s->given++;
	if (Ref old = keep.add(s, now)) { CHECK(old != s && old->twin); old->twin = false; old->lost++; }
}
static std::vector<Ref> some(int n) { std::vector<Ref> v; while (n--) v.push_back(std::make_shared<Surface>()); return v; }
static void frames(const std::vector<Ref> &v, int n) { while (n--) for (auto &s : v) frame(s); }

int main()
{
	// other surfaces after each change, the last one's are still kept
	for (int round = 0; round < 9; round++) {
		auto v = some(2); frames(v, 50);
		for (auto &s : v) CHECK(s->twin && s->given == 1 && !s->lost);
		now += 1500000000;
	}
	// the first size's surfaces come back, and a third one joins them: the other size's give way, not these
	now += 1500000000;
	auto a = some(2), b = some(2);
	frames(a, 50); now += 1500000000; frames(b, 50); now += 1500000000; frames(a, 50);
	a.push_back(some(1)[0]); frames(a, 50);
	for (auto &s : a) CHECK(s->twin && s->given == 1 && !s->lost);
	CHECK(b[0]->lost + b[1]->lost == 1);
	// more on the screens than can have one: four keep theirs, the others don't ask
	now += 1500000000;
	auto c = some(6); frames(c, 100); int twins = 0;
	for (auto &s : c) { twins += s->twin; CHECK(!s->lost && s->given <= 1); }
	CHECK(twins == 4);
	// one of the four is not drawn any more: a waiting one gets its place
	c.erase(c.begin()); frames(c, 100); twins = 0;
	for (auto &s : c) { twins += s->twin; CHECK(!s->lost); }
	CHECK(twins == 4);
	printf("twins that are kept: ok\n");
}
