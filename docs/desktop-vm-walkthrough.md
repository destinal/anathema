# macOS 27.3 desktop in QEMU on Linux: what we did (2026-12-13/14)

A record of one night's work that took a headless macOS 27.3 (26C5056a) guest to a usable desktop with VirtIO
devices, working crash reports, Spotlight, JIT and a third-party browser. It is written so someone else can get
to the same point. It says what is in git, what was only done by hand inside the guest, and what is still broken.

Nothing here is on upstream `main`. The code is on `dev/netshadow` of the dev repository (tip `f646632`).
The by-hand guest steps are in no pipeline yet: a fresh image needs them again.

Paths below use `$H` for the VM work directory and `$REPO` for the checkout. The guest is reached with adb over a
VirtIO console (`adb -s 127.0.0.1:6555 shell`, root, **no authentication: keep it on loopback**).

## 1. What you end up with

| Area | State | How |
|---|---|---|
| Boot | up in 16 to 19 s, 4 CPUs | own UEFI loader on a FAT stick image |
| Disk, network, sound | VirtIO (`virtio-blk-pci`, `virtio-net-pci`, `virtio-sound-pci`) | patched QEMU 11.1.4 |
| Debug shell | adb over a VirtIO console | `nocry-adbd` launch daemon + host bridge |
| Desktop | WindowServer, loginwindow, Dock, Finder, auto-login | two launchd jobs enabled by hand |
| Crash reports | `.ips` files are written again | three jobs re-enabled by hand |
| Audio daemon | `coreaudiod` runs | one HAL plug-in moved away by hand |
| Third-party apps | load their own frameworks | new kext `AnathemaAMFI` |
| JIT (`MAP_JIT`) | works for every process | entitlement deny list in the loader |
| Chrome 159 | runs with V8 JIT, loads HTTPS pages | needs `--no-sandbox --use-mock-keychain` |
| Spotlight | `mds` stays up; searches returned nothing when last checked | Data volume by hand + m27aot fixes |
| Emulated Wi-Fi card | driver attaches, firmware loads; join not tested on 11.1.4 | QEMU patch + `M27_WIFI=native` stick |

## 2. Commits (branch `headless`, pushed as `dev/netshadow`)

| Commit | What |
|---|---|
| `895100a` | adb over a VirtIO console instead of the PCI 16550 |
| `d3d4f16` | m27aot: uncaught exception under a libdispatch callout terminates cleanly |
| `67a0bf0` | `91-headless-vm.sh`: custom QEMU, visible window, modern VirtIO, persistent/VirtIO system disk; extra kext roots |
| `a5d1476` | QEMU patch: emulated Intel AX200 Wi-Fi card |
| `3c14ae9` | m27aot: `SIOpenIndex` / `SICreateNewIndex` take a 24-byte struct by value |
| `ee586c4` | kext `AnathemaAMFI`: answers dyld's launch policy (**relaxes a security check**) |
| `c328128` | loader: AMFI stand-in denies 37 boolean entitlements (JIT fix) |
| `e18147e` | m27aot: `SIUserCtxCreate`, seven `MDPlist*` functions, large structs, 512 stack words |
| `f646632` | QEMU: VirtIO capability-order patch joins the AX200 patch series, build pins v11.1.4 |

## 3. Build the pieces

### 3.1 QEMU with both patches

    $REPO/tools/qemu/ax200/build.sh      # clones QEMU v11.1.4, applies patches/0001 and 0002, builds

- `0001-hw-net-intel-ax200-model.patch`: emulated Intel AX200 (`-device iwl-ax200`), GPL-2.0-or-later.
- `0002-hw-pci-capabilities-ascending.patch`: links PCI capabilities in ascending order. Without it macOS does not
  find the modern VirtIO capabilities and the VirtIO disk, network and sound devices do not work.
- A diff of the QEMU we ran against the stock 11.1.4 tarball shows `hw/pci/pci.c` as the only change besides the
  Wi-Fi model: no other QEMU patch is needed.

