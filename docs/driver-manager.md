# Driver manager: the interface between the engine and its users (app page, Terminal)

Version 1, 2026-12-24. The engine is [`crates/anathema-driver`](../crates/anathema-driver/src/lib.rs); how to use it: [adding a driver](adding-drivers.md). Changes are listed at the end. **All answers are codes**; the app writes its own words, the
suggested English is only what the Terminal tool prints.

## 1. Pieces
| Piece | Where on the installed system | Rights |
|---|---|---|
| the parts (what the collection was joined from) | `/Library/Anathema/Drivers/parts/` | root, readable by all |
| service `net.summyt.anathema.driver` (root, started by launchd on demand and at every start) | `/Library/Anathema/anathema-driver serve` | root |
| Terminal tool, same program | `/usr/local/bin/anathema-driver` | user, needs no sudo |
| socket | `/var/run/net.summyt.anathema.driver.sock` | everybody may connect; the service looks who it is |
| state, for reading | `/Library/Anathema/Drivers/state.json` | written by root, readable by all accounts |

The app talks to the socket and reads state.json. The one program it starts is `anathema-driver firmware`, as the person who uses it (see `firmware`). NOT the update queue (`Updates/requests`): it takes requests without a password.

## 2. The socket
One connection = one request. The client sends ONE line of JSON ending in `\n`, then (only for `check`) the bytes of the files, then waits.
The service answers with lines of JSON. `{"progress":"receiving"|"checking"|"password"|"building"|"writing"}` may come any number of times;
the LAST line has `"v": 1` (the version of this interface) and `"ok": true|false`, then the connection is closed. Closed without such a line = `{"ok":false,"code":"internal"}`.
Closing the connection before the answer cancels `check`; not the writing itself (it ends whole or not at all). macOS's password window stays open when the client goes away, until the user closes it.
The service works on ONE request at a time. A second one gets `receiving` and `checking` and then waits without a word until the first is done, also while the first one's password window is open. So: one request at a time, and no new `try` while a password window is open.
No socket = Anathema was installed before 0.1.3. An update doesn't bring the service, the parts or the command, only a new installation does. The page should say that, not "update first".

Errors: `{"ok":false,"code":CODE, ...details}`. Unknown fields are to be ignored, unknown codes shown as "internal".

### check (no password, any account)
Request: `{"v":1,"do":"check","name":"Foo.kext","files":[{"path":"Contents/Info.plist","size":1234}, ...]}` + the bytes of all files, one after the other, in this order.
- a `.kext` folder: one entry per regular file, path relative to the folder, `/` between. No links, no `..`. Leave out `.DS_Store`.
- a `.zip` or `.dmg`: ONE entry, `{"path":"Foo.zip","size":N}`. The service looks inside itself; nothing is mounted.
- at most 256 MB and 4000 files in total; the driver itself at most 64 MB.
- why bytes and not a path: root must not read a file for somebody who may not read it, and the permission for Downloads belongs to the app.

Answer:
```
{"ok":true, "sha256":"<64 hex>",                 what `try` wants; covers every file of the driver
 "drivers":[{"id":"net.summyt.anathema.re","name":"AnathemaRE","version":"1.2","role":"main"}, ...],     role "plugin" = a kext inside it
 "maker":{"anathema":false,"signer":"Developer ID Application: X (TEAMID)"|null,"verified":false},
 "refused":null | {"code":CODE,"count":N,"names":[...]},
 "replaces":[{"id":"...","name":"AnathemaRE","version":"1.1","builtin":true}],
 "fits_this_pc":"yes"|"no"|"unknown", "device":"Realtek 10ec:8168"|null,
 "warnings":["not-from-anathema"|"older-than-builtin"|"replaces-builtin"|"private-functions"|"other-version"|"same-name", ...],
 "trial_uses_mb":34}
```
`ok:true` with `refused` set = the file was read, but can't be added (don't show an Add button). `anathema` is true only in the answer to `check-listed`, `signer`
is text from the file and NOT verified: say "says it is from", never "is from". `not-from-anathema` is always there after `check`: show the warning of section 5.

