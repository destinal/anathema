// pipestate.h: the lifetime rules of one head's scan-out surfaces and display-pipe frames, without IOKit or nvkm calls,
// so the host tests can drive every order of events (tests/host/pipe). fb.cpp keeps one PipeState per head, calls it
// under the head's lock and does what it says (nvkm calls, frees, timers, events) after dropping the lock.
//
// The rule (docs/DESIGN.md 2.2, gpu-cleanroom spec 07 section 1, spec 09 sections 2-3):
//   A VRAM surface is freed only when nothing may still read or write it. The holders:
//   - Current:  the head's console surface: what getApertureRange, getVRAMRange and AnaScanoutOps.scanoutMemory describe
//               now.
//   - Prev:     the console surface before it. A user-space mapping of the aperture (IOFramebuffer's user client) may
//               outlive one mode change; this keeps the old driver's rule (one surface back is never freed).
//   - Family:   the surface was handed out (aperture, VRAM range, scanoutMemory) while it was Current. The accelerator
//               family wraps it as the pipe's framebuffer resource (an IOAccelMemory it owns until
//               destroy_framebuffer_resource) and maps the VRAM range; it lets go only in its handling of
//               kIOFBNotifyDisplayModeWillChange. So the hold ends when a WillChange that came after the hand-out has
//               been delivered: seen as the DidChange closing that WillChange (willChange/didChange below), which comes
//               after every WillChange handler has run, whatever order IOFramebuffer calls its handlers in.
//   - Scanout:  the display engine shows it, or may: a flip to it, or away from it, was given up and may still latch.
//               A later flip that did latch ends this for every other surface (the engine takes one flip per head at a
//               time), and so does a mode set or the head going off: anv_disp_modeset waits for the display update to
//               complete, which settles every flip sent before it (an assumption about the glue: glue/anv_disp.h).
//   - Flip:     a flip to it is in flight. A mode change does not end this: the surfaces stay until the flip has
//               latched or been given up (kept as a stale flip).
//   - PipeSet:  one of the head's two current pipe surfaces (frames are copied into them).
//   - Lighting: allocated for a mode set that has not finished.
//   - the kernel console draws on it (asked at reap time: PsOps.consoleOn).
//   A mode change that did not come through IOFramebuffer (hot-plug) leaves the family on the old surface: the head
//   then announces the new mode (WillChange + DidChange on the framebuffer's work loop). Announces are coalesced (one
//   armed or running at a time; a request while one runs runs once more after it), never overlap, and are never
//   dropped (one that could not be delivered is tried again, backing off up to 2 s): the old surfaces stay held until
//   one has gone through.
//
// Frames: show() takes a reference on the frame's IOSurface (AnaScanoutFrame.surface) and, with a content fence
// (surface fence registry, surffence.h), a snapshot of it; both are given back through PsOps.frameRelease exactly once:
// when a newer frame replaces it, when it could not be shown, when the frame after it is on screen, or at a reset.
// SPDX-License-Identifier: MIT
#ifndef ANV_PIPESTATE_H
#define ANV_PIPESTATE_H
#include <stdint.h>
#include <stddef.h>
#include "../../glue/anv_disp.h"
#include "fb.h"

enum : uint32_t {
    kPsCurrent  = 1u << 0,
    kPsPrev     = 1u << 1,
    kPsFamily   = 1u << 2,
    kPsScanout  = 1u << 3,
    kPsFlip     = 1u << 4,
    kPsPipeSet  = 1u << 5,
    kPsLighting = 1u << 6,
};
enum : uint8_t { kPsConsoleKind = 1, kPsPipeKind = 2 };
enum { kPsMaxSurf = 16, kPsMaxRel = 8 };
// an announce goes out this long after the mode change that needs it (the worker must not wait for the framebuffer's
// work loop, which may be waiting for the worker)
static const uint64_t kPsAnnounceDelayUs = 100000, kPsAnnounceMaxDelayUs = 2000000;
// a frame not shown this long after show() counts as done (the family's transaction must complete: its watchdog is
// 300 ms, spec 15 2.3)
static const uint64_t kPsFrameGiveUpNs = 500000000ULL;

