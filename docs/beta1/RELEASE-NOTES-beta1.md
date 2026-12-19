# Anathema beta 1: release notes (DRAFT)

> Draft for aiyan's review, 2026-12-19. Places marked **[TO FILL]** wait for a result or a decision.
> The step-by-step guide is the [beta1 install guide](https://github.com/summythq/anathema/pull/330); these notes do not repeat it.

> [!WARNING]
> **This is a beta for testers.** It may not start on your PC, and macOS will be slow and incomplete if it does.
>
> **The drive you choose is erased completely.** Everything on it is gone: Windows, Linux, photos, documents.
>
> **Before you begin:**
> - Copy everything you want to keep from that drive to somewhere else.
> - If the PC has other drives with things you care about, unplug them first if you can. The installers only write to the drive you confirm, but this is the first public test.
> - Use a password you don't use anywhere else. This beta switches off several of macOS's security protections.
> - Best of all, use a spare PC or a spare drive.

## What beta 1 is

Anathema installs macOS 27.3 on an ordinary PC. You start the PC from a small USB stick, answer a few questions, and the installer downloads macOS from Apple and puts it on a drive in that PC. No second computer is needed during the installation, and no Apple files are in what we publish.

There are two installers. They put the same macOS on the drive.

| | Graphical installer | Text installer |
|---|---|---|
| For whom | Most people. Mouse and keyboard, a few screens. | The fallback when the graphical one doesn't start, and for installing beside another system. |
| File | **[TO FILL: file name]** (about 140 MB) | **[TO FILL: file name]** (1.5 GB; about 0.5 GB to download) |
| USB stick | Any size | 2 GB or more |
| Drive for macOS | An internal drive sold as **120 GB** or larger. It is erased. | An **empty** internal drive of **103 GiB** or more (a drive sold as 120 GB is enough). It is erased. |
| Keeping Windows or Linux on the same drive | No | Yes, with menu item 8: at least 102 GiB of free, unused space on the drive |
| Internet during the install | Ethernet cable, Wi-Fi, or a phone on a USB cable | Ethernet cable, or Wi-Fi through menu item 2 |
| Your account | You choose the name and the password | The account is called `anathema`; you choose the password |

For both, the PC needs:

- **Secure Boot switched off** in the PC's setup screen (BIOS), and the PC set to start in UEFI mode. Old "Legacy" or "CSM" mode does not start the stick.
- **If the PC has Windows on it: have your BitLocker recovery key at hand before you switch Secure Boot off.** Windows may ask for it the next time it starts. This is how Windows behaves in general; we have not tested it ourselves. Microsoft shows your key at [account.microsoft.com/devices/recoverykey](https://account.microsoft.com/devices/recoverykey).
- **A 64-bit Intel or AMD processor.** The installer's "Check this PC" step tells you what it found before anything is changed.
- **8 GB of memory or more.** With less, installing takes longer and macOS will feel slow.
- **An internet connection** for about 10 GB of download from Apple.
- **Time and power.** Keep the PC plugged in. The graphical installer says "about 1 hour" on its first screen.

## What has really been tested

So far, **only virtual machines**. No real PC has finished an installation with these two images yet.

| Test | Graphical installer | Text installer |
|---|---|---|
| Complete installation in a virtual machine | Yes. 15 minutes on 8 processor cores and a virtual 200 GB drive. | Yes. 68 minutes on a virtual 119 GiB drive (menu item 4). |
| The installed drive starts macOS without the stick | Yes, twice in a row: login window, password, desktop with Finder and Dock. | Yes, to the login window. |
| A second drive in the PC is left alone | Yes: compared byte for byte before and after. | **[TO FILL: aiyan]** |
| "Stop installing" in the middle | Yes: it asks first, stops, and leaves the other drive alone. | Does not apply |
| Power cut in the middle | **[TO FILL: test is being run]** | See Known limitations |
| A real PC | **[TO FILL: Dell XPS 8700 result]** | **[TO FILL: aiyan's PC, menu item 8]** |
| A real USB stick, real Wi-Fi | **[TO FILL]** Not tried yet | **[TO FILL]** |

An earlier build of the graphical installer was started over the network on a 2014 Dell desktop. Download, unpacking and translation ran, then the PC switched itself off at 84 %, probably from heat. Since then the installer watches the temperature and slows down before the PC gets too hot. That has not been tried again on a real PC yet.

Older Anathema builds have started macOS on a few real PCs. The list is in [PROGRESS.md](https://github.com/summythq/anathema/blob/main/PROGRESS.md) and [docs/hardware.md](https://github.com/summythq/anathema/blob/main/docs/hardware.md). Those were made a different way and say little about this beta.

**This is why your report matters,** including "it stopped at the first screen".

## What to expect in macOS

Short version: the desktop comes up, the wired network may work, and a lot is missing. The full list is in [Known limitations](KNOWN-LIMITATIONS-beta1.md).

- Slow. No graphics acceleration, and macOS uses one processor core.
- No Wi-Fi and no Bluetooth in macOS. Plan on an Ethernet cable.
- Expect no sound.
- Desktop widgets stay blank.
- Starting takes a few minutes, with white text on a black screen first. That is normal for this beta.

## Download and check the files

**[TO FILL: release page link]**

| File | SHA-256 |
|---|---|
| Graphical installer, USB image (`.img`) | `fda9f357f4211827c6638d5435199edab7945b0cbdb1acdd4a17ec857f4cf51a` |
| Graphical installer, USB image, compressed (`.img.zst`) | `248d0e98a96ff7830bd0f1e842fdbafdb5da340ed571445e004952b26a1a9fab` |
| Graphical installer, licences and sources (`.tar`) | `c6a9356f895853cd75a5cb30d32aaff90ff37f25e1e92e442ebaf2a8133c95d9` |
| Text installer, USB image (`.img`) | `71d3bd435e16b9585771f70d86ccb66708b59568032337fd05c8b3b49d729b84` |
| Text installer, USB image, compressed (`.img.zst`) | `9f6bf96b3ed9aee10a58c129df5a31cdda1ebafb223eb29253ee33d69fdf39df` |
| Text installer, licences and sources (`anathema-online-legal.tar.gz`) | `227087bf052c003a47fa23435141a1f712f54cb5fa894c2532b616d578081410` |

**[TO FILL: which form is published, compressed or not. A compressed file has to be unpacked before it is written to the stick, and its checksum is the `.img.zst` one.]**

Check a file before you use it:

- Windows (PowerShell): `Get-FileHash .\FILE`
- Linux: `sha256sum FILE`
- macOS: `shasum -a 256 FILE`

The long number must match the one above exactly. If it doesn't, download again and don't use the file.

## Write the USB stick

> [!WARNING]
> Writing the image erases the whole stick. Check twice that you picked the stick and not another drive.

The image is written to the stick as a whole ("disk image" or "DD" mode). Copying the file onto the stick does not work.

- **Linux:** `sudo dd if=FILE of=/dev/sdX bs=4M conv=fsync status=progress`, with `sdX` being the stick (`lsblk` lists the drives).
- **macOS:** `sudo dd if=FILE of=/dev/rdiskN bs=4m`, with `diskN` being the stick (`diskutil list` lists the drives; unmount it first with `diskutil unmountDisk /dev/diskN`).
- **Windows:** **[TO FILL: a tool we have tried ourselves.]**

Then plug the stick into the PC, switch it on, press the boot-menu key (F12 on most PCs; F8, F9, F11 or Esc on others) and choose the stick's UEFI entry.

## If the installer doesn't start

1. **Check Secure Boot is off** and the PC is in UEFI mode.
2. **Graphical installer: try safe mode.** Right after you choose the stick, this line shows for a second and a half: "Starting the Anathema installer... (press S now for safe mode, if it did not start last time)". Press **S**. Use it when the screen stays black, the installer freezes while starting, the keyboard or touchpad doesn't react, or a drive is missing from the list. It changes how the installer talks to the keyboard and the drives. It does not change what is installed. The "About this installer" window says "Safe mode: On" when it worked.
3. **Still nothing: use the text installer.** It is a different system underneath and may start where the graphical one doesn't.
4. **Tell us either way.** See "Report a problem" below.

## Licences

Both installers contain free software from other people (Linux and many others). Their licence texts, and the source code where a licence asks for it, are in the "licences and sources" file next to each image. Please keep it next to the image if you pass the image on.

The graphical installer's stick also has a `LICENSES` folder you can open on any computer. The text installer's stick has a `legal` folder.

macOS itself is downloaded from Apple during the installation. The installer shows you Apple's licence and asks whether you accept it. Nobody can accept it for you.

## Report a problem

A report is useful even when it's short. Please send:

1. **What PC it is**: maker and model, or the motherboard, processor and graphics card.
2. **Which installer** you used, and how far it got.
3. **A photo of the screen** where it stopped. In the graphical installer, open **Details** first if there is such a link, so the photo shows it.
4. **In the graphical installer:** click **Anathema** in the top bar. A window called "About this installer" opens. Include its lines, or a photo of them. They say exactly which build you have.
5. **If macOS doesn't start:** a photo of the last text on the screen.

Where:

- A problem: [github.com/summythq/anathema/issues](https://github.com/summythq/anathema/issues)
- Questions and help: [Discord](https://discord.gg/ZSQxYC8RT7)

**The installation log.** The graphical installer keeps a log on the drive it installs to, in a folder called `anathema-install-log` on the drive's first, small partition (`installer.log` and `kernel.log`). It stays there if the installation fails or the PC switches off. If you know how to read a drive from another system, attach both files. They do not contain your password or your Wi-Fi password. Starting a new installation on that drive erases them, so copy them first.

**[TO FILL: how to get the log out of the text installer.]**

Before you post, look over photos and files for anything private.

## Remote help (the debug port)

The graphical installer can let a developer on **your own network** watch the installer's screen and click in it, to find out why something fails. It is **off** unless you switch it on yourself by adding a line to a file on the stick, with a secret word you choose. Nothing in the installer can switch it on.

Only do this when a developer asks you to, and only at home:

- The connection is not encrypted. Someone else on the same network could learn the secret word.
- Whoever has the word can click anything, including the button that erases a drive.
- While it is on, the top bar says "Remote help is on".
- It never shows your password.

The file is `anathema/cmdline.txt` on the stick, and it explains itself.
