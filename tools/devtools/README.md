# devtools: Apple's command line tools and Homebrew on Anathema

For a Mac running Anathema 27.3 on an Intel or AMD processor, pasted into Terminal by an administrator.

**Not to be used yet:** the archive with our parts (address and hash in `install.sh`) isn't uploaded, so the script stops at that download.
The line to paste comes back here and in `tools/README.md` with the upload.

It shows Apple's licence, and goes on only after you typed `AGREE`. Then it asks whether you want Homebrew. It downloads
about 450 MB and needs 17 GB free while it works; 7 GB stay in use. Apple makes these tools for Apple silicon only, so your Mac
translates them once, which takes 20 minutes to 2 hours depending on the processor (the whole installation took an hour in a virtual
machine with 6 cores and 8 GB of memory). If it is interrupted, paste the line again:
it goes on where it stopped.

**You add this yourself, by your own choice.** Nothing of Apple's tools is in Anathema's images, its installer, its releases or
this repository, and no file of macOS itself is replaced.

**An optional add-on, tried only in virtual machines so far**, not on a real PC.

## What you get

| | |
|---|---|
| Command Line Tools 27.3 | clang, Swift 6.4, SwiftPM, lldb, clangd, sourcekit-lsp, git, make, python3 and the rest, in `/Library/Developer/CommandLineTools` |
| macOS 27.3 SDK | C, C++, Objective-C, Swift, AppKit, SwiftUI |
| Homebrew, if you say yes | in `/usr/local`, its usual place on Intel, set up the way its own installer does it |

Apple's packages come from Apple's servers, Homebrew from its own, and one archive from this project's releases: the translator,
and the pieces Apple has for Apple silicon only (`debugserver` from LLVM, Swift's compatibility libraries, both built from their
open sources; licences in the archive). The size and sha256 of each file are fixed in the script, and Apple's signature on each
of its packages is checked before anything is unpacked.

## What is different from a normal installation

- The programs are translated on your Mac by m27aot, the translator Anathema uses for macOS itself, and signed ad hoc.
  The address sanitizer's library is not translated.
- **One text file of the SDK is changed on your Mac**, so that SwiftUI's `@State` compiles. The 27.3 SDK declares `State` twice, as
  the property wrapper earlier SDKs have and as a macro whose program comes with Xcode only. The script takes the macro's three
  declarations out of `SwiftUICore.swiftinterface` for Intel, and only if the file looks exactly as expected. Apple's file stays
  beside it as `x86_64-apple-macos.swiftinterface.apple-original`. The way back, and forward again:

  ```
  /bin/bash "/Library/Application Support/Anathema Developer Tools/install.sh" --state-macro off
  /bin/bash "/Library/Application Support/Anathema Developer Tools/install.sh" --state-macro on
  ```
- **One check of ours is relaxed, for debuggers.** m27aot refuses executable memory that a translated program asks for at run time.
  It now applies that to the program's own memory only. A translated debugger may therefore make another program's pages
  executable again after it wrote a breakpoint. Whether it may touch the other program at all is still up to macOS, which asks
  for the debugger entitlement or `sudo` as on any Mac.
- `swift` is started through a small program that tells Apple's compiler which processor it builds for.
- The entry by which macOS knows the tools' version (`pkgutil --pkg-info com.apple.pkg.CLTools_Executables`) is written by this
  script, not by Apple's installer. Homebrew reads it.
- **Don't let Software Update install newer Command Line Tools**, and don't follow a program's advice to run
  `xcode-select --install`: Apple's own run on Apple silicon only. Use a newer version of this script.
- Homebrew's own installer stops on Intel processors. This script does the same steps by hand. Homebrew itself isn't changed.
- `sudo` never runs Homebrew. Folders in `/usr/local` that belong to root stay root's; Homebrew's group may add to them, but
  not replace root's files.

## What doesn't work

