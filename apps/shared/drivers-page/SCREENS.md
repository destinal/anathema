# The Drivers page: screens, words and behaviour

For whoever builds this page into the companion app. Anathema 0.1.3 ships the engine (service and Terminal tool `anathema-driver`); the page follows as an app update.

- The interface itself is described in the engine's INTERFACE.md, which comes with the engine. Where this file and that one differ, that one is right.
- `samples/`: the service's answers as files, one per case. They have the **agreed form (interface version 1)**. No service has produced them yet.
- `pictures/`: every state, drawn by a working version of the page with made-up data. Branch `agent/driver-manager-app` has that version and its tests.
  Use it for behaviour; the look is yours. The words here win: four came later and are missing there (the two "It takes the place of..." lines in 3.1, "It is only taken off this list." in 2.2,
  the shorter `off-after-update` notice in 2.4), and it has no `AnathemaDriversPage` key.
- "Not tried" at the end says what nobody has seen working yet.

## 1. Rules that must not change
1. **Opening a file never adds a driver.** A double click, a drop or the file dialog only shows what the file is. Adding takes a click and then an administrator's password.
2. **The password window belongs to macOS and is opened by the service.** The app never asks for a password in a field of its own.
3. **The warning is shown before every try**, and "Don't add" is the default button. Nobody has checked who made a driver: write "The file says: NAME", never "from NAME".
4. **"From Anathema" only if the service says `maker.anathema: true`.** In 0.1.3 it never does.
5. **While the app asks about one driver, another file must not replace it.** Otherwise a program could swap the file under the user's click.
6. **No address scheme** (`CFBundleURLTypes`). A web page must not be able to open this page or name a file.
7. **What is added is always read from the service**, never remembered by the app. So an app update loses nothing.
8. Never green for an added driver: green means "works", and nobody has shown that.
9. Plain words: "driver", not "kext" or "kernel extension". The file name is shown small.

## 2. The page
Opening order: a notice, then the trial question, then a problem, then the list, then "Add a driver...".

### 2.1 Nothing added (`state-none`, picture 30)
> **No drivers added.**
> Anathema already comes with the drivers it knows. If a part of this PC doesn't work and somebody made a driver for it, you can try it here.
> Drag the driver here, or choose it. It can be a .kext file, or a .zip or .dmg with one inside.
> [Add a driver...]

The button opens a file dialog for .kext, .zip and .dmg. A drop works anywhere in the window; while a file hovers, the window says "Drop the driver here."
Until the list has been read: "Looking at your drivers..."

### 2.2 The list, "Added drivers"
One row per driver: name and version, one sentence, the file name small, a label on the right, one link.

| `state` | Label | Sentence | Link | Sample |
|---|---|---|---|---|
| `waiting-for-restart` | Next start | It starts once, with the next restart. | Don't try it | `state-waiting` |
| `on-trial` | On trial | It is on until the next restart, unless you keep it. | Remove | `state-on-trial` |
| `kept`, `running` true | Kept | It is on every time this PC starts. | Remove | `state-kept` |
| `kept`, `running` false | Next start | It is on from the next restart. | Remove | `state-rejoined` |
| `trial-over` | Off | Off, because nobody chose to keep it. To try it again, add the file again. | Remove | `state-trial-over` |
| `trial-failed` | Off | Off, because this PC didn't start with it. | Remove | `state-trial-failed` |
| `off-after-update`, reason about the file | Off | Off since the last update. (+ the sentence of section 5) | Remove | `state-off-after-update` |
| `off-after-update`, other reason or none | Off | Off since the last update. To try it again, add the file again. | Remove | `state-off-after-update-not-ready` |
| `off-bad-starts` | Off | Off, because this PC had trouble starting twice. To try it again, add the file again. | Remove | `state-off-bad-starts` |
| `removing` | Removed | It is gone after the next restart. | none | `state-removing` |
| anything else | Off | Off. | Remove | |

