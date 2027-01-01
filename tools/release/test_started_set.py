#!/usr/bin/env python3
"""python3 tools/release/test_started_set.py: which settings of two installations an update brings, and which stop the kit."""
import hashlib, importlib.util, io, json, os, plistlib, re, subprocess, sys, tarfile, tempfile, types, unittest

spec = importlib.util.spec_from_file_location("started_set", os.path.join(os.path.dirname(os.path.abspath(__file__)), "started-set.py"))
s = importlib.util.module_from_spec(spec)
spec.loader.exec_module(s)

JOBS = "/private/var/db/com.apple.xpc.launchd/disabled.plist"
SHOP = "/Library/Preferences/com.apple.commerce.plist"


class Installation:
    """What settings() asks of a Disk."""
    def __init__(self, name, files):
        self.disk, self.values = name, files
        self.prefs = {f: ("f", 0o644, "") for f in files}
        self.folders = {os.path.dirname(f) for f in s.RULES}

    def get(self, path, tmp):
        with open(tmp, "wb") as f: plistlib.dump(self.values[path], f)
        return tmp


def installation(name, change=lambda v: None):
    """One where every setting of the list is as the installer writes it (here: True)."""
    v = {f: {k: True for k in keys} for f, keys in s.RULES.items()}
    change(v)
    return Installation(name, v)


