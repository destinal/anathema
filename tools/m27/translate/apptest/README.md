# App test for arm64 app translation

Runs many real Mac apps, translated from arm64 to x86_64 by m27aot (Cranelift backend), in a test machine and
records what breaks, so translator, runtime and bridge gaps show up in bulk instead of one app at a time.
It sits beside the in-guest translation daemon (`crates/anathema-translate`, `tools/m27/translate/`, PR #197) and
uses the same m27aot command line; it does not replace the daemon.

Everything but the test machine runs on Linux. No Apple tools, no Mac. Downloads, unpacked apps and translations stay in the lab folder
(`LAB`), never in the repository.

## Pieces

| file | does |
|---|---|
| `catalog.py` | builds `LAB/catalog.json` from Homebrew's public cask API: one `.app` from a GitHub release, no `.pkg`, no kext/system extension/driver/VPN, sizes by HEAD request, licences from the GitHub API; only open licences are tested |
| `prepare.py` | downloads one app (sha256 checked), unpacks it (bsdtar; 7-Zip for `.dmg`), lists every Mach-O (archs, role, encrypted, notable libraries), thins a universal app to its arm64 slices |
| `translate_host.py` | m27aot on the host for every arm64 file, with the daemon's options (`--backend cranelift --name --report --work`, `--ident` only when unsigned) |
| `runapp.py` | pushes the app to the machine (as a tar: `anthem push` drops symlinks), opens it as the logged-in user, probes at 15/30/60 s, sends Cmd+, after 30 s, screenshots, quits, collects crash reports, unified-log errors and the m27aot lines of the serial console; `--mode guest` translates inside the guest with the daemon instead |
| `guest/at.sh`, `guest/wins.js` | the guest half (root through adb): install, launch, probe (window list from CoreGraphics), quit, logs, clean |
| `classify.py` | outcome per app (skip, translate-fail, void, launch-fail, crash, exited, hung, no-ui, runs), failure signatures grouped across apps, `LAB/results.md` and `LAB/results.csv` |
| `labvm.sh` | the test machine up/down/reset under the shared VM slot script; QEMU at nice 0 |
| `batch.sh` | one app after another: prepare, translate, run, classify, clean up; resets the machine every 20 apps and after a guest panic |

## Try it on one small app (host half, 5 minutes, no test machine)

This much needs only Linux, `bsdtar`, `7z`, `python3` and an m27aot build. It shows the app translates and that
nothing but m27aot's output is x86 code.

```sh
# 1. m27aot with the Cranelift backend, and its runtime beside it
cd tools/m27/aot && cargo build --release --features cranelift      # Rust 1.99.1, see the repo's toolchain pin
mkdir -p $LAB/bin $LAB/tmp && cp target/release/m27aot $LAB/bin/
$LAB/bin/m27aot --build-rt $LAB/bin/rt                               # needs M27AOT_LIBCXX_INC, see rt/sdkfree/fetch-libcxx.sh
# 2. a catalog with one app: a JSON list, fields as in catalog.py's output (token, name, version, licence, url, sha256, app)
cat > $LAB/catalog.json <<'EOF2'
[{"token":"lunarbar","name":"LunarBar","app":"LunarBar.app","version":"1.10.1","licence":"MIT","size":2004292,
  "url":"https://github.com/LunarBar-app/LunarBar/releases/download/v1.10.1/LunarBar-1.10.1-apple-silicon.dmg",
  "sha256":"20bbb944baaf68e32a77f87cbfca908cfb3a1459d5f1d9bad50566725c42e37b"}]
EOF2
export TMPDIR=$LAB/tmp
python3 -I prepare.py        $LAB lunarbar      # download, sha256, unpack, thin: "arm64-only, 1 Mach-O, 1 to translate"
python3 -I translate_host.py $LAB lunarbar      # m27aot on every arm64 file: "Contents/MacOS/LunarBar: ok in 2.0s"
python3 -I verify.py         $LAB lunarbar      # x86 proof: "verify host: ok (1 Mach-O, 0 failing, 0 arm64 left)"
file $LAB/apps/lunarbar/test/LunarBar.app/Contents/MacOS/LunarBar     # x86_64; the thin/ copy beside it is arm64
```

`LAB` is any empty folder outside the repository. The expected lines above are what a run printed (host half only,
2026-12-24, with an older m27aot kit build; the app was not started on that run).

## Setup for the full run (needs a macOS 27 test machine)

The guest half drives the machine with the `anthem` command line (`anthem adb|push|pull|qmp|screenshot|start|stop`
in `runapp.py` and `labvm.sh`). If your machine is controlled another way, replace the small `VM` class at the top
of `runapp.py` and the calls in `labvm.sh`; everything else is plain Python and shell.

1. m27aot and `LAB/bin/rt` as above. For `--mode guest` also `LAB/kit/` with `anathema-translated` (PR #197), the
   macOS m27aot (`cross/build-darwin.sh`) as `m27aot` and the same `rt/`.
2. A desktop test machine from a `--test-vm --test-autologin` build (adb as root, the user logged in). Its stick runs
   with `snapshot=on`, so a reset throws away whatever the apps did. Give it a blank second disk and format it once
   in the guest (`diskutil eraseDisk JHFS+ Scratch GPT disk0`): the harness works on `/Volumes/Scratch` (the system
   volume has little room). If the user is locked out at the login window, set `GUEST_PASSWORD`.
3. `python3 catalog.py build LAB` (the whole Homebrew cask list, filtered; slow, uses the GitHub API) or your own
   `catalog.json`; then `batch.sh TOKEN...` or `batch.sh $(python3 catalog.py next LAB 10)`.
4. `python3 classify.py LAB` writes `LAB/results.md` and `results.csv`. `LAB/overrides.tsv` (`token<TAB>outcome<TAB>reason`)
   keeps by hand what logs cannot show; `known-causes.tsv` (regex, cause) names failure signatures once diagnosed.

Environment for `batch.sh`/`runapp.py`/`labvm.sh`: `LAB`, `M` (machine name), `ANTHEM_WORK`, `ANTHEM_QEMU`
(QEMU binary name, default `qemu-system-x86_64`); `VMSLOT` only if your host hands out machines through a slot
script (take/bind/release), `M27AOT` for another m27aot path, `MODE=host|guest|both`, `KEEP`, `KEEP_MAX_MB`.

Outcomes in the results: `runs` (window seen at 60 s), `runs-menubar` (only a status item; those are not placed on
current images, known issue D6), `one-shot`, `no-ui` (alive, nothing drawn), `exited`, `crash`, `hung`, `launch-fail`,
`translate-fail`, `void` (guest panicked; retried once), `invalid-x86` (a Mach-O that m27aot did not write; never
launched), `skip`, `not-run` (translated, not started).

## Notes

- Universal apps are tested by thinning every Mach-O to its arm64 slice; `kind` in the results says which apps are
  arm64-only and which were thinned.
- A run during which the guest panicked or rebooted is `void` and retried once after a reset; it says nothing
  about the app.
- Crash details from the m27aot runtime (symbolized backtrace, exception, abort message) are switched on per app
  with `open --env M27AOT_CRASH_DETAIL=1`.
- **Test machine only:** before each app starts, `at.sh grant` allows Accessibility, Input Monitoring, PostEvent,
  Screen Recording and Automation (System Events, Finder) for its bundle id in the TCC databases; the rows are
  removed after the run. This is a deliberate relaxation of a privacy check for testing and must never reach
  tester images. Other prompts (local network, ...) are recorded and dismissed with the default (Escape).
- Menu bar status items are not placed on current images (known issue D6: no MenuBarAgent); an app whose only UI is
  such an item is `runs-menubar`, not a failure. Apps that exit 0 at once with no crash are `one-shot`.
- Mac App Store apps are not used: they are FairPlay encrypted and need an Apple ID.
