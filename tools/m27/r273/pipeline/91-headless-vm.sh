#!/bin/bash
# Step 91 (opt-in, Linux host): the headless VM, reached with adb over a VirtIO console, so it answers whatever the
# network does (by default the VM has no network at all).
#   91-headless-vm.sh start    boot $DEBDIR/$NAME.stick.img + $DEBDIR/$NAME.target.qcow2 in the background (the
#                              target is snapshot=on: every start is a fresh boot) and return once adb answers
#   91-headless-vm.sh stop     power it off and stop the bridge
#   91-headless-vm.sh status
# Then: adb -s 127.0.0.1:$ADB_PORT shell (push, pull, ... as usual).
#
# The images come from the usual steps with M27_HEADLESS=1: 70-stick-portable.sh (IOSerialFamily and AppleVirtIO) and
# 81-install-host.sh + 82-disk-host.sh with ADBD=<nocry-adbd, from tools/m27/adbd/build.sh> ADBD_ON=/dev/cu.adb
# (the guest's launchd keeps nocry-adbd on that line).
# QEMU: q35 with its SATA controller off and the target on NVMe (Apple's AHCI driver waits ~45 s on q35's empty
# ports); a virtio-serial-pci with one virtconsole port named adb, which Apple's AppleVirtIOConsole publishes as
# /dev/cu.adb, on $RUN/adb.sock (about 29 MB/s in and 19 MB/s out with adb push and pull); COM1, the kernel's
# console, into $RUN/serial.log. On the host, tools/m27/adbd/adb-serial-bridge.py holds $RUN/adb.sock and serves it
# on 127.0.0.1:$ADB_PORT; it follows guest resets (QMP) and picks up a daemon still in a session.
# The VirtIO device is the legacy one without MSI-X (disable-modern=on, vectors=0), for two reasons seen on 27.3:
#   - a modern device's vendor capabilities are linked from the highest offset down, and AppleVirtIOPCITransport's
#     walk over them (IOPCIDevice::extendedFindPCICapability, whose cache answers "the next one above" while its
#     fallback follows the list) then goes round between two of them for ever: the transport never starts;
#   - with MSI-X, AppleVirtIOConsole reads the legacy device configuration four bytes too early, takes 0 as the
#     number of ports, allocates none, and the kernel panics in AppleVirtIORingBuffer::reset when the line is opened.
# NO AUTHENTICATION: whoever reaches 127.0.0.1:$ADB_PORT or $RUN/adb.sock is root in the guest.
# Settings: SMP (4), MEM (6G), CPU (Haswell-noTSX,stepping=3), ADB_PORT (6555; adb's emulator scan takes 5555-5585),
#   NET=1 (QEMU user networking on an e1000e, HOSTFWD=tcp:127.0.0.1:H-:G forwards a port), RUN ($DEBDIR/$NAME-headless),
#   WAIT (300 s for adb to answer), BRIDGE (the bridge script), OVMF_CODE / OVMF_VARS (as for debian/vm.sh).
# VIRTIO=1: modern VirtIO all round instead of the above: the console as a modern device, the target on
#   virtio-blk-pci, a virtio-net-pci on QEMU user networking and a virtio-sound-pci (AUDIODEV, default none; e.g.
#   pipewire). It needs a QEMU with PCI capabilities linked in ascending order, which stock QEMU does not do (the
#   first reason above): tools/qemu/ax200/build.sh builds one, pass it as QEMU=. The guest's adb tcp port 5555 (an
#   image of 92-vm-images.sh listens there) is forwarded to 127.0.0.1:$ADB_TCP_PORT (ADB_PORT + 1): adb over
#   Ethernet next to adb over the console.
# SHARE=<host folder>: that folder in the guest over virtio-fs (Apple's AppleVirtIOFS, in AppleVirtIO, and the
#   tree's own mount_virtiofs), mounted at SHARE_AT (/Volumes/host) once adb answers. virtiofsd (VIRTIOFSD, found
#   in /usr/lib or /usr/libexec) runs as you, unprivileged: every file the guest makes is yours on the host, and
#   the guest sees your files as uid 501, gid 20 (staff); xattrs are kept as user.macos.<name> on the host (Linux
#   allows no other names, and none on symlinks, which cp then warns about). Guest RAM becomes a shared memfd,
#   which vhost-user needs. vhost-user-fs-pci is a modern device, so this needs the same QEMU as VIRTIO=1.
# VSOCK=1: a vhost-vsock-pci (Apple's AppleVirtIOSocket, in AppleVirtIO) with guest CID VSOCK_CID (default
#   ADB_PORT; a CID has to be unique on the host): AF_VSOCK sockets between host and guest with no network, the
#   host as CID 2. Needs /dev/vhost-vsock, and the guest's net.vsock.recvspace at 256 KiB (anathema-bootfix does
#   it): with 512, a host-to-guest stream from a Linux socket with the default buffer stops at 256 KiB. A modern
#   device, so the same QEMU as VIRTIO=1.
# DESKTOP=1: a window (DISPLAY_MODE, default gtk) with a USB keyboard and tablet, for an image with the GUI on.
#   INPUT=virtio: virtio-keyboard-pci and virtio-tablet-pci instead (Apple's AppleVirtIOInput); INPUT=virtio-mouse
#   adds a relative virtio-mouse-pci too. Modern devices, so the same QEMU as VIRTIO=1.
# GPU=virtio: a virtio-vga (GPU_OUTPUTS displays, default 1) instead of the standard VGA, for AnathemaFB's virtio-gpu
#   backend (a stick with M27_FB=1). The firmware and the boot console still use its VGA side.
#   GPU_RES=WxH: the size the displays start at (QEMU's virtio-gpu xres/yres; default 640x480 until a driver sets one).
#   Blob resources are on (GPU_BLOB=0 turns them off): the host shows guest memory with no copy per frame. They
#   need /dev/udmabuf (read/write for you) and put guest RAM in a memfd backend, as SHARE does.
# ALLOW_OTHER_VMS=1: start although another QEMU runs (your own machine, not a shared test box).
set -euo pipefail
. "$(dirname "$0")/config.sh"
RUN=${RUN:-$DEBDIR/$NAME-headless}; ADB_PORT=${ADB_PORT:-6555}; ADB=127.0.0.1:$ADB_PORT
ADB_TCP_PORT=${ADB_TCP_PORT:-$((ADB_PORT + 1))}
BRIDGE=${BRIDGE:-$M27T/adbd/adb-serial-bridge.py}
STICK=$DEBDIR/$NAME.stick.img; TARGET=$DEBDIR/$NAME.target.qcow2