class Layer(unittest.TestCase):
    """Folders of the Metal layer carry its mark, so the version before never has them."""
    B, V = "/System/Library/Extensions/AnathemaMetal-0123456789abcdef.bundle", "/System/Library/Extensions/AnathemaMetal-0123456789abcdef.bundle/Contents/Resources/Vulkan"

    def disk(self):
        with tempfile.NamedTemporaryFile("w", suffix=".tsv") as f:
            f.write("path\ttype\tmode\tsize\tsha256_or_target\n")
            for q, t, h in ((self.B, "d", ""), (self.B + "/Contents/Info.plist", "f", "aa"), (self.V + "/lib/a.dylib", "l", "b.dylib"), (s.LAYER_JOB, "f", "bb"), ("/System/Library/Extensions/AnathemaMetal.kext/x", "f", "cc")):
                f.write(f"{q}\t{t}\t644\t1\t{h}\n")
            f.flush(); return s.Disk("", "disk", f.name)

    def test_it_is_no_change_of_single_files(self):
        self.assertEqual(sorted(self.disk().files), ["/System/Library/Extensions/AnathemaMetal.kext/x", s.LAYER_JOB])

    def test_it_has_to_be_the_installations(self):
        started = {"layer": self.disk().layer}
        plist, link = {"path": self.B + "/Contents/Info.plist", "sha256": "aa"}, {"path": self.V + "/lib/a.dylib", "link": "b.dylib"}
        self.assertEqual(s.layer_wrong(started, [plist, link]), [])
        for files in ([plist], [], [{**plist, "sha256": "ab"}, link], [plist, link, {"path": self.V + "/more", "sha256": "aa"}]):
            self.assertEqual(len(s.layer_wrong(started, files)), max(1, 2 - len(files)))

    def test_the_drivers_are_laid_out_as_the_installer_does(self):
        """In the layer's bundle, their manifests pointing there, without the package's test programs."""
        old, was = "/Library/Anathema/Vulkan", s.LAYER_JOB.replace(s.JOBS, s.OLD_JOBS)
        with tempfile.TemporaryDirectory() as tmp:
            for d in ("AnathemaMetal.bundle", "AnathemaAccel.kext"):
                os.makedirs(f"{tmp}/{d}/Contents/Resources/Metal")
                with open(f"{tmp}/{d}/Contents/Info.plist", "wb") as f: plistlib.dump({"AnathemaMetalMark": "0123456789abcdef"}, f)
            job = f"{tmp}/AnathemaMetal.bundle/Contents/Resources/Metal/net.summyt.anathema.metalshaders.plist"
            with open(job, "wb") as f: f.write(b"job")
            package = {"/lib/a.dylib": b"driver", "/icd.d/a.json": f"{old}/lib/a.dylib".encode(), "/bin/vktest": b"program"}
            with tarfile.open(f"{tmp}/anathema-vulkan-macos-x86_64.tar.gz", "w:gz") as t:
                for n, data in package.items():
                    e = tarfile.TarInfo("." + old + n); e.size, e.mode = len(data), 0o755; t.addfile(e, io.BytesIO(data))
            for n in ("nvk", "hasvk", "radv"):  # the drivers of real cards; their manifests below /usr/local are left out by the installer too
                with tarfile.open(f"{tmp}/anathema-{n}-macos-x86_64.tar.gz", "w:gz") as t:
                    for q, data in ((f"{old}/lib/{n}.dylib", n.encode()), (f"/usr/local/share/vulkan/icd.d/{n}.json", b"manifest")):
                        e = tarfile.TarInfo("." + q); e.size, e.mode = len(data), 0o755; t.addfile(e, io.BytesIO(data))
            sha = lambda b: hashlib.sha256(b).hexdigest()
            with open(f"{tmp}/AnathemaMetal.bundle/Contents/Info.plist", "rb") as f: plist = f.read()
            layer = {f"{self.B}/Contents/Info.plist": sha(plist), f"{self.V}/lib/a.dylib": sha(b"driver"), f"{self.V}/icd.d/a.json": sha(f"{self.V}/lib/a.dylib".encode()),
                     **{f"{self.V}/lib/{n}.dylib": sha(n.encode()) for n in ("nvk", "hasvk", "radv")}}
            for n, v in (("started", {"layer": layer}), ("parts", {"files": [{"path": s.LAYER_JOB, "was": was, "old": ["aa"], "new": "bb"}]})):
                with open(f"{tmp}/{n}.json", "w") as f: json.dump(v, f)
            r = subprocess.run([sys.executable, "-I", os.path.join(os.path.dirname(os.path.abspath(__file__)), "metal-layer.py"), tmp, tmp + "/kit", tmp + "/parts.json", tmp + "/started.json"], capture_output=True, text=True)
            self.assertEqual((r.returncode, r.stderr), (0, ""))
            with open(f"{tmp}/parts.json") as f: parts = json.load(f)
            self.assertEqual([x["path"] for x in parts["layer"]["files"]], sorted(layer))
            # its job keeps the place it comes from
            self.assertEqual(parts["files"], [{"path": s.LAYER_JOB, "was": was, "old": ["aa"], "new": sha(b"job")}])

    def test_a_kit_may_hold_each_driver_the_installer_puts_in(self):
        with open(os.path.join(s.REPO, "crates/anathema-rootapply/src/lib.rs"), encoding="utf-8") as f: rust = f.read()
        with open(os.path.join(s.REPO, "tools/release/kit-files.txt"), encoding="utf-8") as f: kit = f.read()
        drivers = re.search(r'let mut drivers = vec!\[(.*?)\]', rust)[1].replace('"', "").split(", ") + re.findall(r'\("[a-z]+\.tar", "([a-z_]+)"', rust)
        self.assertGreaterEqual(len(drivers), 4)
        self.assertEqual([d for d in drivers if f"/lib/libvulkan_{d}.dylib\t" not in kit], [])

    def test_a_kit_may_hold_the_whole_runtime_of_translated_programs(self):
        with open(os.path.join(s.REPO, "tools/release/kit-files.txt"), encoding="utf-8") as f: kit = f.read()
        parts = [n for n in os.listdir(os.path.join(s.REPO, "tools/m27/aot/rt")) if n.endswith((".c", ".cpp", ".s"))]
        self.assertGreaterEqual(len(parts), 9)
        self.assertEqual(sorted(n for n in parts if f"\nrt/{n}.o\t" not in kit), [])


