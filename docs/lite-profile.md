# Light macOS: lite-test, lite-min and lite

Three light versions of the same 27.3 (26C62) system. Nothing is removed from the disk: launchd jobs are switched off in
launchd's own override files, and `launchctl enable` with a restart brings each back. **All opt-in: never the default,
never part of a release.**

| | lite-test | lite-min | lite |
|---|---|---|---|
| for | tests that need a desktop but not everything | one app's window, clicks, graphics | small old PCs |
| made by | switching off what no test can miss (`test` lines of `lite.list`) | switching off everything that is not in `min.list` | all lines of `lite.list` |
| look | as the standard | no wallpaper, light menu bar | Dock hidden, few effects |
| AMFI, trust list, Sandbox, Quarantine, TCC, Gatekeeper, securityd, trustd | on | on | on |
| XProtect, Endpoint Security, firewall | on | **off** | **off** |
| crash reports | on | on | **off** |

- [`lite.list`](../tools/m27/r273/lite/lite.list): what goes off for lite-test and lite, each line with what breaks without it.
- [`min.list`](../tools/m27/r273/lite/min.list): what stays for lite-min, each line with what needs it. A job a new build no longer has is an error.
- On a disk that isn't running, or on the few files of it:
  `anathema-media m27-profile TREE --profile lite-test|lite --list lite.list --user NAME`, or
  `--profile lite-min --list min.list --jobs-from DIR`.
- On a running system (lite-test and lite), as root: `sh lite-apply.sh lite`, then restart; `lite-apply.sh --undo lite` takes it back.

## Security checks they relax

`lite` switches these off; `lite-min` too, because they are not in its list. `lite-test` changes none of them, and a test
(`lite_test_leaves_what_a_test_must_see`) refuses a list where it would.

- XProtect (malware scans): `com.apple.security.xprotectd`, `com.apple.XProtect.*`
- Endpoint Security (third-party security tools): `com.apple.endpointsecurity.endpointsecurityd`
- the application firewall: `com.apple.alf`
- certificate revocation updates: `com.apple.ValidUpdater`
- smart cards: `com.apple.ctkd`, `com.apple.CryptoTokenKit.ahp*`, `com.apple.ifdreader`
- Kerberos and enterprise sign-on: `com.apple.GSSCred`, `com.apple.Kerberos.digest-service`, `com.apple.AppSSO*`
- fraud defence and shared web credentials: `com.apple.frauddefensed`, `com.apple.swcd`
- `lite` only: crash reports. Not a check, but it hides what crashed.

## Numbers

QEMU, 26C62, standard VGA (WindowServer draws with the CPU), 4 CPUs, 6 GB unless said. **Taken on busy machines (load 38 to
60 on 20 threads), one start each:** good for comparing the columns, not as speeds.

| | standard | lite-test | lite | lite-min |
|---|---|---|---|---|
| launchd jobs switched off | 0 | 130 | 193 | 810 of about 900 |
| processes, quiet desktop | 380 | 288 | 210 | about 90 |
| memory used (`top`) | 4.3 GB | 3.0 GB | 2.5 GB (of 3) | 1.65 GB (of 3) |
| from the password to a usable desktop | 204 s | 66 s | 42 s | not taken the same way yet |
| until the CPU is quiet (60 s below 0.3 threads) | 597 s | 153 s | 124 s | not taken the same way yet |
| CPU seconds spent until then | 1239 | 182 | 104 | not taken the same way yet |
| CPU over 10 quiet minutes, whole VM | 0.07 threads | 0.07 threads | 0.05 threads | not taken yet |
| own memory of a copy of a saved VM (standard and lite-test on an AMD laptop, lite-min on an Intel PC): idle 2 min | 248 MB | 388 MB | | 129 MB |
| ... with TextEdit / with Safari too | 1779 / 2018 MB | 1425 / 1475 MB | | 629 MB / 1508 MB |
| least memory that still ran all nine test apps | 3 GB, 48 MB left | not tried below 3 GB | | 2 GB (first version), 562 MB left |

In December the standard image never became quiet (24.7 % idle after 10 minutes, 106 crash reports in 34 minutes). That is
fixed: an idle standard system now needs as little CPU as a light one. What is left to gain is memory and the first ten
minutes after a login.

