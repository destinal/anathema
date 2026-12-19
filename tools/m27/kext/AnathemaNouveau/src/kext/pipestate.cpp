// pipestate.cpp: see pipestate.h. Plain C++ with no OS calls: no locks (the caller's lock covers every method), no
// allocation, no time source (the caller passes the time).
// SPDX-License-Identifier: MIT
#include "pipestate.h"

void PipeState::init(const PsOps &o)
{
    *this = PipeState();
    ops = o;
    cur = prev = -1;
    pipe[0] = pipe[1] = -1;
    shownSlot = -1;
    flip.slot = -1;
    ast = kAIdle;
}

void PipeState::finish(PsOut &o)
{
    for (uint32_t i = 0; i < o.nrel; i++)
        if (ops.frameRelease) ops.frameRelease(ops.ctx, &o.rel[i]);
    o.nrel = 0;
}

uint32_t PipeState::used() const
{
    uint32_t n = 0;
    for (const PsSurf &s : sl) n += s.used;
    return n;
}

int PipeState::alloc(const anv_surface &s, uint8_t kind, uint32_t holds)
{
    for (int i = 0; i < kPsMaxSurf; i++) {
        if (sl[i].used) continue;
        sl[i] = PsSurf();
        sl[i].s = s;
        sl[i].kind = kind;
        sl[i].holds = holds;
        sl[i].used = true;
        return i;
    }
    return -1;
}

void PipeState::dropAll(uint32_t h, int except)
{
    for (int i = 0; i < kPsMaxSurf; i++)
        if (i != except) sl[i].holds &= ~h;
}

// A frame's references go back through finish(); o has room for every frame a single call can let go of.
void PipeState::rel(PsOut &o, PsFrame &fr, bool &have)
{
    if (!have) return;
    if (o.nrel < kPsMaxRel) o.rel[o.nrel++] = fr;
    else o.lost++;                      // never: no call lets go of more than kPsMaxRel frames (tests check)
    fr = PsFrame();
    have = false;
}

void PipeState::doneUpTo(uint64_t seq, PsOut &o)
{
    if (seq <= seqDone) return;
    seqDone = seq;
    o.done = seq;
}

// ---- console surfaces ------------------------------------------------------------------------------------------------

int PipeState::consoleAdd(const anv_surface &s) { return alloc(s, kPsConsoleKind, kPsLighting); }

// slot becomes Current (or nothing is, slot -1); the old Current becomes Prev, the old Prev loses that hold. If the
// family still holds a surface that is not Current and no closing DidChange will end that, announce the new mode.
void PipeState::newConsole(int slot, PsOut &o)
{
    if (slot != cur) {
        drop(prev, kPsPrev);
        prev = cur;
        drop(prev, kPsCurrent);
        hold(prev, kPsPrev);
        cur = slot;
        hold(cur, kPsCurrent);
    }
    o.reap = true;
    if (announceNeeded()) requestAnnounce(false, o);
}

void PipeState::consoleLit(int slot, PsOut &o)
{
    if (slot < 0 || !sl[slot].used) return;
    drop(slot, kPsLighting);
    // the mode set replaced whatever the head showed and settled older flips (a flip still in flight keeps its
    // kPsFlip until it lands or is given up)
    dropAll(kPsScanout, slot);
    hold(slot, kPsScanout);
    newConsole(slot, o);
}

void PipeState::consoleFailed(int slot)
{
    if (slot >= 0 && sl[slot].used) drop(slot, kPsLighting);
}

void PipeState::scanoutIs(int slot, PsOut &o)
{
    if (slot < 0 || !sl[slot].used) return;
    dropAll(kPsScanout, slot);
    hold(slot, kPsScanout);
    o.reap = true;
}

void PipeState::headOff(PsOut &o)
{
    dropAll(kPsScanout);
    newConsole(-1, o);
}

const anv_surface *PipeState::current() const { return cur >= 0 ? &sl[cur].s : nullptr; }

const anv_surface *PipeState::handOut()
{
    if (cur < 0) return nullptr;
    sl[cur].holds |= kPsFamily;
    sl[cur].famGen = ++handGen;
    return &sl[cur].s;
}

// ---- notifications -----------------------------------------------------------------------------------------------------
// Nested as the family nests them (only the outermost pair acts, spec 09 section 3). The mark is taken when the
// outermost WillChange is seen; whether that is before or after the family's own handler ran does not matter: the
// family destroys only what it was given before its WillChange, and everything handed out before the mark was.

void PipeState::willChange()
{
    if (willOpen++ == 0) willMark = handGen;
}

