# Third-party code

The drivers in `tools/m27/kext` come from the [anathema-drivers](https://github.com/summythq/anathema-drivers) repository, mounted there as a submodule. The paths below are the mounted ones. Each keeps the licence named here and in its own folder.

## lzfse (Apple Inc.): LZVN encoder

`crates/anathema-media/src/lzvn_enc.rs` is a Rust port of `lzvn_encode_base.c` from Apple's lzfse reference library
(https://github.com/lzfse/lzfse). The core uses it to write type 8 decmpfs (LZVN) files, the format macOS itself
compresses its system files in.
Licence: BSD-3-Clause. The copyright notice, conditions and disclaimer are kept at the top of the ported file.

> Copyright (c) 2015-2016, Apple Inc. All rights reserved.
>
> Redistribution and use in source and binary forms, with or without modification, are permitted provided that the
> following conditions are met:
>
> 1. Redistributions of source code must retain the above copyright notice, this list of conditions and the following
>    disclaimer.
> 2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the
>    following disclaimer in the documentation and/or other materials provided with the distribution.
> 3. Neither the name of the copyright holder(s) nor the names of any contributors may be used to endorse or promote
>    products derived from this software without specific prior written permission.
>
> THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES,
> INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
> DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
> SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
> SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY,
> WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
> OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

## ACPICA 20260930

`tools/m27/kext/AnathemaACPIPlatform/acpica/` is Intel's ACPI Component Architecture, release 20260930
(https://github.com/acpica/acpica). It is dual licensed (BSD-3-Clause OR GPL-2.0-only, or Intel's own
licence in the longer headers). Anathema uses it under the BSD licence; every file keeps its header, and
the BSD text is in `acpica/LICENSE.BSD-3-Clause`.

Copyright (c) 1999 - 2026, Intel Corp. All rights reserved.

Changes from the release: only `include/platform/acmacosx.h` is replaced, with a configuration for the XNU
kernel. The compiler, tools, debugger, disassembler and `resources/rsdump.c` are not included.

The binary built from it must be distributed with the notice and disclaimer in `acpica/LICENSE.BSD-3-Clause`.

## Linux iwlwifi (Wi-Fi drivers)

`tools/m27/kext/AnathemaWiFi/src/iwl/iwl_api.h` collects register offsets, command ids and firmware structure
layouts for the 22000 family (AX200, `cc-a0` firmware; AX201/AX101/AX203, `Qu`/`QuZ` `hr-b0` firmware) from Linux
7.3.8 `drivers/net/wireless/intel/iwlwifi`, and `src/iwl/IwlBackend.cpp` follows its PCIe transport and firmware
start-up sequence, rewritten for IOKit. `src/iwl/iwl_devices.c` and `.h` hold the device table (PCI ids, discrete or
integrated, crystal latency, LTR delay) and the firmware file and product names, from `pcie/drv.c`, `cfg/22000.c`,
`cfg/ax210.c`, `cfg/rf-hr.c`, `cfg/rf-gf.c`, `iwl-drv.c`, `iwl-config.h` and `iwl-csr.h`. `src/iwl/gen3/` is the AX210
generation: `iwl_gen3.h` and `IwlGen3.inc` (the context info v2 boot, the image loader, the PNVM hand-over, the ring
and TX command formats) from `pcie/iwl-context-info-v2.h`, `pcie/ctxt-info-v2.c`, `pcie/gen1_2/{trans-gen2,rx,tx-gen2}.c`
and `fw/api/{alive,nvm-reg,rx,tx}.h`, and the radio type of a card whose OTP names none from `pcie/gen1_2/trans.c`
(`get_crf_id`, `map_crf_id`); `pnvm.c`/`pnvm.h` from `fw/pnvm.c`; `iwl_mld.h` and `IwlMld.inc` (MAC, link and
station configuration of the MLD API) from `fw/api/mac-cfg.h` and `mvm/{mld-mac,link,mld-sta}.c`, with OpenBSD's
`if_iwx.c`/`if_iwxreg.h` (ISC; the register file dual BSD/GPLv2, BSD used) as the second reference for all of them.
The receive chains (RLC_CONFIG) and when a PHY context is added or removed follow `mvm/phy-ctxt.c`. Only files marked `GPL-2.0 OR BSD-3-Clause` were used,
under BSD-3-Clause; Intel's notices and the BSD terms are in `iwl_api.h`. No code from anything GPL-only (mac80211,
cfg80211, GPL-only parts of iwlmvm) was used. One
behaviour follows mac80211 as an idea, with our own code: on a pairwise rekey without extended key IDs, queued data
is drained before the key changes (`IwlBackend::groupRekey`).

The files the backend follows, each tagged `SPDX-License-Identifier: GPL-2.0 OR BSD-3-Clause` in Linux 7.3:
`pcie/ctxt-info.c`, `pcie/gen1_2/trans.c`, `pcie/gen1_2/trans-gen2.c`, `pcie/gen1_2/rx.c`, `pcie/gen1_2/tx-gen2.c`,
`iwl-trans.c`, `iwl-io.c`, `iwl-nvm-parse.c`, `fw/dump.c`, `fw/init.c`, `mvm/fw.c`, `mvm/nvm.c`, `mvm/scan.c`,
`mvm/time-event.c`, `mvm/rs-fw.c`, `mvm/mac-ctxt.c`, `mvm/tx.c`, `pcie/drv.c`, `cfg/22000.c`, `cfg/rf-hr.c`,
`iwl-drv.c`, `iwl-config.h` and `mvm/mac80211.c` (iwlmvm's own driver file, not the GPL-only mac80211 stack). The
GPL-only `mvm/rs.c` was not used.

`src/iwl/bss_params.c` and `.h` (what a beacon asks of a station: acknowledgement rates, protection, slot, DTIM) follow
iwlwifi's dual-licensed MAC context code under BSD-3-Clause and carry Intel's notice.

OpenBSD's `iwx(4)` (`sys/dev/pci/if_iwx.c` rev 1.230, ISC; Copyright (c) 2014, 2016 genua gmbh, 2014 Fixup Software
Ltd., 2017, 2019, 2020 Stefan Sperling) is followed for the firmware set-up order, the MAC context, leaving a network
(drain, flush), scans with a link, the channel map, the watchdog and the radio switch; `src/iwl/rx_frame.h` ports its
padding and duplicate rules and carries its notice.

Copyright (C) 2005-2014, 2018-2025 Intel Corporation; (C) 2013-2015 Intel Mobile Communications GmbH;
(C) 2016-2017 Intel Deutschland GmbH.

Intel's firmware (`iwlwifi-cc-a0-77.ucode`, `iwlwifi-Qu-b0-hr-b0-77.ucode`, `iwlwifi-Qu-c0-hr-b0-77.ucode`,
`iwlwifi-QuZ-a0-hr-b0-77.ucode`, `iwlwifi-ty-a0-gf-a0-77.ucode`, `iwlwifi-so-a0-gf-a0-77.ucode`,
`iwlwifi-so-a0-hr-b0-77.ucode`, `iwlwifi-ma-b0-gf-a0-89.ucode`, and the PNVM files `iwlwifi-{ty-a0,so-a0,ma-b0}-gf-a0.pnvm`;
linux-firmware) is not in this repository. A release brings it on the installer's drive: see the "Firmware for macOS" section below. A local build may embed it in the
kext; a kext or stick handed out that way must carry Intel's firmware licence (`LICENCE.iwlwifi_firmware`).

### The 9000 family and the JF radio (Wireless-AC 9260, 9560, 9462, 9461)

`tools/m27/kext/AnathemaWiFi/src/iwl/gen1/` (`iwl_gen1.h`, `IwlGen1.inc`) follows OpenBSD's `iwm(4)`:
`sys/dev/pci/if_iwm.c` 1.419, `if_iwmreg.h` 1.70 and `if_iwmvar.h`, for the older transport, the two firmware images and
the firmware set-up. Copyright (c) 2014, 2016 genua gmbh; (c) 2014 Fixup Software Ltd.; (c) 2017 Stefan Sperling; ISC,
notice kept in `iwl_gen1.h`. `if_iwm.c` and `if_iwmreg.h` also carry Intel's dual BSD/GPLv2 notice; BSD is used.
Register offsets, structure layouts and command versions come from Linux 7.3.8 iwlwifi, each file tagged
`GPL-2.0 OR BSD-3-Clause`, used under BSD-3-Clause: `pcie/gen1_2/{trans,rx,tx}.c`, `pcie/gen1_2/internal.h`, `pcie/drv.c`,
`cfg/9000.c`, `cfg/rf-jf.c`, `iwl-{csr,fh,prph,scd,config,trans}.h`, `iwl-drv.c`, `iwl-nvm-parse.c`, `iwl-phy-db.c`,
`fw/{file,img}.h`, `fw/{paging,smem}.c`, `fw/api/{alive,binding,cmdhdr,coex,commands,config,datapath,mac,nvm-reg,paging,
phy-ctxt,phy,power,rs,rx,scan,sf,sta,system,time-event,tx,txq}.h` and `mvm/{fw,nvm,ops,phy-ctxt,binding,scan,sta,tx,
mac-ctxt,utils,mac80211}.c`. The GPL-only `mvm/rs.c` was not read or used.

The rate control, `src/iwl/amrr.c` and `.h`, is OpenBSD's AMRR: `sys/net80211/ieee80211_amrr.c` 1.12 and `.h` 1.4 (ISC,
Copyright (c) 2006 Damien Bergamini, notice kept; what was changed is in the header).

Intel's firmware for these parts (`iwlwifi-9260-th-b0-jf-b0-46.ucode`, `iwlwifi-9000-pu-b0-jf-b0-46.ucode`, and
`iwlwifi-{Qu-b0,Qu-c0,QuZ-a0}-jf-b0-77.ucode`) is fetched at build time under the same terms as above.

## OpenBSD qwx(4) (Wi-Fi drivers, Qualcomm WCN6855 and QCA6390)

From OpenBSD src (revision 60b29d91b53a54609601fe927cb77f36a9b6e47d), in `tools/m27/kext/AnathemaWiFi/src/qwx/`, each
file with its own header kept. The first commit of each is OpenBSD's text unmodified, so git shows what was changed:

- `qwx.c` (`sys/dev/ic/qwx.c` 1.153) and `if_qwx_pci.c` (`sys/dev/pci/if_qwx_pci.c` 1.41): ISC, Copyright 2023 Stefan
  Sperling; and, for what OpenBSD ported from Linux's ath11k, BSD-3-Clause-Clear, Copyright (c) 2018-2021 The Linux
  Foundation and (c) 2021-2022 Qualcomm Innovation Center, Inc. Their net80211, autoconf and bpf parts were removed.
- `qwxreg.h` and `qwxvar.h` (`sys/dev/ic`): BSD-3-Clause-Clear, the same two owners.
- `ieee80211.h` (`sys/net80211` 1.69): BSD-2-Clause, Copyright (c) 2001 Atsushi Onoe, (c) 2002, 2003 Sam Leffler.
- `qwx_compat.h` (ours) has the few structures, names and conversion functions of `ieee80211_var.h`,
  `ieee80211_node.h` and `ieee80211_crypto.h` that the driver uses (BSD-2-Clause and ISC, the notices are in it), and
  `qwx_xnu.c` (ours) follows the start, stop and key sequences of `qwx.c` (ISC).

- After Linux 7.3.8's ath11k (`drivers/net/wireless/ath/ath11k`, BSD-3-Clause-Clear, Copyright (c) 2018-2019 The Linux Foundation and (c) Qualcomm
  Technologies, Inc. and/or its subsidiaries): the board
  data variant and country from SMBIOS (`core.c`) in `qwx.c`; the country, channel list and channel switch sequences
  (`reg.c`, `mac.c`) in `qwx_xnu.c`.

BSD-3-Clause-Clear is BSD-3-Clause with an explicit statement that no patent licence is granted.

