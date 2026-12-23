#!/bin/sh
# Tries our NVIDIA driver (NVClean) on an installed Anathema 0.1.0, 0.1.1 or 0.1.2 (macOS 27.3, 26C62), in macOS:
#   sudo sh try-nvidia.sh           the next ONE start uses the driver: the card lights its monitor in the mode the
#                                   monitor prefers (often 60 Hz, also on fast ones), the processor draws, no program but root's may use the card. The start after that is the old one again,
#                                   whatever happened.
#   sudo sh try-nvidia.sh 240       the same with another refresh rate of the monitor
#   sudo sh try-nvidia.sh report    writes report.txt next to this script
#   sudo sh try-nvidia.sh undo      takes everything of this kit off the PC again
# The first time it fetches two things that we may not hand out: Apple's kernel kit (Apple's drivers are joined with ours on
# this PC) and NVIDIA's firmware for the card, whose licence a person has to accept. It checks both.
# On the boot partition only xkc-try.bin, xkc-tried.bin, xargs-try.txt and xargs-tried.txt in the folder anathema are touched;
# in macOS only /private/var/db/nvclean and the driver's own nvclean.* files beside it.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
db=/private/var/db/nvclean
say() { echo "try-nvidia: $*"; }
stop() { say "$*; nothing was changed for the next start"; exit 1; }
[ "$(id -u)" = 0 ] || { say "start it with sudo"; exit 1; }
hz= what=${1:-try}
case $what in
try | report | undo) ;;
[1-9][0-9] | [1-9][0-9][0-9]) hz=$what what=try ;;
*) say "use: try-nvidia.sh [60 to 999 | report | undo]"; exit 1 ;;
esac
w=$(mktemp -d /private/tmp/anathema-nv.XXXXXX); m=$w/boot; mkdir "$m"; on=
cleanup() {
    [ -z "$on" ] || umount "$m" 2>/dev/null || diskutil unmount force "$m" >/dev/null || return 0
    rmdir "$m" 2>/dev/null || return 0   # still mounted: deleting $w would delete the boot files
    rm -rf "$w"
}
trap cleanup EXIT
trap 'exit 1' INT TERM HUP
a=$m/anathema; why=
sha() { shasum -a 256 <"$1" | cut -c1-64; }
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
# the ids of the NVIDIA graphics cards with outputs, as 10de:2584 (ioreg shows the bytes in memory order: class 0x030000 is <00000300>)
cards() {
    ioreg -r -c IOPCIDevice -l -w0 | awk '
        function done() { if (v == "de10" && c ~ /^..000300/) print "10de:" substr(d, 3, 2) substr(d, 1, 2) }
        /\+-o / { done(); v = d = c = "" }
        /"vendor-id" = </ { split($0, x, "[<>]"); v = substr(x[2], 1, 4) }
        /"device-id" = </ { split($0, x, "[<>]"); d = substr(x[2], 1, 4) }
        /"class-code" = </ { split($0, x, "[<>]"); c = x[2] }
        END { done() }' | sort -u
}
loaded() { kmutil showloaded 2>/dev/null | grep -q net.summyt.anathema.nvclean; }