void PipeState::didChange(PsOut &o)
{
    if (!willOpen) return;              // a DidChange without its WillChange: the family ignores it too
    if (--willOpen) return;
    for (PsSurf &s : sl)
        if (s.used && (s.holds & kPsFamily) && s.famGen <= willMark) s.holds &= ~kPsFamily;
    o.reap = true;
}

// ---- announces ------------------------------------------------------------------------------------------------------

// The family holds a surface that is no longer Current, and no WillChange already under way covers it.
bool PipeState::announceNeeded() const
{
    for (int i = 0; i < kPsMaxSurf; i++) {
        const PsSurf &s = sl[i];
        if (!s.used || i == cur || !(s.holds & kPsFamily)) continue;
        if (!willOpen || s.famGen > willMark) return true;
    }
    return false;
}

void PipeState::requestAnnounce(bool force, PsOut &o)
{
    if (force) forced = true;
    switch (ast) {
    case kAIdle: ast = kAArmed; o.announce = true; break;
    case kAArmed: break;                    // coalesced with the one armed
    case kARunning: again = true; break;    // runs once more after the one being delivered
    }
}

bool PipeState::announceBegin()
{
    if (ast != kAArmed) return false;
    if (!forced && !announceNeeded()) {     // a WillChange from elsewhere covered it meanwhile
        ast = kAIdle;
        return false;
    }
    ast = kARunning;
    runForced = forced;
    forced = again = false;
    nAnnounce++;
    return true;
}

uint64_t PipeState::announceEnd(bool delivered)
{
    if (ast != kARunning) return 0;
    if (!delivered) {
        // not dropped: the surfaces it is for stay held until one goes through
        forced |= runForced;
        ast = kAArmed;
        uint64_t d = kPsAnnounceDelayUs << (fails < 5 ? fails : 5);
        fails++;
        return d < kPsAnnounceMaxDelayUs ? d : kPsAnnounceMaxDelayUs;
    }
    fails = 0;
    if (again) {
        ast = kAArmed;
        return kPsAnnounceDelayUs;
    }
    ast = kAIdle;
    return 0;
}

// ---- pipe surfaces ----------------------------------------------------------------------------------------------------

bool PipeState::pipeAdd(int i, const anv_surface &s)
{
    int k = alloc(s, kPsPipeKind, kPsPipeSet);
    if (k < 0) return false;
    pipe[i] = k;
    return true;
}

void PipeState::pipeRetire(int i)
{
    drop(pipe[i], kPsPipeSet);
    pipe[i] = -1;
}

// the one of the pair that is not on screen (nor being flipped to)
int PipeState::flipTarget() const
{
    if (pipe[0] < 0 || pipe[1] < 0) return -1;
    return shownSlot == pipe[0] ? pipe[1] : pipe[0];
}

// ---- frames -----------------------------------------------------------------------------------------------------------

// One frame waits at most: the family has one live transaction per pipe (spec 15 2.3), so a second one here means the
// first was given up (frameDone after kPsFrameGiveUpNs) and is replaced.
uint64_t PipeState::show(const PsFrame &fr, uint64_t now, PsOut &o)
{
    rel(o, pend, havePend);
    pend = fr;
    pend.at = now;
    pend.f.seq = ++seqNext;
    havePend = true;
    showAt = now;
    releasePending = false;
    showingFrames = true;
    return seqNext;
}

bool PipeState::declined()
{
    if (!showingFrames) return false;
    releasePending = true;
    return true;
}

// An older frame than the last one show took was replaced: only the newest can be the live transaction's.
bool PipeState::frameDone(uint64_t seq, uint64_t now, bool *late) const
{
    if (late) *late = false;
    if (seq <= seqDone) return true;
    bool l = seq < seqNext || (seq == seqNext && now - showAt > kPsFrameGiveUpNs);
    if (late) *late = l;
    return l;
}

void PipeState::release(PsOut &o)
{
    rel(o, pend, havePend);
    releasePending = true;
}

PipeState::Next PipeState::next(PsOut &o)
{
    if (havePend) {
        // a newer frame supersedes one still waiting for its content
        rel(o, wk, haveWork);
        wk = pend;
        haveWork = true;
        pend = PsFrame();
        havePend = false;
        return kFrame;
    }
    if (haveWork) return kFrame;
    if (releasePending) {
        releasePending = false;
        showingFrames = false;
        return kBack;
    }
    return kIdle;
}

void PipeState::workDrop(PsOut &o)
{
    if (!haveWork) return;
    uint64_t seq = wk.f.seq;
    rel(o, wk, haveWork);
    doneUpTo(seq, o);
}

// ---- flips ---------------------------------------------------------------------------------------------------------------

