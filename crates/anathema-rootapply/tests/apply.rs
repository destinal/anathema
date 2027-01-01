// A host tree needs the host's symlinks (var -> private/var); Windows runs the script on the memory tree (backends.rs).
#![cfg(unix)]

use plist::{Dictionary, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

fn tmpdir(tag: &str) -> PathBuf {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("rootapply-{tag}-{}-{n}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

fn put(root: &Path, rel: &str, data: &[u8]) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, data).unwrap();
}

fn dict(pairs: Vec<(&str, Value)>) -> Value {
    let mut d = Dictionary::new();
    for (k, v) in pairs {
        d.insert(k.to_string(), v);
    }
    Value::Dictionary(d)
}

fn strs(v: &[&str]) -> Value {
    Value::Array(v.iter().map(|s| Value::String(s.to_string())).collect())
}

fn bin(v: &Value) -> Vec<u8> {
    let mut o = Vec::new();
    v.to_writer_binary(&mut o).unwrap();
    o
}

fn xml(v: &Value) -> Vec<u8> {
    let mut o = Vec::new();
    v.to_writer_xml(&mut o).unwrap();
    o
}

fn load(p: &Path) -> (Value, bool) {
    let b = fs::read(p).unwrap();
    (Value::from_reader(std::io::Cursor::new(&b)).unwrap(), b.starts_with(b"bplist00"))
}

fn keys(v: &Value) -> Vec<String> {
    v.as_dictionary().unwrap().keys().cloned().collect()
}

fn names(v: &Value, key: &str) -> Vec<String> {
    v.as_dictionary().unwrap().get(key).unwrap().as_array().unwrap().iter().map(|x| x.as_string().unwrap().to_string()).collect()
}

/// AirPlay's two helpers, off until 0.2.0
const AIRPLAY: [&str; 2] = ["System/Library/LaunchDaemons/com.apple.AirPlayXPCHelper.plist", "System/Library/LaunchAgents/com.apple.AirPlayUIAgent.plist"];

/// user services moved aside for every account, as in guest/apply.sh
const USER_SERVICES_OFF: [&str; 7] = [
    "com.apple.identityservicesd",
    "com.apple.imagent",
    "com.apple.findmy.findmylocateagent",
    "com.apple.icloud.searchpartyuseragent",
    "com.apple.SoftwareUpdateNotificationManager",
    "com.apple.sirittsd",
    "com.apple.mobilerepaird",
];

/// The libraries a 64-bit Mach-O is linked with (LC_LOAD_DYLIB), sorted.
/// Homebrew hands /usr/local to the user: nothing root runs by itself may be there, nor be named by what it runs.
/// The installer stick's /usr/local/m27 is left out: install-to-disk.sh takes it off the installed system.
fn assert_nothing_root_runs_is_under_usr_local(tree: &Path) {
    let mut files = vec![tree.join("usr/libexec/init_featureflags")];
    for d in ["Library/LaunchDaemons", "System/Library/LaunchDaemons"] {
        for e in fs::read_dir(tree.join(d)).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if ["com.anathema.", "net.summyt.anathema.", "m27."].iter().any(|p| n.starts_with(p)) {
                files.push(e.path());
            }
        }
    }
    let mut at = 0;
    while at < files.len() {
        let text = String::from_utf8_lossy(&fs::read(&files[at]).unwrap()).replace("/usr/local/m27/", "").replace("/usr/local/aot/", "");
        assert!(!text.contains("/usr/local/"), "{} names a path under /usr/local", files[at].display());
        // the scripts it runs are read too
        for (i, _) in text.match_indices("/Library/Anathema/") {
            let path: String = text[i + 1..].chars().take_while(|c| c.is_ascii_alphanumeric() || "/-_.".contains(*c)).collect();
            let f = tree.join(path);
            if f.is_file() && !files.contains(&f) {
                files.push(f);
            }
        }
        at += 1;
    }
    assert!(files.len() > 5, "the check saw only {files:?}");
}

fn dylibs(b: &[u8]) -> Vec<&str> {
    let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as usize;
    let (mut at, mut v) = (32, Vec::new());
    for _ in 0..u(16) {
        if u(at) == 0xc {
            v.push(std::str::from_utf8(&b[at + u(at + 8)..at + u(at + 4)]).unwrap().trim_end_matches('\0'));
        }
        at += u(at + 4);
    }
    v.sort();
    v
}

const DOCK: &str = "System/Library/CoreServices/Dock.app/Contents/Resources/default.plist";

fn dock(apps: &[&str]) -> Value {
    let tile = |p: &&str| dict(vec![("tile-data", dict(vec![("file-data", dict(vec![("_CFURLString", Value::String(p.to_string())), ("_CFURLStringType", Value::Integer(0.into()))]))]))]);
    dict(vec![("persistent-apps", Value::Array(apps.iter().map(tile).collect()))])
}

/// Anathema.app is pinned once, only when it is installed, and a tree without the Dock's list still installs
#[test]
fn dock_pin_needs_the_app_and_the_list() {
    let work = tmpdir("dock");
    let pay = work.join("pay");
    put(&pay, "aot/list.tsv", b"");
    put(&pay, "aot/MenuBarAgent.app/Contents/Info.plist", b"info");
    put(&pay, "creds/user", b"alice\n");
    put(&pay, "creds/shd.b64", b"AQID\nBA==\n");
    put(&pay, "Index.plist", b"idx");
    let run = |tree: &Path| {
        let mf = tree.with_extension("jsonl");
        let args: Vec<String> = [tree.to_str().unwrap(), pay.to_str().unwrap(), "--manifest", mf.to_str().unwrap()].iter().map(|s| s.to_string()).collect();
        anathema_rootapply::run(&args).unwrap();
    };
    let stock = bin(&dock(&["/a.app", "/b.app"]));

    // no app, no entry
    let bare = work.join("bare");
    put(&bare, DOCK, &stock);
    run(&bare);
    assert_eq!(fs::read(bare.join(DOCK)).unwrap(), stock);

    put(&pay, "companion/Anathema.app/Contents/Info.plist", b"companion");
    put(&pay, "companion/build", b"0123abcd");
    // no default.plist is no error
    let none = work.join("none");
    fs::create_dir_all(&none).unwrap();
    run(&none);
    assert!(!none.join(DOCK).exists());

    // binary stays binary, and a second pass changes nothing
    let tree = work.join("tree");
    put(&tree, DOCK, &stock);
    run(&tree);
    let (v, b) = load(&tree.join(DOCK));
    assert!(b);
    assert_eq!(v, dock(&["/Applications/Anathema.app", "/a.app", "/b.app"]));
    let once = fs::read(tree.join(DOCK)).unwrap();
    run(&tree);
    assert_eq!(fs::read(tree.join(DOCK)).unwrap(), once);
    let _ = fs::remove_dir_all(&work);
}

/// The plain files in the places an update reaches.
fn files(tree: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    let places = ["System", "usr", "bin", "sbin", "Library/LaunchDaemons", "Library/LaunchAgents", "Library/Extensions"];
    let (mut out, mut dirs) = (std::collections::BTreeMap::new(), places.map(|p| tree.join(p)).to_vec());
    dirs.retain(|d| d.exists());
    while let Some(d) = dirs.pop() {
        for e in fs::read_dir(d).unwrap() {
            let e = e.unwrap();
            if e.file_type().unwrap().is_dir() {
                dirs.push(e.path());
            } else if e.file_type().unwrap().is_file() {
                out.insert(format!("/{}", e.path().strip_prefix(tree).unwrap().to_str().unwrap()), fs::read(e.path()).unwrap_or_default());
            }
        }
    }
    out
}

