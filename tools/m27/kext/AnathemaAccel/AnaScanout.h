// AnaScanout.h: the contract between the display-pipe accelerator (AnathemaGA) and a framebuffer that shows its frames:
// AnathemaFB (virtio-gpu, Intel, Bochs), AnathemaNouveau's heads, later NVClean (AnathemaNouveau docs/DESIGN.md 2.3).
// It replaces the "AnathemaFB*" callPlatformFunction names (AnathemaFB still answers them, so an older AnathemaGA keeps
// working with a newer AnathemaFB and the other way round).
//
// One table per framebuffer, i.e. per display head, fetched with
//     fb->callPlatformFunction(kAnaScanoutGetOps, false, &ops, &version, nullptr, nullptr)
// The table is not a registry property on purpose: a kernel pointer in a property is readable from user space (ioreg).
// The framebuffer publishes the number kAnaScanoutVersionKey for people to see instead.
//
// Rules for changing it: fields are only ever added at the end, `size` says how many bytes the provider filled, and a
// consumer reads a field only when `size` covers it. `version` goes up with every addition; a change that breaks the
// meaning of an existing field needs a new magic. Every op takes the framebuffer the table came from (the head).
// Ops may be NULL where noted. None of them blocks for long: show, release and announce queue their work.
// Plain C types and function pointers so provider and consumer can be any two kexts.
// SPDX-License-Identifier: MIT
#ifndef ANA_SCANOUT_H
#define ANA_SCANOUT_H
#include <stdint.h>
#include <stddef.h>
#include <IOKit/IOReturn.h>

class IOService;
class OSObject;
class IOMemoryDescriptor;

#define kAnaScanoutGetOps "AnaScanoutGetOps"
#define kAnaScanoutVersionKey "AnaScanoutVersion"
enum : uint32_t { kAnaScanoutMagic = 0x414e5343u /* 'ANSC' */, kAnaScanoutVersion = 3 };

// AnaScanoutOps.flags
enum : uint32_t {
	// show() takes any linear, uncompressed 32-bit frame ('BGRA', 'BGRX', 0, or 10-bit 'l10r'/'w30r') of any size and
	// brings it to the screen itself (a copy into its own scan-out memory, or a flip). The accelerator then never copies.
	// Without the flag show() takes only what it can scan out in place, and the accelerator copies the rest into
	// scanoutMemory (virtio-gpu).
	kAnaScanoutShowCopies = 1u << 0,
	// The framebuffer calls its 'vbl ' interrupt registrations from the display engine's vertical blank
	// (registerForInterruptType(kIOFBVBLInterruptType) + setInterruptState, gpu-cleanroom spec 07 section 3). The
	// accelerator runs no software VBL for it.
	kAnaScanoutHardwareVBL = 1u << 1,
	// setEvents() delivers kAnaScanoutEventFrameDone, so the accelerator need not poll done().
	kAnaScanoutDoneEvents = 1u << 2,
	// scanoutMemory() is device memory (VRAM through a BAR): a CPU mapping of it should be write-combined.
	kAnaScanoutDeviceMemory = 1u << 3,
};

// One display-pipe frame: plane 0 of a transaction. The part up to `seq` is AnathemaFB's VPipeFrame (virtio_gpu.h),
// byte for byte, so virtio-gpu takes it unchanged.
struct AnaScanoutFrame {
	uint64_t pa;                    // in: physical start of the pixels if they lie in a host-visible region (virtio), else 0
	uint64_t need;                  // in: bytes from the base offset to the end of the last pixel
	uint32_t sid, w, h, stride, format;   // in: IOSurface ID, size, bytes per row, pixel format (FourCC)
	OSObject *surface;              // in: the IOSurface; a provider that keeps it past show() retains it
	IOMemoryDescriptor *md;         // in: the IOSurface's pages
	uint64_t mdOffset;              // in: the IOSurface's base offset in md
	uint64_t seq;                   // out: the frame's number, for done()
	// version 1
	uint32_t addressFormat;         // in: plane 0's address format (0 linear)
	uint32_t compression;           // in: plane 0's compression type (0 none)
};
static_assert(offsetof(AnaScanoutFrame, seq) == 64, "AnaScanoutFrame must start with VPipeFrame's layout");

// The live timing of a head, for AGDC 0x921 (gpu-cleanroom spec 14). Blanking and sync in pixels / lines.
enum : uint32_t { kAnaTimingOnline = 1u << 0 };
struct AnaScanoutTiming {
	uint32_t width, height;         // active size; 0 x 0: no picture at all
	uint64_t pixelClock;            // Hz; 0: unknown (the consumer reports the active size only)
	uint32_t hBlank, hSyncOffset, hSyncWidth;
	uint32_t vBlank, vSyncOffset, vSyncWidth;
	uint32_t refreshMilliHz;
	uint32_t flags;                 // kAnaTiming*
};

enum : uint32_t { kAnaScanoutEventFrameDone = 1 };
// Called on any thread that may block, never with a lock of the provider held. seq: the frame that is done.
typedef void AnaScanoutEventFn(void *arg, uint32_t event, uint64_t seq);

