#!/bin/bash
# Installs Apple's Command Line Tools 27.3 and, if wanted, Homebrew on an installed Anathema 27.3 (x86_64).
#   /bin/bash -c "$(curl -fsSL https://raw.githubusercontent.com/summythq/anathema/main/tools/devtools/install.sh)"
# Apple makes these tools for Apple silicon only: they are translated here, on the user's Mac, by Anathema's translator.
# Everything of Apple's comes from Apple's servers onto the user's Mac, after the user has read and accepted the
# licence. README.md says why each step is there. Only programs a fresh 27.3 has: no git, make or python3.
# macOS's bash is 3.2.

ROOT=""                 # the tests put a folder here
SAFE_PATH=/usr/bin:/bin:/usr/sbin:/sbin
LINE='/bin/bash -c "$(curl -fsSL https://raw.githubusercontent.com/summythq/anathema/main/tools/devtools/install.sh)"'

# Apple's product 142-28105: Command Line Tools for Xcode 27.3 with the SDK
B=content/downloads/08/36/142-28105-A_F0FG4R1Z8A/izhlhjech0hbdntjjczgxtbxekul3hbw4l
# parts.tar.gz is Anathema's own (parts.sh): the translator and what Apple has for Apple silicon only. Nothing of Apple's is in it.
G=https://github.com/summythq/anathema/releases/download/devtools-27.3-1
# name  size  sha256  address
FILES="\
sdk27.dist 31747 b1d8227e374587c517a2f34400e1b7c9d5ed5cabef6bf96bb091586be1cdf7a0 https://swdist.apple.com/$B/142-28105.English.dist
tools.pkg 355046523 79e98a9a124171de68b51f0bad7ae9fef2dd285a556d9ca54a6177db7bb9608e https://swcdn.apple.com/$B/CLTools_Executables.pkg
sdk27.pkg 72008211 c83c0a30f02c70b1b36bc0b82aa8216ae8e0fb51fd768ce09072d7a1d4b356ec https://swcdn.apple.com/$B/CLTools_macOSNMOS_SDK.pkg
parts.tar.gz 8424058 0886adf4ba0d1bd2d4c28a4e6ec2a7500102d4591b14be7fa036ed9af9812a22 $G/anathema-devtools-parts.tar.gz"
LICENSE_SHA=b4d77ceeb0a0d4a91efcc6ad4e5d522c7062e7650375abe9e8c1857866f28a9c      # of the RTF text in the .dist file
APPLE_ROOT=B0B1730ECBC7FF4505142C49F1295E6EDA6BCAED7E2C68C5BE91B5A11001F024        # sha256 of the Apple Root CA certificate
UNPACK_MB=17000         # what the packages unpack to and the translated programs beside it

DEV="$ROOT/Library/Developer"
CLT="$DEV/CommandLineTools"
WORK="$DEV/.anathema-devtools"                                  # root's own, on the same volume: the last step is one rename
STATE="$ROOT/Library/Application Support/Anathema Developer Tools"
MARK=.anathema-devtools
OLD="$DEV/CommandLineTools 26.6"                                # the tools of this script's first version, while they are being replaced
PREFIX="$ROOT/usr/local"
RECEIPT=com.apple.pkg.CLTools_Executables
RECEIPT_VERSION=27.3.0.0.1796019205                             # as Apple's package has it
SDK="$CLT/SDKs/MacOSX27.3.sdk"
SWIFTUI="$SDK/System/Library/Frameworks/SwiftUICore.framework/Versions/A/Modules/SwiftUICore.swiftmodule/x86_64-apple-macos.swiftinterface"
MODULES="$CLT/usr/lib/swift/macosx/prebuilt-modules"

say()  { printf '%s\n' "$*"; }
step() { printf '\n==> %s\n' "$*"; }
die()  { local c=$1; shift; printf '\nStopped: %s\n' "$1" >&2; shift; [ $# = 0 ] || printf '%s\n' "$@" >&2; exit "$c"; }
as_root() { sudo -- "$@"; }
# not "sudo -v" alone: that asks even where sudo needs no password
get_root() { sudo -n true 2> /dev/null || sudo -v; }
sha()  { shasum -a 256 | cut -d' ' -f1; }
size() { [ -f "$1" ] && wc -c < "$1" | tr -d ' ' || echo 0; }
field() { printf '%s\n' "$FILES" | awk -v n="$1" -v f="$2" '$1 == n { print $f }'; }

usage() {
    cat <<X
Installs Apple's Command Line Tools 27.3 and Homebrew on Anathema 27.3.
  (no option)            show the licence, ask, install; run again after an interruption
  --homebrew yes|no      answers the question about Homebrew
  --state-macro on|off   off puts back Apple's text file of the SDK that was changed for SwiftUI's @State; on changes
                         it again. The choice is kept.
  --accept-license --license-sha256 SUM
                         answers the licence question for this exact text, which you have read before;
                         the text is shown all the same
  --uninstall            removes what this tool installed
  --help
X
}

# ---- before anything is changed

check_system() {
    [ "$(uname -s)" = Darwin ] && [ "$(uname -m)" = x86_64 ] || die 1 "this tool is for Anathema on a PC (macOS on x86_64)."
    case $(sw_vers -productVersion) in 27.3|27.3.*) ;; *) die 1 "this tool is for macOS 27.3, this is $(sw_vers -productVersion)." ;; esac
    [ "$(id -u)" != 0 ] || die 1 "run this as yourself, without sudo. It asks for your password when it needs it."
    case " $(id -Gn) " in *" admin "*) ;; *) die 1 "your account is not an administrator." "Use an administrator's account." ;; esac
}

