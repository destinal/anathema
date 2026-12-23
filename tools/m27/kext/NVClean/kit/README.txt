An NVIDIA driver to try: RTX 3050 on a real PC
==============================================

This is NVClean, Anathema's own NVIDIA driver. It has drawn the macOS desktop on an RTX 3050 Ti Laptop, a 3070 and a
5060 Ti, but only inside virtual machines. A desktop RTX 3050 has never run it, and no RTX 30 card has run it on a real PC.
You would be the first, so expect that it may not work.

This first step is small on purpose: the card lights your DisplayPort monitor in the mode the monitor itself prefers,
1920x1080 at 60 Hz for yours. The processor still draws everything, so nothing gets faster yet.

- The driver is used for ONE start. The start after that is the old one again, whether it worked or not.
- Your macOS programs, your files and Windows are not touched. Nothing is written to the graphics card's own memory chip.
- For Anathema 0.1.0, 0.1.1 and 0.1.2. The script checks that and refuses anything else.
- Time: 10 to 30 minutes, most of it downloads (up to 1.8 GB). Free space: 8 GB on the macOS drive.


Before you start
----------------
- Unplug the HDMI monitor. Leave only the DisplayPort one, plugged into the graphics card.
- Leave the BIOS as it is (Resize BAR stays off).
- Save your work. Don't put the PC to sleep during the test.


1. Prepare (in macOS)
---------------------
Unzip the kit, for example into Downloads. Open Terminal and type:

   sudo sh ~/Downloads/anathema-nvidia-test/try-nvidia.sh

It asks for your macOS password. Then it
- shows NVIDIA's licence for the card's firmware. Read it, and type AGREE yourself if you accept it: this is for you to
  decide, not for an AI assistant. The firmware is not in this kit; your PC fetches it from NVIDIA and checks it;
- fetches Apple's kernel kit and joins our driver with Apple's drivers, on your PC.

When it worked, the last lines are:

   try-nvidia: ready. Restart now: that ONE start lights the card's monitor, the start after it is the old one.
   try-nvidia: No picture after 4 minutes? Press the reset button once.

If you see anything else, stop and send us the text. Your next start is the usual one.


2. The start with the driver
----------------------------
Restart (Apple menu > Restart) and start macOS the way you always do.

- The picture stands still while the card starts, for up to 100 seconds. Then the monitor may go black for a moment.
- After that you should see the login screen. Log in, open a window, drag it around.
- Look at your monitor's own menu: which resolution and refresh rate does it show?

If the screen stays black or frozen for 4 minutes: press the reset button ONCE. (No reset button: hold the power button
until the PC is off, then switch it on.) That start is the old one again. Please still do step 3: the driver has written
down how far it got.


3. The report
-------------
In the start with the driver, or after a failed one in the next start, type:

   sudo sh ~/Downloads/anathema-nvidia-test/try-nvidia.sh report

It writes report.txt into the kit's folder: the card's numbers, its outputs, the monitor's refresh rates, and the driver's
messages with times. Names, serial numbers and network addresses are left out. It is plain text, read it before you send it.

Then restart. You are back on the old setup.


4. If that was fine: 240 Hz
---------------------------
   sudo sh ~/Downloads/anathema-nvidia-test/try-nvidia.sh 240

This time it takes a few seconds, nothing is downloaded again. Restart, look at the monitor's menu again, and write a
report. 144, 120 and so on work the same way. A rate the monitor doesn't have is not used: you get its preferred one.


What to send us
---------------
- report.txt, and any other file next to it that starts with "report".
- What you saw: did a picture come, after how long, were size, colours and position right, did anything flicker?
- What the monitor's menu showed.
- A photo, if a start hung.

Please stop after step 4 and wait for us. The desktop drawn by the card itself, and the second monitor, come later.


To take it all off again
------------------------
   sudo sh ~/Downloads/anathema-nvidia-test/try-nvidia.sh undo

It removes the driver's files and NVIDIA's firmware. You only need it if you want the space back: without a new "try", every
start is the old one anyway.


The folder LICENSES has the licences of everything in here.
The driver's source: https://github.com/destinal/anathema/tree/@@DRIVER@@
The source of the program that joins the drivers: https://github.com/destinal/anathema/tree/@@CORE@@
