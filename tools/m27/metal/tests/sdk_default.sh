#!/bin/bash
# build-macos.sh looks for the SDK in $WORK, like every other script, and says so before it downloads or compiles anything.
# (It looked in ~/m27 whatever WORK said: parts.sh stopped there after an hour, but only on computers without that folder.)
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
t=$(mktemp -d)
trap 'rm -r "$t"' EXIT
if (unset SDK SPIRV_HEADERS LLVM_MACOS; HOME=$t/home WORK=$t/work OUT=$t/out VULKAN_HEADERS=$t PATH=$t/bin:$PATH bash "$here/../build-macos.sh") >"$t/log" 2>&1; then
	echo "FAIL: built without an SDK"; exit 1
fi
grep -qF "$t/work/sdk/MacOSX.sdk is not a whole macOS SDK" "$t/log" || { echo "FAIL: the message doesn't name \$WORK/sdk:"; cat "$t/log"; exit 1; }
[ ! -e "$t/out" ] || { echo "FAIL: something was made before the check"; exit 1; }
echo "sdk_default: OK"