`refused.code`: 
| code | names | Terminal text |
|---|---|---|
| `arm64-only` | architectures | Made for Apple silicon only. This PC needs an Intel (x86_64) version. |
| `not-a-driver` | | This is not a kernel extension. |
| `several` | the kexts found | There is more than one driver in this file. Unpack it and choose one. |
| `none` | | There is no driver (.kext) in this file. |
| `damaged` | detail (not said to people) | This file is damaged. Download it again. |
| `too-big` | | This driver is too big to add. Nothing was changed. |
| `apple` | id | Apple's own drivers come only with macOS 27.3. |
| `protected` | id | This driver protects macOS and only comes with Anathema. |
| `patcher` | id | Changes macOS while it runs (Lilu and its plug-ins). Anathema doesn't support that. |
| `missing-functions` | functions, `count` = all, at most 20 names | Doesn't fit macOS 27.3: N functions are missing. |
| `needs-other` | ids | Needs another driver that isn't here: NAME. |
| `class-clash` | class names | Uses a name that another driver already has: NAME. |
| `already-added` | id | Exactly this driver is already in use. |
| `descriptions-full` | | There is no room for another driver's description. Remove one first. |
| `cannot-join` | detail | Can't be joined with macOS 27.3's kernel. |

### check-listed (no password, any account)
A driver of a signed drivers release (tag `drivers-vX.Y.Z`, [companion app](companion-app.md)). Request: `{"v":1,"do":"check-listed","files":[...]}` + the bytes, like `check`, with exactly five files:
`manifest.json`, `manifest.json.sig` (of the release), `revoked.json`, `revoked.json.sig` (the list of withdrawn updates) and the one driver, `NAME.kext.tar`. Nothing else in the request counts.
The service itself checks, in this order: both signatures with the release key; that neither the release's version nor the list's serial is older than one it was shown before (`Drivers/seen.json`); that the list
doesn't withdraw the version; that the tar has the size and SHA-256 of the manifest's entry of that name; that the entry's `macos` builds, when it has any, hold this one; that its `match` rules fit this PC
(any rule within a kind, every kind that is there; `cpu.features` as `sysctl` names them, in lower case). Then it answers like `check`, with `maker.anathema` true and without `not-from-anathema`,
and `try` with that `sha256` adds a driver whose `maker.anathema` stays true. A later `check` of the same bytes is anybody's again.
Its name and version, in this answer (`drivers[0]`) and in the state from then on, are the release's: the entry's `title`, without one the file's name, and its `version`, without one the release's. They come from the checked manifest, never from the request.

| code | meaning | Terminal text |
|---|---|---|
| `list-bad` | a signature, a file that is missing or too many, a release that isn't a drivers one, a tar with something else in it | |
| `list-old` | older than a release or a list this PC was shown | |
| `list-withdrawn` | the version is withdrawn | |
| `list-mismatch` | the driver isn't what the manifest names | |
| `list-other-macos` | not for this macOS build | |
| `list-other-pc` | no part of this PC matches | |
A service from before 0.2.0 answers `bad-request` to `check-listed`; the client says that Anathema has to be updated first. The Terminal tool has no command for it.

The optional fields a driver's entry in the release manifest may have, all for people: `level` (`approved`; anything else, and none, is `test`), `title`, `version`, `about`, and `macos` (builds, as `["26C62"]`).

### try (password)
`{"v":1,"do":"try","sha256":"...","auth":"<AuthorizationExternalForm, 32 bytes, base64>"}`. sha256 from a `check` by the SAME account since the last start, at most 1 hour ago.
Adds exactly the bytes that were checked (the service keeps its own copy), prepares ONE start with it.
Answer `{"ok":true,"state":{...as section 3}}`. The change is there after a restart; the client offers it, the service never restarts.
A new `try` replaces a waiting trial; the answer then has `replaced_waiting` with the name of the one that was pushed out (else null), and the client says "X was waiting to be tried. Y replaces it." Kept drivers stay on in the trial start.