receipt_version() { pkgutil --pkg-info "$RECEIPT" 2> /dev/null | awk '$1 == "version:" { print $2 }'; }

# prints none, ours, old (from this script's first version, 26.6), or foreign with the reason
tools_state() {
    local p v; v=$(receipt_version)
    if [ -e "$CLT" ] || [ -L "$CLT" ]; then
        # without a receipt: stopped just before it was written
        if grep -qx 'Command Line Tools 27.3' "$CLT/$MARK" 2> /dev/null && case $v in ''|"$RECEIPT_VERSION") ;; *) false ;; esac; then echo ours
        elif [ -z "$v" ] && [ -f "$STATE/files.txt" ] && grep -qx 'Installed by anathema tools/devtools' "$CLT/$MARK" 2> /dev/null; then echo old
        else echo "foreign $CLT"; fi
        return
    fi
    if [ -n "$v" ] && [ ! -f "$STATE/files.txt" ]; then echo "foreign a receipt of Apple's installer ($RECEIPT)"; return; fi
    for p in "$ROOT"/Applications/Xcode*.app; do [ ! -d "$p" ] || { echo "foreign $p"; return; }; done
    p=$(xcode-select -p 2> /dev/null)
    case $p in ''|"$CLT") echo none ;; *) echo "foreign $p" ;; esac
}

# brew runs its builds in sandbox-exec and stops when a refused write goes through: ask the same question first
sandbox_ok() {
    local d r; d=$(mktemp -d "${TMPDIR:-/tmp}/devtools.XXXXXX") && d=$(cd "$d" && pwd -P) || return 1
    : > "$d/file"
    r=$(sandbox-exec -p "(version 1)(allow default)(deny file-write* (literal \"$d/file\"))" /bin/sh -c 'echo ran; echo x >> "$1"' sh "$d/file" 2> /dev/null)
    [ "$r" = ran ] && [ ! -s "$d/file" ]; r=$?
    rm -f "$d/file"; rmdir "$d"; return $r
}

# ---- download

# fetch NAME: a part stays after an interruption and goes on where it stopped
# GitHub answers with a redirect to another host: followed, but never to anything but https
fetch() {
    local f="$CACHE/$1" n want url have i
    n=$(field "$1" 2); want=$(field "$1" 3); url=$(field "$1" 4)
    if [ "$(size "$f")" = "$n" ] && [ "$(sha < "$f")" = "$want" ]; then return 0; fi
    rm -f "$f"
    [ "$(size "$f.part")" -le "$n" ] || rm -f "$f.part"
    for i in 1 2 3; do
        have=$(size "$f.part"); [ "$have" != "$n" ] || break
        [ "$n" -lt 1000000 ] || say "$1: $((n / 1000000)) MB$([ "$have" = 0 ] || echo ", $((have / 1000000)) MB of it are here")"
        curl --fail --location --proto '=https' --proto-redir '=https' --connect-timeout 30 --speed-limit 1000 --speed-time 60 "$([ "$n" -lt 1000000 ] && echo -s || echo -#)" -C - -o "$f.part" "$url" && break
        [ $i = 3 ] || sleep "$((i * 3))"
    done
    have=$(size "$f.part")
    [ "$have" = "$n" ] || die 1 "the download of $1 is not complete ($have of $n bytes)." "Check the network and paste the line again: it goes on from here."
    if [ "$(sha < "$f.part")" != "$want" ]; then
        rm -f "$f.part"
        die 1 "$1 is not the file this tool knows (sha256 differs). It was deleted, nothing was installed."
    fi
    mv "$f.part" "$f"
}

check_space() {
    local n need=0 free
    [ ! -d "$WORK" ] || return 0        # begun before: most of it is there already
    for n in $(printf '%s\n' "$FILES" | awk '{ print $1 }'); do
        if [ ! -f "$CACHE/$n" ]; then need=$((need + $(field "$n" 2) - $(size "$CACHE/$n.part"))); fi
    done
    need=$((need / 1000000 + UNPACK_MB)); free=$(df -Pk "$CACHE" | awk 'NR == 2 { print int($4 / 1000) }')
    [ "$free" -ge "$need" ] || die 1 "too little free space: $free MB are free, $need MB are needed while installing." "Nothing was installed."
}

