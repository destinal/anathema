#!/bin/bash
# parts.sh OUT.tar.gz M27AOT RT CORE STARTER DEBUGSERVER COMPAT SWIFT-LICENSE LLVM-LICENSE
# Our part of the Command Line Tools, the archive install.sh downloads beside Apple's packages. Nothing of Apple's is in it.
#   M27AOT CORE     m27aot (--features cranelift) and anathema-core of this tree, for x86_64-apple-darwin
#   RT              the runtime: m27aot --build-rt RT
#   STARTER         clang -target x86_64-apple-macos13 -isysroot SDK -fuse-ld=lld -O2 swift-frontend.c -o STARTER
#   DEBUGSERVER     debugserver.sh LLVM-PROJECT DEBUGSERVER, in macOS
#   COMPAT          compat.sh SWIFT-SOURCES COMPAT SDK
# The four programs are signed ad hoc, after stripping: m27aot --sign FILE. Prints the row for install.sh's FILES.
set -eu
[ $# = 9 ] || { sed -n '2,10s/^# \{0,1\}//p' "$0"; exit 2; }
H=$(cd "$(dirname "$0")" && pwd); out=$(realpath -m "$1") aot=$2 rt=$3 core=$4 starter=$5 ds=$6 compat=$7 swift=$8 llvm=$9
B=$(mktemp -d); trap 'rm -rf "$B"' EXIT; P=$B/parts; mkdir -p "$P"/{bin,rt,usr/bin,usr/lib/swift/macosx,licenses}
for f in "$aot" "$core" "$starter" "$ds"; do file -b "$f" | grep -q '^Mach-O 64-bit x86_64 executable' || { echo "$f is no program for macOS on x86_64" >&2; exit 1; }
    llvm-objdump --macho --private-headers "$f" | grep -q LC_CODE_SIGNATURE || { echo "$f is not signed: m27aot --sign FILE" >&2; exit 1; }; done
# macOS lets a debugger attach only with this entitlement; signing debugserver again without it loses it
grep -aq 'com\.apple\.security\.cs\.debugger' "$ds" || { echo "$ds has lost its debugger entitlement: take it as debugserver.sh signed it" >&2; exit 1; }
[ "$(strings -a "$aot" | grep -c cranelift_codegen)" -gt 0 ] || { echo "$aot was built without --features cranelift" >&2; exit 1; }
cp "$aot" "$P/bin/m27aot"; cp "$core" "$P/bin/anathema-core"; cp "$starter" "$P/usr/bin/swift-frontend"; cp "$ds" "$P/bin/debugserver"
cp "$rt"/* "$P/rt/"; cp "$compat"/libswiftCompatibility{50,51,56,Concurrency,DynamicReplacements,Packs}.a "$P/usr/lib/swift/macosx/"
for n in clang clang++ clang-cpp; do echo "--target=x86_64-apple-darwin27.3.0" > "$P/usr/bin/$n.cfg"; done
cp "$H/state-macro.pl" "$H/prebuild.pl" "$P/"
cp "$swift" "$P/licenses/Swift.txt"; cp "$llvm" "$P/licenses/LLVM.txt"; cp "$H/../../LICENSE" "$P/licenses/Anathema.txt"
cat > "$P/licenses/README.txt" <<'X'
bin/m27aot, bin/anathema-core, rt, usr/bin, *.pl   Anathema, MIT (Anathema.txt); the parts of others in the two programs: "bin/anathema-core licenses"
bin/debugserver                                    LLVM 23.1.5, lldb/tools/debugserver, Apache 2.0 with LLVM exceptions (LLVM.txt)
usr/lib/swift/macosx/*.a                           Swift 6.4.4, stdlib/toolchain, Apache 2.0 with Runtime Library Exception (Swift.txt)
X
find "$P" -type d -exec chmod 755 {} +; find "$P" -type f -exec chmod 644 {} +; chmod 755 "$P"/bin/* "$P/usr/bin/swift-frontend"
python3 "$H/../release/check-paths.py" "$P"
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime=@0 -C "$B" -cf - parts | gzip -9n > "$out"
echo "parts.tar.gz $(stat -c %s "$out") $(sha256sum "$out" | cut -d' ' -f1)"
