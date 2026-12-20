#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Brings the Dell lab's user-level services back after this PC rebooted, each only if it is not running already:
#   matter-server (bubblewrap, 127.0.0.1:5580)  power.py's plug control
#   serlog dell                                 the FTDI cable, by its /dev/serial/by-id path (LAB_SERIAL, a glob);
#                                               runs without the cable too and opens it when it appears
#   imagesrv                                     HTTP side of the netboot (LAB_ADDR:8090)
#   plug sampling                                power.py power --watch, every 3 s, into LAB/logs/plug.log
# The netboot's root part (netboot.py serve: dnsmasq proxy DHCP + TFTP and the nft table, through sudo) starts only with
# `labup.sh serve`, and imagesrv with it, because the nft table is what keeps other machines off its port.
# Stop serve with SIGINT to the pid in LAB/netboot/serve.pid (its cleanup removes the nft table). Nothing here
# touches the test PC's power.
#   XHV_LAB=... labup.sh            start what is missing (no sudo), then show the state
#   XHV_LAB=... labup.sh serve      also the netboot: serve, then imagesrv
#   XHV_LAB=... labup.sh status     only show the state
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
LAB=${XHV_LAB:?set XHV_LAB to the lab state directory}
# the interface with the default route: its name is not fixed (enp4s0 became enp5s0 when the cards were rearranged)
LAB_IFACE=${LAB_IFACE:-$(ip -4 route show default | awk '{for (i = 1; i < NF; i++) if ($i == "dev") {print $(i + 1); exit}}')}
ADDR=${LAB_ADDR:-$(ip -4 -o addr show dev "$LAB_IFACE" 2>/dev/null | awk '{print $4}' | cut -d/ -f1)}
SERIAL=${LAB_SERIAL:-/dev/serial/by-id/usb-FTDI_USB-NMC-2.5m_*-if00-port0}
BOOTED=$(awk '/^btime/ {print $2}' /proc/stat)
TRACES=${XHV_TRACES:-$HOME/anthem-work/dell-lab/traces}
mkdir -p "$LAB/logs"

# a pid file from before this boot names a process that is gone, and its number may belong to another one by now
alive() { [ -f "$1" ] && [ "$(stat -c %Y "$1")" -ge "$BOOTED" ] && kill -0 "$(cat "$1")" 2>/dev/null; }
start() { # name pidfile log command...
	local name=$1 pidf=$2 log=$3; shift 3
	if alive "$pidf"; then echo "$name: running (pid $(cat "$pidf"))"; return; fi
	setsid nohup "$@" >> "$log" 2>&1 < /dev/null &
	echo $! > "$pidf"
	echo "$name: started (pid $!)"
}

if [ "${1:-}" != status ]; then
	MATTER_DIR="$LAB/matter" MATTER_IF="${MATTER_IF:-$LAB_IFACE}" \
		start matter-server "$LAB/matter/server.pid" "$LAB/matter/server.out" "$HERE/matter-server.sh"
	# power.py starts a server of its own when nothing listens yet, and two of them block the plug for each other
	for _ in $(seq 60); do ss -lnt | grep -q '127.0.0.1:5580 ' && break; sleep 0.5; done
	start "serlog dell" "$LAB/logs/serlog-dell.pid" "$LAB/logs/serlog-dell.out" \
		python3 "$HERE/serlog.py" --name dell --dev "$SERIAL"
	start "plug sampling" "$LAB/logs/plug.pid" "$LAB/logs/plug.log" \
		env XHV_LAB="$LAB" "$HERE/power.py" power --watch 86400 --every 3
	if [ "${1:-}" = serve ]; then
		[ -n "$ADDR" ] || { echo "serve: no address on $LAB_IFACE"; exit 1; }
		if ! alive "$LAB/netboot/serve.pid" && ! pgrep -x dnsmasq >/dev/null; then
			sudo -n true 2>/dev/null || { echo "serve: sudo needs a password here; the owner runs the command below"; exit 1; }
			start "serve" "$LAB/netboot/serve.pid" "$LAB/netboot/serve.log" \
				env XHV_LAB="$LAB" "$HERE/netboot.py" serve --iface "$LAB_IFACE"
		fi
		for _ in $(seq 20); do sudo -n nft list table inet xhvlab >/dev/null 2>&1 && break; sleep 0.5; done
		if sudo -n nft list table inet xhvlab >/dev/null 2>&1; then
			start imagesrv "$LAB/netboot/imagesrv.pid" "$LAB/netboot/imagesrv.log" \
				python3 "$HERE/imagesrv.py" --lab "$LAB" --traces "$TRACES" --bind "$ADDR" --port 8090
		else
			echo "imagesrv: no nft table xhvlab; not started"
		fi
	fi
fi

echo
for f in "$LAB/matter/server.pid:matter-server" "$LAB/logs/serlog-dell.pid:serlog dell" \
	"$LAB/netboot/imagesrv.pid:imagesrv" "$LAB/logs/plug.pid:plug sampling" "$LAB/netboot/serve.pid:serve"; do
	alive "${f%%:*}" && echo "up    ${f#*:}" || echo "DOWN  ${f#*:}"
done
compgen -G "$SERIAL" >/dev/null && echo "      serial cable: present" || echo "      serial cable: NOT on this PC's USB (serlog opens it when it appears)"
if [ -s "$LAB/logs/plug.log" ]; then
	# the sampler's last line; old means the sampler or the plug is not answering
	last=$(grep ' watts=' "$LAB/logs/plug.log" | tail -1)
	age=$(($(date +%s) - $(date -d "${last%% *}" +%s 2>/dev/null || echo 0)))
	[ "$age" -le 30 ] && old="" || old="  STALE: not a current reading"
	echo "      plug: ${last#* } (${age} s ago)$old"
fi
pgrep -x dnsmasq >/dev/null && echo "up    dnsmasq (owner's serve)" || echo "DOWN  dnsmasq: the owner runs, in a terminal (sudo asked):"
pgrep -x dnsmasq >/dev/null || echo "      XHV_LAB=$LAB $HERE/netboot.py serve --iface $LAB_IFACE"
[ -f "$LAB/state/power-hold" ] && echo "power HOLD: $(cat "$LAB/state/power-hold")"
ls "$LAB/netboot" 2>/dev/null | grep -q armed && echo "armed one-shot: $(ls "$LAB/netboot" | grep armed)"
true
