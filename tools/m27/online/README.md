# Online installer for macOS 27.3

This experimental **1,536 MiB** UEFI image boots Debian into a text installer. A nominal 2 GB USB
is sufficient. The target PC needs no installed OS and no second computer during installation.
The USB contains the installer tools, drivers and compiler. The macOS files come from Apple's
catalog after license review. The engine fetches the matching kernel kit (KDK) itself.

> [!WARNING]
> Use a disposable test PC. Flashing the USB destroys its contents. Confirming installation erases
> a whole internal drive. Disconnect other disks and back up first. Anathema
> [relaxes macOS security checks](../../../ARCHITECTURE.md#security-limitations).
> There is no dual boot, rollback or automatic recovery of a failed install.

## Try the installer without installing

1. Verify the image with `sha256sum -c anathema-online.img.sha256` or compare
   `Get-FileHash .\anathema-online.img` with the supplied checksum.
2. Write the raw image to a disposable USB in disk-image mode. Select its UEFI entry in the boot menu.
3. Use **1** to see the engine's hardware assessment for the target OS. The Linux installer's
   networking drivers are separate. Wired Ethernet uses DHCP. Use **2** for NetworkManager's
   interface, including Wi-Fi when supported by the bundled drivers and firmware.
4. **3** tests Apple HTTPS. **5** searches the Apple catalog and retrieves the 27.3 license for
   review readiness. Neither starts the full package download or prepares any destination disk.
5. **0** powers off. These checks also work with the internal drives physically disconnected.

## Install on a blank test drive

**4** lists only empty, fixed SATA or NVMe devices with a serial number, 512-byte logical
sectors and at least 103 GiB (a nominal 256 GB SSD is a practical choice). The installer
refuses USB, hot-plug, read-only, partitioned, mounted or signature-bearing targets.
A disk containing an empty GPT still counts as partitioned and is listed as "still has a partition table", not offered.
Do not use a disk with data to keep.
A drive with no partitions and no signature is read at 18 places: if any of them holds data it is listed as "contains
data we don't recognise, may be encrypted" and not offered, here and in menu **6**. That is also what an old drive looks like
after its partitions were deleted: the files are still there. If you are sure nothing on it is needed, there are two ways on, and
with both everything on the drive is lost for good. The graphical installer can erase an internal drive that holds data, after
its own question (it takes no USB drive with data). Or overwrite the whole drive with zeros on another system, for example with
`clean all` in Windows' `diskpart` (plain `clean` leaves the data); check twice that you picked the right drive, by its
serial number: the installer shows the end of it, also for a drive it does not offer, and the name can differ on another system.

Choose the device name, review the terms, type `AGREE` if you accept them and set the password
for the `anathema` account. The final erase prompt includes the device name and the end of its
serial number. Entering anything else cancels. The installer checks the drive again before writing.

After confirmation it creates a 200 MiB EFI partition, the system partition and temporary
encrypted storage (see Disk layout). It downloads and builds on that same disk. The license
digest must still match before the engine downloads the full package. The engine recompiles the
27.3 userspace with m27aot and builds the kernel collection and APFS container. The volume gets no on-stick disk
installer, because it is already on its disk, and it stops at the login window. The installer
checks the boot UUID, writes both images and compares their SHA-256 readback. Only then does it
release the temporary partition and mark the final partitions as EFI and APFS.
The extra space stays unallocated. The installed macOS volume itself is unencrypted.

Leave power and networking connected. An interruption after confirmation may leave a partially
prepared disk. The temporary encryption key is disposable. There is no resume after shutdown.
The installer will refuse the partially partitioned disk on retry. Successful readback does
not establish that macOS can boot on a given PC. During QEMU shutdown Debian reported that the
read-only live medium was still busy after the temporary build volume was detached, then powered off.

## Install on a USB drive (experimental)

Two extra menu items for people without a spare internal SSD. Menu **4** is unchanged and still
refuses USB drives.

**6** installs onto an empty USB drive. It needs a second USB drive, because the installer refuses
the stick it booted from. The target follows the same rules as **4** (empty, 512-byte sectors, a
serial number, no partitions, signatures or mounts, and the minimum size). The erase phrase is
`ERASE USB <name> <serial tail>`. If the installer cannot tell which disk it booted from, the list is
empty. No UEFI boot entry is written for a USB target.

**7** (experimental) installs onto the stick the installer booted from. Lay the stick out as the
installer's EFI partition followed by exactly one more partition (for example an empty exFAT data
partition) of at least the minimum size. **7** replaces only that last partition with the EFI
partition, the system partition (size chosen as in menu 4) and the scratch space. It never rewrites the
partition table from scratch and refuses unless that partition is unmounted, not busy and large
enough. The erase phrase is `ERASE PARTITION <name> <serial tail>`. The installer partition is kept.