Qualcomm's firmware (`ath11k/WCN6855/hw2.0` and `ath11k/QCA6390/hw2.0` in linux-firmware 20261124) is not in this
repository. A release brings it on the installer's drive: see the "Firmware for macOS" section below. A build with `M27_WIFI_QWX=1` embeds it in the kext; a built kext or stick that is handed out must carry
Qualcomm's licence (`LICENSE.QualcommAtheros_ath10k`, for use only with a Qualcomm Atheros chipset) and the `Notice.txt`
of each chip.

## FreeBSD ath10k (Wi-Fi driver, Qualcomm Atheros QCA6174, QCA6164 and QCA9377)

`tools/m27/kext/AnathemaWiFi/src/ath10k/athk/` is ath10k with the regulatory code it shares with its sisters, from FreeBSD's
`sys/contrib/dev/athk` at commit cf678cafceed. Every file is under the **ISC licence**, with its own header kept. Our changes
are marked `ANX`; the names these files expect from Linux are declared in this project's own `src/ath10k` and `src/rtw89`.

Copyright (c) 2005-2011 Atheros Communications Inc., (c) 2011-2017 Qualcomm Atheros, Inc., (c) 2018-2019 The Linux Foundation and
(c) Qualcomm Innovation Center, Inc. and Qualcomm Technologies, Inc. A built kext contains this code, so a copy that is handed out must come with these notices.

Qualcomm's firmware (`ath10k/QCA6174/hw2.1`, `ath10k/QCA6174/hw3.0` and `ath10k/QCA9377/hw1.0` in linux-firmware 20261124) is not in
this repository. A release brings it on the installer's drive, with Qualcomm's licence (`LICENSE.QualcommAtheros_ath10k`, for use
only with a Qualcomm Atheros chipset) and the `notice_ath10k_firmware-*.txt` of each firmware: see the "Firmware for macOS" section below.

## OpenBSD's iwn(4) (Wi-Fi drivers, Intel Centrino Wireless-N 105 and 2230, Advanced-N 6235)

From OpenBSD src, `sys/dev/pci/`, in `tools/m27/kext/AnathemaWiFi/src/dvm/`, the notices kept. ISC, Copyright (c) 2007-2010 Damien Bergamini.

- `if_iwnreg.h` (1.60, 2026/01/26): registers, commands, reports. Changed: the bus macros, and one table is static.
- `dvm_hw.c`, `dvm_hw.h` (from `if_iwn.c` 1.264, 2025/02/04, and `if_iwnvar.h` 1.42): the hardware layer. Only the chip families of these cards are left; memory,
  waiting, printing, interrupts and whatever touched net80211 are rewritten, and what the card says is checked before it is used.
- `dvm_drv.c`: this project's driver over that layer; the contents and the order of the commands follow `if_iwn.c`, so it carries the same notice.

The rest of the folder (`dvm_sta.c`, `dvm_ccmp.c`, `DvmBackend.cpp`, the small headers) is this project's, BSD-3-Clause. No code of Linux's iwlwifi (whose part for
these cards is GPL only) was used or read.

**Firmware**: `iwlwifi-105-6.ucode`, `iwlwifi-2030-6.ucode` and `iwlwifi-6000g2b-6.ucode` from linux-firmware (tag 20261124, folder `intel/iwlwifi`), Copyright (c) 2006-2021
Intel Corporation, under `LICENCE.iwlwifi_firmware`: binary form only, unchanged. They aren't in this repository.

**Firmware of the 7000 family** (Wireless-AC 7260, 3160, 7265, 7265D): `iwlwifi-7260-17.ucode`, `iwlwifi-3160-17.ucode`, `iwlwifi-7265-17.ucode` and `iwlwifi-7265D-29.ucode` from linux-firmware
(tag 20261124, folder `intel/iwlwifi`), Copyright (c) 2006-2021 Intel Corporation, under `LICENCE.iwlwifi_firmware`: binary form only, unchanged. They aren't in this
repository. The driver takes these cards with the boot argument `anxwifi_7000=1` only.

**Firmware of the 8000 family** (Wireless-AC 8260, 8265) **and of Wi-Fi 7** (BE200, BE201): `iwlwifi-8265-36.ucode`, `iwlwifi-8000C-36.ucode`,
`iwlwifi-gl-c0-fm-c0-92.ucode`, `iwlwifi-bz-b0-fm-c0-93.ucode` and the PNVM files `iwlwifi-{gl-c0,bz-b0}-fm-c0.pnvm` from linux-firmware (tag 20261124, folder
`intel/iwlwifi`), Copyright (C) Intel Corporation, under `LICENCE.iwlwifi_firmware`: binary form only, unchanged. They aren't in this repository. The driver takes
these cards with the boot argument `anxwifi_8000=1` or `anxwifi7=1` only.

## Linux mt76 (Wi-Fi drivers, MediaTek MT7921 and MT7922)

`tools/m27/kext/AnathemaWiFi/src/mt76/` drives MediaTek's connac2 PCIe chips. It was ported from **Linux v6.18.67**
(commit 18432203ad73), `drivers/net/wireless/mediatek/mt76`, the last series where those files are ISC: newer kernels
(7.x) carry them as BSD-3-Clause-Clear, and only the two fixes listed separately below come from there. Every file used
for the rest says `SPDX-License-Identifier: ISC` in v6.18.67:

- `mt76_regs.h`: registers, the BAR0 address map and the DMA descriptor, from `mt792x_regs.h`, `mt7921/regs.h`,
  `mt7921/pci.c` and `dma.h`;
- `mt76_mcu.h`: TX/RX descriptors, command and event headers, firmware image formats and command structures, from
  `mt76_connac_mcu.h`, `mt76_connac.h`, `mt76_connac2_mac.h`, `mt7921/mcu.h`, `mt7921/mt7921.h`, `mt7921/mcu.c`,
  `mt76_connac_mcu.c` and `mt76_connac_mac.c`;
- `mt76_fw.c`, `mt76_fw.h`: the firmware file reader, after `mt76_connac_mcu.c` and `mt76_connac_mcu.h`;
- `mt76_air.c`, `mt76_air.h`: the power command's channel lists and layout, the CLC record walk and the rate numbers,
  after `mt76_connac_mcu.c`, `mt7921/mcu.c`, `mt76_connac_mac.c` and `mac80211.c` (mt76's own, not mac80211). The
  channel and power **limits** in it are this project's own table (the public rules it cites), not Linux's: there they
  come from cfg80211 and wireless-regdb, which were not used;
- `Mt76Backend.cpp`: start-up, rings, firmware download, commands and descriptors follow `mt792x_dma.c`,
  `mt792x_core.c`, `mt792x_mac.c`, `mt7921/pci.c`, `mt7921/pci_mcu.c`, `mt7921/pci_mac.c`, `mt7921/mcu.c`,
  `mt7921/mac.c`, `mt7921/main.c`, `mt7921/init.c`, `mt76_connac_mcu.c`, `mt76_connac_mac.c` and `dma.c`, rewritten for
  IOKit. The station MLME around them is this project's own (the AX200 backend's design).

Copyright (C) 2016 Felix Fietkau <nbd@nbd.name>; Copyright (C) 2020-2023 MediaTek Inc. The ISC terms are in
`mt76_regs.h`, `mt76_mcu.h` and `mt76_fw.c`. Not used: `util.h` (GPL-2.0-only), and nothing from mac80211 or cfg80211
(GPL-only). Two numbers of cfg80211's channel flags were read from what Linux sends the card (QEMU model log).

**From Linux v7.3.8** (commit 5c9866169944), the same directory, under **BSD-3-Clause-Clear** (The Clear BSD License:
BSD-3-Clause with an explicit statement that no patent licence is granted), in `mt76_clear.h`, which has its notice and
full terms:

- `mt76_fixed_rate_spe()`: the antennas of fixed-rate (management) frames on a two-path card, from
  `mt76_connac2_mac_write_txwi()` in `mt76_connac_mac.c`. The table it starts from, `mt76_connac_spe_idx()` in
  `mt76_connac.h`, is the same in v6.18.67;
- `MT76_POWER_TABLE_SYNC_REG` and its use in `Mt76Backend.cpp` (`syncPowerTable()`): a register read after each power
  table, from `mt76_connac_mcu_rate_txpower_band()` in `mt76_connac_mcu.c`, with `MT_PSE_BASE` from `mt792x_regs.h`.

Copyright (C) 2020, 2023 MediaTek Inc. A built kext contains both, so a copy that is handed out must come with that
notice, its conditions and its disclaimer: step 70 writes them next to the stick (`NOTICE.mt76-BSD-3-Clause-Clear`).

MediaTek's firmware (`WIFI_MT7961_patch_mcu_1_2_hdr.bin`, `WIFI_RAM_CODE_MT7961_1.bin`,
`WIFI_MT7922_patch_mcu_1_1_hdr.bin`, `WIFI_RAM_CODE_MT7922_1.bin` in linux-firmware 20261124) is not in this
repository. A release brings it on the installer's drive: see the "Firmware for macOS" section below. A build with `M27_WIFI_MT76=1` embeds it in the kext; a built kext or stick that is handed out must carry
MediaTek's licence (`LICENCE.mediatek`, for use only with MediaTek chipsets).

## Linux rtw89 (Wi-Fi driver, Realtek RTL8852AE, RTL8852CE)

`tools/m27/kext/AnathemaWiFi/src/rtw89/linux/` is Realtek's rtw89 from **Linux v7.3.8** (commit 5c9866169944),
`drivers/net/wireless/realtek/rtw89`. Every file says `SPDX-License-Identifier: GPL-2.0 OR BSD-3-Clause` and is used
under **BSD-3-Clause**, with its own header kept; the full terms are in `LICENSE.BSD-3-Clause` beside them. The first
commit of each is Realtek's text unmodified, so git shows what was changed:

- `core.c`, `mac80211.c` (rtw89's own, not the GPL-only mac80211 stack), `mac.c`, `phy.c`, `fw.c`, `cam.c`, `efuse.c`,
  `regd.c`, `sar.c`, `coex.c`, `ps.c`, `chan.c`, `ser.c`, `util.c`, `pci.c`;
- `rtw8852c.c`, `rtw8852ce.c`, `rtw8852c_rfk.c`, `rtw8852c_rfk_table.c`, `rtw8852c_table.c`;
- `rtw8852a.c`, `rtw8852ae.c`, `rtw8852a_rfk.c`, `rtw8852a_rfk_table.c`, `rtw8852a_table.c`;
- `core.h`, `mac.h`, `phy.h`, `fw.h`, `cam.h`, `chan.h`, `pci.h`, `txrx.h`, `reg.h`, `coex.h`, `ps.h`, `sar.h`, `ser.h`,
  `util.h`, `efuse.h`, `debug.h`, `acpi.h`, `wow.h`, `led.h`, `rtw8852c.h`, `rtw8852c_rfk.h`, `rtw8852c_rfk_table.h`,
  `rtw8852c_table.h`, `rtw8852a.h`, `rtw8852a_rfk.h`, `rtw8852a_rfk_table.h`, `rtw8852a_table.h`.

Copyright (c) 2019-2026 Realtek Corporation. A built kext contains this code, so a copy that is handed out must come with
the notice, conditions and disclaimer. Nothing from mac80211, cfg80211 or any other GPL-only part of Linux was read or
used: the names these files expect from there are declared in this project's own `src/rtw89` layer, after IEEE 802.11 and
the way rtw89 uses them.

Realtek's firmware (`rtw89/rtw8852a_fw-1.bin`, `rtw89/rtw8852c_fw-2.bin` in linux-firmware) is not in this repository. A release brings it on the
installer's drive, with Realtek's licence: see the "Firmware for macOS" section below. A build with `RTW89_FW_DIR` embeds it in the kext; a built kext
or stick that is handed out that way must carry the licence (`LICENCE.rtlwifi_firmware.txt`).

## Linux rtw88 (Wi-Fi driver, Realtek RTL8821CE, RTL8822BE, RTL8822CE, RTL8723DE, RTL8723BE)

`tools/m27/kext/AnathemaWiFi/src/rtw88/linux/` is Realtek's rtw88 from Linux v7.3.8 (`drivers/net/wireless/realtek/rtw88`). Every file says
`SPDX-License-Identifier: GPL-2.0 OR BSD-3-Clause` and is used under **BSD-3-Clause**, with its own header kept; the full terms are in
`LICENSE.BSD-3-Clause` beside them. The first commit of each is Realtek's text unmodified, so git shows what was changed.

Copyright (c) 2018-2025 Realtek Corporation; `rtw8723x.c` and `.h` (c) 2024 Fiona Klute, `sdio.h` (c) 2021 Martin
Blumenstingl and Jernej Skrabec (each file says so itself). The same holds for it as for rtw89 above: a copy that is handed out comes with the notice,
conditions and disclaimer, and nothing GPL-only was read or used.

`rtw8723b.c`, `.h`, `rtw8723b_table.c` and `.h` came into Linux later and are from commit a79543c10b2022bbe6bc557a4c2f945f3b959e9e, under the same
two licences and used under the same one.

What the RTL8723BE needs on PCI Express is not in Linux's files. `src/rtw88/rtw88_linked.h` and the places marked "ANX" in `linux/pci.c` and `linux/rtw8723b.c` have
its registers, descriptors and order of steps from FreeBSD's rtwn(4) (`sys/dev/rtwn`, commit d61163828ccb: `rtl8723b/pci/`, `pci/`, `rtl8192c/pci/`), BSD-2-Clause,
Copyright (c) 2026 Mir Saheb Ali, (c) 2026 Ahmad Khalifa, (c) 2015-2016 Andriy Voskoboinyk. The code is ours. Nothing of Linux's rtlwifi was read.

The card's table of linked send pages (`linux/mac.c`, marked "ANX") follows rtwn's `rtl8192c/r92c_init.c` and `r92c_llt.c`, which are under the ISC licence:
Copyright (c) 2010 Damien Bergamini, (c) 2014 Kevin Lo, (c) 2015-2016 Andriy Voskoboinyk. Permission to use, copy, modify, and distribute this
software for any purpose with or without fee is hereby granted, provided that the above copyright notice and this permission notice appear in all copies.

Realtek's firmware (`rtw88/rtw8821c_fw.bin`, `rtw8822b_fw.bin`, `rtw8822c_fw.bin`, `rtw8723d_fw.bin`, `rtlwifi/rtl8723befw_36.bin` in linux-firmware) is
not in this repository. A release brings it on the installer's drive, under the same licence (`LICENCE.rtlwifi_firmware.txt`). A build with
`RTW88_FW_DIR=dir` embeds it, and a kext or stick handed out that way must carry the licence.

## Linux rtw88, USB part (Wi-Fi driver, Realtek RTL8822BU, RTL8821CU, RTL8822CU)

`tools/m27/kext/AnathemaWiFi/src/rtw88/linux/usb.c` and `usb.h` are from Linux 7.3.8, `drivers/net/wireless/realtek/rtw88`. Both files say
`SPDX-License-Identifier: GPL-2.0 OR BSD-3-Clause` and are used under BSD-3-Clause (`linux/LICENSE.BSD-3-Clause`).
Copyright (c) 2018-2019 Realtek Corporation. Changed: everything that held Linux' own USB requests is replaced by this project's code
(`rtw88_usb_os.h`, `rtw88_usb_xnu.cpp`); each file says so at its top. The USB ids come from `rtw8822bu.c`, `rtw8821cu.c` and `rtw8822cu.c`
of the same folder, same licence.

The firmware (`rtw8822b_fw.bin`, `rtw8821c_fw.bin`, `rtw8822c_fw.bin`) is the one the PCIe cards use: linux-firmware, unchanged, Realtek's
licence for redistribution, fetched by its hash at build time and not in this repository.

## FreeBSD's Atheros hardware layer (Wi-Fi drivers, Atheros AR9380, AR9485, AR9580, AR9462, AR1111, QCA9565)

From FreeBSD src (revision cf678cafceed), in `tools/m27/kext/AnathemaWiFi/src/ath9k/hal/`, each file with its own header kept:

- `ar9300/` from `sys/contrib/dev/ath/ath_hal/ar9300/`: ISC, Copyright (c) 2002-2014 Atheros Communications, Inc. and Qualcomm Atheros,
  Inc., (c) 2002-2009 Sam Leffler, Errno Consulting. Not taken: the makefile and what the driver doesn't use of it. Changed, each place marked "ANX" or "Anathema":
  - `ar9300_attach.c`, `ar9300_freebsd.c`: no entries for radar, spectral scan, Bluetooth coexistence and the other parts left out.
  - `ar9300_eeprom.c`: calibration that can't be read counts as blank, a damaged block's length is checked, and waits for a chip that no
    longer answers come to an end.
  - `ar9300_xmit.c`: no copy to a status ring that isn't there yet.
  - `osprey_reg_map_macro.h`: only the 21 macros in use.

  `ar9300phy.h` is unchanged. Below its ISC permission it says "Qualcomm Atheros Confidential and Proprietary"; FreeBSD's own copy has the same
  two texts, byte for byte.
- `ah.c`, `ah.h`, `ah_*.h`, `ah_regdomain.c`, `ah_regdomain/`, `ar5416/`, `dev/ath/ath_hal/ar5212/` from `sys/dev/ath/ath_hal/`, and `ath_hal/ah_btcoex.h`:
  ISC, Copyright (c) 2002-2009 Sam Leffler, Errno Consulting; (c) 2002-2011 Atheros Communications, Inc.; (c) 2014 Qualcomm Atheros, Inc. Changed: `ah_desc.h`
  (a transmit report's number has 16 bits).
- `net80211/_ieee80211.h`, `net80211/ieee80211_regdomain.h` from `sys/net80211/`: BSD-2-Clause, Copyright (c) 2001 Atsushi Onoe,
  2002-2008 Sam Leffler, Errno Consulting. Unchanged.

Written anew for this project, because FreeBSD's files of these names carry no licence or one with terms of its own:
`ar9300/ar9300_stub.h`, `ar9300/ar9300_stub_funcs.h`, `ar9300/ar9300_freebsd.h`, `ar9300/ar9300_freebsd_inc.h`,
`ar9003/ar9300_devid.h`; also `ah_osdep.h` and `opt_ah.h`. No code from Linux's ath9k (parts of which are GPL) was used or read.

The driver over that layer (`src/ath9k/*.c`, `*.cpp`) is this project's; the order of its calls follows FreeBSD's `if_ath.c`,
`if_ath_tx_edma.c` and `if_ath_rx_edma.c` (`sys/dev/ath/`, BSD-2-Clause, Copyright (c) 2002-2009 Sam Leffler, Errno Consulting).
The chips need no firmware.

## OpenBSD crypto and net80211 (Wi-Fi drivers)

From OpenBSD src (revision fd468ffb9b9db155b7099c592c3b9cdec4838a11), each file with its own header kept:

- `tools/m27/kext/AnathemaWiFi/src/crypto/`: `sys/crypto` `sha1.c`/`sha1.h` (public domain, Steve Reid),
  `hmac.c`/`hmac.h` and `key_wrap.c`/`key_wrap.h` (ISC, Damien Bergamini), `aes.c`/`aes.h` (MIT-style, Thomas
  Pornin; ISC, Mike Belopuhov), `cmac.c`/`cmac.h` (ISC, Damien Bergamini), `ec_p256_m31.c`/`ec_p256_m31.h` and `i31.h`
  (MIT, Thomas Pornin), `sha2.c`/`sha2.h` (BSD-3-Clause, Copyright (c) 2000-2001 Aaron D. Gifford; notice below) and
  `lib/libutil/pkcs5_pbkdf2.c` (ISC, Damien Bergamini). The revision is in each file's `$OpenBSD$` line. Symbols are renamed
  with an `anx_` prefix (`obsd_compat.h`); `sha2.c` is cut down to SHA-256; other changes are marked in the files.
- `tools/m27/kext/AnathemaWiFi/src/wpa/wpa.c`: the PRF, PTK derivation, EAPOL-Key MIC, key data decryption and the
  4-way and group key handshakes, ported from `sys/net80211` `ieee80211_crypto.c`, `ieee80211_pae_input.c` and
  `ieee80211_pae_output.c` (ISC, Damien Bergamini).

ISC: Permission to use, copy, modify, and distribute this software for any purpose with or without fee is hereby
granted, provided that the above copyright notice and this permission notice appear in all copies. (The full text,
with its disclaimer, is in each file.)

The notice of `sha2.c` and `sha2.h`:

> Copyright (c) 2000-2001, Aaron D. Gifford
> All rights reserved.
>
> Redistribution and use in source and binary forms, with or without
> modification, are permitted provided that the following conditions
> are met:
> 1. Redistributions of source code must retain the above copyright
>    notice, this list of conditions and the following disclaimer.
> 2. Redistributions in binary form must reproduce the above copyright
>    notice, this list of conditions and the following disclaimer in the
>    documentation and/or other materials provided with the distribution.
> 3. Neither the name of the copyright holder nor the names of contributors
>    may be used to endorse or promote products derived from this software
>    without specific prior written permission.
>
> THIS SOFTWARE IS PROVIDED BY THE AUTHOR AND CONTRIBUTOR(S) ``AS IS'' AND
> ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
> IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
> ARE DISCLAIMED.  IN NO EVENT SHALL THE AUTHOR OR CONTRIBUTOR(S) BE LIABLE
> FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
> DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS
> OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION)
> HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT
> LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY
> OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF
> SUCH DAMAGE.

## Linux i915, as OpenBSD carries it (AnathemaFB, Intel display)

`tools/m27/kext/AnathemaFB/idisp.cpp` and `idisp_gen9.h` are a rewrite of parts of Linux's i915 display driver for
Anathema, taken from OpenBSD's copy (revision f775298, `sys/dev/pci/drm/i915`). Files used, all under `display/` unless
noted: `intel_dpll_mgr.c`, `intel_ddi.c`, `intel_ddi_buf_trans.c`, `intel_display.c`, `intel_dp_link_training.c`,
`i9xx_wm.c`, `intel_display_irq.c`, `intel_hotplug_irq.c`, `intel_pfit.c`, `intel_cdclk.c`, the register headers
`*_regs.h`, and `i915_reg.h`. `hw_intel.cpp` takes the guard page counts from `i9xx_plane.c` and `intel_cursor.c`, the test
harness (`harness/idisp_vfio.cpp`) the checksum registers from `intel_pipe_crc.c`. `idisp_panel.cpp` (a laptop's own panel on
Broadwell) follows `intel_pps.c`, `intel_pps_regs.h`, `intel_backlight.c` and `intel_ddi.c`, `idisp_fence.h` `gt/intel_ggtt_fencing.c`.
Licence: MIT, Copyright (c) 2006-2024 Intel Corporation; `i915_reg.h` also Copyright 2003 Tungsten Graphics, Inc. Each
file's own header was checked; the notice is kept at the top of `idisp.cpp`. Nothing was taken from `i915_module.c`, the
GVT files or the DRM core. `idisp_test.cpp` compares with values that i915 programmed on a real PC.

## VMware's SVGA headers and OpenBSD vmt(4) (AnathemaFB, VMware's screen)

`tools/m27/kext/AnathemaFB/svga_core.h` takes its register and command numbers from VMware's device header `svga_reg.h`
(Copyright 1998-2021 VMware, Inc.; SPDX `GPL-2.0 OR MIT`, used under MIT). `vmrpc_core.h` takes the names of the screen's
capabilities from `resolution-set.c` of VMware's SVGA Device Developer Kit (Copyright (C) 1998-2009 VMware, Inc.; MIT).
The code is Anathema's own. The MIT notice of both:

> Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
> documentation files (the "Software"), to deal in the Software without restriction, including without limitation the
> rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit
> persons to whom the Software is furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all copies or substantial portions of the
> Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
> WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
> COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
> OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

The message channel to the host in `vmrpc_core.h` follows OpenBSD `sys/dev/pv/vmt.c` revision 1.34 (ISC, Copyright (c)
2007 David Crawshaw, Copyright (c) 2008 David Gwynne), whose notice is kept at the top of the file. Nothing was taken
from open-vm-tools.

## FreeBSD pvscsi(4) (AnathemaPVSCSI, VMware's paravirtual disk controller)

`tools/m27/kext/AnathemaPVSCSI/src/pvscsireg.h` is FreeBSD's `sys/dev/vmware/pvscsi/pvscsi.h` (changed: the include, and the
sizes are checked); `src/pvscsi.cpp` and `src/pvscsi.h` follow `sys/dev/vmware/pvscsi/pvscsi.c`. FreeBSD offers both as
`BSD-2-Clause OR GPL-2.0`; they are used here under **BSD-2-Clause**. The IOKit side is Anathema's own. The notice, also at the
top of the three files:

> Copyright (c) 2018 VMware, Inc.
>
> Redistribution and use in source and binary forms, with or without
> modification, are permitted provided that the following conditions
> are met:
>
>   * Redistributions of source code must retain the above copyright
>     notice, this list of conditions and the following disclaimer.
>
>   * Redistributions in binary form must reproduce the above copyright
>     notice, this list of conditions and the following disclaimer in
>     the documentation and/or other materials provided with the
>     distribution.
>
> THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
> "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
> LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
> A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
> OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
> SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
> LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
> DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
> THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
> (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
> OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

## FreeBSD vmx(4) (AnathemaVMX, VMware's vmxnet3 Ethernet)

`tools/m27/kext/AnathemaVMX/if_vmxreg.h` is FreeBSD's `sys/dev/vmware/vmxnet3/if_vmxreg.h`, unchanged; `AnathemaVMX.cpp` follows
its `if_vmx.c` (tree be7ed462ef97, 2026-12-23). Both came to FreeBSD from OpenBSD. ISC; `if_vmxreg.h` names only the first owner:

> Copyright (c) 2013 Tsubai Masanari
> Copyright (c) 2013 Bryan Venteicher
> Copyright (c) 2018 Patrick Kelsey
>
> Permission to use, copy, modify, and distribute this software for any
> purpose with or without fee is hereby granted, provided that the above
> copyright notice and this permission notice appear in all copies.
>
> THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
> WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
> MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
> ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
> WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
> ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
> OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.

## Monitor timings from Linux's drm_edid.c (shared/edid_timings.h)

The numbers in `tools/m27/kext/shared/edid_timings.h` (VESA DMT, CTA-861) are from the tables of Linux's `drm_edid.c`, in
OpenBSD's copy. MIT, Copyright (c) 2006 Luc Verhaegen, (c) 2007-2008 Intel Corporation (Jesse Barnes), 2010 Red Hat, Inc.; the
notice is at the top of the file. `shared/edid_modes.h` uses them and is Anathema's own.

## OpenBSD axen(4) (AnathemaAXEN)

`tools/m27/kext/AnathemaAXEN/AnathemaAXEN.cpp` is a port of OpenBSD `sys/dev/usb/if_axen.c` revision 1.34 (ISC,
Copyright (c) 2013 Yojiro UO), its header kept at the top of the file; the IOKit/IOUSBHost side is Anathema's own.
`axen_hw.h` restates the register values axen uses in Anathema's words: OpenBSD's `if_axenreg.h` carries a copyright
line but no licence grant, so no text was taken from it.

## OpenBSD uslcom(4) (AnathemaUSBConsole, CP210x set-up)

`tools/m27/kext/AnathemaUSBConsole/usbser_proto.h` issues the CP210x set-up requests OpenBSD's
`sys/dev/usb/uslcom.c` revision 1.45 issues (ISC, Copyright (c) 2006 Jonathan Gray): the request codes, values,
order and the SET_FLOW words. The code is Anathema's own. The ISC notice:

> Permission to use, copy, modify, and distribute this software for any purpose with or without fee is hereby
> granted, provided that the above copyright notice and this permission notice appear in all copies.
>
> THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES WITH REGARD TO THIS SOFTWARE INCLUDING ALL
> IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT,
> INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN
> AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF OR IN CONNECTION WITH THE USE OR
> PERFORMANCE OF THIS SOFTWARE.

The FTDI requests are FTDI's own protocol values (also listed in OpenBSD's `uftdireg.h`), and the baud divisor
follows FTDI's application note AN232B-05. No code was taken from OpenBSD's uftdi(4) or from Linux.

## OpenBSD em(4) (AnathemaEM, Intel gigabit Ethernet)

From OpenBSD src, each file with its own header and `$OpenBSD$` revision kept (see
`tools/m27/kext/AnathemaEM/README.md`):

- `tools/m27/kext/AnathemaEM/em/`: `sys/dev/pci` `if_em_hw.c`, `if_em_hw.h`, `if_em_osdep.h` (BSD-3-Clause, Intel
  Corp), `if_em_soc.h` (ISC, Dariusz Swiderski) and a cut-down `if_em.h` (BSD-3-Clause, Intel Corp). Includes made
  local; OS glue changes and two fixes in `em_k1_workaround_lv` (82579) marked. `sys/dev/mii/rgephyreg.h` (BSD-4-Clause) is not carried: the RTL8211 register numbers
  the shared code names are defined in `if_em.h`.
- `tools/m27/kext/AnathemaEM/AnathemaEM.cpp`: ported from `sys/dev/pci/if_em.c` 1.389 (BSD-3-Clause, Intel Corp).

## OpenBSD azalia(4) (AnathemaHDA, onboard audio)

`tools/m27/kext/AnathemaHDA/azalia/` is the codec half of OpenBSD's HD Audio driver, from OpenBSD src (revision
60b29d91b53a54609601fe927cb77f36a9b6e47d), each file with its own header kept (two-clause BSD):

- `azalia.h`: `sys/dev/pci/azalia.h` 1.69, with other includes and a few more prototypes.
- `azalia_codec.c`: `sys/dev/pci/azalia_codec.c` 1.189, with other includes, otherwise unchanged.
- `azalia_widget.c`: from `sys/dev/pci/azalia.c` 1.292, `azalia_codec_init` to `azalia_widget_check_conn` and
  `azalia_params2fmt`; its changes are marked "Anathema:".
- `azalia_compat.h` is ours: the names from OpenBSD's kernel and `audio(4)` that the three use.

Copyright (c) 2005 The NetBSD Foundation, Inc. All rights reserved. This code is derived from software contributed to
The NetBSD Foundation by TAMURA Kent.

A binary built from it must be distributed with that copyright notice, the list of conditions and the disclaimer in
the files' headers.

One hardware fact in `AnathemaHDA.cpp` (`eapdToVerb`) comes from Linux, `sound/hda/codecs/realtek/realtek.c`
(GPL-2.0-or-later): on the Realtek codecs 10ec:0899, 0900, 0b00, 1168 and 1220, coefficient 7 bit 1 has to be clear for
the EAPD verb to control the amplifier. No Linux code was copied; the code is Anathema's own.

## FreeBSD snd_hda(4) (AnathemaHDA, sound over HDMI and DisplayPort)

`tools/m27/kext/AnathemaHDA/hdmi.cpp` follows FreeBSD's `sys/dev/sound/pci/hda/hdaa.c` and `hda_reg.h` (BSD-2-Clause,
src `main` of 2026-12-25; sha256 of the two files 53f6c0710dfd8b10..., bf42a38bc10590b6...) in how it reads a screen's
description (ELD) and sets up the audio infoframe, the slots and the channel count; the file keeps their header. The
rest of it, and `hdmi.h`, are Anathema's own.

Copyright (c) 2006 Stephane E. Potvin; Copyright (c) 2006 Ariff Abdullah; Copyright (c) 2008-2012 Alexander Motin.

## OpenBSD dwiic_acpi (I2C controllers in ACPI mode)

`tools/m27/kext/AnathemaI2CHID` follows OpenBSD's `sys/dev/acpi/dwiic_acpi.c` (rev 1.23, ISC; Copyright (c) 2015,
2016 joshua stein) for the Haswell and Broadwell controllers in ACPI mode (`INT33C2`, `INT33C3`, `INT3432`,
`INT3433`), the clock gate at 0x800, the bus timing from `SSCN` and `FMCN`, and a device's GpioInt
interrupt; no code was copied from it.

## FreeBSD vmd(4) (AnathemaVMD, NVMe drives behind Intel VMD)

`tools/m27/kext/AnathemaVMD/vmd_chip.h` and `AnathemaVMD.cpp` follow FreeBSD's `sys/dev/vmd` (BSD-2-Clause, Copyright
(c) 2021 Alexander Motin, 2019 Cisco Systems, Inc.). The notice and its conditions are in both files.

## FreeBSD pvscsi(4) (AnathemaPVSCSI, disks of VMware's virtual machines)

`tools/m27/kext/AnathemaPVSCSI/src/pvscsireg.h` is FreeBSD's `sys/dev/vmware/pvscsi/pvscsi.h`, and `src/pvscsi.cpp` and
`src/pvscsi.h` follow its `pvscsi.c`. FreeBSD offers both as BSD-2-Clause or GPL-2.0; they are taken under BSD-2-Clause,
Copyright (c) 2018 VMware, Inc. The notice and its conditions are in the files.

## OpenBSD amdgpio (AMD GPIO controller)

`tools/m27/kext/AnathemaAMDGPIO/amdgpio.cpp` and `amdgpio.h` are a port of OpenBSD's `sys/dev/acpi/amdgpio.c`
(rev 1.12, 2025/06/16, ISC; Copyright (c) 2016 Mark Kettenis, (c) 2019 James Hastings) to IOKit, with the file's
header kept. The changes are listed at the top of `amdgpio.cpp`.

ISC: Permission to use, copy, modify, and distribute this software for any purpose with or without fee is hereby
granted, provided that the above copyright notice and this permission notice appear in all copies. (The full text,
with its disclaimer, is in `amdgpio.cpp`.)

## OpenBSD igc(4) (AnathemaIGC, Intel I225/I226 Ethernet)

From OpenBSD src, each file with its own header and `$OpenBSD$` revision kept (see
`tools/m27/kext/AnathemaIGC/README.md`):

- `tools/m27/kext/AnathemaIGC/igc/`: `sys/dev/pci` `igc_api`, `igc_base`, `igc_i225`, `igc_mac`, `igc_nvm`,
  `igc_phy` (`.c`/`.h`), `igc_defines.h`, `igc_regs.h`, `igc_hw.h` (BSD-3-Clause, Intel Corp and Rubicon
  Communications/Netgate) and `if_igc.h` (BSD-2-Clause, Nicole Graziano and Netgate). Includes made local; OS glue
  changes marked.
- `tools/m27/kext/AnathemaIGC/AnathemaIGC.cpp`: ported from `sys/dev/pci/if_igc.c` 1.33 (BSD-2-Clause, Nicole
  Graziano and Netgate).

## OpenBSD ix(4) (AnathemaIX, Intel 82599/X520, X540 and X550 10 gigabit Ethernet)

From OpenBSD src, each file with its own header and `$OpenBSD$` revision kept (see
`tools/m27/kext/AnathemaIX/README.md`):

- `tools/m27/kext/AnathemaIX/ix/`: `sys/dev/pci` `ixgbe.c` 1.29, `ixgbe.h` 1.39, `ixgbe_type.h` 1.42, `ixgbe_phy.c`
  1.23, `ixgbe_x540.c` 1.13, `ixgbe_x550.c` 1.10, `ixgbe_82599.c` 1.19 (BSD-3-Clause, Intel Corporation). Includes made local; OS glue
  changes in `ixgbe.h` marked.
- `tools/m27/kext/AnathemaIX/AnathemaIX.cpp`: ported from `sys/dev/pci/if_ix.c` 1.231 (BSD-3-Clause, Intel
  Corporation).