### 3.2 The stick (loader, kernel, kext collection)

    cd $REPO
    M27_KEXT_LINUX=1 WORK=$T SDK=$HOME/m27/sdk/MacOSX.sdk M27_HEADLESS=1 M27_NET=1 M27_CPUS=0 \
      KEXTLD=/path/to/anathema-kextld bash tools/m27/r273/pipeline/70-stick-portable.sh

- Add `M27_WIFI=native` for the Wi-Fi driver (`AnxWiFi80211`); it downloads Intel's firmware, hash-checked.
- `M27_AMFI_POLICY=0` leaves the `AnathemaAMFI` kext out.
- **The stick must carry the guest volume's UUID.** The build writes its own; replace it or the guest hangs at
  "Still waiting for root device":

      export MTOOLS_SKIP_CHECK=1
      mtype -i stick.img ::/anathema/xargs.txt | sed -E "s/boot-uuid=[0-9A-F-]+/boot-uuid=$(cat $H/uuid)/" \
        | tr -d '\n' > x.txt && mcopy -o -i stick.img x.txt ::/anathema/xargs.txt

### 3.3 Start the VM

    env WORK=$H DEBDIR=$H NAME=hlgui WAIT=120 SNAPSHOT=off QEMU=/path/to/patched/qemu-system-x86_64 \
      DISPLAY_MODE=gtk VSER_OPTS= TARGET_DEV=virtio-blk-pci BRIDGE=$REPO/tools/m27/adbd/adb-serial-bridge.py \
      QEMU_EXTRA="-netdev user,id=vn -device virtio-net-pci,netdev=vn -audiodev pipewire,id=a0 \
        -device virtio-sound-pci,audiodev=a0 -device usb-kbd,bus=xhci.0,port=3 -device usb-tablet,bus=xhci.0,port=4" \
      bash $REPO/tools/m27/r273/pipeline/91-headless-vm.sh start

Stop cleanly: `adb shell 'sync; sync; shutdown -h now'`, wait for the QEMU process to exit, then `... stop`.

## 4. Steps done by hand inside the guest (not in any pipeline)

Run as root over adb. Each one is needed again on a fresh image.

1. **Desktop on.** The headless image disables the two jobs:

       launchctl enable system/com.apple.loginwindow
       launchctl enable system/com.apple.WindowServer
       shutdown -r now

2. **adb on the VirtIO console.** Point the daemon at the VirtIO port:

       plutil -replace ProgramArguments -json '["/usr/local/sbin/nocry-adbd","--tty","/dev/cu.adb"]' \
         /Library/LaunchDaemons/com.anathema.nocry-adbd.plist

3. **Crash reporter back on.** The image had three job files renamed to `.off`:

       D=/System/Library/LaunchDaemons; A=/System/Library/LaunchAgents
       for f in $D/com.apple.ReportCrash.Root.plist $D/com.apple.osanalytics.osanalyticshelper.plist \
                $A/com.apple.ReportCrash.plist; do [ -f $f.off ] && mv $f.off $f; done
       launchctl bootstrap system $D/com.apple.ReportCrash.Root.plist
       launchctl bootstrap system $D/com.apple.osanalytics.osanalyticshelper.plist

   Reports land in `/Library/Logs/DiagnosticReports` and `~/Library/Logs/DiagnosticReports`.

4. **Audio daemon.** `coreaudiod` only stayed up with `MacAudio.driver` out of
   `/System/Library/Audio/Plug-Ins/HAL` (it sits in `/var/tmp/hal` on our guest). The other nine plug-ins,
   including `AppleVirtIOSound.driver`, stay.

5. **Stand-in Data volume (Spotlight needs it).** 27's `mds` takes `/` as the boot volume only when
   `/System/Volumes/Data` is a different filesystem; otherwise it asserts "Expected boot data disk to be non-null".

       C=$(diskutil list | awk '/synthesized/{print $1}' | head -1 | sed 's|/dev/||')
       diskutil apfs addVolume $C APFS AnxData -nomount
       mount_apfs /dev/<new slice> /System/Volumes/Data
       U=$(diskutil info /System/Volumes/Data | awk -F': *' '/Volume UUID/{print $2}')
       echo "UUID=$U /System/Volumes/Data apfs rw,nobrowse" >> /etc/fstab

   This is a stand-in, not the real System/Data volume-group layout. That layout is still to be planned.