### keep, remove (password, but see remove), cancel (no password)
`{"v":1,"do":"keep","id":"...","auth":"..."}` only in the start that has the driver on trial (else `not-in-trial`).
`{"v":1,"do":"remove","id":"...","auth":"..."}` takes out a kept driver, or a running trial, from the next start on. A replaced built-in driver comes back.
Password only for `kept` and `on-trial`. For `trial-over`, `trial-failed`, `off-after-update` and `off-bad-starts` it only clears the list, for `waiting-for-restart` it is `cancel`: administrator, no password, `auth` may be left out.
`{"v":1,"do":"cancel"}` takes back a trial that waits for the restart. Administrator, no password.

### state, report (no password)
`{"v":1,"do":"state"}` -> `{"ok":true,"state":{...}}`: the same as state.json, freshly made.
`{"v":1,"do":"report"}` -> `{"ok":true,"text":"..."}`, administrators only: plain text to show before saving. No serial numbers, user or host names, addresses, home paths.

### firmware (password)
`{"v":1,"do":"firmware","auth":"...","files":[{"path":"any name","size":1234}, ...]}` + the bytes of all files, like `check`. Puts a card's firmware, its licence and notices onto the system. The names sent mean nothing:
the service knows each file by its SHA-256 in the list built into it (`crates/anathema-core/data/firmware.json`), and takes name and folder from there. Files are root's and nobody else can change them.
Answer `{"ok":true,"files":3}`; the driver reads them at the next start. `not-firmware` (+ `detail`): a file that isn't in the list, no firmware, or firmware without its licence; nothing is written then, and no password is asked for.

Before that, the files are found and downloaded by `anathema-driver firmware [--needed] [--offline] --pci V:D,... --usb V:D[:bt],...`, which has no rights and refuses to run as root. One JSON object a line:
- `firmware-needed` with `makers` (`licence`: SHA-256 of its text, `parts`, `bytes`): what is missing or damaged on this system for these cards. Empty: nothing, and the download folder is deleted. With `--needed` it ends here, without the network.
- Files in `/Library/Anathema/Firmware/macos.firmware`, which the installer leaves there, are taken from this PC; only the rest is downloaded. With `--offline` nothing is downloaded. Nobody is asked about a licence: the texts are in `macos.firmware.txt` beside it.
- `progress` (`done`, `total`, `unit`), then `firmware-ready` with `files` (`path`, `size`): what to send with `firmware`.
- `error` with `code`: `offline`, `wrong-file`, `disk-full` (`needed_mb`, `free_mb`).
Otherwise the codes below. A service from before 0.2.0 answers `bad-request`.

### Error codes of the actions
| code | meaning | Terminal text |
|---|---|---|
| `cancelled` | password window closed | Cancelled. Nothing was changed. |
| `password` | wrong three times, or not possible here | The password wasn't accepted. Nothing was changed. |
| `sandboxed` | the asking program is in a sandbox (every request) | A program in a sandbox can't use the driver manager. |
| `not-admin` | this account is no administrator | Only an administrator of this PC can add or remove drivers. |
| `check-first` | no (or too old) check for this sha256 | Check the file again first. |
| `refused` | + `refused` as above | as above |
| `trial-running` | `try` while a driver is on trial in this start; before any password | Another driver is being tried right now. Keep or remove it first. |
| `no-parts` | the parts are missing (an installation from before 0.1.3 has no service and no socket at all, see 2) | This installation can't add drivers yet. Update Anathema to 0.1.3 or newer first. |
| `parts-other` | parts don't belong to this system (an update brought another collection) | This version of Anathema came without the files for adding drivers. In the Anathema app, open General, then Software Update, and choose Go Back. Then add the driver again. |
| `no-room` | + `needed_mb`, `free_mb` | Not enough room on the boot partition: N MB needed, N MB free. |
| `disk-full` | macOS volume | The macOS drive is full. Free some space and try again. Nothing was changed. |
| `update-waiting` | a system update is not finished | An update is waiting for a restart. Restart first, then try again. |
| `several-named` | + `ids`: `remove` with a name that more than one added driver has | More than one driver has this name. Say which one by its id. |
| `boot-partition-open` | + `detail`: macOS has the boot partition mounted | Anathema's boot partition is open. Eject the drive called EFI and try again. |
| `no-boot-partition` | + `detail` | Anathema's boot partition wasn't found. |
| `not-in-trial` | | "Keep" works only in the start that has the driver. |
| `unknown-driver` | no such id | There is no added driver with this name. |
| `busy` | the updater is writing to the boot partition right now | Try again in a moment. |
| `bad-request`, `internal` | + `detail` (for the report, not for people) | |

