# Release checklist

Releases are made as drafts and published by hand. The update key stays on the machine that signs; it never goes to CI
or git.

## Once, before the first update can install

- [ ] `tools/release/sign-revoked.sh` (makes the draft `revoked` release with serial 1, both lists empty)
- [ ] Publish the `revoked` release, not marked as latest. The app and the update helper refuse every update until it
      is public ([why](companion-app.md#withdrawn-updates)).

## Every installer release

- [ ] The version is the same everywhere (a test in `crates/anathema-flash` names the places), and `MIN_APP` in
      `installer-release.yml` is raised if older apps would write this installer wrong
- [ ] The draft `installer-vX.Y.Z` holds the three apps, the source, `SHA256SUMS` and `installer-manifest.json`.
      `anathema-flash` is inside the apps and is not offered on its own
- [ ] `tools/m27/gui/e2e.py IMAGE.img TARGET --out DIR --card venus --license-sha256 HEX` with the installer's image
      passes: a whole installation, two starts, and a third in which the graphics card has to draw the desktop
- [ ] `CARD_TEST=DIR tools/release/add-image.sh installer-vX.Y.Z FILE...` with the image, its `.zip` file and licence pack
      (the pack needs this checkout's `THIRD_PARTY_CRATES.txt`; the script refuses one without it)
- [ ] `tools/release/sign-sums.sh installer-vX.Y.Z` (refuses a draft with files that are not in `SHA256SUMS`)
- [ ] Try the downloaded apps, then publish

## Every system or app update

- [ ] A system update's version is higher than that of the newest installer: an installed system is named after the
      installer that made it
- [ ] Build and sign with `tools/release/system-update.sh` or `app-update.sh` (step by step: [app-release.md](app-release.md), [system-release.md](system-release.md))
- [ ] The order: `revoked`, then `app-vX.Y.Z`, then `system-update-vX.Y.Z`
- [ ] App update: `tools/release/check-app-update.py` says it would be accepted, before publishing and with `--online` after
- [ ] The `revoked` release is published

## The drivers

`tools/m27/kext` is a submodule. A release has to stay buildable from its tag.

- [ ] The pinned commit is on the `main` of [anathema-drivers](https://github.com/summythq/anathema-drivers) (never
      force push that branch), and it gets a tag there:
      `git -C tools/m27/kext tag anathema-X.Y.Z && git -C tools/m27/kext push origin anathema-X.Y.Z`
- [ ] The release carries the whole source with the drivers in it: `tools/release/source-tarball.sh OUT.tar.gz` (the
      release workflows do it). The "Source code" links GitHub adds by itself leave the drivers out.

## Withdrawing a version

- [ ] `tools/release/sign-revoked.sh --system 1.2.3 --live` (or `--app`, `--drivers`). Earlier entries are kept.

## Before publishing an installer

Learned with 0.1.0 to 0.1.2. All of it, for the exact files that will be published. If one file changes, do it again.

- [ ] One full install of that image in a virtual machine, beside another system: the other system's drive unchanged,
      five starts into the chosen system, macOS to the desktop.
- [ ] The repair of an install made by the previous version.
- [ ] Two real PCs, at least one with the other system the notes make promises about. A virtual machine does not show
      what firmware does (a black screen after the start menu showed only on a Dell XPS 8700).
- [ ] The new app downloads the new image. 0.1.1's app fetched the image of 0.1.0, and its testers tried the wrong one.
- [ ] A USB drive written by each app on real hardware. A test on a file does not show what Windows or a Mac does to a
      drive.
- [ ] What was not tested is written in the notes.

## Image and licence archive

Run on a Linux machine, from a clean checkout of the release commit. Every kext, the Metal layer and its drivers come from
that one checkout: the kext finds only the layer of its own build (`tools/m27/metal/mark.sh` prints the mark both carry).

What it needs besides Rust: clang, lld, llvm, cmake, ninja, meson, glslc, git, curl, bubblewrap, Python with mako and yaml,
about 25 GB in `WORK`. LLVM may be any 23.1.x: the first run builds LLVM 23.1.5 for macOS
from its sources, and its `llvm-tblgen` too when the machine has another version (half an hour on a busy PC).

```sh
export WORK=/big/work SDK=/big/work/sdk/MacOSX.sdk JOBS=8     # tools/m27/kext/fetch_kernel_headers.py makes the SDK folder
cargo build --release -p anathema-kc && export KEXTLD=$PWD/target/release/anathema-kextld

# 1. every kext, the Metal layer, its drivers (Venus, lavapipe, NVK)
tools/release/parts.sh /big/parts
# 2. core and loader built, the parts put in
tools/release/engine-bundle.sh OLD.tar.gz NAME /big/bundle --parts /big/parts
# 3. the image, then the release files
tools/m27/gui/image/pack-from-bundle.sh /big/image --bundle /big/bundle/NAME.tar.gz --br-out BUILDROOT_OUTPUT
CARD_TEST=DIR tools/release/add-image.sh installer-vX.Y.Z IMAGE.img.zst LICENSES.tar.zst
```

- [ ] Step 1 ends with `parts.sh: N parts of COMMIT, Metal layer MARK` and COMMIT is the release commit
- [ ] Step 2 ends without an error, and `CHANGED.txt` says nothing you can't explain. It refuses when the translator or the
      companion app changed since OLD: then OLD must be a new full bundle, and step 2 is repeated with it
- [ ] The same check by hand, on any bundle or image folder: `anathema-core assets --assets DIR`. It names a missing kext, a
      missing or incomplete Metal layer, and a layer that is of another build than `AnathemaAccel.kext`
- [ ] Every kext of ours was built now, from this source, not copied from an earlier round, also those without a change:
      `python3 tools/release/check-kexts.py --assets DIR COLLECTION FOLDER...` on the assets, the linked collection and the folders of the kexts
      just built ends with `all N kexts of ours in the collection are the ones just built, and none that ships is missing`
- [ ] No name or path of the builder in the parts, packages unpacked too (no output is good):
      `for f in /big/parts/assets/*.tar.gz; do d=$(mktemp -d); tar xzf "$f" -C "$d"; grep -rla "$HOME" "$d"; done; grep -rla "$HOME" /big/parts/assets`
- [ ] In a system installed from the image: `ls -d /System/Library/Extensions/AnathemaMetal-*/Contents/Resources/Vulkan`
      shows one folder, with MARK, and `ls /Library/Anathema` no `Vulkan-*`

Step 1 ran on December 23 (22 minutes on 8 threads, with the finished LLVM) and gave the same bytes as an earlier build
on another machine. Step 2 ran with an old bundle relabelled for the test. **Step 3 was not run while writing this.**

The scripts say at the top what they need and what they check. The licence list must include every Rust crate
(`python3 tools/notices/crates.py --check`, run on December 23).

## The Mac file by hand

GitHub often has no Mac runner. Then build the Mac download on your own Mac, with paths remapped so that no file
names your home folder.

The app holds `anathema-flash` for both Macs, so build that first. It needs only the Command Line Tools:

```sh
VERSION=0.2.0
export RUSTFLAGS="--remap-path-prefix=$HOME=/build"
rustup target add aarch64-apple-darwin x86_64-apple-darwin
for t in aarch64-apple-darwin x86_64-apple-darwin; do cargo build --locked --release -p anathema-flash --target $t; done
mkdir -p bin out
lipo -create target/{aarch64,x86_64}-apple-darwin/release/anathema-flash -output bin/anathema-flash
codesign -s - -f bin/anathema-flash
```

The app needs Xcode (the Command Line Tools alone stop on SwiftUI's macros). **Not run while writing this list:**

```sh
OUT="$PWD/app" VERSION="$VERSION" installers/macos/make-app.sh --flash "$PWD/bin/anathema-flash"
ditto -c -k --keepParent app/Anathema.app "out/Anathema-macos-$VERSION.zip"
installers/check-licenses.sh "out/Anathema-macos-$VERSION.zip"
```

Then look for home folders inside the zip. No output is good:

```sh
for f in out/*.zip; do t=$(mktemp -d); ditto -x -k "$f" "$t"; grep -r -a -l -e /Users/ -e /home/ "$t"; rm -rf "$t"; done
```

## Checking the files

In a folder with every file of the release and `SHA256SUMS`, downloaded again from the draft (run on December 23 with
the 0.1.2 files):

```sh
shasum -a 256 -c SHA256SUMS
```

`sign-sums.sh` needs the key, so it runs only on the machine that holds it. The draft's target must be the commit the
files were built from.

## The text of the notes

- The warning a person needs first goes first, for example "read this if your PC has Windows or Linux that you need".
- Say what was tested and on what: virtual machines, which real PCs. Say what was not.
- Only real PCs count as real PCs. No names of testers without asking them.
- Plain words and short sentences. Say what to do, not only what is wrong.
- Keep the security warning in the known issues while privacy permissions don't protect.
- The notes, the website's [help page](https://anathema.summyt.net/help/) and [troubleshooting](troubleshooting.md) say
  the same things.
