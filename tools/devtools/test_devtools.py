#!/usr/bin/env python3
"""Host tests of install.sh: the real script with its folder, addresses and sums exchanged, and stand-ins for macOS's
programs. Planted faults must end with nothing installed. Needs bash and perl: python3 tools/devtools/test_devtools.py"""
import hashlib
import http.server
import os
import re
import shutil
import signal
import ssl
import stat
import subprocess
import sys
import tempfile
import threading
import time
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.environ.get("DEVTOOLS_SCRIPT", os.path.join(HERE, "install.sh"))
LICENSE = "{\\rtf1 the terms}"
ROOT_CA = "B0B1730ECBC7FF4505142C49F1295E6EDA6BCAED7E2C68C5BE91B5A11001F024"
# made up, in the shape of the SDK's file: the property wrapper and three declarations of a macro of the same name
WRAPPER = "// a made-up interface\n@frozen @propertyWrapper public struct State<Value> : Made.Up {\n}\n"
MACRO = "".join('''@attached(accessor) @attached(peer, names: prefixed(_)) public macro State%s = #externalMacro(
    module: "SwiftUIMacros", type: "StateMacro"
)
''' % x for x in ("()", "<Value>(wrappedValue: Value)", "(other: Swift.Int)"))
OTHER = '@attached(peer) public macro Another() = #externalMacro(\n    module: "SwiftUIMacros", type: "AnotherMacro"\n)\n'
APPLES = WRAPPER + MACRO + OTHER
CHANGED = WRAPPER + OTHER
UI = "SDKs/MacOSX27.3.sdk/System/Library/Frameworks/SwiftUICore.framework/Versions/A/Modules/SwiftUICore.swiftmodule/x86_64-apple-macos.swiftinterface"
VERSION = "27.3.0.0.1796019205"
CORE = """#!/bin/bash
case $1 in tree) ;; *) exit 2 ;; esac
while [ $# -gt 0 ]; do case $1 in --dir) d=$2 ;; --work) w=$2 ;; esac; shift; done
mkdir -p "$w"; echo run >> "$T/tree.log"
echo '{"event":"tree","percent":40,"programs":1,"of":2}'
[ -z "$T_ABORT_TREE" ] || { touch "$w/half"; kill -TERM $(cat "$HOME/Library/Caches/AnathemaDevTools/lock/pid"); /bin/sleep 1; exit 1; }
[ -z "$T_BAD_TREE" ] || { echo "usr/bin/clang can't be translated"; exit 1; }
[ ! -e "$w/half" ] || echo "went on" >> "$T/tree.log"
echo translated > "$d/translated"
echo '{"event":"tree","percent":100,"programs":2,"of":2}'
"""