if [ "$what" = report ]; then
    r=$here/report.txt
    [ ! -f "$r" ] || r=$here/report-$(date +%H%M%S).txt
    mountesp -r || true
    show() { if [ -f "$1" ]; then echo "== $2"; tr -d '\000' <"$1"; else echo "== $2: not there"; fi; }
    { echo "== kit $(cat "$here/VERSION" 2>/dev/null)"; date -u; sw_vers -productVersion; sw_vers -buildVersion; uname -v
      sysctl -n machdep.cpu.brand_string hw.memsize hw.ncpu kern.boottime; uptime
      if loaded; then echo "this start: WITH the driver"; else echo "this start: the usual one, without the driver"; fi
      echo "== cards"; cards
      ioreg -r -c IOPCIDevice -l -w0 | grep -E '\+-o |"(vendor-id|device-id|revision-id|subsystem-vendor-id|subsystem-id|class-code|IOPCIExpressLinkStatus|IOPCIExpressLinkCapabilities|IOPCIMSIMode)"' |
          awk '/\+-o / {if (k) printf "%s", b; b = ""; k = 0} {b = b substr($0, 1, 160) "\n"} /"vendor-id" = <de10/ {k = 1} END {if (k) printf "%s", b}'
      echo "== AMD's table for an IOMMU: $(ioreg -l -w0 | grep -q '"IVRS"' && echo there || echo not there)"
      echo "== the framebuffer"
      ioreg -r -c IOFramebuffer -l -w0 | grep -E '\+-o |"(NVCleanNativeMode|IOClass|IOFBCurrentPixelClock|IOFBCurrentPixelCount|IOFBConfig)"' | cut -c1-300 | head -20
      echo "WindowServer: $(ps -axo etime,time,command | awk '/WindowServer/ && !/awk/ {print "running for " $1 ", processor time " $2; exit}')"
      show /private/var/db/nvclean.history "every start with the driver"
      show /private/var/db/nvclean.state "the driver's record of its last start"
      show /private/var/db/nvclean.prev.state "the start before that"
      echo "== the driver's lines of this start"; dmesg | grep -aE 'nvclean|anathema-ga|AnathemaFB' | head -200 | cut -c1-260
      echo "== firmware"; ls -l "$db" 2>/dev/null | awk '{print $5, $NF}'
      echo "== boot files"
      if [ -n "$on" ]; then
          ls -lT "$a" | awk '/xkc|xargs|boot/ {print $5, $6, $7, $8, $9, $NF}'
          for f in xargs.txt xargs-try.txt xargs-tried.txt; do [ ! -f "$a/$f" ] || echo "$f: $(cat "$a/$f")"; done
          [ ! -f "$a/boot-try.log" ] || { echo "== the loader's lines of the last trial start"; grep -aiE 'amd|pat:|mtrr|rebar|gop|framebuffer|trial|test boot|kernel args|boot-args|error|cannot' "$a/boot-try.log" | cut -c1-240 | head -60; }
          loaded || [ ! -f "$a/report.txt" ] || { echo "== the start before this one, as the loader found it in memory"; tail -250 "$a/report.txt" | cut -c1-200; }
      else echo "$why"; fi
    } 2>&1 | LC_ALL=C sed -E -e 's/(([0-9a-f]{2}:){3})([0-9a-f]{2}:){2}[0-9a-f]{2}/\1xx:xx:xx/g' \
        -e 's/[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}/(uuid)/g' \
        -e 's/(^|[^0-9.])(10|127|172|192|169)(\.[0-9]{1,3})\.[0-9]{1,3}\.[0-9]{1,3}/\1\2\3.x.x/g' -e 's#/Users/[^/ ]+#/Users/xx#g' \
        -e 's/([Ss]erial[ -]?[Nn]umber"? *[=:] *).*/\1(left out)/' >"$r"
    sync; say "wrote $r. It is plain text: read it before you send it"; exit 0
fi

if [ "$what" = undo ]; then
    ! loaded || { say "this start still uses the driver. Restart first, then type this again; nothing was changed"; exit 1; }
    mountesp || stop "$why"
    rm -f "$a/xkc-try.bin" "$a/xkc-try.new" "$a/xkc-tried.bin" "$a/xargs-try.txt" "$a/xargs-tried.txt"
    rm -rf "$db"
    rm -f "$db.state" "$db.prev.state" "$db.history" "$db.gpu"
    sync; say "done: everything of this kit is off the PC, NVIDIA's firmware too. This folder you can delete yourself"; exit 0
fi

# ---- try ------------------------------------------------------------------------------------------------------------
(cd "$here" && shasum -a 256 -c SHA256SUMS >"$w/sums" 2>&1) ||
    { grep -v ': OK$' "$w/sums" || true; stop "a file in this folder is damaged or missing. Unpack the kit again"; }
[ "$(sw_vers -buildVersion)" = 26C62 ] || stop "this kit is for macOS 27.3 (26C62), this is $(sw_vers -buildVersion)"
! loaded || stop "this start uses the driver already. Write the report first, then restart, then try again"
card=$(cards)
case $card in
10de:25[8-9a-f]? | 10de:24[8-9a-f]?) say "the card: $card" ;;
"") stop "no NVIDIA graphics card found" ;;
*) stop "this kit is for one NVIDIA card with a GA107 or GA104 chip (RTX 3050, 3070), this PC has: $(echo $card)" ;;
esac
mountesp -r || stop "$why"
# every install of 0.1.0, 0.1.1 and 0.1.2 has this very file. Another one: another version, or another driver was kept
known=6d8e324a6904d7e671f4ac7a17c0355f0d449da4fa3e94723c06fcbb7a21ff1f
have=$(sha "$a/xkc.bin")
[ "$have" = $known ] || stop "this kit fits Anathema 0.1.0, 0.1.1 and 0.1.2. The drivers installed here are others ($have). Please send us this line"
free=$(df -m "$m" | awk 'NR == 2 {print $4}')
closeesp || stop "the boot partition is busy"
[ "$free" -ge 90 ] || stop "the boot partition has only $free MB left, this needs 90"
[ "$(df -m "$w" | awk 'NR == 2 {print $4}')" -ge 8000 ] || stop "this needs 8 GB of free space on the macOS drive"
cp "$here/anathema-core" "$w/core"; chmod 755 "$w/core"
mkdir -p "$w/cache/kdk"

