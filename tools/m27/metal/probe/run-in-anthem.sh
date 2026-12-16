#!/bin/bash
# (ANTHEM_WORK and the out folder below are the probe machine's; adjust for another machine)
# run-in-anthem.sh [--push] CLASS PHASES... : runs mtlprobe in the metalprobe VM with MetalPluginClassName=CLASS, prints the log
export ANTHEM_WORK=$HOME/anthem-work/metal-clean/aw
O=$HOME/anthem-work/metal-clean/out
if [ "${1:-}" = --push ]; then shift
  anthem push metalprobe $O/AnathemaMetalProbe.bundle /System/Library/Extensions/ >/dev/null 2>&1
  anthem push metalprobe $O/mtlprobe $O/libprobeio.dylib /var/tmp/metalprobe/bin/ >/dev/null 2>&1
fi
CLS=$1; shift
timeout ${TMO:-180} anthem adb metalprobe "cd /var/tmp/metalprobe/bin && ./mtlprobe setclass '$CLS' >/dev/null && rm -f ../mtlprobe.*.log; ./mtlprobe $* 2>&1; echo '--- log'; grep -v -e 'image loaded' -e IOSurfaceRoot -e " chain: " ../mtlprobe.*.log"