FAKES = {
    "uname": 'case $1 in -m) echo ${T_MACHINE:-x86_64} ;; *) echo Darwin ;; esac',
    "sw_vers": "echo ${T_VERSION:-27.3}",
    "id": 'case $1 in -u) echo ${T_UID:-$(command -p id -u)} ;; *) echo ${T_GROUPS:-staff admin} ;; esac',
    # the work folder is root's own: the user's shell can't look into it (a "*" there finds nothing), a command after sudo can
    "sudo": 'echo "$*" >> "$T/sudo.log"; [ "$1" != -v ] || exit ${T_NOPASSWORD:-0}; [ "$1" != -n ] || { [ -z "$T_NOPASSWORD" ] || exit 1; shift; }; [ "$1" != -- ] || shift; W="$T/root/Library/Developer/.anathema-devtools"; if unshare -c --keep-caps true 2> /dev/null; then unshare -c --keep-caps -- "$@"; r=$?; [ ! -d "$W" ] || chmod 0 "$W"; exit $r; fi; exec "$@"',
    "shasum": 'shift 2; exec sha256sum "$@"',   # Linux may lack it
    "chown": ":", "chgrp": ":", "sleep": 'case $1 in 50) exec /bin/sleep 1 ;; esac',
    "install": 'a=(); while [ $# -gt 0 ]; do case $1 in -o|-g) shift ;; *) a+=("$1") ;; esac; shift; done; exec "$T/real/install" "${a[@]}"',
    "df": 'echo head; echo "disk 1 1 ${T_FREE_KB:-99000000} 1% /"',
    "xmllint": 'sed -n "s/^license://p" "$3"',
    "textutil": 'while [ $# -gt 1 ]; do [ "$1" != -output ] || o=$2; shift; done; { echo "SHOWN TERMS"; cat "$1"; } > "$o"',
    "xcode-select": 'echo "${T_SELECTED-$T/root/Library/Developer/CommandLineTools}"',
    # a sandbox that holds refuses the write; the stand-in for an old one lets it through
    "sandbox-exec": 'shift 2; if [ -n "$T_OLD_SANDBOX" ]; then exec "$@"; else echo ran; exit 1; fi',
    "clang++": 'printf "#!/bin/sh\\necho C++ works\\n" > a; chmod +x a',
    "swiftc": '[ -z "$T_NOSWIFT" ] || { echo "swift broke"; exit 1; }; printf "#!/bin/sh\\necho Swift works true\\n" > b; chmod +x b',
    "caffeinate": 'shift; exec "$@"', "nice": 'shift 2; exec "$@"', "sysctl": 'case $2 in hw.ncpu) echo 8 ;; *) echo ${T_MEM:-16000000000} ;; esac',
    "pkgbuild": 'while [ $# -gt 1 ]; do case $1 in --root) [ -z "$(ls -A "$2")" ] || exit 1 ;; --version) v=$2 ;; esac; shift; done; echo "$v" > "$1"',
    "installer": '[ -z "$T_NORECEIPT" ] || exit 1; cp "$2" "$T/receipt"',
    "git": "echo git version 2", "make": "echo GNU Make 3", "python3": "echo Python 3.9",
    "curl": '''
while [ $# -gt 1 ]; do [ "$1" != -o ] || o=$2; shift; done; n=${1##*/}
echo "$n" >> "$T/curl.log"
[ -z "$T_NONET" ] || { echo "curl: (6) no host" >&2; exit 6; }
have=0; [ ! -f "$o" ] || have=$(wc -c < "$o")
if [ "$n" = "$T_CUT" ]; then tail -c +$((have + 1)) "$T/srv/$n" | head -c 100 >> "$o"; exit 18; fi
if [ "$n" = "$T_HANG" ]; then head -c 100 "$T/srv/$n" > "$o"; touch "$T/hangs"; /bin/sleep 5; exit 18; fi
tail -c +$((have + 1)) "$T/srv/$n" >> "$o"''',
    "pkgutil": '''
case $1 in
--pkg-info) v=$T_RECEIPT; [ -n "$v" ] || v=$(cat "$T/receipt" 2> /dev/null) || exit 1; echo "package-id: $2"; echo "version: $v" ;;
--forget) rm "$T/receipt" ;;
--check-signature)
    [ "$(basename "$2")" != "$T_UNSIGNED" ] || { echo "   Status: no signature"; exit 1; }
    s="signed Apple Software"; [ "$(basename "$2")" != "$T_DEVSIGNED" ] || s="signed by a developer certificate issued by Apple"
    r=ROOT_CA; [ "$(basename "$2")" != "$T_OTHERROOT" ] || r=C${r#?}
    printf '   Status: %s\\n    3. Apple Root CA\\n           %s\\n             %s\\n' "$s" "$(echo $r | cut -c1-40 | sed 's/../& /g')" "$(echo $r | cut -c41- | sed 's/../& /g')" ;;
--expand-full)
    [ -z "$T_ABORT" ] || { kill -TERM $(cat "$HOME/Library/Caches/AnathemaDevTools/lock/pid"); /bin/sleep 1; }
    [ -z "$T_FILLS_UP" ] || { mkdir "$3"; echo "Could not unarchive"; exit 1; }
    mkdir -p "$3/Payload/Library/Developer"; cp -RPp "$T/pay/$(basename "$2")" "$3/Payload/Library/Developer/CommandLineTools" ;;
esac'''.replace("ROOT_CA", ROOT_CA),
}

GIT = """#!/bin/bash
case "$*" in
*fetch*) [ -z "$T_NOGITHUB" ] || exit 128 ;;
*"tag --list"*) echo 7.0.24; echo 7.0.23 ;;
*checkout*) mkdir -p bin Library; printf '#!/bin/sh\\necho brew "$@" >> "$T/brew.log"; echo Homebrew 7\\n' > bin/brew; chmod +x bin/brew ;;
esac
"""


def tree(d):
    """every path below d with type, mode and content"""
    out = {}
    for p, ds, fs in os.walk(d):
        for n in ds + fs:
            f = os.path.join(p, n)
            s = os.lstat(f)
            out[os.path.relpath(f, d)] = (oct(s.st_mode), os.readlink(f) if os.path.islink(f) else open(f, "rb").read() if stat.S_ISREG(s.st_mode) else None)
    return out


