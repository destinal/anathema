#!/usr/bin/env bash
# Builds the assets of a system update release (tag system-update-vX.Y.Z; 0.1.2's app looks for system-v and can install none of these): manifest.json, its Ed25519
# signature manifest.json.sig and a copy of every file. Upload everything in <out-dir> to the release.
#
#   system-update.sh [--notes FILE] [--min-from V] [--macos-version V --macos-build B]
#                    <version> <out-dir> <key.pem> <file>=<target>[:component] ...
#
# --macos-version and --macos-build (together, for example 27.3 and 26C62) say which macOS build the files are for.
# Machines on another build are not given them as an ordinary update.
# --min-from is 0.2.0 when it is left out and a loader, kernel or kext collection is among the files, and no less is
# taken then: installs before 0.2.0 have no list of system programs for the new collection, and the loader would not
# start it. 0.2.0 also covers the loader's place: systems before 0.1.1 have an update helper that writes
# EFI/BOOT/BOOTX64.EFI, which brings back the file an installation beside another system keeps away from that path.
# --programs NEW OLD adds system programs to replace: NEW is a tree with just those (NEW/usr/libexec/x), OLD the system
# tree of the version before. Refused when one of them would lose its place on the list of system programs or its keychain
# items on an installed system (another signing identifier or designated requirement, or a second copy left out). Needs
# cargo, or a built pack-programs in PACK_PROGRAMS, and a kext collection among the files.
# --system LIST makes it an update of the whole system: LIST names every file that differs, with the hashes it may have
# before and the one it has after (crates/anathema-update/src/system.rs). The files themselves are not in the update: each
# Mac makes them. The kext collection has to come with a list of the old and the new system programs, so installs without
# one can take it too, and --min-from may go down to 0.1.2. Needs --macos-build. Not together with --programs.
# --kit KIT.tar goes with --system: what each Mac makes those files and the kext collection with (`anathema-core prepare`).
# The collection holds Apple's kexts, so with a kit only its hash is in the update: it is named among the files as always,
# but it is not copied to <out-dir> and must not be uploaded. The manifest then says how much comes from Apple and how
# much room it takes, so that the app can tell before anything is downloaded.
# target is esp:EFI/BOOT/BOOTX64.EFI or esp:anathema/<name>; component is
# loader|kernel|kexts|boot-args|other (default other). The key is an Ed25519 private key in PEM.
set -euo pipefail

die() { echo "system-update.sh: $*" >&2; exit 1; }

notes_file=""
min_from=""
macos_version=""
macos_build=""
programs_new=""
programs_old=""
system_list=""
kit=""
args=()
while [ $# -gt 0 ]; do
    case "$1" in
        --notes) [ $# -ge 2 ] || die "--notes needs a file"; notes_file=$2; shift 2 ;;
        --min-from) [ $# -ge 2 ] || die "--min-from needs a version"; min_from=$2; shift 2 ;;
        --macos-version) [ $# -ge 2 ] || die "--macos-version needs a version"; macos_version=$2; shift 2 ;;
        --macos-build) [ $# -ge 2 ] || die "--macos-build needs a build"; macos_build=$2; shift 2 ;;
        --programs) [ $# -ge 3 ] || die "--programs needs two folders"; programs_new=$2; programs_old=$3; shift 3 ;;
        --system) [ $# -ge 2 ] || die "--system needs a list"; system_list=$2; shift 2 ;;
        --kit) [ $# -ge 2 ] || die "--kit needs a file"; kit=$2; shift 2 ;;
        --*) die "unknown option $1" ;;
        *) args+=("$1"); shift ;;
    esac
