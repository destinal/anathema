# Troubleshooting

Find what your screen shows. In each list, try the first thing first.

These pages are about the Anathema installer 0.2.0 (beta). The website has the same answers with pictures: [anathema.summyt.net/help](https://anathema.summyt.net/help/).

- [Making the USB drive](#making-the-usb-drive)
- [While you install](#while-you-install)
- [While macOS starts](#while-macos-starts)
- [Which system starts](#which-system-starts)
- [At the login window](#at-the-login-window)
- [On the desktop](#on-the-desktop)
- [Apps, files and settings](#apps-files-and-settings)
- [Still stuck](#still-stuck)

## Making the USB drive

### Your computer warns you about the app

The apps are not signed with an Apple or Microsoft certificate yet. Only do this for files you downloaded from the [release page](https://github.com/summythq/anathema/releases).

- **Mac:** try to open the app once and close the warning. Then open System Settings, go to Privacy & Security, scroll down and click "Open Anyway". If your Mac asks about files on a removable volume, choose Allow.
- **Windows:** unzip the whole folder first, then open `Anathema.exe`. In the blue "Windows protected your PC" window, click "More info", then "Run anyway".
- **Linux:** unpack the archive and open `anathema-installer`. It needs GTK 4.14 or newer.

### The app reports an error

1. Unplug other USB drives, so only the one you want to erase is left.
2. Try again. Assume the USB drive has been erased.
3. Try another USB drive or another port.
4. Still there? Send us the words on the screen.

## While you install

### A button you need is below the edge of the screen

This happens on very small screens (640 by 480). Nothing has been erased yet. Press Escape to go back and connect a larger screen.

### A drive is not offered

SD cards, Thunderbolt drives, storage built into the PC and drives that work together (RAID) are not offered. A USB drive is offered only if it is completely empty. A drive that was cleared only with a partition tool is refused. Wipe it properly, or choose another drive.

### The download stopped

The installer waits and goes on by itself when the internet is back. It gives up after ten minutes without an answer. What was downloaded is kept.

### The macOS on the USB drive is damaged and there is no internet

The drive or space you chose has been erased at this point. Connect an Ethernet cable or a phone with USB tethering and try again, or make the USB drive again.

## While macOS starts

### It stops at a line with "PCI configuration" or "kdp_core"

1. Wait 2 minutes. The first start can sit still that long after "kdp_core". Don't turn the PC off.
2. Still on the same line after 3 minutes? Turn Resize BAR off in the BIOS. It is also called Re-Size BAR or Smart Access Memory.
3. Still there? Turn off Above 4G Decoding too.
4. Unplug all screens except one.
5. Still there? Send us a photo of the screen and the names of your board and graphics card.

### It hung or the screen stayed black, so I turned it off

Hold the power button until the PC is off, then turn it on again. That start leaves the drivers Anathema adds out by itself: graphics, Wi-Fi, Bluetooth, sound, Ethernet and the ones you added. The drive, keyboard and mouse go on working. So this start has no internet, and the picture is plain.

- Shut that start down or restart it as usual: the next one tries all drivers again. If you never saw the message in the start without them, because you didn't log in, the next start tells you afterwards: "All drivers are in use again".
- If the start with all drivers fails a second time, they stay out until you say otherwise. Anathema says so after login. To turn them on again, open Anathema in Applications and click Turn On, or type `anathema-driver use-all` in Terminal. Then restart.
- Did macOS stop with a panic twice in a row while it was starting, both times in the same driver Anathema adds? Then only that driver stays out, from the next start on, until you turn it on in the same way. Everything else is in use. After you turned it on, one failed start is only the first one again. The card reader and the USB 1 and USB 2 drivers never stay out: a keyboard or a disk may need them.
- You turned the PC off twice before anybody used it? That looks the same as two failed starts. Nothing is lost: the message after login says which drivers are off, and Turn On brings them back.
- Did the start without them fail too? Then they are not the cause, and all are used again.

It takes one start as failed when nobody logged in, the login window wasn't up for five minutes, and the PC wasn't shut down, restarted or put to sleep in order. What it can't see: a screen that stays black while macOS thinks it shows a picture, if the PC stays on longer than five minutes or somebody logs in blind. Turn it off within five minutes then. A screen that is black after sleep doesn't count either.

It also doesn't notice a graphics driver that brings the desktop down again and again if that begins after the start was taken as good, which can be 10 seconds after you log in. Then turn the PC off, turn it on again, and don't log in: hold the power button within five minutes of the login window coming up. The next start is without these drivers.

In a start without the graphics drivers, 3D graphics (Metal) is off too, also if you had turned it on by hand with `anametal=`, `anaiop=` or `anvgpu3d=`. Maps and other programs that need it show no picture until the drivers are back. Your own boot arguments are not changed.

A power cut within the first five minutes at the login window looks the same to it: the next start is without these drivers, the one after has them again.

### A Mac's own keyboard and trackpad are dead, or a Mac stops right at the start

Anathema can tell a Mac's firmware that macOS is starting. Macs with Apple's T2 chip and Macs with a graphics chip of AMD or NVIDIA are told. All other Macs are not, because some of them then switch their built-in keyboard and trackpad to another connection, on which they stayed dead in macOS 27. This rule has been seen working on one real Mac, a 2017 MacBook Air.

If yours needs it the other way round, add one of these to the line in `\anathema\xargs.txt` on the EFI partition of the drive that macOS starts from, then restart:

- `anxsetos=0`: never tell the firmware. Try this if the built-in keyboard and trackpad are dead.
- `anxsetos=1`: always tell it. Try this if the Mac stops before macOS starts, or its second graphics chip is missing.

The loader's log has a line that begins with "firmware:" and says what it did and why. Please tell us which Mac it was. On PCs that aren't Macs this changes nothing.

### The PC restarts by itself

1. Unplug all screens except one, then try again.
2. Try once more. A crash during start has happened on a real PC where the next start was fine.
3. Still restarting? Tell us what the screen said last. A phone video helps.

PCs with low-power Pentium, Celeron and Atom processors stopped while macOS starts up to 0.1.4. 0.2.0 has new start code for them that has only been tried in virtual machines. Desktop Pentium and Celeron processors of the 4th to 10th generation have no AVX, which macOS 27 needs: the 0.2.0 installer refuses them before it changes anything, earlier versions installed and then started over and over. 11th to 14th generation Intel processors have new start code since 0.1.3. Users have reported the desktop on three 13th generation laptops; the 11th, 12th and 14th have only been tried in virtual machines: tell us how yours does.

## Which system starts

How this works is explained in [the start menu](start-menu.md).

### The PC starts Anathema, not your other system

Your other system is still there.

1. To start it now, open the boot menu while the PC starts and choose Windows Boot Manager, or your other system's drive. The key is usually F12, F11, F9, F8 or Esc.
2. To make it start first again, make a new USB drive with the newest app and start your PC from it. Go on until "Choose a drive". At the drive with macOS, click "Change which system starts first…". Choose your other system and click "Change". This erases nothing.
3. Or put your other system first in the boot order in the BIOS.

If your other system isn't listed, don't erase or reinstall anything. Ask us on Discord.

### The PC starts your other system, not macOS

That is what happens unless you chose macOS first.

1. Restart and open the boot menu while the PC starts.
2. Choose "Anathema".
3. Choose "macOS" before the ten seconds are over. Pressing any key stops the countdown.

If you chose macOS first and the other system starts all the same, change the drive order in the BIOS.

| Maker of the PC or board | Press while it starts |
| --- | --- |
| HP | Esc, then F9 |
| Dell, Lenovo, Gigabyte, Acer | F12 |
| MSI, ASRock | F11 |
| ASUS | F8 (Esc on laptops) |
| Intel | F10 |

If "Anathema" is not listed, use "boot from file" in the BIOS and choose `\EFI\Anathema\BOOTX64.EFI` on the "Anathema EFI" partition.

### The start menu waits and does not count down

It asks instead of guessing. Choose your system.

- **"This PC does not restart into the other system by itself."** Choose the entry that ends in "started from here", or use the PC's boot menu. You also see this after eight starts in a row within a few minutes, for example during Windows updates. Then nothing is wrong. With Windows and BitLocker, "started from here" may ask for your recovery key.
- **A drive could not be read, or holds an older kind of system.** Start that system from the PC's boot menu.
- **Your other system was not found.** Take other USB drives out, then look for it in the PC's boot menu.
- **"A drive in this PC could not be read."** The drive of the system you start first gives errors. The menu waits, so that macOS does not take its place by itself. macOS starts with Enter. Check the drive's cable, and save what is on it while you can.
- Some systems start only from a drive's standard start-up file and have no entry of their own. With such a system the menu waits at each start, unless you chose macOS first.

## At the login window

### The keyboard or mouse does nothing

Drivers for many built-in laptop keyboards and touchpads are included. We have tried this version's drivers only on simulated laptops, so keep a USB keyboard and mouse ready.

1. Plug in a USB keyboard and mouse.
2. Only have a USB mouse? macOS has an on-screen keyboard, called the Accessibility Keyboard. Nobody has confirmed yet that it works here.

### I forgot my password

If another administrator has an account on this PC, they can log in and give you a new password in System Settings > Users & Groups. So add a second administrator while you still can.

Without one we have no way back in yet. "Reset Password" in the login window only restarts the PC and brings you back to the same window, because Anathema has no macOS Recovery. Your files stay. Installing again from the USB drive erases them.

### The screen turned black

macOS locks after 20 minutes without use. Press Return or click. The login window hides again after about 30 seconds.

## On the desktop

### "Cannot Erase" in System Settings

"Erase All Content and Settings" does not work here, and its "Install" button leads to an empty page. Nothing is deleted. To start afresh, install again from the USB drive; that erases the drive you choose.

### Startup Disk lists only macOS

Its Restart button stays grey. Restart the PC and choose the other system in the start menu.

### The desktop is plain white

Restart. That sometimes helps. The same goes if part of the wallpaper is black or the Dock is missing.

### The menu bar is missing

Click any app in the Dock.

### Safari offers "Adaptive Dark Mode"

Choose "Not Now". On a PC without a graphics driver the picture freezes if you try it. The normal dark mode works.

Already frozen? Hold the power button to turn the PC off. Start it again, then press "Turn Off" in the bar at the top of Safari.

### The screen turns black after some minutes

That is "Hello", the screen saver of an installation made before 0.2.0. It stays black on a PC without a graphics driver and on AMD Radeon. Press a key and type your password. To see something instead, choose "Computer Name" as the screen saver in System Settings. New installations have it already.

Still black after a key? Restart the PC. Without a graphics driver do not choose one of the video screen savers.

### A black bar stays on the desktop

This can happen after a notification. Open a window over it, or restart.

### Widgets or a click on the clock show nothing

Widgets don't show up yet on a PC without a graphics driver.

### Animations are slow

Graphics are not accelerated on most PCs. Some NVIDIA RTX 30 and RTX 50 cards have a driver, and the installer brings the firmware they need. If the Anathema app shows **Finish Setting Up**, choose it and follow it, then restart. The Intel HD 4600 of 4th generation desktop processors has a new driver as well, and it needs nothing more. Only one screen works on PCs without a graphics driver.

### You unplugged a USB keyboard or mouse

Save your work before you do. With a test build this once ended the session on one PC.

## Apps, files and settings

### A .dmg or .zip doesn't open

They open since 0.1.3. With 0.1.2 a .dmg stops with error 150. In the first minutes after the first login the icons in a disk image's window can be missing: wait until they are drawn.

### The App Store doesn't install apps

That doesn't work yet. Get the app from its maker's website, if it is offered there.

### The time is wrong

Choose your time zone in System Settings, under General, then Date & Time.

### There is no network

1. Use an Ethernet cable if you can. Built-in Wi-Fi is new and slow; earlier builds of the drivers have joined networks on real PCs, this one has not run on one. The firmware it needs comes with the installer. If you added the card later, open the Anathema app and choose **Finish Setting Up**; that works without internet. See [which cards have a driver](hardware.md#wi-fi).
2. No network with a cable either? Realtek 2.5 Gbit Ethernet (RTL8125) has a driver since 0.1.3. We have seen it work on one real PC, at 1 Gbit. If yours doesn't work, use another network adapter and tell us.

### There is no sound

Sound has been confirmed on only a few PCs so far. The installer may say that sound won't work, and it can work all the same.

### Some apps close as soon as you open them

Some of Apple's apps close at once, for example Weather, Shortcuts and Podcasts. Maps opens, but its map area stays blank without graphics acceleration. Some of Apple's app extensions may still not work. Extensions of apps you add yourself don't work yet.

### "About This Mac" shows an unknown chip

That is expected. Nothing is wrong.

### Spotlight is slow

It is slow the first time you use it.

### A program can't read Documents, Desktop or Downloads

From 0.2 on, a program you didn't get with macOS is asked about once for each of these three folders, as on a Mac. If you chose Don't Allow, it gets "Operation not permitted" and doesn't ask again.

- To change your answer: System Settings > Privacy & Security > Files & Folders. To be asked again, type `tccutil reset SystemPolicyDocumentsFolder` in Terminal (or `SystemPolicyDesktopFolder`, `SystemPolicyDownloadsFolder`), then open the program again. This forgets the answers of all programs for that folder.
- Scripts that run in the background (from a LaunchAgent, a LaunchDaemon or cron) and commands over SSH are refused without a question. Check your backup scripts after the update. In Terminal the same script works once you have allowed Terminal.
- To turn the questions off, add a space and `ansb_ask=1` at the end of the line in `anathema\xargs.txt` on the drive's small EFI partition, and restart. [How to open that file](copied-drive.md).

## Stay safe while you use this beta

- **Privacy permissions do not protect you yet. Only run software you trust.** A program can give itself access to the microphone, camera, screen, keystrokes, other apps, all your files, Contacts, Calendar and Photos without asking you. Apps are not kept apart from each other or from your files. Don't use this beta for anything private.
- With Windows on the PC, save your BitLocker recovery key before you turn Secure Boot off.
- A later version may need a fresh install, which erases this one. Keep copies of your files somewhere else.

## Still stuck

Ask in [Discord](https://discord.gg/ZSQxYC8RT7), in `#hardware-support`. Send a photo of the screen, how far it got, and the names of your motherboard, processor and graphics card. Don't post pictures that show serial numbers.