void PipeState::flipSent(int slot, uint64_t nv, uint64_t now, bool withFrame, PsOut &o)
{
    int target = slot >= 0 ? slot : cur;
    flip.active = true;
    flip.stale = false;
    flip.slot = target;
    flip.nv = nv;
    flip.at = now;
    flip.haveFrame = false;
    if (withFrame && haveWork) {
        flip.fr = wk;
        flip.haveFrame = true;
        wk = PsFrame();
        haveWork = false;
    }
    hold(target, kPsFlip);
    shownSlot = slot >= 0 ? slot : -1;
    (void)o;
}

void PipeState::flipLanded(bool givenUp, PsOut &o)
{
    if (!flip.active) return;
    int t = flip.slot;
    drop(t, kPsFlip);
    if (flip.stale) {
        // sent before a mode set, which has settled it since: nothing more to hold
    } else if (!givenUp) {
        // latched: only the target is on screen, and no older flip can latch any more
        dropAll(kPsScanout, t);
        hold(t, kPsScanout);
    } else {
        // given up: it may latch later, so its surface stays (and so does what it replaces)
        hold(t, kPsScanout);
    }
    if (!flip.stale) {
        rel(o, onScr, haveOnScr);           // the frame shown before (kept until this one landed)
        if (flip.haveFrame) {
            onScr = flip.fr;
            haveOnScr = true;
            flip.haveFrame = false;
            doneUpTo(onScr.f.seq, o);
        }
    } else {
        rel(o, flip.fr, flip.haveFrame);    // counted as done at the reset that made it stale
    }
    flip.fr = PsFrame();
    flip.haveFrame = false;
    flip.active = flip.stale = false;
    flip.slot = -1;
    flip.nv = 0;
    o.reap = true;
}

void PipeState::reset(PsOut &o)
{
    rel(o, pend, havePend);
    rel(o, wk, haveWork);
    rel(o, onScr, haveOnScr);
    releasePending = showingFrames = noBufs = false;
    doneUpTo(seqNext, o);
    for (int i = 0; i < 2; i++) pipeRetire(i);
    if (flip.active) flip.stale = true;
    shownSlot = -1;
    o.reap = true;
}

// ---- system sleep -----------------------------------------------------------------------------------------------------------

void PipeState::sleep(PsOut &o)
{
    reset(o);
    // a flip in flight: its frame was counted as done by the reset; the head goes off, so it can latch no more
    if (flip.active) drop(flip.slot, kPsFlip);
    rel(o, flip.fr, flip.haveFrame);
    flip = {};
    flip.slot = -1;
    dropAll(kPsScanout);
    sleeping = true;
    o.reap = true;
}

uint64_t PipeState::swallow(PsOut &o)
{
    // older frames still pending count as done too (only the newest can be the live transaction's: frameDone); the
    // sleep releases them
    doneUpTo(++seqNext, o);
    return seqNext;
}

void PipeState::wake(PsOut &o)
{
    sleeping = false;
    if (cur >= 0) {
        dropAll(kPsScanout, cur);
        hold(cur, kPsScanout);
    }
    o.reap = true;
}

// ---- freeing ----------------------------------------------------------------------------------------------------------------

uint32_t PipeState::reap(anv_surface *out, uint32_t max)
{
    uint32_t n = 0;
    for (int i = 0; i < kPsMaxSurf && n < max; i++) {
        PsSurf &s = sl[i];
        if (!s.used || s.holds) continue;
        if (s.kind == kPsConsoleKind && ops.consoleOn && ops.consoleOn(ops.ctx, &s.s)) continue;
        out[n++] = s.s;
        s = PsSurf();
    }
    return n;
}

uint32_t PipeState::shutdown(anv_surface *out, uint32_t max, bool keepShown, PsOut &o)
{
    reset(o);
    rel(o, flip.fr, flip.haveFrame);
    flip = {};
    flip.slot = -1;
    ast = kAIdle;
    again = forced = runForced = false;
    uint32_t n = 0;
    for (int i = 0; i < kPsMaxSurf && n < max; i++) {
        PsSurf &s = sl[i];
        if (!s.used) continue;
        if (keepShown && ((s.holds & (kPsCurrent | kPsScanout | kPsFlip | kPsFamily)) ||
                          (s.kind == kPsConsoleKind && ops.consoleOn && ops.consoleOn(ops.ctx, &s.s))))
            continue;
        if (i == cur) cur = -1;
        if (i == prev) prev = -1;
        out[n++] = s.s;
        s = PsSurf();
    }
    return n;
}

void PipeState::forget()
{
    for (PsSurf &s : sl) s = PsSurf();
    cur = prev = -1;
    pipe[0] = pipe[1] = -1;
    shownSlot = -1;
    flip = {};
    flip.slot = -1;
}
