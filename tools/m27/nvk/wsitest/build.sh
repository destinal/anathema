#!/usr/bin/env bash
# build.sh DIR: the tests of VK_EXT_metal_surface over IOSurfaces into DIR. MESA is the patched source.
#   presentertest   the part that paces and reuses surfaces, on Linux against a pretend compositor; -tsan, -asan: the same under those checkers
#   fakelayer       DRIVER layer --out DIR: nvkwork's swapchain test on that compositor (a driver from setup-wsi.sh lavapipe)
#   layertest       for macOS, in the session at the screen: what Core Animation does with foreign surfaces, and the engine in a window
set -euo pipefail
O=$(realpath -m "$1"); cd "$(dirname "$0")"; M=$(realpath "${MESA:-../mesa-darwin}"); S=$M/src/vulkan/wsi; mkdir "$O"
F=(-O1 -g -Wall -Wextra -Wno-unused-parameter -Wno-missing-field-initializers "-I$M/include" "-I$S"); P=(presentertest.c "$S/wsi_iosurface_presenter.c" "$S/wsi_iosurface_layer_fake.c" -lpthread)
clang "${F[@]}" -o "$O/presentertest" "${P[@]}"; clang "${F[@]}" -fsanitize=thread -o "$O/presentertest-tsan" "${P[@]}"; clang "${F[@]}" -fsanitize=address,undefined -o "$O/presentertest-asan" "${P[@]}"
clang "${F[@]}" -Dmain=nvkwork_main -c -o "$O/nvkwork.o" ../work/nvkwork.c; clang "${F[@]}" -rdynamic -o "$O/fakelayer" fakelayer.c "$O/nvkwork.o" -ldl
clang -target x86_64-apple-macos13 -isysroot "${SDK:-$HOME/m27/sdk/MacOSX.sdk}" -fuse-ld=lld -Wl,-adhoc_codesign "${F[@]}" -o "$O/layertest" layertest.m "$S/wsi_iosurface_presenter.c" "$S/wsi_iosurface_layer.m" \
	-framework AppKit -framework QuartzCore -framework IOSurface -framework CoreGraphics -framework CoreVideo
