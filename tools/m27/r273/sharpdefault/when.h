// When anathema-sharp-default picks the sharp size, and when it keeps its hands off. No macOS calls: test.c runs it on Linux.

enum { kLeave, kRemember, kSwitch }; // nothing | never look at this display again | the same, then pick the sharp size

typedef struct {
    unsigned width, height;        // points of a mode
    unsigned pixelsWide, pixelsHigh;
    int isDefault;                 // macOS's own default for this display
} Shape;

// A panel with small dots: over 133 an inch and at least 2048x1280, the rule by which our drivers offer the sharp size
// (AnathemaFB/sharp.h). Without a width (no EDID, or under 170 mm, which is not a panel's) the density is not known.
static int dense(unsigned pixelsWide, unsigned pixelsHigh, double mmWide) {
    return mmWide >= 170 && pixelsWide >= 2048 && pixelsHigh >= 1280 && pixelsWide * 25.4 / mmWide > 133;
}

// The panel's own size drawn at 2x
static int sharpOf(const Shape *now, const Shape *other) {
    return other->pixelsWide == now->pixelsWide && other->pixelsHigh == now->pixelsHigh &&
        other->width * 2 == other->pixelsWide && other->height * 2 == other->pixelsHigh;
}

static int what(const Shape *now, double mmWide, int offered) {
    // not macOS's default: somebody chose this size. Already 2x (or any scaled size): it is readable or wanted so.
    if (!now->isDefault || now->width != now->pixelsWide || now->height != now->pixelsHigh) return kRemember;
    // not remembered: a driver may offer the sharp size only after an update
    return offered && dense(now->pixelsWide, now->pixelsHigh, mmWide) ? kSwitch : kLeave;
}