struct PsSurf {
    anv_surface s;
    uint64_t famGen;            // the hand-out that set kPsFamily last
    uint32_t holds;
    uint8_t kind;
    bool used;
};

// One display-pipe frame: what show() was given (f.surface referenced) and its content fence snapshot (nullptr: none).
struct PsFrame {
    AnaScanoutFrame f;
    void *fence;
    uint64_t at;                // when show() took it
};

struct PsOps {
    void *ctx;
    // drop the frame's IOSurface reference and its fence snapshot; any thread, never with the caller's lock held
    void (*frameRelease)(void *ctx, PsFrame *fr);
    // the kernel console draws on s (then it is kept): asked by reap, under the caller's lock
    bool (*consoleOn)(void *ctx, const anv_surface *s);
};

// What the caller does after it has dropped its lock (finish()).
struct PsOut {
    PsFrame rel[kPsMaxRel];
    uint32_t nrel = 0;
    uint32_t lost = 0;          // frames that did not fit in rel (a bug: their references leak)
    uint64_t done = 0;          // send the frame-done event for this frame (0: none)
    bool reap = false;          // surfaces may have no holder now: the worker should reap
    bool announce = false;      // arm the announce timer, kPsAnnounceDelayUs
};

class PipeState {
public:
    void init(const PsOps &ops);
    void finish(PsOut &o);                       // releases the frames in o (without the caller's lock)

    // ---- console surfaces (the worker; the start thread before there is one) ----
    int consoleAdd(const anv_surface &s);        // a fresh surface for a mode set: its slot, -1 if the table is full
    void consoleLit(int slot, PsOut &o);         // the mode set to it worked: Current, on screen
    void consoleFailed(int slot);                // the mode set failed: the surface goes
    void scanoutIs(int slot, PsOut &o);          // the head was lit again on slot (a failed mode set restored)
    void headOff(PsOut &o);                      // the head is off: nothing Current
    const anv_surface *current() const;          // nullptr: none
    int currentSlot() const { return cur; }

    // ---- what IOFramebuffer and the accelerator are given (any thread) ----
    const anv_surface *handOut();                // Current, marked as held by the family; nullptr: none

    // ---- IOFramebuffer's mode-change notifications, as the head's own handler sees them (any thread) ----
    void willChange();
    void didChange(PsOut &o);

    // ---- announces (the announce timer's thread; opAnnounceMode's) ----
    void requestAnnounce(bool forced, PsOut &o);
    bool announceBegin();                        // true: deliver now (nothing else is delivering)
    uint64_t announceEnd(bool delivered);        // 0: done; else arm the timer for this many us
    bool announcePending() const { return ast != kAIdle; }
    bool announceNeeded() const;

    // ---- pipe surfaces (worker) ----
    int pipeSlot(int i) const { return pipe[i]; }
    bool pipeAdd(int i, const anv_surface &s);   // false: the table is full (the caller frees s)
    void pipeRetire(int i);                      // no longer one of the pair (freed once nothing shows it)
    int flipTarget() const;                      // the pipe slot to copy the next frame into
    bool noBuffers() const { return noBufs; }
    void setNoBuffers() { noBufs = true; }

    // ---- frames ----
    uint64_t show(const PsFrame &fr, uint64_t now, PsOut &o);  // taken: its number; an older pending one is replaced
    bool declined();                             // show() refused a frame: true if the worker must put the console back
    bool frameDone(uint64_t seq, uint64_t now, bool *late) const;
    void release(PsOut &o);                      // the pipe stopped presenting: back to the console surface
    bool showing() const { return showingFrames; }

