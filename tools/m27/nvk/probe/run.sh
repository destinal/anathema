#!/usr/bin/env bash
# probe/run.sh NAME [ENV=VALUE ...]: nvkprobe with the built driver in a macOS guest with the mock card (no real card)
cd "$(dirname "$0")/../../vfio"; n=$1; shift; export PORT=${PORT:-6684} KC=$PWD/mac/xkc-optA.bin; N=../nvk
a() { timeout 120 adb -s 127.0.0.1:$PORT "$@" </dev/null; }
mac/mac.sh start "$n" run "nvc_gsponly=2 nvc_timeout=30 nvc_mock=1" mock && mac/mac.sh adb "$n" 150 && {
 a push $N/probe/nvkprobe /private/var/root/nvkprobe >/dev/null; a push $N/darwin/src/nouveau/vulkan/libvulkan_nouveau.dylib /private/var/root/ >/dev/null
 a shell "cd /private/var/root; chmod 755 nvkprobe; $* ./nvkprobe ./libvulkan_nouveau.dylib 2>&1; echo exit=\$?; ls -t /Library/Logs/DiagnosticReports | grep nvkprobe | head -1" | tee mac/runs/$n/probe.txt; }
mac/mac.sh stop "$n" | head -1