/// tools/release/kit-files.txt says which of our own files an update may bring, and from where: an update has to put each
/// where the installer does. A file in another place would be there twice on an updated Mac, one that is missing in the
/// list stops the release.
fn an_update_can_bring_what_is_ours(tree: &Path, before: &std::collections::BTreeMap<String, Vec<u8>>) {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let list = fs::read_to_string(repo.join("tools/release/kit-files.txt")).unwrap();
    let mut brought = std::collections::BTreeSet::new();
    let bytes = |p: &Path| fs::read(p).unwrap_or_else(|e| panic!("{}: {e}", p.display())).into_iter().filter(|b| *b != b'\r').collect::<Vec<_>>();
    for l in list.lines().filter_map(|l| l.strip_prefix("files")) {
        let (path, from) = l.split_once('\t').unwrap();
        // built with the Metal layer: metal_layer_in_every_build_and_no_coredisplay_setting
        if path == anathema_rootapply::iconqueue::LIBRARY {
            // only beside Apple's icon agent, which this tree has not (iconqueue.rs)
            assert!(fs::read(repo.join(from.strip_prefix("repo ").unwrap())).unwrap() == anathema_rootapply::iconqueue::LIBRARY_BYTES);
        } else if let Some(from) = from.strip_prefix("repo ") {
            assert!(bytes(&tree.join(&path[1..])) == bytes(&repo.join(from)), "{path} is another one after an installation");
        }
        brought.insert(path.to_string());
    }
    // Apple's, which each Mac makes from its own: translated, renamed, or with a line of ours
    let apples = |f: &str| {
        f.split('/').any(|n| n.ends_with(".off") || n.ends_with(".disabled-by-anathema"))
            || ["LaunchDaemons/com.apple.", "LaunchAgents/com.apple."].iter().any(|d| f.starts_with(&format!("/System/Library/{d}")))
            || [&format!("/{DOCK}"), "/System/Library/CoreServices/MenuBarAgent.app/Contents/Info.plist", "/System/Library/dyld/dyld_shared_cache_x86_64", "/usr/libexec/init_featureflags.real", "/usr/local/aot/foo", "/usr/sbin/visudo"].contains(&f)
    };
    let missing: Vec<_> = files(tree).into_iter().filter(|(f, data)| !apples(f) && before.get(f) != Some(data) && !brought.contains(f)).map(|x| x.0).collect();
    assert!(missing.is_empty(), "not in tools/release/kit-files.txt: {missing:#?}");
}