# ---- licence

license_text() { xmllint --xpath 'string(//license)' "$CACHE/$1"; }

license_step() {
    local rtf word done_="$CACHE/license-accepted.txt"
    step "Apple's licence"
    fetch sdk27.dist
    rtf=$(license_text sdk27.dist)
    [ "$(printf %s "$rtf" | sha)" = "$LICENSE_SHA" ] || die 1 "the licence is not the text this tool knows. Nothing was installed."
    printf %s "$rtf" > "$CACHE/license.rtf"
    textutil -convert txt -encoding UTF-8 -output "$CACHE/license.txt" "$CACHE/license.rtf" && [ -s "$CACHE/license.txt" ] || die 1 "the licence can't be shown. Nothing was installed."
    say "For the Command Line Tools for Xcode 27.3 and the macOS 27.3 SDK in them:"; say
    cat "$CACHE/license.txt"
    say; say "(sha256 of this text as Apple sends it: $LICENSE_SHA; a copy is in $CACHE/license.rtf)"
    if [ -n "$ACCEPT" ]; then
        [ "$ACCEPT_SHA" = "$LICENSE_SHA" ] || die 3 "--accept-license needs --license-sha256 with the sum of the text above. Nothing was installed."
    elif [ -f "$done_" ] && grep -qx "sha256 $LICENSE_SHA" "$done_"; then
        say "You accepted this text in the run before."
        return
    else
        printf '\nDo you accept these terms? Type AGREE, or anything else to stop: '
        word=; IFS= read -r word || word=
        [ "$word" = AGREE ] || die 3 "the licence was not accepted. Nothing was installed."
    fi
    printf 'product 142-28105 Command Line Tools for Xcode 27.3\nsha256 %s\naccepted %s\n' "$LICENSE_SHA" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$done_"
}

# ---- the tools

# As root, on root's own copy: between this check and unpacking nobody else can change the file.
root_copy() {
    as_root cp "$CACHE/$1" "$WORK/$1" || broke "copying $1"
    [ "$(as_root cat "$WORK/$1" | sha)" = "$(field "$1" 3)" ] || die 1 "$1 changed after the download. Nothing was installed."
}

checked_copy() {
    local out
    root_copy "$1"
    out=$(as_root pkgutil --check-signature "$WORK/$1") || die 1 "$1 has no valid signature. Nothing was installed."
    printf '%s\n' "$out" | grep -qx ' *Status: signed Apple Software' &&
        case $(printf %s "$out" | tr -d ' \n') in *"$APPLE_ROOT"*) true ;; *) false ;; esac ||
        die 1 "$1 is not signed by Apple. Nothing was installed."
}

broke() {
    die 1 "$1 failed. Nothing was installed." \
        "$(df -Pk "$CACHE" | awk 'NR == 2 { print int($4 / 1000) }') MB are free now, $UNPACK_MB MB are needed." \
        "The downloads are kept: paste the line again to go on."
}

unpack() {
    say "unpacking $1"
    checked_copy "$1"
    as_root pkgutil --expand-full "$WORK/$1" "$WORK/$1.d" || broke "unpacking $1"
    as_root rm -f "$WORK/$1"
    as_root test -d "$WORK/$1.d/Payload/Library/Developer/CommandLineTools" || die 1 "$1 has not the expected content."
}

# Everything up to the rename happens in $WORK. A run that was interrupted while translating goes on there.
prepare() {
    local p=Payload/Library/Developer/CommandLineTools key=$(printf '%s' "$FILES" | sha)
    if [ "$(as_root cat "$WORK/unpacked" 2> /dev/null)" = "$key" ]; then say "going on where the last run stopped"; KEEP=1; return; fi
    as_root rm -rf "$WORK"; as_root install -d -m 700 "$WORK" || die 1 "$WORK can't be made."
    unpack tools.pkg; unpack sdk27.pkg
    root_copy parts.tar.gz
    as_root tar -xzf "$WORK/parts.tar.gz" -C "$WORK" && as_root rm -f "$WORK/parts.tar.gz" || broke "unpacking parts.tar.gz"
    as_root mv "$WORK/tools.pkg.d/$p" "$WORK/new" &&
    as_root mv "$WORK/sdk27.pkg.d/$p/SDKs" "$WORK/new/SDKs" &&
    as_root ln -sfn MacOSX27.3.sdk "$WORK/new/SDKs/MacOSX.sdk" &&
    as_root rm -rf "$WORK/tools.pkg.d" "$WORK/sdk27.pkg.d" &&
    as_root chown -R 0:0 "$WORK/new" "$WORK/parts" || die 1 "putting the packages together failed."
    printf %s "$key" | as_root tee "$WORK/unpacked" > /dev/null || broke "preparing"
    KEEP=1
}

