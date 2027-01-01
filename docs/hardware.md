# Hardware compatibility

## What works, in short

For the installer of 0.2.0. Problems and what to try are in [troubleshooting](troubleshooting.md).

- **Processor:** Intel from the 4th to the 10th generation works best. AMD Ryzen is experimental. 11th to 14th generation Intel chips have new start code since 0.1.3. Users have reported the desktop on three 13th generation laptops (Core 3 100U, i3-1315U, i5-13420H). 11th, 12th and 14th generation chips have only been tried as simulated processors in virtual machines: tell us how yours does. None of them has a released driver for its built-in graphics, so the processor draws everything, which is slow. Low-power Pentium, Celeron and Atom chips have new start code in 0.2.0, also tried only in virtual machines; before that macOS stopped while starting. Desktop Pentium and Celeron chips of the 4th to 10th generation have no AVX, and macOS 27 can't start on them; the installer says so and stops before it changes anything. A Core i3, i5 or i7 of the same generation has AVX.
- **BIOS:** if Windows on the PC uses BitLocker, save its recovery key first (Windows can ask for it afterwards). Then: UEFI, Secure Boot off, Resize BAR off.
- **Graphics:** not accelerated on most PCs. Some NVIDIA RTX 30 and RTX 50 cards have a new driver (NVClean), and so do the built-in Radeon of AMD's Ryzen 5000 laptop processors (AnathemaRadeon), the HD 4600 of Intel's 4th generation desktop processors (AnathemaHSW) and the HD 6000 of the MacBook Air 2015 and 2017 (AnathemaBDW). NVIDIA's firmware comes with the installer.
- **Network:** a cable is the safe choice. Realtek 2.5 and 5 Gbit ports (RTL8125, RTL8126) have a driver now, and five more kinds of wired cards. Built-in Wi-Fi is new, slow and for [some cards](#wi-fi) only; earlier builds of the drivers have joined networks on real PCs, this one has not run on one.
- **Laptops:** built-in keyboards and touchpads have drivers now. Keep a USB keyboard and mouse at hand.
- **Drivers marked "New"** in the installer have not run on a real PC yet. If three starts in a row fail, the PC starts without them and says so.
- Systems installed with 0.1.3 or earlier do not get these drivers by themselves. They need a new installation, which erases the drive you choose.

## What the installer carries, by kind

Every driver below is in every installation and loads by itself when its card is there. The states mean:

- **Works on a real PC**: somebody ran it on a real card or board and told us. It does not mean every chip of the family works.
- **Tried on a real card in a virtual machine**: the card was real, the PC around it was not. Reports are welcome.
- **Tried on a model only**: it ran on an emulated card in a virtual machine, never on a real one. Reports are welcome.
- **Not supported**: no driver in the installer.

"An earlier version" means that the driver has changed since that run, and the version in this installer has only met emulated cards.

This list is checked by a test against `crates/anathema-core/data/kexts.json`, the one list of our drivers: a driver that is missing here, or listed with another state, fails the build.

### Ethernet

| Cards | Driver | State | What we know |
| --- | --- | --- | --- |
| Intel gigabit: 82540EM, 82545EM, 82574L, I217 to I219, I210, I350 and more | AnathemaEM | Works on a real PC | An earlier version, on a Z390 board. Not every chip of the list has been seen. |
| Realtek gigabit: RTL8111, RTL8168 | AnathemaRE | Works on a real PC | An earlier version, on an A520 board (RTL8168H). The changes since then ran on a real RTL8111G in a virtual machine. |
| Realtek 2.5 and 5 gigabit: RTL8125, RTL8126, Killer E3000 | AnathemaRGE | Works on a real PC | An earlier version, on one RTL8125B board, at 1 gigabit. 2.5 gigabit and the other chips only on models. |
| Intel 2.5 gigabit: I225, I226 | AnathemaIGC | Tried on a model only | |
| Killer E2200 to E2500, Atheros AR816x, AR817x | AnathemaALC | Tried on a model only | Marked "New". |
| Atheros AR8131, AR8132, AR8151, AR8152 | AnathemaALC | Tried on a model only | Marked "New", not proven on real hardware. There is no model of these chips: their code ran on the AR8171 model with their number. |
| Broadcom BCM57765 family | AnathemaBGE | Tried on a model only | Marked "New". |
| Older Broadcom, BCM5721 to BCM57790 | AnathemaBGE | Tried on a model only | Marked "New", not proven on real hardware. There is no model of these chips: their code ran on the BCM57766 model with their number. Not driven: BCM5906 and the server chips BCM5717 to 5720, 5725, 5727, 5761, 5762. |
| Aquantia 2.5 to 10 gigabit | AnathemaAQ | Tried on a model only | Marked "New". |
| Intel 10 gigabit: 82599, X540, X550 | AnathemaIX | Tried on a model only | Marked "New". |
| Marvell Yukon 2 | AnathemaMSK | Tried on a model only | Marked "New". |
| Phones on the USB cable that share their internet by RNDIS (Android before 14) | AnathemaRNDIS | Tried on a model only | Marked "New". No real phone yet. Not for iPhones. |
| USB adapters with ASIX AX88178A or AX88179 | AnathemaAXEN | Not supported | It stopped macOS on 26C62 with the emulated adapter, so it is left out. |

### Wi-Fi

Marked "New", slow (no 802.11n or faster, no 6 GHz). The firmware these cards need comes with the installer, so Wi-Fi needs no other connection first; the makers' licenses are in macOS under `/Library/Anathema/Firmware`. WPA3 and protected management frames have joined simulated access points only. A hidden network does not come back by itself after its access point was away for about a minute; opening the Wi-Fi settings brings it back.

| Cards | Driver | State | What we know |
| --- | --- | --- | --- |
| Intel AC 9260, 9560, AX200, AX201, AX203, AX210, AX211 | AnxWiFi80211 | Tried on a real card in a virtual machine | Earlier versions: one Intel 9462 joined a network on a real PC, and one AX201 in a virtual machine joined a WPA2 network from System Settings at 12 to 15 Mbit/s. The other cards only on models. |
| MediaTek MT7921, MT7922 (AMD RZ608, RZ616) | AnxWiFi80211 | Tried on a model only | An earlier version joined a network on a real PC with an MT7921. |
| Qualcomm WCN6855 | AnxWiFi80211 | Tried on a model only | |
| Realtek RTL8852AE, RTL8852CE | AnxWiFi80211 | Tried on a model only | An earlier version joined a network on a real PC with an RTL8852CE. |
| Realtek RTL8821CE, 8822BE, 8822CE, 8723DE, 8723BE | AnxWiFi80211 | Tried on a model only | In macOS only with simulated RTL8821CE, 8822CE (WPA2 and WPA3) and 8723BE (WPA2). The 8822BE and 8723DE have not been tried in macOS at all. |
| USB sticks with a Realtek RTL8822BU, RTL8821CU or RTL8822CU | AnxWiFi80211 | Tried on a model only | A simulated RTL8822BU joined a WPA3 network from System Settings. Joining again after it was pulled out is not proven. The other two only in tests of the code. |
| Atheros AR9485 | AnxWiFi80211 | Tried on a real card in a virtual machine | It joined a WPA2 and a WPA3 network. The link was slow, also under Linux on the same card. Not tried on a real PC. No firmware needed. |
| Atheros AR9380, AR9580, AR9462, AR1111, QCA9565 | AnxWiFi80211 | Tried on a model only | The driver loads in macOS and was tested on a made-up card; it has not joined a network yet. No firmware needed. |
| Bluetooth adapter TP-Link UB500 (USB, 2357:0604) | AnathemaBTFirmware | Works on a real PC | On an OptiPlex 3040, with an earlier build of the driver: on by itself, headphones with sound, a mouse and a keyboard paired and worked, and after each of 10 sleeps Bluetooth was back. The microphone of a headset records; while a program uses it, the sound in the headset drops to telephone quality (8 kHz). The exact driver of this version has run with it in a virtual machine only. |
| Other Bluetooth controllers on USB of Intel (8087:*), Realtek, MediaTek (MT7921, MT7922, MT7925) and Qualcomm Atheros (AR3012) | AnathemaBTFirmware | Tried on a model only | Marked "New". The driver loads their firmware, then Apple's Bluetooth service takes them. A real Intel AX201 got its firmware but stays Off: it refuses the way Apple's service searches, and a real AX200 refuses it too. |
| Bluetooth adapters on USB with CSR's or Broadcom's own numbers (0a12:*, 0a5c:*) | AnathemaBTFirmware | Tried on a model only | Marked "New". They run without a firmware file, the driver only gives them the name Apple's service waits for. Adapters with a vendor's own USB class are not covered. |
| Untested Bluetooth adapters, off without the boot argument `anx_btmore=1`: Qualcomm's QCA6174 and QCA9377 and their relatives (0cf3:e300, e500, e007, e009, 9378; 04ca:3014 to 3016; 0b05:1825 and 40 more ids) | AnathemaBTFirmware | Tried on a model only | No real one has been seen. With the argument their firmware is loaded; the driver leaves chips alone it has no file for. |
| Untested Bluetooth adapters, off without `anx_btmore=1`: Qualcomm's WCN6855 and WCN785x, in many laptops with an AMD processor since 2021 (0cf3:e600, e700; 0489:e0c7, e0c9, e0cc, e0d0, e0d6; 04ca:3022; 10ab:9309; 28de:1401) | AnathemaBTFirmware | Tried on a model only | No real one has been seen. With the argument their firmware is loaded. A board whose settings file linux-firmware doesn't have is left alone, its name is in the log. |
| Untested Bluetooth adapters, off without `anx_btmore=1`: any other controller of the Bluetooth USB class | AnathemaBTFirmware | Tried on a model only | No real one has been seen. Realtek's and MediaTek's get their firmware, others must run without. Adapters with a vendor's own USB class (many of Broadcom's) are not covered. |
| Other Intel cards older than the AC 9260, Realtek RTL8851BE, 8852BE, 8922AE | none | Not supported | The hardware check says so. A driver for Intel 7260, 3160, 7265 (the 7265D too), 8260 and 8265 is there but switched off: it has only met simulated cards. The boot argument `anxwifi_7000=1` (7260, 3160, 7265) or `anxwifi_8000=1` (8260, 8265) switches it on. Intel 3165, 3166 and 3168 have no driver. |

