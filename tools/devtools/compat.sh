# compat.sh SRC OUT SDK: Swift's compatibility libraries for x86_64 from the open sources (swift-6.4.4-RELEASE), as Apple's 27.3 tools have them for arm64 only
set -eu
S=$(cd "$1" && pwd) K=$3; mkdir -p "$2"; O=$(cd "$2" && pwd); mkdir -p "$O/inc/swift/Runtime"
cat > $O/inc/swift/Runtime/CMakeConfig.h <<'H'
#ifndef SWIFT_RUNTIME_CMAKECONFIG_H
#define SWIFT_RUNTIME_CMAKECONFIG_H
#define SWIFT_VERSION_MAJOR 6
#define SWIFT_VERSION_MINOR 4
#define SWIFT_BNI_OS_BUILD 0
#define SWIFT_BNI_XCODE_BUILD 0
#endif
H
F="-target x86_64-apple-macos10.13 -isysroot $K -std=c++17 -O2 -fno-exceptions -fno-rtti -fvisibility=hidden -fvisibility-inlines-hidden -w
 -DSWIFT_COMPATIBILITY_LIBRARY=1 -DSWIFT_THREADING_IS_COMPATIBILITY_LIBRARY -DSWIFT_THREADING_DARWIN -DSWIFT_RUNTIME -Dswift_EXPORTS -DSWIFT_OBJC_INTEROP=1 -DNDEBUG -DSWIFT_LIBRARY_EVOLUTION=1
 -I$O/inc -I$S/include -I$S/stdlib/include -I$S/stdlib/public -I$S/stdlib/public/SwiftShims -I$S/stdlib"
one() { # one NAME EXTRA-FLAGS FILE...
  n=$1 x=$2; shift 2; mkdir -p $O/$n; rm -f $O/libswiftCompatibility$n.a; objs=
  for f in $S/lib/Threading/{C11,Linux,Pthreads,WindowsThreading}.cpp "$@"; do
    case $f in /*) ;; *) f=$S/stdlib/toolchain/Compatibility$n/$f;; esac
    o=$O/$n/$(basename $f).o; nice -n 39 clang++ $x $F -c $f -o $o 2> $o.err || { echo "FAILED $n $(basename $f)"; grep error $o.err | head -${E:-4}; }; objs="$objs $o"
  done
  llvm-ar rcs --format=darwin $O/libswiftCompatibility$n.a $objs && echo "made $n"
}
T=$S/stdlib/toolchain
one 50 "" ProtocolConformance.cpp Overrides.cpp
one 51 "" Overrides.cpp ProtocolConformance.cpp
one 56 "-DSWIFT_COMPATIBILITY56 -D__STDC_WANT_LIB_EXT1__=1 -I$T/Compatibility56/include -I$T/Compatibility56" Overrides.cpp Concurrency/{Task,TaskLocal,TaskStatus,Error,Actor,AsyncLet,ThreadSanitizer,TaskAlloc,MutexPThread}.cpp Runtime/Exclusivity.cpp
one Concurrency "" CompatibilityConcurrency.cpp
one DynamicReplacements "" DynamicReplaceable.cpp
one Packs "-D__STDC_WANT_LIB_EXT1__=1" Metadata.cpp