Afterwards the stick has two EFI partitions. The installer's GRUB menu gains **Boot Anathema macOS
installed on this USB**, which finds `/anathema/xkernel` on the new partition and chainloads its loader.
Verified on real hardware so far: menu **7** picks the right partition on a stick. Not verified: the
partition rewrite, the GRUB chainload, and macOS booting from USB. Menu 7 is hidden in beta1 (its boot-entry fix is not merged yet): it shows only with `anathema.dev` on the kernel
command line or `ANATHEMA_DEV=1`. Menu 7 stays marked experimental until one end-to-end run has passed.

## Install beside other systems (menu 8)

Menu **8** installs into unallocated space on an internal GPT disk (or into one empty partition you pick) and keeps
everything else: Windows, Linux or data. It only adds partitions inside that space, never writes a new partition
table, never moves, resizes or deletes existing partitions, and checks after the partitioning that every existing
entry is identical. The only entry it ever deletes is the empty partition you chose (no filesystem signature, zeros
at each of 18 places, not a boot, reserved or recovery partition). A drive is refused before
anything is written when its partition table does not end at the end of the drive, when the two copies of the table differ, or
when the drive itself carries a signature: the last sectors of a RAID member belong to the RAID, and the partition tool would
put the backup table there. It lists the partitions that are kept before it asks for
the confirmation phrase (`INSTALL BESIDE <disk> <serial tail>`). It needs at least 102 GiB of free space (200 MiB boot
partition, 40 GiB or more for macOS, 60 GiB of temporary build area that is removed again) and shares the macOS size
choice with menu 4.

The boot partition is Anathema's own: a new 200 MiB EFI partition is added, and a UEFI entry "Anathema" is created (an
existing entry with that label and this partition's GUID is reused instead of a second one). It is set as BootNext, so
the first restart boots it, and it is appended at the END of BootOrder when the PC has one: no other entry is moved or
removed, ours is never first, an order that already lists it is left as it is, and no BootOrder is created on a PC that
has none. Later, pick it in the PC's boot menu. Windows' boot manager and its EFI partition are not modified. Safe rules after miguel's #135.

## Rebuild

The image is made from the release bundle of the Linux core, `anathema-beta1-linux-x86_64.tar.gz`
(`anathema-core`, `assets/` with m27aot, the runtime objects, the loader and the kexts, and `LICENSES/`).
The core must know `fetch --license-sha256`, which binds the download to the license text the user read.
Nothing from Apple is in the bundle or the image.

On an x86-64 Debian 13 host, as root, in a new Linux-native work directory:

```sh
sudo apt-get install debootstrap debian-archive-keyring ca-certificates squashfs-tools \
  grub-common grub-efi-amd64-bin gdisk mtools xz-utils zstd
sudo bash tools/m27/online/build.sh /var/tmp/online-build anathema-beta1-linux-x86_64.tar.gz
```

`package.sh WORK BUNDLE` repacks an existing tree after an installer or bundle change. The image and its
checksum are in the work directory (about 1.5 GiB raw, 400 MiB of squashfs). The base is Debian 13 with its
6.12 LTS kernel and firmware for common Wi-Fi (Intel, Realtek, Atheros, Broadcom, MediaTek) and Ethernet chips.
The Debian packages come from signed trixie repositories, so builds on different days differ.

