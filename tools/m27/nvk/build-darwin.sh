#!/usr/bin/env bash
# build-darwin.sh [JOBS] [ninja arguments]: builds nvk/darwin (after setup-darwin.sh), log in build-TIME.log
cd "$(dirname "$0")"; . ./env.sh; export PATH=$PWD/darwin-bin:$PATH
export BINDGEN_EXTRA_CLANG_ARGS="-isysroot $HOME/m27/sdk/MacOSX.sdk -mmacosx-version-min=13.0"
L=build-$(date +%H%M%S).log; echo "$L" > build.latest; nice -n 15 ninja -C darwin -j"${1:-6}" -k 0 "${@:2}" > "$L" 2>&1; rc=$?
echo "ninja $rc ($L)"; grep -E '^FAILED' "$L" | cut -c1-200; grep -E 'error:|error\[|Undefined|undefined|>>> ref' "$L" | cut -c1-210 | sort | uniq -c | sort -rn | head -45; exit $rc
