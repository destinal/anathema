#!/usr/bin/env bash
# setup-hosttest.sh DIR: NVK for Linux over the AnathemaGPU backend, whose IOKit calls test/nvktest answers (no GPU, no macOS)
set -euo pipefail
cd "$(dirname "$0")"; . ./env.sh; [ ! -e "$1" ] || { echo "$1 exists"; exit 1; }
meson setup "$1" mesa-darwin --buildtype=debugoptimized -Dnvk-anathema=true -Db_lundef=false "-Dc_args=-I$PWD/test/include" \
  -Dvulkan-drivers=nouveau -Dgallium-drivers= -Dplatforms= -Dglx=disabled -Degl=disabled -Dgbm=disabled -Dopengl=false \
  -Dgles1=disabled -Dgles2=disabled -Dllvm=disabled -Dmesa-clc=system -Dprecomp-compiler=system -Dzstd=disabled -Dxmlconfig=disabled \
  -Dexpat=disabled -Dvalgrind=disabled -Dlibunwind=disabled -Dbuild-tests=false -Dvideo-codecs= -Dspirv-tools=disabled -Dtools=