done
[ ${#args[@]} -ge 4 ] || die "usage: system-update.sh [--notes FILE] [--min-from V] [--macos-version V --macos-build B] <version> <out-dir> <key.pem> <file>=<target>[:component] ..."
version=${args[0]}
out=${args[1]}
key=${args[2]}
specs=("${args[@]:3}")

[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "version must look like 1.2.3"
[ -z "$min_from" ] || [[ $min_from =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "--min-from must look like 1.2.3"
if [ -n "$macos_version$macos_build" ]; then
    [[ $macos_version =~ ^[0-9]{1,4}(\.[0-9]{1,4}){0,2}$ ]] || die "--macos-version must look like 27.3, and goes with --macos-build"
    [[ $macos_build =~ ^[0-9]{1,3}[A-Z][0-9]{1,5}[a-z]?$ ]] || die "--macos-build must look like 26C62, and goes with --macos-version"
fi
[ -f "$key" ] || die "no key file $key"
[ -z "$notes_file" ] || [ -f "$notes_file" ] || die "no notes file $notes_file"
[ ${#specs[@]} -le 32 ] || die "at most 32 files"
[ -z "$kit" ] || [ -n "$system_list" ] || die "--kit goes with --system"
[ -z "$kit" ] || [ -f "$kit" ] || die "no kit $kit"

# raw Ed25519 signing needs OpenSSL 3 or newer (LibreSSL, the macOS default, cannot do it)
ver=$(openssl version)
case $ver in
    OpenSSL\ *) major=${ver#OpenSSL }; major=${major%%.*} ;;
    *) die "need OpenSSL 3 or newer, found: $ver (try: brew install openssl)" ;;
esac
[ "$major" -ge 3 ] 2>/dev/null || die "need OpenSSL 3 or newer, found: $ver"

if command -v sha256sum >/dev/null 2>&1; then
    sha() { sha256sum "$1" | cut -d' ' -f1; }
else
    sha() { shasum -a 256 "$1" | cut -d' ' -f1; }
fi

mkdir -p "$out"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
rows="$tmp/files.tsv"
: > "$rows"
names=()
linked=
kc=/dev/null
# the first system version whose installs have the list (anathema-rootapply SYSTEM_VERSION, docs/companion-app.md)
BOOT_FROM=0.2.0
boot_files=
at_least() { # at_least A B: is version A B or newer?
    local a b i
    IFS=. read -ra a <<< "$1"; IFS=. read -ra b <<< "$2"
    for i in 0 1 2; do
        [ "$((10#${a[i]}))" = "$((10#${b[i]}))" ] || { [ "$((10#${a[i]}))" -gt "$((10#${b[i]}))" ]; return; }
    done
}
for spec in "${specs[@]}"; do
    [[ $spec == *=* ]] || die "bad file spec $spec (want file=target[:component])"
    path=${spec%%=*}
    rest=${spec#*=}
    component=other
    if [[ $rest =~ ^(esp:[^:]+):([a-z-]+)$ ]]; then
        rest=${BASH_REMATCH[1]}
        component=${BASH_REMATCH[2]}
    fi
    [ -f "$path" ] || die "no such file $path"
    name=$(basename "$path")
    [[ $name =~ ^[A-Za-z0-9._-]{1,64}$ ]] || die "bad asset name $name"
    for n in ${names[@]+"${names[@]}"}; do [ "$n" != "$name" ] || die "two files are named $name"; done
    names+=("$name")
    case $(printf %s "$rest" | tr A-Z a-z) in esp:efi/boot/bootx64.efi|esp:anathema/xkc.bin|esp:anathema/xkernel) boot_files=1 ;; esac
    if [ -n "$kit" ] && [ "$(printf %s "$rest" | tr A-Z a-z)" = esp:anathema/xkc.bin ]; then
        rm -f "$out/$name"   # of an earlier run: nobody may upload it
        linked=$name
        kc=$path
    else
        cp "$path" "$out/$name"
    fi
    printf '%s\t%s\t%s\t%s\t%s\n' "$name" "$rest" "$(sha "$path")" "$(wc -c < "$path" | tr -d ' ')" "$component" >> "$rows"
done

# half of the repair for misaligned SSE accesses is in the loader, half in a kext, and the loader checks the collection it
# starts: one without the other is a system where Maps crashes, or none at all
has() { cut -f2 "$rows" | grep -qix "$1"; }
if has esp:anathema/xkc.bin; then has esp:EFI/BOOT/BOOTX64.EFI || die "a kext collection without its loader: the two only change together"
elif has esp:EFI/BOOT/BOOTX64.EFI; then die "a loader without its kext collection: the two only change together"; fi

if [ -n "$programs_new" ]; then
    for n in ${names[@]+"${names[@]}"}; do [ "$n" != programs.tar ] || die "two files are named programs.tar"; done
    [ "${#specs[@]}" -lt 32 ] || die "at most 32 files"
    cut -f2 "$rows" | grep -qix 'esp:anathema/xkc.bin' || die "--programs needs a kext collection for esp:anathema/xkc.bin: the list of system programs is in it"
    if [ -n "${PACK_PROGRAMS:-}" ]; then pack=("$PACK_PROGRAMS")
    else pack=(cargo run -q --locked --manifest-path "$(dirname "$0")/../../Cargo.toml" -p anathema-update --bin pack-programs --); fi
    "${pack[@]}" "$programs_new" "$programs_old" "$out/programs.tar" || die "these programs cannot go into an update"
    names+=(programs.tar)
    printf '%s\t%s\t%s\t%s\t%s\n' programs.tar programs:programs.tar "$(sha "$out/programs.tar")" "$(wc -c < "$out/programs.tar" | tr -d ' ')" programs >> "$rows"
fi

if [ -n "$system_list" ]; then
    [ -f "$system_list" ] || die "no list $system_list"
    [ -z "$programs_new" ] || die "--system already replaces programs, so --programs cannot go with it"
    [ -n "$macos_build" ] || die "--system needs --macos-version and --macos-build: the files are for one build"
    for n in ${names[@]+"${names[@]}"}; do [ "$n" != parts.json ] || die "two files are named parts.json"; done
    [ "${#specs[@]}" -lt 32 ] || die "at most 32 files"
    cut -f2 "$rows" | grep -qix 'esp:anathema/xkc.bin' || die "--system needs a kext collection for esp:anathema/xkc.bin: the list of system programs is in it"
    python3 -I - "$system_list" "$version" <<'PY' || die "$system_list is not a list for version $version"
import json, sys
m = json.load(open(sys.argv[1], encoding="utf-8"))
sys.exit(not (m["format"] == 1 and m["version"] == sys.argv[2] and m["files"]))
PY
    cp "$system_list" "$out/parts.json"
    names+=(parts.json)
    printf '%s\t%s\t%s\t%s\t%s\n' parts.json system:parts.json "$(sha "$out/parts.json")" "$(wc -c < "$out/parts.json" | tr -d ' ')" system >> "$rows"
    BOOT_FROM=0.1.2
fi

if [ -n "$kit" ]; then
    for n in "${names[@]}"; do [ "$n" != kit.tar ] || die "two files are named kit.tar"; done
    [ "${#specs[@]}" -lt 31 ] || die "at most 32 files"
    # every file of the list has to have a way to be made, or an installed system finds out after an hour of work
    python3 -I - "$kit" "$system_list" "$tmp/prepare.json" "$kc" <<'PY' || die "$kit cannot make the files of $system_list"
import hashlib, json, os, re, sys, tarfile
def no(why): print("system-update.sh:", why, file=sys.stderr); sys.exit(1)
kit, listed, dest, collection = sys.argv[1:]
listed = json.load(open(listed, encoding="utf-8"))
sums = {}
have = {}
with tarfile.open(kit, "r:") as t:
    for e in t:
        n = os.path.normpath(e.name)
        if e.isdir(): continue
        if not e.isfile() or n.startswith(("/", "..")): no(f"{e.name} in the kit is neither a file nor a folder below it")
        data = t.extractfile(e).read()
        if n.endswith("xkc.bin"): no(f"{n} in the kit: a kext collection holds Apple's kexts")
        # who built it, where: nothing for other people
        m = re.search(rb"/(?:home|Users)/(?!Shared/)[A-Za-z0-9._-]+/", data)
        if m: no(f"{n} in the kit names a home folder: {m.group().decode()}")
        if n.startswith("layer/"): sums[n[5:]] = hashlib.sha256(data).hexdigest()
        have[n] = data if n in ("recipe.json", "files.txt") else b""
for n in ("bin/anathema-core", "bin/m27aot", "recipe.json", "files.txt", "trustcache.bin"):
    if n not in have: no(f"no {n} in the kit")
r = json.loads(have["recipe.json"])
if not re.match(r"https?://[a-z0-9.-]+\.apple\.com/", r["source"]): no(f"the kit fetches from {r['source']}, not from Apple")
size = {}
rows = have["files.txt"].decode().splitlines()
start = next((i for i, l in enumerate(rows) if l.startswith("files ")), None)
if start is None: no("files.txt of the kit is not a file index")
for line in rows[start + 1:]:
    f = line.split("\t", 3)
    size[f[3]] = int(f[1])
missing = []
for f in listed["files"]:
    p = f["path"]
    if f.get("new") and not (p[1:] in r["translate"] or p in r["patch"] or p in r["copy"] or "files" + p in have): missing.append(p)
if missing: no(f"nothing in the kit makes {', '.join(missing[:5])}" + (f" and {len(missing) - 5} more" if len(missing) > 5 else ""))
# AnathemaAccel draws in software when the folders with its own mark are missing (crates/anathema-update/src/layer.rs)
layer = listed.get("layer") or {"mark": None, "files": []}
marks = {m.decode() for m in re.findall(rb"/Library/Anathema/Vulkan-([0-9a-f]{16})", open(collection, "rb").read())}
if marks != {layer["mark"]} - {None}: no(f"the kext collection wants the Metal layer {' '.join(sorted(marks)) or 'none'}, the update brings {layer['mark'] or 'none'}")
if sums != {f["path"]: f["sha256"] for f in layer["files"] if f.get("sha256")}: no("the files in layer/ of the kit are not those of the list")
unknown = [p for p in r["translate"] if p not in size]
if unknown: no(f"files.txt of the kit does not know {unknown[0]}")
download = sum(size[p] for p in r["translate"])
json.dump({"download": download, "room": download + sum(r["translate"].values()) + r["spare"]}, open(dest, "w"))
PY
    cp "$kit" "$out/kit.tar"
    names+=(kit.tar)
    printf '%s\t%s\t%s\t%s\t%s\n' kit.tar system:kit.tar "$(sha "$out/kit.tar")" "$(wc -c < "$out/kit.tar" | tr -d ' ')" system >> "$rows"
fi

if [ -n "$boot_files" ]; then
    min_from=${min_from:-$BOOT_FROM}
    at_least "$min_from" "$BOOT_FROM" || die "--min-from $min_from: a new loader, kernel or kext collection needs $BOOT_FROM or newer"
    at_least "$min_from" "$version" && die "no install could take version $version: these files need $min_from or newer, and an update must be newer than what is installed"
fi

python3 -I - "$version" "$min_from" "$notes_file" "$rows" "$out/manifest.json" "$macos_version" "$macos_build" "$tmp/prepare.json" <<'PY'
import json, os, sys, datetime
version, min_from, notes_file, rows, dest, macos_version, macos_build, prepare = sys.argv[1:]
notes = open(notes_file, encoding="utf-8").read().strip() if notes_file else ""
files = []
for line in open(rows, encoding="utf-8"):
    name, target, sha, size, comp = line.rstrip("\n").split("\t")
    files.append({"name": name, "target": target, "sha256": sha, "size": int(size), "component": comp})
m = {"format": 1, "version": version,
     "released": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%d"),
     "notes": notes}
if min_from:
    m["min_from"] = min_from
if macos_build:
    m["macos"] = {"version": macos_version, "build": macos_build}
if os.path.exists(prepare):
    m["prepare"] = json.load(open(prepare))
m["files"] = files
with open(dest, "w", encoding="utf-8") as f:
    json.dump(m, f, ensure_ascii=False, separators=(",", ":"))
PY

openssl pkeyutl -sign -inkey "$key" -rawin -in "$out/manifest.json" -out "$tmp/sig.bin"
[ "$(wc -c < "$tmp/sig.bin" | tr -d ' ')" = 64 ] || die "signature is not 64 bytes, is $key an Ed25519 key?"
base64 < "$tmp/sig.bin" | tr -d '\n' > "$out/manifest.json.sig"
echo >> "$out/manifest.json.sig"

# check it against the matching public key before anyone uploads it
openssl pkey -in "$key" -pubout -out "$tmp/pub.pem"
openssl pkeyutl -verify -pubin -inkey "$tmp/pub.pem" -rawin -in "$out/manifest.json" -sigfile "$tmp/sig.bin" >/dev/null \
    || die "the signature does not verify"

echo "system-update-v$version assets in $out (signature verified):"
{ echo manifest.json; echo manifest.json.sig; for n in "${names[@]}"; do [ "$n" = "$linked" ] || echo "$n"; done; } | while read -r f; do
    printf '  %s (%s bytes)\n' "$f" "$(wc -c < "$out/$f" | tr -d ' ')"
done
[ -z "$linked" ] || echo "  $linked is not there: every Mac links it, only its hash is in the manifest"
