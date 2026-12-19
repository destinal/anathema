#!/usr/bin/env bash
# setup-wsi.sh darwin|lavapipe DIR: Mesa with VK_EXT_metal_surface over IOSurfaces. darwin: NVK for macOS. lavapipe: the software driver for
# Linux, with the pretend compositor, to test the swapchain with real pixels.
set -euo pipefail
cd "$(dirname "$0")"; . ./env.sh; [ ! -e "$2" ] || { echo "$2 exists"; exit 1; }
C=(-Dplatforms=macos -Dglx=disabled -Degl=disabled -Dgbm=disabled -Dopengl=false -Dgles1=disabled -Dgles2=disabled -Dzstd=disabled
	-Dxmlconfig=disabled -Dexpat=disabled -Dvalgrind=disabled -Dlibunwind=disabled -Dbuild-tests=false -Dvideo-codecs= -Dspirv-tools=disabled -Dtools=)
case $1 in
darwin) export PATH=$PWD/darwin-bin:$PATH BINDGEN_EXTRA_CLANG_ARGS="-isysroot $HOME/m27/sdk/MacOSX.sdk -mmacosx-version-min=13.0"
	meson setup "$2" mesa-darwin --cross-file darwin-x86_64.ini --buildtype=debugoptimized --prefix=/Library/Anathema/Vulkan "${C[@]}" \
		-Dvulkan-drivers=nouveau -Dgallium-drivers= -Dllvm=disabled -Dmesa-clc=system -Dprecomp-compiler=system ;;
lavapipe) meson setup "$2" mesa-darwin --buildtype=debugoptimized "${C[@]}" -Dvulkan-drivers=swrast -Dgallium-drivers=llvmpipe -Dllvm=enabled ;;
esac
