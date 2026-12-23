A new network driver to try
===========================

Your PC has a Realtek 2.5 gigabit network port that Anathema can't use yet. This folder has a driver for it.
It has only run on an emulated card so far. You would be the first to try it on a real one.

- You don't reinstall anything. The new driver is used for ONE start. The start after that is the old one again,
  whether the driver worked or not.
- macOS, your files and Windows are not touched.
- It takes about 30 minutes, most of it waiting.

You need: a USB drive of 4 GB or more that may be erased (not the installer's drive), and a network cable from the
2.5 gigabit port to your router.


Part 1: on the Windows PC (5 minutes and a 1.2 GB download)
-----------------------------------------------------------
1. Plug in the USB drive. In File Explorer, right-click it and choose Format.
   File system: FAT32 (or exFAT, if FAT32 isn't offered). Volume label: TEST. Click Start. This erases the USB drive.
2. Unzip anathema-driver-test.zip. Copy the folder "anathema-driver-test" (the one that has README.txt and
   try-driver.sh in it) onto the USB drive.
3. Download Apple's kernel kit into that same folder on the USB drive. Don't open or rename it:
   https://github.com/dortania/KdkSupportPkg/releases/download/26C60/Kernel_Debug_Kit_27.3_build_26C60.dmg
   (Your PC joins the new driver with Apple's own drivers. Those are in Apple's kit, and we may not send them to you.)
4. Eject the USB drive.


Part 2: on the PC with Anathema, in macOS (5 to 15 minutes)
-----------------------------------------------------------
5. Unplug the Anathema installer's USB drive if it is still in. Plug in the network cable and the TEST drive.
   If TEST doesn't show up in Finder, restart with the drive plugged in.
   This file is on the TEST drive too: open it in macOS and copy the lines from it, then you don't have to type them.
6. Open Terminal (Applications > Utilities), paste or type this line and press Return:

      sudo sh /Volumes/TEST/anathema-driver-test/try-driver.sh

   It asks for your macOS password. Nothing shows while you type it. If macOS asks whether Terminal may use files on a
   removable volume, click Allow.
7. Wait 2 to 10 minutes. Nothing moves meanwhile. When it worked, the last line is:

      try-driver: ready. Restart now: that one start uses the new driver, the one after it doesn't.

   If you see anything else, stop here and send us a photo of it. Your next start is the usual one.


Part 3: the start with the new driver (10 minutes)
--------------------------------------------------
8. Restart (Apple menu > Restart), start macOS the way you always do, and log in. Leave the TEST drive in.
   Don't put the PC to sleep during this start.
9. Wait a minute, then open a web page.
   If it opens, please also do these two things:
   - Paste or type this line. It downloads for a minute and shows the speed ("Average Speed"). An error about the time
     at the end is normal:

      curl -L -m 60 -o /dev/null https://github.com/dortania/KdkSupportPkg/releases/download/26C60/Kernel_Debug_Kit_27.3_build_26C60.dmg

   - Pull the network cable out for ten seconds, put it back, wait ten seconds and open another web page.
10. Whether it worked or not, paste or type this line. It takes about a minute:

      sudo sh /Volumes/TEST/anathema-driver-test/try-driver.sh report

    It writes report.txt into the folder on the TEST drive.
11. Restart. You are back on the old setup, without the new driver.


If the start hangs or the PC restarts by itself
-----------------------------------------------
Give it five minutes. Then take a photo of the screen and press the reset button (or hold the power button until the PC
is off, and switch it on again). It starts the way it did before, without the new driver. Log in and do step 10: the
report may then have the last lines from the start that failed.

If the network port acts up afterwards, also in Windows: shut the PC down, pull the power cord for ten seconds, and
start it again. That resets the network chip.


If it works and you want to keep it
-----------------------------------
Before step 11, in the start where it works, type this and restart:

      sudo sh /Volumes/TEST/anathema-driver-test/try-driver.sh keep

To go back to the old setup later, type this and restart:

      sudo sh /Volumes/TEST/anathema-driver-test/try-driver.sh undo


What to send us
---------------
- report.txt, and any other file next to it that starts with "report". It is plain text, so you can read it first.
  It has your processor's name, the network card's details and the driver's messages, and after a start that failed
  also that start's last messages. Network addresses are cut in half. Names and serial numbers are left out.
- The speed that the download line showed.
- One or two sentences: did it start, did web pages open, did the network come back after you pulled the cable?
- The photo, if the start hung.


The folder LICENSES has the licences of everything in here, Realtek's notice for the data in the driver included.
The source code: https://github.com/destinal/anathema/tree/@@COMMIT@@