translate() {
    local log="$CACHE/translate.log" gb=$(($(sysctl -n hw.memsize) / 1000000000))
    step "Translating Apple's programs for this processor ($(sysctl -n hw.ncpu) threads; 20 minutes to 2 hours)"
    say "The Mac stays awake and can be used meanwhile. After an interruption paste the line again: it goes on from there."
    [ "$gb" -ge 8 ] || say "This Mac has $gb GB of memory. The largest programs want 7 GB: this will take much longer."
    # the large Swift programs recurse deeply: their threads get a larger stack. The address sanitizer's library is left out: it replaces malloc, which can't be translated
    as_root caffeinate -i nice -n 10 "$WORK/parts/bin/anathema-core" tree --dir "$WORK/new" --work "$WORK/translated" --m27aot "$WORK/parts/bin/m27aot" \
        --rt "$WORK/parts/rt" --skip _asan --thread-stack 8 2>&1 | tee "$log" |
        awk '/"event":"tree"/ { match($0, /"percent":[0-9]+/); p = substr($0, RSTART + 10, RLENGTH - 10); if (p != q) { printf "\r  %3d %%", p; fflush(); q = p } } END { print "" }'
    [ "${PIPESTATUS[0]}" = 0 ] || { tail -3 "$log"; broke "translating (the log is $log)"; }
}

# What Apple's tools have for Apple silicon only, or need to know here
add_parts() {
    local b="$WORK/new/usr/bin" p="$WORK/parts"
    # no "*" here: this shell can't look into $WORK, only root can
    # Apple's compiler believes it runs on Apple silicon: the starter before it tells it what to build for
    as_root test -f "$b/swift-frontend-aot" || as_root mv "$b/swift-frontend" "$b/swift-frontend-aot" &&
    as_root cp -R "$p/usr/bin/." "$b/" &&
    as_root cp -R "$p/usr/lib/swift/macosx/." "$WORK/new/usr/lib/swift/macosx/" &&
    as_root cp "$p/bin/debugserver" "$WORK/new/Library/PrivateFrameworks/LLDB.framework/Versions/A/Resources/debugserver" &&
    as_root install -d -m 755 "$WORK/new/usr/lib/swift/macosx/prebuilt-modules"
}

install_tools() {
    local n
    step "Downloading"
    for n in tools.pkg sdk27.pkg parts.tar.gz; do fetch $n; done
    step "Unpacking"
    [ -d "$DEV" ] || { MADE=1; as_root install -d -m 755 "$DEV"; } || die 1 "$DEV can't be made."
    prepare
    translate
    step "Installing"
    add_parts || broke "adding Anathema's parts"
    printf 'Command Line Tools 27.3\nInstalled and translated by anathema tools/devtools, not by Apple'"'"'s installer.\n' | as_root tee "$WORK/new/$MARK" > /dev/null
    as_root chown -R 0:0 "$WORK/new" || die 1 "setting the owner failed."
    as_root "$WORK/new/usr/bin/clang" --version > /dev/null || die 1 "clang doesn't start. Nothing was installed."
    # what --uninstall may delete, written before the rename: at no moment are there tools without their list
    as_root install -d -m 755 "$STATE" && as_root rm -f "$STATE/modules-done" || die 1 "$STATE can't be made."
    if [ "$(tools_state)" = old ]; then
        { [ -f "$STATE/files-old.txt" ] || as_root cp "$STATE/files.txt" "$STATE/files-old.txt"; } && as_root mv "$CLT" "$OLD" || die 1 "moving the old tools aside failed."
    fi
    as_root sh -c 'cd "$1" && find . ! -name . | sort > "$2/files.txt"' sh "$WORK/new" "$STATE" &&
    as_root cp -R "$WORK/parts/state-macro.pl" "$WORK/parts/prebuild.pl" "$WORK/parts/licenses" "$CACHE/license.rtf" "$CACHE/license-accepted.txt" "$STATE/" || die 1 "writing the list of files failed."
    if [ -f "${BASH_SOURCE[0]:-}" ]; then cat "${BASH_SOURCE[0]}"; else printf '%s\n' "$BASH_EXECUTION_STRING"; fi | as_root tee "$STATE/install.sh" > /dev/null
    [ ! -e "$CLT" ] || die 4 "$CLT has appeared meanwhile. It was left alone."
    as_root mv "$WORK/new" "$CLT" || die 1 "moving the tools to $CLT failed."
    KEEP=; as_root rm -rf "$WORK"
    for n in tools.pkg sdk27.pkg parts.tar.gz; do rm -f "$CACHE/$n"; done
}

