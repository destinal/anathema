#include <assert.h>
#include <stdio.h>
#include "when.h"

int main(void) {
    const Shape one = {2560, 1440, 2560, 1440, 1}, two = {1280, 720, 2560, 1440, 0};
    assert(sharpOf(&one, &two));
    assert(!sharpOf(&one, &one));
    const Shape smaller = {960, 540, 1920, 1080, 0}, scaled = {1707, 720, 2560, 1440, 0}, flat = {1280, 1440, 2560, 1440, 0}, narrower = {960, 720, 1920, 1440, 0};
    assert(!sharpOf(&one, &smaller) && !sharpOf(&one, &scaled) && !sharpOf(&one, &flat) && !sharpOf(&one, &narrower));
    // 14" and 16" are dense, 27" is not
    assert(what(&one, 310, 1) == kSwitch);
    const Shape wide = {2560, 1600, 2560, 1600, 1};
    assert(what(&wide, 344, 1) == kSwitch);
    assert(what(&one, 597, 1) == kLeave);
    // 133 an inch is the border: 2560 dots are 133.0 on 488.9 mm
    assert(what(&one, 489, 1) == kLeave && what(&one, 488, 1) == kSwitch);
    // no width, or a made up small one
    assert(what(&one, 0, 1) == kLeave && what(&one, 169, 1) == kLeave && what(&one, 170, 1) == kSwitch);
    // macOS's 72 dots an inch stand-in for a size it does not take over
    assert(what(&wide, 903.1, 1) == kSwitch);
    assert(what(&wide, 915, 1) == kLeave && what(&wide, 890, 1) == kLeave);
    // small panels stay
    const Shape hd = {1920, 1080, 1920, 1080, 1}, low = {2560, 1200, 2560, 1200, 1}, narrow = {1920, 1280, 1920, 1280, 1};
    assert(what(&hd, 310, 1) == kLeave && what(&low, 310, 1) == kLeave && what(&narrow, 250, 1) == kLeave);
    // nothing to switch to
    assert(what(&one, 310, 0) == kLeave);
    // somebody's choice, also on a screen we would not touch
    const Shape chosen = {1920, 1080, 1920, 1080, 0};
    assert(what(&chosen, 310, 1) == kRemember && what(&chosen, 597, 0) == kRemember);
    // macOS starts it in 2x already (4K), or the user did
    const Shape uhd = {1920, 1080, 3840, 2160, 1};
    assert(what(&uhd, 344, 1) == kRemember);
    // 2x that is not the default: kept for this account
    assert(what(&two, 310, 1) == kKeep && what(&two, 310, 0) == kRemember);
    const Shape half = {2560, 720, 2560, 1440, 1};
    const Shape tall = {1280, 1440, 2560, 1440, 1};
    assert(what(&half, 310, 1) == kRemember && what(&tall, 310, 1) == kRemember);
    // 2x in one direction only is somebody's choice, nothing to store anew
    const Shape wider = {2560, 720, 2560, 1440, 0}, taller = {1280, 1440, 2560, 1440, 0};
    assert(what(&wider, 310, 1) == kRemember && what(&taller, 310, 1) == kRemember);
    puts("sharp-default: ok");
    return 0;
}