6. **Rebuilt `mds`.** Recompile `mds` with an m27aot that has `3c14ae9` and `e18147e` and replace
   `/System/Library/Frameworks/CoreServices.framework/Versions/A/Frameworks/Metadata.framework/Versions/A/Support/mds`,
   then `launchctl bootout` / `bootstrap` `com.apple.metadata.mds`.

7. **The `dyld[pid]: open() failed due to 2` line on every program start.** dyld looks for the x86_64 shared cache
   where a real 27 keeps it:

       mkdir -p /System/Cryptexes/Rosetta/System/Library
       ln -s /System/Library/dyld /System/Cryptexes/Rosetta/System/Library/dyld

   This has nothing to do with Rosetta translation: nothing is translated on this system.

8. **Lock screen after every auto-login.** If the screen was locked before a shutdown, loginwindow remembers it:

       defaults write /Library/Preferences/com.apple.loginwindow autoLoginUserScreenLocked -bool false

9. **Login keychain.** The login keychain was recreated so it unlocks with the account password. The deeper cause
   is unchanged: there is no AppleKeyStore, and the hardware UUID is not stable across boots. Apps that insist on
   the keychain still complain (Chrome needs `--use-mock-keychain`).

10. **Chrome.** `hdiutil attach` does not work in the guest (no disk image driver), so the app was unpacked from the
    `.dmg` on the host with 7z and streamed in as a tar. A small launcher app,
    `/Applications/Chrome for Anathema.app`, starts it with `--use-mock-keychain --no-sandbox`.

## 5. Root causes worth knowing

- **Apps could not load their own frameworks.** dyld asks a MAC policy named "AMFI" what a program may do
  (`__mac_syscall("AMFI", 0x5a)`). AMFI is linked without code, the call failed, and dyld denied every
  `@executable_path` / `@rpath` load. `AnathemaAMFI` registers a policy of that name and answers that one call.
  The handler belongs in slot `0x3a8` of the policy operations; slot `0x388` is a check the kernel runs on every
  policy, and answering there kills every launchd job.
- **`mmap(MAP_JIT)` returned EINVAL.** The loader's AMFI stand-in answered "held" to every boolean entitlement, so
  exec marked every process `com.apple.security.cs.single-jit` and the kernel refused a second JIT region. Found by
  single-stepping the failing `mmap` over QEMU's gdb stub. The 27.3 kernel asks about 142 boolean entitlements; the
  loader now denies 37 that restrict or reclassify their holder (`AMFI_DENIED_ENTITLEMENTS`). The list is a manual
  pass, not per-program truth: `jsc` and WebKit's WebContent really hold single-jit and lose that hardening.
- **Finder beach ball.** Finder blocks in a Spotlight query while `mds` crash-loops. Causes: no separate Data
  volume, then by-value struct arguments that arm64 passes by reference and x86_64 on the stack
  (`SIOpenIndex`, `SICreateNewIndex`, `SIUserCtxCreate`, the `MDPlist*` family).

## 6. Still broken or unverified

- Chrome with its own sandbox on: GPU and network helpers exit with code 5. Cause not found.
- Keychain: no AppleKeyStore; hardware UUID changes per boot.
- Spotlight: `mds` runs, but `mdfind` returned nothing when last checked.
- Wi-Fi on QEMU 11.1.4: driver attaches and loads firmware in a test guest; scan, join and traffic not tested there.
- Disk images do not attach (`hdiutil attach`: Device not configured).
- Our guest's system volume is full (about 265 MB free, 100% used).
- Steps in section 4 are not in the image pipeline.

## 7. Debugging tools that paid off

- `sample <process>` in the guest: showed Finder's main thread stuck in `MDQueryExecute`.
- `fs_usage -w -f pathname` in the guest: showed the path dyld failed to open.
- QEMU `-gdb tcp:127.0.0.1:PORT` on a second, hidden test VM: hardware breakpoint in the kernel, single-step, map
  addresses with the KDK kernel's symbols. Use `set architecture i386:x86-64` when attaching at reset.
- A second VM on a copy-on-write overlay for every risky stick or loader, before touching the desktop VM.