## OpenBSD bge(4) and brgphy(4) (AnathemaBGE, Broadcom PCI Express gigabit Ethernet)

From OpenBSD src, each file with its own header and `$OpenBSD$` revision kept (see
`tools/m27/kext/AnathemaBGE/README.md`):

- `tools/m27/kext/AnathemaBGE/if_bgereg.h` (`sys/dev/pci/if_bgereg.h` 1.137, unchanged up to the softc) and
  `brgphyreg.h` (`sys/dev/mii/brgphyreg.h` 1.19, unchanged).
- `tools/m27/kext/AnathemaBGE/bge.cpp`: ported from `sys/dev/pci/if_bge.c` 1.409.
- `tools/m27/kext/AnathemaBGE/brgphy.cpp`: ported from `sys/dev/mii/brgphy.c` 1.109, with `mii_phy_reset`,
  `mii_phy_flowstatus` and `mii_phy_update` from `sys/dev/mii/mii_physubr.c` 1.46.

`if_bge.c`, `if_bgereg.h`, `brgphy.c` and `brgphyreg.h` carry Bill Paul's 4-clause BSD licence (Copyright (c) 2000,
1997-2001 Bill Paul; Copyright (c) 2001 Wind River Systems). Its third clause requires this acknowledgement in all
advertising materials mentioning features or use of this software:

> This product includes software developed by Bill Paul.

`mii_physubr.c` is 2-clause BSD (Copyright (c) 1998, 1999, 2000 The NetBSD Foundation, Inc.). The full texts and
disclaimers are in each file.

## OpenBSD aq(4) (AnathemaAQ, Aquantia Atlantic Ethernet)

From OpenBSD src, `sys/dev/pci/if_aq_pci.c` revision 1.42 (see `tools/m27/kext/AnathemaAQ/README.md`), the file's
header and its three licence notices kept in both files: ISC (Jonathan Matthew, Mike Larkin), BSD-3-Clause (aQuantia
Corporation) and BSD-2-Clause (Ryo Shimizu; from NetBSD `if_aq.c` 1.27).

- `tools/m27/kext/AnathemaAQ/aq_regs.h`: the AQ1 register and descriptor definitions, unchanged.
- `tools/m27/kext/AnathemaAQ/AnathemaAQ.cpp`: firmware reboot, MAC reset, firmware mailbox, hardware init, filter,
  ring, interrupt and link routines ported from the same file.

## Wi-Fi interface tables (AnxWiFi80211/abi)

`tools/m27/kext/AnxWiFi80211/abi/` holds facts about Apple's IO80211Family, IOSkywalkFamily and corecapture kexts
of macOS 27.3 that a driver needs in order to interoperate with them: the exported method symbol names in each
class's vtable, in slot order. They were written by a separate team as part of a clean-room process and contain
no Apple code; see `tools/m27/kext/AnxWiFi80211/README.md`.

## OpenBSD msk(4) (AnathemaMSK, Marvell Yukon-2 Ethernet)

`tools/m27/kext/AnathemaMSK/` is a port of OpenBSD's msk(4) driver and the eephy(4) PHY driver it uses. Every file
taken from OpenBSD keeps its original copyright and licence header and its `$OpenBSD$` revision line; the three
headers are carried unchanged, and the ported files say what was changed:

| File | From OpenBSD | Licence |
| --- | --- | --- |
| `if_skreg.h` | `sys/dev/pci/if_skreg.h` 1.65, unchanged | BSD 4-clause (Bill Paul); ISC (Nathan L. Binkert) |
| `mii.h` | `sys/dev/mii/mii.h` 1.14, unchanged | BSD 2-clause (Manuel Bouyer) |
| `eephyreg.h` | `sys/dev/mii/eephyreg.h` 1.11, unchanged | BSD 2-clause (Traakan Software); BSD 3-clause (Intel) |
| `msk.cpp` | `sys/dev/pci/if_msk.c` 1.145 | BSD 4-clause (Bill Paul); ISC (Nathan L. Binkert) |
| `msk_var.h` | `sys/dev/pci/if_mskvar.h` 1.16, constants of `miivar.h` 1.38 and `miidevs.h` 1.139 | BSD 2-clause (The NetBSD Foundation); BSD 4-clause (Bill Paul); ISC (Nathan L. Binkert) |
| `eephy.cpp` | `sys/dev/mii/eephy.c` 1.66; parts of `mii_physubr.c` 1.46 and `mii.c` 1.24 | BSD 2-clause (Traakan Software); BSD 2-clause (The NetBSD Foundation) |

`AnathemaMSK.cpp`, `info.c`, `kmod_glue.c`, `build.sh` and `Info.plist` are Anathema's own.

## OpenBSD rtsx(4), sdhc(4) and sdmmc(4) (AnathemaSD, SD card readers)

`tools/m27/kext/AnathemaSD/` is a port of OpenBSD's card reader drivers. Every file taken from OpenBSD keeps its
original copyright and licence header (ISC) and its `$OpenBSD$` revision line, followed by a note of what was changed:

| File | From OpenBSD | Copyright |
| --- | --- | --- |
| `src/rtsx.cpp` | `sys/dev/ic/rtsx.c` 1.22; parts of `sys/dev/pci/rtsx_pci.c` 1.16 | Uwe Stuehler; Stefan Sperling |
| `src/rtsx.h` | `sys/dev/ic/rtsxvar.h` 1.6 | Uwe Stuehler; Stefan Sperling |
| `src/rtsxreg.h` | `sys/dev/ic/rtsxreg.h` 1.5, with the board's switch settings added | Uwe Stuehler; Stefan Sperling |
| `src/sdhc.cpp` | `sys/dev/sdmmc/sdhc.c` 1.78; parts of `sys/dev/pci/sdhc_pci.c` 1.28 | Uwe Stuehler |
| `src/sdhc.h` | `sys/dev/sdmmc/sdhcvar.h` 1.18 | Uwe Stuehler |
| `src/sdhcreg.h` | `sys/dev/sdmmc/sdhcreg.h` 1.10, unchanged | Uwe Stuehler |
| `src/sdcard.cpp` | `sys/dev/sdmmc/sdmmc_mem.c` 1.39; parts of `sdmmc.c` 1.62 | Uwe Stuehler |
| `src/sdcard.h` | `sys/dev/sdmmc/sdmmcvar.h` 1.34 | Uwe Stuehler |
| `src/sdmmcreg.h` | `sys/dev/sdmmc/sdmmcreg.h` 1.13, unchanged | Uwe Stuehler |

`AnathemaSD.cpp`, `src/sd_os.h`, `info.c`, `kmod_glue.c`, `build.sh`, `Info.plist` and `tests/` are Anathema's own.

## OpenBSD re(4) (AnathemaRE, Realtek RTL8111/8168 Ethernet)

`tools/m27/kext/AnathemaRE/` is a port of OpenBSD's re(4) driver. Every file taken from OpenBSD keeps its
original copyright and licence header and its `$OpenBSD$` revision line, followed by a note of what was changed:

| File | From OpenBSD | Licence |
| --- | --- | --- |
| `re.cpp` | `sys/dev/ic/re.c` 1.224 | BSD 4-clause (Bill Paul) |
| `rtl81x9reg.h` | `sys/dev/ic/rtl81x9reg.h` 1.105 | BSD 4-clause (Bill Paul) |
| `rgephy.cpp` | `sys/dev/mii/rgephy.c` 1.43 | BSD 4-clause (Bill Paul); `mii_phy_reset()` BSD 2-clause (The NetBSD Foundation) |
| `re_var.h` | the softc and flags of `rtl81x9reg.h` 1.105 | BSD 4-clause (Bill Paul); parts ISC (Peter Valchev) |
| `re_pci.cpp` | `sys/dev/pci/if_re_pci.c` 1.59 | ISC (Peter Valchev) |
| `re_mii.h` | `sys/dev/mii/mii.h` 1.14, `miivar.h` 1.38, `miidevs` 1.135, two values of `rgephyreg.h` 1.10 | BSD 2-clause (Manuel Bouyer; The NetBSD Foundation); the two rgephyreg.h values BSD 4-clause (Bill Paul) |

The FIFO settings per chip version in `re.cpp` (`re_fifos` and what it names, `re_fifo_setup`, `re_eri_read`, `re_eri_set`) are taken from
`if_re.c` of Realtek's own FreeBSD driver 1.102, which carries the same BSD 4-clause licence (Bill Paul).

`AnathemaRE.cpp`, `info.c`, `kmod_glue.c`, `build.sh` and `Info.plist` are Anathema's own.

Bill Paul's licence has an advertising clause. As it requires, any advertising material that mentions features or use
of this driver must display the following acknowledgement:

> This product includes software developed by Bill Paul.

Copyright (c) 1997, 1998, 1999, 2000 Bill Paul <wpaul@ctr.columbia.edu> (if_msk.c, if_skreg.h, if_mskvar.h).
All rights reserved.

Copyright (c) 1997, 1998-2003 Bill Paul <wpaul@windriver.com> (re.c); Copyright (c) 2003 Bill Paul
<wpaul@windriver.com> (rgephy.c); Copyright (c) 1997, 1998 Bill Paul <wpaul@ctr.columbia.edu> (rtl81x9reg.h).
All rights reserved.

## OpenBSD rge(4) (AnathemaRGE, Realtek RTL8125 Ethernet)

From OpenBSD src, each file with its ISC header and `$OpenBSD$` revision kept:

- `tools/m27/kext/AnathemaRGE/rge.cpp`: ported from `sys/dev/pci/if_rge.c` 1.53 (ISC, Kevin Lo).
- `tools/m27/kext/AnathemaRGE/if_rgereg.h`: `sys/dev/pci/if_rgereg.h` 1.24 (ISC, Kevin Lo).
- `tools/m27/kext/AnathemaRGE/rge_var.h`: portions of `if_rgereg.h` (ISC, Kevin Lo).
- `tools/m27/kext/AnathemaRGE/rge_r26.cpp`: the MAC microcode loader and the RTL8126-only functions of `sys/dev/pci/if_rge.c`
  1.53 (ISC, Kevin Lo).

`AnathemaRGE.cpp`, `fetch_firmware.py`, `info.c`, `kmod_glue.c`, `build.sh`, `Info.plist` and `tests/` are Anathema's own.

Realtek's RTL8125 MAC and PHY microcode is not in this repository. `fetch_firmware.py` downloads OpenBSD's
`sys/dev/microcode/rge/rgemcode.h` at a pinned revision when the kext is built, checks its SHA-256, and compiles the
RTL8125 and RTL8126 tables in. Realtek permits redistribution in that form with its notice (`rge-license`), which
`build.sh` puts into the kext (`Contents/Resources/rge-license`; anathema-core links no AnathemaRGE without it), step 70
copies next to the stick as `LICENCE.rge_firmware`, and every bundle's notices carry below. That notice's list of files does not name the RTL8125BP's yet (OpenBSD added
the table on 2026-12-16); the header the table comes from carries the same permission for all of them.

```
Copyright (c) 2011-2013, Realtek Semiconductor Corporation

Permission is hereby granted for the distribution of this firmware
data in hexadecimal or equivalent format, provided this copyright
notice is accompanying it.

The following files are under this license:

rge-rtl8125 rge-rtl8125b rge-rtl8125d-1 rge-rtl8125d-2 rge-rtl8126-1
rge-rtl8126-2 rge-rtl8127

These files are needed by various models of rge(4) devices.
```

## FreeBSD alc(4) and atphy(4) (AnathemaALC)

`tools/m27/kext/AnathemaALC/` is a port of FreeBSD's alc(4) driver for the Atheros AR813x/AR815x, Qualcomm Atheros AR816x/AR817x and Killer
E2200/E2400/E2500 Ethernet controllers, from FreeBSD src (https://github.com/freebsd/freebsd-src, commit
6f20030f51e890ae2bf653ec420bb57d91e2bcaa). `alc/if_alcreg.h` is FreeBSD's `sys/dev/alc/if_alcreg.h`, unmodified;
`AnathemaALC.cpp` follows `sys/dev/alc/if_alc.c` and `if_alcvar.h` and, for the PHY, the parts of
`sys/dev/mii/atphy.c` and `atphyreg.h` alc(4) relies on. All four files are BSD-2-Clause; their notices are kept in
the files.

