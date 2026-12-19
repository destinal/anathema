# Open questions and contradictions (for aiyan, via the coordinator)

Drafts: `RELEASE-NOTES-beta1.md`, `KNOWN-LIMITATIONS-beta1.md`. Evidence per claim: `SOURCES.md`.
Text-installer facts were read from `tools/m27/online` at `ac6a5f14` (branch `agent/online-installer-beta1`) and from the test8 build description; nothing about the text image was run by us.

## A. Needed to fill the [TO FILL] places

1. **File names and form on the release page.** Raw `.img` or `.img.zst`? If compressed, the checksum table lists both forms for now (GUI zst: `248d0e98a96ff7830bd0f1e842fdbafdb5da340ed571445e004952b26a1a9fab`, 133,054,301 bytes; raw `fda9f357…f51a`). Testers on Windows have no `zstd` by default.
2. **Is the text image built from `ac6a5f14` exactly?** All text-installer statements rest on that tree.
3. **Menus 6, 7 and 8 of the text installer in beta 1:** offered as is? The checklist says dual boot and menu 7 don't block. The draft calls 6 and 7 "experimental" and gives menu 8 a row with a [TO FILL] for the real-PC run.
4. **Menu 8's minimum:** the installer's message computes "at least 102 GiB of free space" (`MIN_REGION // GIB + 1`); the README says "about 101 GiB". The draft says 102. Which should the page say?
5. **Text installer: bystander drive.** Was a second, populated drive attached in the test8 run and compared afterwards? The draft leaves that cell open.
6. **Text installer: getting the log out.** `installer.py` writes `/run/anathema-install.log`, which is in memory and gone at power-off. Is there a way for a tester to save it (to the stick's FAT partition?), or should the notes just ask for a photo?
7. **Text installer: remote access.** Is there any (ssh, a root password, a serial login) that the notes should mention next to the graphical installer's debug-port note? We found none in `build.sh`.
8. **Writing the stick on Windows:** which tool has someone actually used with these images? We have not written a physical stick with either image yet (the Dell runs will be the first). The Linux and macOS `dd` lines in the draft are the usual ones; the macOS one is from the test8 description.
9. **The exact Ethernet list for macOS.** The bundle has AnathemaEM, AnathemaIGC and AnathemaRE. PR #330 lists "I210, I217 through I219, 82574L and similar, I225/I226, RTL8111/8168"; the checklist (#1442) also names RTL8125. Which list goes on the page? Until then the draft says "common Intel and Realtek chips" and points at "Check this PC".
10. **AMD.** The hardware table shipped inside the companion app (`compat.json`, kdk "26C5056a") still says "no AMD machine has booted yet"; PROGRESS.md has the Ryzen 5 5500 at the desktop. The draft says nothing AMD-specific. Is there an AMD sentence you want?
11. **Graphics.** `limits.json` in the bundle says "No GPU acceleration"; PR #330 says "software rendering or partial acceleration"; PROGRESS.md has partial Metal on one HP (UHD 630, PR #57, older build). Is any acceleration in the beta 1 engine? The draft says none.
12. **The companion app.** PR #330 tells testers to report through the Anathema app in macOS. The engine does install `/Applications/Anathema.app`, but we never opened it in an installed beta 1 system, so the draft's "Report a problem" does not mention it. Add it once someone has seen it open?
13. **Keep `cpus=1` for beta 1?** Every online-installer install starts macOS on one processor core (`crates/anathema-core/src/kc.rs`, the `xargs.txt` line; also in the serial log of our release-image start). PROGRESS.md records it as deliberate so far, and also a Ryzen 5 5500 that reached the desktop with 2, 4 and 12 threads on an older build. The drafts say "macOS uses one processor core". Should beta 1 stay on one core?

## B. Things the draft states that you may not expect

1. **Sound.** The draft says "expect no sound; a driver is included but has only played in a virtual machine". AnathemaHDA is in the bundle and in the kext list, and `limits.json` says "No sound on real hardware".
2. **`limits.json` says "No driver for most Ethernet controllers"**, which reads worse than what the bundle carries (Intel and Realtek drivers). The draft follows the bundle's kexts. The app's list may want the same update.
3. **Login name (graphical).** The login window shows the short user name, not the full name typed in the installer (seen in the release run: "ada"). Fix is #367, after beta 1.
4. **Text installer needs a completely empty drive** (no partition table, no signatures), and refuses its own half-prepared drive after an interruption. For a tester with a used SSD that is the first wall they hit. The draft says so plainly. A one-line "how to wipe a drive" would help; we did not write one because we have not tested a method with the text image.
5. **Safe mode has two meanings in the hub.** The draft uses "safe mode" only for the graphical installer's S key, and calls the text installer "the fallback".

## C. Contradictions with PR #330 (the install guide)

PR #330 describes a different way in: a desktop program (Windows, Linux, macOS) that downloads macOS, builds a 32 GB stick, and macOS then installs from that stick. The two beta 1 images are not mentioned in it. If all three ship as "beta 1", the guide and these notes need one sentence each that says which is which. Point by point:

| Topic | PR #330 | The two images (code, runs) |
|---|---|---|
| USB stick | 32 GB or larger | any size (graphical, 139 MiB image); 2 GB (text) |
| Second computer | needed, with 40 GB free | not needed |
| Download | about 19 GB | about 10 GB (10,108,272,640 bytes in our run) |
| Drive for macOS | "at least 64 GB" disk or partition | 120 GB drive (graphical); 103 GiB empty drive, or 102 GiB free space (text) |
| Network | "Wired Ethernet. Wi-Fi is not part of beta1" | true for macOS; both installers do offer Wi-Fi for the installation itself |
| Account | you choose user name and password | graphical: yes; text: the name is fixed, `anathema` |
| First start | the stick boots to the login window, you install from an app in macOS | the stick boots a small Linux installer; macOS first starts from the internal drive |
| Graphics | "software rendering or partial acceleration" | `limits.json`: no GPU acceleration |
| Sound | "HD Audio codec drivers are not in beta1" | AnathemaHDA is in the test8 bundle and the kext list (untested on real hardware) |
| Reporting | the companion app's Report screen | not checked in an installed beta 1 system (A12) |
| Known issue "compression freeze" | fixed in #328 | #328 is in test8; our release run logged 0 `cluster_pageout` lines |

Nothing in #330 contradicts the Secure Boot, UEFI, 8 GB or "stops at the login window" statements.
