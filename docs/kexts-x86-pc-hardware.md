# x86 kexts in the macOS 27.3 kernel kit and the PC hardware they match

Source: the 27.3 (26C5056a) kernel debug kit. Every kext whose binary has an x86_64 slice is listed: 308 kexts, of which 38 are x86 only and 270 also have an arm64e slice. The other 534 kexts with code in the kit are arm only and are not listed.

How the verdicts were made: from each kext's `IOKitPersonalities` (PCI IDs and classes, USB IDs and classes, ACPI and device-tree names). A "Yes" means the kext declares a match for that hardware. It does not mean the driver was booted on it: none of these verdicts is a test result.

## Summary

| Group | Kexts | Matches PC hardware? |
|---|---|---|
| PC hardware you can buy | 30 | Yes |
| Devices you plug in | 63 | Yes, with the device |
| Virtual machine hardware | 5 | VM only |
| Apple hardware only | 85 | No |
| No hardware of its own | 125 | n/a |

What a PC gets from Apple's own x86 kexts: SATA, NVMe, USB 2 and 3, PCI, ACPI, SMBus, Intel low-power I2C/SPI/UART, PCI serial cards, a basic framebuffer, and four wired network families (Realtek 2.5 GbE, Aquantia 10 GbE, Mellanox, some Broadcom gigabit).

What is absent from the kit for x86, judged by kext names and match lists:

- Accelerated graphics: no Intel, AMD or NVIDIA GPU driver.
- Onboard audio: no HD Audio driver.
- Intel Ethernet and Realtek gigabit (RTL8111): no driver.
- Wi-Fi and Bluetooth for PC cards: the Wi-Fi drivers match only Apple's soldered chips.
- Thunderbolt controllers in PCs: the controller driver matches only Apple silicon.
- PS/2 keyboards and touchpads, and parallel ATA controllers.

## PC hardware you can buy (30)

| Kext | Slices | What it matches |
|---|---|---|
| Apple16X50Serial | x86 + arm | Any PCI/PCIe 16550 serial card, by PCI class |
| AppleAHCIPort | x86 + arm | Any AHCI SATA controller, by PCI class: the SATA ports on every PC motherboard and ASMedia/JMicron add-in cards |
| AppleBCM5701Ethernet | x86 + arm | Broadcom BCM57761/57762/57765/57766 and BCM5764M gigabit: rare on PC boards, found in a few PCIe cards and Thunderbolt adapters |
| AppleEthernetAquantiaAqtion | x86 + arm | Marvell/Aquantia AQC107 and AQC113 10 GbE: onboard on high-end motherboards, cards such as ASUS XG-C100C |
| AppleEthernetAquantiaAqtionFirmware | x86 + arm | Firmware loader for the Aquantia driver |
| AppleEthernetMLX5 | x86 + arm | Any Mellanox/NVIDIA Ethernet device (vendor 15b3): ConnectX-4 and later cards |
| AppleEthernetRL | x86 + arm | Realtek RTL8125 2.5 GbE (10ec:8125; the mask also covers 8124, 8126, 8127): onboard on many current motherboards, cheap PCIe cards |
| AppleFIVRDriver | x86 only | Matches the ACPI processor node; drives the integrated voltage regulator of Intel Haswell-era CPUs. x86 only |
| AppleIntelLpssDmac | x86 only | Intel chipset low-power DMA controller. x86 only |
| AppleIntelLpssGspi | x86 only | Intel chipset low-power SPI controllers. x86 only |
| AppleIntelLpssI2C | x86 only | Intel chipset low-power I2C controllers (laptop touchpads and sensors hang off these). x86 only |
| AppleIntelLpssI2CController | x86 only | I2C bus on top of AppleIntelLpssI2C. x86 only |
| AppleIntelLpssSpiController | x86 only | SPI bus on top of AppleIntelLpssGspi. x86 only |
| AppleIntelLpssUARTCommon | x86 only | Shared code for the Intel UART drivers. x86 only |
| AppleIntelLpssUARTv0 | x86 only | Intel Haswell/Broadwell low-power chipset UARTs (8086:9c63, 9c64, 9ce3, 9ce4). x86 only |
| AppleLSIFusionMPT | x86 + arm | Older LSI Fusion-MPT cards: SAS 1064/1068, Ultra320 SCSI 53C1030, Fibre Channel. Second-hand server cards |
| AppleSMBusPCI | x86 only | Any SMBus controller, by PCI class: part of every Intel and AMD chipset. x86 only |
| AppleUSBEHCI | x86 + arm | EHCI core, used by AppleUSBEHCIPCI |
| AppleUSBEHCIPCI | x86 + arm | Any EHCI USB 2 controller, by PCI class: older motherboards and cards |
| AppleUSBXHCI | x86 + arm | xHCI core, used by AppleUSBXHCIPCI |
| AppleUSBXHCIPCI | x86 + arm | Any xHCI USB 3 controller, by PCI class: every current motherboard and USB add-in card. Extra entries for ASMedia, Fresco FL1100, the USB-C port on Radeon RX 6000 cards and Intel Alpine/Titan Ridge Thunderbolt chips |
| IOACPIFamily | x86 only | ACPI, which every PC has. x86 only |
| IOAHCIBlockStorage | x86 + arm | SATA hard disks and SSDs |
| IOAHCIFamily | x86 + arm | SATA family, used by AppleAHCIPort |
| IOAHCISerialATAPI | x86 + arm | SATA optical drives |
| IONDRVSupport | x86 + arm | Any PCI display device, by class: an unaccelerated framebuffer on any graphics card |
| IONVMeFamily | x86 + arm | Any NVMe SSD, by PCI class (M.2 and PCIe). Also Apple's own controllers |
| IOPCIFamily | x86 + arm | PCI and PCIe: bridges and every PCI device |
| IOSMBusFamily | x86 only | SMBus family. x86 only |
| NVSMU | x86 + arm | NVIDIA nForce MCP79/MCP89 chipset management unit: only on 2008 to 2010 boards |