# After an update of the tools Apple's file is there again. Reads only: needs no password
state_macro_there() { [ "$(cat "$STATE/state-macro.txt" 2> /dev/null)" = off ] || grep -q '^@frozen @propertyWrapper public struct State<Value>' "$SWIFTUI" && ! grep -q '"StateMacro"' "$SWIFTUI"; }

# The tools of the first version, moved aside by install_tools
remove_old() {
    [ -f "$STATE/files-old.txt" ] || return 0
    if [ -d "$OLD" ]; then
        say "Removing the old tools 26.6."
        as_root perl -e "$DELETE_LIST" "$OLD" "$STATE/files-old.txt" || die 1 "not everything could be deleted."
        as_root rmdir "$OLD" 2> /dev/null || { say "Kept in $OLD, because this tool didn't install it:"; as_root find "$OLD" ! -type d | sed -n 1,20p; }
    fi
    as_root rm -f "$STATE/files-old.txt"
}

# Takes the macro State out of SwiftUI's interface, or puts Apple's file back: state-macro.pl says why
state_macro() {
    local out rc want=$STATE_MACRO
    [ -n "$want" ] || want=$(cat "$STATE/state-macro.txt" 2> /dev/null) || want=on
    out=$(as_root perl "$STATE/state-macro.pl" "$want" "$SDK" 2>&1); rc=$?
    case "$rc $out" in
        "0 changed"*) say "Changed one text file of the SDK on this Mac, so that SwiftUI's @State works without Xcode. Apple's file is kept beside it; back: --state-macro off" ;;
        "0 Apple's file is back"*) say "Apple's file of the SDK is back. Without Xcode, SwiftUI's @State does not compile now." ;;
        0*) ;;
        *) say "$out"; say "Without this change SwiftUI's @State does not compile. Everything else works." ;;
    esac
    [ $rc != 0 ] || printf '%s\n' "$want" | as_root tee "$STATE/state-macro.txt" > /dev/null
    case "$rc $out" in "0 changed"*|"0 Apple's file is back"*) drop_modules ;; esac
}

drop_modules() { as_root rm -rf "$MODULES/27.3" "$MODULES/27.3.cache" "$STATE/modules-done"; }

# What belongs to installed tools and may be missing after an interruption or an update of the tools
finish_tools() {
    local n m
    remove_old
    state_macro
    if [ -z "$(receipt_version)" ]; then
        # Homebrew asks macOS for the version of the tools by this name. The package is empty: it only leaves the entry
        as_root sh -c 'd="$3/receipt"; rm -rf "$d"; mkdir -p "$d/empty" && pkgbuild --root "$d/empty" --identifier "$1" --version "$2" --install-location / "$d/r.pkg" &&
            installer -pkg "$d/r.pkg" -target /; r=$?; rm -rf "$d"; exit $r' sh "$RECEIPT" "$RECEIPT_VERSION" "$STATE" > /dev/null && [ -n "$(receipt_version)" ] ||
            say "The entry for Software Update couldn't be written: Homebrew will say \"CLT: unknown\"."
    fi
    if [ ! -f "$STATE/modules-done" ]; then
        step "Preparing Swift's modules (some minutes)"
        n=$(sysctl -n hw.ncpu); m=$(($(sysctl -n hw.memsize) / 2000000000)); [ "$n" -le "$m" ] || n=$m; [ "$n" -gt 0 ] || n=1
        as_root caffeinate -i nice -n 10 env CLT="$CLT" SDKROOT="$SDK" perl "$STATE/prebuild.pl" -j "$n" Foundation AppKit SwiftUI > "$CACHE/modules.log" 2>&1 ||
            say "Not all of them could be prepared: the first Swift programs take longer. The log is $CACHE/modules.log."
        tail -1 "$CACHE/modules.log"
        as_root rm -rf "$MODULES/27.3.cache"; as_root touch "$STATE/modules-done"
    fi
}

check_tools() {
    local d out
    step "Checking the tools"
    d=$(mktemp -d "${TMPDIR:-/tmp}/devtools.XXXXXX") || die 1 "no temporary folder."
    printf '#include <iostream>\nint main() { std::cout << "C++ works\\n"; }\n' > "$d/a.cc"
    printf 'import Foundation\nprint("Swift works", ProcessInfo.processInfo.processorCount > 0)\n' > "$d/b.swift"
    out=$(cd "$d" && { clang++ a.cc -o a && ./a; swiftc b.swift -o b && ./b; git --version; make --version | head -1; python3 --version; } 2>&1)
    rm -rf "$d"
    say "$out"
    for d in "C++ works" "Swift works" "git version" "GNU Make" "Python 3"; do
        case $out in *"$d"*) ;; *) die 1 "a check of the tools failed (\"$d\" is missing above)." "The tools are in $CLT; --uninstall removes them." ;; esac
    done
}