AnxWiFi80211 also has a driver for Qualcomm Atheros QCA6174, QCA6164 and QCA9377. It is not in the table because it has not been tried on a real card: in macOS it has only met an emulated QCA6174, with WPA2, and the QCA6164 and QCA9377 only in tests of the code.

It also has one for Intel's Centrino Wireless-N 105 and 2230 and Advanced-N 6235. It is not in the table because no real card has run it: it was tried in macOS on simulated cards only. These cards can't join networks that take WPA3 only or that require protected management frames, and the driver has no 802.11n speeds and no power saving yet.

### Sound

| Chips | Driver | State | What we know |
| --- | --- | --- | --- |
| Sound on the mainboard (HD Audio, for example Realtek ALC1220) | AnathemaHDA | Works on a real PC | Playback reported on a Z390 board and an A520 board. Recording has been tried on models only: Safari, Chrome and Voice Memos recorded a test tone. A laptop's microphone jack is offered only while something is plugged in, so macOS records from the built-in microphone otherwise. Sound over HDMI and DisplayPort was tried on a model only. |

### Laptop keyboards and touchpads

Keep a USB keyboard and mouse at hand. Gestures of touchpads on I2C are off: they have been seen on a simulated touchpad only. `anpadgesture=1` in the boot arguments tries them. Two-finger scrolling depends on the touchpad.

