#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Read-only watch of a lab PC running the graphical installer with its debug port (anathema.debug=PORT,TOKEN), so a
# sudden death leaves evidence on this PC: the installer's live event/log/state stream and the kernel log, both
# followed continuously (the installer's log lives in RAM), the state every 30 s, a screenshot at each new screen or
# stage, and the smart plug's watts every 3 s (a climbing draw then a drop to standby = thermal/orderly power-off;
# an abrupt drop from full load = PSU/board). Never clicks or types.
#   guiwatch.sh HOST OUTDIR          (token from $ANATHEMA_DEBUG_TOKEN; never written to OUTDIR)
#   kill the pid in OUTDIR/guiwatch.pid to stop everything
set -u
HOST=${1:?host}; OUT=${2:?outdir}
D=${ANATHEMA_DEBUG:-$HOME/anthem-work/gui-installer/m4src/tools/m27/gui/anathema-installer-debug}
HERE=$(cd "$(dirname "$0")" && pwd)
: "${ANATHEMA_DEBUG_TOKEN:?set ANATHEMA_DEBUG_TOKEN}"
mkdir -p "$OUT"; cd "$OUT"
echo $$ > guiwatch.pid
kids=()
trap 'kill "${kids[@]}" 2>/dev/null; exit 0' INT TERM EXIT
stamp() { while IFS= read -r l; do printf '%s %s\n' "$(date +%H:%M:%S.%N | cut -c1-12)" "$l"; done; }
follow() { # $1 = file, rest = command; reconnects while the debug port is down
	local f=$1; shift
	while true; do timeout 36000 "$@" 2>&1 | stamp >> "$f"; echo "--- stream ended" | stamp >> "$f"; sleep 5; done
}
follow watch.log "$D" --host "$HOST" --port 7000 watch & kids+=($!)
follow kernel.log "$D" --host "$HOST" --port 7000 logs --source kernel -f & kids+=($!)
python3 "$HERE/power.py" power --watch 36000 --every 3 >> plug.log 2>&1 & kids+=($!)
last=""; n=0
while true; do
	s=$(timeout 20 "$D" --host "$HOST" --port 7000 state 2>&1)
	printf '%s %s\n' "$(date +%H:%M:%S)" "$(echo "$s" | tr '\n' '|')" >> state.log
	key=$(echo "$s" | grep -E "^screen|Active" | sed -E 's/[0-9.]+ s.*//; s/[0-9.]+%.*//')
	if [ -n "$key" ] && [ "$key" != "$last" ]; then
		n=$((n + 1))
		timeout 30 "$D" --host "$HOST" --port 7000 shot "$(printf '%02d' $n)-$(echo "$s" | awk '/^screen/{print $2}')-$(date +%H%M%S).png" >/dev/null 2>&1
		last=$key
	fi
	sleep 30
done
