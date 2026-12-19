# Anathema beta 1: release notes (DRAFT)

> Draft for aiyan's review, 2026-12-19. Places marked **[TO FILL]** wait for a result or a decision.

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

> [!CAUTION]
> **Newer Intel processors don't work yet.** On an Intel Core of the **12th generation or later** (Core i3/i5/i7/i9-12xxx, 13xxx, 14xxx, "Core 3/5/7", Core Ultra), the installation finishes and erases the drive, but **macOS does not start**. The same is **probably** true for the 11th generation, some 10th-generation laptops (Core i7-10710U, i7-10810U), and Intel Atom, Celeron N and Pentium N processors. Don't install on these yet. AMD processors and older Intel ones are not affected by this.

## What beta 1 is

Anathema installs macOS 27.3 on an ordinary PC. You start the PC from a small USB stick, answer a few questions, and the installer downloads macOS from Apple and puts it on a drive in that PC. No second computer is needed during the installation, and no Apple files are in what we publish.

There are two installers. They put the same macOS on the drive.

| | Graphical installer | Text installer |
|---|---|---|
| For whom | Most people. Mouse and keyboard, a few screens. | The fallback when the graphical one doesn't start, and for installing beside another system. |
| File | `anathema-online-installer-VERSION-x86_64` (about 140 MB) | `anathema-beta1-text` (1.5 GB; about 0.5 GB to download) |
| USB stick | Any size | 2 GB or more |
| Drive for macOS | An internal drive sold as **120 GB** or larger. It is erased. | An **empty** internal drive of **103 GiB** or more (a drive sold as 120 GB is enough). It is erased. The same size applies to a USB drive with menu item 6. |
| Keeping Windows or Linux on the same drive | No | Yes, with menu item 8: 102 GiB or more of free, unused space on the drive |
| Internet during the install | Ethernet cable, Wi-Fi, or a phone on a USB cable | Ethernet cable, or Wi-Fi through menu item 2 |
| Your account | You choose the name and the password | The account is called `anathema`; you choose the password |

For both, the PC needs:

