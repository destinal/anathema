#!/bin/sh
# Tries the drivers for a laptop's own keyboard and touchpad on an installed Anathema 0.1.x, in macOS, without a network:
#   sudo sh try-driver.sh         makes a kernel collection with the drivers in assets/ and puts it next to the boot files.
#                                 The next start uses it once; the start after that is back on the old one, whatever happened.
#   sudo sh try-driver.sh keep    in a start where it worked: use it from now on (the old one stays as xkc-before.bin)
#   sudo sh try-driver.sh undo    go back to the old one
#   sudo sh try-driver.sh report  writes report.txt and acpi.txt next to this script: which keyboard and touchpad the firmware
#                                 describes, what the drivers made of them, and the firmware's own tables. User names are taken
#                                 out, and the table with the Windows licence key (MSDM) is left out.
# Next to this script: anathema-core (x86_64 macOS), assets/ and Apple's Kernel Debug Kit dmg (or that in the folder above).
# On the boot partition only anathema/xkc*.bin are touched, never macOS or your files.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
say() { echo "try-driver: $*"; }
[ "$(id -u)" = 0 ] || { say "start it with sudo"; exit 1; }
w=$(mktemp -d /private/tmp/anathema-try.XXXXXX); m=$w/boot; mkdir "$m"; on=
cleanup() {
    [ -z "$on" ] || umount "$m" 2>/dev/null || diskutil unmount force "$m" >/dev/null || return 0
    rmdir "$m" 2>/dev/null || return 0   # still mounted: deleting $w would delete the boot files
    rm -rf "$w"
}
trap cleanup EXIT
a=$m/anathema; why=
closeesp() { umount "$m" 2>/dev/null || diskutil unmount force "$m" >/dev/null || return 1; on=; }
# mounts the boot partition with Anathema's files at $m (-r: to read); every other one is only looked at (it may be Windows')
mountesp() {
    local d found= opt=${1:-}
    for d in $(diskutil list | awk '/ EFI / {print $NF}'); do
        diskutil unmount "$d" >/dev/null 2>&1 || true
        mount -r -t msdos "/dev/$d" "$m" 2>/dev/null || continue
        on=$d
        [ ! -f "$a/xkc.bin" ] || found="$found $d"
        closeesp || { why="the boot partition $d can't be closed"; return 1; }
    done
    set -- $found
    [ $# -gt 0 ] || { why="no boot partition with Anathema's files found"; return 1; }
    [ $# = 1 ] || { why="two drives have Anathema's boot files. Unplug the installer's USB drive (or the other one) and try again"; return 1; }
    mount $opt -t msdos "/dev/$1" "$m" && on=$1 || { why="the boot partition $1 can't be opened"; return 1; }
}
# this start has the new drivers linked in
ours() { kmutil showloaded 2>/dev/null | grep -q net.summyt.anathema.ps2 || ioreg -l -w0 | grep -q '"AnathemaPS2 state"' || dmesg | grep -q 'AnathemaPS2:'; }
# is the running system the one start with the new collection? (the loader writes boot.log every time and boot-try.log only then)
trial() {
    [ -s "$a/xkc-tried.bin" ] && [ -f "$a/boot-try.log" ] && ! [ "$a/boot.log" -nt "$a/boot-try.log" ] &&
        ours
}
if [ "${1:-}" = report ]; then
    r=$here/report.txt
    mountesp -r || true
    [ ! -f "$r" ] || r=$here/report-$(date +%H%M%S).txt
    { date -u; sw_vers; uname -v
      echo "== machine"; sysctl -n machdep.cpu.brand_string hw.ncpu kern.boottime
      echo "== drivers in this start: $(ours && echo "the new ones" || echo "without the new ones")"
      kmutil showloaded 2>/dev/null | grep -oE 'net\.summyt\.anathema\.(ps2|i2chid|amdgpio)[^)]*' | cut -c1-100
      echo "== what they say"
      ioreg -l -w0 | grep -oE '"Anathema(PS2|I2CHID|AMDGPIO) state" = .*' | sort -u | cut -c1-700
      ioreg -p IOACPIPlane -l -w0 | grep -oE '"Anathema(PS2|I2CHID) state" = .*' | sort -u | cut -c1-700 | sed 's/^/(on the ACPI device) /'
      echo "== keyboards, mice, touchpads, I2C and GPIO controllers in ACPI (interrupt: number, then 1 level + 2 active low)"
      ioreg -p IOACPIPlane -l -w0 | awk '
          /\+-o / {if (k) print n a; n = $0; sub(/.*\+-o /, "", n); sub(/ .*/, "", n); a = ""; k = 0; next}
          /"(name|compatible|_HID|_UID|_ADR|IOInterruptSpecifiers)" = / {v = $0; sub(/^[ |]*/, "", v); a = a "  " substr(v, 1, 160)
              if (v ~ /PNP030|PNP0320|PNP034|PNP0F|MSFT000|ATK3001|HPQ800|SYN[0-9A]|ELAN|ETD0|ALP|PNP0C50|AMDI00[13]0|AMD00[13]0|INT33C|INT343|INT344|INT34BB|INTC10|80860F|808622C|PNP0C09/) k = 1}
          END {if (k) print n a}' | cut -c1-600
      echo "== Intel I2C controllers on PCI"
      ioreg -r -c IOPCIDevice -l -w0 | awk '
          /\+-o / {if (k) print n a; n = $0; sub(/.*\+-o /, "", n); sub(/ .*/, "", n); a = ""; k = 0}
          /"(vendor-id|device-id|pcidebug|class-code)" = / {v = $0; sub(/^[ |]*/, "", v); a = a "  " v}
          /"class-code" = <(00801100|00800c00)>/ {k = 1} END {if (k) print n a}' | cut -c1-300
      echo "== keyboards and pointers macOS has"
      ioreg -r -c IOHIDDevice -l -w0 | grep -E '"(Product|Transport|PrimaryUsage|VendorID|ProductID)" = ' | sed 's/^[ |]*//' | paste -d' ' - - - - - | cut -c1-240 | head -30
      echo "== lines"; dmesg | grep -oE '(\[[ 0-9.]*\]: )?Anathema(PS2|I2CHID|AMDGPIO|ACPI):.*' | head -60 | cut -c1-240
      echo "== boot files"
      if [ -n "$on" ]; then
          ls -lT "$a" | awk '/xkc|boot/ {print $5, $6, $7, $8, $9, $NF}'
          if trial; then echo "this start: the new collection"; else
              echo "this start: the usual collection"
              [ ! -f "$a/report.txt" ] || { echo "== the start before this one, as the loader found it in memory"; tail -250 "$a/report.txt" | cut -c1-200; }
          fi
      else echo "$why"; fi
    } 2>&1 | sed -E 's#/Users/[^/ ]+#/Users/xx#g' >"$r"
    # the tables that describe keyboard, touchpad and interrupts. Not MSDM: that is the Windows licence key
    ioreg -l -w0 | grep -m1 '"ACPI Tables" = ' | tr ',' '\n' | grep -oE '"(DSDT|SSDT(-[0-9]+)?|APIC|FACP|ECDT)"=<[0-9a-f]*>' >"$here/acpi.txt" || true
    sync; say "wrote $(basename "$r") and acpi.txt"; exit 0
fi
# what an installed collection has that this folder can't give back; nothing if it fits
foreign() {
    LC_ALL=C grep -aqF net.summyt.anathema.acpi "$1" || { echo "no known drivers"; return; }
    ! LC_ALL=C grep -aqF AnathemaTCSlot1 "$1" || { echo "newer"; return; }
    for id in $(LC_ALL=C grep -aoE 'net\.summyt\.(anathema\.[a-z0-9]+|nvclean)' "$1" | sort -u); do
        grep -qF "<string>$id</string>" "$here"/assets/*/Contents/Info.plist || { echo "it uses $id"; return; }
    done
}
new=$here/xkc-try.bin
if [ "${1:-try}" = try ] && [ -f "$here/SHA256SUMS" ]; then
    (cd "$here" && shasum -a 256 -c SHA256SUMS >"$w/sums" 2>&1) ||
        { grep -v ': OK$' "$w/sums"; say "a file in this folder is damaged or missing. Copy the folder to the drive again; nothing was changed"; exit 1; }
fi
if [ "${1:-try}" = try ] && [ ! -s "$new" ]; then
    kdk=
    for f in "$here"/Kernel_Debug_Kit_27.3_build_26C60*.dmg "$here"/../Kernel_Debug_Kit_27.3_build_26C60*.dmg; do [ -f "$f" ] && kdk=$f; done
    [ -n "$kdk" ] || { say "Kernel_Debug_Kit_27.3_build_26C60.dmg is not on the drive; nothing was changed"; exit 1; }
    [ "$(stat -f %z "$kdk")" = 1258773035 ] || { say "$(basename "$kdk") is not complete (it must be 1258773035 bytes). Download it again; nothing was changed"; exit 1; }
    [ "$(df -m "$w" | awk 'NR == 2 {print $4}')" -ge 6000 ] || { say "this needs 6 GB of free space on the macOS drive; nothing was changed"; exit 1; }
    # before the long wait. A collection with drivers that aren't in this folder, or with a list of system programs (0.2.0 on),
    # belongs to another version, or somebody added a driver: one made from this folder would lose them
    mountesp -r && cp "$a/xkc.bin" "$w/installed.bin" && closeesp || { say "${why:-the boot partition is busy}; nothing was changed"; exit 1; }
    odd=$(foreign "$w/installed.bin")
    [ -z "$odd" ] || { say "this folder is made for Anathema 0.1.0, 0.1.1 and 0.1.2, and yours is another one ($odd). Nothing was changed. Please tell us your version"; exit 1; }
    say "making the kernel collection. This takes 2 to 30 minutes and shows nothing meanwhile"
    mkdir -p "$w/cache/kdk"
    ln -s "$kdk" "$w/cache/kdk/26C60.dmg"
    cp "$here/anathema-core" "$w/anathema-core" && chmod 755 "$w/anathema-core"
    "$w/anathema-core" collection --cache "$w/cache" --assets "$here/assets" --out "$w" >"$w/log" 2>&1 ||
        { tail -15 "$w/log"; say "that did not work; nothing was changed. Please send us the lines above"; exit 1; }
    new=$w/xkc-try.bin
fi
mountesp || { say "$why; nothing was changed"; exit 1; }
# an update or a new installation since "keep" brought its own collection: the one from before "keep" is too old then
outdated() { [ -f "$a/xkc-before.bin" ] && [ -f "$a/xkc-kept.sum" ] && [ "$(shasum -a 256 <"$a/xkc.bin")" != "$(cat "$a/xkc-kept.sum")" ]; }
same() { [ "$(shasum -a 256 <"$1")" = "$(shasum -a 256 <"$2")" ]; }
case ${1:-try} in
try)
    [ -s "$new" ] || { say "no new collection; nothing was changed"; exit 1; }
    rm -f "$a/xkc-tried.bin" "$a/xkc-try.bin"
    cp "$new" "$a/xkc-try.new" && sync && same "$new" "$a/xkc-try.new" ||
        { rm -f "$a/xkc-try.new"; say "the copy failed (boot partition full?); nothing was changed"; exit 1; }
    mv "$a/xkc-try.new" "$a/xkc-try.bin"
    say "ready. Restart now: that one start uses the new drivers, the one after it doesn't." ;;
keep)
    [ -s "$a/xkc-tried.bin" ] || { say "there was no start with the new drivers yet; nothing was changed"; exit 1; }
    trial || { say "this start is not with the new drivers, so nothing was changed. 'keep' only works in the start where you saw it work"; exit 1; }
    ! outdated || rm -f "$a/xkc-before.bin"
    [ -f "$a/xkc-before.bin" ] || {
        cp "$a/xkc.bin" "$a/xkc-before.new" && sync && same "$a/xkc.bin" "$a/xkc-before.new" ||
            { rm -f "$a/xkc-before.new"; say "the copy failed (boot partition full?); nothing was changed"; exit 1; }
        mv "$a/xkc-before.new" "$a/xkc-before.bin"
    }
    mv -f "$a/xkc-tried.bin" "$a/xkc.bin"
    shasum -a 256 <"$a/xkc.bin" >"$a/xkc-kept.sum"
    say "kept: every start uses the new drivers from now on. 'undo' goes back." ;;
undo)
    rm -f "$a/xkc-try.bin" "$a/xkc-tried.bin"
    if outdated; then
        rm -f "$a/xkc-before.bin" "$a/xkc-kept.sum"; sync
        say "an update has replaced the drivers since 'keep', so there is nothing to go back to. The next start uses the update's."; exit 0
    fi
    [ ! -f "$a/xkc-before.bin" ] || mv -f "$a/xkc-before.bin" "$a/xkc.bin"
    rm -f "$a/xkc-kept.sum"
    say "back on the old driver from the next start." ;;
*) say "use: try-driver.sh [keep|undo|report]"; exit 1 ;;
esac
sync
