# Plan: an updater that brings macOS itself up to date (for the owner and aiyan, 2026-12-23)

Today the companion app can only change the files on the boot partition. Fixes in the translated programs, the shared cache or our own settings never reach an installed PC. This plan closes that gap. It comes after 0.1.3 and doesn't hold it up. Nothing here is built yet, except a tool that finds single files in Apple's package.

## What it has to do (aiyan, #2301, and the owner)

1. **Never Apple's software update.** Anathema ships every update itself, through the companion app.
2. **The person's files and accounts are never touched.** The old system stays until the new one has reached the login window and two steady minutes have passed (#452). We keep it longer, until the next update, so "Undo" works later too.
3. **A power cut at any moment ends in the old system or the new one,** never between.
4. **Signed by us, nothing from Apple in our downloads.** What is needed from Apple is fetched from Apple.
5. **Space and time are said before it starts,** and it refuses if there isn't enough space.
6. **One step from every version since beta1,** or an honest "please install again".

## How big an update is

I compared every file of a 0.1.2 installation with one built from main plus #414 (about 480,000 files each). Apart from files macOS writes itself, these differ:
- 1,070 programs translated by m27aot (3.4 GB)
- 2 of the shared cache's files, a few bytes and the signature in each
- about 10 small files: our app and helper, one start script, a few settings and jobs switched on or off

On the boot partition: loader, kernel collection, boot arguments. So nearly all of the work is translating programs, and nearly all of macOS stays as it is.

0.1.0, 0.1.1 and 0.1.2 are alike here: none has the list of system programs (#269) or the translator fixes of #432. The first update therefore translates all programs anew.

## What we ship

About 100 MB (estimate), signed with the release key like today's updates:
- m27aot and its runtime, our kexts, loader, app and helper
- the shared cache patches (place, expected bytes, new bytes) and our small files
- an index that says where Apple's originals are inside Apple's package (names, positions, hashes)
- the list of the new version: for each changed file its path, owner, mode, **the exact hash it must have**, and how it is made: translate, patch, ours, or remove

## What happens on the PC

1. **App first.** The app updates itself and its helper. Every version since beta1 has the code for that, but no app update has been published yet, so this path is untested on real installations.
2. **Check.** The helper compares the system with the list. It says how much it will download, how much space it needs and about how long it takes. If a system program is not one we know, it stops and names it.
3. **Prepare, while macOS runs.** Fetch from Apple, translate at low priority, put every new file into a root-only folder on the same volume, and check each one against its hash. Nothing in use changes. It can be paused, and a power cut only costs the work since the last finished file.
4. **Switch, at the next start.** Our script that already runs before any macOS service does this. New and old file trade places in a single step each (`RENAME_SWAP`), so no file is ever missing. Then the boot files change by the safe swap (agent/esp-safe-swap), and the PC restarts once more.
5. **Confirm.** Login window plus two steady minutes, as in #452.

**Way back.** After three starts without confirmation the loader puts the old boot files back, as today. The script sees that and swaps the old programs back in before any service runs. "Undo" in the app goes the same way.

**Power cut.** The disk can be halfway through the swaps, but no service ever starts in that state: the next start finishes the swaps, or takes them back, first. This has one weak spot: launchd, the shell and the shared cache have to run far enough in a mixed state to reach our script. Every release therefore has to pass a test that cuts the power after each of these swaps.

## Why files in place

| Way | Why not |
|---|---|
| APFS snapshot | Our installations keep system and personal files on one volume. Going back would take the person's files back too. |
| Second system volume | About 25 GB more. Personal files would have to move, or the old volume would have to become macOS's data volume, which our installations don't have today. It would make the switch one single step, so it's worth a look for later new installations. |

## Space and time

| | Amount | From |
|---|---|---|
| Download from Apple | 3.5 GB for all programs, plus 0.24 GB for the kernel files (installer: about 10 GB) | measured on the package, not downloaded that way yet |
| Free space needed | about 12 GB while preparing, 5 GB afterwards | estimate |
| Translating | 8 min on a real 4-core PC with nothing else running | measured, Dell, 0.1.2 installation |
| The same in the background | 10 to 30 min | estimate |
| Not usable | two restarts, about 2 min | estimate |

If Apple's originals stay on the disk (1.6 GB), later updates need no download from Apple for them.

## Security

Nothing is relaxed. The helper accepts a file only if it has exactly the hash in our signed list, also the ones the PC translated itself. This needs m27aot to give the same bytes on every PC; that has to be proven first. The script at startup only touches paths from the signed list. The release tool refuses paths in home folders and the account database.

## What has to be tried first

1. Does m27aot run on an installed Anathema, and give the same bytes as on Linux? If not, the plan changes.
2. Do old and new parts mix far enough to reach our script?
3. Can the helper write the boot partition that early in the start?
4. Items in the keychain saved under 0.1.x may be tied to the old programs, so macOS may ask for the password again. If so, the app has to say it before the update.

Then: a prototype on small test systems, cuts at 100 and more points, and one full run from 0.1.2: update, desktop, apps, crash count against a new installation, undo. Every difference between the updated and a newly installed system gets explained.

## Decisions

1. **Keep Apple's originals on the disk (1.6 GB)?** I recommend yes, with a switch to remove them.
2. **Apple's licence:** it was accepted during installation. I recommend showing it again before the first download.
3. **"Please install again"** for test builds, the opt-in GPU builds and systems whose programs were changed by hand. Released versions since beta1 get one step. Is that acceptable?
4. **Before the first such release, release/0.1.2 has to be merged into main.** Main lacks fixes that 0.1.2 has (sleep settings that survive a restart, the keyboard layout chosen in the installer). An update made from main would take the first one away again.
