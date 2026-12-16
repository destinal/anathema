# Shared settings for the m27 (macOS 27.3 x86_64) pipeline. Sourced by every step; override any of these in the
# environment (or in $WORK/config.local.sh) before running.
P=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)           # this directory
M27T=$(cd "$P/../.." && pwd)                              # tools/m27
REPO=$(cd "$M27T/../.." && pwd)                           # repo root
: "${WORK:=$HOME/m27pipe}"                                  # host work dir (needs ~10 GB)
[ -f "$WORK/config.local.sh" ] && . "$WORK/config.local.sh"
: "${AOT_DIR:=$M27T/aot}"                                  # m27aot crate (in the repo, with the 27.3 runtime fixes)
: "${JOBS:=$(sysctl -n hw.perflevel0.physicalcpu 2>/dev/null || nproc 2>/dev/null || echo 4)}"
: "${M27_USER:=anathema}"                                   # login user created on the target
: "${TAHOE:=}"                                              # Tahoe 26.7.3 installer: .app, InstallAssistant.pkg or SharedSupport.dmg
: "${INSTALL:=host}"                                        # Linux: host = 81+82 (no macOS guest), guest = 60/80 (install helper or your own macOS VM)
if [ "$(uname -s)" = Linux ]; then
	: "${DEB:=local}"                                          # Linux: QEMU runs on this machine (no ssh, no toolbox VM)
	: "${DEBDIR:=$WORK/deb}"                                   # images for QEMU: inst.img, target.qcow2, stick
else
	: "${DEB:=debian-lan}"                                     # ssh host that runs QEMU/KVM
	: "${DEBDIR:=/mnt/MediaLibrary/m27pipe}"                   # its work dir (needs ~70 GB)
fi
: "${DEBM27:=\$HOME/m27}"                                   # its m27 dir (OVMF vars, install helper images)
: "${NAME:=pipe273}"                                        # name of the images made on the QEMU host
: "${KDK_DIR:=$WORK/kdk}"
. "$P/builds.conf"                                          # M27_BUILD (system) and M27_KDK_BUILD (kernel, kexts)
KDK273=$KDK_DIR/k_$M27_KDK_BUILD/kdk_files/System/Library
export WORK AOT_DIR JOBS M27_USER TAHOE DEB DEBDIR NAME KDK_DIR INSTALL
mkdir -p "$WORK"
log() { printf '[%s] %s\n' "$(date +%H:%M:%S)" "$*" >&2; }
die() { log "ERROR: $*"; exit 1; }
# Autologin is for TEST builds only. Default 0: the installed system stops at the login window and the account password
# (in $WORK/credentials/password) is typed there. M27_AUTOLOGIN=1 makes steps 50 and 80/81 build the autologin variant
# (autoLoginUser + /etc/kcpassword, no lock screen after an auto-login): VM test machines and the USB installer test stick.
: "${M27_AUTOLOGIN:=0}"
case $M27_AUTOLOGIN in 0|1) ;; *) die "M27_AUTOLOGIN=$M27_AUTOLOGIN (0 or 1)";; esac
export M27_AUTOLOGIN

# m27aot, as beta1 builds it: Cranelift for program code, clang for the glue, vector registers in memory.
#   AOT_BACKEND=cranelift (default; m27aot built with the cargo feature cranelift) or c (every unit as C through clang,
#     the earlier backend).
#   AOT_GLUE=clang (default) keeps clang for the glue Cranelift's units need (entry stubs, tables, bridges:
#     M27AOT_CL_CGLUE=1): a system whose glue Cranelift wrote itself (AOT_GLUE=cranelift, m27aot's own default) crashed
#     launchd at boot (26C62, 2026-12-16). clang >= 17 is needed either way.
#   AOT_VREGS=memory (default) writes vector registers to cpu_t at once (M27AOT_CL_VMEM=1, m27aot >= 199b1bfa);
#     registers keeps them in Cranelift values (m27aot's own default; not in beta1).
: "${AOT_BACKEND:=cranelift}" "${AOT_GLUE:=clang}" "${AOT_VREGS:=memory}"
case $AOT_BACKEND in
	cranelift) : "${AOT_FEATURES=cranelift}" ;;
	c) : "${AOT_FEATURES=}" ;;
	*) die "AOT_BACKEND=$AOT_BACKEND (cranelift or c)" ;;
esac
case $AOT_GLUE in
	clang) export M27AOT_CL_CGLUE=1 ;;
	cranelift) unset M27AOT_CL_CGLUE ;;
	*) die "AOT_GLUE=$AOT_GLUE (clang or cranelift)" ;;
esac
case $AOT_VREGS in
	memory) export M27AOT_CL_VMEM=1 ;;
	registers) unset M27AOT_CL_VMEM ;;
	*) die "AOT_VREGS=$AOT_VREGS (memory or registers)" ;;