# ---- Homebrew: the steps of its install.sh, which itself refuses Intel; nothing of Homebrew is changed

NEW_DIRS="bin etc include lib libexec sbin share var opt Cellar Caskroom Frameworks Homebrew share/zsh share/zsh/site-functions var/homebrew var/homebrew/linked"

brew_state() {
    if [ -f "$STATE/prefix.txt" ]; then [ -f "$STATE/homebrew-done" ] && echo ours || echo begun
    elif [ -e "$PREFIX/bin/brew" ] || [ -e "$PREFIX/Homebrew" ]; then echo foreign
    else echo none; fi
}

install_homebrew() {
    local d me g="$CLT/usr/bin/git" tag t
    me=$(id -u)
    step "Homebrew"
    for d in $NEW_DIRS; do [ ! -L "$PREFIX/$d" ] || die 1 "$PREFIX/$d is a link. Homebrew was not installed."; done
    if [ ! -f "$STATE/prefix.txt" ]; then
        # --uninstall leaves the folders alone that are there now, also empty ones
        [ ! -d "$PREFIX" ] || as_root find "$PREFIX" -type d | as_root tee "$STATE/folders.txt" > /dev/null || die 1 "writing $STATE/folders.txt failed."
        # mode, owner and group of what was there, "new" for what wasn't: --uninstall puts it back
        for d in $NEW_DIRS; do
            if [ -d "$PREFIX/$d" ]; then perl -e 'my @s = stat $ARGV[0] or die; printf "%o %d:%d %s\n", $s[2] & 07777, @s[4, 5], $ARGV[1]' "$PREFIX/$d" "$d"; else echo "new - $d"; fi
        done | as_root tee "$STATE/prefix.tmp" > /dev/null && as_root mv "$STATE/prefix.tmp" "$STATE/prefix.txt" || die 1 "writing $STATE/prefix.txt failed."
    fi
    [ -d "$PREFIX" ] || as_root install -d -m 755 "$PREFIX"
    for d in $NEW_DIRS; do
        if [ -d "$PREFIX/$d" ]; then
            # Anathema's own programs lie in some of these, and root runs them. The folder stays root's and gets the
            # sticky bit: brew can add files, but nobody but root can replace those that are there.
            [ -O "$PREFIX/$d" ] || { as_root chgrp admin "$PREFIX/$d" && as_root chmod 1775 "$PREFIX/$d"; } || die 1 "$PREFIX/$d can't be prepared."
        else
            case $d in share/zsh*) t=755 ;; *) t=775 ;; esac       # zsh doesn't read folders the group can write
            as_root install -d -o "$me" -g admin -m $t "$PREFIX/$d" || die 1 "$PREFIX/$d can't be made."
        fi
    done
    (
        cd "$PREFIX/Homebrew" || exit 1
        "$g" -c init.defaultBranch=main init --quiet &&
        "$g" config remote.origin.url https://github.com/Homebrew/brew &&
        "$g" config remote.origin.fetch '+refs/heads/*:refs/remotes/origin/*' &&
        "$g" config --bool fetch.prune true && "$g" config --bool core.autocrlf false && "$g" config --bool core.symlinks true &&
        "$g" fetch --quiet --progress --force origin && "$g" fetch --quiet --progress --force --tags origin &&
        "$g" remote set-head origin --auto > /dev/null || exit 1
        tag=$("$g" -c column.ui=never tag --list --sort=-version:refname | sed -n 1p)
        [ -n "$tag" ] && "$g" checkout --quiet --force -B stable "$tag"
    ) || die 1 "Homebrew's download failed." "The Command Line Tools are installed. Paste the line again to go on."
    [ -e "$PREFIX/bin/brew" ] || ln -s ../Homebrew/bin/brew "$PREFIX/bin/brew"
    "$PREFIX/bin/brew" update --force --quiet || die 1 "\"brew update\" failed." "Paste the line again to go on."
    "$PREFIX/bin/brew" --version || die 1 "brew doesn't start."
    as_root touch "$STATE/homebrew-done"
}

# ---- undo

# Deletes the paths of a list below a folder, deepest first; a folder only when nothing else is in it
DELETE_LIST='
use strict; my ($dir, $list) = @ARGV; chdir $dir or die "$dir: $!\n"; open(my $f, "<", $list) or die "$list: $!\n";
my @p = reverse sort map { chomp; $_ } <$f>; my $bad = 0;
for (@p) { die "bad path $_\n" if !m{\A\./} || m{(\A|/)\.\.(/|\z)}; }
for (@p) { next unless -l $_ || -e _; if (-d $_ && !-l $_) { rmdir $_ } else { unlink $_ or $bad = warn "$_: $!\n" } }
exit $bad;'