class Moved(unittest.TestCase):
    """0.2.0 has our jobs in another folder than 0.1.3."""
    A, B = "/Library/LaunchDaemons/com.anathema.bootfix.plist", "/System/Library/LaunchDaemons/com.anathema.bootfix.plist"

    def test_gone_there_and_new_here_is_one_entry(self):
        other = [{"path": "/usr/bin/x", "old": ["1"], "new": "2"}, {"path": "/Library/LaunchDaemons/m27.installer.plist", "old": ["3"]}]
        for new in ("bb", "aa"):  # the same job in another folder is a change as well
            files = [{"path": self.A, "old": ["aa", "ab"]}, *other, {"path": self.B, "old": [], "new": new, "mode": 0o644}]
            self.assertEqual(s.moved(files), [*other, {"path": self.B, "was": self.A, "old": ["aa", "ab"], "new": new}])

    def test_all_else_stays_as_it_is(self):
        gone, new = {"path": self.A, "old": ["aa"]}, {"path": self.B, "old": [], "new": "bb", "mode": 0o644}
        theirs = [{"path": q, "old": ["aa"], **n} for q, n in (("/Library/LaunchDaemons/org.example.plist", {}), ("/System/Library/LaunchDaemons/org.example.plist", {"old": [], "new": "aa"}))]
        for files in ([gone], [new], theirs, [gone, {"path": self.B, "old": ["cc"], "new": "bb"}], [gone, {"path": self.B, "old": ["cc"]}]):
            self.assertEqual(s.moved(files), files)

    def test_the_updater_moves_the_same_ones(self):
        with open(os.path.join(s.REPO, "crates/anathema-update/src/system.rs"), encoding="utf-8") as f: rust = f.read()
        self.assertEqual(re.findall(r'"([^"]+)"', re.search(r"OUR_JOBS: \[&str; \d+\] = \[(.*?)\];", rust, re.S)[1]), list(s.OUR_JOBS))


class Plugin(unittest.TestCase):
    """macOS's plugin for new accounts and Core Audio's for Bluetooth: aside in 0.1.3, in their places since."""
    FILES = {"Contents/Info.plist": ("f", 0o644, 5, "a"), "Contents/MacOS/plugin": ("f", 0o755, 9, "b")}
    EMPTY = ["Contents/Resources", "Contents/Resources/ca.lproj", "Contents/Resources/en.lproj"]  # Bluetooth's languages
    FOLDERS = ("Contents", "Contents/MacOS", *EMPTY)

    def disk(self, *places, **change):
        d = types.SimpleNamespace(files={"/usr/bin/x": ("f", 0o755, 1, "x")}, folders={"/usr/bin", *map(os.path.dirname, places)})
        for p in places:
            d.files.update({f"{p}/{r}": change.get("files", self.FILES)[r] for r in change.get("files", self.FILES)})
            d.folders |= {p, *(f"{p}/{r}" for r in change.get("folders", self.FOLDERS))}
        return d

    def test_it_comes_back_and_is_no_file_of_the_list(self):
        for off, on in s.ASIDE.values():
            old, older, new = self.disk(off), self.disk(off), self.disk(on)
            self.assertEqual(s.aside([old, older], new, off, on), ({"Contents/Info.plist": "a", "Contents/MacOS/plugin": "b"}, self.EMPTY))
            for d in (old, older, new): self.assertEqual(list(d.files), ["/usr/bin/x"])

    def test_all_else_stays_and_is_refused(self):
        other = {**self.FILES, "Contents/Info.plist": ("f", 0o644, 5, "c")}; mode = {**self.FILES, "Contents/Info.plist": ("f", 0o600, 5, "a")}
        more = {**self.FILES, "Contents/x": ("f", 0o644, 1, "d")}; link = {**self.FILES, "Contents/Info.plist": ("l", 0o644, 0, "a")}
        for off, on in s.ASIDE.values(): self.refused(off, on, other, mode, more, link)

    def refused(self, off, on, other, mode, more, link):
        for old, new in ((self.disk(on), self.disk(on)), (self.disk(off), self.disk()), (self.disk(), self.disk(on)), (self.disk(off, on), self.disk(on)),
                         (self.disk(off), self.disk(off, on)), (self.disk(on), self.disk(off)), (self.disk(off), self.disk(off)),
                         *((self.disk(off, files=x), self.disk(on)) for x in (other, mode, more)), (self.disk(off, files=link), self.disk(on, files=link))):
            was = dict(old.files), dict(new.files)
            self.assertEqual(s.aside([old], new, off, on), ({}, []))
            self.assertEqual((old.files, new.files), was)
        # one version before has it in its place, but not the very same, or in both
        for x in (self.disk(on, files=other), self.disk(on, files=mode), self.disk(on, files=more), self.disk(on, folders=self.FOLDERS[:-1]), self.disk(on, off), self.disk()):
            self.assertEqual(s.aside([self.disk(off), x], self.disk(on), off, on), ({}, []))

    def test_one_kit_for_versions_with_it_aside_and_in_its_place(self):
        """0.2.1 comes after 0.1.5, which has them aside, and after 0.2.0, which has them in their places."""
        for off, on in s.ASIDE.values():
            for before in ((self.disk(off), self.disk(on)), (self.disk(on), self.disk(off), self.disk(off))):
                new = self.disk(on)
                self.assertEqual(s.aside(before, new, off, on), ({"Contents/Info.plist": "a", "Contents/MacOS/plugin": "b"}, self.EMPTY))
                for d in (*before, new): self.assertEqual(list(d.files), ["/usr/bin/x"])

    def test_other_folders_than_the_new_one_has_are_refused_by_the_updater_so_no_kit_is_made(self):
        for off, on in s.ASIDE.values():
            for folders in ((*self.FOLDERS, "Contents/Resources/xx.lproj"), self.FOLDERS[:-1]):
                self.assertEqual(s.aside([self.disk(off), self.disk(off, folders=folders)], self.disk(on), off, on), ({}, []))
            old = self.disk(off); old.folders.add(on)
            self.assertEqual(s.aside([old], self.disk(on), off, on), ({}, []))

    def test_what_comes_back_is_said_with_its_folders(self):
        k, (off, on) = list(s.ASIDE.items())[-1]
        self.assertEqual(s.comebacks({k: {"a": "1"}, k + s.EMPTY: self.EMPTY}), [f"{on} comes back from {os.path.dirname(off)}, 1 files, 3 empty folders"])
        self.assertEqual(s.comebacks({}), [])

    def test_the_updater_moves_the_same_ones(self):
        rust = open(os.path.join(s.REPO, "crates/anathema-update/src/system.rs"), encoding="utf-8").read()
        for name in ("LAUNCHER_OFF", "LAUNCHER", "BT_SOUND_OFF", "BT_SOUND"): self.assertEqual(re.search(rf'pub const {name}: &str = "([^"]+)"', rust)[1], getattr(s, name))
        for name in s.ASIDE:
            self.assertIn(f"    pub {name}: BTreeMap<String, String>,", rust)
            self.assertIn(f"    pub {name}{s.EMPTY}: BTreeSet<String>,", rust)