### What each part costs on the standard image

Resident memory and CPU time of the processes 21 minutes after the start, by the groups of `lite.list` (shared pages are
counted in each process, so the sum is more than the memory used).

| Part | processes | MB | CPU seconds |
|---|---|---|---|
| Siri, Apple Intelligence, predictions | 24 | 414 | 173 |
| iCloud, accounts, App Store | 26 | 294 | 19 |
| widgets (their extensions, chronod) | 14 | 304 | 18 |
| Spotlight, with its index stores | 6 | 200 | 1200 |
| drawing of app icons (iconservicesagent, first login) | 1 | 74 | 182 |
| AirDrop, Handoff, AirPlay ... | 8 | 103 | 8 |
| cameras, printing, game controllers, Night Shift ... | 17 | 113 | 6 |
| media analysis, FaceTime, location history | 6 | 92 | 6 |
| XProtect, Endpoint Security, smart cards, Kerberos | 10 | 82 | 2 |
| Notification Center | 1 | 58 | 4 |
| telemetry | 8 | 55 | 2 |
| Screen Time, device management | 7 | 52 | 2 |
| crash reports | 8 | 33 | 1 |

What lite-min drops beyond that, each measured in the running desktop: Control Center and clock 61 MB, wallpaper (agent and
two extensions) 56 MB, AccessibilityUIServer 36 MB, SystemUIServer 34 MB, Wi-Fi agent
and airportd 43 MB, talagentd 16 MB. kernelmanagerd and its helper (39 MB, 20 CPU seconds of every start) stay only for
the pictures of disks: without them everything else worked.

### The way down to lite-min

Cold starts on a busy PC, 3 GB, 60 s after the login; processes without the measuring shell.

| Step | processes | memory used | seen |
|---|---|---|---|
| keep list of 104 jobs | 125 | 2.0 GB | full desktop |
| without wallpaper, Control Center, notifications, accounts, sound ... | about 91 | 1.7 to 1.9 GB | desktop is black: menu bar text is black on black, so `reduceTransparency` |
| without corebrightnessd | | | the display stays dark |
| without storagekitd | | | the login screen never comes |
| without WindowManager | 91 | 1.95 GB | the Dock crashes once at login, comes 40 s late |
| without kernelmanagerd, colour services, usermanagerd | 81 | 1.5 GB | all there |
| without logind | | | no login window |
| without secd, smd, Gatekeeper's question window | 76 | 1.5 GB | all there |
| without names (mDNSResponder), fseventsd, coreauthd | 71 | | desktop there, no names in the network |
| without MenuBarAgent | 69 | 1.85 GB | no menu bar |
| without filecoordinationd | | | TextEdit can't open documents |
| without ContainerMigrationService | | | Preview and other sandboxed apps end at once at their first start, without a crash report |
| without kernelmanagerd | | | disks have no icon |
| **the list as it is** (91 jobs): network names, keychain, file coordination, versions, sound, save panels, kernelmanagerd, the CPU renderer's compiler, spelling back | about 90 | 1.65 GB | documents open and save, copy and paste, Safari with video |

Fewer than about 65 is not possible while Finder and Dock run: launchd, the log, security, disks and accounts are 30; six
programs run once for each user id (`distnoted`, `cfprefsd`, `trustd`, `tccd`, `lsd`, `secinitd`, 17 in all); Finder, Dock, menu
bar, windows and input bring 20 with their own helpers.

## What may be tested on which

The same scripts ran on the standard image and on lite-test (saved VMs, 2026-12-23).