- **Secure Boot switched off** in the PC's setup screen (BIOS), and the PC set to start in UEFI mode. Old "Legacy" or "CSM" mode does not start the stick.
- **If the PC has Windows on it: have your BitLocker recovery key at hand before you switch Secure Boot off.** Windows may ask for it the next time it starts. This is how Windows behaves in general; we have not tested it ourselves. Microsoft shows your key at [account.microsoft.com/devices/recoverykey](https://account.microsoft.com/devices/recoverykey).
- **A 64-bit Intel or AMD processor, but not a newer Intel one.** Intel Core up to the 10th generation is what macOS 27 knows; 12th generation and later does not start, and 11th generation probably doesn't either (see the box above). In this beta the installer does **not** stop you on such a processor: "Check this PC" only says "This processor hasn't been tried yet" (and for a few of the "probably" models even "Supported"). Check the processor's name yourself before you erase a drive.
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
| Power cut in the middle | Two cuts tested so far, both in the last seconds: see Known limitations. **[TO FILL: three earlier cuts]** | See Known limitations |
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

Each installer comes in two forms with the same content. Take one:

| File | For | SHA-256 |
|---|---|---|
| `anathema-online-installer-VERSION-x86_64.img.zst` | Linux and macOS | **[TO FILL: image from the next bundle]** |
| `anathema-online-installer-VERSION-x86_64.zip` | Windows | **[TO FILL: image from the next bundle]** |
| `anathema-beta1-text.img.zst` | Linux and macOS | **[TO FILL: new text image]** |
| `anathema-beta1-text.zip` | Windows | **[TO FILL: new text image]** |
| Graphical installer, licences and sources **[TO FILL: file name]** | everyone who passes the image on | `c6a9356f895853cd75a5cb30d32aaff90ff37f25e1e92e442ebaf2a8133c95d9` |
| Text installer, licences and sources **[TO FILL: file name]** | everyone who passes the image on | **[TO FILL: new text image]** |

All of these numbers are also in the signed file `SHA256SUMS` on the release page. `VERSION` in the file names stands for the version number **[TO FILL: version, aiyan]**.

Check a file before you use it:

- Windows (PowerShell): `Get-FileHash .\FILE`
- Linux: `sha256sum FILE`
- macOS: `shasum -a 256 FILE`

The long number must match the one above exactly. If it doesn't, download again and don't use the file.

Unpacked, the graphical installer's image is `anathema-online-installer-VERSION-x86_64.img` with SHA-256 **[TO FILL: image from the next bundle]**.

## Write the USB stick

> [!WARNING]
> Writing the image erases the whole stick. Check twice that you picked the stick and not another drive.

The image is written to the stick as a whole ("disk image" or "DD" mode). Copying the file onto the stick does not work.

- **Linux:** unpack with `zstd -d anathema-online-installer-VERSION-x86_64.img.zst`, then `sudo dd if=anathema-online-installer-VERSION-x86_64.img of=/dev/sdX bs=4M conv=fsync status=progress`, with `sdX` being the stick (`lsblk` lists the drives).
- **macOS:** unpack with `zstd -d anathema-online-installer-VERSION-x86_64.img.zst` (`brew install zstd` if the command is missing), unmount the stick with `diskutil unmountDisk /dev/diskN`, then `sudo dd if=anathema-online-installer-VERSION-x86_64.img of=/dev/rdiskN bs=4m`, with `diskN` being the stick (`diskutil list` lists the drives).
- **Windows:** unpack the `.zip`, then write the `.img` file inside it with an image writer such as Rufus (choose "DD image mode" if it asks) or balenaEtcher. **[TO FILL: we have not tried a Windows tool ourselves yet.]**

For the text installer the commands are the same with `text` in place of `gui`.

Then plug the stick into the PC, switch it on, press the boot-menu key (F12 on most PCs; F8, F9, F11 or Esc on others) and choose the stick's UEFI entry.

## Install with the graphical installer

1. **Welcome.** Choose your keyboard layout if it isn't English (US), then **Begin**.
2. **Check this PC.** It lists what it found and what will and won't work in macOS. Nothing has been changed yet. **Next.**
3. **License.** Apple's licence for macOS. Read it. **Agree** only if you accept it.
4. **Network.** You only see this if the PC isn't online yet. Plug in a cable, or choose a Wi-Fi network and type its password.
5. **Choose a drive.** Click the drive macOS should go on. The installer shows what is on it now. Then **Install…**
6. **The erase question.** It names the drive and what will be lost. The button **Erase and install** can be pressed after a short pause. This is the point of no return for that drive.
7. **Account.** Your name, a user name and a password for macOS. You type the password at every start.
8. **Installing.** It downloads, unpacks and prepares macOS on its own. Keep the PC awake and plugged in. **Stop installing** asks before it does anything.
9. **Done.** Press **Restart** and pull out the stick. macOS starts from the drive and stops at the login window.

If macOS doesn't start: switch the PC on again, press the boot-menu key and choose the drive.

## Install with the text installer

Everything is done with the keyboard. You type a number and press Enter.

1. The menu appears by itself. **1** checks the hardware. **2** sets up the network (needed for Wi-Fi; a cable works by itself). **3** tests the connection to Apple. None of these change a drive.
2. **4** installs onto an empty internal drive and erases it. **8** installs beside Windows or Linux, into free space on a drive, and keeps the rest. **6** installs onto an empty USB drive; it is experimental and needs a second USB drive besides the installer's stick. **9** erases an installation that was interrupted, after you type a phrase, so that **4** accepts the drive again.
3. Choose the drive and how much room macOS gets (40 GiB at least; press Enter for the standard size).
4. Read Apple's licence and type `AGREE` if you accept it.
5. Set the password for the account, which is called `anathema`.
6. Type the confirmation phrase exactly as shown. It contains the drive's name and the end of its serial number. Anything else cancels.
7. Wait. When it says it is done, choose **0** to power off, pull out the stick, and start the PC from the new drive.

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

**The text installer** copies its log to a folder called `logs` on the stick when it finishes, when it stops, and when you power off with **0**. Plug the stick into any computer and attach the file. The log doesn't contain your password.

Before you post, look over photos and files for anything private.

## Remote help (the debug port)

The graphical installer can let a developer on **your own network** watch the installer's screen and click in it, to find out why something fails. It is **off** unless you switch it on yourself by adding a line to a file on the stick, with a secret word you choose. Nothing in the installer can switch it on.

Only do this when a developer asks you to, and only at home:

- The connection is not encrypted. Someone else on the same network could learn the secret word.
- Whoever has the word can click anything, including the button that erases a drive.
- While it is on, the top bar says "Remote help is on".
- It never shows your password.

The file is `anathema/cmdline.txt` on the stick, and it explains itself.
