#!/bin/bash
# Every host test of our kexts, with the address and undefined behaviour sanitizers. No kernel headers, no Apple
# files. A sanitizer finding fails the run.
#   tools/ci/kext-host-tests.sh      (CXX, CC: the compilers, default clang++ and cc)
# GitHub runs it in parts side by side (ci.yml), each given PART: rest (all but AnathemaWiFi), wifi-tests (AnathemaWiFi without its lists of
# planted faults), wifi-2of5 (the second fifth of those lists). Without PART: all of it. PARTS_LOG: see kext_parts_check.py.
set -euo pipefail
K=$(cd "$(dirname "$0")/../m27/kext" && pwd)
[ -f "$K/README.md" ] || { echo "The drivers are missing (tools/m27/kext is empty). Run: git submodule update --init" >&2; exit 1; }
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
CXX=${CXX:-clang++}
SAN="-fsanitize=address,undefined -fno-sanitize-recover=all -g"
export UBSAN_OPTIONS=print_stacktrace=1
PART=${PART:-all}
case $PART in all | rest) wifi= ;; wifi-tests) wifi=tests ;; wifi-[0-9]*of[0-9]*) wifi=${PART#wifi-}; wifi=${wifi/of/\/} ;;
	*) echo "PART=$PART: rest, wifi-tests or wifi-KofN" >&2; exit 1 ;; esac

# one file, one program: folder, source, more compiler flags
one() {
  echo "== $1/$2"
  # started in its folder too: AnathemaAccel's reads the Info.plist beside it
  (cd "$K/$1" && $CXX -std=gnu++17 -Wall -Wextra -Werror "${@:3}" -pthread $SAN -o "$T/t" "$2" && "$T/t")
}

wifi_suite() {
  echo "== AnathemaWiFi/test/run.sh"
  PART=$wifi bash "$K/AnathemaWiFi/test/run.sh"
}
# a wifi part is that and nothing else
case $PART in wifi-*) wifi_suite; echo "kext host tests, $PART: passed"; exit 0 ;; esac
[ -z "${PARTS_LOG:-}" ] || [ "$PART" != rest ] || echo "part rest" >> "$PARTS_LOG"

# the two copies of the display pipe's contract (AnathemaFB is built from its folder alone)
cmp "$K/AnathemaAccel/AnaScanout.h" "$K/AnathemaFB/AnaScanout.h"

one AnathemaPS2 test.cpp
# the new drivers' off switch (boot argument anx_off)
one shared tests/anx_off_test.cpp
one AnathemaFB test.cpp
one AnathemaFB busymarks_test.cpp
one AnathemaFB guest_account_test.cpp
one AnathemaAccel test.cpp '-DANA_METAL_MARK="0123456789abcdef"'
bash "$K/../metal/tests/mark.sh"
bash "$K/../metal/tests/sdk_default.sh"
"${CC:-cc}" -I"$K/../metal/runtime" -o "$T/t" "$K/../metal/tests/filmpolicy.c" && "$T/t"
"${CXX:-c++}" -std=c++17 -Wall -Wextra -Werror -I"$K/../metal/runtime" -o "$T/t" "$K/../metal/tests/twinkeep.cpp" && "$T/t"
"${CXX:-c++}" -std=c++17 -Wall -Wextra -Werror -I"$K/../metal/runtime" -o "$T/t" "$K/../metal/tests/surfacetally.cpp" && "$T/t"
one AnathemaAMDGPIO test.cpp
one AnathemaCPPC test.cpp
echo "== AnathemaIntelSpeed"; bash "$K/AnathemaIntelSpeed/test_driver.sh"; python3 "$K/AnathemaIntelSpeed/test_mutants.py"
one AnathemaVMD test.cpp
# these also take each rule out once and want it noticed; test_ring.py runs test_order.cpp and test_ring.cpp
for t in test_leave test_ring; do echo "== AnathemaVMD/$t.py"; python3 "$K/AnathemaVMD/$t.py"; done
one AnathemaRAID test.cpp
one AnathemaI2CHID test.cpp -Wno-missing-field-initializers
one AnathemaPlatform test.cpp
one AnathemaUSBConsole test.cpp
one AnathemaACPIPlatform tests/ranges_test.cpp
one AnathemaACPIPlatform tests/gpu_name_test.cpp
one AnathemaACPIPlatform tests/irq_test.cpp
one AnathemaACPIPlatform tests/capabilities_test.cpp
one AnathemaACPIPlatform tests/ports_test.cpp
one AnathemaACPIPlatform tests/rootread_test.cpp
one AnathemaACPIPlatform tests/identity_test.cpp

echo "== AnathemaACPIPlatform/ssealign/tests/run.sh"
bash "$K/AnathemaACPIPlatform/ssealign/tests/run.sh" 5000 30
echo "== AnathemaDriveGuard/tests/run.sh"
bash "$K/AnathemaDriveGuard/tests/run.sh"
echo "== AnathemaUSBTrackpad/test.sh"
CC=clang CXX=clang++ bash "$K/AnathemaUSBTrackpad/test.sh"
echo "== AnathemaAMFI/tests/run.sh"
ANX_SANITIZE=1 bash "$K/AnathemaAMFI/tests/run.sh"
echo "== AnathemaSandbox/tests/run.sh"
ANX_SANITIZE=1 bash "$K/AnathemaSandbox/tests/run.sh"
echo "== AnathemaHDA/test/run.sh"
# clang: gcc does not take a cast as a case label, which OpenBSD's azalia has
CC=clang bash "$K/AnathemaHDA/test/run.sh" >/dev/null
echo "ok"
[ "$PART" != rest ] || echo "NOT RUN here: AnathemaWiFi/test/run.sh (the wifi parts)"
[ "$PART" = rest ] || wifi_suite
echo "== AnathemaUSB1/tests/run.sh"
LIMIT=600 bash "$K/AnathemaUSB1/tests/run.sh"
echo "== AnathemaUSB2/tests/run.sh"
bash "$K/AnathemaUSB2/tests/run.sh"
echo "== AnathemaPVSCSI/tests/run.sh"
bash "$K/AnathemaPVSCSI/tests/run.sh" quick
echo "== AnathemaBTFirmware/test/run.sh"
CC=clang bash "$K/AnathemaBTFirmware/test/run.sh"
echo "== shared/tests/run.sh"
CC=clang bash "$K/shared/tests/run.sh"
echo "== tests/lets-go.sh"
bash "$K/tests/lets-go.sh"
echo "all kext host tests passed"
