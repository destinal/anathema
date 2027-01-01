// When anathema-sharp-default picks the sharp size, and when it keeps its hands off. No macOS calls: test.c runs it on Linux.

// nothing | never look at this display again | the same, then pick the sharp size | the same, then store the size it has
enum { kLeave, kRemember, kSwitch, kKeep };

typedef struct {
    unsigned width, height;        // points of a mode
    unsigned pixelsWide, pixelsHigh;
    int isDefault;                 // macOS's own default for this display
} Shape;

// A panel with small dots: over 133 an inch and at least 2048x1280, the rule by which our drivers offer the sharp size
// (AnathemaFB/sharp.h). mmWide is CGDisplayScreenSize's, which is not always the EDID's: for some panels macOS answers
// with 72 dots an inch, its stand-in, although the EDID has the size (seen with a 16" 2560x1600 one). No panel of that
// many dots has dots that large, so then the driver's offer is believed. Without a width (under 170 mm) nothing is done.
static int dense(unsigned pixelsWide, unsigned pixelsHigh, double mmWide) {
    if (mmWide < 170 || pixelsWide < 2048 || pixelsHigh < 1280) return 0;
    const double ppi = pixelsWide * 25.4 / mmWide;
    return ppi > 133 || (ppi > 71.5 && ppi < 72.5);
}

// The panel's own size drawn at 2x
static int sharpOf(const Shape *now, const Shape *other) {
    return other->pixelsWide == now->pixelsWide && other->pixelsHigh == now->pixelsHigh &&
        other->width * 2 == other->pixelsWide && other->height * 2 == other->pixelsHigh;
}

static int what(const Shape *now, double mmWide, int offered) {
    // The sharp size, and not as macOS's default. In a new account that is mostly the login window's choice handed on to
    // the session, which macOS has not stored for the account: after a restart it came up at 1x (seen 2027-01-01).
    if (offered && !now->isDefault && now->width * 2 == now->pixelsWide && now->height * 2 == now->pixelsHigh) return kKeep;
    // not macOS's default: somebody chose this size. Already 2x (or any scaled size): it is readable or wanted so.
    if (!now->isDefault || now->width != now->pixelsWide || now->height != now->pixelsHigh) return kRemember;
    // not remembered: a driver may offer the sharp size only after an update
    return offered && dense(now->pixelsWide, now->pixelsHigh, mmWide) ? kSwitch : kLeave;
}