remove_tools() {
    as_root rm -rf "$WORK"          # a translation that was interrupted
    remove_old
    case $(tools_state) in
        ours|old) ;;
        none) say "The Command Line Tools are not installed."; return ;;
        *) say "The Command Line Tools there are not this tool's (or Apple's installer has changed them since): left alone."; return ;;
    esac
    step "Removing the Command Line Tools"
    [ ! -f "$STATE/state-macro.pl" ] || as_root perl "$STATE/state-macro.pl" off "$SDK" > /dev/null
    drop_modules
    as_root perl -e "$DELETE_LIST" "$CLT" "$STATE/files.txt" || die 1 "not everything could be deleted."
    as_root rmdir "$CLT" 2> /dev/null || { say "Kept, because this tool didn't install it:"; as_root find "$CLT" ! -type d | sed -n 1,20p; }
    [ "$(receipt_version)" != "$RECEIPT_VERSION" ] || as_root pkgutil --forget "$RECEIPT" > /dev/null
    as_root rm -f "$STATE/files.txt"
}

remove_homebrew() {
    local mode own d
    step "Removing Homebrew and its packages"
    # links into Homebrew's own folders first, then these folders
    for d in bin sbin lib libexec include share etc var Frameworks; do
        [ ! -d "$PREFIX/$d" ] || as_root find "$PREFIX/$d" -type l -print0 | as_root perl -0 -ne '
            chomp; my $t = readlink $_; next unless defined $t && $t =~ m{(\A|/)(Cellar|Caskroom|Homebrew|opt)/}; unlink $_ or warn "$_: $!\n"'
    done
    for d in Homebrew Cellar Caskroom opt var/homebrew; do
        ! grep -qx "new - $d" "$STATE/prefix.txt" || as_root rm -rf "${PREFIX:?}/$d"
    done
    while read -r mode own d; do
        [ -d "$PREFIX/$d" ] || continue
        if [ "$mode" = new ]; then as_root find "$PREFIX/$d" -depth -type d -empty -delete
        else
            # folders brew made in there are the user's; root's own stay
            as_root perl -MFile::Find -e 'my ($list, $uid, $top) = @ARGV; open F, "<", $list or die "$list: $!\n"; chomp(my @k = <F>); my %k = map { $_ => 1 } @k;
                finddepth({ no_chdir => 1, wanted => sub { my @s = lstat $_; rmdir $_ if -d _ && $s[4] == $uid && !$k{$_} } }, $top)' "$STATE/folders.txt" "$(id -u)" "$PREFIX/$d"
            as_root chown "$own" "$PREFIX/$d" && as_root chmod "$mode" "$PREFIX/$d"
        fi
    done < "$STATE/prefix.txt"
    rm -rf "$HOME/Library/Caches/Homebrew" "$HOME/Library/Logs/Homebrew"
    for d in $(awk '$1 == "new" { print $3 }' "$STATE/prefix.txt"); do [ ! -d "$PREFIX/$d" ] || { say "Kept, because packages put settings or data in it: $PREFIX/$d"; }; done
    [ ! -d "$HOME/.homebrew" ] || say "Kept, your own Homebrew settings: $HOME/.homebrew"
    as_root rm -f "$STATE/prefix.txt" "$STATE/folders.txt" "$STATE/homebrew-done"
}

uninstall() {
    local a
    if [ -f "$STATE/prefix.txt" ]; then
        a=$BREW
        if [ -z "$a" ]; then
            printf 'Remove Homebrew and everything installed with it too? [y/N] '; IFS= read -r a || a=
        fi
        case $a in y|Y|yes) remove_homebrew ;; *) say "Homebrew stays. It needs developer tools to build packages." ;; esac
    fi
    remove_tools
    [ -f "$STATE/prefix.txt" ] || [ -f "$STATE/files.txt" ] || as_root rm -rf "$STATE"
    as_root rmdir "$DEV" 2> /dev/null       # only if nothing is in it
    rm -rf "$CACHE"
    step "Done"
}

# ----

cleanup() {
    [ -z "$KEEPALIVE" ] || kill "$KEEPALIVE" 2> /dev/null
    [ -z "$LOCKED" ] || { ! sudo -n -- test -d "$WORK" 2> /dev/null || [ -n "$KEEP" ] || sudo -n -- rm -rf "$WORK"
        [ -z "$MADE" ] || sudo -n -- rmdir "$DEV" 2> /dev/null; rm -f "$CACHE/lock/pid"; rmdir "$CACHE/lock" 2> /dev/null; }
}