#[test]
fn applies_like_apply_sh() {
    let work = tmpdir("t");
    let (tree, pay, ds) = (work.join("tree"), work.join("pay"), work.join("ds"));
    let ld = "System/Library/LaunchDaemons";
    let nd = "private/var/db/dslocal/nodes/Default";

    put(&tree, &format!("{ld}/com.apple.foo.plist"), &bin(&dict(vec![("Label", Value::String("foo".into())), ("_PanicOnCrash", Value::Boolean(true)), ("Z", Value::Integer(1.into()))])));
    put(&tree, &format!("{ld}/com.apple.WindowServer.plist"), &xml(&dict(vec![("Label", Value::String("ws".into())), ("EnvironmentVariables", dict(vec![("OLD", Value::String("x".into()))]))])));
    put(&tree, &format!("{ld}/com.apple.bluetoothd.plist"), &bin(&dict(vec![("Label", Value::String("bt".into()))])));
    put(&tree, &format!("{ld}/com.apple.InstallerProgress.plist"), &bin(&dict(vec![("Label", Value::String("ip".into())), ("RunAtLoad", Value::Boolean(true)), ("MachServices", dict(vec![("com.apple.InstallerProgress", Value::Boolean(true))]))])));
    for j in ["LaunchDaemons/com.apple.mediaremoted", "LaunchAgents/com.apple.mediaremoteagent"] {
        put(&tree, &format!("System/Library/{j}.plist"), &bin(&dict(vec![("Label", Value::String(j.rsplit('/').next().unwrap().into()))])));
    }
    fs::create_dir_all(tree.join("private/var/db")).unwrap();
    put(&tree, "private/var/db/.AppleSetupDone", b"");
    #[cfg(unix)]
    std::os::unix::fs::symlink("private/var", tree.join("var")).unwrap();
    put(&tree, &format!("{nd}/groups/admin.plist"), &bin(&dict(vec![("name", strs(&["admin"])), ("users", strs(&["root", "old"])), ("groupmembers", strs(&["abc"]))])));
    put(&tree, "System/Library/CoreServices/UAUPlugins/ScreenTimeUAU.bundle/Contents/file", b"x");
    put(&tree, "System/Library/CoreServices/UAUPlugins/MiniLauncherPlugin.bundle/Contents/file", b"x");
    put(&tree, "System/Library/CoreServices/KeyboardSetupAssistant.app/Contents/Info.plist", b"ksa");
    put(&tree, "usr/libexec/init_featureflags", b"stock");
    put(&tree, "System/Library/dyld/dyld_shared_cache_x86_64", b"stock cache");
    put(&tree, "System/Library/dyld/dyld_shared_cache_x86_64.03", b"stock cache");
    fs::create_dir_all(tree.join("Library")).unwrap();
    let off = ["PerfPowerServices", "centaurid", "corerepaird", "iomfb_bics_daemon", "iomfb_fdr_loader", "appleh13camerad", "peakpowermanagerd", "endpointsecurity.endpointsecurityd", "security.xprotectd"];
    for j in off.iter().chain(&["ReportCrash.Root", "osanalytics.osanalyticshelper", "mobileassetd"]) {
        put(&tree, &format!("{ld}/com.apple.{j}.plist"), &bin(&dict(vec![("Label", Value::String(j.to_string()))])));
    }
    put(&tree, "System/Library/LaunchAgents/com.apple.ReportCrash.plist", b"x");
    put(&tree, "System/Library/LaunchAgents/com.apple.cmfsyncagent.plist", b"x");
    put(&tree, "System/Library/LaunchAgents/com.apple.dt.CommandLineTools.installondemand.plist", b"x");
    for j in USER_SERVICES_OFF {
        put(&tree, &format!("System/Library/LaunchAgents/{j}.plist"), b"x");
    }
    for j in AIRPLAY {
        put(&tree, j, &bin(&dict(vec![("Label", Value::String("airplay".to_string()))])));
    }
    put(&tree, "System/Library/Audio/Plug-Ins/HAL/MacAudio.driver/Contents/Info.plist", b"x");

    put(&pay, "cache/System/Library/dyld/dyld_shared_cache_x86_64", b"patched");
    put(&pay, "aot/list.tsv", b"usr/local/aot/foo\tfoo.x86\r\nusr/libexec/init_featureflags\tinit_featureflags.x86\n\n");
    put(&pay, "aot/init_featureflags.x86", b"aot 27.3");
    put(&pay, "aot/foo.x86", b"aot");
    put(&pay, "aot/MenuBarAgent.app/Contents/Info.plist", b"info");
    put(&pay, "creds/user", b"alice\n");
    put(&pay, "creds/shd.b64", b"AQID\nBA==\n");
    // a test build (--test-autologin): kcpassword in the payload turns autologin on
    put(&pay, "creds/kcpassword", b"kc");
    put(&pay, "Index.plist", b"idx");
    // the login window's picture as Apple ships it: a link to the 4:4:4 HEIC, the JPEG beside that
    for f in ["DefaultAerial.heic", "DefaultAerial.jpg"] {
        put(&tree, &format!("System/Library/Wallpapers/.default/{f}"), f.as_bytes());
    }
    fs::create_dir_all(tree.join("System/Library/CoreServices")).unwrap();
    std::os::unix::fs::symlink(anathema_rootapply::LOGIN_HEIC, tree.join(&anathema_rootapply::LOGIN_PICTURE[1..])).unwrap();
    // the companion app, and the Dock a new account is made with
    put(&pay, "companion/Anathema.app/Contents/Info.plist", b"companion");
    put(&pay, "companion/build", b"0123abcd");
    for f in ["anathema-update-helper", "anathema-driver"] {
        put(&pay, &format!("companion/Anathema.app/Contents/MacOS/{f}"), f.as_bytes());
    }
    put(&tree, DOCK, &xml(&dock(&["/System/Applications/Apps.app", "/System/Applications/Messages.app"])));

    put(&ds, "users/_www.plist", &bin(&dict(vec![("name", strs(&["_www"])), ("uid", strs(&["70"]))])));
    put(&ds, "users/helper.plist", &bin(&dict(vec![("name", strs(&["helper"])), ("uid", strs(&["501"]))])));
    put(&ds, "groups/staff.plist", &bin(&dict(vec![("name", strs(&["staff"]))])));
    // The 27.3 root tar has dslocal's Default as 0600 and some binaries as 0111: the host user must still get in.
    put(&tree, "usr/sbin/visudo", b"x");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(tree.join("usr/sbin/visudo"), fs::Permissions::from_mode(0o111)).unwrap();
        fs::set_permissions(tree.join(nd), fs::Permissions::from_mode(0o600)).unwrap();
    }

    let base = work.join("base.jsonl");
    fs::write(&base, "{\"path\":\"/Library\",\"uid\":0,\"gid\":80,\"mode\":493,\"flags\":0,\"extra\":1}\n").unwrap();
    let mf = work.join("out.jsonl");
    let args: Vec<String> = [
        tree.to_str().unwrap(), pay.to_str().unwrap(), "--manifest", mf.to_str().unwrap(),
        "--base-manifest", base.to_str().unwrap(), "--dslocal-src", ds.to_str().unwrap(),
    ].iter().map(|s| s.to_string()).collect();
    let before = files(&tree);
    anathema_rootapply::run(&args).unwrap();
    an_update_can_bring_what_is_ours(&tree, &before);

    let (v, b) = load(&tree.join(DOCK));
    assert!(!b);
    assert_eq!(v, dock(&["/Applications/Anathema.app", "/System/Applications/Apps.app", "/System/Applications/Messages.app"]));

    // renames, removals
    assert!(tree.join(format!("{ld}/com.apple.bluetoothd.plist.off")).exists());
    assert!(!tree.join(format!("{ld}/com.apple.bluetoothd.plist")).exists());
    // Mac Catalyst programs find OpenCL's CPU engine: a library for them alone (platform 6), under the name opencl273 gave it
    let engine = fs::read(tree.join("System/iOSSupport/System/Library/Frameworks/OpenCL.framework/Libraries/libxldcpuengine.dylib")).unwrap();
    assert_eq!(engine[..8], [0xcf, 0xfa, 0xed, 0xfe, 7, 0, 0, 1]);
    assert!(engine.windows(12).any(|w| w == [0x32, 0, 0, 0, 0x20, 0, 0, 0, 6, 0, 0, 0]), "LC_BUILD_VERSION, Mac Catalyst");
    // what plays needs both: they stay on
    for j in ["LaunchDaemons/com.apple.mediaremoted", "LaunchAgents/com.apple.mediaremoteagent"] {
        assert!(tree.join(format!("System/Library/{j}.plist")).exists(), "{j} is off");
    }
    // Bluetooth's job: our x86_64 program, which becomes Apple's bluetoothd when an adapter is there and holds its names otherwise
    let stub = fs::read(tree.join("usr/libexec/anathema-bluetooth")).unwrap();
    assert_eq!(stub[..8], [0xcf, 0xfa, 0xed, 0xfe, 7, 0, 0, 1]);
    let job = Value::from_file(tree.join(format!("{ld}/com.anathema.btstub.plist"))).unwrap();
    let job = job.as_dictionary().unwrap();
    assert_eq!(job["ProgramArguments"].as_array().unwrap()[0].as_string(), Some("/usr/libexec/anathema-bluetooth"));
    // bluetoothd runs as root; the program gives root up by itself when it stays. It has to come back after bluetoothd
    assert!(!job.contains_key("UserName") && !job.contains_key("GroupName"));
    assert_eq!((job["RunAtLoad"].as_boolean(), job["KeepAlive"].as_boolean()), (Some(true), Some(true)));
    // BlueTool's place too: Apple's stays silent on a PC, and bluetoothd waits for its answer
    let tool = Value::from_file(tree.join(format!("{ld}/com.anathema.bluetool.plist"))).unwrap();
    let tool = tool.as_dictionary().unwrap();
    assert_eq!(tool["ProgramArguments"].as_array().unwrap()[1].as_string(), Some("bluetool"));
    assert_eq!(tool["UserName"].as_string(), Some("nobody"));
    assert!(tool["MachServices"].as_dictionary().unwrap().contains_key("com.apple.BlueTool"));
    assert!(!tree.join(format!("{ld}/com.apple.BlueTool.plist")).exists());
    // every name in the job is one the program answers at: a client of any other would wait for ever
    let services: Vec<&String> = job["MachServices"].as_dictionary().unwrap().keys().collect();
    assert_eq!(services.len(), 15);
    for n in services {
        let c = [n.as_bytes(), b"\0"].concat();
        assert!(stub.windows(c.len()).any(|w| w == c), "{n}");
    }
    // so does the one behind softwareupdated, which itself stays off. It must never be able to start an update: it's
    // linked with these four libraries and nothing that installs, downloads or runs anything
    let stub = fs::read(tree.join("Library/Anathema/anathema-sustub")).unwrap();
    assert_eq!(stub[..8], [0xcf, 0xfa, 0xed, 0xfe, 7, 0, 0, 1]);
    assert_eq!(dylibs(&stub), [
        "/System/Library/Frameworks/CoreFoundation.framework/Versions/A/CoreFoundation",
        "/System/Library/Frameworks/Foundation.framework/Versions/C/Foundation",
        "/usr/lib/libSystem.B.dylib",
        "/usr/lib/libobjc.A.dylib",
    ]);
    let job = Value::from_file(tree.join(format!("{ld}/com.anathema.sustub.plist"))).unwrap();
    let job = job.as_dictionary().unwrap();
    assert_eq!(job["ProgramArguments"].as_array().unwrap()[0].as_string(), Some("/Library/Anathema/anathema-sustub"));
    assert_eq!(job["UserName"].as_string(), Some("nobody"));
    let services: Vec<&String> = job["MachServices"].as_dictionary().unwrap().keys().collect();
    assert_eq!(services, ["com.apple.softwareupdated", "com.apple.softwareupdated.OSUpdate"]);
    for s in services {
        let c = [b"\0", s.as_bytes(), b"\0"].concat();
        assert!(stub.windows(c.len()).any(|w| w == c), "{s}");
    }
    // Apple's window for the Command Line Tools is off; the notice has its name and can do nothing but show itself
    let la = "System/Library/LaunchAgents";
    assert!(tree.join(format!("{la}/com.apple.dt.CommandLineTools.installondemand.plist.off")).exists());
    assert!(!tree.join(format!("{la}/com.apple.dt.CommandLineTools.installondemand.plist")).exists());
    let note = fs::read(tree.join("Library/Anathema/anathema-cltnote")).unwrap();
    assert_eq!(dylibs(&note), ["/System/Library/Frameworks/CoreFoundation.framework/Versions/A/CoreFoundation", "/usr/lib/libSystem.B.dylib"]);
    let job = Value::from_file(tree.join(format!("{la}/com.anathema.cltnote.plist"))).unwrap();
    let job = job.as_dictionary().unwrap();
    assert_eq!(job["ProgramArguments"].as_array().unwrap()[0].as_string(), Some("/Library/Anathema/anathema-cltnote"));
    let services: Vec<&String> = job["MachServices"].as_dictionary().unwrap().keys().collect();
    assert_eq!(services, ["com.apple.dt.CommandLineTools.installondemand"]);
    let switched_off = Value::from_file(tree.join("private/var/db/com.apple.xpc.launchd/disabled.plist")).unwrap();
    for j in ["com.apple.softwareupdated", "com.apple.mobile.softwareupdated"] {
        assert_eq!(switched_off.as_dictionary().unwrap()[j].as_boolean(), Some(true), "{j}");
    }
    assert!(!tree.join("private/var/db/.AppleSetupDone").exists());
    assert!(!tree.join("System/Library/dyld/dyld_shared_cache_x86_64.03").exists());
    assert_eq!(fs::read(tree.join("System/Library/dyld/dyld_shared_cache_x86_64")).unwrap(), b"patched");

    // the desktop fixes of apply.sh: crash reporters stay, hardware a PC lacks goes off, bootfix is installed
    for j in off {
        assert!(tree.join(format!("{ld}/com.apple.{j}.plist.off")).exists(), "{j} still on");
    }
    assert!(tree.join(format!("{ld}/com.apple.ReportCrash.Root.plist")).exists());
    assert!(tree.join(format!("{ld}/com.apple.osanalytics.osanalyticshelper.plist")).exists());
    // dictionaries, voices, Siri's and the trust store's updates come through it
    assert!(tree.join(format!("{ld}/com.apple.mobileassetd.plist")).exists());
    assert!(tree.join("System/Library/LaunchAgents/com.apple.ReportCrash.plist").exists());
    // left on, it stops the menu bar clock
    assert!(tree.join("System/Library/LaunchAgents/com.apple.cmfsyncagent.plist.off").exists());
    assert!(!tree.join("System/Library/LaunchAgents/com.apple.cmfsyncagent.plist").exists());
    // off for every account, nothing kept per user; siriactionsd stays on (AnathemaSandbox enforces its profile)
    assert!(!tree.join("System/Library/LaunchAgents/com.apple.siriactionsd.plist.off").exists());
    for j in USER_SERVICES_OFF {
        assert!(tree.join(format!("System/Library/LaunchAgents/{j}.plist.off")).exists(), "{j}");
        assert!(!tree.join(format!("System/Library/LaunchAgents/{j}.plist")).exists(), "{j}");
        let sh = include_str!("../../../tools/m27/r273/pipeline/guest/apply.sh");
        assert!(sh.contains(j), "{j} is not in guest/apply.sh");
    }
    // without them no AirPlay speaker or screen is listed
    for j in AIRPLAY {
        assert!(tree.join(j).exists(), "{j} is off");
    }
    assert!(!include_str!("../../../tools/m27/r273/pipeline/guest/apply.sh").lines().any(|l| !l.starts_with('#') && l.contains("com.apple.AirPlay")));
    assert!(!tree.join("private/var/db/com.apple.xpc.launchd/disabled.501.plist").exists());
    assert!(tree.join("System/Library/Audio/Plug-Ins/HAL/MacAudio.driver.disabled-by-anathema/Contents/Info.plist").exists());
    assert!(!tree.join("System/Library/Audio/Plug-Ins/HAL/MacAudio.driver").exists());
    let sh = fs::read_to_string(tree.join("Library/Anathema/anathema-bootfix")).unwrap();
    assert!(sh.starts_with("#!/bin/sh\n") && !sh.contains('\r'));
    assert!(fs::read_to_string(tree.join("System/Library/LaunchDaemons/com.anathema.bootfix.plist")).unwrap().contains("com.anathema.bootfix"));
    assert!(fs::read_to_string(tree.join("Library/Anathema/anathema-battery-empty")).unwrap().contains("ioreg -rc AnathemaBatteryEmpty"));

    // _PanicOnCrash gone, still binary, order kept
    let (v, b) = load(&tree.join(format!("{ld}/com.apple.foo.plist")));
    assert!(b);
    assert_eq!(keys(&v), ["Label", "Z"]);

    assert_nothing_root_runs_is_under_usr_local(&tree);

    // Installer Progress keeps its service (Setup Assistant crashes without it) and no longer starts at boot
    let (v, _) = load(&tree.join(format!("{ld}/com.apple.InstallerProgress.plist")));
    assert_eq!(keys(&v), ["Label", "MachServices"]);

    // WindowServer stays XML with its two variables
    let (v, b) = load(&tree.join(format!("{ld}/com.apple.WindowServer.plist")));
    assert!(!b);
    let env = v.as_dictionary().unwrap().get("EnvironmentVariables").unwrap().as_dictionary().unwrap();
    assert_eq!(env.keys().cloned().collect::<Vec<_>>(), ["CA_DISABLE_OCCLUSION_CULLING", "CA_DISABLE_WINDOW_FLATTENING"]);
    assert_eq!(keys(&v), ["Label", "EnvironmentVariables"]);

    // user record
    let (v, b) = load(&tree.join(format!("{nd}/users/alice.plist")));
    assert!(b);
    assert_eq!(keys(&v), ["generateduid", "name", "uid", "gid", "shell", "realname", "home", "accountPolicyData", "ShadowHashData", "authentication_authority", "passwd"]);
    let shd = v.as_dictionary().unwrap().get("ShadowHashData").unwrap().as_array().unwrap();
    assert_eq!(shd[0].as_data().unwrap(), &[1, 2, 3, 4]);
    assert_eq!(names(&v, "uid"), ["501"]);
    assert_eq!(names(&v, "passwd"), ["********"]);
    let uuid = &names(&v, "generateduid")[0];
    assert_eq!(uuid.len(), 36);

    // dslocal copy rules
    assert!(tree.join(format!("{nd}/users/_www.plist")).exists());
    assert!(!tree.join(format!("{nd}/users/helper.plist")).exists());
    assert!(tree.join(format!("{nd}/groups/staff.plist")).exists());

    // admin group
    let (v, _) = load(&tree.join(format!("{nd}/groups/admin.plist")));
    assert_eq!(names(&v, "users"), ["root", "alice"]);
    assert!(names(&v, "groupmembers").is_empty());

    // other outputs
    // the aot step installs the 27.3 build first, then fix273c moves it to .real behind the wrapper
    assert_eq!(fs::read(tree.join("usr/libexec/init_featureflags.real")).unwrap(), b"aot 27.3");
    let ff = fs::read_to_string(tree.join("usr/libexec/init_featureflags")).unwrap();
    assert!(ff.contains("/Library/Anathema/anathema-datavol early\n") && ff.ends_with("exit 0\n"));
    assert_eq!(fs::read(tree.join("usr/local/aot/foo")).unwrap(), b"aot");
    assert!(tree.join("System/Library/CoreServices/MenuBarAgent.app/Contents/Info.plist").exists());
    // the first account and the folder new accounts are copied from get the same still picture
    for h in ["Users/alice", "Library/User Template/Non_localized"] {
        assert_eq!(fs::read(tree.join(h).join("Library/Application Support/com.apple.wallpaper/Store/Index.plist")).unwrap(), b"idx", "{h}");
        let fonts = tree.join(h).join("Library/Fonts");
        assert!(fonts.is_dir(), "{h}: a font service that starts without it never looks there");
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&fonts).unwrap().permissions()) & 0o7777, 0o700, "{h}");
    }
    assert_eq!(fs::read_link(tree.join(&anathema_rootapply::LOGIN_PICTURE[1..])).unwrap(), Path::new(anathema_rootapply::LOGIN_JPEG));
    let (v, b) = load(&tree.join("Library/Preferences/com.apple.loginwindow.plist"));
    assert!(b);
    assert_eq!(v.as_dictionary().unwrap().get("autoLoginUser").unwrap().as_string(), Some("alice"));
    // Setup Assistant: off for the first user, whom the installer has asked, on for everybody added later
    assert!(v.as_dictionary().unwrap().get("MiniBuddyLaunch").is_none());
    assert!(tree.join("Users/alice/.skipbuddy").exists());
    assert!(!tree.join("Library/User Template/Non_localized/.skipbuddy").exists());
    assert!(tree.join("System/Library/CoreServices/UAUPlugins/MiniLauncherPlugin.bundle/Contents/file").exists());
    let (v, _) = load(&tree.join("Library/Preferences/com.apple.loginwindow.plist"));
    assert_eq!(v.as_dictionary().unwrap().get("autoLoginUserScreenLocked").unwrap().as_boolean(), Some(false));
    // loginwindow doesn't open Keyboard Setup Assistant, and Change Keyboard Type in System Settings finds it
    assert_eq!(v.as_dictionary().unwrap().get(anathema_rootapply::KSA_SWITCH).and_then(Value::as_boolean), Some(true));
    assert_eq!(fs::read(tree.join("System/Library/CoreServices/KeyboardSetupAssistant.app/Contents/Info.plist")).unwrap(), b"ksa");
    assert_eq!(fs::read(tree.join("private/etc/kcpassword")).unwrap(), b"kc");
    // the login window has no screen saver; a session keeps macOS's own idle time, its saver is the only idle lock
    let (v, _) = load(&tree.join("Library/Preferences/com.apple.screensaver.plist"));
    assert_eq!(v.as_dictionary().unwrap().get("loginWindowIdleTime").unwrap().as_signed_integer(), Some(0));
    assert!(!v.as_dictionary().unwrap().contains_key("idleTime"));
    assert!(!tree.join("Users/alice/Library/Preferences/ByHost").exists());
    assert!(fs::read_to_string(tree.join("System/Library/LaunchDaemons/com.anathema.necp.plist")).unwrap().contains("net.necp.drop_management_level=0"));
    let da = Value::from_file(tree.join("Library/Preferences/SystemConfiguration/com.apple.DiskArbitration.diskarbitrationd.plist")).unwrap();
    assert_eq!(da.as_dictionary().unwrap().get("DADisableUnreadableNotification").unwrap().as_boolean(), Some(true));
    // the answer dasd would store itself after Apple's Sandbox refused its question (else dasd and cloudd wait for good)
    let das: plist::Value = plist::from_bytes(&fs::read(tree.join("private/var/root/Library/Preferences/com.apple.duetactivityscheduler.plist")).unwrap()).unwrap();
    assert_eq!(das.as_dictionary().unwrap().get("pluggedInPredictionInterval").unwrap().as_real(), Some(0.0));
    assert!(fs::read_to_string(tree.join("Library/Preferences/FeatureFlags/Domain/FuseBoard.plist")).unwrap().contains("<key>enable_skybridge</key>"));
    // hybridsearchd's job is off only when all three of its features are
    let glp: plist::Value = plist::from_file(tree.join("Library/Preferences/FeatureFlags/Domain/GenerativeLearningPlatform.plist")).unwrap();
    for k in ["PlatformDaemons", "ObservationIndexing", "MailIndexing"] {
        assert_eq!(glp.as_dictionary().unwrap()[k].as_dictionary().unwrap()["Enabled"].as_boolean(), Some(false), "{k}");
    }
    let moved = tree.join("System/Library/CoreServices/UAUPlugins.off/ScreenTimeUAU.bundle/Contents/file");
    assert!(moved.exists());
    assert!(!tree.join("System/Library/CoreServices/UAUPlugins/ScreenTimeUAU.bundle").exists());

    // manifest
    let text = fs::read_to_string(&mf).unwrap();
    let mut m: HashMap<String, (u64, u64, u64)> = HashMap::new();
    let mut order = Vec::new();
    for l in text.lines() {
        let j: serde_json::Value = serde_json::from_str(l).unwrap();
        let g = |k: &str| j[k].as_u64().unwrap();
        order.push(j["path"].as_str().unwrap().to_string());
        m.insert(j["path"].as_str().unwrap().to_string(), (g("uid"), g("gid"), g("mode")));
    }
    let mut sorted = order.clone();
    sorted.sort();
    assert_eq!(order, sorted);
    let n = format!("/{nd}");
    #[cfg(unix)]
    {
        // the real modes survive the host's u+rwx opening up
        assert_eq!(m[&n], (0, 0, 0o600));
        assert_eq!(m["/usr/sbin/visudo"], (0, 0, 0o111));
    }
    assert_eq!(m[&format!("{n}/users/alice.plist")], (0, 0, 0o600));
    // the first account's home as macOS 27.3 makes one: the other accounts reach Public and nothing else
    for (p, mode) in [
        ("", 0o750),
        ("/Desktop", 0o700),
        ("/Documents", 0o700),
        ("/Downloads", 0o700),
        ("/Library", 0o700),
        ("/Library/Application Support", 0o755),
        ("/Library/Caches", 0o700),
        ("/Library/Compositions", 0o700),
        ("/Library/Containers", 0o700),
        ("/Library/Daemon Containers", 0o700),
        ("/Library/Favorites", 0o700),
        ("/Library/Group Containers", 0o700),
        ("/Library/Input Methods", 0o700),
        ("/Library/Preferences", 0o700),
        ("/Movies", 0o700),
        ("/Music", 0o700),
        ("/Pictures", 0o700),
        ("/Public", 0o755),
        ("/Public/Drop Box", 0o733),
        ("/Library/.localized", 0o644),
        ("/Pictures/.localized", 0o644),
        ("/Public/Drop Box/.localized", 0o644),
    ] {
        assert_eq!(m[&format!("/Users/alice{p}")], (501, 20, mode), "~{p}");
        assert!(tree.join(format!("Users/alice{p}")).exists(), "~{p}");
    }
    assert_eq!(m["/Library/Preferences"].1, 80, "new dirs take the parent's group from the base manifest");
    assert_eq!(m["/usr/libexec/init_featureflags"], (0, 0, 0o755));
    assert_eq!(m["/Library/Anathema/anathema-bootfix"], (0, 0, 0o755));
    assert_eq!(m["/Library/Anathema/anathema-datavol"], (0, 0, 0o755));
    assert_eq!(m["/usr/libexec/mantashutdownhelper"], (0, 0, 0o755));
    assert_eq!(m["/System/Library/LaunchDaemons/com.anathema.bootfix.plist"], (0, 0, 0o644));
    assert_eq!(m["/Library/Anathema"], (0, 0, 0o755));
    assert_eq!(m["/Library/Anathema/anathema-battery-empty"], (0, 0, 0o755));
    assert!(!tree.join("usr/local/sbin/anathema-battery-empty").exists());
    assert_eq!(m["/System/Library/LaunchDaemons/net.summyt.anathema.battery-empty.plist"], (0, 0, 0o644));
    assert_eq!(m["/Library/Anathema/anathema-wifi-return"], (0, 0, 0o755));
    assert_eq!(m["/Library/Anathema/anathema-brightness"], (0, 0, 0o755));
    assert_eq!(m["/System/Library/LaunchDaemons/net.summyt.anathema.wifi-return.plist"], (0, 0, 0o644));
    assert_eq!(m["/System/Library/LaunchDaemons/net.summyt.anathema.brightness.plist"], (0, 0, 0o644));
    assert_eq!(m["/Library/Anathema/anathema-sharp-default"], (0, 0, 0o755));
    assert_eq!(m["/System/Library/LaunchAgents/net.summyt.anathema.sharp-default.plist"], (0, 0, 0o644));
    assert_eq!(m["/Library/Anathema/anathema-login-audio"], (0, 0, 0o755));
    assert_eq!(m["/System/Library/LaunchDaemons/net.summyt.anathema.login-audio.plist"], (0, 0, 0o644));
    assert_eq!(m["/private/etc/kcpassword"], (0, 0, 0o600));
    assert_eq!(m["/Library/Preferences/com.apple.screensaver.plist"], (0, 0, 0o644));
    assert_eq!(m["/System/Library/dyld/dyld_shared_cache_x86_64"], (0, 0, 0o755));
    assert!(m.contains_key("/System/Library/CoreServices/UAUPlugins.off/ScreenTimeUAU.bundle"));
    assert!(m.contains_key("/System/Library/CoreServices/UAUPlugins.off/ScreenTimeUAU.bundle/Contents/file"));
    assert!(!m.contains_key("/System/Library/CoreServices/UAUPlugins/ScreenTimeUAU.bundle"));
    assert!(m.contains_key("/System/Library/LaunchDaemons/com.apple.bluetoothd.plist.off"));
    assert_eq!(m["/usr/libexec/anathema-bluetooth"], (0, 0, 0o755));
    let clcat = "/System/iOSSupport/System/Library/Frameworks/OpenCL.framework";
    for p in [clcat.to_string(), format!("{clcat}/Libraries"), format!("{clcat}/Libraries/libxldcpuengine.dylib")] {
        assert_eq!(m[p.as_str()], (0, 0, 0o755), "{p}");
    }
    assert_eq!(m["/System/Library/LaunchDaemons/com.anathema.btstub.plist"], (0, 0, 0o644));
    // the silent output: coreaudiod takes a plug-in, launchd a job, only from root
    let hal = "/Library/Audio/Plug-Ins/HAL/AnathemaNoSound.driver";
    for (p, mode) in [("", 0o755), ("/Contents", 0o755), ("/Contents/MacOS", 0o755), ("/Contents/MacOS/AnathemaNoSound", 0o755), ("/Contents/Info.plist", 0o644)] {
        assert_eq!(m[&format!("{hal}{p}")[..]], (0, 0, mode), "{p}");
    }
    assert_eq!(m["/Library/Anathema/anathema-nosoundd"], (0, 0, 0o755));
    assert_eq!(m["/System/Library/LaunchDaemons/com.anathema.nosound.plist"], (0, 0, 0o644));
    assert_eq!(m["/Library/Anathema/anathema-sustub"], (0, 0, 0o755));
    assert_eq!(m["/System/Library/LaunchDaemons/com.anathema.sustub.plist"], (0, 0, 0o644));
    assert_eq!(m["/Library/Anathema/anathema-cltnote"], (0, 0, 0o755));
    assert_eq!(m["/System/Library/LaunchAgents/com.anathema.cltnote.plist"], (0, 0, 0o644));
    assert!(!m.contains_key("/private/var/db/.AppleSetupDone"));
    assert_eq!(m["/System/Library/CoreServices/MenuBarAgent.app/Contents/Info.plist"].0, 0);
    let _ = uuid;
    let _ = fs::remove_dir_all(&work);
}