| Parts | Driver | State | What we know |
| --- | --- | --- | --- |
| Keyboard and touchpad over PS/2 | AnathemaPS2 | Works on a real PC | One HP laptop, with an earlier version. Two laptops reported dead keyboards with 0.1.2. |
| Touchpad over HID on I2C (Intel and AMD) | AnathemaI2CHID | Works on a real PC | One HP laptop, with an earlier version. Touch screens on a model only: a second tap on the same spot left the pointer behind; the click itself was right. Cured in 1.2.8. |
| Interrupts of AMD laptops' touchpads | AnathemaAMDGPIO | Tried on a model only | AMD laptops have not been seen with it. |
| Keyboard and trackpad of the 13-inch MacBook Air of 2015 and 2017 (USB) | AnathemaUSBTrackpad | Works on a real PC | One 2017 MacBook Air: typing, pointer, clicking and two-finger scrolling. The top row's keys have been seen on a model only. With Smart Zoom on, a two-finger tap zoomed there instead of opening the menu; the cure has been seen on a model only. The keyboard's own light has no driver. |
| Battery, lid and brightness | AnathemaPlatform | Tried on a model only | QEMU models of the battery, the charger and the lid. On a model of the 2017 MacBook Air, F1 and F2 change the panel's brightness and macOS shows its display. |
| Faster AMD clocks | AnathemaCPPC | Not supported | |
| Turbo speed of Intel processors | AnathemaIntelSpeed | Works on a real PC | On by itself up to about the 5th generation (Broadwell). Tested on one real processor (i7-5650U, Broadwell): 2.1 to 3.1 GHz. Newer ones, and all with HWP, are only simulated and left alone unless the boot argument `anspeed=1` is set. `anspeed=0` turns it off everywhere. A long full load is not measured yet. |

### Graphics and other