alive() { [ -f "$RUN/$1.pid" ] && kill -0 "$(cat "$RUN/$1.pid")" 2>/dev/null; }

# qmp COMMAND: run one QMP command on $RUN/qmp.sock; prints query-status's status, nothing for others
qmp() {
	python3 -I - "$RUN/qmp.sock" "$1" <<'EOF'
import json, socket, sys
s = socket.socket(socket.AF_UNIX); s.settimeout(5); s.connect(sys.argv[1]); f = s.makefile('rw')
f.readline()
for c in ('qmp_capabilities', sys.argv[2]):
    f.write(json.dumps({'execute': c}) + '\n'); f.flush()
    while True:
        r = json.loads(f.readline())
        if 'return' in r or 'error' in r: break
if c == 'query-status': print(r.get('return', {}).get('status', ''))
EOF
}

stop() {
	adb disconnect "$ADB" >/dev/null 2>&1 || true
	if alive bridge; then kill "$(cat "$RUN/bridge.pid")"; fi
	if alive qemu; then
		qmp quit 2>/dev/null || kill "$(cat "$RUN/qemu.pid")"
		for _ in $(seq 20); do alive qemu || break; sleep 0.5; done
		alive qemu && kill -9 "$(cat "$RUN/qemu.pid")"
	fi
	if alive virtiofsd; then kill "$(cat "$RUN/virtiofsd.pid")"; fi
	rm -f "$RUN/qemu.pid" "$RUN/bridge.pid" "$RUN/virtiofsd.pid"
	log "headless VM stopped"
}

