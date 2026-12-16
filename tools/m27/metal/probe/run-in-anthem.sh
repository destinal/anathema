#!/bin/bash
# run-in-anthem.sh [--push] CLASS PHASES... : runs mtlprobe in an Anthem machine with MetalPluginClassName=CLASS and
# prints its output and log. ANTHEM_WORK names the work folder, MACHINE the machine (default metalprobe), OUT the
# folder build.sh wrote (default ./out). The guest needs the bundle in /System/Library/Extensions and the test
# program in /var/tmp/metalprobe/bin (--push puts them there).
set -u
: "${ANTHEM_WORK:?set ANTHEM_WORK}"
M=${MACHINE:-metalprobe}
O=${OUT:-$(cd "$(dirname "$0")" && pwd)/out}
if [ "${1:-}" = --push ]; then shift
  anthem adb "$M" "mkdir -p /var/tmp/metalprobe/bin && chmod 1777 /var/tmp/metalprobe" >/dev/null
  anthem push "$M" "$O/AnathemaMetalProbe.bundle" /System/Library/Extensions/ >/dev/null 2>&1
  anthem push "$M" "$O/mtlprobe" "$O/libprobeio.dylib" /var/tmp/metalprobe/bin/ >/dev/null 2>&1
fi
CLS=$1; shift
timeout "${TMO:-180}" anthem adb "$M" "cd /var/tmp/metalprobe/bin && ./mtlprobe setclass '$CLS' >/dev/null && rm -f ../mtlprobe.*.log; ./mtlprobe $* 2>&1; echo '--- log'; grep -v -e 'image loaded' -e IOSurfaceRoot -e ' chain: ' ../mtlprobe.*.log"
