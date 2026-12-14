#!/bin/sh
# Builds nocry-adbd for macOS on x86_64 (the Anathema guest), on Linux, with zig's C compiler
# and the macOS headers and libSystem stubs zig carries: no SDK, nothing fetched.
#
#   build.sh OUTDIR          (or WORK=OUTDIR build.sh)   ->  OUTDIR/nocry-adbd
#
# Nothing is written into the source tree.  MACOS_MIN (11.0) is the oldest macOS the binary
# claims to run on: old enough to try it on a real Intel Mac, and it only needs libSystem.
# M27AOT=/path/to/m27aot signs it ad hoc (below).  CFLAGS and DEFAULT_ARGS are as in the Makefile, e.g.
#   DEFAULT_ARGS="--tty /dev/cu.serial2" build.sh OUTDIR
# The Linux build, and the tests, are the Makefile's: make O=OUTDIR check
set -eu

here=$(cd "$(dirname "$0")" && pwd)
out=${1:-${WORK:-}}
if [ -z "$out" ]; then
    echo "usage: build.sh OUTDIR   (or WORK=OUTDIR build.sh)" >&2
    exit 2
fi
case "$out" in
/*) ;;
*) out=$PWD/$out ;;
esac
case "$out/" in
"$here"/*)
    echo "build.sh: $out is inside the source tree; give a directory outside it" >&2
    exit 2
    ;;
esac
mkdir -p "$out"
command -v zig >/dev/null || { echo "build.sh: zig is not installed" >&2; exit 1; }

# zig keeps what it compiled of its own runtime in a cache; not in the source tree either
export ZIG_LOCAL_CACHE_DIR="$out/.zig-cache"

zig cc -target "x86_64-macos.${MACOS_MIN:-11.0}" \
    -std=c11 -Wall -Wextra -Wshadow -Wstrict-prototypes -Wmissing-prototypes \
    ${CFLAGS:--O2} ${DEFAULT_ARGS:+"-DDEFAULT_ARGS=\"$DEFAULT_ARGS\""} \
    -o "$out/nocry-adbd" "$here"/src/*.c

# zig's linker signs nothing for x86_64.  Where the guest wants a signature, the project's own
# signer gives an ad hoc one: M27AOT=/path/to/m27aot (tools/m27/aot) build.sh OUTDIR
if [ -n "${M27AOT:-}" ]; then
    "$M27AOT" --sign "$out/nocry-adbd" --ident nocry-adbd
fi

echo "built $out/nocry-adbd"
# what it is and what it needs, for the log: an x86_64 Mach-O that loads libSystem and no more
if command -v llvm-objdump >/dev/null; then
    llvm-objdump --macho --private-headers "$out/nocry-adbd" |
        awk '/^ *cmd LC_(LOAD_DYLIB|CODE_SIGNATURE|BUILD_VERSION)/ { c = $2 }
             c == "LC_LOAD_DYLIB" && $1 == "name" { print "  needs " $2; c = "" }
             c == "LC_BUILD_VERSION" && $1 == "minos" { print "  for macOS " $2 " and later"; c = "" }
             c == "LC_CODE_SIGNATURE" && $1 == "datasize" { print "  code signature: " $2 " bytes"; sig = 1; c = "" }
             END { if (!sig) print "  code signature: none" }'
fi