| Parts | Driver | State | What we know |
| --- | --- | --- | --- |
| SD card readers: Realtek PCI Express readers (RTS5209, 5227, 5229, 522A, 5249, 525A, 5286, 5287, 5289) and standard ones (SDHCI) | AnathemaSD | Tried on a model only | Marked "New". Emulated readers only; of Realtek's, the RTS522A and RTS525A. |
| The SD card slot of the 2017 MacBook Air (a USB reader, 05ac:8406) | Apple's own USB storage driver | Starts on a real PC | On the real one macOS takes the reader; no card has been tried in it. On a model, FAT32 and exFAT cards were read, written, ejected and pulled out. A card pulled out without ejecting is noticed only when a program next uses it. |
| Screens of virtual machines (virtio-gpu and others) | AnathemaFB | Tried on a model only | Virtual machines only. |
| Screen of VMware's virtual machines (SVGA II) | AnathemaFB | Tried on a model only | But in VMware Workstation 26 version 1.1.3 drew the desktop, also after a restart, and took 6 sizes asked for from inside, up to 3840x2160 (22 are offered). macOS refuses to sleep in VMware, only the screen goes dark. Following the size of VMware's window was only seen on QEMU's copy of this card. The processor draws, there's no 3D. The desktop is meant to take the size of VMware's window; while it does, System Settings lists only that size. The boot argument `anvmtools=0` turns this off, `anfb=0` the driver. |
| Network card of VMware's virtual machines (vmxnet3) | AnathemaVMX | Tried on a model only | Marked "New". In VMware Workstation 26 it got its address by itself, also after a restart, and moved 600 MB each way without a wrong byte. It was not faster than the e1000e card there. |
| Disk controller of VMware's virtual machines (PVSCSI) | AnathemaPVSCSI | Tried on a model only | But in VMware Workstation 26 a second disk on it kept 600 MB without a wrong byte. Starting macOS from such a disk was only seen on QEMU's copy of this controller. `anx_off=pvscsi` turns the driver off: not on a Mac that starts from this disk. |
| NVIDIA graphics cards: RTX 30 (GA104, GA107) and RTX 50 | NVClean | Tried on a real card in a virtual machine | The firmware comes with the installer. If the card doesn't start, the processor draws the desktop. |
| Graphics and own screen of laptops with AMD's Ryzen 5000 processors (Cezanne, 1002:1638) | AnathemaRadeon | Tried on a real card in a virtual machine | Marked "New". One laptop's chip drew the desktop on its own screen. No other screens, no video decoding. If the screen stays black, start with `anx_off=radeon`: the processor draws, as before. The Radeon 860M (1002:1114) is off: with the boot arguments `radeon=sdma radeonapps=1` programs draw with it, the desktop stays as before. Tried by its author on one laptop. Barcelo, the sister chip in some Ryzen 5000 laptops (1002:15e7), is off: the boot argument `radeonbarcelo=1` turns the driver on for it. Tried on a simulated chip only. |
| Intel HD 4600 of desktop processors (Core i3, i5 and i7, 4th generation; PCI id 8086:0412) | AnathemaHSW | Tried on a real card in a virtual machine | Desktop, Safari, films and Metal programs, on one i7-4790K. The PC can sleep, and the picture comes back after it: seen in a virtual machine only, never on a real PC. If it stays black there, please report it. A second and third screen worked with simulated monitors only. The boot argument `anhsw=0` turns the 3D side off: the processor draws then, and the PC can still sleep. `anfb=0` leaves the screen to macOS's own driver, without sleep. A few Metal programs draw wrong or are refused. The other graphics of this generation (HD 4400, HD 5000, laptops) are not supported. |
| Intel HD 6000 (PCI id 8086:1626: MacBook Air 2015 and 2017, a few small PCs with a 5th generation Core i5 or i7) | AnathemaBDW | Works on a real PC | On one MacBook Air 7,2 it drew the desktop, and 2,204 Vulkan conformance cases beside it ended without a failure. That was some hours in all, with an earlier build. The screen stays lit and the computer doesn't go to sleep by itself: sleep with this driver was only seen on a simulated chip. An external monitor and a PC that isn't a Mac have never been tried. The boot argument `anbdw3d=0` turns all of it off: the processor draws then, as before. The other graphics of this generation (HD 5300, 5500, 5600, Iris 6100) are not supported. |
| Graphics of Intel's 13th generation laptop processors (Raptor Lake-P and -U: 8086:a7ad, a7a8, a720, a721, a7a0, a7a1, a7a9, a7aa, a7ab, a7ac) | AnathemaXe | Not supported | Experimental, for developers: it is in no installer and does nothing without the boot argument `anametal=1`. An earlier build drew the desktop on one laptop, an HP with a Core 3 100U (a7ad). On a7a8 (Core i5-13420H) the start tests passed, and Knap's tester reported the desktop with an earlier state and another variant of AnathemaFB; the screen part stays off there without `anxefb=1`. The other eight are listed because Mesa describes them as the same GPU: nothing has run on any of them, and their screen part is off without `anxefb=1` too. The version in this branch has not run on any of the ten. Its Vulkan driver has to be built and put in by hand. No sleep, no other screens. The processor draws the desktop. |
| Other graphics cards: AMD, Intel, other NVIDIA | none | Not supported | The desktop is drawn by the processor. |
| Drives in a firmware RAID (Intel RST and others) | AnathemaDriveGuard | Tried on a model only | It keeps macOS off them, so that nothing on them changes. |
| A mirror or stripe of Intel RST, as one drive | AnathemaRAID | Tried on a model only | It can only be read. Every drive of it has to be there and healthy. |
| NVMe drives behind Intel VMD | AnathemaVMD | Tried on a model only | Not with the IOMMU on, and not for drives joined in a RAID. |
| USB ports | AnathemaUSBMap | Works on a real PC | |
| USB 2.0 controllers (EHCI, PCs from before about 2013) | AnathemaUSB2 | Tried on a model only | Lets Apple's own driver work with more than 2 GB of memory. |
| USB 1.1 controllers (UHCI, OHCI, old PCs) | AnathemaUSB1 | Tried on a model only | Keyboards and mice plugged straight into the PC; other USB 1.1 devices only through a USB 2.0 hub. A broken controller that keeps asking for attention costs a little over one processor as long as it lasts. |

## Real PCs, December 20 to 23, 2026

These are reports from testers, mostly not repeated by us. They used different builds, so a result holds for that build. "Desktop" means macOS 27.3 showed its desktop.

