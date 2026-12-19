# Proposal: SURFACE_WRITE_FENCE for AnathemaGPU 1.1

Status: **accepted** into AnathemaGPU 1.1 by the NVClean team (NVClean b1cb771: selector 0x4a, feature bit 18, ABI
minor 1, plus GETPARAM SURFACE_FENCE_BUDGET_NS 0x109 and SURFACE_FENCE_PENALTY_NS 0x10a). The binding text is now
`GPU-INTERFACE.md` section 6a and `src/uapi/AnathemaGPU.h`; this file is kept as the record of why. Where the two
disagree, the header wins. The "trust bit 18 only with AGPU_DRIVER_NOUVEAU" rule below no longer applies.

## Why

The accelerator family waits for each display-pipe plane's last-write event before it runs `performTransaction`
(gpu-cleanroom spec 15 2.2). Only IOAccel channels arm those events. NVK/AnathemaMetal work goes through our user
client, not through IOAccel channels, so the events never wait for anything: a transaction is performed as soon as it
is queued, whether the GPU has finished rendering into its IOSurface or not. The CPU copy (AnathemaNouveau today) or a
flip (later) can then show a stale or half-drawn frame. CoreDisplay passes no fence with a transaction (spec 15 2.1),
so the kernel has to learn from the producer which GPU work writes which surface. DESIGN.md 2.4 calls the kernel side
the surface fence registry.

## The call

| Sel | Call | Arguments |
|---|---|---|
| 0x4a (proposed) | SURFACE_WRITE_FENCE | struct in `agpu_surface_write_fence[n]`, 1 <= n <= SYNC_MAX |

```c
#define AGPU_FEATURE_SURFACE_WRITE_FENCE (1ull << 18)   /* proposed */
struct agpu_surface_write_fence {                       /* 24 bytes */
    uint32_t surface_id;      /* IOSurfaceGetID; 0 is refused */
    uint32_t plane;           /* 0: the whole surface (the only value 1.1 takes) */
    struct agpu_sync sync;    /* the write is done when this is reached: BINARY = point 1, TIMELINE = timeline_value
                                 (not 0); handle 0: forget this connection's write fences on the surface */
};
```

- ABI minor 1.0 -> 1.1, feature bit 18. A 1.0 driver answers `kIOReturnBadArgument` for the selector and has the bit
  clear; user space checks the bit. Until 1.1 is published, user space trusts bit 18 only with
  `AGPU_PARAM_DRIVER == AGPU_DRIVER_NOUVEAU`, so that NVClean can still give the bit another meaning.
- Use: after the EXEC (or VM_BIND, or SYNC_SIGNAL) whose signal marks the end of the writes, and before the surface is
  handed to the display (IOPresentment/CoreDisplay, or `IOSurface` handed to WindowServer). NVK's Darwin WSI and
  AnathemaMetal's present path call it with the same sync point they signal. A call before the EXEC is also allowed:
  the point only has to be reached eventually.
- Entries are checked first and applied only if all are good; a failed call changes nothing.
- Errors: `kIOReturnBadArgument` (size, surface 0, plane, flags, timeline point 0), `kIOReturnNotFound` (a sync
  handle this connection does not have; a surface the caller cannot look up, see Security), `kIOReturnNoResources`
  (the registry or the connection's share of it is full of fences not yet reached), `kIOReturnUnsupported` (bit clear).

## Semantics

- The display (the framebuffer's `show`, AnathemaGA through the AnaScanout contract) takes a snapshot of the surface's
  write fences when a transaction's plane is handed to it, and waits for all of them before it reads the pixels: on
  the card's display worker, never on WindowServer's thread and never with the family's lock held, in slices so that
  other display work runs in between.
- The wait is bounded by a frame budget (AnathemaNouveau: 50 ms after `show`, inside the family's 300 ms transaction
  watchdog). After the budget the frame is shown as it is, a rate-limited log line names the surface, and the writers
  that were late are not waited for for 1 s.
- **Multiple writers.** A surface may have up to 4 writers, one per sync object. A later point on a sync object already
  listed replaces the earlier one (a timeline that reached the later point has reached the earlier one), whichever
  connection registers it. The surface is ready when every listed point is reached. A fifth sync object replaces the
  one registered longest ago (its writes are then not waited for): producers should funnel the writes into one surface
  through few timelines (normally one per queue).
- **Lifetime.** An entry goes when its point is reached (pruned whenever the registry looks at the surface), when its
  connection clears it (handle 0) or closes, after 5 s, or when the surface ID is seen with a different trace ID (a
  recycled ID; only when the driver can look surfaces up). The registry holds a reference on the sync object, so a
  destroyed handle does not leave a dangling entry. Per device at most 4096 surfaces, per connection 1024 writer
  entries.
- **Surface identity.** Surfaces are named by IOSurface ID, which is what the display pipe has (the transaction's plane
  IOSurface). IDs are recycled; with lookup available the trace ID tells surfaces apart, without it an old entry is
  normally reached and pruned long before the ID is reused, and the bounded wait limits the harm if not.

## Security

- **Only surfaces the caller can access.** A driver that can look IOSurfaces up in the kernel must look the surface up
  in the caller's task (the same check as BO_FROM_IOSURFACE) and refuse with `kIOReturnNotFound` otherwise.
  AnathemaNouveau's default build has no IOSurface lookup (no public kernel header declares `IOSurfaceRoot`'s lookup),
  so there the ID is taken from callers the open rules let in (root, WindowServer's user, the console user). What a
  wrong or hostile entry can do is bounded on the display side: it delays a frame by at most one frame budget, then
  its connection is not waited for for a second, so a writer that never signals costs at most ~5% of frames
  (50 ms per second), and its entries expire. It cannot make the display read or write memory: the registry only holds
  sync references, never pages.
- A caller can only name its own sync handles (handles are per connection); a sync shared by export/import is a
  capability the importer was given.
- The registry is bounded per device and per connection (above), so a client cannot grow kernel memory without limit.

## Shared with other drivers

The registry (`src/kext/surffence.{h,cpp}`) depends only on the timeline syncs (`gpusync`), like `gpusync` itself.
NVClean can take it unchanged. An AnathemaVirtGPU-style driver would need it only for frames the CPU copies: its
zero-copy flip is ordered behind the 3D submissions on the host's queue, and AnathemaGA has no other content signal
(checked: the pipe waits on nothing but the family's unarmed events).

## Open points for the NVClean team

1. Selector and bit numbers, and whether the call should instead be an optional array in EXEC
   (`written_iosurfaces[]`, as DESIGN.md 5.2 first sketched): EXEC would save a call per frame, but a separate call also
   covers writes signalled by VM_BIND, SYNC_SIGNAL (CPU writes) and imported syncs.
2. Whether the budget and penalty should be device parameters (GETPARAM) so user space can tell what it gets.
3. Whether a WAIT_SUBMITTED-style rule is wanted (refuse a fence whose point no submission is known to signal yet).