class DevTools(unittest.TestCase):
    def setUp(self):
        self.t = t = os.path.realpath(tempfile.mkdtemp(prefix="devtools-test-"))
        self.addCleanup(shutil.rmtree, t, True)
        for d in "bin real srv pay home root/Library/Application\tSupport root/usr/local/sbin root/usr/local/lib root/Applications tmp".split(" "):
            os.makedirs(os.path.join(t, d.replace("\t", " ")))
        os.symlink(shutil.which("install"), t + "/real/install")
        for n, body in FAKES.items():
            self.write("bin/" + n, "#!/bin/bash\n" + body + "\n", 0o755)
        # what Anathema has in /usr/local
        self.write("root/usr/local/sbin/anathema-bootfix", "root runs this\n", 0o755)
        os.symlink("/Library/Anathema/libvulkan.dylib", t + "/root/usr/local/lib/libvulkan.dylib")
        # what the packages unpack to
        self.write("pay/tools.pkg/usr/bin/clang", "#!/bin/sh\necho clang\n", 0o755)
        self.write("pay/tools.pkg/usr/bin/git", GIT, 0o755)
        self.write("pay/tools.pkg/Library/a file with spaces", "x")
        self.write("pay/tools.pkg/usr/bin/swift-frontend", "Apple's")
        self.write("pay/tools.pkg/usr/lib/swift/macosx/x.dylib", "x")
        self.write("pay/tools.pkg/Library/PrivateFrameworks/LLDB.framework/Versions/A/Resources/debugserver", "for Apple silicon")
        self.write("pay/sdk27.pkg/" + UI, APPLES)
        os.symlink("MacOSX27.3.sdk", t + "/pay/sdk27.pkg/SDKs/MacOSX27.sdk")
        # our part
        for n, body in (("bin/anathema-core", CORE), ("bin/m27aot", "x"), ("bin/debugserver", "ours"), ("usr/bin/swift-frontend", "starter")):
            self.write("ours/parts/" + n, body, 0o755)
        for n in ("rt/aot.h", "usr/bin/clang.cfg", "usr/lib/swift/macosx/libswiftCompatibility50.a", "licenses/LLVM.txt"):
            self.write("ours/parts/" + n, "x")
        self.write("ours/parts/prebuild.pl", 'my $d = "$ENV{CLT}/usr/lib/swift/macosx/prebuilt-modules/27.3"; mkdir $d; mkdir "$d.cache"; open F, ">", "$d/@ARGV[2..4]"; print "43 modules\\n"; exit($ENV{T_NOMODULES} || 0)')
        shutil.copy(os.path.join(HERE, "state-macro.pl"), t + "/ours/parts/")
        subprocess.run(["tar", "-czf", t + "/srv/parts.tar.gz", "-C", t + "/ours", "parts"], check=True)
        rows = []
        for n in "sdk27.dist tools.pkg sdk27.pkg parts.tar.gz".split():
            data = open(t + "/srv/" + n, "rb").read() if n.startswith("parts") else (n + "\n" + ("license:" + LICENSE + "\n" if n.endswith("dist") else "z" * 5000)).encode()
            self.write("srv/" + n, data)
            rows.append("%s %d %s https://apple.invalid/%s" % (n, len(data), hashlib.sha256(data).hexdigest(), n))
        s = open(SCRIPT).read()
        for pat, new in ((r'(?m)^ROOT="".*$', "ROOT=" + t + "/root"), (r"(?m)^SAFE_PATH=.*$", "SAFE_PATH=%s/bin:/usr/bin:/bin" % t),
                         (r'(?s)FILES="\\\n.*?"', 'FILES="\\\n' + "\n".join(rows) + '"'),
                         (r"(?m)^LICENSE_SHA=\S+", "LICENSE_SHA=" + hashlib.sha256(LICENSE.encode()).hexdigest())):
            s, n = re.subn(pat, lambda _: new, s, count=1)
            self.assertEqual(n, 1, pat)
        self.script = self.write("install.sh", s)
        self.root = t + "/root"
        self.clt = self.root + "/Library/Developer/CommandLineTools"
        self.state = self.root + "/Library/Application Support/Anathema Developer Tools"
        self.cache = t + "/home/Library/Caches/AnathemaDevTools"
        self.work = self.root + "/Library/Developer/.anathema-devtools"
        self.before = tree(self.root)

    def write(self, name, data, mode=0o644):
        p = os.path.join(self.t, name)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "wb") as f:
            f.write(data if isinstance(data, bytes) else data.encode())
        os.chmod(p, mode)
        return p

    def env(self, kw):
        return dict({"PATH": os.environ["PATH"], "HOME": self.t + "/home", "T": self.t, "TMPDIR": self.t + "/tmp"}, **{"T_" + k: str(v) for k, v in kw.items()})

    def run_(self, *args, inp="AGREE\ny\n", rc=0, **kw):
        r = subprocess.run(["/bin/bash", "-c", open(self.script).read(), "bash", *args], input=inp, capture_output=True, text=True, env=self.env(kw), timeout=60)
        self.out = r.stdout + r.stderr
        if os.path.isdir(self.work):
            os.chmod(self.work, 0o700)          # closed by the stand-in for sudo; the tests look into it
        self.assertEqual(r.returncode, rc, self.out)
        self.assertEqual(os.listdir(self.t + "/tmp"), [])
        self.assertFalse(os.path.exists(self.cache + "/lock"))
        return self.out

    def nothing(self):
        now = tree(self.root)
        now.pop("Library/Developer", None)
        self.assertEqual(now, self.before)
        self.assertFalse(os.path.exists(self.t + "/receipt"))

    def log(self, n):
        p = self.t + "/" + n
        return open(p).read() if os.path.exists(p) else ""

    # ---- the good way

    def test_install_all(self):
        out = self.run_()
        self.assertIn("SHOWN TERMS", out)
        self.assertLess(out.index("SHOWN TERMS"), out.index("Downloading"))
        self.assertIn("Don't let Software Update install newer ones", out)
        self.assertIn(" 40 %", out)
        self.assertIn("100 %", out)
        self.assertIn("September 2027", out)
        sdks = self.clt + "/SDKs/"
        self.assertEqual(os.readlink(sdks + "MacOSX.sdk"), "MacOSX27.3.sdk")
        self.assertEqual(sorted(os.listdir(sdks)), ["MacOSX.sdk", "MacOSX27.3.sdk", "MacOSX27.sdk"])
        read = lambda p: open(self.clt + "/" + p).read()
        self.assertEqual((read("translated"), read("usr/bin/swift-frontend-aot"), read("usr/bin/swift-frontend")), ("translated\n", "Apple's", "starter"))
        self.assertEqual(read("Library/PrivateFrameworks/LLDB.framework/Versions/A/Resources/debugserver"), "ours")
        self.assertTrue(os.path.exists(self.clt + "/usr/lib/swift/macosx/libswiftCompatibility50.a"))
        self.assertEqual((read(UI), read(UI + ".apple-original")), (CHANGED, APPLES))
        self.assertIn("Changed one text file of the SDK", out)
        self.assertEqual(os.listdir(self.clt + "/usr/lib/swift/macosx/prebuilt-modules"), ["27.3"])
        self.assertEqual(os.listdir(self.clt + "/usr/lib/swift/macosx/prebuilt-modules/27.3"), ["Foundation AppKit SwiftUI"])
        self.assertEqual(self.log("receipt").strip(), VERSION)
        self.assertEqual(os.readlink(self.root + "/usr/local/bin/brew"), "../Homebrew/bin/brew")
        self.assertIn("update --force --quiet", self.log("brew.log"))
        self.assertEqual(stat.S_IMODE(os.stat(self.root + "/usr/local/sbin").st_mode) & 0o777, 0o755)  # the tester's own folder stays as it is
        self.assertEqual([f for f in os.listdir(self.cache) if f.endswith((".pkg", ".gz"))], [])
        self.assertIn("sha256", open(self.state + "/license-accepted.txt").read())
        self.assertFalse(os.path.exists(self.root + "/Library/Developer/.anathema-devtools"))

    def test_roots_folders_get_the_sticky_bit(self):
        # [ -O ] is false for root's folders on a real Mac; here every folder is the tester's
        s = open(self.script).read()
        self.assertIn('[ -O "$PREFIX/$d" ] ||', s)
        self.write("install.sh", s.replace('[ -O "$PREFIX/$d" ] ||', "false ||"))
        self.run_()
        self.assertEqual(stat.S_IMODE(os.stat(self.root + "/usr/local/sbin").st_mode), 0o1775)
        self.run_("--uninstall", inp="y\n")
        self.nothing()

    def test_second_run_changes_nothing(self):
        self.run_()
        a, n = tree(self.root), self.log("curl.log")
        out = self.run_(inp="")
        self.assertIn("already installed", out)
        self.assertEqual((tree(self.root), self.log("curl.log")), (a, n))

    def test_no_homebrew_then_later(self):
        out = self.run_(inp="AGREE\nn\n")
        self.assertIn("paste the line again", out)
        self.assertFalse(os.path.exists(self.root + "/usr/local/bin"))
        self.run_(inp="\n")            # Enter = yes
        self.assertTrue(os.path.exists(self.root + "/usr/local/bin/brew"))

    def test_end_of_input_is_no_to_homebrew(self):
        self.run_(inp="AGREE\n")
        self.assertFalse(os.path.exists(self.root + "/usr/local/bin"))

    def test_too_old_for_brew(self):
        out = self.run_(inp="AGREE\n", rc=5, OLD_SANDBOX=1)
        self.assertIn("this version of Anathema can't run it yet", out)
        self.assertIn("Update Anathema, then paste the line again", out)
        self.assertTrue(os.path.exists(self.clt))
        self.assertFalse(os.path.exists(self.root + "/usr/local/bin"))
        self.run_(inp="y\n")

    # ---- licence

    def test_wrong_word(self):
        for word in ("", "agree\n", "yes\n", "AGREE \n", " AGREE\n", "\n"):
            self.run_(inp=word, rc=3)
            self.nothing()
        self.assertNotIn(".pkg", self.log("curl.log"))
        self.assertFalse(os.path.exists(self.cache + "/license-accepted.txt"))

    def test_accept_switch(self):
        good = hashlib.sha256(LICENSE.encode()).hexdigest()
        self.run_("--accept-license", inp="", rc=3)
        self.run_("--accept-license", "--license-sha256", "0" * 64, inp="", rc=3)
        self.run_("--license-sha256", good, inp="", rc=3)
        self.nothing()
        self.assertIn("SHOWN TERMS", self.run_("--accept-license", "--license-sha256", good, "--homebrew", "no", inp=""))

    def test_changed_licence(self):
        s = open(self.script).read()
        self.write("install.sh", re.sub(r"(?m)^LICENSE_SHA=\S+", "LICENSE_SHA=" + "0" * 64, s))
        self.assertIn("not the text", self.run_(rc=1))
        self.nothing()

    # ---- downloads

    def test_wrong_hash(self):
        for n in ("sdk27.dist", "sdk27.pkg", "parts.tar.gz"):
            good = open(self.t + "/srv/" + n, "rb").read()
            self.write("srv/" + n, good[:-1] + b"!")
            self.assertIn("sha256 differs", self.run_(rc=1))
            self.nothing()
            self.assertFalse(os.path.exists(self.cache + "/" + n) or os.path.exists(self.cache + "/" + n + ".part"))
            self.write("srv/" + n, good)
        self.run_()

    def test_cut_download_goes_on(self):
        self.assertIn("not complete", self.run_(rc=1, CUT="sdk27.pkg"))
        self.nothing()
        self.assertEqual(os.path.getsize(self.cache + "/sdk27.pkg.part"), 300)
        n = self.log("curl.log").count("tools.pkg")
        out = self.run_(inp="y\n")          # the licence was accepted already
        self.assertIn("accepted this text in the run before", out)
        self.assertIn("SHOWN TERMS", out)
        self.assertEqual(self.log("curl.log").count("tools.pkg"), n)

    def serve(self, tls=None):
        """a server that sends srv/NAME for /file/NAME and a redirect to where[0] + NAME for anything else"""
        srv, where, asked = self.t + "/srv/", [""], []

        class H(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                asked.append(self.path)
                n = self.path.rsplit("/", 1)[1]
                if not self.path.startswith("/file/"):
                    self.send_response(302)
                    self.send_header("Location", where[0] + n)
                    self.send_header("Content-Length", "0")
                    return self.end_headers()
                data = open(srv + n, "rb").read()
                m = re.match(r"bytes=(\d+)-", self.headers.get("Range", ""))
                self.send_response(206 if m else 200)
                if m:
                    self.send_header("Content-Range", "bytes %s-%d/%d" % (m[1], len(data) - 1, len(data)))
                    data = data[int(m[1]):]
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def log_message(self, *a):
                pass

        h = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
        if tls:
            h.socket = tls.wrap_socket(h.socket, server_side=True)
        threading.Thread(target=h.serve_forever, daemon=True).start()
        self.addCleanup(h.server_close)
        self.addCleanup(h.shutdown)
        return h.server_port, where, asked

    @unittest.skipUnless(shutil.which("curl") and shutil.which("openssl"), "needs the real curl and openssl")
    def test_redirect_with_the_real_curl(self):
        pem = self.t + "/server.pem"
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-subj", "/CN=localhost",
                        "-addext", "subjectAltName=DNS:localhost", "-keyout", pem, "-out", self.t + "/cert"], check=True, capture_output=True)
        with open(pem, "a") as f:
            f.write(open(self.t + "/cert").read())
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tls.load_cert_chain(pem)
        port, where, asked = self.serve(tls)
        plain, _, asked_plain = self.serve()
        self.write("bin/curl", '#!/bin/bash\nexec "%s" --noproxy "*" --cacert "$T/cert" "$@"\n' % shutil.which("curl"), 0o755)
        s = open(self.script).read()
        self.write("install.sh", s.replace("https://apple.invalid/", "https://localhost:%d/go/" % port))
        where[0] = "http://localhost:%d/file/" % plain          # away from https: refused before anything is asked there
        self.assertIn("not complete (0 of", self.run_(rc=1))
        self.assertEqual(asked_plain, [])
        self.nothing()
        where[0] = "https://localhost:%d/file/" % port
        part = open(self.t + "/srv/parts.tar.gz", "rb").read()[:100]
        self.write(self.cache + "/parts.tar.gz.part", part)       # goes on through the redirect too
        self.run_()
        self.assertIn("/file/parts.tar.gz", asked)

    def test_damaged_cache_is_fetched_again(self):
        self.run_(rc=1, CUT="sdk27.pkg")
        p = self.cache + "/tools.pkg"
        size = os.path.getsize(p)
        self.write(p, b"y" * size)
        self.run_(inp="y\n")

    def test_no_network(self):
        self.assertIn("Check the network", self.run_(rc=1, NONET=1))
        self.nothing()

    def test_full_disk(self):
        self.assertIn("too little free space", self.run_(rc=1, FREE_KB=5000000))
        self.nothing()
        self.assertEqual(self.log("curl.log"), "")

    def test_disk_fills_up_while_unpacking(self):
        out = self.run_(rc=1, FILLS_UP=1)
        self.assertIn("unpacking tools.pkg failed. Nothing was installed.", out)
        self.assertIn("17000 MB are needed", out)
        self.assertFalse(os.path.exists(self.root + "/Library/Developer"))
        self.assertTrue(os.path.exists(self.t + "/home/Library/Caches/AnathemaDevTools/tools.pkg"))
        self.run_(inp="y\n")

    # ---- signatures

    def test_signature(self):
        for kw in ({"UNSIGNED": "tools.pkg"}, {"UNSIGNED": "sdk27.pkg"}, {"DEVSIGNED": "sdk27.pkg"}, {"OTHERROOT": "tools.pkg"}):
            self.assertRegex(self.run_(rc=1, **kw), "no valid signature|not signed by Apple")
            self.nothing()

    def test_changed_between_download_and_unpacking(self):
        self.write("bin/cp", '#!/bin/bash\n/bin/cp "$@"; case "$*" in *tools.pkg*) echo x >> "${@: -1}" ;; esac\n', 0o755)
        self.assertIn("changed after the download", self.run_(rc=1))
        self.nothing()

    # ---- what is there already

    def test_foreign_tools(self):
        os.makedirs(self.clt + "/usr/bin")
        self.before = tree(self.root)
        self.assertIn("already on this Mac", self.run_(rc=4))
        self.run_("--uninstall", inp="")
        self.assertEqual(tree(self.root), self.before)

    def test_receipt_xcode_selected(self):
        self.run_(rc=4, RECEIPT="27.3.0.0.1")
        self.run_(rc=4, SELECTED="/Volumes/x/Xcode.app/Contents/Developer")
        os.makedirs(self.root + "/Applications/Xcode-26.app")
        self.before = tree(self.root)
        self.assertIn("Xcode-26.app", self.run_(rc=4))
        self.nothing()

    def test_foreign_homebrew(self):
        self.write("root/usr/local/Homebrew/mine", "x")
        self.before = tree(self.root)
        self.assertIn("left alone", self.run_(inp="AGREE\n"))
        self.run_("--uninstall", inp="y\n")
        self.nothing()

    def test_wrong_system(self):
        for kw in ({"MACHINE": "arm64"}, {"VERSION": "26.5"}, {"VERSION": "27.4"}, {"UID": 0}, {"GROUPS": "staff"}):
            self.run_(rc=1, **kw)
        self.nothing()
        self.run_(rc=1, NOPASSWORD=1)
        self.nothing()

    # ---- interruptions

    def test_abort_while_unpacking(self):
        self.assertIn("interrupted", self.run_(rc=1, ABORT=1))
        self.nothing()
        self.assertFalse(os.path.exists(self.root + "/Library/Developer/.anathema-devtools"))
        self.run_(inp="y\n")

    def test_abort_while_translating_goes_on(self):
        self.assertIn("goes on from here", self.run_(rc=1, ABORT_TREE=1))
        self.assertFalse(os.path.exists(self.clt))
        self.assertTrue(os.path.exists(self.work + "/translated/half"))
        out = self.run_(inp="y\n", FREE_KB=5000000)      # what is there already needs no room again
        self.assertIn("going on where the last run stopped", out)
        self.assertIn("went on", self.log("tree.log"))
        self.assertFalse(os.path.exists(self.work))

    def test_begun_with_other_files_starts_over(self):
        self.run_(rc=1, ABORT_TREE=1)
        self.write("root/Library/Developer/.anathema-devtools/unpacked", "another version")
        self.assertNotIn("going on", self.run_(inp="y\n"))
        self.assertNotIn("went on", self.log("tree.log"))

    def test_uninstall_after_an_abort(self):
        self.run_(rc=1, ABORT_TREE=1)
        self.run_("--uninstall", inp="")
        self.nothing()

    def test_translation_fails(self):
        self.assertIn("can't be translated", self.run_(rc=1, BAD_TREE=1))
        self.assertFalse(os.path.exists(self.clt))
        self.run_(inp="y\n")

    # ---- what a later run makes good

    def test_receipt_and_modules_later(self):
        self.assertIn("CLT: unknown", self.run_("--homebrew", "no", NORECEIPT=1, NOMODULES=1))
        self.assertIn("Not all of them could be prepared", self.out)
        self.run_("--homebrew", "no", inp="")
        self.assertEqual(self.log("receipt").strip(), VERSION)
        a = tree(self.root)
        self.assertNotIn("password", self.run_("--homebrew", "no", inp=""))
        self.assertEqual(tree(self.root), a)

    # ---- the tools of this script's first version

    def old_tools(self):
        c = "root/Library/Developer/CommandLineTools/"
        self.write(c + ".anathema-devtools", "Installed by anathema tools/devtools\nNot by Apple's installer: Software Update does not know it.\n")
        self.write(c + "usr/bin/clang", "#!/bin/sh\necho 26.6\n", 0o755)
        self.write("root/Library/Application Support/Anathema Developer Tools/files.txt", "./.anathema-devtools\n./usr\n./usr/bin\n./usr/bin/clang\n")
        self.old = self.root + "/Library/Developer/CommandLineTools 26.6"

    def test_old_tools_are_replaced(self):
        self.old_tools()
        self.assertIn("26.6 this tool installed earlier will be replaced", self.run_(rc=1, ABORT_TREE=1))
        self.assertIn("26.6", open(self.clt + "/usr/bin/clang").read())      # until the new ones are ready
        self.run_(inp="y\n")
        self.assertIn("27.3", open(self.clt + "/.anathema-devtools").read())
        self.assertFalse(os.path.exists(self.old) or os.path.exists(self.state + "/files-old.txt"))
        self.run_("--uninstall", inp="y\n")
        self.nothing()

    def test_users_file_in_the_old_tools_is_kept(self):
        self.old_tools()
        self.write("root/Library/Developer/CommandLineTools/usr/bin/mine", "mine")
        self.assertIn("Kept in", self.run_())
        self.assertEqual(open(self.old + "/usr/bin/mine").read(), "mine")

    def test_uninstall_of_the_old_tools(self):
        self.old_tools()
        self.run_("--uninstall", inp="")
        self.nothing()

    def test_old_tools_changed_by_apples_installer(self):
        self.old_tools()
        self.assertIn("already on this Mac", self.run_(rc=4, RECEIPT="27.3.0.0.1"))
        self.assertIn("26.6", open(self.clt + "/usr/bin/clang").read())

    # ---- the macro State

    def macro(self, do, rc=0):
        r = subprocess.run(["perl", os.path.join(HERE, "state-macro.pl"), do, self.t + "/m"], capture_output=True, text=True)
        self.assertEqual((r.returncode, r.stderr), (rc, ""), r.stdout)
        return r.stdout

    def macro_file(self, text):
        self.ui = "m/" + UI.split("/", 2)[2]
        self.write(self.ui, text, 0o640)

    def ui_text(self, end=""):
        p = self.t + "/" + self.ui + end
        return open(p).read() if os.path.exists(p) else None

    def test_macro_on_again_off(self):
        self.macro_file(APPLES)
        self.assertIn("changed ", self.macro("on"))
        self.assertEqual((self.ui_text(), self.ui_text(".apple-original")), (CHANGED, APPLES))
        self.assertEqual(stat.S_IMODE(os.stat(self.t + "/" + self.ui).st_mode), 0o640)
        self.assertEqual(self.macro("on"), "already changed\n")
        self.assertEqual((self.ui_text(), self.ui_text(".apple-original")), (CHANGED, APPLES))
        self.assertIn("Apple's file is back", self.macro("off"))
        self.assertEqual((self.ui_text(), self.ui_text(".apple-original")), (APPLES, None))
        self.assertIn("it is Apple's file", self.macro("off"))

    def test_macro_unknown_content(self):
        for text in ("", "something else\n", MACRO + OTHER, APPLES.replace(MACRO, MACRO + MACRO), APPLES.replace('type: "StateMacro"', 'type: "NewMacro"', 1),
                     APPLES.replace("public macro State()", "internal macro State()"), APPLES + "// StateMacro: \"StateMacro\"\n", APPLES + WRAPPER):
            self.macro_file(text)
            for do in ("on", "off"):
                self.assertIn("left alone", self.macro(do, 3))
                self.assertEqual((self.ui_text(), self.ui_text(".apple-original")), (text, None))

    def test_macro_no_file(self):
        self.assertIn("Nothing was changed", self.macro("on", 3))

    def test_macro_changed_by_somebody_else(self):
        self.macro_file(CHANGED)            # no file of Apple's beside it: nothing to go back to
        self.assertEqual(self.macro("on"), "already changed\n")
        self.assertIn("left alone", self.macro("off", 3))
        self.macro_file(APPLES)
        self.macro("on")
        self.write(self.ui, CHANGED + "// the user's own line\n")
        self.assertIn("left alone", self.macro("off", 3))
        self.assertEqual(self.ui_text(".apple-original"), APPLES)

    def test_macro_after_an_update(self):
        self.macro_file(APPLES)
        self.macro("on")
        new = APPLES + "// newer\n"
        self.write(self.ui, new)
        self.assertIn("changed ", self.macro("on"))
        self.assertEqual((self.ui_text(), self.ui_text(".apple-original")), (CHANGED + "// newer\n", new))
        self.macro("off")
        self.assertEqual(self.ui_text(), new)

    def test_state_macro_option(self):
        self.run_("--homebrew", "no")
        ui = self.clt + "/" + UI
        old = "root/Library/Developer/CommandLineTools/usr/lib/swift/macosx/prebuilt-modules/27.3/old"
        self.write(old, "")
        self.assertIn("Apple's file of the SDK is back", self.run_("--homebrew", "no", "--state-macro", "off", inp=""))
        self.assertFalse(os.path.exists(os.path.join(self.t, old)))
        self.assertEqual((open(ui).read(), os.path.exists(ui + ".apple-original")), (APPLES, False))
        self.assertIn("Preparing Swift's modules", self.out)       # they were made from the other file
        self.run_("--homebrew", "no", inp="")                          # the choice is kept
        self.assertEqual(open(ui).read(), APPLES)
        self.run_("--homebrew", "no", "--state-macro", "on", inp="")
        self.assertEqual(open(ui).read(), CHANGED)
        self.write("root/Library/Developer/CommandLineTools/" + UI, APPLES)     # an update brought Apple's file back
        self.assertIn("Changed one text file", self.run_("--homebrew", "no", inp=""))
        self.assertEqual(open(ui).read(), CHANGED)
        self.run_("--state-macro", "perhaps", rc=2)

    def test_unknown_interface_is_no_obstacle(self):
        self.write("pay/sdk27.pkg/" + UI, "a later SDK\n")
        out = self.run_()
        self.assertIn("does not compile. Everything else works.", out)
        self.assertEqual(open(self.clt + "/" + UI).read(), "a later SDK\n")
        self.run_("--uninstall", inp="y\n")
        self.nothing()

    def test_killed_and_locked(self):
        p = subprocess.Popen(["/bin/bash", self.script], stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=self.env({"HANG": "tools.pkg"}), start_new_session=True)
        p.stdin.write(b"AGREE\ny\n")
        p.stdin.flush()
        for _ in range(100):
            if os.path.exists(self.t + "/hangs"):
                break
            time.sleep(0.1)
        r = subprocess.run(["/bin/bash", self.script], input="", capture_output=True, text=True, env=self.env({}))
        self.assertEqual((r.returncode, "already running" in r.stderr), (1, True), r.stderr)
        self.assertTrue(os.path.exists(self.cache + "/lock"))      # the second one leaves the first one's lock
        os.killpg(p.pid, signal.SIGKILL)
        p.wait()
        p.stdin.close()
        self.nothing()
        self.run_(inp="y\n")               # a dead one's lock stops nobody

    def test_homebrew_download_fails_and_goes_on(self):
        self.assertIn("Homebrew's download failed", self.run_(rc=1, NOGITHUB=1))
        out = self.run_(inp="y\n")
        self.assertIn("already installed", out)
        self.run_("--uninstall", inp="y\n")
        self.nothing()

    def test_broken_tools_are_reported(self):
        self.assertIn("a check of the tools failed", self.run_(rc=1, NOSWIFT=1))
        self.run_("--uninstall", inp="")
        self.nothing()

    # ---- undo

    def test_uninstall(self):
        os.makedirs(self.root + "/usr/local/share/an empty one of the user's")
        self.before = tree(self.root)
        self.run_()
        # a package brew installed, and a file of the user's own
        self.write("root/usr/local/Cellar/jq/1/bin/jq", "x")
        os.symlink("../Cellar/jq/1/bin/jq", self.root + "/usr/local/bin/jq")
        self.write("root/usr/local/etc/jq.conf", "mine")
        os.makedirs(self.root + "/usr/local/lib/pkgconfig/empty")
        self.write("home/Library/Caches/Homebrew/x", "x")
        self.write("home/.homebrew/trust.json", "{}")
        self.write("root/Library/Developer/CommandLineTools/usr/lib/mine", "mine")
        out = self.run_("--uninstall", inp="y\n")
        now = tree(self.root)
        for p in ("usr/local/etc", "usr/local/etc/jq.conf", "Library/Developer/CommandLineTools", "Library/Developer/CommandLineTools/usr",
                  "Library/Developer/CommandLineTools/usr/lib", "Library/Developer/CommandLineTools/usr/lib/mine", "Library/Developer"):
            now.pop(p)
        self.assertEqual(now, self.before)
        self.assertIn("jq.conf" if "jq.conf" in out else "usr/local/etc", out)
        self.assertIn("usr/lib/mine", out)
        self.assertNotIn("No such file", out)
        self.assertFalse(os.path.exists(self.t + "/home/Library/Caches/Homebrew"))
        self.assertIn("home/.homebrew", out)
        self.assertTrue(os.path.exists(self.t + "/home/.homebrew/trust.json"))
        self.run_("--uninstall", inp="")           # harmless a second time

    def test_uninstall_keeps_homebrew_unless_asked(self):
        self.run_()
        self.run_("--uninstall", inp="\n")
        self.assertTrue(os.path.exists(self.root + "/usr/local/bin/brew"))
        self.assertFalse(os.path.exists(self.clt))
        self.run_("--uninstall", inp="y\n")
        self.nothing()

    def test_uninstall_after_apples_installer(self):
        self.run_("--homebrew", "no", inp="AGREE\n")
        a = tree(self.clt)
        self.assertIn("left alone", self.run_("--uninstall", inp="", RECEIPT="27.4.0.0.1"))
        self.assertIn("already on this Mac", self.run_(rc=4, RECEIPT="27.4.0.0.1"))
        self.assertEqual(tree(self.clt), a)

    def test_kept_copy_uninstalls(self):
        self.run_()
        self.assertEqual(open(self.state + "/install.sh").read().rstrip("\n"), open(self.script).read().rstrip("\n"))

    def test_cut_script_does_nothing(self):
        s = open(self.script).read()
        for cut in (len(s) // 3, len(s) // 2, len(s) - 20):
            subprocess.run(["/bin/bash", "-c", s[:cut]], input="AGREE\ny\n", capture_output=True, text=True, env=self.env({}))
        self.nothing()
        self.assertEqual(self.log("sudo.log") + self.log("curl.log"), "")


if __name__ == "__main__":
    unittest.main(argv=sys.argv, warnings="ignore")