esac
export AOT_BACKEND AOT_GLUE AOT_VREGS AOT_FEATURES
# m27aot_build: m27aot from $AOT_DIR into $WORK/aot-target with $AOT_FEATURES (every step builds it the same way, so
# one step's build is never replaced by another's without the feature); prints its path
m27aot_build() {
	command -v cargo > /dev/null || die "set M27AOT to a built m27aot, or install cargo (rustup, rustc >= 1.75)"
	log "building m27aot ($AOT_DIR${AOT_FEATURES:+, features $AOT_FEATURES})"
	( cd "$AOT_DIR" && CARGO_TARGET_DIR=$WORK/aot-target cargo build --release -q ${AOT_FEATURES:+--features "$AOT_FEATURES"} ) >&2
	echo "$WORK/aot-target/release/m27aot"
}
# aot_rt_check M27AOT RT_OBJS: the prebuilt runtime objects were built from this m27aot's own rt sources (rt.stamp ==
# m27aot --rt-stamp). Objects of older sources lack helpers newer code calls (Cranelift's aot_x_frecpe, aot_x_h2f, ...),
# which only shows as a failed link or a trap much later. Prints the two stamps when they differ; an m27aot without
# its sources (or from before --rt-stamp) cannot say, and is let through with a warning.
aot_rt_check() {
	local want have
	want=$("$1" --rt-stamp 2>/dev/null) || { log "warning: $1 does not know its runtime sources; $2 not checked"; return 0; }
	have=$(tr -d '[:space:]' < "$2/rt.stamp" 2>/dev/null || true)
	[ "$have" = "$want" ] || { echo "rt.stamp ${have:-missing}, m27aot's sources $want"; return 1; }
}
# aot_backend_check M27AOT: it has $AOT_BACKEND (m27aot --backends; one from before that switch answers nothing)
aot_backend_check() {
	"$1" --backends 2>/dev/null | grep -qx "$AOT_BACKEND" \
		|| die "$1 has no $AOT_BACKEND backend (build it with: cargo build --release --features cranelift; or AOT_BACKEND=c)"
}

# A missing line in aot_targets.txt can also mean that 27.3 already has an Intel slice.
bootlog_targets() {
	local extras rel
	[ "${M27_BOOTLOG:-0}" = 1 ] || return 0
	extras=$(python3 -IB "$P/bootlog_tools.py" "$1") || die "bootlog utility check failed"
	while IFS= read -r rel; do
		[ -n "$rel" ] || continue
		grep -Fxq "$rel" "$P/aot_targets.txt" || TARGETS+=("$rel")
	done <<< "$extras"
}

# Step 50 reuses the payload directory. Never carry a diagnostic daemon into an ordinary build.
stage_bootlog() {
	local dir=$1 bin=$WORK/prebuilt/anathema-bootlog
	rm -f "$dir/anathema-bootlog" "$dir/com.anathema.bootlog.plist"
	[ "${M27_BOOTLOG:-0}" = 1 ] || return 0
	# Check MH_MAGIC_64, CPU_TYPE_X86_64 and MH_EXECUTE independent of file(1)'s wording.
	[ -s "$bin" ] && python3 -I -c '
import struct, sys
with open(sys.argv[1], "rb") as f:
    magic, cpu, subtype, kind = struct.unpack("<4I", f.read(16))
sys.exit((magic, cpu, kind) != (0xfeedfacf, 0x01000007, 2))
' "$bin" ||
		die "M27_BOOTLOG=1 needs an Intel macOS executable at $bin"
	cp "$bin" "$dir/anathema-bootlog"
	cp "$P/guest/com.anathema.bootlog.plist" "$dir/"
}
# Step 70 can also run directly, without run.sh's preflight.
require_target_kdk() {
	local kernel=$KDK273/Kernels/kernel
	[ -f "$kernel" ] && [ -s "$kernel" ] || die "missing or empty kernel at $kernel (extract KDK $M27_KDK_BUILD)"
	[ -d "$KDK273/Extensions" ] || die "missing extensions directory at $KDK273/Extensions (extract KDK $M27_KDK_BUILD)"
}
# media_bin: path of anathema-media (ANATHEMA_MEDIA, else the repo build, else PATH; built with cargo when missing)
media_bin() {
	local b=${ANATHEMA_MEDIA:-$REPO/target/release/anathema-media}
	[ -x "$b" ] || b=$(command -v anathema-media || true)
	if [ -z "$b" ]; then
		command -v cargo >/dev/null || die "no anathema-media: set ANATHEMA_MEDIA or install cargo"
		log "building anathema-media"; ( cd "$REPO" && cargo build --release -q -p anathema-media ) >&2
		b=$(cd "$REPO" && cargo metadata --format-version 1 --no-deps | python3 -c "import json,sys; print(json.load(sys.stdin)['target_directory'])")/release/anathema-media
	fi
	[ -x "$b" ] || die "no anathema-media at $b"
	echo "$b"
}
