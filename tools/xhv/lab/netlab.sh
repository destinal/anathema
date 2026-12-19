#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# QEMU test rig for the lab network boot, with nothing touching this PC's real network: everything runs in an
# unprivileged user + network namespace. Inside it a bridge "LAN" holds
#   - a stand-in for the home router (its own namespace, dnsmasq handing out 10.99.0.100-150),
#   - the lab server at 10.99.0.2 (netboot.py serve: proxy DHCP + TFTP for the test VM's MAC only),
#   - a bystander namespace that asks for an address too (it must get one from the router, never from us),
#   - the test VM (OVMF, virtio-net with the firmware's own PXE stack, the stick as a USB disk, headless).
# Usage: netlab.sh STICK.img [MAC]    (logs under LAB/netlab)
#        NETLAB_STICK_SNAPSHOT=off keeps the guest's writes to the stick; NETLAB_STICK_DEV=serial=X,removable=on adds
#        usb-storage options; NETLAB_SMBIOS="type=1,product=XPS 8700" sets the guest's SMBIOS (spaces allowed)
#        NETLAB_MODE=B netlab.sh ...    option B: no router; our dnsmasq is the only DHCP server (a private /24 on a
#                                       dedicated cable), the VM gets 10.99.0.10
#        netlab.sh stop                 ends it all (the rig's own pids only)
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
LAB=${XHV_LAB:-$HOME/xhv-lab}
if [ "${1:-}" = stop ]; then
	p=$(cat "$LAB/netlab/inner.pid" 2>/dev/null) && kill "$p" 2>/dev/null && echo "stopping $p" || echo "not running"
	exit 0
fi
STICK=${1:?stick image}
MAC=${2:-52:54:00:4c:41:42}
OUT=$LAB/netlab
# each run gets a fresh folder; the last one is kept beside it
if [ -d "$OUT" ] && [ "${NETLAB_INSIDE:-}" != 1 ]; then mv "$OUT" "$OUT-before-$(date +%Y%m%d-%H%M%S)"; fi
mkdir -p "$OUT"
cp /usr/share/edk2/x64/OVMF_VARS.4m.fd "$OUT/vars.fd"
QEMU=${QEMU:-qemu-system-x86_64}
# NETLAB_FW=bios: legacy SeaBIOS with QEMU's own PXE option ROM (an x86PC client), instead of OVMF's UEFI PXE
if [ "${NETLAB_FW:-uefi}" = bios ]; then
	FWARGS=(); NICROM=""
else
	FWARGS=(-drive "if=pflash,format=raw,readonly=on,file=/usr/share/edk2/x64/OVMF_CODE.4m.fd" -drive "if=pflash,format=raw,file=$OUT/vars.fd")
	NICROM=",romfile="
fi
CPU=${CPU:-Haswell-noTSX,stepping=3,+vmx}

if [ "${NETLAB_INSIDE:-}" != 1 ]; then
	exec unshare --map-auto --map-root-user -n --kill-child env NETLAB_INSIDE=1 "$0" "$@"
fi

echo $$ > "$OUT/inner.pid"
ip link set lo up
ip link add br0 type bridge
ip link set br0 up
ip addr add 10.99.0.2/24 dev br0
ip tuntap add tap0 mode tap
ip link set tap0 master br0 up