## Devices you plug in (63)

| Kext | Slices | What it matches |
|---|---|---|
| AppleBluetoothHIDKeyboard | x86 + arm | Apple-branded accessories; they work on a PC only if you plug that Apple product in |
| AppleBluetoothHIDMouse | x86 + arm | Apple-branded accessories; they work on a PC only if you plug that Apple product in |
| AppleBluetoothMultitouch | x86 + arm | Apple-branded accessories; they work on a PC only if you plug that Apple product in |
| AppleBluetoothRemote | x86 + arm | Apple-branded accessories; they work on a PC only if you plug that Apple product in |
| AppleGameControllerPersonality | x86 + arm | Game controllers over USB or Bluetooth (the list includes PlayStation and Xbox pads) |
| AppleHIDALSService | x86 + arm | Apple-branded accessories; they work on a PC only if you plug that Apple product in |
| AppleHIDKeyboard | x86 + arm | Any USB keyboard, mouse or other HID device, by class |
| AppleHIDMouse | x86 + arm | Any USB keyboard, mouse or other HID device, by class |
| AppleHollywood | x86 + arm | Quirk drivers for specific old drives (Memorex, Matsushita, Pioneer, Plasmon UDO and similar) |
| AppleInputDeviceSupport | x86 + arm | Apple-branded accessories; they work on a PC only if you plug that Apple product in |
| AppleIRController | x86 + arm | Apple-branded accessories; they work on a PC only if you plug that Apple product in |
| AppleMemorexCDROMDriver | x86 + arm | Quirk drivers for specific old drives (Memorex, Matsushita, Pioneer, Plasmon UDO and similar) |
| AppleMultitouchDriver | x86 + arm | Apple-branded accessories; they work on a PC only if you plug that Apple product in |
| AppleSyntheticGameController | x86 + arm | Game controllers over USB or Bluetooth (the list includes PlayStation and Xbox pads) |
| AppleUSBACM | x86 + arm | USB communications class devices (modems, serial adapters, Ethernet adapters, phones), by class |
| AppleUSBAudio | x86 + arm | Any USB audio class device (DACs, headsets, microphones); extra entries for Apple and LG displays |
| AppleUSBCDC | x86 + arm | USB communications class devices (modems, serial adapters, Ethernet adapters, phones), by class |
| AppleUSBDisplays | x86 + arm | Apple-branded accessories; they work on a PC only if you plug that Apple product in |
| AppleUSBDMM | x86 + arm | USB communications class devices (modems, serial adapters, Ethernet adapters, phones), by class |
| AppleUSBECM | x86 + arm | USB communications class devices (modems, serial adapters, Ethernet adapters, phones), by class |
| AppleUSBEEM | x86 + arm | USB communications class devices (modems, serial adapters, Ethernet adapters, phones), by class |
| AppleUSBEthernet | x86 + arm | ASIX AX88772/AX88178 USB Ethernet adapters and rebrands (Belkin, Buffalo, I-O DATA and others), by ID |
| AppleUSBEthernetHost | x86 + arm | Apple-branded accessories; they work on a PC only if you plug that Apple product in |
| AppleUSBHIDMouse | x86 + arm | Apple-branded accessories; they work on a PC only if you plug that Apple product in |
| AppleUSBHostBillboardDevice | x86 + arm | USB-C billboard devices (alternate-mode adapters), by class |
| AppleUSBHostCompositeDevice | x86 + arm | Any USB composite device, by class |
| AppleUSBHostDeviceSupport | x86 + arm | Apple-branded accessories; they work on a PC only if you plug that Apple product in |
| AppleUSBHostiOSDevice | x86 + arm | Apple-branded accessories; they work on a PC only if you plug that Apple product in |
| AppleUSBHostMergeProperties | x86 + arm | Apple-branded accessories; they work on a PC only if you plug that Apple product in |
| AppleUSBHub | x86 + arm | USB hubs; the listed IDs are Apple's own hubs |
| AppleUSBMassStorageInterfaceNub | x86 + arm | Any USB mass-storage device (flash drives, external disks, card readers), by class |
| AppleUSBMergeNub | x86 + arm | Apple-branded accessories; they work on a PC only if you plug that Apple product in |
| AppleUSBNCM | x86 + arm | USB communications class devices (modems, serial adapters, Ethernet adapters, phones), by class |
| AppleUSBNetworking | x86 + arm | USB communications class devices (modems, serial adapters, Ethernet adapters, phones), by class |
| AppleUSBODD | x86 + arm | Apple-branded accessories; they work on a PC only if you plug that Apple product in |
| AppleUSBOpticalMouse | x86 + arm | Apple-branded accessories; they work on a PC only if you plug that Apple product in |
| AppleUSBRealtek8153Patcher | x86 + arm | Realtek RTL8153 USB gigabit adapters from many brands (ASUS, Belkin, D-Link, Dell, Lenovo, LG and others), by ID |
| AppleUSBRecoveryHost | x86 + arm | Apple-branded accessories; they work on a PC only if you plug that Apple product in |
| AppleUSBSerial | x86 + arm | USB communications class devices (modems, serial adapters, Ethernet adapters, phones), by class |
| AppleUSBTDM | x86 + arm | Apple-branded accessories; they work on a PC only if you plug that Apple product in |
| AppleUSBWCM | x86 + arm | USB communications class devices (modems, serial adapters, Ethernet adapters, phones), by class |
| IOBDStorageFamily | x86 + arm | Optical drives and discs (SATA or USB CD, DVD, Blu-ray) |
| IOBluetoothHIDDriver | x86 + arm | Any Bluetooth keyboard or mouse, once a Bluetooth controller works |
| IOCDStorageFamily | x86 + arm | Optical drives and discs (SATA or USB CD, DVD, Blu-ray) |
| IODVDStorageFamily | x86 + arm | Optical drives and discs (SATA or USB CD, DVD, Blu-ray) |
| IOGameControllerFamily | x86 + arm | Game controllers over USB or Bluetooth (the list includes PlayStation and Xbox pads) |
| IOHIDFamily | x86 + arm | Any USB keyboard, mouse or other HID device, by class |
| IOHIDPowerSource | x86 + arm | Apple-branded accessories; they work on a PC only if you plug that Apple product in |
| IOSCSIArchitectureModelFamily | x86 + arm | SCSI command layers used by USB, SAS and optical storage |
| IOSCSIBlockCommandsDevice | x86 + arm | SCSI command layers used by USB, SAS and optical storage |
| IOSCSIMultimediaCommandsDevice | x86 + arm | Optical drives and discs (SATA or USB CD, DVD, Blu-ray) |
| IOSCSIParallelFamily | x86 + arm | SCSI command layers used by USB, SAS and optical storage |
| IOSCSIReducedBlockCommandsDevice | x86 + arm | SCSI command layers used by USB, SAS and optical storage |
| IOUSBHostHIDDevice | x86 + arm | Any USB keyboard, mouse or other HID device, by class |
| IOUSBMassStorageDriver | x86 + arm | Any USB mass-storage device (flash drives, external disks, card readers), by class |
| iPodSBCDriver | x86 + arm | Apple-branded accessories; they work on a PC only if you plug that Apple product in |
| MKE-LF-D211A | x86 + arm | Quirk drivers for specific old drives (Memorex, Matsushita, Pioneer, Plasmon UDO and similar) |
| MKE-SR-8171 | x86 + arm | Quirk drivers for specific old drives (Memorex, Matsushita, Pioneer, Plasmon UDO and similar) |
| PioneerSuperDrive | x86 + arm | Quirk drivers for specific old drives (Memorex, Matsushita, Pioneer, Plasmon UDO and similar) |
| PlasmonUDO | x86 + arm | Quirk drivers for specific old drives (Memorex, Matsushita, Pioneer, Plasmon UDO and similar) |
| SCSITaskUserClient | x86 + arm | Optical drives and discs (SATA or USB CD, DVD, Blu-ray) |
| UVCService | x86 + arm | USB video class support (webcams) |
| WriteProtectedMediaDriver | x86 + arm | Quirk drivers for specific old drives (Memorex, Matsushita, Pioneer, Plasmon UDO and similar) |

