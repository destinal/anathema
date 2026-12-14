# QEMU patches for testing

Two things we test in QEMU need a patched QEMU. The patches are GPL-2.0-or-later, like QEMU, and this repository
is MIT, so they are kept in their own repository:

**https://github.com/destinal/anathema-support** (`qemu/patches`, with a build script)

Nothing in the loader, the kexts or the installer uses them. A stock QEMU still boots Anathema; the patches only
add what is listed here.

## What each patch lets you test

| patch | what it changes in QEMU | what you can test with it |
|---|---|---|
| `0001-hw-net-intel-ax200-model.patch` | Adds `-device iwl-ax200`, a device that looks like an Intel Wi-Fi 6 AX200 (PCI 8086:2723) to its driver, with simulated access points in front of a QEMU netdev. | Our Wi-Fi drivers without a real card: `tools/m27/kext/AnxWiFi80211` (the native macOS Wi-Fi interface) and `tools/m27/kext/AnathemaWiFi` (the Ethernet-style one). Firmware load, scan, open and WPA2 join, data transfer, pairwise and group rekeys. |
| `0002-hw-pci-capabilities-ascending.patch` | Links PCI capabilities in ascending offset order, as hardware does. Stock QEMU puts each new one at the head of the list. | Modern VirtIO devices in the guest: `virtio-blk-pci`, `virtio-net-pci`, `virtio-sound-pci` and a modern `virtio-serial-pci`. On stock QEMU Apple's VirtIO transport never starts on them: its walk over the vendor capabilities goes round between two of them for ever. |

Legacy VirtIO devices (`disable-modern=on,disable-legacy=off`) work on stock QEMU and do not need `0002`.

## Build

    git clone https://github.com/destinal/anathema-support
    anathema-support/qemu/build.sh

It clones QEMU v11.1.4, applies both patches and builds `~/anathema-qemu/build/qemu-system-x86_64`. It needs git,
a C compiler, meson, ninja, glib2, pixman and libslirp.

## Use

Wi-Fi, on a stick built with `M27_NET=1 M27_WIFI=native` (or `intel`), see [WIFI.md](../tools/m27/drivers/WIFI.md):

    -netdev user,id=wan -device iwl-ax200,netdev=wan,id=wifi

| network         | security       | password   |
|-----------------|----------------|------------|
| `anathema-open` | open           |            |
| `anathema`      | WPA2-PSK, CCMP | `anathema` |

The guest needs Intel's firmware for the card; the stick build fetches it
(`tools/m27/drivers/wifi/fetch_firmware.py`).

VirtIO, for example the system disk and the network:

    -drive file=TARGET.qcow2,format=qcow2,if=none,id=target -device virtio-blk-pci,drive=target
    -netdev user,id=n0 -device virtio-net-pci,netdev=n0

The stick has to link Apple's VirtIO kexts (`com.apple.driver.AppleVirtIO`).

## What was tested, and what was not

Tested with macOS 27.3 under KVM on the patched QEMU 11.1.4:

- Wi-Fi: both drivers attach to the emulated card and load the firmware; WPA2 join from System Settings and 50 MB
  downloads with mid-download rekeys (QEMU 11.1.3, 1 CPU). On 11.1.4 the native driver attaches and the Wi-Fi port
  appears; scan and join have not been repeated there.
- VirtIO: boot from `virtio-blk-pci`, network on `virtio-net-pci`, sound on `virtio-sound-pci`, adb over a modern
  `virtio-serial-pci` console (4 CPUs).

Not tested: real AX200 hardware. The emulated card is not a radio and does not run Intel's firmware; it answers
the way the firmware does at the host interface, so it finds driver bugs, not radio ones.
