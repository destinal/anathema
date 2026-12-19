# Anathema beta 1: known limitations (DRAFT)

> Draft for aiyan's review, 2026-12-19. Places marked **[TO FILL]** wait for a result or a decision.
> For how to install and how to report a problem, see the [release notes](RELEASE-NOTES-beta1.md).

> [!WARNING]
> Beta 1 is for testing, not for daily use. **The drive you install to is erased.** Back up first, and use a password you don't use anywhere else.

Everything on this page is something we know about. You don't need to report it, unless your PC behaves differently from what it says here.

## Which PCs

- **Intel Core of the 12th generation or later does not work.** The installation finishes, and macOS then does not start: the screen stays black or shows nothing new. macOS 27 does not know these processors, and our fix is not in beta 1. This was seen on a laptop with a Core 3 100U. **Probably also affected:** 11th-generation Intel (laptop and desktop), the 10th-generation laptop processors i7-10710U and i7-10810U, Intel Atom, Celeron N and Pentium N, and Xeon E5 v4. Neither installer stops you: the graphical one says "This processor hasn't been tried yet", and for the i7-10710U, the i7-10810U and Xeon E5 v4 even "Supported". Don't erase a drive for it.

- **Only virtual machines have completed an installation so far.** Real PCs are what this beta is for. **[TO FILL: Dell XPS 8700 and aiyan's PC]**
- **Secure Boot must be off**, and the PC must start in UEFI mode. The graphical installer's "Check this PC" step tells you if Secure Boot is still on.
- **Windows on the same PC:** before you switch Secure Boot off, have your BitLocker recovery key at hand. Windows may ask for it the next time it starts. This is general Windows behaviour, not something we tested.
- **Intel and AMD 64-bit processors only.** "Check this PC" says what we know about yours. "Works" there means a driver exists, not that someone has tried a PC like yours.
- **Less than 8 GB of memory:** it installs, but slowly, and macOS will feel slow.
- **Old PCs with weak cooling:** installing keeps every processor core busy for a long time. One test PC switched itself off during an earlier build. The graphical installer now slows down when the PC gets hot; this has not been tried on a real PC yet.
- **Laptops:** keep the power adapter plugged in.

## The drive

| | Graphical installer | Text installer |
|---|---|---|
| Smallest drive | Sold as 120 GB (the installer needs 114 GB) | 103 GiB (a drive sold as 120 GB is enough) |
| What kind | Internal SATA or NVMe. USB drives are refused. | Internal SATA or NVMe (menu item 4) |
| Must it be empty? | No. It shows what is on the drive and what will be lost, then erases it when you confirm. | **Yes.** Menu item 4 only lists drives with nothing on them at all. A drive with old partitions is not listed until you wipe it with another tool. To keep what is on the drive, use menu item 8. |
| Keep Windows or Linux on the same drive | Not possible. The whole drive is erased. | Menu item 8 installs into free space (102 GiB or more) and leaves the rest alone. **[TO FILL: result on aiyan's PC]** |
| Install onto a USB drive | No | Menu item 6, experimental. It needs an empty USB drive besides the installer's stick. macOS starting from a USB drive has not been verified. |

- Drives with 4K sectors ("4Kn") are refused by both installers.
- Both installers use part of the drive as working space while they run (60 to 64 GiB). At the end that space is left empty and unused, after the macOS partition. macOS does not grow into it by itself.

## If the installation is interrupted

- **Graphical installer, "Stop installing":** it asks first. If you stop, the drive is left unusable: it has already been erased and has no system on it. Nothing else in the PC is touched. To install later you start again from the beginning, download included.
- **Graphical installer, power cut or crash:** there is no "carry on where it stopped". Start the PC from the stick again; the installer shows the drive as "An unfinished Anathema installation", and you install again from the beginning, including the download.
- **Graphical installer, power cut in the last few seconds** (while it says "Finishing the drive…"): the PC may then start on its own and stop at **frozen white text on a black screen**. Nothing is damaged. Switch it off, start from the stick and install again. We cut the power at two moments in that last step in a virtual machine: 1.5 seconds in, which gave the frozen text, and 3 seconds in, by which time the installation was in fact complete and macOS started normally. Both times the installer described the drive correctly afterwards, a new installation started over it, and the second drive in the machine was untouched. **[TO FILL: cuts while unpacking, while macOS is written, and while the startup files are copied]**
- **Text installer, power cut or crash:** the drive is left partly prepared, and menu item 4 then refuses it because it isn't empty. Menu item **9** erases the unfinished installation after you type a phrase; then install again. Tested in a virtual machine. **This doesn't cover menu item 8:** an install into free space that was interrupted leaves its partitions behind, and menu item 9 doesn't remove them. Remove them with your other system's disk tool.
- Neither installer can undo an installation or bring back what was on the drive.

## Network

**While installing**

- Ethernet is the safe choice. Both installers carry drivers for common Wi-Fi adapters, and the graphical installer can also use a phone that shares its connection over a USB cable.
- So far Wi-Fi in the graphical installer has only been tried with a simulated adapter, and phone sharing never with a real phone. **[TO FILL: first real results; and the text installer's Wi-Fi]**
- Some Broadcom Wi-Fi chips need a file we are not allowed to include. The graphical installer tells you, and fetches it once the PC is online another way (cable or phone). A few Broadcom chips can't be used at all.
- Networks that make you sign in on a web page first (hotels, guest networks) don't work. Use another network or a phone.
- Graphical installer: if you type network settings by hand while it is still joining a Wi-Fi network, they can be lost. Type them again once it has finished joining. Fixed after beta 1.
- Graphical installer: network cards that need one of these five files can't be used to go online, because the files' licence asks for source code that doesn't exist publicly: Adaptec Starfire (`starfire_rx.bin`, `starfire_tx.bin`) and Chelsio T3 (`t3b_psram-1.1.0.bin`, `t3c_psram-1.1.0.bin`, `t3fw-7.12.0.bin`). These are rare cards from servers and old workstations. Use another network adapter.

**In macOS**

- **No Wi-Fi. No Bluetooth.** Even if Wi-Fi worked in the installer, it will not work in macOS. Plan on an Ethernet cable.
- **Ethernet:** "Check this PC" in the installer says which of these your PC has.

  | Wired network chip | In beta 1 |
  |---|---|
  | Intel gigabit (82574, I210, I211, I217, I218, I219 and relatives) | Driver included. Not tried on most boards. |
  | Intel 2.5 gigabit (I225, I226) | Driver included. Not tried on most boards. |
  | Realtek RTL8111 / RTL8168 family | Driver included. Not tried on most boards. |
  | Realtek RTL8125 (2.5 gigabit) | Driver included (Apple's own). Not tried on a real PC. |
  | Any other wired chip | Not yet. |
  | USB Ethernet adapters | Some may work through Apple's own drivers. Not tried. |
- Apple Account services do not work.

## Picture and speed

- **No graphics acceleration.** Everything is drawn by the processor. Animations stutter, video and games are not realistic.
- **macOS uses one processor core,** whatever the PC has. This is deliberate for beta 1; more cores come after they have been verified on Intel and AMD.
- **Starting takes minutes.** In our virtual machine the login window appeared after about 45 to 80 seconds, and the desktop 1 to 2 and a half minutes after typing the password.
- **White text on a black screen while starting** is normal in this beta. It is not an error.

## Sound

- **Expect no sound.** A sound driver is included, but it has only ever played sound in a virtual machine.
- Recording gives silence in every app.
- The `say` command and spoken text are silent.

## The desktop

- **Widgets stay blank** (Weather, World Clock and the others).
- **Some of macOS's background programs stop unexpectedly.** You will usually not notice. In our test start these were: the widgets for Weather, World Clock, Screen Time, Journal and Shortcuts, parts of Reminders, Notes and Contacts, the sharing service (`sharingd`) and `pivtoken`. No need to report these names.
- Spotlight has no search window.
- **Graphical installer:** the login window shows your short user name (for example `ada`), not the full name you typed. Fixed after beta 1.
- **Text installer:** the account is always called `anathema`.
- macOS stops at the login window and asks for your password every time. That is intended.
- Sleep has only been tried in a virtual machine.
- Some apps don't open or behave oddly. The list we keep is [KNOWN-ISSUES.md](https://github.com/summythq/anathema/blob/main/tools/m27/aot/KNOWN-ISSUES.md).

## Security

- This beta switches off several of macOS's own protections to make it run on a PC. Don't keep anything on it that you couldn't afford to lose or leak, and don't reuse a password. Details: [security limitations](https://github.com/summythq/anathema/blob/main/ARCHITECTURE.md#security-limitations).
- macOS sees a different hardware identity (the "Hardware UUID") each time it starts.
- The graphical installer's remote help (debug port) is off unless you switch it on yourself. See the release notes before you do.

## The installers themselves

- The graphical installer does not say on screen when it was started in safe mode. Click **Anathema** in the top bar to see it.
- Neither installer updates itself. For a newer version, download a new image and write the stick again.
- The installed macOS does not record which Anathema version installed it. Note the "About this installer" lines if you plan to report something later.
- Both installers are in English only. The graphical installer lets you choose your keyboard layout on its first screen.