class Helper(unittest.TestCase):
    """Before the first update of the system our helper has put new paths into five files of 0.1.x."""
    def test_the_same_files_and_names(self):
        with open(os.path.join(s.REPO, "crates/anathema-update/src/helpers.rs"), encoding="utf-8") as f: rust = f.read()
        self.assertEqual(re.findall(r'\("([^"]+)",', re.search(r"NAMING: .*? = \[(.*?)\];", rust, re.S)[1]), list(s.NAMING))
        for name, have in (("OLD", s.OLD_NAME), ("NEW", s.NEW_NAME)): self.assertEqual(re.search(name + r': &str = "([^"]+)"', rust)[1].encode(), have)

    def test_what_the_helper_makes_of_it(self):
        self.assertEqual(s.renamed(b"a /usr/local/sbin/anathema-datavol early\n"), hashlib.sha256(b"a /Library/Anathema/anathema-datavol early\n").hexdigest())
        self.assertIsNone(s.renamed(b"a /Library/Anathema/anathema-datavol early\n"))


class LoginPicture(unittest.TestCase):
    """The login window's picture: a link the helper changes, so the list of an update's files leaves it out."""
    link = staticmethod(lambda to: ("l", 0o755, 0, to))

    def test_apples_link_to_ours_is_the_helpers(self):
        apple, ours = self.link(s.LOGIN_HEIC), self.link(s.LOGIN_JPEG)
        self.assertTrue(s.by_helper(s.LOGIN_PICTURE, [apple], ours))
        self.assertTrue(s.by_helper(s.LOGIN_PICTURE, [apple, ours], ours))

    def test_nothing_else_is(self):
        apple, ours, file = self.link(s.LOGIN_HEIC), self.link(s.LOGIN_JPEG), ("f", 0o644, 4, "aa")
        for q, was, n in ((s.LOGIN_PICTURE, [ours], apple), (s.LOGIN_PICTURE, [apple], None), (s.LOGIN_PICTURE, [None], ours), (s.LOGIN_PICTURE, [file], ours),
                          (s.LOGIN_PICTURE, [apple], file), (s.LOGIN_PICTURE, [self.link("/x")], ours), (s.LOGIN_PICTURE + "2", [apple], ours)):
            self.assertFalse(s.by_helper(q, was, n), (q, was, n))

    def test_a_links_own_mode_is_no_change(self):
        """Apple's link has 644, the one an installation on Linux makes has 755: the first kit from 0.1.3 stopped there."""
        apple, ours = ("l", 0o644, 0, s.LOGIN_HEIC), self.link(s.LOGIN_JPEG)
        self.assertFalse(s.another_kind(apple, ours))
        self.assertTrue(s.another_kind(("f", 0o644, 4, "aa"), ("f", 0o755, 4, "aa")))
        self.assertTrue(s.another_kind(apple, ("f", 0o644, 4, "aa")))
        self.assertFalse(s.another_kind(("d", 0o755, 0, ""), ("d", 0o755, 0, "")))

    def test_the_names_are_the_installers(self):
        with open(os.path.join(s.REPO, "crates/anathema-rootapply/src/lib.rs"), encoding="utf-8") as f: rust = f.read()
        for name in ("LOGIN_PICTURE", "LOGIN_HEIC", "LOGIN_JPEG"):
            self.assertEqual(re.search(name + r': &str = "([^"]+)"', rust)[1], getattr(s, name))