### The password
- The right is `net.summyt.anathema.driver.change`: an administrator, every time (timeout 0, not shared). The service calls AuthorizationCopyRights; the sheet names the
  action, the driver and the start of its checksum.
- App: AuthorizationCreate WITHOUT rights, AuthorizationMakeExternalForm, keep the reference alive until the answer. A reference that already holds the right is
  refused (`password`): the user must have seen OUR text.
- Terminal: instead of `auth` the tool sends `"user"` and `"password"`, read from the terminal without echo. The app must not use this.
- Accounts that aren't administrators get `not-admin` before any sheet.
- A program in a sandbox gets `sandboxed` for every request, reading ones included, and what it sends is not read. The service asks the sandbox about the connection's audit token, so a process number that is used again, or a program that has become another one, does not get through.

## 3. State (`state.json`, and `state` in answers)
```
{"v":1, "written":"2026-12-24T14:00:00Z", "ready":true, "why_not":null|"no-parts"|"parts-other"|"no-boot-partition"|"boot-partition-open",
 "restart_needed":false,             the next start has other drivers than this one (after keep in the trial start: false)
 "this_start":"normal"|"trial",      "trial" = the added collection of a trial is really running
 "drivers":[{"id":"...","name":"AnathemaRE","version":"1.2","file":"AnathemaRE.zip","sha256":"...",
             "maker":{...as check}, "replaces_builtin":true,
             "state":STATE, "reason":null|CODE, "running":true, "since":"2026-12-24T13:59:00Z"}],
 "notice":null|{"n":7,"code":STATE or CODE,"id":"...","name":"AnathemaRE","more":["AnathemaHDA"],"since":"..."}}
```
| STATE | meaning | what the user can do |
|---|---|---|
| `waiting-for-restart` | trial ready, next start uses it | restart, cancel |
| `on-trial` | THIS start has it, the next one won't | keep, remove |
| `trial-over` | the trial start worked, nobody kept it | try again (from the file), remove from the list |
| `trial-failed` | the trial start never got as far as macOS's services, or ended suddenly (no shutdown in order) within 15 minutes | report, remove from the list |
| `kept` | in every start (`running:false` = from the next one on) | remove |
| `off-after-update` | an update brought another collection; reason `parts-other`, or a refused.code if it no longer fits | try again, remove |
| `set-aside` | an update brought Anathema's own driver of the same identifiers, as new or newer. The files stay | keep (bring it back, password), remove |
| `off-bad-starts` | two starts in a row didn't get to macOS's services; or, with reason `ended-suddenly`, three in a row ended suddenly within 15 minutes (the start that notices the third still runs it: `running:true`, `restart_needed:true`) | report, try again, remove |
| `removing` | removed, still running until the restart | restart |

After an update that brings matching parts, the service joins kept drivers again by itself: `kept`, `restart_needed:true`, notice `rejoined`.
A kept driver is not joined again if the updated system has a driver under every identifier it has (only `net.summyt.anathema.*`), each as new or newer: state `set-aside`, notice `set-aside`. Its files stay; `keep NAME` takes it back until the next update decides again. A newer kept driver, and any driver Anathema doesn't have itself, stays kept. `store.json` writes it as `kept` with `aside:true`, so a system rolled back to an older Anathema joins it again by itself.
`notice.more` (absent if empty): the names of the others the same happened to at this start; name them all.
**Say it once:** `notice` is the newest thing the user has not caused himself (`trial-failed`, `trial-over`, `off-after-update`, `off-bad-starts`, `rejoined`, `set-aside`). `n` only grows: keep the last
`n` you showed in the app's own settings, show it when it is higher. `trial-failed` is there within seconds of the first login after it.
state.json is replaced whole (rename); watch the FOLDER `/Library/Anathema/Drivers`, not the file.
No state.json at all = an installation from before 0.1.3 (`no-parts`).