Copyright (c) 2009, Pyun YongHyeon <yongari@FreeBSD.org> (if_alc.c, if_alcreg.h, if_alcvar.h); Copyright (c) 2008,
Pyun YongHyeon (atphy.c, atphyreg.h). All rights reserved.

A binary built from it must reproduce the copyright notice, the two conditions and the disclaimer (in the headers of
`AnathemaALC.cpp` and `alc/if_alcreg.h`) in its documentation. No code from Linux's alx or from the GPL
AtherosE2200Ethernet was used.
## FreeBSD graid(8) (AnathemaRAID, Intel RST firmware RAID)

`tools/m27/kext/AnathemaRAID/imsm.h` reads the metadata that Intel's RAID firmware leaves on its drives. The layout, the field
names, the checksum and the place of a block in a stripe are taken over from FreeBSD src (https://github.com/freebsd/freebsd-src,
commit cf678cafceedbc4029c506edec5c6f793ea26655): `sys/geom/raid/md_intel.c`, `tr_raid0.c` and `tr_raid1.c`. All three are
BSD-2-Clause; the notice is kept in `imsm.h`. The other files of AnathemaRAID are our own (MIT).

Copyright (c) 2010 Alexander Motin <mav@FreeBSD.org> (md_intel.c, tr_raid0.c, tr_raid1.c); Copyright (c) 2000 - 2008 Søren
Schmidt <sos@FreeBSD.org> (md_intel.c). All rights reserved.

A binary built from it must reproduce the copyright notice, the two conditions and the disclaimer (in the header of `imsm.h`) in
its documentation. No code from mdadm or Linux's md was used.

## FreeBSD iwmbtfw(8), rtlbtfw(8) and ath3kfw(8) (AnathemaBTFirmware)

`tools/m27/kext/AnathemaBTFirmware/btfw.c`, `btfw_intel.c` and `btfw_rtl.c` follow FreeBSD's
`usr.sbin/bluetooth/iwmbtfw` and `usr.sbin/bluetooth/rtlbtfw` at revision cf678cafceedbc4029c506edec5c6f793ea26655
(BSD-2-Clause, Copyright (c) 2013 Adrian Chadd, 2019 Vladimir Kondratyev, 2023 Future Crew LLC). The notices are kept
at the top of the files. The IOKit side is Anathema's own.
`btfw_mtk.c` is a port of `drivers/bluetooth/btmtk.c` and `btmtk.h` of Linux 7.4 (both `SPDX-License-Identifier: ISC`,
Copyright (c) 2021 MediaTek Inc.; sha256 b748e802744cfe79374260fd8422aee86324c7ddf6f13a7bc7e1949273f8fc9a and
5366c461f575ed88dd2bd8aae317e11134fd1720067e751dd4189b578d6b266b); the notice is at the top of the file. No GPL file of
that folder was used. `btfw_qca.c` follows FreeBSD's `usr.sbin/bluetooth/ath3kfw`: `ath3k_hw.c` (sha256
2475722476d62d4d625f90da92eab784c6f25d684ed92028a789bd5bb43ad5e4), whose notice (Copyright (c) 2013 Adrian
Chadd) is at the top of the file, and `main.c` (sha256 d4398bc3ad606b908e5be3d7bf5c86458be42f30abdfae3167d6c0737e3eb392)
with its list of USB ids. Its licence asks for more than BSD-2-Clause does; for programs without their source:

> Redistributions in binary form must reproduce at minimum a disclaimer similar to the "NO WARRANTY" disclaimer below
> ("Disclaimer") and any redistribution must be conditioned upon including a substantially similar Disclaimer requirement
> for further binary redistribution.

> NO WARRANTY
>
> THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS ``AS IS'' AND ANY EXPRESS OR IMPLIED
> WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF NONINFRINGEMENT, MERCHANTIBILITY AND FITNESS
> FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDERS OR CONTRIBUTORS BE LIABLE FOR
> SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
> SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY,
> WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE
> USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGES.

So whoever passes AnathemaBTFirmware.kext on passes this section on with it.
MediaTek's USB ids are from usb.ids 2026.12.25 (GPL-2+ or BSD-3-Clause) and FreeBSD's `ng_ubt.c` (BSD-2-Clause, Copyright (c)
2001-2009 Maksim Yevmenkin). The firmware files are in no kext and not in this repository.
A release brings them on the installer's drive: see the "Firmware for macOS" section below.

What `btfw_qca.c` sends to a QCA6174 or QCA9377 follows Fuchsia's `src/connectivity/bluetooth/hci/vendor/atheros`
(bt-hci-atheros, `device.cc` at commit 28998e617c60), whose notice is at the top of the file too:

> Copyright 2018 The Fuchsia Authors. All rights reserved.
> Copyright 2019 The Fuchsia Authors.
>
> Redistribution and use in source and binary forms, with or without
> modification, are permitted provided that the following conditions are
> met:
>
>    * Redistributions of source code must retain the above copyright
> notice, this list of conditions and the following disclaimer.
>    * Redistributions in binary form must reproduce the above
> copyright notice, this list of conditions and the following disclaimer
> in the documentation and/or other materials provided with the
> distribution.
>
> THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
> "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
> LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
> A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
> OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
> SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
> LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
> DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
> THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
> (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
> OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

What it sends to a WCN6855 or WCN785x was written from this project's own description of what goes over the wire, made by somebody else than
the author of the driver; no code of others is in it. `qca2066-*.bin` are the files of linux-firmware's `qca/QCA2066`, renamed, not changed.

## Cranelift (m27aot's experimental backend)

`tools/m27/aot` can be built with the cargo feature `cranelift` (off by default). It then links Cranelift 0.138
(`cranelift-codegen`, `cranelift-frontend`, `cranelift-module`, `cranelift-object`, from the Bytecode Alliance's
wasmtime repository, https://github.com/bytecodealliance/wasmtime) and their dependencies (`regalloc2`, `object`,
`gimli`, `target-lexicon` and others), fetched by cargo from crates.io; no source is copied into this repository.
Cranelift is licensed Apache-2.0 WITH LLVM-exception. An m27aot binary built with the feature must carry the
Apache-2.0 licence text and the crates' NOTICE files where they have one; the LLVM exception removes the
attribution requirement for the x86 code it generates.

## Mesa, the Khronos Vulkan loader, headers and tools, LLVM (Vulkan for macOS guests)

`tools/m27/virtio3d/build-vulkan.sh` fetches these at pinned versions (SHA-256 checked) and builds the Vulkan package
for macOS guests; no source of theirs is in this repository except our patches to Mesa in `tools/m27/virtio3d/mesa/`.

- Mesa 26.3.1 (https://mesa3d.org): the Venus and lavapipe Vulkan drivers and the device-select layer, MIT (Mesa's
  summary of the licences of its parts is `docs/license.rst`). `mesa/vn_renderer_anathema.c` follows Mesa's
  `src/virtio/vulkan/vn_renderer_virtgpu.c` (Copyright 2020 Google LLC, MIT) and keeps that notice; the patches
  `mesa/0001`-`0005` are ours, MIT, applied to Mesa's MIT files.
- Mesa 27.0.0-devel (commit `103bc1356299`): the Intel Vulkan driver ANV, MIT, built apart by
  `mesa/anv/build-anv.sh` and in no package. `mesa/anv/0001` is ours, MIT, applied to Mesa's MIT files.
- Vulkan-Loader, Vulkan-Tools (vulkaninfo) and Vulkan-Headers 1.4.363 (https://github.com/KhronosGroup), Apache-2.0
  (the headers Apache-2.0 OR MIT).
- LLVM 23.1.5 (https://llvm.org), Apache-2.0 WITH LLVM-exception, linked statically into lavapipe.

The package carries their licence texts in `/Library/Anathema/Vulkan/LICENSES`; a copy of the package must keep them.
Every system anathema-core builds from assets that have the package and the Metal bundle (`tools/m27/metal/assets.sh`)
installs both, and the GUI installer image carries both in its assets, licence texts included.

## Linux xe (Intel Xe-LP graphics)

`tools/m27/kext/AnathemaXe` is our own driver. Two sets of tables in it are data from the Linux xe driver
(`drivers/gpu/drm/xe`), MIT, Copyright (c) 2021-2022 Intel Corporation: the register layouts of a context image
(`xe_lrc_tables.inc`, from `xe_lrc.c`; the notice is in the file) and the cache attributes (`programCaches`, from
`xe_mocs.c` and `xe_pat.c`). Register offsets and command formats were read from Intel's public manuals and that driver.

## LLVM and SPIRV-Headers in the Metal layer (tools/m27/metal)

`AnathemaMetal.bundle`'s `libanametal.dylib` links LLVM 23.1.5 statically (its bitcode reader and the passes the
translator uses; Apache-2.0 WITH LLVM-exception, the same LLVM `build-vulkan.sh` builds) and compiles in
SPIRV-Headers vulkan-sdk-1.4.335.0 (https://github.com/KhronosGroup/SPIRV-Headers, MIT), which `build-macos.sh`
fetches at that tag and checks against its SHA-256. The bundle carries both licence texts in
`Contents/Resources/LICENSES`; a copy of it must keep them. The Metal layer's own code is MIT.

## NVK, Mesa's Vulkan driver for NVIDIA GPUs (tools/m27/kext/NVClean/tools/nvk)

`build.sh` there fetches Mesa at commit 41b693e0d018 (https://mesa3d.org) and builds `libvulkan_nouveau.dylib` with our four
patches (`patches/`, MIT, to MIT files). No source of Mesa is in this repository except as context lines of the patches. An
installer's bundle that ships NVClean carries the result as `anathema-nvk-macos-x86_64.tar.gz`. What the library was compiled
from, by the compilers' own record of the files they read (`package.py licences` repeats it at every build and stops at a
file under the GPL alone, or whose licence it doesn't know):

- Mesa's files: MIT, nearly all; the Khronos Vulkan headers Apache-2.0 OR MIT; four Khronos and Android headers Apache-2.0;
  `src/c11` (three files) BSL-1.0; `src/util/softfloat.[ch]` BSD-3-Clause; `src/util/xxhash.h` BSD-2-Clause;
  `src/util/blake3` CC0-1.0 OR Apache-2.0; `include/GLES3/gl3ext.h` SGI-B-2.0. 43 files have no licence line; Mesa's
  `docs/license.rst` puts them under MIT.
- Rust crates that Mesa names: rustc-hash 2.1.1 (Apache-2.0 OR MIT) in the library; paste 1.0.14, proc-macro2 1.0.86, quote 1.0.35,
  syn 2.0.87 (MIT OR Apache-2.0) and unicode-ident 1.0.12 ((MIT OR Apache-2.0) AND Unicode-DFS-2016) only run while it is built.
- Rust 1.99.1's standard library (MIT OR Apache-2.0), linked in.
- Used to build, not in the result: Debian's compilers, macOS's C headers from Apple's open source releases (APSL) and LLVM's
  C++ headers (Apache-2.0 WITH LLVM-exception), both as Zig 0.17.1 carries them.

The licence texts are in the tarball and are installed to `/Library/Anathema/Vulkan/LICENSES/nvk`; a copy of the library must
keep them.

## hasvk, Mesa's Vulkan driver for Intel's 4th generation Core processors and the HD 6000 (tools/m27/hasvk)

`build.sh` there fetches Mesa at commit 6ba18dfde6c2 (https://mesa3d.org) and builds `libvulkan_intel_hasvk.dylib` with our
32 patches (`patches/`, MIT, to MIT files) and patch 0004 of NVK's. An installer's bundle that ships AnathemaHSW or AnathemaBDW carries the
result as `anathema-hasvk-macos-x86_64.tar.gz`. What it was compiled from (the same check as NVK's):

- Mesa's files: MIT, nearly all; those listed for NVK under Apache-2.0, BSL-1.0, BSD-3-Clause, BSD-2-Clause, CC0-1.0 OR Apache-2.0
  and SGI-B-2.0; `src/intel/compiler/elk/elk_disasm.c` HPND-sell-variant; `include/drm-uapi/dma-buf.h` GPL-2.0 WITH
  Linux-syscall-note, an interface header. 68 files have no licence line (lists of chips, registers and counters, mostly); Mesa's
  `docs/license.rst` puts them under MIT.
- No Rust, no crates. Used to build, not in the result: the same as for NVK.

The licence texts are in the tarball and are installed to `/Library/Anathema/Vulkan/LICENSES/hasvk`; a copy of the library must
keep them.

## amdgpu, FreeBSD's drm-kmod and LinuxKPI, and AMD's firmware (AnathemaRadeon)

AnathemaRadeon itself is by BluePhi09 (its beginning, [#343](https://github.com/summythq/anathema/pull/343)) and goldenarmyrebel
([#350](https://github.com/summythq/anathema/pull/350)), with Anathema's work on Vega chips on top; MIT like the rest.

`tools/m27/kext/AnathemaRadeon/build.sh` builds amdgpu from https://github.com/freebsd/drm-kmod at commit a6dd136bda18 on files of
https://github.com/freebsd/freebsd-src at commit be7ed462ef97 and on our own layer (MIT). Neither is in this repository. amdgpu is
Copyright Advanced Micro Devices, Inc. and others, MIT; FreeBSD's files are BSD-2-Clause and BSD-3-Clause, some of drm-kmod's
"GPL-2.0 OR MIT", used under MIT. The build reads the licence of every file the compiler opened and stops at one that is GPL only.

The kext carries AMD's firmware for the Ryzen 5000 processors' graphics (`amdgpu/green_sardine_*.bin` of linux-firmware 20261019),
unchanged; it is not in this repository. AMD's notice, which is in the kext too (`Contents/Resources/LICENSE.amdgpu`):

```
Copyright (C) 2024  Advanced Micro Devices, Inc. All rights reserved.

REDISTRIBUTION: Permission is hereby granted, free of any license fees,
to any person obtaining a copy of this microcode (the "Software"), to
install, reproduce, copy and distribute copies, in binary form only, of
the Software and to permit persons to whom the Software is provided to
do the same, provided that the following conditions are met:

No reverse engineering, decompilation, or disassembly of this Software
is permitted.

Redistributions must reproduce the above copyright notice, this
permission notice, and the following disclaimers and notices in the
Software documentation and/or other materials provided with the
Software.

DISCLAIMER: THE USE OF THE SOFTWARE IS AT YOUR SOLE RISK.  THE SOFTWARE
IS PROVIDED "AS IS" AND WITHOUT WARRANTY OF ANY KIND AND COPYRIGHT
HOLDER AND ITS LICENSORS EXPRESSLY DISCLAIM ALL WARRANTIES, EXPRESS AND
IMPLIED, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NON-INFRINGEMENT.
COPYRIGHT HOLDER AND ITS LICENSORS DO NOT WARRANT THAT THE SOFTWARE WILL
MEET YOUR REQUIREMENTS, OR THAT THE OPERATION OF THE SOFTWARE WILL BE
UNINTERRUPTED OR ERROR-FREE.  THE ENTIRE RISK ASSOCIATED WITH THE USE OF
THE SOFTWARE IS ASSUMED BY YOU.  FURTHERMORE, COPYRIGHT HOLDER AND ITS
LICENSORS DO NOT WARRANT OR MAKE ANY REPRESENTATIONS REGARDING THE USE
OR THE RESULTS OF THE USE OF THE SOFTWARE IN TERMS OF ITS CORRECTNESS,
ACCURACY, RELIABILITY, CURRENTNESS, OR OTHERWISE.

DISCLAIMER: UNDER NO CIRCUMSTANCES INCLUDING NEGLIGENCE, SHALL COPYRIGHT
HOLDER AND ITS LICENSORS OR ITS DIRECTORS, OFFICERS, EMPLOYEES OR AGENTS
("AUTHORIZED REPRESENTATIVES") BE LIABLE FOR ANY INCIDENTAL, INDIRECT,
SPECIAL OR CONSEQUENTIAL DAMAGES (INCLUDING DAMAGES FOR LOSS OF BUSINESS
PROFITS, BUSINESS INTERRUPTION, LOSS OF BUSINESS INFORMATION, AND THE
LIKE) ARISING OUT OF THE USE, MISUSE OR INABILITY TO USE THE SOFTWARE,
BREACH OR DEFAULT, INCLUDING THOSE ARISING FROM INFRINGEMENT OR ALLEGED
INFRINGEMENT OF ANY PATENT, TRADEMARK, COPYRIGHT OR OTHER INTELLECTUAL
PROPERTY RIGHT EVEN IF COPYRIGHT HOLDER AND ITS AUTHORIZED
REPRESENTATIVES HAS BEEN ADVISED OF THE POSSIBILITY OF SUCH DAMAGES.  IN
NO EVENT SHALL COPYRIGHT HOLDER OR ITS AUTHORIZED REPRESENTATIVES TOTAL
LIABILITY FOR ALL DAMAGES, LOSSES, AND CAUSES OF ACTION (WHETHER IN
CONTRACT, TORT (INCLUDING NEGLIGENCE) OR OTHERWISE) EXCEED THE AMOUNT OF
US$10.

Notice:  The Software is subject to United States export laws and
regulations.  You agree to comply with all domestic and international
export laws and regulations that apply to the Software, including but
not limited to the Export Administration Regulations administered by the
U.S. Department of Commerce and International Traffic in Arm Regulations
administered by the U.S. Department of State.  These laws include
restrictions on destinations, end users and end use.
```

## RADV, Mesa's Vulkan driver for AMD's graphics chips (tools/m27/kext/AnathemaRadeon/user)

`build-radv.sh` there fetches Mesa 26.3.1 (https://mesa3d.org) and libdrm 2.4.134 (https://dri.freedesktop.org/libdrm) and builds
`libvulkan_radeon.dylib`, with libdrm inside, with our two patches (`patches/`, MIT, to MIT files) and patch 0004 of NVK's. An
installer's bundle that ships AnathemaRadeon carries the result as `anathema-radv-macos-x86_64.tar.gz`. What it was compiled from
(the same check as NVK's): Mesa's files: MIT, nearly all; the others are under Apache-2.0, BSL-1.0, BSD-2-Clause, BSD-3-Clause,
CC0-1.0 OR Apache-2.0 and SGI-B-2.0; `include/drm-uapi/dma-buf.h` GPL-2.0 WITH Linux-syscall-note, an interface header; 31 files have no
licence line (lists of registers, mostly); Mesa's `docs/license.rst` puts them under MIT. libdrm's: MIT.

The licence texts are in the tarball and are installed to `/Library/Anathema/Vulkan/LICENSES/radv`; a copy of the library must
keep them.

## NVIDIA open GPU kernel modules and GSP firmware (NVClean)

`tools/m27/kext/NVClean` builds NVIDIA's open GPU kernel modules (https://github.com/NVIDIA/open-gpu-kernel-modules,
tag 620.70.06; dual MIT/GPL-2.0, used under MIT) into its kext. Nothing of them is in this repository: `build.sh` fetches
the tag at build time.

NVIDIA's GSP firmware (`gsp_tu10x.bin`, `ucodes_tu10x.bin`, `gsp_ga10x.bin`, `ucodes_ga10x.bin`) comes from NVIDIA's
Linux driver package `NVIDIA-Linux-x86_64-620.70.06.run` under the **NVIDIA Driver License Agreement** (v. February 25,
2025), which is not an open source licence. Its section 1.1(d) allows to "Distribute the SOFTWARE provided for use with operating
system kernels distributed under the terms of an OSI-approved open source license", with the binaries unmodified (except
uncompressing) and the Agreement provided to each recipient; section 2.7 rules out other distribution. Apple publishes the
source of macOS's kernel (xnu) under the APSL 2.0, which is on OSI's list; the built kernel comes under Apple's own terms.
Whether that meets the condition is not settled, and we don't claim that it does. The kexts we distribute contain none of it
(`NVC_NO_FIRMWARE=1`); local builds for one's own machines may embed it (the default). The installer's drive carries
`gsp_ga10x.bin` and `ucodes_ga10x.bin`, the two files of the cards that are switched on, taken from that package, checked by
SHA-256, uncompressed and otherwise unmodified, together with the complete Agreement: see the "Firmware for macOS" section below.

## Firmware for macOS (on the installer's drive)

Cards need firmware from their makers at every start. None of it is in this repository. A release's installer image carries one file,
`macos.firmware`, with the firmware for every card whose driver is switched on, and the installer copies it to
`/Library/Anathema/Firmware/` of the installed macOS, so that a card added later needs no internet.

- What is in it: `crates/anathema-core/data/firmware.json` lists each file with its source, version, SHA-256 and licence.
  `tools/m27/gui/image/firmware-file.py` takes the files from there when the image is built and refuses one that differs.
  They are the makers' files byte for byte; NVIDIA's are uncompressed out of its package, as its licence allows.
- Wi-Fi and Bluetooth (Intel, Realtek, MediaTek, Qualcomm Atheros): from linux-firmware, binary redistribution without
  modification, each under its maker's licence named in the driver sections above.
- NVIDIA graphics: `gsp_ga10x.bin` and `ucodes_ga10x.bin` from `NVIDIA-Linux-x86_64-620.70.06.run`, under the NVIDIA Driver
  License Agreement (v. February 25, 2025). The terms for passing them on are in its sections 1.1(d) and 2.7, quoted in the
  NVClean section above.
- The complete licence texts and notices are beside the file, as `macos.firmware.txt`, on the drive and in macOS. The
  Anathema app opens them from its Finish Setting Up page, and the release's licence archive has them in `macos-firmware/`.
- Not in it: firmware for Broadcom b43, which may not be redistributed (see Graphical installer).

## OpenCorePkg's macserial and GenSMBIOS (the generated Mac identity)

`crates/anathema-xboot/src/macid.rs` (the optional identity, off unless asked for in the installer) takes from
OpenCorePkg (https://github.com/acidanthera/OpenCorePkg, `Utilities/macserial`, BSD-3-Clause): the field layout and
encoding of serials and board serials and the board serial's checksum (`FORMAT.md`, `macserial.c`), its `MLBBlock1`
to `MLBBlock3` tables (without the one entry with an O), and the iMac20,1 model data (board-id, product codes, board
codes, years, the example serial's location). From GenSMBIOS (https://github.com/corpnewt/GenSMBIOS, MIT): a few
entries of `Scripts/prefix.json` (Apple's network address prefixes) and the idea of putting one in front of the ROM
value. Nothing of either is run or shipped as a program.

OpenCorePkg's notice:

    Copyright (c) 2016-2017, The HermitCrabs Lab
    Copyright (c) 2016-2020, Download-Fritz
    Copyright (c) 2017-2020, savvas
    Copyright (c) 2016-2020, vit9696

    All rights reserved.

    Redistribution and use in source and binary forms, with or without modification, are permitted provided that the following conditions are met:

    1. Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer.

    2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following disclaimer in the documentation and/or other materials provided with the distribution.

    3. Neither the name of the copyright holder nor the names of its contributors may be used to endorse or promote products derived from this software without specific prior written permission.

    THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

GenSMBIOS's notice:

    MIT License

    Copyright (c) 2018 CorpNewt

    Permission is hereby granted, free of charge, to any person obtaining a copy
    of this software and associated documentation files (the "Software"), to deal
    in the Software without restriction, including without limitation the rights
    to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
    copies of the Software, and to permit persons to whom the Software is
    furnished to do so, subject to the following conditions:

    The above copyright notice and this permission notice shall be included in all
    copies or substantial portions of the Software.

    THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
    IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
    FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
    AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
    LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
    OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
    SOFTWARE.

## Graphical installer (tools/m27/gui)

Linked into the `anathema-installer` program, all MIT-compatible. The complete list with versions is the
workspace's `Cargo.lock`; the notices are collected for release bundles as for the other programs.

| Component | Licence | Use |
|---|---|---|
| egui, epaint, emath, ecolor | MIT OR Apache-2.0 | the UI toolkit |
| egui_software_backend 0.0.3 | MIT OR Apache-2.0 | CPU rasteriser: draws the UI without a GPU |
| ab_glyph, ttf-parser and their dependencies | Apache-2.0 / MIT | font rendering inside egui |
| png, serde, serde_json, sha2, libc | MIT OR Apache-2.0 | screenshots, the core's JSON events, the licence digest |
| drm (Linux only) | MIT | the firmware framebuffer through DRM dumb buffers |
| Piazzolla, EB Garamond Cond, Pixelify Sans, Martian Mono | SIL OFL 1.1 | the faces `installers/linux/fonts` ships, with their licence texts there |
| Martian Mono 87 (`tools/m27/gui/installer/assets/fonts/MartianMono87.ttf`) | SIL OFL 1.1 | Martian Mono fixed at 87 percent width, renamed as the licence asks of a modified version; licence text beside it |
| Keyboard layout tables (`tools/m27/gui/installer/assets/keymaps/keymaps.txt`) | MIT/X11 (xkeyboard-config) | generated from xkeyboard-config with libxkbcommon on the build host; neither is linked or shipped |

The UEFI stub (`tools/m27/gui/stub`, our own, MIT) links the `uefi` crate 0.42 and its parts (MIT OR
Apache-2.0) and nothing else.

### The boot image (aggregated, not linked; nothing of it is in the repository)

The image puts separate programs side by side with ours. Buildroot 2026.11 fetches each at build time, pinned by
hash; `make legal-info` in the image build collects their licence texts and sources, which go out with every
image we publish (the source offer). None of them is linked into our programs: the installer talks to them as
processes (wpa_supplicant over its control socket, the others by running them) or through the kernel's system
calls.

| Component | Version | Licence | Use |
|---|---|---|---|
| Linux kernel | 7.3.7 | GPL-2.0 with the syscall exception | the kernel; driver set after Ubuntu's generic configs |
| musl | Buildroot's (Bootlin toolchain) | MIT | C library of the base system and of our static programs |
| busybox | 1.38.0 | GPL-2.0 | init, shell, udhcpc, mdev, mkfs.vfat and the small tools |
| kmod | 34.3 | LGPL-2.1+ (library), GPL-2.0+ (tools) | modprobe by alias |
| e2fsprogs | 1.47.4 | GPL-2.0+ (programs), LGPL-2.0, BSD-3-Clause, MIT (libraries) | mke2fs for the build area |
| util-linux (parts) | 2.41.5 | GPL-2.0+, LGPL-2.1+, BSD | libblkid, libuuid for e2fsprogs |
| wpa_supplicant | 2.12 | BSD-3-Clause | Wi-Fi |
| iw | 6.17 | ISC | Wi-Fi regulatory domain |
| wireless-regdb | 2026.09.03 | ISC | the regulatory database |
| libnl | 3.12.0 | LGPL-2.1+ | netlink for wpa_supplicant and iw |
| OpenSSL | 3.5.10 | Apache-2.0 | cryptography for wpa_supplicant |
| ca-certificates (the Mozilla CA list) | 20260816+nmu1 | MPL-2.0 (the data; the package's GPL-2.0+ script is not shipped) | the public certificate authorities a Wi-Fi sign-in server is checked against |
| zlib | 1.4 | Zlib | kmod |
| b43-fwcutter | 019 | BSD-2-Clause | extracts Broadcom firmware on the user's PC (see below) |
| usbmuxd | git 78a75a31 (after 1.1.1) | GPL-2.0 or GPL-3.0 | pairs with an iPhone ("Trust This Computer?") so it shares its connection over USB; run as its own program, started at boot |
| libimobiledevice | 1.4.0 | LGPL-2.1+ (library), GPL-2.0+ (tools) | used by usbmuxd for the pairing; not linked into anything of ours |
| libusbmuxd | 2.1.1 | LGPL-2.1+ | for libimobiledevice |
| libimobiledevice-glue | 1.3.2 | LGPL-2.1+ | for the three above |
| libtatsu | 1.0.5 | LGPL-2.1+ | a library libimobiledevice links; unused here |
| libplist | 2.7.0 | LGPL-2.1+ | property lists for the above |
| libusb | 1.0.30 | LGPL-2.1+ | USB access for usbmuxd |
| libcurl | 8.23.0 | curl (MIT-like) | for libtatsu |
| linux-firmware (selected files) | 20261019 | per file, as WHENCE says; each file's licence text ships beside it in `LICENSES/` | network and storage firmware |

**iPhone tethering.** usbmuxd and the libimobiledevice libraries are GPL and LGPL programs of their own in the
image, unmodified, built by Buildroot from the project's releases (pinned by hash; `image/package/anathema-*`).
The installer does not link them and does not call into them: usbmuxd runs beside it and the kernel's ipheth driver
does the rest. Their licence texts and sources go out with the image like the kernel's and busybox's.

**Certificate authorities.** The data is unmodified. A notice with the licence and where the source is ships on the
stick and in the image (`image/licenses/ca-certificates.txt`), and `certdata.txt` goes into the licence archive
(`image/licence-archive.py`).

**Firmware.** Only files that a built network or storage driver declares, that linux-firmware carries and that
Ubuntu ships are taken (`image/board/firmware.py`); the image build fails if one is missing. The licence file
WHENCE names for each goes onto the stick and into the image.

**Broadcom b43 and b43legacy.** Their firmware may not be redistributed, so no image of ours contains it. On a
PC with such a chip the installer offers to fetch Broadcom's own driver archive (pinned by sha256) over a cable
or a tethered phone and to extract the firmware there with b43-fwcutter; the result stays in that PC's RAM.
Chips that only Broadcom's `wl` driver supports are named as not supported.

**Not taken:** firmware for ipw2100, ipw2200, zd1211rw and cassini is in no linux-firmware release; these four
drivers are built but their adapters will not start (listed as known gaps by the build check).

## Linux i915, as OpenBSD carries it (AnathemaHSW and AnathemaBDW, Haswell and Broadwell 3D engine)

`tools/m27/kext/AnathemaHSW/hgt.cpp` and `hgt_regs.h` are a rewrite of parts of Linux's i915 driver for Anathema, taken from
OpenBSD's copy (openbsd/src f7752989, `sys/dev/pci/drm/i915`). Files used: `gt/intel_ring_submission.c`, `gt/gen6_ppgtt.c`,
`gt/gen6_engine_cs.c`, `gt/intel_engine_cs.c`, `gt/intel_ggtt.c`, `gt/intel_gtt.h`, `gt/intel_gt.c`, `gt/intel_reset.c`,
`gt/intel_workarounds.c`, `gt/intel_engine_regs.h`, `gt/intel_gt_regs.h`, `gt/intel_gpu_commands.h`, `intel_clock_gating.c`,
`intel_uncore.c`, `gt/intel_rps.c` (clock), `gt/intel_ggtt_fencing.c` and `i915_reg.h`; for Broadwell (AnathemaBDW, the same files built with `HGT_GEN=8`) the page entries,
workarounds and sleep states of `i915_gem_gtt.c`, `intel_ringbuffer.c`, `intel_pm.c` and `i915_reg.h` of Linux v4.9 (MIT, Copyright (c) Intel Corporation); `hgt_parse.cpp` follows `i915_cmd_parser.c` (Copyright (c) 2013 Intel
Corporation) and takes command lengths from Mesa's `src/intel/genxml` (MIT, Copyright (C) 2016 Intel Corporation). Licence: MIT, Copyright (c) 2003-2023 Intel Corporation; `i915_reg.h` also Copyright 2003
Tungsten Graphics, Inc. Each file's own header was checked; the notice is at the
top of `hgt.cpp`. Nothing was taken from `i915_module.c` or the GVT files.

## OpenBSD uhci(4) and ohci(4) (AnathemaUSB1)

`tools/m27/kext/AnathemaUSB1/usb1.h` and `usb1_dev.h` port the controller parts of OpenBSD `sys/dev/usb/uhci.c` and
`ohci.c` (start-up, schedules, transfers, port resets); the hub, HID and IOKit sides are Anathema's own.
`uhcireg.h` (revision 1.16) and `ohcireg.h` (revision 1.14) are OpenBSD's files with their headers kept. All of it is
BSD-2-Clause, Copyright (c) 1998, 2004, 2005 The NetBSD Foundation, Inc., from code contributed by Lennart
Augustsson at Carlstedt Research & Technology; the notice is at the top of `uhcireg.h` and `ohcireg.h`.

## Trackpad reports (AnathemaI2CHID)

`tools/m27/kext/AnathemaI2CHID/apple_trackpad.h` is BluePhi09's ([anathema-drivers #3](https://github.com/summythq/anathema-drivers/pull/3)),
made from goldenarmyrebel's `ZenTrackpad.h` ([#396](https://github.com/summythq/anathema/pull/396)). The values of feature reports D0, A1,
D3 and 7F are those a Magic Trackpad 2 gives, as VoodooInput's emulation of it does.

## Graphics card names (AnathemaACPIPlatform)

`tools/m27/kext/AnathemaACPIPlatform/gpu_names_table.h` is made by `gen_gpu_names.py` beside it, from names only:

- Intel: Mesa 26's `include/pci_ids/{iris,crocus,i915,i830}_pci_ids.h`. MIT, Copyright the Mesa authors (Intel Corporation
  and others).
- AMD by revision: libdrm 2.4.134's `data/amdgpu.ids`. MIT, Copyright the libdrm authors (Advanced Micro Devices, Inc.
  and others).
- NVIDIA and other AMD cards: the PCI ID Project's `pci.ids` (version 2026.12.03, https://pci-ids.ucw.cz/), which may be
  used under the GNU GPL 2 or later or the 3-clause BSD license; Anathema takes it under the BSD license.
  Copyright (c) Martin Mares and Albert Pool.

MIT (Mesa, libdrm): Permission is hereby granted, free of charge, to any person obtaining a copy of this software and
associated documentation files (the "Software"), to deal in the Software without restriction, including without
limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software,
and to permit persons to whom the Software is furnished to do so, subject to the following conditions: the above
copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.
THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

3-clause BSD (pci.ids): Redistribution and use in source and binary forms, with or without modification, are permitted
provided that the following conditions are met: (1) redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer; (2) redistributions in binary form must reproduce them in
the documentation and/or other materials provided with the distribution; (3) neither the name of the copyright holder
nor the names of its contributors may be used to endorse or promote products derived from this software without
specific prior written permission. THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY
EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT,
INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY
OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT
OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

## OpenBSD urndis(4) (AnathemaRNDIS, internet from a phone on USB)

`tools/m27/kext/AnathemaRNDIS/AnathemaRNDIS.cpp` follows OpenBSD's `sys/dev/usb/if_urndis.c` 1.75: the RNDIS messages
and their order, the walk over received messages and the classes it matches. ISC, Copyright (c) 2010 Jonathan Armani,
Fabien Romano and Michael Knudsen; the notice is at the top of the file.

## FreeBSD hwpstate_intel(4), est(4) and powerd(8) (AnathemaIntelSpeed, the speed of Intel processors)

`tools/m27/kext/AnathemaIntelSpeed/speed.h` follows FreeBSD's `sys/x86/cpufreq/hwpstate_intel.c` (Copyright (c) 2018 Intel
Corporation), `sys/x86/cpufreq/est.c` and `usr.sbin/powerd/powerd.c` (both Copyright (c) 2004 Colin Percival, Copyright (c) 2005
Nate Lawson). BSD-2-Clause; the notice is at the top of the file.