class Assistant(unittest.TestCase):
    """Keyboard Setup Assistant: aside up to 0.1.x, brought back by the helper, so an update sees it in its place."""
    PROGRAM = "/Contents/MacOS/KeyboardSetupAssistant"

    def disk(self, *places, program="a"):
        d = types.SimpleNamespace(files={"/usr/bin/x": ("f", 0o755, 1, "x")}, folders={"/usr/bin"}, lies={})
        for p in places:
            d.files.update({p + "/Contents/Info.plist": ("f", 0o644, 5, "i"), p + self.PROGRAM: ("f", 0o755, 9, program)})
            d.folders |= {p, p + "/Contents", p + "/Contents/MacOS"}
        return d

    def test_it_is_where_the_helper_puts_it(self):
        old, older, new = self.disk(s.KSA_OFF), self.disk(s.KSA), self.disk(s.KSA, program="b")
        s.assistant([old, older], new)
        self.assertEqual(old.files, older.files)
        self.assertEqual(old.folders, older.folders)
        self.assertEqual({q for q in new.files if new.files[q] != old.files.get(q)}, {s.KSA + self.PROGRAM})
        self.assertEqual(s.homeless([old, older], new), {})
        # it is read from where it still lies on that disk
        self.assertEqual(old.lies[s.KSA + self.PROGRAM], s.KSA_OFF + self.PROGRAM)
        self.assertEqual(older.lies, {})

    def test_all_else_stays_as_it_is(self):
        for old, new in (((s.KSA_OFF,), (s.KSA_OFF,)), ((s.KSA_OFF,), ()), ((s.KSA_OFF,), (s.KSA, s.KSA_OFF)), ((s.KSA, s.KSA_OFF), (s.KSA,)), ((), (s.KSA,))):
            o, n = self.disk(*old), self.disk(*new); was = dict(o.files), set(o.folders)
            s.assistant([o], n)
            self.assertEqual((o.files, o.folders), was)

    def test_the_names_are_the_installers(self):
        with open(os.path.join(s.REPO, "crates/anathema-rootapply/src/lib.rs"), encoding="utf-8") as f: rust = f.read()
        for name in ("KSA", "KSA_OFF"): self.assertEqual(re.search(rf'pub const {name}: &str = "([^"]+)"', rust)[1], getattr(s, name))


class Started(unittest.TestCase):
    def disk(self, *more):
        with tempfile.NamedTemporaryFile("w", suffix=".tsv") as f:
            for q in ("/Library/LaunchDaemons/com.apple.postfixsetup.plist", *more): f.write(f"{q}\tf\t644\t1\taa\n")
            f.flush(); return s.Disk("", "disk", f.name)

    def test_the_version_before_has_to_have_started_too(self):
        fresh, started = self.disk(), self.disk("/private/var/db/diagnostics/Persist/a.tracev3")
        self.assertIsNone(s.never_started((started, started)))
        for d in ((fresh, started), (started, fresh), (started, started, fresh)): self.assertIn("never been started", s.never_started(d))