| PC | Result | What didn't work, or what it took |
| --- | --- | --- |
| Gigabyte B550I board, AMD, beside Windows | Desktop | Resize BAR off. One screen (with two, the PC restarts while macOS starts). RTL8125B Ethernet only with a newer driver. |
| B550 board, Ryzen 5 5500, RTX 3050 6GB | Booted | Safari froze when "Adaptive Dark Mode" was tried. |
| A520 board, Ryzen 3 4100, Radeon 550 | Desktop | Resize BAR and Above 4G Decoding off. Ethernet, front audio and 1080p video worked. |
| Intel i9-10900, RTX 2070 Super, beside Windows | Desktop, installed in 12 minutes | One screen. Disk images don't open. |
| Intel i9-9900K, Gigabyte AORUS Pro Wifi, UHD 630 | Desktop | 0.1.1. Sound and wired network worked. |
| Intel NUC8 | Desktop | With 0.1.0 the PC then started Anathema instead of the other system. |
| Dell XPS 8700, beside Linux | Desktop | Installed with a candidate of 0.1.2. Needed a fix for a black screen after the start menu, which is in the released 0.1.2. The picture stays at 800 by 600. |
| HP laptop from 2017, beside Windows | Desktop | 0.1.1. Built-in keyboard and touchpad dead, USB keyboard works. White wallpaper. |
| ASUS Vivobook M513UA, Ryzen 5 5500U | Booted | No keyboard or touchpad. |
| Lenovo ThinkPad T14s Gen 2 AMD, Ryzen 7 PRO 5850U | Desktop | Keyboard and trackpad dead. |
| MacBook Pro 2019 (16 inch) | Booted from USB | Needs a changed loader for the T2 chip: not in 0.1.2, but in 0.1.3. |
| HP 14 inch laptop, Core 3 100U (Raptor Lake) | Login window and desktop with local builds | Needs loader and driver changes that are not released. |
| ASUS ROG Flow X13 | Start menu only | 19 of 19 starts went to Linux. macOS was not installed. |
| Acer Nitro ANV15-51, i5-13400H | Stops when the loader hands over | |
| Dell PC with a 12th generation Intel processor | Stops when the loader hands over | |
| Lenovo Legion Pro 7, Ryzen 9 9955HX3D | Stops with a kernel panic | |
| HP Pavilion x360 11-ab047TU, Pentium N3710 | Installs, then stops while macOS starts | |

Some people reported that macOS stopped with Resize BAR on and started with it off.

## Earlier tests and device notes