holder() { # a process holding a fresh network namespace; prints its pid
	unshare -n sleep infinity >/dev/null 2>&1 &
	echo $!
}
ROUTER=$(holder)
BYST=$(holder)
QPID=
cleanup() {
	set +e # every step runs even if an earlier one has nothing left to stop
	[ -n "$QPID" ] && kill "$QPID" 2>/dev/null
	kill ${LABD:-} ${ROUTERD:-} 2>/dev/null
	kill "$ROUTER" "$BYST" ${IMGSRV:-} 2>/dev/null
}
trap cleanup EXIT
trap 'exit 1' INT TERM HUP
sleep 0.3
for pair in "vr:$ROUTER" "vb:$BYST"; do
	n=${pair%%:*}
	pid=${pair##*:}
	ip link add "$n" type veth peer name "$n-br"
	ip link set "$n-br" master br0 up
	ip link set "$n" netns "$pid"
done
nsenter -t "$ROUTER" -n sh -c "ip link set lo up; ip link set vr up; ip addr add 10.99.0.1/24 dev vr"
ROUTERD=
if [ "${NETLAB_MODE:-A}" != B ]; then
	# NETLAB_DNS=1: the router also answers DNS (every name -> 10.99.0.1) and hands itself out as the DNS server, so a
	# guest's name resolution can be checked without internet
	if [ "${NETLAB_DNS:-}" = 1 ]; then RDNS="--port=53 --address=/#/10.99.0.1 --dhcp-option=6,10.99.0.1"; else RDNS="--port=0"; fi
	nsenter -t "$ROUTER" -n dnsmasq --conf-file=/dev/null $RDNS --interface=vr --bind-interfaces -u root \
		--dhcp-range=10.99.0.100,10.99.0.150,1h --dhcp-leasefile="$OUT/router.leases" --log-dhcp \
		--log-facility="$OUT/router.log" --pid-file="$OUT/router.pid" --keep-in-foreground &
	ROUTERD=$!
fi

if [ "${NETLAB_MODE:-A}" = B ]; then
	python3 "$HERE/netboot.py" conf --mac "$MAC" --iface br0 --addr 10.99.0.2 --user root --private 10.99.0.0/24 >/dev/null
else
	python3 "$HERE/netboot.py" conf --mac "$MAC" --iface br0 --addr 10.99.0.2 --user root >/dev/null
fi
dnsmasq --conf-file="$LAB/netboot/dnsmasq.conf" --keep-in-foreground &
LABD=$!
echo "netlab: mode ${NETLAB_MODE:-A}: lab server 10.99.0.2, $MAC only"
# the imager's HTTP side, as on the real LAN (netboot.py image arms it)
python3 "$HERE/imagesrv.py" --lab "$LAB" --traces "${XHV_TRACES:-$LAB/traces}" --bind 10.99.0.2 --port 8090 > "$OUT/imagesrv.log" 2>&1 &
IMGSRV=$!

# the bystander: a normal DHCP client on the same LAN (busybox-free: dnsmasq's dhcp_release is not a client, so
# use the VM's firmware-free path: a raw discover with python is enough to prove we stay silent)
nsenter -t "$BYST" -n sh -c "ip link set lo up; ip link set vb up"
nsenter -t "$BYST" -n python3 "$HERE/dhcpprobe.py" vb > "$OUT/bystander.log" 2>&1 &

"$QEMU" -name xhv-netlab -machine q35,accel=kvm,sata=off -cpu "$CPU" -m "${MEM:-4G}" -smp "${SMP:-2}" \
	-display none -vga std -nodefaults -no-user-config \
	-chardev "socket,id=ser,path=$OUT/serial.sock,server=on,wait=off,logfile=$OUT/serial.log" -serial chardev:ser \
	${FWARGS[@]} \
	-monitor "unix:$OUT/mon.sock,server=on,wait=off" -netdev tap,id=n0,ifname=tap0,script=no,downscript=no \
	-device "virtio-net-pci,netdev=n0,mac=$MAC${NICROM},bootindex=0" \
	-device qemu-xhci,id=xhci \
	-drive "file=$STICK,format=raw,if=none,id=stick,snapshot=${NETLAB_STICK_SNAPSHOT:-on}" \
	-device "usb-storage,bus=xhci.0,port=1,drive=stick,bootindex=1${NETLAB_STICK_DEV:+,$NETLAB_STICK_DEV}" \
	${NETLAB_SMBIOS:+-smbios "$NETLAB_SMBIOS"} \
	-action reboot=shutdown,shutdown=poweroff ${EXTRA:-} &
QPID=$!
echo "netlab: qemu pid $QPID, serial $OUT/serial.log"
wait $QPID || true
