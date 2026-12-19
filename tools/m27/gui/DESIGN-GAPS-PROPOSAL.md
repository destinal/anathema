# Proposal against apps/shared/DESIGN-GAPS.md: what the graphical installer adds and where it differs

The graphical installer (`tools/m27/gui`) follows `apps/shared/DESIGN.md`. It is a fourth kind of front end:
not an app in a window of a host OS, but the whole screen of the PC being installed, with a network wizard and
an internal-drive picker the USB installers do not have. This file lists (A) where the brand kit and DESIGN.md
differ and what was done, (B) components DESIGN.md has no entry for, in the same style, proposed as additions,
and (C) wording outside DESIGN.md's tables. Nothing here changes the three existing apps.

## A. Kit and DESIGN.md differ: the kit was followed

| Topic | Brand kit (edition 3) | DESIGN.md | Here |
|---|---|---|---|
| Warnings | red and white 45 degree hazard stripes down the left edge, in a 2 px ink box | red bar notice; "the hazard stripe box is retired" (section 1) | kit: stripes for warnings, the erase question among them. Notes keep DESIGN.md's ink bar. |
| Title bar | 30 high, an ink rule every 5 px over a 19 px band, caption 16 / 600 | 35 high, six rules 3 apart, caption 18 / 600 | kit |
| Buttons | 44 high | minimum 38 | kit |
| Chips | 2 px border, 14 / 600, "partly" on white | no border, 15, "Partly" on ink | kit; "Untested" (DESIGN.md only) gets a `line` border |
| Body line height | 1.5 | size x 1.17 | kit for sentences (20 and 18 pt); 1.17 kept for the headings |
| Pixelify | "never set a sentence we're saying in it" | helper lines and field problems in `sys-label` | kit: field problems and helper sentences are Garamond; Pixelify keeps names, numbers and chrome |
| Machine text | Martian Mono at 87 percent width | Martian Mono SemiExpanded | kit, as a fixed instance of the same font (the toolkit cannot set a variable axis) |
| Menu bar | part of the desk | none (the apps live in an OS window) | kit: this installer *is* the screen. It carries the mark and name (so the sidebar has no brand row), Keyboard and Shut down, and the status. |
| Dialog title | every window has a striped title bar | title in `sys-brand` inside the panel | kit |
| Tertiary text | ink-3 `#6B6B6E` | `muted` `#55555A` | DESIGN.md: ink-3 on the desk is 3.6 to 1, under its own 4.5 rule |
| Ink filter on display type | allowed | not used | not used (a CPU rasteriser; nothing blurred) |

If the owner prefers DESIGN.md's value in any row, it is one constant in `installer/src/theme.rs` or one
function in `widgets.rs`.

## B. New components, proposed for DESIGN.md section 5

1. **Menu bar** (full-screen front ends only). 34 high, `paper`, 2 px `ink` line under it. Left: the pixel mark
   at 1 pt per cell, "Anathema" in `sys-caption`, then items as system text without underline (hover `ink`,
   pressed `red`, the 2.5 focus ring). Right: status in `sys-body` `muted`, parts joined by `  /  `.
2. **Step list with a ninth state: none new.** The sidebar is DESIGN.md's, with this installer's eight names.
3. **Checklist, "later" rows.** 5.7 lists steps so far. The owner asked for the steps ahead as well: a later row
   has an 8 x 8 square outlined in `line`, text `muted`, and at the right, in `sys-label` `muted`, the time it
   is expected to take. A failed row has a `red` square and "stopped here".
4. **Wait block.** `voice-item` sentence, the indeterminate bar, `voice-small` `muted` "This takes a few
   seconds." Already described in 6.2 and 6.3; proposed as one named component.
5. **Network card.** The drive card (5.11) with signal bars at the left: four 4 px bars of rising height, `ink`
   when lit, outlined in `line` when not. Name in `voice-title`, under it `sys-label` "Password needed", "No
   password" or why it cannot be used. Right: `Join`, `Joining…`, `Connected` or `Unavailable` in `sys-body` bold.
6. **Drive map** inside a drive card: a 12 px bar with a 1 px `ink` border, each partition a piece in
   proportion, free space `paper`. The palette has no colours to spare, so pieces alternate `ink`, `muted`,
   `ink2`, `line`, and the selected card adds a legend (an 8 x 8 square in the same tone, `sys-label`): the
   tones are never the only signal.
7. **Field pairs and a tick as a radio.** Two fields side by side 16 apart (6.4 has this); the manual network
   form uses the tick square to choose between Cable, Wi-Fi and Phone.
8. **List box** (keyboard layouts): 1 px `ink` border, rows 34 high in `sys-body`, the chosen row `pale` with
   the word "Selected" at the right.
9. **The erase question as a dialog** instead of DESIGN.md's Confirm screen (6.7), at the owner's request:
   answered by a click, no typing. A window titled "Erase this drive?" with the hazard notice naming the drive
   (size and maker as its title; model, kind and the end of its serial number under it), the list of what is on
   it, and the buttons in 5.13's
   order: the danger button left, "Cancel" right as the default with the ring. The danger button has no ring
   here. It is not taken until two seconds have passed in which nothing was pressed.

## C. Words outside DESIGN.md's tables

- Step names and headlines: Network / "Get online.", Choose a drive / "Choose a drive.", Install / "Installing
  macOS." ("It stopped.", "Stopped."), Done / "Ready to start." The others are DESIGN.md's.
- 7.2 additions: `prepare` "Preparing the drive…", `write` "Finishing the drive…" (the boot partition and the
  partition table; the volume itself is written by the core, `build --target`).
- 7.2 change proposed: `apfs` "Saving macOS to the drive…" instead of "Writing the macOS volume…" ("volume" is
  jargon; asked for in the review of 2026-12-18). The other front ends would follow.
- 7.1 additions: a drive that changed between choice and confirmation uses `drive-gone`'s words with "drive";
  `space` says "The drive is smaller than this installation needs."
- 7.3 for internal drives: "This is the installer's own USB drive.", "This is a removable drive. macOS goes on
  an internal one.", "Use a drive of {size} or larger."
- The network wizard's sentences are in `installer/src/screens.rs` (`network*`, `wifi_gap`).

## D. Contract and events

Nothing parallel is kept: the installer reads `events.schema.json` events as they are, ignores what it does not
know, and its fake core uses `apps/shared/mock`'s license text, limitation list and sample PC. Two additions are
proposed to the schema (the core commits on this branch carry them): a `translator` event
(`backend`, `glue`, `clang`) before a build translates anything, and an optional `step` on `progress`.
