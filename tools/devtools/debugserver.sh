#!/bin/bash
# debugserver.sh SRC OUT: builds LLVM's own debugserver for x86_64 (in macOS). Apple's 27.3 debugserver holds the arm64 half only: translated it writes arm64 breakpoints and reads
# arm64 registers, so it can debug nothing on this machine. SRC = llvm-project with lldb/tools/debugserver, lldb/source/Host/common/SocketAddress.cpp, lldb/include
set -eu; L=$(cd "$1" && pwd)/lldb; O=$2; S=$L/tools/debugserver/source; B=$(mktemp -d); trap 'rm -rf "$B"' EXIT; cd "$B"
xcrun mig -arch x86_64 -isysroot "$(xcrun --show-sdk-path)" "$S/MacOSX/dbgnub-mig.defs"
printf 'const unsigned char debugserverVersionString[] = "@(#)PROGRAM:LLDB  PROJECT:lldb-23.1.5\\n";\nconst double debugserverVersionNumber = 2300.;\n' > vers.c
F="-O2 -w -ffile-prefix-map=$L=lldb -target x86_64-apple-macos13.0 -I$S -I$S/MacOSX -I$L/include -I$L/tools/debugserver/include -I. -DLLDB_USE_OS_LOG"
C="DNBArch DNBBreakpoint DNB DNBDataRef DNBError DNBLog DNBRegisterInfo DNBThreadResumeActions JSON StdStringExtractor StringConvert debugserver PseudoTerminal PThreadEvent RNBContext RNBRemote
 RNBServices RNBSocket SysSignal TTYState MacOSX/CFBundle MacOSX/CFString MacOSX/Genealogy MacOSX/MachException MacOSX/MachThread MacOSX/MachThreadList MacOSX/MachVMMemory MacOSX/MachVMRegion
 MacOSX/OsLogger MacOSX/arm64/DNBArchImplARM64 MacOSX/x86_64/DNBArchImplX86_64"
{ for f in $C; do echo "$S/$f.cpp"; done; echo "$L/source/Host/common/SocketAddress.cpp"; echo "$S/MacOSX/MachProcess.mm"; echo "$S/MacOSX/MachTask.mm"; } > list
xargs -P 4 -I{} sh -c 'clang++ -std=c++17 '"$F"' -c "$1" -o "$(basename "$1").o" || { echo "FAILED $1"; exit 255; }' _ {} < list
clang $F -c vers.c mach_excServer.c mach_excUser.c
clang++ -target x86_64-apple-macos13.0 -o debugserver ./*.o -framework Cocoa -framework Security -lcompression
cat > e.plist <<'P'
<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>com.apple.security.cs.debugger</key><true/></dict></plist>
P
codesign -f -s - --entitlements e.plist debugserver; mv -f debugserver "$O"; echo "built $O"