start() {
	command -v adb >/dev/null || die "adb is not installed (Debian: android-tools-adb, Arch: android-tools)"
	[ -f "$STICK" ] || { [ -f "$WORK/stick/stick.img" ] && cp "$WORK/stick/stick.img" "$STICK"; } || die "no $STICK (70-stick-portable.sh with M27_HEADLESS=1)"
	[ -f "$TARGET" ] || die "no $TARGET (81-install-host.sh + 82-disk-host.sh with M27_HEADLESS=1 ADBD=... ADBD_ON=...)"
	[ -f "$BRIDGE" ] || die "no bridge at $BRIDGE (BRIDGE=path/to/adb-serial-bridge.py)"
	alive qemu && die "already running (91-headless-vm.sh stop)"
	# one VM at a time on a shared machine; any path (a self-built qemu too)
	if [ "${ALLOW_OTHER_VMS:-0}" != 1 ] && pgrep -f '^(\S*/)?qemu-system-x86_64 ' >/dev/null; then
		pgrep -af '^(\S*/)?qemu-system-x86_64 ' | cut -c1-120; die "another VM is running (ALLOW_OTHER_VMS=1 on a machine of your own)"
	fi
	if ss -ltn 2>/dev/null | grep -q "127.0.0.1:$ADB_PORT "; then die "127.0.0.1:$ADB_PORT is taken (ADB_PORT=...)"; fi
	OVMF_CODE=${OVMF_CODE:-/usr/share/OVMF/OVMF_CODE_4M.fd}; OVMF_VARS=${OVMF_VARS:-/usr/share/OVMF/OVMF_VARS_4M.fd}
	[ -f "$OVMF_CODE" ] || { OVMF_CODE=/usr/share/edk2/x64/OVMF_CODE.4m.fd; OVMF_VARS=/usr/share/edk2/x64/OVMF_VARS.4m.fd; }
	[ -f "$OVMF_CODE" ] || die "no OVMF firmware (OVMF_CODE=..., OVMF_VARS=...)"
	mkdir -p "$RUN"; rm -f "$RUN"/*.sock "$RUN/serial.log"
	cp "$OVMF_VARS" "$RUN/vars.fd"
	NETARGS=(-nic none)
	[ "${NET:-0}" = 1 ] && NETARGS=(-netdev "user,id=n0${HOSTFWD:+,hostfwd=$HOSTFWD}" -device e1000e,netdev=n0)
	EXTRA=()
	case "${GPU:-std}" in
	std) GPUARGS=(-vga std) ;;
	virtio)
		GPUARGS=(-vga none -device "virtio-vga,id=vgpu,max_outputs=${GPU_OUTPUTS:-1}${GPU_RES:+,xres=${GPU_RES%x*},yres=${GPU_RES#*x}}$([ "${GPU_BLOB:-1}" = 1 ] && echo ,blob=true)")
		if [ "${GPU_BLOB:-1}" = 1 ]; then
			[ -r /dev/udmabuf ] && [ -w /dev/udmabuf ] || die "GPU blob resources need read/write access to /dev/udmabuf (or GPU_BLOB=0)"
			MEMFD=1
		fi ;;
	*) die "GPU must be std or virtio, not '$GPU'" ;;
	esac
	# pvpanic: Apple's ApplePVPanic (in a headless stick) reports a kernel panic to QEMU, which then pauses the guest
	# (PANIC_ACTION, see qemu -action help) and answers query-status with guest-panicked. events=1: the driver sends
	# "crash loaded" instead whenever the device offers it (QEMU's default), and QEMU only logs that one.
	[ "${PVPANIC:-1}" = 1 ] && EXTRA+=(-device pvpanic,events=1 -action "panic=${PANIC_ACTION:-pause}")
	if [ "${VIRTIO:-0}" = 1 ]; then
		if ss -ltn 2>/dev/null | grep -q "127.0.0.1:$ADB_TCP_PORT "; then die "127.0.0.1:$ADB_TCP_PORT is taken (ADB_TCP_PORT=...)"; fi
		VSER_OPTS=${VSER_OPTS-}; TARGET_DEV=${TARGET_DEV:-virtio-blk-pci}
		NETARGS=(-nic none -netdev "user,id=n0,hostfwd=tcp:127.0.0.1:$ADB_TCP_PORT-:5555${HOSTFWD:+,hostfwd=$HOSTFWD}" -device virtio-net-pci,netdev=n0)
		EXTRA+=(-audiodev "${AUDIODEV:-none},id=a0" -device virtio-sound-pci,audiodev=a0)
	fi
	if [ "${DESKTOP:-0}" = 1 ]; then
		DISPLAY_MODE=${DISPLAY_MODE:-gtk}
		case "${INPUT:-usb}" in
		usb) EXTRA+=(-device usb-kbd,bus=xhci.0,port=3 -device usb-tablet,bus=xhci.0,port=4) ;;
		virtio) EXTRA+=(-device virtio-keyboard-pci,id=vkbd -device virtio-tablet-pci,id=vtab) ;;
		# the mouse before the tablet: QEMU sends the host pointer to the device added last, and the tablet needs no grab
		virtio-mouse) EXTRA+=(-device virtio-keyboard-pci,id=vkbd -device virtio-mouse-pci,id=vmouse -device virtio-tablet-pci,id=vtab) ;;
		*) die "INPUT must be usb, virtio or virtio-mouse, not '$INPUT'" ;;
		esac
	fi
	if [ -n "${SHARE:-}" ]; then
		[ -d "$SHARE" ] || die "SHARE=$SHARE is not a folder"
		if [ -z "${VIRTIOFSD:-}" ]; then
			for VIRTIOFSD in "$(command -v virtiofsd || true)" /usr/lib/virtiofsd /usr/libexec/virtiofsd; do
				[ -x "$VIRTIOFSD" ] && break
			done
		fi
		[ -x "$VIRTIOFSD" ] || die "no virtiofsd (Debian and Arch: package virtiofsd; or VIRTIOFSD=...)"
		# squash: virtiofsd cannot take other uids without privileges; map: Linux xattrs need a namespace
		setsid nohup "$VIRTIOFSD" --socket-path="$RUN/virtiofs.sock" --shared-dir="$SHARE" --sandbox none --cache auto \
			--xattr --xattrmap ':map::user.macos.:' \
			--translate-uid "squash-guest:0:$(id -u):4294967295" --translate-gid "squash-guest:0:$(id -g):4294967295" \
			--translate-uid squash-host:0:501:4294967295 --translate-gid squash-host:0:20:4294967295 \
			> "$RUN/virtiofsd.log" 2>&1 < /dev/null &
		echo $! > "$RUN/virtiofsd.pid"
		for _ in $(seq 20); do [ -S "$RUN/virtiofs.sock" ] && break; sleep 0.25; done
		[ -S "$RUN/virtiofs.sock" ] || { cat "$RUN/virtiofsd.log" >&2; die "virtiofsd did not start"; }
		MEMFD=1
		EXTRA+=(-chardev "socket,id=vfs,path=$RUN/virtiofs.sock" -device "vhost-user-fs-pci,chardev=vfs,tag=${SHARE_TAG:-host}")
	fi
	# guest RAM in a shared memfd: vhost-user (SHARE) maps it, and virtio-gpu blobs reach it through udmabuf
	[ "${MEMFD:-0}" = 1 ] && EXTRA+=(-object "memory-backend-memfd,id=mem,size=${MEM:-6G},share=on" -machine memory-backend=mem)
	# VDAGENT=1: QEMU's built-in agent channel (a QEMU built with spice-protocol) as virtio-serial port
	# com.redhat.spice.0 (/dev/cu.com.redhat.spice.0 in the guest), mouse included: the host pointer goes to
	# tools/m27/vdagent/anathema-vdagent with the display it is over, so every display can be pointed at
	[ "${VDAGENT:-0}" = 1 ] && EXTRA+=(-chardev qemu-vdagent,id=vda,mouse=on,clipboard=on
		-device virtserialport,bus=vser.0,chardev=vda,name=com.redhat.spice.0)
	if [ "${VSOCK:-0}" = 1 ]; then
		[ -w /dev/vhost-vsock ] || die "no write access to /dev/vhost-vsock (modprobe vhost_vsock)"
		EXTRA+=(-device "vhost-vsock-pci,guest-cid=${VSOCK_CID:-$ADB_PORT}")
	fi
	# shellcheck disable=SC2086  # QEMU_EXTRA is a list of arguments
	"${QEMU:-qemu-system-x86_64}" -name "m27headless-$NAME" -machine q35,accel=kvm,sata=off -cpu "${CPU:-Haswell-noTSX,stepping=3}" \
		-m "${MEM:-6G}" -smp "${SMP:-4}" "${GPUARGS[@]}" -display "${DISPLAY_MODE:-none}" -daemonize -pidfile "$RUN/qemu.pid" \
		-qmp "unix:$RUN/qmp.sock,server=on,wait=off" -qmp "unix:$RUN/qmp-bridge.sock,server=on,wait=off" \
		-serial "file:$RUN/serial.log" \
		-device "virtio-serial-pci,id=vser${VSER_OPTS-,disable-modern=on,disable-legacy=off,vectors=0}" \
		-chardev "socket,id=adb,path=$RUN/adb.sock,server=on,wait=off" -device virtconsole,bus=vser.0,chardev=adb,name=adb \
		-drive "if=pflash,format=raw,readonly=on,file=$OVMF_CODE" -drive "if=pflash,format=raw,file=$RUN/vars.fd" \
		-device qemu-xhci,id=xhci \
		-drive "file=$STICK,format=raw,if=none,id=stick,snapshot=on" -device usb-storage,bus=xhci.0,port=1,drive=stick,bootindex=0 \
		-drive "file=$TARGET,format=qcow2,if=none,id=target,snapshot=${SNAPSHOT:-on}" -device "${TARGET_DEV:-nvme,serial=m27headless},drive=target" \
		"${NETARGS[@]}" "${EXTRA[@]}" ${QEMU_EXTRA:-} 2> "$RUN/qemu.err" || { cat "$RUN/qemu.err" >&2; die "QEMU did not start"; }
	T0=$(date +%s)
	setsid nohup python3 -I "$BRIDGE" -p "$ADB_PORT" --qmp "unix:$RUN/qmp-bridge.sock" --probe-silent 5 \
		"unix:$RUN/adb.sock" > "$RUN/bridge.log" 2>&1 < /dev/null &
	echo $! > "$RUN/bridge.pid"
	log "booting (QEMU pid $(cat "$RUN/qemu.pid"), kernel console in $RUN/serial.log); waiting for adb on $ADB"
	adb disconnect "$ADB" >/dev/null 2>&1 || true
	while :; do
		alive qemu || { tail -5 "$RUN/serial.log" >&2; die "QEMU exited (see $RUN/serial.log)"; }
		[ "$(qmp query-status 2>/dev/null)" = guest-panicked ] && die "the guest panicked (pvpanic; QEMU is paused for a look, then 91-headless-vm.sh stop; $RUN/serial.log)"
		grep -a -q 'panic(' "$RUN/serial.log" 2>/dev/null && { stop; die "the guest panicked (see $RUN/serial.log)"; }
		if [ $(( $(date +%s) - T0 )) -ge "${WAIT:-300}" ]; then die "no adb after ${WAIT:-300} s (bridge: $RUN/bridge.log)"; fi
		if grep -q 'connected: device::' "$RUN/bridge.log" 2>/dev/null; then
			adb connect "$ADB" >/dev/null 2>&1 || true
			timeout 20 adb -s "$ADB" shell true >/dev/null 2>&1 && break
		fi
		sleep 2
	done
	log "up in $(( $(date +%s) - T0 )) s: adb -s $ADB shell"
	if [ -n "${SHARE:-}" ]; then
		SHARE_AT=${SHARE_AT:-/Volumes/${SHARE_TAG:-host}}
		if adb -s "$ADB" shell "mkdir -p '$SHARE_AT' && mount_virtiofs '${SHARE_TAG:-host}' '$SHARE_AT'"; then
			log "$SHARE is at $SHARE_AT in the guest"
		else log "mount_virtiofs failed (virtiofsd: $RUN/virtiofsd.log)"; fi
	fi
	[ "${VSOCK:-0}" != 1 ] || log "vsock: the guest is CID ${VSOCK_CID:-$ADB_PORT}, the host CID 2"
	[ "${VIRTIO:-0}" != 1 ] || log "adb over Ethernet, once the guest has its address: adb connect 127.0.0.1:$ADB_TCP_PORT"
}

case "${1:-}" in
	start) start ;;
	stop) stop ;;
	status)
		if alive qemu && [ "$(qmp query-status 2>/dev/null)" = guest-panicked ]; then echo "guest PANICKED (QEMU pid $(cat "$RUN/qemu.pid") paused; $RUN/serial.log)"
		elif alive qemu; then echo "running: QEMU pid $(cat "$RUN/qemu.pid"), bridge $(alive bridge && echo up || echo DOWN) on $ADB"
		else echo "not running"; fi ;;
	*) echo "usage: $0 start|stop|status" >&2; exit 2 ;;
esac