## 4. Terminal tool
`anathema-driver check FILE | try FILE | keep NAME | remove NAME | cancel | list | report [FILE]`, `--json` prints the last line of section 2 as it is.
NAME = bundle id or name. `try` shows the warning and asks "Try NAME? [y/N]" (`y`, `yes` or `add`); with `--json` it needs `--sha256 HASH` (from `check --json`) instead, the password still comes from the terminal.
Exit: 0 done, 1 refused or failed, 2 wrong use, 3 cancelled, 4 not an administrator or wrong password.

## 5. Warning (decided text, show it before every `try`, default button "Don't add")
"This driver is not from Anathema. It will have full control of this PC, including your files and passwords. Add it only if you trust its maker."
With `replaces-builtin` add: "It takes the place of Anathema's own NAME for this trial."
After `try`: "Restart to try it. That one start uses the driver. If anything goes wrong, restart again and it is off."

## 6. What is checked and what is not (for texts)
Checked: Intel code, every function there, needed drivers there, no Apple name or Apple signature, no name twice, room. NOT checked: who made it, whether it is harmful, whether it works.
Nothing is signed on the PC; the kernel checks no signature of drivers in the collection.

## The window after login
While something is on trial, or a notice is from this start, the service keeps `/Library/LaunchAgents/net.summyt.anathema.drivers.plist` (root, RunAtLoad, Aqua only,
`/Library/Anathema/anathema-driver notice`): written by a successful `try` and by every start with a new notice, deleted at the first start with neither. `notice` opens the app if its Info.plist has
`AnathemaDriversPage` = 1 (the app finds the question in state.json), otherwise it shows a plain window of its own with what is on trial and what to type.

