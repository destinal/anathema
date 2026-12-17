# The lite profile (experimental, opt-in)

A minimal macOS 27 desktop for netbook- or tablet-class machines: login, desktop (WindowServer, loginwindow, Dock,
Finder, menu bar) and the core apps, with far fewer processes, less memory and an idle CPU. It is a proof of concept.
**It is never the default and never part of a release image.** It switches security daemons off (listed below), so
it is for test machines only.

One list drives it, [`tools/m27/r273/lite/lite.list`](../tools/m27/r273/lite/lite.list): launchd jobs switched off
(launchd's override files, nothing is removed) and preferences set. Two ways to apply it:

- **Build time:** `M27_PROFILE=lite tools/m27/r273/pipeline/92-vm-images.sh desktop` makes `$NAME-desktop-lite`
  (`anathema-media m27-vm TREE --kind desktop --profile tools/m27/r273/lite/lite.list`).
- **A running system:** as root, `sh tools/m27/r273/lite/lite-apply.sh [lite.list]`, then restart.
  `lite-apply.sh --undo` enables everything again and deletes the preferences.

To bring back one job: `launchctl enable system/LABEL` (or `gui/501/LABEL`) and restart.

## Security checks it relaxes

The lite profile switches these off. Nothing else in the security stack changes (AMFI, sandbox, TCC, securityd,
trustd and amfid stay on):

- XProtect: `com.apple.security.xprotectd`, `com.apple.XProtect.daemon.scan.startup`, `com.apple.XProtect.agent.scan.startup` (malware scanning)
- Endpoint Security: `com.apple.endpointsecurity.endpointsecurityd` (third-party security tools stop working)
- the application firewall: `com.apple.alf`
- certificate validity updates: `com.apple.ValidUpdater`
- smart cards: `com.apple.ctkd` (system and user), `com.apple.CryptoTokenKit.ahp.agent`, `com.apple.ifdreader`
- Kerberos and enterprise single sign-on: `com.apple.GSSCred`, `com.apple.Kerberos.digest-service`, `com.apple.AppSSODaemon`, `com.apple.AppSSOAgent`
- fraud defence and shared web credentials: `com.apple.frauddefensed`, `com.apple.swcd`
- crash reporting (not a check, but it hides what crashed): `ReportCrash`, `osanalyticshelper`, `spindump`

## Numbers

QEMU, macOS 27.3 (26C62), gpu=virtio-3d (Venus on the host's NVIDIA GPU, AnathemaFB, `anametal=1`: WindowServer
composites in software as on every image today), 4 GB, 2 vCPUs, 1920x1080. Same disk image and stick for both; the
lite one had `lite-apply.sh` run once and a restart. The host is a shared, busy desktop PC, so CPU percentages are
indicative. Idle = `top` averaged over a quiet 10-minute window, the desktop up for 11 min (lite) and 24 min
(stock), nothing open.

| | stock | lite |
|---|---|---|
| processes | 359 | 166 |
| memory used (`top` PhysMem) | 4283 MB, 247 MB compressed, 64 MB free | 2310 MB, nothing compressed, 2037 MB free |
| resident memory of all processes | 2959 MB | 1604 MB |
| guest CPU idle, quiet 10 min | 24.7% | 88.9% |
| CPU of all processes, quiet 10 min | 127% of one CPU | 2.1% of one CPU |
| crash reports since boot | 106 (in 34 min) | 11 (in 21 min) |
| launchd services that ran since boot | 413 of 1510 | 187 of 983 |
| Dock, Finder started after the kernel (2nd boot) | 17 s | 15-17 s |
| WindowServer, desktop still | 0% | 0% |
| WindowServer, dragging a window (20 s) | 141% | 119% |

The first 10 minutes after login are worse on the stock image: 7.7% idle, Spotlight indexing alone at 67% of one
CPU, 166 pageouts. The lite image was 87.7% idle in the same window.

Where the stock image's CPU goes: Spotlight (`mds`, `mds_stores`), a loop between `ContextStoreAgent` and launchd
(66% + 52% of a CPU in the quiet window), and restart loops: in 10 minutes `xprotectd` started 60 times,
`endpointsecurityd` 17, `notificationcenterui` 18, `CoreLocationAgent` 18, `sharingd` 14, `icdd` 14, `rapportd` 12,
`searchpartyuseragent` 12, each crash also costing a crash report. Each `ReportCrashService` can hold 150-195 MB.

Boot to the desktop is not faster: the GUI processes start at login either way. What changes is the minutes after
it.

### Core apps on the lite image (seen in screenshots)

Finder (folders, icons), Terminal (shell), TextEdit (opens and shows a file), System Settings (General and its
panes), Calculator: work. The Dock is hidden (see below) and comes up at the bottom edge with the running apps.
Preview crashes at launch (SIGSEGV) and Safari is missing (`/Applications/Safari.app` points into the App cryptex,
which is not there) on the stock image too: not caused by the profile. Third-party apps: not tried yet.

## WindowServer settings

WindowServer composites in software. Most of its cost is the Dock, which is re-rendered on every composite
(about 6 screen updates/s with the Dock showing, about 25/s hidden, measured separately). So the lite Dock hides
itself (no delay, short slide), and has no pinned apps or stacks (Finder and the running apps still show).
Reduce Transparency, Increase Contrast and Reduce Motion are set too. On their own they made no measurable speed
difference; they stay because they take WindowServer away from the blur/vibrancy path. That path is what crashes
in the Metal compositor tests (`anametal=2`). Animations are off where a preference allows it. Stage Manager and
desktop widgets are off.

## Known breakage

- Spotlight, Finder search and Finder's Recents are empty (`mds` off).
- No notification banners or Notification Center panel, no widgets.
- iCloud, Messages, FaceTime, Find My, App Store sign-in, Handoff, AirDrop, AirPlay to this Mac don't work.
- Siri, dictation, Apple Intelligence features are gone.
- Time Machine, printing, Game Mode, screen recording, Kerberos/SSO, smart cards, Folder Actions are gone.
- No crash reports for daemons or apps (a "quit unexpectedly" dialog can still appear).
- Location services are on but have no learning (`routined` off); `CoreLocationAgent` still crashes a few times.

## What was tried and put back

- `com.apple.BTServer.cloudpairing` (audioaccessoryd, AirPods pairing): with it off, `audiomxd` retried
  `com.apple.BluetoothServices` in a tight loop: audiomxd 66%, launchd 27%, configd 19% of a CPU. Its log showed the
  failing bootstrap look-up; loading the agent again stopped it at once. It stays on.

## The list

Generated from `lite.list` (what each job is, why it is off, what breaks without it).

### Apple Intelligence, Siri, dictation (36)

| entry | what it is, why off | what breaks without it |
|---|---|---|
| system `com.apple.aned` | Apple Neural Engine daemon | nothing: a PC has no ANE |
| system `com.apple.aneuserd` | ANE user-side helper | nothing (no ANE) |
| system `com.apple.modelcatalogd` | catalogue of on-device models | Apple Intelligence |
| system `com.apple.modelmanagerd` | loads on-device models; crashes once a minute here | Apple Intelligence |
| system `com.apple.corespeechd_system` | "Hey Siri"/speech, system side | Siri voice trigger, dictation |
| system `com.apple.attentionawarenessd` | face/attention detection | attention-aware dimming (no camera) |
| user `com.apple.Siri.agent` | Siri | Siri |
| user `com.apple.assistantd` | Siri back end | Siri, dictation |
| user `com.apple.assistant_cdmd` | Siri/assistant model data | Siri |
| user `com.apple.campo` | "Siri AI" agent | Siri, Apple Intelligence |
| user `com.apple.siriknowledged` | Siri knowledge | Siri suggestions |
| user `com.apple.sirittsd` | Siri text to speech | Siri voices (Spoken Content keeps AVSpeech) |
| user `com.apple.siriinferenced` | Siri inference | Siri |
| user `com.apple.siriappintentsd` | Siri app intents | Siri app actions |
| user `com.apple.siriusergroundingd` | Siri grounding | Siri |
| user `com.apple.SiriTTSTrainingAgent` | personal voice training | Personal Voice |
| user `com.apple.GenerativeFunctions.agentstored` | generative agents store | Apple Intelligence |
| user `com.apple.generativeexperiencesd` | Writing Tools, Image Playground | those features |
| user `com.apple.intelligencecontextd` | Apple Intelligence context | Apple Intelligence |
| user `com.apple.intelligenceflowd` | Apple Intelligence flows | Apple Intelligence |
| user `com.apple.intelligencetasksd` | Apple Intelligence tasks | Apple Intelligence |
| user `com.apple.intelligentroutingd` | model routing | Apple Intelligence |
| user `com.apple.privatecloudcomputed` | Private Cloud Compute client | Apple Intelligence in the cloud |
| user `com.apple.ModelCatalogAgent` | model catalogue, user side | Apple Intelligence |
| user `com.apple.knowledge-agent` | knowledge store agent | Siri/Spotlight suggestions |
| user `com.apple.knowledgeconstructiond` | knowledge graph builder | suggestions |
| user `com.apple.textunderstandingd` | text understanding (data detectors' ML side) | smart suggestions in Mail/Messages |
| user `com.apple.corespeechd` | speech, user side | dictation, Siri voice trigger |
| user `com.apple.speechmaintenanced` | speech model upkeep | dictation models |
| user `com.apple.suggestd` | Siri Suggestions (mail, contacts, events) | suggested contacts/events |
| user `com.apple.ContextStoreAgent` | context store agent | proactive suggestions |
| system `com.apple.contextstored` | context store, system side | proactive suggestions |
| user `com.apple.duetexpertd` | Duet "expert" predictions | app/contact predictions |
| user `com.apple.linkd` | App Intents indexer | Shortcuts actions list, Siri app actions |
| user `com.apple.siriactionsd` | Siri actions (already off in every image, fix273sa) | Shortcuts automation |
| system `com.apple.ospredictiond` | OS predictions | app launch predictions |

### Spotlight and indexing (13)

| entry | what it is, why off | what breaks without it |
|---|---|---|
| system `com.apple.metadata.mds` | Spotlight indexer: 65% of a CPU for the first 10 min | Spotlight, Finder search, mdfind, Recents |
| system `com.apple.metadata.mds.scan` | mdsync scanner | as above |
| user `com.apple.corespotlightd` | Core Spotlight (apps' indexes) | in-app search indexes |
| user `com.apple.corespotlightservice` | Core Spotlight service | as above |
| user `com.apple.managedcorespotlightd` | managed Core Spotlight | as above |
| user `com.apple.metadata.mdbulkimport` | bulk importer | as above |
| user `com.apple.spotlightknowledged` | Spotlight knowledge | Spotlight suggestions |
| user `com.apple.spotlightknowledged.importer` | its importer | as above |
| user `com.apple.spotlightknowledged.updater` | its updater | as above |
| user `com.apple.Spotlight` | the Spotlight menu/panel (Cmd-Space) | Cmd-Space search |
| user `com.apple.hybridsearchd` | semantic search | Spotlight semantic search |
| user `com.apple.parsecd` | Spotlight/Safari web suggestions (network) | Siri Suggestions in Spotlight/Safari |
| system `com.apple.diagnosticextensions.osx.spotlight.helper` | Spotlight diagnostics | nothing user-visible |

### iCloud, accounts, push, App Store (45)

| entry | what it is, why off | what breaks without it |
|---|---|---|
| system `com.apple.cloudd` | CloudKit, system | iCloud |
| user `com.apple.cloudd` | CloudKit | iCloud, iCloud Drive, sync in apps |
| user `com.apple.bird` | iCloud Drive (respawns 9x in 10 min) | iCloud Drive |
| system `com.apple.apsd` | Apple Push Notification service | push for iCloud/Messages/FaceTime/apps |
| user `com.apple.syncdefaultsd` | iCloud key-value store | settings sync |
| user `com.apple.amsaccountsd` | App Store/Media accounts | App Store, Music sign-in |
| user `com.apple.amsengagementd` | App Store engagement (marketing): 2.5% CPU idle | nothing needed |
| user `com.apple.appleaccountd` | Apple Account | Apple Account sign-in |
| user `com.apple.akd` | AuthKit (Apple ID auth) | Apple ID sign-in |
| user `com.apple.cdpd` | iCloud Keychain/CDP | iCloud Keychain |
| user `com.apple.SecureBackupDaemon` | iCloud Keychain escrow | iCloud Keychain recovery |
| user `com.apple.CallHistorySyncHelper` | call history sync | call history on other devices |
| user `com.apple.cmfsyncagent` | Communication Safety/filters sync | filter sync |
| user `com.apple.biomesyncd` | Biome sync | cross-device suggestions |
| user `com.apple.itunescloudd` | Music/TV cloud library | Music/TV library sync |
| user `com.apple.replicatord` | widget/data replication | iPhone widgets on Mac |
| user `com.apple.appplaceholdersyncd` | app placeholders sync | nothing needed |
| system `com.apple.icloud.findmydeviced` | Find My Mac | Find My |
| system `com.apple.findmymacd` | Find My Mac | Find My |
| user `com.apple.icloud.findmydeviced.findmydevice-user-agent` | Find My user agent | Find My |
| user `com.apple.findmy.findmylocateagent` | Find My locate | Find My |
| user `com.apple.icloud.searchpartyuseragent` | Find My network (crashes 10x in 10 min here) | Find My network |
| user `com.apple.familycircled` | Family Sharing | Family Sharing |
| user `com.apple.askpermissiond` | Ask to Buy | Ask to Buy |
| user `com.apple.StatusKitAgent` | Focus status sharing | Focus status in Messages |
| user `com.apple.identityservicesd` | IDS (Messages/FaceTime identity), 24 MB | Messages, FaceTime, Handoff |
| user `com.apple.imagent` | Messages agent | Messages |
| user `com.apple.imcore.imtransferagent` | Messages transfers | Messages attachments |
| user `com.apple.sociallayerd` | Shared with You | Shared with You |
| user `com.apple.swtransparencyd` | software transparency logs | nothing needed |
| user `com.apple.transparencyd` | key transparency | iMessage key verification |
| user `com.apple.followupd` | Apple ID follow-ups (Settings badges) | those badges |
| user `com.apple.storekitagent` | StoreKit | in-app purchases |
| user `com.apple.appstoreagent` | App Store agent | App Store, app updates |
| system `com.apple.appstored` | App Store daemon | App Store, app updates |
| user `com.apple.networkserviceproxy` | iCloud Private Relay | Private Relay |
| user `com.apple.MENotificationService` | Mail extension notifications | Mail extensions |
| user `com.apple.calaccessd` | Calendar access for apps | Calendar app and apps reading calendars |
| user `com.apple.remindd` | Reminders store | Reminders app |
| user `com.apple.homed` | HomeKit | Home app |
| user `com.apple.mobiletimerd` | alarms/timers | Clock app |
| user `com.apple.photolibraryd` | Photos library | Photos app, photo pickers |
| user `com.apple.amp.mediasharingd` | media sharing (Home Sharing) | Home Sharing |
| user `com.apple.AMPDeviceDiscoveryAgent` | iPhone/iPad discovery for Finder sync | device sync in Finder |
| user `com.apple.stickersd` | stickers | stickers in Messages |

### Telemetry (8)

| entry | what it is, why off | what breaks without it |
|---|---|---|
| system `com.apple.cloudtelemetryd` | cloud telemetry | nothing needed |
| user `com.apple.analyticsagent` | analytics agent | nothing needed |
| system `com.apple.SubmitDiagInfo` | sends diagnostics | nothing needed |
| system `com.apple.triald.system` | Trial (A/B experiments), system | nothing needed |
| user `com.apple.triald` | Trial, user | nothing needed |
| system `com.apple.powerexperienced` | power experience | battery usage insights |
| system `com.apple.systemstats.analysis` | system stats analysis | nothing needed |
| user `com.apple.diagnostics_agent` | diagnostics agent | nothing needed |

### Continuity and nearby devices (11)

| entry | what it is, why off | what breaks without it |
|---|---|---|
| user `com.apple.sharingd` | AirDrop, Handoff, sharing (crashes 3x) | AirDrop, Handoff, Share menu services |
| user `com.apple.rapportd` | nearby device link (crashes 2x) | Continuity, Universal Control |
| user `com.apple.AirPlayReceiverLaunchAgent` | AirPlay receiver | AirPlay to this Mac |
| user `com.apple.AirPlayUIAgent` | AirPlay UI | AirPlay menu |
| user `com.apple.cmio.ContinuityCaptureAgent` | Continuity Camera | iPhone as webcam |
| user `com.apple.coreservices.useractivityd` | Handoff activities | Handoff |
| system `com.apple.nearbyd` | nearby interaction (UWB) | nothing (no UWB) |
| system `com.apple.wifip2pd` | Wi-Fi peer to peer (AirDrop) | AirDrop |
| system `com.apple.usbmuxd` | iPhone over USB | iPhone sync/tethering over USB |
| user `com.apple.mobilerepaird` | device repair | nothing needed |
| user `com.apple.ThreadCommissionerService` | Thread network commissioning | Matter/Thread |

### Media analysis, location, phone (9)

| entry | what it is, why off | what breaks without it |
|---|---|---|
| user `com.apple.icdd` | Image Capture devices (crashes 2x) | Image Capture, scanners/cameras |
| user `com.apple.photoanalysisd` | photo analysis | Photos people/scenes |
| user `com.apple.mediaanalysisd` | media analysis (Live Text in images, visual lookup) | Live Text, Visual Look Up |
| user `com.apple.routined` | significant locations (respawns 11x) | location-based suggestions |
| system `com.apple.nfcd` | NFC | nothing (no NFC) |
| system `com.apple.seld` | secure element (Apple Pay) | Apple Pay |
| user `com.apple.videoconference.camera` | avconferenced (FaceTime media) | FaceTime |
| user `com.apple.telephonyutilities.callservicesd` | phone calls via iPhone | calls |
| user `com.apple.CommCenter` | cellular | nothing (no modem) |

### Widgets and notifications UI (3)

| entry | what it is, why off | what breaks without it |
|---|---|---|
| user `com.apple.chronod` | widget host: 15 widget extensions, ~200 MB | desktop and Notification Center widgets |
| user `com.apple.notificationcenterui.agent` | Notification Center UI (crashes 3x, respawns 13x) | notification banners and the Notification Center panel |
| user `com.apple.liveactivitiesd` | Live Activities | Live Activities |

### Screen Time and device management (12)

| entry | what it is, why off | what breaks without it |
|---|---|---|
| user `com.apple.ScreenTimeAgent` | Screen Time | Screen Time |
| user `com.apple.ScreenTimeSettingsAgent` | Screen Time settings | Screen Time pane |
| user `com.apple.ManagedSettingsAgent` | managed settings (Screen Time limits) | Screen Time limits |
| user `com.apple.parentalcontrols.check` | parental controls check | parental controls |
| user `com.apple.dmd` | device management | MDM |
| user `com.apple.mdmclient.agent` | MDM client | MDM enrolment |
| system `com.apple.mdmclient.daemon` | MDM client, system | MDM enrolment |
| system `com.apple.devicemanagementclient.managedeventsd` | managed events | MDM |
| user `com.apple.devicemanagementclient.ManagedAppsAgent` | managed apps | MDM apps |
| user `com.apple.DeviceConfigurationAgent` | device configuration | MDM |
| system `com.apple.deviceconfigurationd` | device configuration | MDM |
| user `com.apple.assessmentagent` | Automatic Assessment Configuration (exam mode) | exam apps |

### Software and accessory updates (8)

| entry | what it is, why off | what breaks without it |
|---|---|---|
| system `com.apple.mobile.softwareupdated` | software update | macOS updates (none exist for Anathema anyway) |
| user `com.apple.SoftwareUpdateNotificationManager` | update notifications (0.9% CPU idle) | update badges |
| system `com.apple.suhelperd` | update helper | as above |
| system `com.apple.UpdateSettings` | update settings tool | as above |
| system `com.apple.uarpassetmanagerd` | accessory firmware assets | AirPods/accessory updates |
| system `com.apple.uarpd` | accessory firmware updates | as above |
| system `com.apple.accessoryupdaterd` | accessory updater | as above |
| user `com.apple.MTLAssetUpgraderD` | Metal shader asset upgrade | nothing needed |

### Crash reporting and diagnostics (11)

| entry | what it is, why off | what breaks without it |
|---|---|---|
| system `com.apple.ReportCrash.Root` | crash reports, root | crash reports (.ips) of daemons |
| user `com.apple.ReportCrash` | crash reports, user | crash reports of apps |
| system `com.apple.osanalytics.osanalyticshelper` | analytics helper for reports | as above |
| system `com.apple.coresymbolicationd` | symbolication for reports: 5% CPU idle | symbolicated reports |
| system `com.apple.spindump` | hang reports | spindump, hang reports |
| user `com.apple.spindump_agent` | its agent | as above |
| system `com.apple.CrashReporterSupportHelper` | crash reporter helper | as above |
| system `com.apple.ReportMemoryException` | memory exception reports | as above |
| system `com.apple.corecaptured` | Wi-Fi/BT capture for diagnostics | nothing needed |
| system `com.apple.symptomsd` | network symptoms/analytics | network usage stats |
| system `com.apple.aslmanager` | old ASL log rotation | nothing (logd keeps the log) |

### Security daemons (relaxes security checks) (16)

| entry | what it is, why off | what breaks without it |
|---|---|---|
| system `com.apple.security.xprotectd` | XProtect malware scanning (respawns 60x in 10 min) | malware detection |
| system `com.apple.XProtect.daemon.scan.startup` | XProtect scan at boot | malware scan |
| user `com.apple.XProtect.agent.scan.startup` | XProtect scan at login | malware scan |
| system `com.apple.endpointsecurity.endpointsecurityd` | Endpoint Security (respawns 15x) | ES clients (third-party security tools) |
| system `com.apple.alf` | application firewall | the firewall |
| user `com.apple.frauddefensed` | fraud defence | nothing needed |
| system `com.apple.ValidUpdater` | certificate validity updates | revocation data updates |
| user `com.apple.swcd` | shared web credentials | password AutoFill associated domains |
| system `com.apple.AppSSODaemon` | enterprise single sign-on | Kerberos SSO |
| user `com.apple.AppSSOAgent` | its agent | as above |
| system `com.apple.GSSCred` | Kerberos credentials | Kerberos |
| system `com.apple.Kerberos.digest-service` | Kerberos digest | Kerberos |
| system `com.apple.ctkd` | smart cards (system) | smart cards |
| user `com.apple.ctkd` | smart cards (user) | smart cards |
| user `com.apple.CryptoTokenKit.ahp.agent` | smart card agent | smart cards |
| system `com.apple.ifdreader` | smart card readers | smart cards |

### Other (28)

| entry | what it is, why off | what breaks without it |
|---|---|---|
| system `com.apple.backupd` | Time Machine | backups |
| system `com.apple.backupd-helper` | Time Machine scheduler | backups |
| system `com.apple.GameController.gamecontrollerd` | game controllers | game controllers |
| user `com.apple.GameController.gamecontrolleragentd` | its agent | as above |
| system `com.apple.gamepolicyd` | Game Mode policy | Game Mode |
| system `org.cups.cupsd` | printing | printing |
| system `com.apple.netbiosd` | NetBIOS names | Windows network names |
| system `com.apple.msrpc.netlogon` | SMB domain logon | Active Directory/SMB domains |
| system `com.apple.smb.preferences` | SMB server preferences | file sharing server |
| system `com.apple.cmio.registerassistantservice` | camera plug-ins | cameras |
| system `com.apple.cmio.uvcassistantextension` | USB cameras | USB webcams |
| system `com.apple.cmio.videodriverkithostextension` | camera driver host | cameras |
| user `com.apple.replayd` | screen recording service | screen recording (Cmd-Shift-5 video) |
| user `com.apple.FolderActionsDispatcher` | Folder Actions | Folder Actions |
| user `com.apple.localizationswitcherd` | per-app language switching | per-app languages |
| user `com.apple.milod` | Wi-Fi/location ML | nothing needed |
| user `com.apple.accessibility.heard` | hearing devices | hearing aids |
| user `com.apple.accessibility.axassetsd` | accessibility asset downloads | new voices |
| user `com.apple.universalaccessAuthWarn` | accessibility permission warnings | that warning |
| system `com.apple.corebrightnessd` | Night Shift/auto brightness | Night Shift |
| system `com.apple.PowerUIAgent` | battery UI (optimised charging) | battery health UI |
| system `com.apple.wallpaper.export` | wallpaper export for lock screen | lock screen picture |
| system `com.apple.remoted` | remote device services | device debugging |
| system `com.apple.installcoordinationd` | App Store install coordination | App Store installs |
| system `com.apple.SafeEjectGPUStartupDaemon` | eGPU | eGPUs |
| user `com.apple.SafeEjectGPUAgent` | eGPU | eGPUs |
| user `com.apple.cache_delete` | purgeable space bookkeeping (deleted) | "purgeable" space reclaim |
| system `com.anathema.netdetect` | ours: networksetup every 30 s for new network cards | a card plugged in later needs a restart |

### WindowServer load (preferences) (24)

| entry | what it is, why off | what breaks without it |
|---|---|---|
| user `com.apple.universalaccess reduceTransparency = true` | no translucent menu bar, Dock, sidebars | translucency |
| user `com.apple.universalaccess reduceMotion = true` | cross-fades instead of motion | motion effects |
| user `com.apple.universalaccess increaseContrast = true` | flat contrasting borders | the soft look |
| user `.GlobalPreferences NSAutomaticWindowAnimationsEnabled = false` | no window open/close animations | those animations |
| user `.GlobalPreferences NSWindowResizeTime = 0.001` | instant sheet/resize animations | those animations |
| user `.GlobalPreferences NSScrollAnimationEnabled = false` | no smooth scrolling | smooth scrolling |
| user `.GlobalPreferences NSUseAnimatedFocusRing = false` | no animated focus ring | that animation |
| user `.GlobalPreferences QLPanelAnimationDuration = 0` | Quick Look opens at once | that animation |
| user `.GlobalPreferences AppleReduceDesktopTinting = true` | no wallpaper tinting of windows | tinting |
| user `com.apple.dock autohide = true` | Dock hidden: with software compositing the visible Dock is ~80% of WindowServer's cost (6 vs 25 updates/s) | Dock always visible |
| user `com.apple.dock autohide-delay = 0` | the hidden Dock shows at once | the delay |
| user `com.apple.dock autohide-time-modifier = 0.15` | short show/hide slide | the slow slide |
| user `com.apple.dock persistent-apps = empty` | no pinned apps (Finder and running apps still show) | pinned apps |
| user `com.apple.dock persistent-others = empty` | no Downloads stack | stacks |
| user `com.apple.dock launchanim = false` | no bouncing icons | bounce |
| user `com.apple.dock mineffect = scale` | cheapest minimize effect | genie |
| user `com.apple.dock magnification = false` | no Dock magnification | magnification |
| user `com.apple.dock expose-animation-duration = 0.1` | Mission Control at once | that animation |
| user `com.apple.dock show-recents = false` | no recent apps in the Dock | recents |
| user `com.apple.finder DisableAllAnimations = true` | no Finder animations | those animations |
| user `com.apple.WindowManager GloballyEnabled = false` | Stage Manager off | Stage Manager |
| user `com.apple.WindowManager StandardHideWidgets = true` | no widgets on the desktop | desktop widgets |
| user `com.apple.WindowManager StageManagerHideWidgets = true` | no widgets in Stage Manager | widgets |
| user `com.apple.WindowManager EnableStandardClickToShowDesktop = false` | clicking the wallpaper does not slide windows away | that gesture |