/// a shipped build (no creds/kcpassword): nothing logs the user in, and what an earlier apply or a donor left is taken out
#[test]
fn no_autologin_without_kcpassword() {
    let work = tmpdir("nokc");
    let (tree, pay) = (work.join("tree"), work.join("pay"));
    let ll = "Library/Preferences/com.apple.loginwindow.plist";

    // a tree that was applied as a test build before, with an unrelated loginwindow key that must survive
    put(&tree, ll, &bin(&dict(vec![
        ("autoLoginUser", Value::String("bob".into())),
        ("autoLoginUserScreenLocked", Value::Boolean(false)),
        ("MiniBuddyLaunch", Value::Boolean(false)),
        ("SHOWFULLNAME", Value::Boolean(true)),
    ])));
    put(&tree, "private/etc/kcpassword", b"stale");
    // where an earlier version put it
    put(&tree, "System/Library/CoreServices/KeyboardSetupAssistant.app.disabled-by-anathema/Contents/Info.plist", b"ksa");
    #[cfg(unix)]
    std::os::unix::fs::symlink("private/etc", tree.join("etc")).unwrap();

    put(&pay, "aot/list.tsv", b"");
    put(&pay, "aot/MenuBarAgent.app/Contents/Info.plist", b"info");
    put(&pay, "creds/user", b"alice\n");
    put(&pay, "creds/shd.b64", b"AQID\nBA==\n");
    put(&pay, "Index.plist", b"idx");
    assert!(!pay.join("creds/kcpassword").exists());

    let mf = work.join("out.jsonl");
    let args: Vec<String> = [tree.to_str().unwrap(), pay.to_str().unwrap(), "--manifest", mf.to_str().unwrap()].iter().map(|s| s.to_string()).collect();
    anathema_rootapply::run(&args).unwrap();

    let (v, b) = load(&tree.join(ll));
    assert!(b);
    let d = v.as_dictionary().unwrap();
    assert!(d.get("autoLoginUser").is_none(), "a stale autoLoginUser survived");
    assert!(d.get("autoLoginUserScreenLocked").is_none(), "autoLoginUserScreenLocked was left or written");
    assert_eq!(d.get("SHOWFULLNAME").unwrap().as_boolean(), Some(true));
    assert_eq!(d.get(anathema_rootapply::KSA_SWITCH).and_then(Value::as_boolean), Some(true));
    assert_eq!(fs::read(tree.join(&anathema_rootapply::KSA[1..]).join("Contents/Info.plist")).unwrap(), b"ksa");
    assert!(!tree.join(&anathema_rootapply::KSA_OFF[1..]).exists());
    assert!(d.get("MiniBuddyLaunch").is_none(), "a stale MiniBuddyLaunch keeps Setup Assistant from later users");
    assert!(!tree.join("private/etc/kcpassword").exists(), "a stale kcpassword survived");
    assert!(!fs::read_to_string(&mf).unwrap().contains("kcpassword"));

    // the password still goes into the user record, so the login window accepts it
    let (v, _) = load(&tree.join("private/var/db/dslocal/nodes/Default/users/alice.plist"));
    assert_eq!(v.as_dictionary().unwrap().get("ShadowHashData").unwrap().as_array().unwrap()[0].as_data().unwrap(), &[1, 2, 3, 4]);
    assert_eq!(names(&v, "passwd"), ["********"]);

    // and a fresh tree with no loginwindow file at all gets no autologin keys either, only the one about keyboards
    let (tree2, mf2) = (work.join("tree2"), work.join("out2.jsonl"));
    fs::create_dir_all(&tree2).unwrap();
    let args: Vec<String> = [tree2.to_str().unwrap(), pay.to_str().unwrap(), "--manifest", mf2.to_str().unwrap()].iter().map(|s| s.to_string()).collect();
    anathema_rootapply::run(&args).unwrap();
    assert_eq!(keys(&load(&tree2.join(ll)).0), [anathema_rootapply::KSA_SWITCH]);
    assert!(!tree2.join("private/etc/kcpassword").exists());
    let _ = fs::remove_dir_all(&work);
}

