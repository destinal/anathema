# Open questions and contradictions (for aiyan, via the coordinator)

Drafts: `RELEASE-NOTES-beta1.md`, `KNOWN-LIMITATIONS-beta1.md`. Evidence per claim: `SOURCES.md`.
Text-installer facts were read from `tools/m27/online` at `ac6a5f14` (branch `agent/online-installer-beta1`) and from the test8 build description; nothing about the text image was run by us.

## Answered in hub #1533 (taken into the drafts)

- Files (hub #1567, release `installer-v0.1.0`): `anathema-online-installer-0.1.0-x86_64.img.zst` / `.zip` and `anathema-online-installer-0.1.0-text-x86_64.img.zst` / `.zip`, each with its licence pack, one `SHA256SUMS`. No Windows tool is named as tried.
- PR #330 is not part of beta 1: the links to it and the comparison with it are gone; the release notes now carry the steps for both installers.
- Text installer: menus 6 and 8 ship, menu 7 is hidden. The erase-unfinished-install path, the log copy in `logs/` and the menu-8 number come with the rebuilt text image; those passages and that image's checksums are [TO FILL].
- `cpus=1` stays for beta 1; the limitations page says it is deliberate.
- Ethernet: see the table in the limitations page and B6 below.

## A. Still open

1. **Text installer: bystander drive.** Was a second, populated drive attached in a full run and compared afterwards? The "what has been tested" table leaves that cell open.
2. **Text installer: remote access.** Is there any (ssh, a root password, a serial login) that the notes should mention next to the graphical installer's debug-port note? We found none in `build.sh` at `ac6a5f14`.
3. **Names of the two licence packs** on the release page.
4. **AMD.** The hardware table inside the companion app (`compat.json`, kdk "26C5056a") still says "no AMD machine has booted yet"; PROGRESS.md has the Ryzen 5 5500 at the desktop. The drafts say nothing AMD-specific. Is there an AMD sentence you want?
5. **Graphics.** `limits.json` in the bundle says "No GPU acceleration"; PROGRESS.md has partial Metal on one HP (UHD 630, PR #57, older build). Is any acceleration in the beta 1 engine? The drafts say none.
6. **The companion app.** The engine installs `/Applications/Anathema.app`, but we never opened it in an installed beta 1 system, so "Report a problem" does not mention it. Add it once someone has seen it open?
7. **When the text image is rebuilt:** its `.zst`, `.zip` and licence-pack checksums, the menu-8 minimum, and one sentence each on the erase path and on `logs/`.

## B. Things the drafts state that you may not expect

1. **Sound.** "Expect no sound; a driver is included but has only played in a virtual machine". AnathemaHDA is in the bundle and in the kext list, and `limits.json` says "No sound on real hardware".
2. **`limits.json` says "No driver for most Ethernet controllers"**, which reads worse than what the bundle carries. The app's list may want an update.
3. **Login name (graphical).** The login window shows the short user name, not the full name typed in the installer (seen in the release run: "ada"). Fix is #367, after beta 1.
4. **Text installer needs a completely empty drive** for menu item 4 (no partition table, no signatures). For a tester with a used SSD that is the first wall they hit. A one-line "how to wipe a drive" would help; we did not write one because we have not tested a method with the text image.
5. **Safe mode has two meanings in the hub.** The drafts use "safe mode" only for the graphical installer's S key, and call the text installer "the fallback".
6. **RTL8125 and RTL8126.** AnathemaRGE is on main but not among the nine kexts of test8. What beta 1 has instead is Apple's own `com.apple.driver.AppleEthernetRL`: the engine puts it into the kernel collection whenever one of our Ethernet drivers is in the bundle (`kc.rs`, `NET_ROOTS`), and its Info.plist (KDK 26C5056a; the x86_64 slice is there) matches `0x812410ec&0xfffcffff`, that is 10ec:8124 to 10ec:8127, so both RTL8125 and RTL8126. The engine's hardware table lists only 10ec:8125 ("Apple driver: not tried on real hardware"), so "Check this PC" says "no driver yet" for an RTL8126 although the driver would match it. The page lists RTL8125 as "driver included, not tried on a real PC" and leaves RTL8126 under "any other chip". No run of either card is on record.
