Your laptop's own keyboard and touchpad: drivers to try
=======================================================

Anathema 0.1 has no drivers for a laptop's built-in keyboard and touchpad. This folder has them.
Keyboard and touchpad have worked with an earlier version of them on one real laptop, an HP. The parts for AMD laptops
have only run on an emulated one so far. You would be among the first to try them.

- You don't reinstall anything. The new drivers are used for ONE start. The start after that is the old one again,
  whether they worked or not.
- macOS, your files and Windows are not touched.
- It takes 30 to 60 minutes, most of it waiting.

You need: a USB keyboard and a USB mouse (you use them the whole time), and a USB drive of 4 GB or more that may be
erased (not the installer's drive). If your laptop hasn't enough USB ports, a USB hub is fine.
It works with Anathema 0.1.0, 0.1.1 and 0.1.2.


Part 1: in Windows, on this or another PC (5 minutes and a 1.2 GB download)
---------------------------------------------------------------------------
1. Plug in the USB drive. In File Explorer, right-click it and choose Format.
   File system: FAT32 (or exFAT, if FAT32 isn't offered). Volume label: TEST. Click Start. This erases the USB drive.
2. Unzip anathema-laptop-test.zip. Copy the folder "anathema-laptop-test" (the one that has README.txt and
   try-driver.sh in it) onto the USB drive.
3. Download Apple's kernel kit into that same folder on the USB drive. Don't open or rename it:
   https://github.com/dortania/KdkSupportPkg/releases/download/26C60/Kernel_Debug_Kit_27.3_build_26C60.dmg
   (Your laptop joins the new drivers with Apple's own. Those are in Apple's kit, and we may not send them to you.)
4. Eject the USB drive.


Part 2: on the laptop, in macOS (5 to 30 minutes)
-------------------------------------------------
5. Plug the laptop into its charger. Unplug the Anathema installer's USB drive if it is still in. Plug in the TEST
   drive. If TEST doesn't show up in Finder, restart with the drive plugged in.
   This file is on the TEST drive too: open it in macOS and copy the lines from it, then you don't have to type them.
6. Open Terminal (Applications > Utilities), paste or type this line and press Return:

      sudo sh /Volumes/TEST/anathema-laptop-test/try-driver.sh

   It asks for your macOS password. Nothing shows while you type it. If macOS asks whether Terminal may use files on a
   removable volume, click Allow.
7. Wait. Nothing moves meanwhile, on a slow laptop for up to half an hour. When it worked, the last line is:

      try-driver: ready. Restart now: that one start uses the new drivers, the one after it doesn't.

   If you see anything else, stop here and send us a photo of it. Your next start is the usual one.


Part 3: the start with the new drivers (10 minutes)
---------------------------------------------------
8. Restart (Apple menu > Restart) and start macOS the way you always do. Leave the TEST drive, the USB keyboard and
   the USB mouse in. If macOS opens a window that wants to identify a keyboard, close it.
9. Try the laptop's own keyboard and touchpad, at the login window already:
   - Type your password on the laptop's keyboard. If nothing happens, use the USB keyboard.
   - Move the pointer with the touchpad, press it to click, and tap it.
   - Open TextEdit and type a few words. Hold Shift, press the arrow keys, Return and Delete, and Caps Lock.
   - Touch the touchpad for a few seconds even if nothing moves: the report counts what arrives.
   Scrolling with two fingers and other gestures may not work yet, and neither may the keys for brightness.
   Don't close the lid and don't put the laptop to sleep during this start.
10. Whether it worked or not, paste or type this line. It takes about a minute:

      sudo sh /Volumes/TEST/anathema-laptop-test/try-driver.sh report

    It writes report.txt and acpi.txt into the folder on the TEST drive.
11. Restart. You are back on the old setup, without the new drivers.


If the start hangs or the laptop restarts by itself
---------------------------------------------------
Give it five minutes. Then take a photo of the screen and hold the power button until the laptop is off, and switch it
on again. It starts the way it did before, without the new drivers. Log in and do step 10: the report may then have
the last lines from the start that failed.


If it works and you want to keep it
-----------------------------------
Before step 11, in the start where it works, type this and restart:

      sudo sh /Volumes/TEST/anathema-laptop-test/try-driver.sh keep

To go back to the old setup later, type this and restart (keep the TEST drive for that):

      sudo sh /Volumes/TEST/anathema-laptop-test/try-driver.sh undo


What to send us
---------------
- report.txt and acpi.txt, and any other file next to them that starts with "report".
  report.txt is plain text, so you can read it first. It has your processor's name, the names of the keyboards, mice and
  touchpads, and the drivers' messages; after a start that failed also that start's last messages.
  acpi.txt is a copy of the tables in which your laptop's firmware describes its devices, as a long row of digits. With
  it we can rebuild your laptop's wiring here. Your Windows licence key is in another table, which is left out.
- The exact model, from the sticker on the bottom (for example M513UA). Not the serial number.
- One or two sentences: did the keyboard type? Did the touchpad move, click and tap? Did anything lag or stick?
- The photo, if the start hung.


The folder LICENSES has the licences of everything in here.
The source code: https://github.com/destinal/anathema/tree/@@COMMIT@@