## Disk layout

A 200 MiB EFI partition, then the system container (you choose its size: 40 GiB minimum, 64 GiB standard, or all
that fits up to 512 GiB), then an encrypted scratch partition of at least 60 GiB. Scratch holds the download (10 GB with the
range fetch), the unpacked installer, the translated programs and the compression spill while the volume is built, and
is deleted at the end, so its space stays unallocated. The engine writes the volume straight onto its partition
(`build --target`), so no image is kept in scratch; a full install peaked at 52.3 GiB of scratch.

## Tests

```sh
python3 -B tools/m27/online/test_installer.py
python3 -B tools/m27/online/smoke.py anathema-online.img \
  /usr/share/OVMF/OVMF_CODE_4M.fd /usr/share/OVMF/OVMF_VARS_4M.fd --online
# a whole install into a virtual NVMe disk over the serial console (KVM, about an hour):
python3 -B tools/m27/online/e2e.py anathema-online.img target.raw \
  /usr/share/OVMF/OVMF_CODE_4M.fd /usr/share/OVMF/OVMF_VARS_4M.fd
```

The smoke test uses a private firmware variables copy, attaches only a read-only USB and
exercises the serial menu. Omit `--online` for isolated networking. Set `QEMU` to override the
path to `qemu-system-x86_64`. No license acceptance or disk write occurs in the smoke test.

## Hardware coverage check

`hwboot.py` boots the built image read-only in QEMU with NVMe, AHCI, xHCI, UAS and three NIC models, opens a rescue shell on the serial console and runs `hwcheck.sh`, which lists which storage, network, Wi-Fi, input and USB4 modules exist and which firmware files their modules declare but the image lacks. Run it under `~/m27/bin/slot`. The boot menu has a safe-graphics entry (`nomodeset`) and a PS/2 fallback entry (`i8042.*`).

## When an install stops halfway (menu 9)

The three partitions the installer makes are named `Anathema EFI`, `Anathema macOS` and `Anathema build` from the first
moment, and the build one is deleted only when everything is done. A drive that stopped halfway therefore still has
exactly those three, and menu 4 will not take it (it has a partition table). Menu **9** lists the drives whose whole
table is exactly that, with nothing else on them (no filesystem except the boot partition's FAT and the macOS partition's
APFS), and erases one after the phrase `ERASE UNFINISHED <disk> <serial tail>`. It also closes a build area that a killed
install left mounted. A finished install, or any drive with other partitions, is never offered. After that the drive is
blank again and menu 4 or 6 works. Menu 8 leftovers inside a shared disk are not covered: remove those three partitions
by hand.

## The log

The install log is copied to `logs/` on the stick's FAT partition, named with the date and time and why
(`anathema-YYYYMMDD-HHMMSS-done.log`, `-stopped.log` after a failure, `-poweroff.log` at menu 0), and synced. Attach it
when you report a problem. It holds no password. If the stick cannot be written the installer says so and carries on.

## Before anything is erased (menus 4, 6, 8)

Each install first runs the hardware check (menu 1) and looks at the processor line, which comes from the same table the
graphical installer and the report use (`crates/anathema-core/data/compat.json`). If the processor is supported or partial the
install goes on. If it is unknown or unsupported (a processor macOS 27 has not been seen to start on) the installer shows a
plain warning and asks for `TRY ANYWAY <disk>` before it goes any further. Anything else cancels. Either way the verdict and
your choice go into the install log, so reports tell us which processors were tried.

## Power cuts

The boot loader goes onto the drive as `EFI/BOOT/BOOTX64.LDR`, a name no firmware starts. The partition table is made final and
synced, and only then is the loader renamed to `BOOTX64.EFI`, as the very last step, and read back. So a drive that lost power
at any earlier moment is never bootable, and menu 9 recognises it (three of our partitions with the build one still there, or
our two final partitions with the loader seen waiting under that other name) and erases it. If the boot partition is damaged,
cannot be read or was changed, that proves nothing: the drive may be a finished install with your files on it, so menu 9 says
so, does not offer it and changes nothing.