- **Remove** asks first: "Remove NAME?" / "It is gone after the next restart. Your files are not touched." [Remove] [Cancel]. For a row that is off, say "It is only taken off this list." instead.
- **Don't try it** doesn't ask and needs no password: nothing has started yet.
- While the service works on a row, its link reads "Working..." and all other buttons of the page are off.
- `restart_needed` true: [Restart now] below the list. If macOS refuses: "Your Mac did not accept the restart. Choose Restart from the Apple menu instead."
- Below the list, administrators only: "Save a report for the developer..." (section 4).

### 2.3 After login in the trial start (`state-on-trial`, picture 32)
> **NAME is on trial. Is everything working?**
> Try what the driver is for, and the internet and sound too.
> [Keep it] [Remove it] [Decide later]
> If you decide later, it is off after the next restart.

- [Keep it] has the ring but **no Return key**: nobody should keep a driver by pressing Return at login.
- Keep it: password, then the row says "Kept". No restart.
- Remove it: password, then the row says "Removed", and [Restart now] appears.
- Decide later: hides the question for this trial only. Remember `id` + `since` in the app's settings. The row stays, with its links. A later trial of the same driver has another `since` and asks again.

### 2.4 Something happened while the user was away: `notice`
Shown once: remember the highest `n` that was read (settled by [OK]) and show a notice only if its `n` is higher. One sentence, [OK], and where marked also [Save a report for the developer...].

| `code` | Sentence | Report |
|---|---|---|
| `trial-failed` | This PC didn't start with NAME, so the driver is off. | yes |
| `off-bad-starts` | This PC had trouble starting twice, so NAME is off. | yes |
| `off-after-update` | The update turned off NAME, because it doesn't fit the new version. | no |
| `trial-over` | The trial of NAME is over. Nobody chose to keep it, so it is off. | no |
| `rejoined` | The drivers you added are ready for the new version. They are back after a restart. | no |
| anything else | show nothing | |

If the sentence for `off-after-update` has the reason `parts-other`, end it after "is off": the driver may still fit.

### 2.5 The app opens on this page by itself
If there is a question (2.3) that wasn't put off, or an unread notice (2.4), the app opens on Drivers instead of its first page. Otherwise it doesn't mention drivers.
**At login** the service's own login agent opens the app in those two cases only. 0.1.3 shows a plain window instead, because the app has no page yet. **When the app has the page, put
`AnathemaDriversPage` = 1 (integer: the interface version) into its Info.plist**: from then on the agent opens the app, and nothing else has to change on the PC. Agreed with the engine, not built yet.

### 2.6 An account without administrator rights (picture 33)
- The list is there, without links and report. Below it, instead of "Add a driver...": "Only an administrator of this PC can add, keep or remove drivers."
- In the trial start: "NAME is on trial. Is everything working?" / "An administrator of this PC can keep it. If nobody does, it is off after the next restart." No buttons.
- Opening a driver file: "FILE can't be added." / "Only an administrator of this PC can add, keep or remove drivers." [Close]
- The app only decides which buttons there are (is this user in the group `admin`?). The service checks again and answers `not-admin`.

### 2.7 This installation can't add drivers (picture 38)
No `state.json`, or `ready` false: the reason's sentence from section 5 (`why_not`) stands where "Add a driver..." would be. The list stays.

## 3. Adding: one dialog over the window
Each step replaces the one before. Escape closes it wherever closing is possible.

| Step | Title | Text | Buttons (**default**) | Escape | Picture |
|---|---|---|---|---|---|
| looking | Looking at FILE... | moving bar; "Nothing is added yet." | Cancel | Cancel | 40 |
| offer | Add NAME? | see 3.1 | Try it once, **Don't add** | Don't add | 41, 42 |
| adding | Adding NAME... | moving bar; a line per `progress`, below | none | nothing | 44 |
| ready | NAME is ready to try. | see 3.2 | Later, **Restart now** | Later | 45 |
| refused | NAME can't be added. | the sentence of section 5, Details | **Close** | Close | 46 |
| failed | The driver couldn't be added. Nothing was changed. (while looking: The file couldn't be looked at.) | the sentence of section 5, Details | **Close** | Close | 47 |