class LeftBehind(unittest.TestCase):
    OTHER = "/Library/Other/Tool.app/Contents/MacOS/Tool"
    BROUGHT = ("/Library/Apple/System/Library/PrivateFrameworks/MobileDevice.framework/Versions/A/AppleMobileSync.app/Contents/MacOS/AppleMobileSync",
               "/Library/Application Support/Script Editor/Templates/Cocoa-AppleScript Applet.app/Contents/MacOS/CocoaApplet",
               "/Library/Image Capture/Support/LegacyDeviceDiscoveryHelpers/AirScanLegacyDiscovery.app/Contents/MacOS/AirScanLegacyDiscovery")

    def test_apples_programs_in_library_are_brought(self):
        """0.2.0 translates them; the first test update to it left them out and said nothing."""
        new = self.disk(*((q, 755, "aa") for q in self.BROUGHT))
        self.assertEqual(sorted(new.files), sorted(self.BROUGHT))
        self.assertEqual(s.left_behind([self.disk()], new), [])

    def disk(self, *files):
        with tempfile.NamedTemporaryFile("w", suffix=".tsv") as f:
            for q, mode, h in files: f.write(f"{q}\tf\t{mode}\t1\t{h}\n")
            f.flush(); return s.Disk("", "disk", f.name)

    def test_a_program_the_update_would_not_bring_is_named(self):
        with_, without, other = self.disk((self.OTHER, 755, "aa")), self.disk(), self.disk((self.OTHER, 755, "bb"))
        self.assertEqual(s.left_behind([without], with_), [self.OTHER])
        self.assertEqual(s.left_behind([with_, other], with_), [self.OTHER])
        self.assertEqual(s.left_behind([with_], without), [self.OTHER])
        self.assertEqual(s.left_behind([with_, with_], with_), [])

    def test_what_comes_another_way_is_not(self):
        """The system's own places, our helper's files, and what is no program."""
        new = self.disk(("/usr/bin/x", 755, "aa"), ("/Library/LaunchDaemons/x", 755, "aa"), ("/Library/Anathema/anathema-driver", 755, "aa"), ("/Library/Preferences/x.plist", 644, "aa"),
                        ("/Library/Audio/Plug-Ins/HAL/AnathemaNoSound.driver/Contents/MacOS/AnathemaNoSound", 755, "aa"))
        self.assertEqual(s.left_behind([self.disk()], new), [])


class Caches(unittest.TestCase):
    """0.2.0 changes eight numbers in the cache of the drivers outside the kernel too: "no way to make" stopped the kit from 0.1.3."""
    def test_every_cache_the_installer_changes_is_brought_as_bytes(self):
        text = open(os.path.join(s.HERE, "../../crates/anathema-core/src/payload.rs"), encoding="utf-8").read()
        for rel in re.findall(r'"(System/[^"]*/dyld_shared_cache_x86_64)"', text): self.assertTrue(("/" + rel).startswith(s.CACHES), rel)

    def test_nothing_else_is(self):
        for q in ("/System/Library/dyld/aot_shared_cache", "/System/DriverKit/System/Library/Frameworks/x", "/usr/lib/dyld"): self.assertFalse(q.startswith(s.CACHES), q)


class Loader(unittest.TestCase):
    """An installation beside another system has the start menu at EFI/BOOT and the loader at EFI/Anathema."""
    OURS, MENU = b"MZ anathema-xboot: " + "\\anathema\\xkernel".encode("utf-16-le"), b"MZ anathema-start-menu 1"

    def boot(self, **at):
        d = s.Disk("", "disk", os.devnull)
        d.on_esp = lambda name: {"EFI/BOOT/BOOTX64.EFI": at.get("first"), "EFI/Anathema/BOOTX64.EFI": at.get("own")}.get(name)
        return d.boot("EFI/BOOT/BOOTX64.EFI")

    def test_the_start_menu_is_not_the_loader(self):
        self.assertEqual(self.boot(first=self.MENU, own=self.OURS), self.OURS)
        self.assertEqual(self.boot(first=self.OURS), self.OURS)
        self.assertIsNone(self.boot(first=self.MENU))