## Virtual machine hardware (5)

| Kext | Slices | What it matches |
|---|---|---|
| ApplePVPanic | x86 + arm | QEMU pvpanic device |
| AppleVirtIO | x86 + arm | virtio devices (vendor 1af4): QEMU/KVM disks, network, input, 9p |
| AppleVirtualGraphics | x86 + arm | QEMU Bochs VGA (1234:1111) and Cirrus (vendor 1013) display adapters |
| AvpFairPlayDriver | x86 + arm | Apple virtualization FairPlay device (106b:1a08) |
| VMPlatformPlugin | x86 only | CPU power plugin for virtual machines; attaches to the ACPI CPU. x86 only |

## Apple hardware only (85)

| Kext | Slices | What it matches |
|---|---|---|
| ACPI_SMC_PlatformPlugin | x86 only | Intel-Mac power and thermal management tied to the Apple SMC and per-model data |
| AFKHIDTBDevice | x86 + arm | Apple silicon devices only (every match is an Apple device-tree node) |
| AGDCBacklightControl | x86 only | Intel-Mac graphics switching and GPU policy; needs Apple ACPI devices (GMUX, GPUC, GCON) or Apple board IDs. x86 only |
| AGDCPluginDisplayMetrics | x86 only | Intel-Mac graphics switching and GPU policy; needs Apple ACPI devices (GMUX, GPUC, GCON) or Apple board IDs. x86 only |
| AppleActuatorDriver | x86 + arm | Apple silicon devices only (every match is an Apple device-tree node) |
| AppleAESAccelerator | x86 + arm | Apple silicon devices only (every match is an Apple device-tree node) |
| AppleAfterburner | x86 + arm | Apple Afterburner card (106b:0205), sold only for the 2019 Mac Pro |
| AppleAVEBridge | x86 + arm | Apple T2 or Secure Enclave hardware |
| AppleBacklight | x86 + arm | Apple backlight ACPI device on Mac laptops and displays |
| AppleBacklightExpert | x86 + arm | Apple backlight ACPI device on Mac laptops and displays |
| AppleBCMWLANBusInterfacePCIeMac | x86 only | Apple's soldered Broadcom Wi-Fi and Bluetooth chips and their firmware; not sold as cards |
| AppleBCMWLANCoreMac | x86 only | Apple's soldered Broadcom Wi-Fi and Bluetooth chips and their firmware; not sold as cards |
| AppleBluetoothDebug | x86 + arm | Apple's soldered Broadcom Wi-Fi and Bluetooth chips and their firmware; not sold as cards |
| AppleBluetoothDebugService | x86 + arm | Apple's soldered Broadcom Wi-Fi and Bluetooth chips and their firmware; not sold as cards |
| AppleBluetoothModule | x86 + arm | Apple's soldered Broadcom Wi-Fi and Bluetooth chips and their firmware; not sold as cards |
| AppleCallbackPowerSource | x86 + arm | Apple silicon devices only (every match is an Apple device-tree node) |
| AppleCentauriManager | x86 + arm | Apple wireless chip (106b:1900) |
| AppleConvergedIPCOLYBTControl | x86 + arm | Apple's soldered Broadcom Wi-Fi and Bluetooth chips and their firmware; not sold as cards |
| AppleConvergedPCI | x86 + arm | Apple's soldered Broadcom Wi-Fi and Bluetooth chips and their firmware; not sold as cards |
| AppleEffaceableBlockDevice | x86 + arm | Apple T2 or Secure Enclave hardware |
| AppleEffaceableNOR | x86 + arm | Apple T2 or Secure Enclave hardware |
| AppleEffaceableStorage | x86 + arm | Apple T2 or Secure Enclave hardware |
| AppleEffaceableTDM | x86 + arm | Apple T2 or Secure Enclave hardware |
| AppleEmbeddedOSSupportHost | x86 + arm | Apple T2 or Secure Enclave hardware |
| AppleEpochManager | x86 + arm | Apple T2 or Secure Enclave hardware |
| AppleGPUWrangler | x86 only | Intel-Mac graphics switching and GPU policy; needs Apple ACPI devices (GMUX, GPUC, GCON) or Apple board IDs. x86 only |
| AppleGraphicsControl | x86 only | Intel-Mac graphics switching and GPU policy; needs Apple ACPI devices (GMUX, GPUC, GCON) or Apple board IDs. x86 only |
| AppleGraphicsDeviceControl | x86 only | Intel-Mac graphics switching and GPU policy; needs Apple ACPI devices (GMUX, GPUC, GCON) or Apple board IDs. x86 only |
| AppleGraphicsDevicePolicy | x86 only | Intel-Mac graphics switching and GPU policy; needs Apple ACPI devices (GMUX, GPUC, GCON) or Apple board IDs. x86 only |
| AppleGraphicsPowerManagement | x86 + arm | Intel-Mac power and thermal management tied to the Apple SMC and per-model data |
| AppleHPM | x86 + arm | Apple silicon devices only (every match is an Apple device-tree node) |
| AppleIntelLpssUARTv1 | x86 only | Intel UARTs matched by Apple ACPI names (URT0 to URT2). x86 only |
| AppleIntelSlowAdaptiveClocking | x86 only | Intel-Mac power and thermal management tied to the Apple SMC and per-model data |
| AppleMGPUPowerControl | x86 only | Intel-Mac graphics switching and GPU policy; needs Apple ACPI devices (GMUX, GPUC, GCON) or Apple board IDs. x86 only |
| AppleMultiFunctionManagerMac | x86 only | Apple T2 or Secure Enclave hardware |
| AppleMuxControl | x86 only | Intel-Mac graphics switching and GPU policy; needs Apple ACPI devices (GMUX, GPUC, GCON) or Apple board IDs. x86 only |
| AppleMuxControl2 | x86 only | Intel-Mac graphics switching and GPU policy; needs Apple ACPI devices (GMUX, GPUC, GCON) or Apple board IDs. x86 only |
| AppleOLYHALMac | x86 + arm | Apple's soldered Broadcom Wi-Fi and Bluetooth chips and their firmware; not sold as cards |
| AppleOnboardSerial | x86 + arm | Apple's soldered Broadcom Wi-Fi and Bluetooth chips and their firmware; not sold as cards |
| ApplePolicyControl | x86 only | Intel-Mac graphics switching and GPU policy; needs Apple ACPI devices (GMUX, GPUC, GCON) or Apple board IDs. x86 only |
| AppleSEPManager | x86 + arm | Apple T2 or Secure Enclave hardware |
| AppleSIODMAGen1 | x86 + arm | Apple silicon devices only (every match is an Apple device-tree node) |
| AppleSmartBatteryManager | x86 + arm | Needs the Apple SMC |
| AppleSMBusController | x86 only | SMBus by Apple's ACPI naming and properties (ICH, MCP79). x86 only |
| AppleSMC | x86 + arm | Apple System Management Controller (ACPI APP0001); no PC has one |
| AppleSMCPDRC | x86 only | Intel-Mac power and thermal management tied to the Apple SMC and per-model data |
| AppleSSE | x86 + arm | Apple T2 or Secure Enclave hardware |
| AppleSunrise | x86 + arm | Apple's soldered Broadcom Wi-Fi and Bluetooth chips and their firmware; not sold as cards |
| AppleThunderboltDPAdapterFamily | x86 + arm | Thunderbolt stack above the controller; has nothing to attach to without AppleThunderboltNHI |
| AppleThunderboltDPInAdapter | x86 + arm | Thunderbolt stack above the controller; has nothing to attach to without AppleThunderboltNHI |
| AppleThunderboltDPOutAdapter | x86 + arm | Thunderbolt stack above the controller; has nothing to attach to without AppleThunderboltNHI |
| AppleThunderboltEDMSink | x86 + arm | Thunderbolt stack above the controller; has nothing to attach to without AppleThunderboltNHI |
| AppleThunderboltEDMSource | x86 + arm | Thunderbolt stack above the controller; has nothing to attach to without AppleThunderboltNHI |
| AppleThunderboltIP | x86 + arm | Thunderbolt stack above the controller; has nothing to attach to without AppleThunderboltNHI |
| AppleThunderboltNHI | x86 + arm | Thunderbolt controller driver; the only matches are Apple silicon nodes, so no PC Thunderbolt chip is claimed |
| AppleThunderboltNHISpeedTest | x86 + arm | Thunderbolt stack above the controller; has nothing to attach to without AppleThunderboltNHI |
| AppleThunderboltPCIDownAdapter | x86 + arm | Thunderbolt stack above the controller; has nothing to attach to without AppleThunderboltNHI |
| AppleThunderboltPCIUpAdapter | x86 + arm | Thunderbolt stack above the controller; has nothing to attach to without AppleThunderboltNHI |
| AppleThunderboltUTDM | x86 + arm | Thunderbolt stack above the controller; has nothing to attach to without AppleThunderboltNHI |
| AppleTopCaseHIDEventDriver | x86 + arm | Built-in Mac hardware (keyboard and trackpad top case, internal card reader) |
| AppleUSBCardReader | x86 + arm | Built-in Mac hardware (keyboard and trackpad top case, internal card reader) |
| AppleUSBTopCaseDriver | x86 + arm | Built-in Mac hardware (keyboard and trackpad top case, internal card reader) |
| ATCRTManager | x86 + arm | Apple silicon devices only (every match is an Apple device-tree node) |
| BCMWLANFirmware4364_Hashstore | x86 + arm | Apple's soldered Broadcom Wi-Fi and Bluetooth chips and their firmware; not sold as cards |
| BCMWLANFirmware4378_Hashstore | x86 + arm | Apple's soldered Broadcom Wi-Fi and Bluetooth chips and their firmware; not sold as cards |
| BCMWLANFirmware4387_Hashstore | x86 + arm | Apple's soldered Broadcom Wi-Fi and Bluetooth chips and their firmware; not sold as cards |
| BCMWLANFirmware4388_Hashstore | x86 + arm | Apple's soldered Broadcom Wi-Fi and Bluetooth chips and their firmware; not sold as cards |
| DisplayHealthMonitorCompanion | x86 + arm | Apple silicon devices only (every match is an Apple device-tree node) |
| ExclaveKextClient | x86 + arm | Apple silicon devices only (every match is an Apple device-tree node) |
| ExclaveSEPManagerProxy | x86 + arm | Apple silicon devices only (every match is an Apple device-tree node) |
| EXDisplayPipeH17P | x86 + arm | Apple silicon devices only (every match is an Apple device-tree node) |
| EXDisplayPipeH18G | x86 + arm | Apple silicon devices only (every match is an Apple device-tree node) |
| EXDisplayPipeT605X | x86 + arm | Apple silicon devices only (every match is an Apple device-tree node) |
| IOBufferCopyController | x86 + arm | Apple T2 or Secure Enclave hardware |
| IOBufferCopyEngineFamily | x86 + arm | Apple T2 or Secure Enclave hardware |
| IOPlatformPluginFamily | x86 only | Intel-Mac power and thermal management tied to the Apple SMC and per-model data |
| IOPlatformPluginLegacy | x86 only | Intel-Mac power and thermal management tied to the Apple SMC and per-model data |
| IOSlaveProcessor | x86 + arm | Apple T2 or Secure Enclave hardware |
| IOSlowAdaptiveClockingFamily | x86 + arm | Intel-Mac power and thermal management tied to the Apple SMC and per-model data |
| IOThunderboltFamily | x86 + arm | Thunderbolt stack above the controller; has nothing to attach to without AppleThunderboltNHI |
| IOVersatile | x86 + arm | Apple silicon devices only (every match is an Apple device-tree node) |
| KextAudit | x86 + arm | Needs the Apple SMC |
| X86PlatformPlugin | x86 only | Intel-Mac power and thermal management tied to the Apple SMC and per-model data |
| X86PlatformShim | x86 only | Intel-Mac power and thermal management tied to the Apple SMC and per-model data |
| XrtHostedXnu | x86 + arm | Apple silicon devices only (every match is an Apple device-tree node) |