- `progress` lines: `password` "macOS asks for your password. Nothing is changed before that." / `building` "Fitting it into macOS. This takes a few seconds." / `writing` "Getting the next start ready. Keep this PC on." / else "One moment."
- Password window closed (`cancelled`): back to the offer, no message.
- Cancel while looking closes the connection; a late answer must not open the dialog again.
- Several files at once: "One driver at a time." / "Try the first one, then add the next. That way you know which one helped."
- A file opened while the dialog looks, offers, adds or asks for the restart is ignored. On "refused" and "failed" it takes the dialog's place.

### 3.1 The offer
| Line | Text |
|---|---|
| Driver | NAME VERSION |
| Made by | "The file says: SIGNER. Nobody has checked that." / "Not known" / "Anathema" (only `maker.anathema`) |
| Fits this PC | yes: "Yes, for DEVICE" or "Yes, there is a part it is made for" / no: "No. This PC has no part it is made for, so it would do nothing." / unknown: "Can't be told from the file" |
| Replaces | "Nothing" / "Anathema's own NAME VERSION" (+ ". This one is older." with the warning `older-than-builtin`) / "NAME VERSION, which you added" |
| (small) | the file name |

Then the warning, with the red bar:
> **This driver is not from Anathema.**
> It will have full control of this PC, including your files and passwords. Add it only if you trust its maker.

With `replaces-builtin` add: "It takes the place of Anathema's own NAME for this trial."
Then: "It is on for one start only. If this PC doesn't start with it, restart again and the driver is off."
If the list has a driver that is `waiting-for-restart`, add: "It takes the place of NAME, which is waiting for its trial." (The service replaces it without a warning of its own.)
Details: identifier, drivers inside this one (`role` plugin), "Uses functions that Apple can change with any update" (`private-functions`), SHA-256.

A driver from Anathema (later): "This driver is from Anathema." instead of the warning; "Try it once" is the default unless it doesn't fit this PC (picture 43).

### 3.2 Ready
> It starts with the next restart. After you log in, Anathema asks whether to keep it.
> It is on for one start only. If this PC doesn't start with it, restart again and the driver is off.

## 4. The report (picture 48)
Title "Report for the developer", then: "This is everything in it. It has no serial numbers, no account names and no network addresses. Nothing is sent: you save it and give it to the developer yourself."
The whole text in a scrolling field that can be selected. [Close] [**Save...**]; Save opens the save dialog with the name "Driver report". If saving fails: "The report couldn't be saved there."
The text comes from the service as it is (`report-ok`); don't add anything to it.

The app's own problem report should list added drivers too (name, version, identifier, state): a problem may come from one of them.

## 5. The sentence for each code
**About the file** (title "NAME can't be added."). All have a sample `check-refused-CODE`.

| Code | Sentence |
|---|---|
| `arm64-only` | It is made for Macs with Apple silicon only. This PC needs a version for Intel. |
| `not-a-driver` | It is not a driver this PC can start. |
| `none` | There is no driver for macOS in this file. |
| `several` | There is more than one driver in this file. Unpack it and add the one you need. |
| `damaged` | The file is damaged or incomplete. Download it again. |
| `too-big` | The file is too big to be a driver. |
| `apple` | It is one of Apple's own drivers. Those only come with macOS itself. |
| `protected` | This driver protects macOS and only comes with Anathema. |
| `patcher` | It changes macOS while it runs. Anathema doesn't support that. |
| `missing-functions` | It doesn't fit this version of macOS: N things it needs are missing. (1: "one thing it needs is missing"; no `count`: "It doesn't fit this version of macOS.") |
| `needs-other` | It needs NAMES first. Look for a download that has both. |
| `class-clash` | It can't be used together with another driver that is already here. |
| `already-added` | This PC already uses exactly this driver. |
| `cannot-join` | It doesn't fit this version of macOS. |