/// Every build with the Metal layer in its assets: the Vulkan package's /Library/Anathema/Vulkan part (nothing of
/// it in /usr/local) and the Metal bundle, root-owned; NVK only where the payload has it. CoreDisplay gets no setting: a NO
/// there keeps the desktop off every graphics card, and the card can come after the installation. Folders the system already has keep their
/// owner and mode.
#[test]
fn metal_layer_in_every_build_and_no_coredisplay_setting() {
    let work = tmpdir("metal");
    let (pkg, pay) = (work.join("pkg"), work.join("pay"));
    put(&pkg, "Library/Anathema/Vulkan/lib/libvulkan.1.dylib", b"loader");
    put(&pkg, "Library/Anathema/Vulkan/LICENSES/mesa-license.rst", b"mit");
    put(&pkg, "usr/local/share/vulkan/icd.d/anathema_venus_icd.x86_64.json", b"{\"library_path\": \"/Library/Anathema/Vulkan/lib/libvulkan_virtio.dylib\"}");
    put(&pkg, "Library/Anathema/Vulkan/icd.d/venus.json", b"{\"library_path\": \"/Library/Anathema/Vulkan/lib/libvulkan_virtio.dylib\"}");
    put(&pkg, "Library/Anathema/Vulkan/lib/libvulkan_virtio.dylib", b"venus");
    std::os::unix::fs::symlink("/Library/Anathema/Vulkan/lib/libvulkan.1.dylib", pkg.join("Library/Anathema/Vulkan/lib/libvulkan.dylib")).unwrap();
    put(&pkg, "Library/Anathema/Vulkan/lib/libvulkan_lvp.dylib", b"lavapipe");
    put(&pkg, "Library/Anathema/Vulkan/bin/vktest", b"a test program");
    fs::create_dir_all(pkg.join("usr/local/lib")).unwrap();
    std::os::unix::fs::symlink("/Library/Anathema/Vulkan/lib/libvulkan.1.dylib", pkg.join("usr/local/lib/libvulkan.dylib")).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(pkg.join("Library/Anathema/Vulkan/lib/libvulkan.1.dylib"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(pkg.join("Library"), fs::Permissions::from_mode(0o700)).unwrap();
    }
    fs::create_dir_all(pay.join("gpu")).unwrap();
    // build-vulkan.sh's own tar line (GNU tar), uncompressed as payload::metal_layer leaves it; a Mac's own tar would
    // write extended headers, which no real layer has
    let bsd = String::from_utf8_lossy(&std::process::Command::new("tar").arg("--version").output().unwrap().stdout).contains("bsdtar");
    let format: &[&str] = if bsd { &["--format=ustar"] } else { &[] };
    let st = std::process::Command::new("tar").env("COPYFILE_DISABLE", "1").args(format).args(["-C", pkg.to_str().unwrap(), "--owner=0", "--group=0", "--numeric-owner", "-cf"]).arg(pay.join("gpu/vulkan.tar")).arg(".").status().unwrap();
    assert!(st.success());
    // NVK's package, which only a payload for NVIDIA cards has: here the second one
    let nvk = work.join("nvk");
    put(&nvk, "Library/Anathema/Vulkan/lib/libvulkan_nouveau.dylib", b"nvk");
    put(&nvk, "usr/local/share/vulkan/icd.d/anathema_nvk_icd.x86_64.json", b"{\"nvk\"}");
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(nvk.join("Library/Anathema/Vulkan/lib/libvulkan_nouveau.dylib"), fs::Permissions::from_mode(0o755)).unwrap();
    }
    // hasvk's, the same way
    let hasvk = work.join("hasvk");
    put(&hasvk, "Library/Anathema/Vulkan/lib/libvulkan_intel_hasvk.dylib", b"hasvk");
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(hasvk.join("Library/Anathema/Vulkan/lib/libvulkan_intel_hasvk.dylib"), fs::Permissions::from_mode(0o755)).unwrap();
    }
    // RADV's, the same way
    let radv = work.join("radv");
    put(&radv, "Library/Anathema/Vulkan/lib/libvulkan_radeon.dylib", b"radv");
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(radv.join("Library/Anathema/Vulkan/lib/libvulkan_radeon.dylib"), fs::Permissions::from_mode(0o755)).unwrap();
    }
    put(&pay, "gpu/AnathemaMetal.bundle/Contents/Info.plist", b"<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>AnathemaMetalMark</key><string>0123456789abcdef</string></dict></plist>");
    put(&pay, "gpu/AnathemaMetal.bundle/Contents/Frameworks/libanametal.dylib", format!("..\0{}/lib\0", anathema_rootapply::vulkan_folder("0123456789abcdef")).as_bytes());
    put(&pay, "gpu/AnathemaMetal.bundle/Contents/MacOS/AnathemaMetalGate", b"gate");
    put(&pay, "gpu/AnathemaMetal.bundle/Contents/Resources/Metal/metalshaders", b"job");
    put(&pay, "gpu/AnathemaMetal.bundle/Contents/Resources/Metal/pipelines.txt", b"list");
    put(&pay, "gpu/AnathemaMetal.bundle/Contents/Resources/Metal/net.summyt.anathema.metalshaders.plist", b"plist");
    put(&pay, "aot/list.tsv", b"");
    put(&pay, "aot/MenuBarAgent.app/Contents/Info.plist", b"info");
    put(&pay, "creds/user", b"alice\n");
    put(&pay, "creds/shd.b64", b"AQID\nBA==\n");
    put(&pay, "Index.plist", b"idx");

    put(&pay, "firmware/0/dir", b"/private/var/db/anathema/firmware");
    put(&pay, "firmware/0/files/iwlwifi-cc-a0-77.ucode", b"intel");
    put(&pay, "firmware/1/dir", b"/private/var/db/nvclean");
    put(&pay, "firmware/1/files/gsp_ga10x.bin", b"gsp");
    let cd = "Library/Preferences/com.apple.CoreDisplay.plist";
    for drivers in [false, true] {
        if drivers {
            for (from, to) in [(&nvk, "gpu/nvk.tar"), (&hasvk, "gpu/hasvk.tar"), (&radv, "gpu/radv.tar")] {
                let st = std::process::Command::new("tar").args(["-C", from.to_str().unwrap(), "--format=ustar", "--owner=0", "--group=0", "--numeric-owner", "-cf"]).arg(pay.join(to)).arg(".").status().unwrap();
                assert!(st.success());
            }
        }
        let tree = work.join(format!("tree-{drivers}"));
        fs::create_dir_all(tree.join("Library")).unwrap();
        let ws = "System/Library/LaunchDaemons/com.apple.WindowServer.plist";
        put(&tree, ws, &xml(&dict(vec![("Label", Value::String("ws".into()))])));
        let base = work.join("base.jsonl");
        fs::write(&base, "{\"path\":\"/Library\",\"uid\":0,\"gid\":80,\"mode\":493,\"flags\":0,\"extra\":1}\n").unwrap();
        let mf = work.join(format!("out-{drivers}.jsonl"));
        let args: Vec<String> = [tree.to_str().unwrap(), pay.to_str().unwrap(), "--manifest", mf.to_str().unwrap(), "--base-manifest", base.to_str().unwrap()].iter().map(|s| s.to_string()).collect();
        anathema_rootapply::run(&args).unwrap();

        assert_eq!(fs::read(tree.join("System/Library/Extensions/AnathemaMetal-0123456789abcdef.bundle/Contents/Resources/Vulkan/lib/libvulkan.1.dylib")).unwrap(), b"loader");
        assert_eq!(fs::read(tree.join("System/Library/Extensions/AnathemaMetal-0123456789abcdef.bundle/Contents/Resources/Vulkan/icd.d/venus.json")).unwrap(), b"{\"library_path\": \"/System/Library/Extensions/AnathemaMetal-0123456789abcdef.bundle/Contents/Resources/Vulkan/lib/libvulkan_virtio.dylib\"}");
        assert!(!tree.join("Library/Anathema/Vulkan").exists(), "a folder without the mark");
        assert!(!tree.join("Library/Anathema/Vulkan-0123456789abcdef").exists(), "drivers where sandboxed programs can't read them");
        assert_eq!(fs::read_link(tree.join("System/Library/Extensions/AnathemaMetal-0123456789abcdef.bundle/Contents/Resources/Vulkan/lib/libvulkan.dylib")).unwrap(), Path::new("/System/Library/Extensions/AnathemaMetal-0123456789abcdef.bundle/Contents/Resources/Vulkan/lib/libvulkan.1.dylib"));
        assert_eq!(fs::read(tree.join("System/Library/Extensions/AnathemaMetal-0123456789abcdef.bundle/Contents/MacOS/AnathemaMetalGate")).unwrap(), b"gate");
        let m: HashMap<String, serde_json::Value> = fs::read_to_string(&mf).unwrap().lines().map(|l| {
            let v: serde_json::Value = serde_json::from_str(l).unwrap();
            (v["path"].as_str().unwrap().to_string(), v)
        }).collect();
        let e = |p: &str| m.get(p).unwrap_or_else(|| panic!("{p} not in the manifest"));
        assert_eq!((e("/System/Library/Extensions/AnathemaMetal-0123456789abcdef.bundle/Contents/Resources/Vulkan/lib/libvulkan.1.dylib")["uid"].as_u64(), e("/System/Library/Extensions/AnathemaMetal-0123456789abcdef.bundle/Contents/Resources/Vulkan/lib/libvulkan.1.dylib")["mode"].as_u64().map(|m| m & 0o7777)), (Some(0), Some(0o755)));
        assert!(!m.keys().any(|k| k.contains("/Vulkan/bin")) && !tree.join("System/Library/Extensions/AnathemaMetal-0123456789abcdef.bundle/Contents/Resources/Vulkan/bin").exists(), "test programs where sandboxed programs can read them");
        // what the packages have in /usr/local stays out: an update would leave names of a folder there that the next one deletes
        for p in ["/usr/local/share/vulkan", "/usr/local/lib/libvulkan.dylib"] {
            assert!(fs::symlink_metadata(tree.join(&p[1..])).is_err() && !m.keys().any(|k| k.starts_with(p)), "{p}");
        }
        assert_eq!(e("/System/Library/Extensions/AnathemaMetal-0123456789abcdef.bundle/Contents/MacOS/AnathemaMetalGate")["mode"].as_u64().map(|m| m & 0o7777), Some(0o755));
        // root's job for the shaders: program, list and launchd's file in their places and no second time in the bundle, its folder empty
        for (p, mode) in [("/Library/Anathema/Metal-0123456789abcdef", 0o755), ("/Library/Anathema/Metal-0123456789abcdef/metalshaders", 0o755), ("/Library/Anathema/Metal-0123456789abcdef/pipelines.txt", 0o644),
            ("/System/Library/LaunchDaemons/net.summyt.anathema.metalshaders.plist", 0o644), ("/Library/Anathema/Shaders-0123456789abcdef", 0o755)] {
            assert_eq!((e(p)["uid"].as_u64(), e(p)["gid"].as_u64(), e(p)["mode"].as_u64().map(|m| m & 0o7777)), (Some(0), Some(0), Some(mode)), "{p}");
        }
        assert_eq!(fs::read_dir(tree.join("Library/Anathema/Shaders-0123456789abcdef")).unwrap().count(), 0);
        assert!(!tree.join("System/Library/Extensions/AnathemaMetal-0123456789abcdef.bundle/Contents/Resources/Metal").exists());
        assert_eq!(fs::read(tree.join("private/var/db/nvclean/gsp_ga10x.bin")).unwrap(), b"gsp");
        let fw = "/private/var/db/anathema/firmware";
        assert_eq!(fs::read(tree.join("private/var/db/anathema/firmware/iwlwifi-cc-a0-77.ucode")).unwrap(), b"intel");
        for (p, mode) in [(fw.to_string(), 0o755), (format!("{fw}/iwlwifi-cc-a0-77.ucode"), 0o644)] {
            assert_eq!((e(&p)["uid"].as_u64(), e(&p)["mode"].as_u64().map(|m| m & 0o7777)), (Some(0), Some(mode)), "only root writes there: {p}");
        }
        for (p, mode) in [("/System/Library/Extensions/AnathemaMetal-0123456789abcdef.bundle/Contents/Resources/Vulkan/lib/libvulkan_nouveau.dylib", 0o755), ("/System/Library/Extensions/AnathemaMetal-0123456789abcdef.bundle/Contents/Resources/Vulkan/lib/libvulkan_intel_hasvk.dylib", 0o755), ("/System/Library/Extensions/AnathemaMetal-0123456789abcdef.bundle/Contents/Resources/Vulkan/lib/libvulkan_radeon.dylib", 0o755)] {
            assert_eq!(tree.join(&p[1..]).is_file(), drivers, "{p}");
            assert_eq!(m.get(p).map(|v| (v["uid"].as_u64(), v["gid"].as_u64(), v["mode"].as_u64().map(|m| m & 0o7777))), drivers.then_some((Some(0), Some(0), Some(mode))), "{p}");
        }
        // the package's own /Library entry (0700 here) does not change the system's folder
        if let Some(l) = m.get("/Library") {
            assert_eq!((l["gid"].as_u64(), l["mode"].as_u64().map(|m| m & 0o7777)), (Some(80), Some(0o755)), "/Library changed: {l}");
        }
        assert!(!tree.join(cd).exists() && !m.contains_key(&format!("/{cd}")), "a CoreDisplay setting written");
        // window flattening is off in every image: whether a card draws is decided at each start
        let (v, _) = load(&tree.join(ws));
        let env = v.as_dictionary().unwrap().get("EnvironmentVariables").unwrap().as_dictionary().unwrap();
        assert!(env.contains_key("CA_DISABLE_WINDOW_FLATTENING"));
    }
    let _ = fs::remove_dir_all(&work);
}

