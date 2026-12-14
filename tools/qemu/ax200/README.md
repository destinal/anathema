# Emulated Intel AX200 for QEMU

A QEMU device that looks like an Intel Wi-Fi 6 AX200 (PCI 8086:2723) to its driver, so the Wi-Fi kexts in
`tools/m27/kext/AnxWiFi80211` and `tools/m27/kext/AnathemaWiFi` can be tested without a real card. It is not a
radio and does not run Intel's firmware: it answers the way the firmware does at the host interface (PCIe
registers, context-info boot, RX/TX rings, commands and notifications), and simulated access points sit in front of
a QEMU netdev. [MODEL.md](MODEL.md) has what it does, how it was checked against Linux's iwlwifi, and what is faked.

Licence: **GPL-2.0-or-later**, like QEMU (see [LICENSE](LICENSE)). This directory is the only GPL part of the
repository; nothing outside it uses its code.

## Build

    tools/qemu/ax200/build.sh          # clones QEMU v11.1.4, applies patches/, builds qemu-system-x86_64

`0001` adds `hw/net/iwl-ax200.[ch]` and `hw/net/anx_wifi_ap.[ch]` and one line each to `hw/net/meson.build` and
`hw/net/Kconfig`. `0002` is not about Wi-Fi: it changes `pci_add_capability` in `hw/pci/pci.c` to link capabilities
in ascending offset order, as hardware does. Stock QEMU links each new one at the head, and macOS's VirtIO drivers
then do not find the modern (1.0) capabilities, so `virtio-blk-pci`, `virtio-net-pci` and `virtio-sound-pci` only
work for a macOS guest with this patch (`91-headless-vm.sh` takes the result as `QEMU=`). To move to a newer QEMU, change `QEMU_TAG`, rebuild with `--clean`, and refresh the patch if it no
longer applies.

## Use

    -netdev user,id=wan -device iwl-ax200,netdev=wan,id=wifi

| network         | security       | password   | channel |
|-----------------|----------------|------------|---------|
| `anathema-open` | open           |            | 6       |
| `anathema`      | WPA2-PSK, CCMP | `anathema` | 11      |

Device properties for driver tests, all off by default: `roam-ap` (a second `anathema` access point on channel 1),
`ap5` (`anathema-5g`, open, 5 GHz), `hidden-ap` (`anathema-hidden`, open, name hidden), `lar`, and the run-time
switches `aps-off` (bitmask), `tx-hold` and `ptk-rekey`. Details in [MODEL.md](MODEL.md).

The guest needs Intel's firmware for the card (`iwlwifi-cc-a0-77.ucode`); our stick build fetches it with
`tools/m27/drivers/wifi/fetch_firmware.py`. MODEL.md reports checks made with a Linux test guest; that guest, its
script and its logs are not in this repository.