- Macros whose programs come with Xcode only: `#Preview`, SwiftUI's `@Entry` and `@Animatable`, SwiftData's `@Model` and `@Query`,
  `@Generable`, and those of TipKit and AppIntents. `@Observable` and the other macros in the tools work.
- Python packages with compiled parts (native wheels, numpy for example) in the `python3` of these tools, which is a translated
  program. Use a Python made for Intel for them, such as Homebrew's `python@3.14`.
- `createml` and `xcindex-test`.
- The address sanitizer (`-fsanitize=address`).
- `swift --version` names arm64 as its target. Programs are built for Intel all the same.
- Over ssh, lldb debugs programs you built for debugging; others need `sudo`. Debugging from the desktop is untested.
- Swift programs that use `Span` and are to run on macOS older than 26.
- Homebrew on Anathema 0.1.5 and older: `brew` stops at its own sandbox check. The script tests that. Where the check fails it
  installs only the tools and says so.
- Formulae that need the full Xcode and have no ready-made package for Intel: asccli, ascelerate, blueutil, ccmux,
  chisel, dart-sdk, dartaotruntime, deno, dosbox-x, dotnet, draw-things-cli, duck, envoy, fastlane, gfxutil, iblinter,
  imagesnap, ios-deploy, lispkit, macvim, mockolo, mtoc, nef, ocmtoc, openj9, openjdk@17, openjdk@21, openjdk@25,
  peekaboo, periphery, planck, protoc-gen-grpc-swift, qt@5, qtwebengine, sing-box, skip, sourcekitten, sourcery, swift,
  swift-format, swift-protobuf, swift-section, swiftdraw, swiftlint, swiftly, terminal-notifier, unar, v8, vapor,
  vcfexpress, vulkan-tools, xclogparser, xcode-kotlin, xcodegen, xcp, xcresultparser, xcsift, xctesthtmlreport.

## Homebrew on Intel

[Homebrew's support page](https://docs.brew.sh/Support-Tiers) puts Intel in Tier 3: it "has stopped building new bottles for
Intel systems, and will remove the ability to run Homebrew on Intel systems in or after September 2027". On 30 December 2026
1,106 formulae have a ready-made package for every system and 2,940 one for Intel; for 4,598 there is none, and brew builds
them here (counted that day in Homebrew's own list, <https://formulae.brew.sh/api/formula.json>: the 8,644 formulae that are
not disabled, by their bottle files; the two lists above are from the same count). Ready-made for example: jq, tree, htop.
Built here: xz, ripgrep, openssl@3, python@3.14, cmake, git, node, ffmpeg, go, rust. The large ones take hours.

## Undo

```
/bin/bash "/Library/Application Support/Anathema Developer Tools/install.sh" --uninstall
```

It puts Apple's text file back, removes the files it installed and nothing else, and asks separately about Homebrew. Settings and data that Homebrew's
packages keep in `/usr/local/etc` and `/usr/local/var` stay, and it names them (`ca-certificates` for example). So do your own
Homebrew settings in `~/.homebrew`, and `~/.bundle`, which `brew test` fills and other Ruby programs use too. Tools or an Xcode
that were there before are never touched: if there are any, the script says so and stops.

## Without questions

`--accept-license` works only together with `--license-sha256 SUM`, the sum of the text you accepted before; the text is still
printed. `--homebrew yes` or `no` answers the other question. Exit codes: 1 failed, 2 wrong option, 3 licence not accepted,
4 other tools are there, 5 tools installed, but this version of Anathema can't run Homebrew yet.

## Tests

`python3 tools/devtools/test_devtools.py` runs the script on Linux or macOS with stand-ins for Apple's programs and planted faults.

## For developers

`parts.sh` packs our archive and prints its row for `install.sh`; `debugserver.sh` and `compat.sh` build the pieces from LLVM's and
Swift's sources; `swift-frontend.c` is the starter; `state-macro.pl` and `prebuild.pl` are kept on the user's Mac.
