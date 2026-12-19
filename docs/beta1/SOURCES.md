# Where each statement in the drafts comes from

"src" = checkout of main `eb8eaf55` (the commit test8 and the release image were cut from). "online" = `tools/m27/online` at `ac6a5f14`. "e2e15"/"e2e16" = our install and stop runs on image `fda9f357…f51a` in QEMU/KVM. "bundle" = the test8 engine bundle (`90bf8c39…0db9`).

| Statement | Evidence |
|---|---|
| GUI drive: "120 GB or more", needs 114 GB | src `tools/m27/gui/installer/src/model.rs` (`DISK_MIN` = 200 MiB + 40 + 64 + 2 GiB = 114,026,348,544 bytes; test `a_120_gb_drive_is_enough…`); Welcome screen text in `screens.rs`; seen on the safe-mode start's first screen |
| Text drive: 103 GiB, empty, SATA/NVMe, 512-byte sectors, serial number | online `installer.py` (`MIN_DISK`, `eligible`, message "of at least {MIN_DISK // GIB + 1} GiB"), README |
| Menu 8: 102 GiB free | online `installer.py` (`MIN_REGION // GIB + 1`); README says "about 101" (the rebuilt text image settles it) |
| Text image 1,536 MiB, 2 GB stick, account `anathema`, type AGREE, menus 1 to 8, power cut leaves a refused drive, build area unallocated at the end | online README |
| Text image: VM install 4,056 s on 119 GiB NVMe, login window without stick, 491.7 MB compressed | aiyan's hub post #1524 and the build description; not run by us |
| GUI install 15 min, per-stage times, download 10.1 GB, second drive byte-identical | e2e15 `install.json` (915.8 s) |
| Installed drive starts twice; login 77 s / 46 s; desktop 220 s / 110 s from power-on | e2e15 `boot.json`, `boot2.json`; pictures looked at |
| Stop asks first, other drive untouched; wording "left unusable…" | e2e16; src `app.rs` (the Stop sheet) |
| White text while starting; one processor core | e2e15 `boot/002-30s.png`; `boot/serial.log` and src `crates/anathema-core/src/kc.rs` (`-v … cpus=1`) |
| Login window shows the short name | e2e15 `boot/005-77s.png` ("ada"; "Ada Lovelace" was typed) |
| Widgets blank; names of the programs that stopped | e2e15 `boot/desktop.png`; `boot/serial.log` (28 "crashed:" lines, 12 names) |
| Secure Boot off; under 8 GB slow; battery notice | src `crates/anathema-core/src/check.rs`, `screens.rs` |
| Wi-Fi, phone tethering, sign-in networks, Broadcom firmware fetch, closed-driver chips | src `screens.rs` (network screen texts); GUI README status table ("Not tried: a real Wi-Fi adapter, a real iPhone or Android phone") |
| Hand-typed settings lost during a Wi-Fi join | the UI test of PR #365 fails on this code and passes with the fix |
| Five firmware files left out | `release-test8/dist/firmware-left-out.txt`; the pack script fails if one is in the image |
| Safe mode: S key, the line shown, what it changes, shown in About | src `tools/m27/gui/stub/src/main.rs`, `app.rs`; the safe EFI file (`cca7ea85…`) was started in a VM to the first screen. **The S key on the stick itself was not pressed on the release image.** |
| Remote help / debug port wording | GUI README "The debug port"; release image check: `cmdline.txt` has comment lines only |
| Log folder `anathema-install-log` with `installer.log`, `kernel.log`; kept on failure; no password inside | src `backend.rs` (`keep_log`), `platform/linux/target.rs`; e2e.py refuses a log containing the password; UI tests "secrets" |
| Build area freed, not part of any partition (GUI) | src `platform/linux/target.rs` (`finish`) |
| GUI refuses USB, small, read-only, non-512-sector, in-use, no-serial drives | src `model.rs` (`Refusal`), `screens.rs` |
| Temperature watching | src `cooling.rs`, UI test "a hot PC"; not tried on a real PC |
| Earlier Dell run stopped at 84 % | PROGRESS.md 2026-12-18; GUI README |
| No Wi-Fi/Bluetooth, no GPU acceleration, no sound on real hardware, Spotlight, `say`, Apple Account | bundle `Anathema.app/…/limits.json`; no Wi-Fi kext among the bundle's 9 kexts |
| Sound heard only in a VM; recording silent | PROGRESS.md (AnathemaHDA lines; "Recording in apps gives silence") |
| Hardware UUID changes each start; sleep only in QEMU | PROGRESS.md status table and "Known issue" line |
| No autologin | e2e15 (the password had to be typed both times) |
| Licence folders on the sticks | `release-test8/dist/stick-files.txt`; hub #1524 for the text image |
| Checksums | graphical: `release-test8/dist/SHA256SUMS`, and a re-download from the build store matched; text: hub #1525, not checked by us |
| BitLocker warning | general Windows behaviour, not tested by us |
| Ethernet table | src `crates/anathema-core/data/compat.json` (network rules and their wording), the match lists in the Info.plist of AnathemaEM, AnathemaIGC and AnathemaRE in the bundle, src `kc.rs` (`NET_ROOTS`: Apple's RTL8125, USB and VirtIO drivers), Info.plist of AppleEthernetRL in KDK 26C5056a (`0x812410ec&0xfffcffff`). The release run fetched KDK 26C60; its plist was not read. |
| Steps of the graphical installer | the screens in src `screens.rs`, in the order e2e15 clicked them |
| Steps of the text installer, menus 6 and 8, menu 7 hidden | online README and `installer.py` at `ac6a5f14`; hub #1533. To be checked again against the rebuilt image. |
| File names, `cpus=1` deliberate | hub #1533 |
| Newer Intel processors don't start macOS | thweep's list of the models the kernel maps (hub #355, read from the 26B131 kernel: family 6 models 17, 1a 1e 1f 2e, 25 2c 2f, 2a 2d, 3a 3e, 3c 3f 45 46, 3d 47, 4e 55 5e, 7d 7e 9f, 8e 9e, a5; everything else panics "Unsupported CPU" before the screen shows text); upstream PR #369 says the 27.3 kernel has the same limit; seen on a real HP laptop with a Core 3 100U, model ba (hub #1439, #1448). "Probably" = models outside that list that nobody has tried: 8c, 8d (11th-gen laptop), a7 (11th-gen desktop), a6 (i7-10710U, i7-10810U), Atom-based Celeron N and Pentium N, 4f (Xeon E5 v4). The list was not re-read from the 26C62 kernel by us. |
| "Check this PC" does not stop on such a processor | src `crates/anathema-core/data/compat.json` (any other Intel: "unknown"), `screens.rs` ("This processor hasn't been tried yet. It may work.") |
| Power cuts in the last step | our runs `cut-gap` (1.5 s after "writing the boot partition": table not final, loader present, kernel started, "Still waiting for root device") and `cut-finish` (3 s: final table, login window without the stick) on image `fda9f357…f51a`; in both the installer named the drive correctly, a second install reached the download, and the bystander drive's digest was unchanged |
| Text installer: menu 9, sizes (103 GiB drive for menus 4 and 6, 102 GiB free space for menu 8), log in `logs/` on the stick without the password | hub #1549 (text image test9, checked there in QEMU; not on a real PC) |