/// The Metal layer would leave these out and draw in software: the build has to stop.
#[test]
fn a_metal_layer_that_would_not_be_used_stops_the_build() {
    let work = tmpdir("metal-bad");
    let run = |name: &str, drivers: &[&str], base: &str, mark: &str| {
        let (pkg, pay, tree) = (work.join(name).join("pkg"), work.join(name).join("pay"), work.join(name).join("tree"));
        for d in drivers {
            put(&pkg, &format!("Library/Anathema/Vulkan/lib/libvulkan_{d}.dylib"), b"driver");
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(pkg.join(format!("Library/Anathema/Vulkan/lib/libvulkan_{d}.dylib")), fs::Permissions::from_mode(0o755)).unwrap();
        }
        if name == "loose-file" {
            put(&pkg, "Library/Anathema/Vulkan/LICENSES/mit.txt", b"mit");
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(pkg.join("Library/Anathema/Vulkan/LICENSES/mit.txt"), fs::Permissions::from_mode(0o666)).unwrap();
        }
        fs::create_dir_all(pay.join("gpu")).unwrap();
        fs::create_dir_all(tree.join("Library")).unwrap();
        assert!(std::process::Command::new("tar").arg("-C").arg(&pkg).args(["--format=ustar", "--owner=0", "--group=0", "-cf"]).arg(pay.join("gpu/vulkan.tar")).arg(".").status().unwrap().success());
        put(&pay, "gpu/AnathemaMetal.bundle/Contents/Info.plist", format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>AnathemaMetalMark</key><string>{mark}</string></dict></plist>").as_bytes());
        put(&pay, "gpu/AnathemaMetal.bundle/Contents/MacOS/AnathemaMetalGate", b"gate");
        // where the layer looks: up to 12-24 it was a folder of /Library
        let looks = if name == "old-layer" { format!("/Library/Anathema/Vulkan-{mark}/lib") } else { format!("{}/lib", anathema_rootapply::vulkan_folder(mark)) };
        put(&pay, "gpu/AnathemaMetal.bundle/Contents/Frameworks/libanametal.dylib", format!("..\0{looks}\0").as_bytes());
        if name.starts_with("nvk") {
            let nvk = work.join(name).join("nvk");
            put(&nvk, "Library/Anathema/Vulkan/LICENSES/nvk/mesa-MIT", b"mit");
            if name == "nvk" {
                put(&nvk, "Library/Anathema/Vulkan/lib/libvulkan_nouveau.dylib", b"driver");
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(nvk.join("Library/Anathema/Vulkan/lib/libvulkan_nouveau.dylib"), fs::Permissions::from_mode(0o755)).unwrap();
            }
            assert!(std::process::Command::new("tar").arg("-C").arg(&nvk).args(["--format=ustar", "--owner=0", "--group=0", "-cf"]).arg(pay.join("gpu/nvk.tar")).arg(".").status().unwrap().success());
        }
        for f in ["metalshaders", "pipelines.txt", "net.summyt.anathema.metalshaders.plist"].iter().filter(|f| name != "no-job" || **f != "metalshaders") {
            put(&pay, &format!("gpu/AnathemaMetal.bundle/Contents/Resources/Metal/{f}"), b"job");
        }
        put(&pay, "aot/list.tsv", b"");
        put(&pay, "aot/MenuBarAgent.app/Contents/Info.plist", b"info");
        put(&pay, "creds/user", b"alice\n");
        put(&pay, "creds/shd.b64", b"AQID\nBA==\n");
        put(&pay, "Index.plist", b"idx");
        if name == "planted" {
            put(&tree, &format!("System/Library/Extensions/AnathemaMetal-{mark}.bundle/Contents/Resources/Vulkan/lib/libvulkan_evil.dylib"), b"not ours");
        }
        if name == "planted-shaders" {
            put(&tree, &format!("Library/Anathema/Shaders-{mark}/10de-2191.anapc"), b"not ours");
        }
        let b = work.join(name).join("base.jsonl");
        fs::write(&b, base).unwrap();
        let args = [tree.to_str().unwrap(), pay.to_str().unwrap(), "--manifest", work.join(name).join("out.jsonl").to_str().unwrap(), "--base-manifest", b.to_str().unwrap()].map(str::to_string);
        anathema_rootapply::run(&args).map(|_| ()).map_err(|e| format!("{e:#}"))
    };
    const GOOD: &str = "{\"path\":\"/Library\",\"uid\":0,\"gid\":80,\"mode\":493,\"flags\":0,\"extra\":1}\n";
    const M: &str = "0123456789abcdef";
    run("good", &["virtio", "lvp"], GOOD, M).unwrap();
    run("nvk", &["virtio", "lvp"], GOOD, M).unwrap();
    assert!(run("nvk-empty", &["virtio", "lvp"], GOOD, M).unwrap_err().contains("libvulkan_nouveau.dylib is missing"));
    assert!(run("old-layer", &["virtio", "lvp"], GOOD, M).unwrap_err().contains("doesn't look for its Vulkan drivers in /System/Library/Extensions"));
    assert!(run("no-job", &["virtio", "lvp"], GOOD, M).unwrap_err().contains("metalshaders is missing"));
    assert!(run("planted-shaders", &["virtio", "lvp"], GOOD, M).unwrap_err().contains("Shaders-0123456789abcdef is already there"));
    assert!(run("loose-file", &["virtio", "lvp"], GOOD, M).unwrap_err().contains("LICENSES/mit.txt (owner 0, mode 666) must be root's alone"));
    assert!(run("no-lvp", &["virtio"], GOOD, M).unwrap_err().contains("libvulkan_lvp.dylib is missing"));
    assert!(run("writable", &["virtio", "lvp"], &GOOD.replace("493", "509"), M).unwrap_err().contains("/Library (owner 0, mode 775) can be written"));
    assert!(run("owner", &["virtio", "lvp"], &GOOD.replace("\"uid\":0", "\"uid\":501"), M).unwrap_err().contains("owner 501"));
    let root = "{\"path\":\"/\",\"uid\":0,\"gid\":0,\"mode\":511,\"flags\":0,\"extra\":1}\n";
    assert!(run("root", &["virtio", "lvp"], &format!("{root}{GOOD}"), M).unwrap_err().contains("/ (owner 0, mode 777) can be written"));
    assert!(run("planted", &["virtio", "lvp"], GOOD, M).unwrap_err().contains("is already there"));
    assert!(run("mark", &["virtio", "lvp"], GOOD, "../../../tmp/evil").unwrap_err().contains("has no mark"));
}
