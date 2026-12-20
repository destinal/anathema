#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# python-matter-server for the lab, in a bubblewrap sandbox: the CHIP wheels insist on /data and /tmp, which they get
# from MATTER_DIR instead of the real root. Websocket on 127.0.0.1:5580 only. MATTER_BT=0: Bluetooth adapter hci0
# (only needed to commission a factory-new plug over BLE).
set -euo pipefail
D=${MATTER_DIR:?set MATTER_DIR to the lab matter directory}
mkdir -p "$D/data" "$D/chiptmp" "$D/storage"
# two servers with one identity block the plug for each other: the lock lives as long as the server does
exec 9>"$D/server.lock"
flock -n 9 || { echo "a matter server is running already (lock)"; exit 1; }
if ss -lnt | grep -q '127.0.0.1:5580 '; then echo "a matter server is running already (port 5580)"; exit 1; fi
BT=()
[ -n "${MATTER_BT:-}" ] && BT=(--bluetooth-adapter "$MATTER_BT")
IF=()
[ -n "${MATTER_IF:-}" ] && IF=(--primary-interface "$MATTER_IF")
exec bwrap --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin \
	--symlink usr/bin /sbin --ro-bind /etc /etc --proc /proc --dev /dev --ro-bind /sys /sys --ro-bind /run /run \
	--bind "$HOME" "$HOME" --bind "$D/data" /data --bind "$D/chiptmp" /tmp --share-net \
	"$D/venv/bin/matter-server" --storage-path "$D/storage" --listen-address 127.0.0.1 --port 5580 \
	--log-file "$D/server.log" "${BT[@]}" "${IF[@]}"