## Changes
- 12-24, 1: `name` in `replaces` and `notice`; restart_needed after keep; the login agent (app worker's wishes).
- 12-24, 2 (owner): the app page comes later as an app update; 0.1.3 has the Terminal tool. `"v":1` is in every last line, state.json and `--json`; new fields may come without a new number, a changed meaning gets a new one.
- 12-24, 3 (settled with the app worker):
  1. `keep`, `remove`, `cancel` answer like `try`: `{"v":1,"ok":true,"state":{...}}`. `list --json` is exactly the answer of `state`.
  2. The app uses the socket for try, keep and remove: `--json` of the Terminal tool asks for the password in the terminal.
  3. `try` while a driver is ON TRIAL in this start: refused, code `trial-running` (text above), before any password.
  4. A new `try` replaces a trial that only WAITS. No warning in `check`: the app sees it in state.json (`waiting-for-restart`).
  5. "Try again" = the file again. There is no retry by id.
  6. `remove` needs the password for `kept` and `on-trial`. For `trial-over`, `trial-failed`, `off-after-update`, `off-bad-starts` it only clears the list: administrator, no password, `auth` may be left out.
  7. `reason` in the state is only a code, or null.
  8. A client that sends nothing for 30 s in the middle of its request gets `bad-request` with detail "timeout" and is closed. Nothing is limited while the password window is open but the window's own time.
- 12-24, 4 (app worker's proposal, agreed): `anathema-driver notice` first reads /Applications/Anathema.app/Contents/Info.plist. Key `AnathemaDriversPage` (integer) = 1, the interface version the page
  speaks: it runs `/usr/bin/open -b net.summyt.anathema` and ends. Missing, unreadable or another number: its own window. It runs as the logged-in user, never as root, and the key decides nothing else.
- 12-24, 5: new warning `other-version`: made for another version of a library. Not a reason to refuse: 27.3 starts such drivers (AnathemaAccel is one).
- 12-24, 6 (for aiyan's page, hub #2516). Only additions, but for one wrong sentence:
  1. `no-parts`, Terminal text: "This installation can't add drivers yet. Update Anathema to 0.1.3 or newer first." The old one promised that a new installation keeps the files; it erases them. Code and meaning are the same.
     An update of the app alone doesn't bring the parts; the system update has to.
  2. `state` gets `"builtin":[{"id":"net.summyt.anathema.re","name":"AnathemaRE","version":"1.1","in_use":true|false|null,"replaced_by":null|"<id of the added driver that runs in its place now>"}]`: the drivers
     that come with Anathema (ours, not Apple's). `in_use`: it runs a device of this PC in this start; null = not known. Empty while `ready` is false.
  3. `check` gets `"size"` (bytes of the driver, all its files) and `maker.copyright` (a text of the file or null, NOT verified, like `signer`).
  4. `remove` of a driver that is `waiting-for-restart` is `cancel`: at once, administrator, no password. A kept one with `running:false` goes at once too (`restart_needed` says whether a restart is left to do), but with the password.
  5. Names of the page: waiting = `waiting-for-restart`, trying = `on-trial`, kept = `kept`, leaving = `removing`, left out = `off-bad-starts`. The page also has to show `trial-over`, `trial-failed` and `off-after-update`: listed, not in use.
  6. This start is the trial: `this_start` = "trial", and the driver is `on-trial`. A trial that failed: `notice.code` = `trial-failed`, and the driver has this state.
  7. No switch for "off, but still there": remove it, add the file again. Double click opens `.kext` only; `.zip` and `.dmg` come through "Add a Driver" or by dropping them.
- 12-24, 7 (additions): a start with added drivers that ends suddenly (no shutdown in order) within 15 minutes counts as failed: a trial becomes `trial-failed`, not `trial-over`; three such starts in a row with kept drivers make them
  `off-bad-starts` with `reason` = `ended-suddenly`. The start that notices it still runs them: `running:true`, `restart_needed:true`; the next one is without. `state` also has `session` and `notice_new` (the notice is from this start).
- 12-24, 8 (addition): every driver in `state.drivers` has `in_use`: true/false/null like in `builtin`. `running:true` with `in_use:false` = loaded, but no device of this PC uses it (another driver has the device, or there is none).
- 12-24, 9 (additions): **an added driver goes first.** If it and one of ours are for the same device, macOS offers the device to the added one, whatever probe scores the two give themselves; ours gets the device if the added one
  refuses it or fails at its start. Of several added drivers the latest goes first. (Its copy in the collection gets 1,000,000 more per added driver; a new version of a driver of ours, with the same id, keeps its own score.
  Not for drivers with a match category of their own (`IOMatchCategory`): macOS starts one driver of EACH category for a device.)
  1. `check` gets `"instead_of":[{"id","name","version"}]`: drivers for the same device of this PC, ours and those kept already. Unlike `replaces` they stay in the system.
  2. Every driver in `state.drivers` gets `"instead_of":["<id>", ...]` and `"device_has": null|{"id","name"}`: who runs the device in this start, the driver itself or one of `instead_of`. With `in_use:false` and `device_has` another one,
     say so: the added driver is loaded, but it didn't take its device, so nothing was tried.
  3. A driver that hangs: one press of the power button (hold it until the PC is off). The PC doesn't restart by itself then, as it does after a panic.
- 12-27, 10 (addition): `firmware`.
- 12-27, 11 (addition): the command `anathema-driver firmware`.
- 12-28, 12 (change, before any release): `--offline`; `--accept-licence` and `firmware-licence` are gone.
- 12-29, 13 (additions, for 0.2.0): `check-listed`, its `list-*` codes and the manifest's optional fields. `maker.anathema` can be true now, and then `not-from-anathema` is missing from `warnings`.
- 12-30, 14 (change, before any release): a driver added by `check-listed` carries the release's name and version; `keep` and `remove` take that name too.
