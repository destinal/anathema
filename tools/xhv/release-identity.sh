#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Shows that the debug features leave the release loader alone: builds anathema-xboot with no features from a base
# commit (default origin/main) and from HEAD, in this same checkout (so paths match), and compares the two .efi
# files twice: as built, and built with panic locations left out (-Zlocation-detail=none, via RUSTC_BOOTSTRAP).
# Lines added to main.rs move later panic sites to other line numbers, so the first comparison may differ in
# those numbers only (and in the PE timestamp lld derives from the debug info); the second must be identical
# apart from that timestamp. Needs a clean tree.
set -euo pipefail
BASE=${1:-origin/main}
cd "$(git rev-parse --show-toplevel)"
[ -z "$(git status --porcelain --untracked-files=no)" ] || { echo "commit or stash first"; exit 1; }
HEAD_REF=$(git symbolic-ref --short -q HEAD || git rev-parse HEAD)
OUT=${OUT:-$(mktemp -d)}
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$OUT/target}
build() { # ref name [rustflags]
	git checkout -q "$1"
	RUSTC_BOOTSTRAP=${3:+1} RUSTFLAGS=${3:-} cargo build -q --release -p anathema-xboot --target x86_64-unknown-uefi
	cp "$CARGO_TARGET_DIR/x86_64-unknown-uefi/release/anathema-xboot.efi" "$OUT/$2.efi"
}
trap 'git checkout -q "$HEAD_REF"' EXIT
build "$BASE" base
build "$HEAD_REF" head
build "$BASE" base-noloc -Zlocation-detail=none
build "$HEAD_REF" head-noloc -Zlocation-detail=none
sha256sum "$OUT"/*.efi
python3 - "$OUT" <<'PY'
import struct, sys
o = sys.argv[1]
def ts_offsets(d):
    pe = struct.unpack_from("<I", d, 0x3c)[0]
    offs = set(range(pe + 8, pe + 12))
    opt = pe + 24
    rva, size = struct.unpack_from("<II", d, opt + 112 + 6 * 8)  # data directory 6: debug
    nsec, optsz = struct.unpack_from("<H", d, pe + 6)[0], struct.unpack_from("<H", d, pe + 20)[0]
    for i in range(nsec):
        sh = pe + 24 + optsz + 40 * i
        va, raw = struct.unpack_from("<I", d, sh + 12)[0], struct.unpack_from("<I", d, sh + 20)[0]
        vs = struct.unpack_from("<I", d, sh + 8)[0]
        if va <= rva < va + vs:
            for e in range(size // 28):
                f = raw + rva - va + 28 * e + 4
                offs |= set(range(f, f + 4))
    return offs
def diff(a, b):
    x, y = open(f"{o}/{a}.efi", "rb").read(), open(f"{o}/{b}.efi", "rb").read()
    if len(x) != len(y):
        return None, None
    d = [i for i in range(len(x)) if x[i] != y[i]]
    ts = ts_offsets(x)
    return len(d), len([i for i in d if i not in ts])
n, _ = diff("base", "head")
m, rest = diff("base-noloc", "head-noloc")
print(f"as built: {n} bytes differ (panic-location line numbers, timestamps)")
print(f"without panic locations: {m} bytes differ, {rest} of them outside the timestamp fields")
sys.exit(0 if rest == 0 else 1)
PY