**About this PC or this moment** (title "The driver couldn't be added / kept / removed." or "The report couldn't be made."). Samples `error-CODE`, but `check-refused-descriptions-full`.

| Code | Sentence |
|---|---|
| `descriptions-full` | There is no room for another driver. Remove one first. |
| `cancelled` | nothing, go back |
| `password` | The password wasn't accepted. Try again. |
| `not-admin` | Only an administrator of this PC can add, keep or remove drivers. |
| `check-first` | Too much time has passed since the file was looked at. Add it again. |
| `trial-running` | Another driver is on trial. Keep or remove that one first. |
| `no-parts` | This installation was made before drivers could be added. Install Anathema 0.1.3 or newer over it. Your files stay. |
| `parts-other` | This version of Anathema doesn't have what is needed to add drivers yet. Install the latest system update. |
| `no-room` | There isn't enough room on the startup partition: it takes N MB, and N MB are free. |
| `disk-full` | There isn't enough free space on the macOS drive. Make some room and try again. |
| `update-waiting` | An update is waiting for a restart. Restart this PC first, then try again. |
| `no-boot-partition` | The partition this PC starts from wasn't found. Tell us in Report. |
| `not-in-trial` | It can only be kept while it is on trial. Add the file again to try it once more. |
| `unknown-driver` | It is no longer in the list. |
| `busy` | Something else is being added or removed. Try again in a moment. |
| `bad-request`, `internal`, any other | Try again. If it keeps happening, tell us in Report. |

Details shows the code, `detail`, and `names` ("and N more" if `count` is higher). `refused` as an error carries the real reason inside: use that one.

## 6. Which call each screen needs
The app starts no program. It talks to the service's socket; one connection is one request: a line of JSON out, for `check` the bytes of the files after it, lines of JSON back, the last one with `"ok"`.
`anathema-driver --json` prints that same last line, so it is good for trying things out by hand. **It can't stand in for try, keep and remove**: it asks for the password in the terminal.

| Screen | Socket | By hand | Password | Samples |
|---|---|---|---|---|
| the page, the question, the notice | read `/Library/Anathema/Drivers/state.json`, watch its folder; or `{"v":1,"do":"state"}` | `anathema-driver list --json` | no | `state-*` |
| looking, offer, refused | `{"v":1,"do":"check","name":...,"files":[{"path":...,"size":...}]}` + bytes | `anathema-driver check FILE --json` | no | `check-*` |
| adding, ready, failed | `{"v":1,"do":"try","sha256":...,"auth":...}` | `anathema-driver try FILE --json --sha256 HASH` | yes | `try-ok`, `try-whole-answer.jsonl`, `error-*` |
| Keep it | `{"v":1,"do":"keep","id":...,"auth":...}` | `anathema-driver keep NAME --json` | yes | same form as `try-ok` |
| Remove | `{"v":1,"do":"remove","id":...,"auth":...}` | `anathema-driver remove NAME --json` | for `kept` and `on-trial`; the others only leave the list | same form as `try-ok` |
| Don't try it | `{"v":1,"do":"cancel"}` | `anathema-driver cancel --json` | no | same form as `try-ok` |
| the report | `{"v":1,"do":"report"}` | `anathema-driver report --json` | no, administrators only | `report-ok` |