struct AnaScanoutOps {
	uint32_t magic;                 // kAnaScanoutMagic
	uint32_t version;               // kAnaScanoutVersion of the provider's build
	uint32_t size;                  // sizeof(AnaScanoutOps) of the provider's build
	uint32_t flags;                 // kAnaScanout*
	// The memory the head scans out when no pipe frame is shown (the console surface), current mode, at least
	// rowbytes x height long; returned retained. The accelerator wraps it as the pipe's framebuffer resource
	// (gpu-cleanroom spec 09) and copies frames into it when show() declines them.
	IOReturn (*scanoutMemory)(IOService *fb, IOMemoryDescriptor **md);
	// Show a frame. kIOReturnSuccess: f->seq is set, done(seq) tells when it is on screen (the IOSurface may be written
	// again only then). kIOReturnUnsupported: not taken; the accelerator copies it into scanoutMemory (copyBegin, copy,
	// flush) and the provider shows scanoutMemory again. NULL: every frame is copied.
	IOReturn (*show)(IOService *fb, AnaScanoutFrame *f);
	// Whether frame seq is on screen, or was given up (the provider decides when; it must not leave a frame pending
	// for ever). NULL: always done.
	bool (*done)(IOService *fb, uint64_t seq);
	// The pipe stopped presenting (framebuffer resource destroyed: mode change, WindowServer gone): show the console
	// surface again and drop the frames kept. NULL allowed.
	void (*release)(IOService *fb);
	// Deliver kIOFBNotifyDisplayModeWillChange + DidChange for the current mode, so a pipe made after the last mode set
	// becomes active (gpu-cleanroom spec 07 section 1). kIOReturnNotReady: try again later (no work loop yet).
	IOReturn (*announceMode)(IOService *fb);
	// The live timing of the head. NULL: the consumer asks the IOFramebuffer (getCurrentDisplayMode +
	// getTimingInfoForDisplayMode).
	IOReturn (*timing)(IOService *fb, AnaScanoutTiming *t);
	// Around the accelerator's copy into scanoutMemory: the copy starts / has ended (virtio-gpu sends the frame to the
	// host on flush). NULL allowed.
	void (*copyBegin)(IOService *fb);
	IOReturn (*flush)(IOService *fb);
	// virtio only: the host-visible region, physically. NULL elsewhere.
	IOReturn (*hostVisible)(IOService *fb, uint64_t *base, uint64_t *len);
	// Frame events (kAnaScanoutDoneEvents); fn NULL unregisters. NULL allowed.
	IOReturn (*setEvents)(IOService *fb, AnaScanoutEventFn *fn, void *arg);
	// Version 3 (2 was a count per surface, never released). Whether the GPU still draws IOSurface sid for a frame: the
	// display server's Metal reports a command buffer "scheduled" at submission, as on a Mac, and marks each surface it
	// writes with the command buffer's submission number until it is done (AnaBusyMarks). The accelerator holds a frame of
	// a busy surface back (bounded) instead of showing a half-drawn or old picture, and waits only for the work submitted
	// before the frame: *mark 0 in: takes a mark (the newest number outstanding for sid, 0 if none) and says whether there
	// is one; *mark not 0 in: whether a number <= *mark is still outstanding. Later frames' work into the same surface does
	// not hold this one. NULL or version < 3: never busy (that Metal then waits for the GPU before it says "scheduled").
	bool (*busy)(IOService *fb, uint32_t sid, uint64_t *mark);
};
// The busy op, if the table has one.
static inline bool (*anaScanoutBusyOp(const AnaScanoutOps *o))(IOService *, uint32_t, uint64_t *)
{
	return o && o->version >= 3 && o->size >= offsetof(AnaScanoutOps, busy) + sizeof(void *) ? o->busy : nullptr;
}

// The provider's side of the busy op: one mark per (surface, submission number) outstanding. Not locked: the provider
// holds its own lock around every call. `now` and `stale` are mach_absolute_time units; a mark older than `stale` (a
// server that died or lost an IDLE) counts as gone, so it cannot hold the display back for good.
struct AnaBusyMarks {
	enum : uint32_t { kN = 64 };
	struct { uint32_t sid; uint64_t seq, at; } m[kN];
	void reset() { for (auto &e : m) e = {}; }
	bool live(uint32_t i, uint64_t now, uint64_t stale) const { return m[i].sid && now - m[i].at < stale; }
	// false: no room (the caller waits for its GPU instead)
	bool add(uint32_t sid, uint64_t seq, uint64_t now, uint64_t stale)
	{
		for (uint32_t i = 0; i < kN; i++)
			if (!live(i, now, stale)) {
				m[i] = {sid, seq, now};
				return true;
			}
		return false;
	}
	void remove(uint32_t sid, uint64_t seq)
	{
		for (auto &e : m)
			if (e.sid == sid && e.seq == seq) {
				e = {};
				return;
			}
	}
	// the busy op (above)
	bool busy(uint32_t sid, uint64_t *mark, uint64_t now, uint64_t stale) const
	{
		const uint64_t before = *mark;
		bool any = false;
		for (uint32_t i = 0; sid && i < kN; i++) {
			if (m[i].sid != sid || !live(i, now, stale)) continue;
			if (!before) {
				any = true;
				if (m[i].seq > *mark) *mark = m[i].seq;
			} else if (m[i].seq <= before)
				return true;
		}
		return any;
	}
};

// What a consumer checks before it uses a table.
static inline bool anaScanoutOpsValid(const AnaScanoutOps *o)
{
	return o && o->magic == kAnaScanoutMagic && o->version >= 1 && o->size >= offsetof(AnaScanoutOps, setEvents) + sizeof(void *);
}
#endif