class Parts(unittest.TestCase):
    """What the kernel collection is linked from comes with an update, or an updated Mac can add no driver."""
    def test_the_disk_lists_them_and_nothing_else_of_the_driver_manager(self):
        with tempfile.NamedTemporaryFile("w", suffix=".tsv") as f:
            for q in (*s.PARTS, "/Library/Anathema/Drivers/state.json", "/Library/Anathema/Drivers/added/x"): f.write(f"{q}\tf\t644\t1\taa\n")
            f.flush(); self.assertEqual(sorted(s.Disk("", "disk", f.name).files), sorted(s.PARTS))

    def test_the_disk_lists_the_cards_firmware_and_nothing_else_there(self):
        with tempfile.NamedTemporaryFile("w", suffix=".tsv") as f:
            for q in (*s.FIRMWARE, "/Library/Anathema/Firmware/x"): f.write(f"{q}\tf\t644\t1\taa\n")
            f.flush(); self.assertEqual(sorted(s.Disk("", "disk", f.name).files), sorted(s.FIRMWARE))

    def test_the_record_has_to_be_the_one_every_mac_makes(self):
        wifi = ["kernel", "ext0/AnxWiFi80211.kext/Contents/Info.plist"]
        self.assertIsNone(s.parts_wrong({"collection": "aa"}, "aa", wifi))
        for r in ({}, {"collection": "bb"}, {"collection": "aa", "without_new": {"collection": "cc", "drivers": ["x"]}}): self.assertTrue(s.parts_wrong(r, "aa", wifi))

    def test_an_installation_without_the_wifi_driver_makes_no_update(self):
        self.assertIn("lose its Wi-Fi", s.parts_wrong({"collection": "aa"}, "aa", ["kernel", "ext0/AnathemaRE.kext/Contents/Info.plist"]))
        self.assertIn(f'const IO80211_DRIVER: &str = "{s.WIFI.removesuffix(".kext")}"', open(os.path.join(s.REPO, "crates/anathema-core/src/kc.rs"), encoding="utf-8").read())


class Folders(unittest.TestCase):
    """0.2.0 has the wallpapers' small pictures in a folder no version before has: no kit from 0.1.x could be made."""
    def disk(self, folders, files):
        d = s.Disk("", "disk", os.devnull); d.folders |= set(folders); d.files = {q: ("f", 0o644, 1, "aa") for q in files}; return d

    def test_the_updater_makes_the_folder_of_the_small_pictures(self):
        new = self.disk((), (s.THUMBNAILS + "/a.heic", s.THUMBNAILS + "/b.heic"))
        self.assertEqual(s.homeless([self.disk([os.path.dirname(s.THUMBNAILS)], ())], new), {})
        # not the one around it, nor one inside
        self.assertEqual(s.homeless([self.disk((), ())], new), {s.THUMBNAILS: 2})
        self.assertEqual(s.homeless([self.disk([os.path.dirname(s.THUMBNAILS)], ())], self.disk((), [s.THUMBNAILS + "/x/a.heic"])), {s.THUMBNAILS + "/x": 1})

    def test_every_other_folder_that_is_missing_is_named_at_once(self):
        new = self.disk((), [f"/System/a/{i}" for i in range(30)] + ["/usr/lib/z/1", "/usr/bin/x"] + list(s.FIRMWARE))
        old, older = self.disk(["/usr/bin", "/usr/lib/z"], ()), self.disk(["/usr/bin"], ["/usr/bin/x"])
        self.assertEqual(s.homeless([old, older], new), {"/System/a": 30, "/usr/lib/z": 1})

    def test_the_updater_makes_the_same_ones(self):
        with open(os.path.join(s.REPO, "crates/anathema-update/src/system.rs"), encoding="utf-8") as f: rust = f.read()
        self.assertIn(f'const THUMBNAILS: &str = "{s.THUMBNAILS}";', rust)
        made = re.findall(r'"([^"]+)"|(THUMBNAILS)', re.search(r"FOLDERS: \[&str; \d+\] = \[(.*?)\];", rust, re.S)[1])
        self.assertEqual({a or s.THUMBNAILS for a, _ in made}, {os.path.dirname(q) for q in s.PARTS + s.FIRMWARE} | {"/Library/Anathema/Drivers", s.THUMBNAILS})

    def test_only_pictures_right_in_it_come_from_apple(self):
        for q, mode, first, good in (("/a b.heic", 0o644, b"\0\0\0\x24ftypheic", True), ("/a.jpg", 0o644, b"\xff\xd8\xff\xe0\0\x10JF", True), ("/a.heic", 0o755, b"\0\0\0\x24ftypheic", False), ("/x/a.heic", 0o644, b"\0\0\0\x24ftypheic", False),
                                     ("/a", 0o644, b"\xcf\xfa\xed\xfe", False), ("/a", 0o644, b"\xca\xfe\xba\xbe", False), ("/a", 0o644, b"#!/bin/sh", False)):
            self.assertEqual(s.apples(s.THUMBNAILS + q, mode, first), good, (q, mode, first))
        self.assertFalse(s.apples("/System/Library/Desktop Pictures/a.heic", 0o644, b"\0\0\0\x24ftypheic"))


