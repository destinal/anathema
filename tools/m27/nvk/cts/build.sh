#!/usr/bin/env bash
# build.sh linux|darwin [JOBS]: the trimmed deqp-vk (trim.patch) without a window system
set -uo pipefail
cd "$(dirname "$0")"; w=$1; j=${2:-4}; X=()
if [ $w = darwin ]; then X=(-DCMAKE_TOOLCHAIN_FILE="$PWD/darwin.cmake"); fi
[ -e build-$w/build.ninja ] || cmake -S src -B build-$w -G Ninja -DDEQP_TARGET=vulkan_headless -DCMAKE_BUILD_TYPE=Release -DCMAKE_C_COMPILER=clang -DCMAKE_CXX_COMPILER=clang++ \
	-DCMAKE_C_FLAGS_RELEASE="-O1 -DNDEBUG" -DCMAKE_CXX_FLAGS_RELEASE="-O1 -DNDEBUG" "${X[@]}" > configure-$w.log 2>&1 || { tail -20 configure-$w.log; exit 1; }
nice -n 15 ninja -C build-$w -j"$j" -k 20 deqp-vk > build-$w.log 2>&1; rc=$?
echo "$w ninja $rc: $(tail -1 build-$w.log | cut -c1-160)"; grep -E 'error:|undefined' build-$w.log | sort | uniq -c | sort -rn | head -20 | cut -c1-220; exit $rc