# NVIDIA's firmware
g1=26a32926507e19e8c92911ed6a9b7981c9699c7a10bb78cc76b4f4abcbff84b6 u1=b8f3d94d33cc284da4e0b758f069271818694b2ce8b50769d6a14b46df5d3cbf
lic=c692fb14ad4f499c6aee1b9e144e6905148c420e6225b17cb2937366c1e507ad
right() { [ -f "$1" ] && [ "$(sha "$1")" = "$2" ]; }
if ! right "$db/gsp_ga10x.bin" $g1 || ! right "$db/ucodes_ga10x.bin" $u1; then
    "$w/core" firmware --cache "$w/cache" --cards "$card" >"$w/fwlog" 2>&1 || true      # only the licence, nothing is fetched yet
    f=$w/cache/firmware
    right "$f/NVIDIA-Driver-License.txt" $lic || { tail -5 "$w/fwlog"; stop "NVIDIA's licence could not be shown"; }
    echo; echo "The card needs two firmware files of NVIDIA's. They are not in this kit: your PC fetches NVIDIA's own driver package"
    echo "for Linux (550 MB) from download.nvidia.com and takes them out of it. NVIDIA's licence for them:"; echo
    cat "$f/NVIDIA-Driver-License.txt"
    echo; printf 'If you accept this licence, type AGREE in capital letters and press Return (scroll up to read it): '
    read -r answer || answer=
    [ "$answer" = AGREE ] || stop "the licence was not accepted"
    say "fetching NVIDIA's package. This takes some minutes and shows nothing meanwhile"
    "$w/core" firmware --cache "$w/cache" --cards "$card" --accept-licence $lic >"$w/fwlog" 2>&1 ||
        { tail -5 "$w/fwlog" | cut -c1-600; stop "the firmware could not be fetched. Is the PC online, and is its clock right?"; }
    right "$f/gsp_ga10x.bin" $g1 && right "$f/ucodes_ga10x.bin" $u1 || stop "NVIDIA's firmware is not the version this driver needs"
    mkdir -p "$db"; chown root:wheel "$db"; chmod 755 "$db"
    for x in NVIDIA-Driver-License.txt gsp_ga10x.bin ucodes_ga10x.bin; do
        cp "$f/$x" "$db/$x.new"; chown root:wheel "$db/$x.new"; chmod 644 "$db/$x.new"; mv -f "$db/$x.new" "$db/$x"
    done
    right "$db/gsp_ga10x.bin" $g1 && right "$db/ucodes_ga10x.bin" $u1 || stop "the firmware could not be written"
    say "NVIDIA's firmware is in place"
else
    say "NVIDIA's firmware is there already"
fi

# the drivers: made once for this kit, then kept for the next try
made=$db/kit-$(sha "$here/SHA256SUMS" | cut -c1-12).bin
if [ ! -s "$made" ] || [ "$(sha "$made")" != "$(cat "$made.sha256" 2>/dev/null)" ]; then
    for f in "$here"/Kernel_Debug_Kit_27.3_build_26C60*.dmg "$here"/../Kernel_Debug_Kit_27.3_build_26C60*.dmg; do
        [ ! -f "$f" ] || ln -sf "$f" "$w/cache/kdk/26C60.dmg"
    done
    say "joining the driver with Apple's (from Apple's kernel kit, up to 1.2 GB to fetch). This takes 2 to 20 minutes and shows nothing meanwhile"
    "$w/core" collection --cache "$w/cache" --assets "$here/assets" --out "$w" >"$w/log" 2>&1 ||
        { tail -15 "$w/log" | cut -c1-600; say "please send us the lines above"; stop "that did not work"; }
    cp "$w/xkc-try.bin" "$made"; sha "$made" >"$made.sha256"
    [ "$(sha "$w/xkc-try.bin")" = "$(cat "$made.sha256")" ] || { rm -f "$made" "$made.sha256"; stop "the macOS drive did not take the file"; }
fi

mountesp || stop "$why"
rm -f "$a/xkc-try.bin" "$a/xkc-try.new" "$a/xkc-tried.bin" "$a/xargs-try.txt" "$a/xargs-tried.txt"
gone() { rm -f "$a/xkc-try.new" "$a/xkc-try.bin" "$a/xargs-try.txt"; }
# kernel_stack_pages: NVIDIA's code needs deeper kernel stacks. nvc_sync: every line of the driver's record is on the drive
# before it goes on, so that a start that hangs says where. The arguments first: alone they change nothing.
# extra-args.txt is not in the kit: our rehearsals put a pretend card or a planned fault there.
args="${hz:+nvc_hz=$hz }nvc_gpuclient=2 anametal=0 kernel_stack_pages=8 nvc_sync=1$([ ! -f "$here/extra-args.txt" ] || printf ' %s' "$(cat "$here/extra-args.txt")")"
printf '%s %s' "$(tr -d '\r\n' <"$a/xargs.txt")" "$args" >"$w/xargs"
cp "$w/xargs" "$a/xargs-try.txt" && cp "$made" "$a/xkc-try.new" && sync &&
    [ "$(sha "$a/xkc-try.new")" = "$(cat "$made.sha256")" ] && [ "$(sha "$a/xargs-try.txt")" = "$(sha "$w/xargs")" ] ||
    { gone; stop "the copy to the boot partition failed"; }
mv "$a/xkc-try.new" "$a/xkc-try.bin" || { gone; stop "the copy to the boot partition failed"; }
sync
say "ready. Restart now: that ONE start lights the card's monitor${hz:+ at $hz Hz}, the start after it is the old one."
say "No picture after 4 minutes? Press the reset button once."