| Kind of test | lite-test | lite-min | must be the standard |
|---|---|---|---|
| an app's window, typing, menus, dragging, save panel | yes: same result | yes: same result | |
| an app starts, works, crashes: nine apps (Finder, Terminal, TextEdit, System Settings, Calculator, Preview, Safari, one Intel, one translated) | yes: same verdict for all nine, the crashes of Preview and of the translated one too | yes: same verdict but for Preview, which ended at once; fixed since | |
| every app is started for 8 s (66 apps): stays or ends | not compared on one machine yet | 64 the same, both on one Intel PC; Siri AI ends, Games ended once (it is unstable without Metal on the standard too) | windows that come late on a busy machine |
| text in six scripts, image, video, WebGL in Safari (self-check page) | yes: same numbers | yes: same numbers | |
| a program that crashes leaves its report | yes | yes | |
| settings pages | yes for 50 of 53 pages (each opened and photographed on both) | no | Spotlight (loads for ever), Software Update ("unable to check"), Screen Time (its extension crashes) |
| screenshots compared with the standard | yes, but no widgets on the desktop | no: no wallpaper, other menu bar | |
| graphics suites in one program | not run yet | not run yet | until they agree |
| sound | not tried | not tried (the service is there) | until tried |
| notifications | the service is there, not proven | no | until proven |
| Spotlight, Siri, iCloud, App Store, AirDrop, widgets, Time Machine | no | no | yes |
| first login, login time, idle CPU, memory | no | no | yes |
| crash census, "0 crashes" of a session | no | no | yes |
| security checks (XProtect, Endpoint Security, firewall) | yes | no | |
| any claim about a release | no | no | yes |

### Known differences

- lite-test: Finder's Recents says "Loading ..." for ever and search finds nothing (Spotlight is off); no widgets; Siri,
  iCloud, App Store sign-in, Handoff, AirDrop, Time Machine do nothing.
- lite-test, settings: Spotlight and Software Update have no service to ask, the Screen Time extension crashes without its
  agent; Login Items lists the test shell's own jobs.
- lite-min, besides that: no wallpaper, clock, Control Center, notifications, printing, Wi-Fi menu.
- Not theirs, the standard has it too: folders on the desktop without an icon, documents with only a corner of theirs,
  example.com in Safari without three of its paragraphs.
- lite: see the notes in `lite.list`; no crash reports, notifications, printing, cameras or game controllers; the Dock hides.
- Tried and put back in lite: `com.apple.BTServer.cloudpairing`; without it audiomxd asks for a Bluetooth service in a tight
  loop (66 % of a CPU, launchd 27 %, configd 19 %).

## Which small PCs would suit it

Nothing here has been tried on such a PC yet. It is a reading of what the drivers cover.

| Class | Examples | Fits? | What is missing |
|---|---|---|---|
| business mini PC, 2013 to 2020 | OptiPlex 3020M to 7070M, EliteDesk 800 G1 to G5 Mini, ThinkCentre Tiny | best first target: SATA or NVMe, Intel or Realtek Ethernet, 4 cores or 4 threads, 8 GB | Metal on the Intel GPU; desktop is drawn by the CPU |
| mini PC with an N95/N100/N305 | Beelink, GMKtec, 8 to 16 GB, NVMe or SATA | probably: AVX2, Realtek or Intel 2.5G Ethernet | hybrid-free Alder Lake-N has not been started once; no driver for its GPU, firmware picture only; audio codec unknown |
| 12 to 14 inch business laptop, 2014 to 2020 | ThinkPad X250 to X390, Latitude 5000/7000 | probably, with an Intel Wi-Fi card of the AX200 family or 9260/9560 | Wi-Fi cards before the 9000 series, touchpads and brightness on real machines (QEMU models only so far), sleep |
| cheap netbook or 2-in-1, Celeron/Pentium N, 4 GB, eMMC | HP Stream, Lenovo 100e/300e, Chromebook class | no | **eMMC and SD (no SDHCI driver)**, sound over I2S/SOF, Realtek/MediaTek Wi-Fi of that class; Celerons before Alder Lake-N have no AVX (not tried whether 27 runs without) |
| x86 tablet | Surface Go, Surface Pro 4 to 7 | no | touch screen and pen, type cover on some, Marvell Wi-Fi, eMMC in the small ones, screen rotation, no keyboard at the login |

Also open for all of them:

- **Disk:** the installed system takes about 27 GB; 64 GB is the least that leaves room, 32 GB eMMC does not. Leaving out
  programs nobody starts here (Siri, News, Photos analysis ...) has not been looked at.
- **Memory:** see the table above; 4 GB carries `lite` with a browser, not much more.
- **Two threads:** 27.3 panicked at once in a VM with one core and two threads on an AMD host ("Zero divisor: topoParm", CPU
  topology). Whether a real dual-thread PC does the same is not known. Test this first.
- **Battery:** nothing has been measured. The idle CPU time in the table is the best hint so far.