## No hardware of its own (125)

| Kext | Slices | What it matches |
|---|---|---|
| acfs | x86 + arm | Filesystem |
| acfsctl | x86 + arm | Filesystem |
| ALF | x86 + arm | Security and policy |
| apfs | x86 + arm | Filesystem |
| AppleAudioClockLibs | x86 + arm | Device-class family; hardware comes from a separate driver |
| AppleBSDKextStarter | x86 + arm | Kernel library |
| AppleCredentialManager | x86 + arm | Security and policy |
| AppleDiskImages2 | x86 + arm | Disk images and software volumes; work on any disk |
| AppleDiskImagesCryptoEncoding | x86 + arm | Disk images and software volumes; work on any disk |
| AppleDiskImagesFileBackingStore | x86 + arm | Disk images and software volumes; work on any disk |
| AppleDiskImagesHTTPBackingStore | x86 + arm | Disk images and software volumes; work on any disk |
| AppleDiskImagesKernelBacked | x86 + arm | Disk images and software volumes; work on any disk |
| AppleDiskImagesRAMBackingStore | x86 + arm | Disk images and software volumes; work on any disk |
| AppleDiskImagesReadWriteDiskImage | x86 + arm | Disk images and software volumes; work on any disk |
| AppleDiskImagesSparseDiskImage | x86 + arm | Disk images and software volumes; work on any disk |
| AppleDiskImagesUDIFDiskImage | x86 + arm | Disk images and software volumes; work on any disk |
| AppleEncryptedArchive | x86 + arm | Kernel library |
| AppleFDEKeyStore | x86 + arm | Security and policy |
| AppleFileSystemDriver | x86 + arm | Filesystem |
| AppleFirmwareUpdateKext | x86 + arm | Kernel library |
| AppleFSCompressionTypeDataless | x86 + arm | Filesystem |
| AppleFSCompressionTypeZlib | x86 + arm | Filesystem |
| AppleHWAccess | x86 + arm | Kernel library |
| AppleImage4 | x86 + arm | Security and policy |
| AppleIPAppender | x86 + arm | Kernel library |
| AppleKeyStore | x86 + arm | Security and policy |
| AppleLockdownMode | x86 + arm | Security and policy |
| AppleMatch | x86 + arm | Kernel library |
| AppleMobileFileIntegrity | x86 + arm | Security and policy |
| ApplePIODMA | x86 + arm | Device-class family; hardware comes from a separate driver |
| AppleRAID | x86 + arm | Disk images and software volumes; work on any disk |
| AppleRSMChannel | x86 + arm | USB stack and virtual USB controllers |
| AppleSkywalkAVB | x86 + arm | Networking stack and protocols; hardware comes from a separate driver |
| AppleSystemPolicy | x86 + arm | Security and policy |
| AppleUpstreamUserClient | x86 + arm | Device-class family; hardware comes from a separate driver |
| AppleUSBCommon | x86 + arm | USB stack and virtual USB controllers |
| AppleUSBHostPacketFilter | x86 + arm | USB stack and virtual USB controllers |
| AppleUSBUserHCI | x86 + arm | USB stack and virtual USB controllers |
| AppleUSBVHCI | x86 + arm | USB stack and virtual USB controllers |
| AppleUSBVHCICommon | x86 + arm | USB stack and virtual USB controllers |
| AppleUSBVHCICommonRSM | x86 + arm | USB stack and virtual USB controllers |
| AppleUSBVHCIRSM | x86 + arm | USB stack and virtual USB controllers |
| AppleXsanScheme | x86 + arm | Filesystem |
| AudioAUUC | x86 + arm | Device-class family; hardware comes from a separate driver |
| autofs | x86 + arm | Filesystem |
| BootCache | x86 + arm | Filesystem |
| BSDKernel | x86 + arm | Kernel symbol set (no code of its own to match hardware) |
| cd9660 | x86 + arm | Filesystem |
| cddafs | x86 + arm | Filesystem |
| Compression | x86 + arm | Kernel library |
| CoreAnalyticsFamily | x86 + arm | Device-class family; hardware comes from a separate driver |
| corecapture | x86 + arm | Wi-Fi family and logging; no driver for a PC Wi-Fi card ships with it |
| corecrypto | x86 + arm | Kernel library |
| CoreStorage | x86 + arm | Disk images and software volumes; work on any disk |
| CoreStorageFsck | x86 + arm | Disk images and software volumes; work on any disk |
| CoreTrust | x86 + arm | Security and policy |
| EndpointSecurity | x86 + arm | Security and policy |
| exfat | x86 + arm | Filesystem |
| HFS | x86 + arm | Filesystem |
| Image4 | x86 + arm | Security and policy |
| IO80211Family | x86 + arm | Wi-Fi family and logging; no driver for a PC Wi-Fi card ships with it |
| IOAcceleratorFamily2 | x86 only | GPU acceleration family for Intel Macs. No x86 GPU driver ships in this kit to use it. x86 only |
| IOARCFamily | x86 + arm | Device-class family; hardware comes from a separate driver |
| IOATABlockStorage | x86 only | Parallel ATA family and disk drivers; no ATA controller driver ships in this kit. x86 only |
| IOATAFamily | x86 only | Parallel ATA family and disk drivers; no ATA controller driver ships in this kit. x86 only |
| IOATAPIProtocolTransport | x86 only | Parallel ATA family and disk drivers; no ATA controller driver ships in this kit. x86 only |
| IOAudioFamily | x86 + arm | Device-class family; hardware comes from a separate driver |
| IOAVBControlPlugin | x86 + arm | Networking stack and protocols; hardware comes from a separate driver |
| IOAVBDiscoveryPlugin | x86 + arm | Networking stack and protocols; hardware comes from a separate driver |
| IOAVBFamily | x86 + arm | Networking stack and protocols; hardware comes from a separate driver |
| IOAVBStreamingPlugin | x86 + arm | Networking stack and protocols; hardware comes from a separate driver |
| IOBluetoothFamily | x86 + arm | Bluetooth family; its USB match list has only Apple IDs and one Broadcom hub from the 2013 Mac Pro |
| IOgPTPPlugin | x86 + arm | Networking stack and protocols; hardware comes from a separate driver |
| IOGPUFamily | x86 + arm | Device-class family; hardware comes from a separate driver |
| IOGraphicsFamily | x86 + arm | Device-class family; hardware comes from a separate driver |
| IOHDIXController | x86 + arm | Disk images and software volumes; work on any disk |
| IOImageLoader | x86 + arm | Device-class family; hardware comes from a separate driver |
| IOKit | x86 + arm | Kernel symbol set (no code of its own to match hardware) |
| IOKitCrashQuiz1 | x86 + arm | Kernel library |
| IOKitRegistryCompatibility | x86 + arm | Kernel library |
| IOMRPPlugin | x86 + arm | Networking stack and protocols; hardware comes from a separate driver |
| IONetworkFamily | x86 + arm | Networking stack and protocols; hardware comes from a separate driver |
| IONetworkingFamily | x86 + arm | Networking stack and protocols; hardware comes from a separate driver |
| IOPortFamily | x86 + arm | Device-class family; hardware comes from a separate driver |
| IORDMAFamily | x86 + arm | Networking stack and protocols; hardware comes from a separate driver |
| IOReportFamily | x86 + arm | Device-class family; hardware comes from a separate driver |
| IORSMFamily | x86 + arm | USB stack and virtual USB controllers |
| IOSerialFamily | x86 + arm | Device-class family; hardware comes from a separate driver |
| IOSkywalkFamily | x86 + arm | Networking stack and protocols; hardware comes from a separate driver |
| IOStorageFamily | x86 + arm | Disk images and software volumes; work on any disk |
| IOStreamFamily | x86 + arm | Device-class family; hardware comes from a separate driver |
| IOSurface | x86 + arm | Device-class family; hardware comes from a separate driver |
| IOTimeSyncFamily | x86 + arm | Networking stack and protocols; hardware comes from a separate driver |
| IOUSBHostFamily | x86 + arm | USB stack and virtual USB controllers |
| IOUserEthernet | x86 + arm | Networking stack and protocols; hardware comes from a separate driver |
| IOUserSerial | x86 + arm | Device-class family; hardware comes from a separate driver |
| IOVideoFamily | x86 + arm | Device-class family; hardware comes from a separate driver |
| Kasan | x86 + arm | Kernel symbol set (no code of its own to match hardware) |
| Kcov | x86 + arm | Kernel symbol set (no code of its own to match hardware) |
| L2TP | x86 + arm | Networking stack and protocols; hardware comes from a separate driver |
| Libkern | x86 + arm | Kernel symbol set (no code of its own to match hardware) |
| Libm | x86 + arm | Kernel library |
| lifs | x86 + arm | Filesystem |
| MACFramework | x86 + arm | Kernel symbol set (no code of its own to match hardware) |
| Mach | x86 + arm | Kernel symbol set (no code of its own to match hardware) |
| mcxalr | x86 + arm | Security and policy |
| mDNSOffloadUserClient | x86 + arm | Networking stack and protocols; hardware comes from a separate driver |
| msdosfs | x86 + arm | Filesystem |
| nfs | x86 + arm | Filesystem |
| PPP | x86 + arm | Networking stack and protocols; hardware comes from a separate driver |
| PPPoE | x86 + arm | Networking stack and protocols; hardware comes from a separate driver |
| Private | x86 + arm | Kernel symbol set (no code of its own to match hardware) |
| pthread | x86 + arm | Kernel library |
| Quarantine | x86 + arm | Security and policy |
| smbfs | x86 + arm | Filesystem |
| SoftRAID | x86 + arm | Disk images and software volumes; work on any disk |
| tmpfs | x86 + arm | Filesystem |
| triggers | x86 + arm | Filesystem |
| TrustedClockingKEXT | x86 + arm | Kernel library |
| TSNCaptureInterface | x86 + arm | Networking stack and protocols; hardware comes from a separate driver |
| udf | x86 + arm | Filesystem |
| Unsupported | x86 + arm | Kernel symbol set (no code of its own to match hardware) |
| watchdog | x86 + arm | Kernel library |
| webdav_fs | x86 + arm | Filesystem |
| WLANDriver | x86 + arm | Wi-Fi family and logging; no driver for a PC Wi-Fi card ships with it |