main() {
    PATH=$SAFE_PATH; export PATH LC_ALL=C; umask 022
    ACCEPT= ACCEPT_SHA= BREW= UNINSTALL= KEEPALIVE= LOCKED= MADE= KEEP= STATE_MACRO=
    while [ $# -gt 0 ]; do
        case $1 in
            --accept-license) ACCEPT=1 ;;
            --license-sha256) shift; ACCEPT_SHA=${1:-} ;;
            --homebrew) shift; case ${1:-} in yes|no) BREW=$1 ;; *) usage >&2; exit 2 ;; esac ;;
            --state-macro) shift; case ${1:-} in on|off) STATE_MACRO=$1 ;; *) usage >&2; exit 2 ;; esac ;;
            --uninstall) UNINSTALL=1 ;;
            --help|-h) usage; exit 0 ;;
            *) usage >&2; exit 2 ;;
        esac
        shift
    done
    check_system
    CACHE="$HOME/Library/Caches/AnathemaDevTools"
    mkdir -p "$CACHE" || die 1 "$CACHE can't be made."
    if ! mkdir "$CACHE/lock" 2> /dev/null; then
        ! kill -0 "$(cat "$CACHE/lock/pid" 2> /dev/null)" 2> /dev/null || die 1 "this tool is already running."
    fi
    echo $$ > "$CACHE/lock/pid"; LOCKED=1
    trap cleanup EXIT
    trap 'die 1 "interrupted." "Paste the line again: it goes on from here."' INT TERM HUP

    if [ -n "$UNINSTALL" ]; then get_root || die 1 "no administrator rights."; uninstall; return; fi

    local tools brew want= a ok=1
    tools=$(tools_state); brew=$(brew_state)
    case $tools in foreign*) die 4 "developer tools are already on this Mac: ${tools#foreign }" "They were left alone, and nothing was installed." ;; esac
    cat <<'X'
This installs on this Mac, by your own choice:
  - Apple's Command Line Tools 27.3 (clang, Swift, lldb, git, make, python3) with the macOS 27.3 SDK, from Apple's
    servers. No file of macOS itself is replaced.
  - Homebrew, if you want it.
Apple makes these tools for Apple silicon only. Anathema's translator turns them into programs for your processor, here on
your Mac, once: 20 minutes to 2 hours. Therefore:
  - Don't let Software Update install newer ones: they would not run. Use a newer version of this tool instead.
  - A few things need Xcode or don't work yet: SwiftUI previews, SwiftData's @Model. The list is in the README:
    https://github.com/summythq/anathema/tree/main/tools/devtools
X
    sandbox_ok || ok=
    if [ "$tools" = old ]; then say; say "The Command Line Tools 26.6 this tool installed earlier will be replaced. They stay until the new ones are ready."; tools=none; fi
    if [ "$tools" = none ]; then
        check_space
        license_step
    else say; say "The Command Line Tools are already installed by this tool."; fi
    case $brew in
        ours) say "Homebrew is already installed by this tool." ;;
        foreign) say "Homebrew is already on this Mac: left alone." ;;
        *)
            if [ -z "$ok" ]; then
                want=$([ "$BREW" = no ] || echo old)
            elif [ -n "$BREW" ]; then [ "$BREW" = no ] || want=yes
            else
                say; say "Homebrew counts Intel as \"Tier 3\": no help from the project, many packages are built on your Mac, which takes time,"
                say "and it plans to end Intel support in or after September 2027 (https://docs.brew.sh/Support-Tiers)."
                printf 'Install Homebrew too? [Y/n] '
                if IFS= read -r a; then case $a in ''|y|Y|yes) want=yes ;; esac; else say; fi
            fi ;;
    esac
    local finish=
    [ "$tools" != ours ] || { [ -f "$STATE/modules-done" ] && [ -n "$(receipt_version)" ] && [ -z "$STATE_MACRO" ] && state_macro_there; } || finish=1
    if [ "$tools" = none ] || [ -n "$finish" ] || [ "$want" = yes ]; then
        say; say "Your password is needed to install."
        get_root || die 1 "no administrator rights. Nothing was installed."
        while kill -0 $$ 2> /dev/null; do sudo -n true 2> /dev/null; sleep 50; done & KEEPALIVE=$!
    fi
    if [ "$tools" = none ]; then install_tools; finish=1; fi
    [ -z "$finish" ] || finish_tools
    [ "$tools" != none ] || check_tools
    [ "$want" != yes ] || install_homebrew
    step "Done"
    say "Remove it again with:  /bin/bash \"$STATE/install.sh\" --uninstall"
    case $want in
        yes) say "Try:  brew install jq" ;;
        old) say "Homebrew was not installed: this version of Anathema can't run it yet."
             say "Update Anathema, then paste the line again:"; say "  $LINE"; return 5 ;;
        *) case $brew in none|begun) say "For Homebrew paste the line again:"; say "  $LINE" ;; esac ;;
    esac
}

main "$@"; exit
