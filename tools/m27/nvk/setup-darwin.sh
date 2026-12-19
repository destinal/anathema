#!/usr/bin/env bash
# configures Mesa's NVK for x86_64 macOS from Linux, in nvk/darwin
set -euo pipefail
cd "$(dirname "$0")"; . ./env.sh; export PATH=$PWD/darwin-bin:$PATH
export BINDGEN_EXTRA_CLANG_ARGS="-isysroot $HOME/m27/sdk/MacOSX.sdk -mmacosx-version-min=13.0"
rm -rf darwin
meson setup darwin mesa-darwin --cross-file darwin-x86_64.ini --buildtype=${TYPE:-debugoptimized} --prefix=/Library/Anathema/Vulkan \
  -Dvulkan-drivers=nouveau -Dgallium-drivers= -Dplatforms= -Dglx=disabled -Degl=disabled -Dgbm=disabled -Dopengl=false \
  -Dgles1=disabled -Dgles2=disabled -Dllvm=disabled -Dmesa-clc=system -Dprecomp-compiler=system -Dzstd=disabled -Dxmlconfig=disabled \
  -Dexpat=disabled -Dvalgrind=disabled -Dlibunwind=disabled -Dbuild-tests=false -Dvideo-codecs= -Dspirv-tools=disabled -Dtools= "$@"