The rest of this page is about developer builds made with the pipeline in `tools/m27`, not the installer. It was written before the installer was released. Check the [progress table](../PROGRESS.md#where-it-stands) for newer results.

## How status is judged

Each machine is judged in three stages. A later stage only counts if the earlier ones pass.

| Stage | Question | Passes when |
| --- | --- | --- |
| Loader | Does `anathema-xboot` start and hand over to the kernel? | The loader gets through its setup and the kernel starts printing. |
| Kernel | Does the macOS 27.3 kernel stay up and bring up userspace? | The kernel does not panic or hang, the root mounts and launchd starts. |
| Desktop | Does WindowServer draw a desktop? | A login session reaches the desktop with the Dock and Finder. |

On top of that, each device class (storage, USB, network, graphics, audio, Wi-Fi) gets its own row in the [device section](#devices), because a machine can boot and still have no network.

## Tested machines

| Test | What the tester saw | What remains open |
| --- | --- | --- |
| QEMU/KVM, 26C5056a | The single-CPU `full5` run showed Finder, wallpaper, menu bar and Dock icons. [Later tests](../PROGRESS.md#2026-12-13) reached the desktop with two and four CPUs. | One of three early four-CPU runs hit an IPI timeout. Record both the VM configuration and kernel arguments. |
| QEMU/KVM, [26C62](../PROGRESS.md#2026-12-15) | A 27-only Linux build using KDK 26C60 showed Finder, Dock and the menu bar clock with four CPUs. | Individual applications and physical devices need separate tests. |
| Dell OptiPlex 9020, i5-4570, HD 4600, 16 GB | After the early `pmap_recycle_page` panic, a later 27.3 image on internal SATA reached password login, desktop and the installer agreement. USB keyboard and mouse worked on the tested ports. | The image used an older root and kext collection, one core and software graphics. Retest with the 27-only image. |
| HP ProDesk 400 G5, Coffee Lake, UHD 630 | [Recovery report #57](https://github.com/summythq/anathema/pull/57) covers USB input, Ethernet, multiple cores and partial Metal. | The 27.3 desktop and installer require separate tests. |
| Ryzen 5 5500, BIOSTAR A520MHP, [online USB #134](https://github.com/summythq/anathema/pull/134) | The 26C5056a Linux installer booted in UEFI mode. The hardware check reported 31.2 GB of RAM. Wired Ethernet reached Apple over HTTPS and the 27.3 license preview returned to the menu. | The [bundled compatibility table](https://github.com/summythq/anathema/blob/8b13168b541ddfb2ff9c352060b411e0fc1ab288/crates/anathema-core/data/compat.json) flags Ethernet controller `10ec:8168` as unsupported. The run did not test installation, macOS boot or the optional AnathemaRE driver. |
| Ryzen 5 5500, BIOSTAR A520MHP, [UEFI inventory #280](https://github.com/summythq/anathema/pull/280) | An inventory-only build of xboot saved and read back the USB report. All 34 PCI addresses and device IDs, four xHCI controllers and both USB devices matched the Windows inventory. UEFI saw the stick on port 9 and the keyboard on port 10 of `02:00.0`. | The test ended before kernel loading. It did not exercise macOS drivers or verify unused USB ports. |
| Ryzen 5 5500, BIOSTAR A520MHP, local partition-only installer | The 75 GB SATA partition matched the repaired 26C5056a image by SHA-256. After a UEFI console panic, the tester booted with a patched USB loader and reached [Finder, Dock, Terminal, Activity Monitor and Calculator](../PROGRESS.md#2026-12-17). | This run used `cpus=1` and a local backport of the console fallback from `4d5fa89` to the #134 loader. Multicore, Metal, macOS networking, audio and the 26C62 release remain unverified on this board. |
| Ryzen 5 5500, B550, RTX 3050 | An early 27.2 run failed to spawn WindowServer. Later, WindowServer ran for about 90 seconds before exiting. The RTX 3050 test also logged a framebuffer registration failure (hub #534). | A desktop on the current 27-only image remains unverified. |
| Ryzen 5 5500, Gigabyte B550 EAGLE WIFI6, beta1 USB | xboot detected 12 threads and three xHCI controllers, then panicked writing to the UEFI console while logging an SSDT (hub #787). | This run stopped before kernel handoff. It is separate from the earlier WindowServer report. |
| Dell OptiPlex 3040 (real PC), i5-6500T, RTL8111/8168, ordered sleep, 26C62, 2026-12-31 | By the PC's own logs: slept 4 hours (S3), with one background wake after 2 hours (12 s, then asleep again), and was woken by the clock on time. The same session went on: clock right, USB keyboard and mouse, Ethernet and sound back, picture set up again, no panic. This needed a boot argument that is not set by default: as installed, macOS does not offer sleep on this PC. The display driver was an earlier build than the one in the installer. | Sleep from the menu, by closing a lid or when idle; waking by keyboard or power button after a long sleep; a USB drive plugged in; more than 4 hours; other PCs. The screen may come on for about 10 s at a background wake (driver log; nobody watched). |

### If xboot stops while printing ACPI tables

Record the exact panic and loader revision. `Failed to write to stdout` identifies a console write failure. The last ACPI table name alone cannot diagnose a bad table. The [console fallback branch](https://github.com/summythq/anathema/commit/4d5fa89823e4a21a02cb996054ae9d71e4209db9) addresses that failure. A retest on this B550 board is still needed.

[PR #157](https://github.com/summythq/anathema/pull/157) fixed a separate issue on `main`. [xboot](../crates/anathema-xboot/src/main.rs) saves firmware copies in `\anathema\firmware-acpi` and loads overrides from `\anathema\acpi`. Older sticks may have firmware copies mixed with intentional overrides. Check their origin before reusing them.

## Devices

### SATA (AHCI and RAID mode)

The Dell exposed its Intel SATA controller in RAID mode (`8086:2822`). The driver for it also takes the RAID mode IDs of Intel's 4th to 11th generation chipsets that Linux or FreeBSD drives as plain AHCI (`INTEL_RAID_IDS` in `crates/anathema-core/src/kc.rs`); of those, only `8086:2822` has run on a real PC. That result does not establish support for arbitrary RAID controllers or arrays.

**Drives joined in a real RAID** (Intel RST and others; a mirror, a stripe or an SSD cache) can't be written to in macOS. A whole, healthy mirror or stripe of Intel RST is meant to appear as one drive that you can read (`AnathemaRAID`; tried in a VM on image files only, never on a real RAID; the boot argument `anraid=0` turns it off). Of every other RAID macOS sees each member as a drive of its own. Until 0.1.2 it mounted the volumes on both halves of a mirror by itself and changed them, so the halves no longer matched (measured in a VM). `AnathemaDriveGuard` now looks for the RAID's mark and has macOS leave such a drive alone. It is read-only too: a volume that you mount yourself, in Disk Utility or with `diskutil mount`, can only be read, and the drive can't be erased (tried in a VM on image files only, never on a real RAID). The guard knows the marks of Intel, AMD, NVIDIA, Promise, LSI MegaRAID, Adaptec, Silicon Image, VIA, JMicron and HighPoint, and the common format DDF. A drive that can't be read well enough to look for a mark is treated the same way, and so is a RAID drive in a removable dock. Ordinary external drives and USB sticks stay writable, and so does the drive that macOS starts from. A mark that the guard doesn't know isn't noticed.

**Why is this drive read-only?** Type this in Terminal: `ioreg -w0 -rd1 -k AnathemaReadOnlyBecause | grep Because`. It prints one line for each drive that the guard has locked: the reason, and the boot argument that makes this drive an ordinary one again. If it prints nothing, the guard isn't the cause.

**Boot argument for one drive:** `andriveguard=SERIAL`, with the serial number as the command above prints it; several with commas between them. Add it to the line in `\anathema\xargs.txt` on the EFI partition of the drive that macOS starts from, then restart. Do this only for a drive that is certainly not in a RAID. `andriveguard=0` switches the guard off for every drive.

**A drive that left its RAID long ago** can still carry the old mark. Its volumes then don't appear in Finder by themselves, but Disk Utility lists them in grey. Select the volume and click Mount, or use `diskutil list` and `diskutil mount diskXsY`. This is needed again after every start and every time the drive is plugged in. You can read everything on it, but not change, erase or repair it. If you're sure that it isn't part of a RAID any more, start with the boot argument `andriveguard=SERIAL` (above): then it is an ordinary drive again. Nothing on it is damaged. Don't reset the drive in the RAID's own setup just to get rid of the mark: that can erase it, so copy your files first.

**A start that stands still for a minute or more, every time** can come from the drive. macOS tells the drive at each start which blocks are free (TRIM), and waits for the answer; some NVMe drives, among them Samsung's 970 family, are known from other PCs with macOS 12 and later to be slow at this. The start then goes on by itself. Nobody has reported such a drive on Anathema yet; we measured it with simulated drives only. `antrim=SERIAL` in `\anathema\xargs.txt` leaves that out for one drive (several with commas between them, spaces inside a serial number as `_`; `antrim=0`: every drive). It costs something: the drive no longer learns which files were deleted, and may write more slowly and wear sooner. Without this argument nothing changes.

**An NVMe drive that isn't there** may be hidden behind the SATA controller (RAID mode, "Intel RST with Optane") or behind Intel VMD, from about the 6th generation of Core on. macOS has no driver for the first. For VMD there is `AnathemaVMD`, tried in a simulated PC only so far, and only in installers that carry it. The drive isn't damaged. Switching to AHCI in the PC's settings makes it visible, but Windows may not start any more after that unless it was prepared for the change.

### USB (xHCI)

The Dell controller (`8086:8c31`) logged a 15-port limit. Try another physical port and record which ones work. Check whether the image includes [AnathemaUSBMap](../tools/m27/kext/AnathemaUSBMap/) before comparing logs.

### Ethernet

An installation carries the drivers that [kexts.json](../crates/anathema-core/data/kexts.json) marks `always`; the others have a `why`. Of the network drivers in it, EM (a user's Z390 board), RE (a user's A520 board, RTL8168H) and RGE (one RTL8125B board) have run on a real card; IGC, ALC, BGE, AQ, IX and MSK have only met emulated cards, so reports are welcome. If a new driver keeps macOS from starting three times in a row, the loader starts it without the new ones; `anx_off=msk` in the boot arguments leaves one out by hand.

The rest of this section is about building a stick by hand. On Linux, [portable step 70](../tools/m27/r273/pipeline/70-stick-portable.sh) needs `M27_KEXT_LINUX=1` and the SDK kernel headers to build the network drivers. Set `M27_NET=1` to include networking. The table lists portable builder options. Check the actual collection before comparing hardware reports.

| Controller family | Included with networking or additional flag |
| --- | --- |
| Intel 82540EM, 82574L, I217 through I219, I210 and I350 | [AnathemaEM](../tools/m27/kext/AnathemaEM/) by default. `M27_NET_GBE=1` selects the older [AnathemaGbE](../tools/m27/drivers/handoff/ethernet.md) for its smaller set of chips. |
| Broadcom BCM57765 family, BCM5721 to BCM57790 and Aquantia AQC107/AQC113 | AnathemaBGE and AnathemaAQ by default |
| Intel I225/I226 or 82599/X540/X550 | `M27_NET_IGC=1` or `M27_NET_IX=1`, respectively |
| Realtek RTL8111/8168 | `M27_NET_RE=1` |
| Realtek RTL8125A/B/BP/D, RTL8126 or Killer E3000 | none on a stick you build yourself, it's in by default; a published installer has it only if its release carries `AnathemaRGE.kext` (AnathemaRGE; one real RTL8125B board: link at 1 Gbit, about 31 MB without an error, by aiyan's side's reading of its report; 2.5 Gbit and the other chips only ran in QEMU or not at all, please [test it](ethernet-test.md)); `M27_NET_RGE=0` leaves it out |
| Atheros AR813x/815x/816x/817x or Marvell Yukon-2 | `M27_NET_ALC=1` or `M27_NET_MSK=1`, respectively |
| USB ASIX AX88179 or Realtek RTL8153/8156 | `M27_NET_AXEN=1` or `M27_NET_URE=1`, respectively |

The Dell's older image lacked the project driver for its I217-LM. That controller still needs a physical test. See the [QEMU device notes](qemu-patches.md) for the scope of emulation.

### Graphics

The Dell used the firmware framebuffer with software compositing. Seeing the desktop or a moving cursor does not establish Metal acceleration. Report the GPU model, active output and any acceleration test separately. See the [iGPU notes](../tools/m27/drivers/IGPU.md).

### Audio (HDA)

Every installation carries the driver, and one user has reported sound on a Z390 board. Set `M27_HDA=1` in step 70 to include [AnathemaHDA](../tools/m27/kext/AnathemaHDA/README.md). Tests used a QEMU model of the Realtek ALC1220. An early build [recorded silence](../PROGRESS.md#2026-12-15); later ones recorded a test tone in Safari, Chrome and Voice Memos on a model. No recording on a real PC has been reported yet. Report the codec, jack, audible output and application recording separately.

### Wi-Fi and Bluetooth

With `M27_NET=1`, choose `M27_WIFI=native` for a macOS Wi-Fi interface or `M27_WIFI=intel` for an Ethernet interface over the radio. The [drivers](../tools/m27/kext/AnxWiFi80211/README.md) share chip code. Firmware is embedded at build time. Keep real network passwords out of images and boot arguments.

- Intel includes the AX200/201/101/203/210/211 and Wireless-AC 9260/9560/9462/9461 families.
- Portable step 70 adds MediaTek MT7921/MT7922 with `M27_WIFI_MT76=1`, Qualcomm WCN6855/QCA6390 with `M27_WIFI_QWX=1`, Realtek RTL8852AE and RTL8852CE with `M27_WIFI_RTW89=1`, and Realtek RTL8821CE/8822BE/8822CE/8723DE/8723BE with `M27_WIFI_RTW88=1`.

The [reported tests](../PROGRESS.md#2026-12-15) used emulated cards. Physical radios and 6 GHz require separate verification.

Intel's (USB vendor 8087), Realtek's, MediaTek's (MT7921, MT7922, MT7925) and Qualcomm Atheros's (AR3012) Bluetooth controllers need a firmware file at every start. [AnathemaBTFirmware](../tools/m27/kext/README.md#anathemabtfirmware-firmware-for-usb-bluetooth-controllers) loads it and leaves a standard USB Bluetooth controller behind; it is no Bluetooth driver itself. Apple's service waits for an adapter with a certain product name before it uses any, so the driver shows that name until the service has noted it, for two minutes at most (`anx_off=btname` turns that off). Two real adapters were tried, in a virtual machine: a TP-Link UB500 is On, an Intel AX201 stays Off. The UB500 has since worked on a real PC (see the Bluetooth table above). All others only as simulated controllers. Newer Qualcomm chips (QCA6174, QCA9377, WCN6855, WCN785x) are taken with the boot argument `anx_btmore=1` only; Intel controllers on PCIe are not covered.

### Game controllers

**Tried with simulated controllers in virtual machines only. No real controller has been tried.**

- PlayStation 4 (DualShock 4), PlayStation 5 (DualSense) and Logitech F310 (switch on D) on USB: macOS, Safari and Chrome see them, and a game (SuperTux) takes their input. Rumble reaches the PlayStation controllers. A program sets their light colour only while its window is in front. The DualSense's adaptive triggers have not been seen to work.
- Xbox 360 (wired) and Xbox One S on a cable: buttons and sticks arrive, also in Safari and Chrome, and again after a sleep. Rumble reaches the Xbox 360 controller, not yet the Xbox One S.
- Chrome lists a controller only after a button on it has been pressed.
- Other USB game pads are seen only by programs that read them directly.
- Controllers over Bluetooth are not tested.

### Laptops and sleep

A laptop's own keyboard and touchpad have drivers, but have not been tried on every laptop: keep a USB keyboard and mouse at hand. The drivers cover PS/2 and HID over I2C (Intel, AMD). Two-finger scrolling depends on the touchpad's mouse mode; gestures are off, as they have only been seen on a simulated touchpad. If one stays dead, send the lines of `ioreg -l -w0 | grep -E 'Anathema(PS2|I2CHID|AMDGPIO) state'`.

Portable step 70 offers `M27_LAPTOP=1` for battery, lid and backlight. The [platform tests](../tools/m27/drivers/PLATFORM.md) used QEMU models for battery, AC power, lid events, PS/2 typing and I2C touchpad input. Record the display driver and wake source.

**macOS does not sleep in VMware's virtual machines.** Only the screen goes dark.

**Don't count on the lid.** Where macOS can sleep, closing the lid puts it to sleep; seen in a virtual machine only. Where it cannot (Sleep is greyed out in the Apple menu), the screen goes dark and is locked, and the PC stays on until the battery reaches 3 %, then it shuts down. Shut it down before you put it in a bag. On some laptops the panel only gets dim, or stays lit. None of this has been tried on a real laptop.

### CPU

Both [Mac](../tools/m27/r273/pipeline/70-stick.sh) and [portable](../tools/m27/r273/pipeline/70-stick-portable.sh) step 70 default to `cpus=1`. Set `M27_CPUS=0` at build time to omit the limit. The [QEMU launcher](../tools/m27/r273/pipeline/debian/vm.sh) takes `SMP` separately and defaults to one processor. Record the guest's active CPU count as well as both settings.

## Reporting your hardware

Two Discord forum channels exist, for different purposes:

* **`#hardware-support`**: ask for help, for example when your stick does not boot or you are not sure what you are seeing.
* **`#hardware-reports`**: structured reports of how a machine did. Use the button in that forum, which files a GitHub issue for you.

Before testing a PC, you can check which of its devices the boot image has a driver for: put an empty `\anathema\xhwdump` on the stick (the loader then writes `\anathema\hwdump.txt`), or run `tools/hwprobe/hwprobe.sh` from a Linux live USB, and attach that file to the report. See [driver coverage](driver-coverage.md).

Run `cargo run -p anathema-test -- hwinfo` on the PC you tested for a hardware summary. If you have a [warm-reset report](boot-report.md#use-it) from that PC, you can include the saved boot settings and last kernel checkpoint in the same Markdown draft.

```sh
cargo run -p anathema-test -- hwinfo --boot-report report.txt
```

The command prints to the terminal and leaves the file unchanged. The hardware section describes the computer running the command. The previous-boot section comes from the file. Check that it belongs to the right run, especially after a failed save. Fill in the image version and last screen you saw before sharing.

The summary includes only the trial flags, numeric `cpus`, `anfb` and `serial` settings, and a recognized checkpoint or its status. An older report can show **unavailable**. **None set** means the loader recorded no selected numeric options. A checkpoint records a function entry, so it cannot establish that a desktop appeared.

Add the following details.

* System model, firmware version, CPU, RAM, GPU, storage controller mode and USB ports used.
* Commit or image name, build path, boot arguments and last visible milestone. Include a photo for hangs.
* A reviewed [boot report](boot-report.md) if available. Enable `\anathema\xreport` before the test. After a warm reset, start the loader again to save the previous run to `\anathema\report.txt`. Keep the unfiltered `kernel-prev.log` private.

Do not attach Apple files or screenshots that show serial numbers.
