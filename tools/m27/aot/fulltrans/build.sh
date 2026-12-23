#!/bin/bash
# build.sh SRC OUT [JOBS]   m27aot (cranelift) and its runtime objects from the anathema tree SRC -> OUT/{m27aot,rt,build.log}
# Uses the repo's pinned Rust (rust-toolchain.toml, else FT_RUST); FT_LIBCXX = the libc++ headers (rt/sdkfree/fetch-libcxx.sh).
# (not needed on a Mac: the runtime is built with its SDK there). CARGO_TARGET_DIR may be shared between commits.
set -euo pipefail
[ $# -ge 2 ] || { sed -n 2,4p "$0"; exit 64; }
src=$1 out=$2 jobs=${3:-4}
mkdir -p "$out"
cd "$src/tools/m27/aot"
[ -z "${FT_RUST:-}" ] || export RUSTUP_TOOLCHAIN=$FT_RUST
target=${CARGO_TARGET_DIR:-$PWD/target}
# with a shared CARGO_TARGET_DIR cargo tells two trees apart by file times only, and `git archive` gives old ones
find src Cargo.toml $(ls build.rs 2>/dev/null) -type f -exec touch {} +   # older commits have no build.rs
rustc --version > "$out/build.log"
nice -n 39 cargo build -j"$jobs" --release --features cranelift >> "$out/build.log" 2>&1 || { tail -30 "$out/build.log"; exit 1; }
cp "$target/release/m27aot" "$out/m27aot"
grep -aqF "$PWD" "$out/m27aot" || { echo "$out/m27aot was not built from $PWD"; exit 1; }
[ -z "${FT_LIBCXX:-}" ] || export M27AOT_LIBCXX_INC=$FT_LIBCXX
nice -n 39 "$out/m27aot" --build-rt "$out/rt" ${FT_LIBCXX:+--sdkfree} >> "$out/build.log" 2>&1 || { tail -30 "$out/build.log"; exit 1; }
ls "$out/rt/"*.o | wc -l