    enum Next { kIdle, kBack, kFrame };
    Next next(PsOut &o);                         // what the worker does now; kFrame: work() is the frame
    PsFrame *work() { return haveWork ? &wk : nullptr; }
    bool pendingFrame() const { return havePend; }
    void backAgain() { releasePending = true; }  // the flip back could not go out yet
    void workDrop(PsOut &o);                     // the frame could not be shown: done and released
    int shown() const { return shownSlot; }      // the pipe slot on screen or being flipped to; -1: the console

    // ---- flips (worker) ----
    bool flipBusy() const { return flip.active; }
    uint64_t flipNv() const { return flip.nv; }
    uint64_t flipAt() const { return flip.at; }
    bool flipStale() const { return flip.stale; }
    // a flip went out to slot (-1: the console surface); withFrame: it shows work(), which it takes over
    void flipSent(int slot, uint64_t nv, uint64_t now, bool withFrame, PsOut &o);
    void flipLanded(bool givenUp, PsOut &o);     // latched, or given up (then the old surface may still be shown)

    // a mode set (or the head going off): every frame handed over counts as done, the pipe surfaces are of the old
    // mode (retired), a flip in flight is stale (its surfaces stay until it lands or is given up)
    void reset(PsOut &o);

    // ---- system sleep (the worker; dispsleep.h) ----
    // The head goes dark for a system sleep: every frame handed over counts as done and is released, the pipe
    // surfaces are retired, a flip in flight is settled (the head is turned off next, and no flip outlives that), nothing
    // is scanned out any more. Current, Prev and what the family holds stay: the family lets go of its framebuffer
    // resource in its WillSleep handling, which the head's own notifier treats as a WillChange (and DidWake as the
    // DidChange that closes it), and the head is lit again on Current at the wake.
    void sleep(PsOut &o);
    void wake(PsOut &o);                         // lit again on Current
    bool asleep() const { return sleeping; }
    // A frame handed over while the GPU sleeps (or is going to sleep): not shown, not kept, and done at once, so the
    // accelerator neither waits for it nor copies it into a console surface the card cannot take writes into now.
    uint64_t swallow(PsOut &o);

    // ---- freeing (worker) ----
    uint32_t reap(anv_surface *out, uint32_t max);   // surfaces nothing holds, taken out of the table
    // driver stop: frames released, every surface out except (keepShown) what the screen, the family or the console
    // may still use
    uint32_t shutdown(anv_surface *out, uint32_t max, bool keepShown, PsOut &o);
    void forget();                               // nvkm went down with every surface

    // ---- inspection (tests, logs) ----
    const PsSurf &slot(int i) const { return sl[i]; }
    uint32_t used() const;
    uint64_t lastSeq() const { return seqNext; }
    uint64_t doneSeq() const { return seqDone; }
    uint32_t announcesRun() const { return nAnnounce; }

private:
    PsOps ops;
    PsSurf sl[kPsMaxSurf];
    int cur, prev;                               // slots, -1 none
    int pipe[2];
    uint64_t handGen, willMark;
    uint32_t willOpen;
    enum AState { kAIdle, kAArmed, kARunning } ast;
    bool again, forced, runForced;
    uint32_t fails, nAnnounce;

    // frames
    PsFrame pend, wk, onScr;
    bool havePend, haveWork, haveOnScr;
    bool releasePending, showingFrames, noBufs, sleeping;
    uint64_t seqNext, seqDone, showAt;
    int shownSlot;
    struct {
        bool active, stale, haveFrame;
        int slot;
        uint64_t nv, at;
        PsFrame fr;
    } flip;

    int alloc(const anv_surface &s, uint8_t kind, uint32_t holds);
    void hold(int i, uint32_t h) { if (i >= 0) sl[i].holds |= h; }
    void drop(int i, uint32_t h) { if (i >= 0) sl[i].holds &= ~h; }
    void dropAll(uint32_t h, int except = -1);
    void rel(PsOut &o, PsFrame &fr, bool &have);
    void doneUpTo(uint64_t seq, PsOut &o);
    void newConsole(int slot, PsOut &o);
};
#endif