class Settings(unittest.TestCase):
    def of(self, new, old=lambda v: None, also=()):
        with tempfile.TemporaryDirectory() as d:
            return s.settings(installation("old", old), installation("new", new), os.path.join(d, "x"), [installation("also", a) for a in also])

    def refused(self, words, *a, **k):
        with self.assertRaises(SystemExit) as e: self.of(*a, **k)
        self.assertIn(words, str(e.exception))

    def test_the_same_brings_nothing(self):
        self.assertEqual(self.of(lambda v: None), [])

    def test_a_job_no_longer_switched_off_comes_on_again(self):
        want = [{"file": JOBS, "key": "com.apple.modelmanagerd", "old": [True], "new": None, "mode": 0o644}]
        self.assertEqual(self.of(lambda v: v[JOBS].pop("com.apple.modelmanagerd")), want)
        # the last one: the file itself is gone in the new installation
        self.assertEqual({e["key"] for e in self.of(lambda v: v.pop(JOBS))}, set(s.RULES[JOBS]))

    def test_accounts_added_later_get_the_setup_assistant_on_an_updated_mac_too(self):
        """0.1.3 kept it from everybody with this key, 0.2.0 takes the key away."""
        f = "/Library/Preferences/com.apple.loginwindow.plist"
        self.assertEqual(self.of(lambda v: v[f].pop("MiniBuddyLaunch"), lambda v: v[f].update(MiniBuddyLaunch=False)),
                         [{"file": f, "key": "MiniBuddyLaunch", "old": [False], "new": None, "mode": 0o644}])

    def test_every_job_in_launchds_list_is_brought(self):
        self.assertEqual(set(s.RULES[JOBS].values()), {"bring"})

    def test_there_has_to_be_the_same_everywhere(self):
        self.refused("AutoUpdate in " + SHOP, lambda v: v[SHOP].pop("AutoUpdate"))
        self.refused("AutoUpdate in " + SHOP, lambda v: v.pop(SHOP))
        self.refused("AutoUpdate in " + SHOP, lambda v: v[SHOP].update(AutoUpdate=1))
        self.refused("AutoUpdate in " + SHOP, lambda v: None, old=lambda v: v[SHOP].pop("AutoUpdate"))
        self.refused("AutoUpdate in " + SHOP, lambda v: None, also=[lambda v: v[SHOP].update(AutoUpdate=False)])

    def test_once_may_be_gone_but_not_another(self):
        file = "/Library/Preferences/com.apple.SoftwareUpdate.plist"; key = "AutomaticCheckEnabled"
        self.assertEqual(self.of(lambda v: v[file].pop(key)), [])
        self.refused(key, lambda v: v[file].update({key: False}))

    def test_there_needs_a_name(self):
        with tempfile.TemporaryDirectory() as d:
            f = os.path.join(d, "settings.txt")
            for rule, bad in (("there", True), ("bring", True), ("once", True), ("helper", False), ("person", False)):
                with open(f, "w") as o: o.write(f"{SHOP}\t*\t{rule}\n")
                if bad: self.assertRaises(SystemExit, s.rules, f)
                else: self.assertEqual(s.rules(f), {})


if __name__ == "__main__":
    unittest.main()
