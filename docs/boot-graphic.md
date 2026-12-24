# Optional boot graphic

Use a 128 by 128 grayscale image with one byte per pixel, black at zero
and white at 255. Store the 16,384 bytes in row order without a header.
To render the Apple glyph locally, install Pillow and run this from the
repository root with your macOS 27 system tree mounted at `$ROOT`.

```sh
python3 tools/m27/make-boot-logo.py "$ROOT/System/Library/Fonts/Helvetica.ttc" xlogo.raw
```

Place the generated file at `/anathema/xlogo.raw` on the EFI volume and
remove the standalone `-v` argument from `/anathema/xargs.txt`. Keep
`serial=3` if you need serial diagnostic output. Keep the generated file
local. No font or artwork is required to build the loader.

xboot centers the image on black before the final handoff pause. The kernel
takes over the display and controls any progress indicator. Add `-v` back to
keep the diagnostic bands.

# A start without text

Without `-v` xboot writes nothing on the screen, with or without a boot
graphic: what the firmware left there, usually the PC maker's logo, stands
over the kernel's own thin progress bar. Lines go to `boot.log` and the
serial port as before. Hold V while the PC starts to see the text of that one
start. After a crash of macOS the next start shows its text by itself, if the
PC was not switched off in between. A page that needs a person (a damaged file, two copies of the drive,
Resize BAR) is always shown. New installations still start with `-v`.