- `sha256` comes from the check just shown, so exactly that driver is added.
- `auth`: `AuthorizationCreate` **without any right**, `AuthorizationMakeExternalForm`, the 32 bytes as base64. Keep the reference until the answer is there. One that already holds the right is refused.
- `check` sends bytes, not a path: the app has the user's permission for Downloads, the service doesn't. A .kext is a folder: send every regular file with its path inside the folder, leave out links and `.DS_Store`.
- Build that list with `FileManager.enumerator(atPath:)`, which gives relative paths. Cutting the folder's path off full URLs broke in our test: `/var` came back as `/private/var`, the list was empty, and both sides waited.
- The service can refuse before all bytes are sent: when writing fails, still read the answer. Set `SO_NOSIGPIPE`, or the app dies.
- If a socket call waits, it needs a thread of its own, not Swift's shared ones.
- Show names from a file as one line without control and direction characters, and cut them at about 200 characters.
- An unreadable `state.json` is not an empty one: keep the last list.
- Nothing may quit or update the app while a request with a password is running.

## 7. Finder and the document type
Goes into Info.plist:

| Type | Identifier | Rank | Effect |
|---|---|---|---|
| Driver | `com.apple.kernel-extension` (extension `kext`, a package) | Default | double click opens the app with the offer |
| Driver download | `public.zip-archive`, `com.apple.disk-image` | Alternate | "Open With" and a drop on the Dock icon only; double click stays with macOS' own programs |

- macOS has the type for .kext already: don't declare one. `UTType(filenameExtension: "kext")` gives a made-up type; use `UTType("com.apple.kernel-extension")` in the file dialog.
- Finder shows a .kext with a white brick as its icon and never installs it. 
- Files arrive in `application(_:open:)` of the app delegate, also at a cold start.
- **Use one `Window` scene, not `WindowGroup`.** Seen in macOS 27.3 in a VM, with the app's translated build:
  | Scene | App closed, file opened | App open, file opened |
  |---|---|---|
  | `WindowGroup` | window and dialog | a second window every time, each with the dialog |
  | `WindowGroup` + `.handlesExternalEvents(matching: [])` | **the app runs without a window** | one window, dialog |
  | `Window` | window and dialog | one window, dialog |

## 8. VoiceOver and keyboard
- A row is one element: "NAME VERSION. SENTENCE File FILE." The label on the right is hidden, it repeats the sentence. Links name their driver: "Remove: NAME".
- Each line of the offer is one element: "Made by: ...". The question, notices and dialog titles are headings; the dialog is modal.
- Bars have the step as their label, and the step's line is read when it changes.
- The big statement above the page ("Try a driver.") is hidden from VoiceOver, like on the other pages.
- Tab reaches every button and link. In the offer Return means "Don't add" and so does Escape. In 2.3 Return does nothing.
- The page has its own Command-number like the other pages.

## 9. Look and language
- The app is light only (apps/shared/DESIGN.md 9.5), so there is one set of pictures. If the new app has a dark look, "Off", "Kept" and "On trial" need three clearly different labels there too, none green.
- The app is English today, without translation files. All sentences above are in one table in the reference version (`DriverTexts`); leave room for 40 percent longer text.
- Dates, sizes: none on this page but MB in `no-room`.

## 10. Not tried
- The service: not written yet when this was made. Every answer here is the agreed form; the socket code was tested against a small stand-in only.
- The password window, a real trial start, and the login agent.
- VoiceOver was not listened to; the labels are set in the reference version.
- An account without administrator rights was tested with made-up data, not with a second account.

Seen in macOS 27.3 in a VM (a reduced test system, made-up data): opening a .kext with the app closed and open, dropping one on the window, Return and Escape in the offer (both close it),
a second file while the offer is open (nothing changes), the trial question, the failed start, "off after an update", and the page on an installation without the service.
Pictures `vm-*` are from there, the numbered ones are drawn by the app on a Mac.
Two things seen there and not explained: the offer replaced "Looking at..." only after more than 8 seconds, although the made-up answer takes less than one (this VM has no 3D graphics, and
the bar moves the whole time); and right after a cold start two entries of the side bar were marked at once.

