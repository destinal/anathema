#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""check-paths.py [--forbid TEXT]... [--skip-inside PREFIX]... [--report] FILE_OR_FOLDER...

Fails when something we are about to ship names a folder of the machine that built it: the builder's $HOME, the source
tree, or anybody's /home/NAME/, /Users/NAME/ or C:\\Users\\NAME\\. Looks into folders, tar, zip, gzip, zstd, xz,
cpio and squashfs files, our disk images (FAT at 1 MiB), the initramfs and kernel inside an .efi and a kernel's packed
code; a container it cannot open is a failure, not a pass. Firmware of other makers names their own build folders and
may not be changed: under a "firmware" name, and in the licence notices the image carries for it (LICENSES/macos-*),
only our own folders count.
--skip-inside leaves out what lies under PREFIX inside an archive or image (a Linux distribution's own files).
Exit 0: clean. 1: paths found. 2: could not look."""
import argparse, collections, gzip, lzma, os, re, shutil, struct, subprocess, sys, tarfile, tempfile, zipfile

# accounts that are nobody's own: GitHub's build machines, and the made-up names of documentation and tests
NOBODY = {"runner", "runneradmin", "shared", "library", "public", "default", "user", "username", "name", "you", "me", "anathema"}
NAME = rb"([A-Za-z0-9_][A-Za-z0-9._-]{0,31})"
ANYONE = re.compile(rb"(?:/home/|/Users/|[A-Za-z]:\\Users\\)" + NAME + rb"[/\\]")
WIDE = re.compile(rb"(?:/\x00h\x00o\x00m\x00e\x00/\x00|/\x00U\x00s\x00e\x00r\x00s\x00/\x00|\\\x00U\x00s\x00e\x00r\x00s\x00\\\x00)"
                  rb"((?:[A-Za-z0-9._-]\x00){1,32})[/\\]\x00")


class CannotLook(Exception):
    pass


def own_texts(extra):
    """This machine's own folders, read when the check runs so that no name stands in this file."""
    texts = list(extra)
    home = os.environ.get("HOME", "")
    if home not in ("", "/", "/root"):
        texts += [home + "/", os.path.realpath(home) + "/"]
    tree = subprocess.run(["git", "-C", os.path.dirname(os.path.realpath(__file__)), "rev-parse", "--show-toplevel"],
                          capture_output=True, text=True)
    if tree.returncode == 0:
        top = tree.stdout.strip()
        texts.append(top + "/")
        # a tree kept on a disk of its own: what builds beside it (work folders of other trees) is the builder's too
        parts = top.split("/")
        if len(parts) > 3 and parts[1] not in ("home", "Users", "tmp", "var"):
            texts.append("/".join(parts[:3]) + "/")
    if os.path.isabs(os.environ.get("RADEON_WORK", "")):
        texts.append(os.environ["RADEON_WORK"].rstrip("/") + "/")
    return sorted(set(texts))


def pe_sections(data):
    """{name: bytes} of an EFI program, {} for anything else."""
    try:
        at = struct.unpack_from("<I", data, 0x3c)[0]
        if data[:2] != b"MZ" or data[at:at + 4] != b"PE\0\0":
            return {}
        count, optional = struct.unpack_from("<H", data, at + 6)[0], struct.unpack_from("<H", data, at + 20)[0]
        out = {}
        for i in range(count):
            head = at + 24 + optional + 40 * i
            name, vsize, _, rsize, roff = struct.unpack_from("<8sIIII", data, head)
            out[name.rstrip(b"\0").decode("latin1")] = data[roff:roff + min(vsize, rsize)]
        return out
    except struct.error:
        return {}


def kernel_code(data):
    """the packed code of a Linux kernel (bzImage), None for anything else."""
    if data[0x202:0x206] != b"HdrS":
        return None
    start = (data[0x1f1] or 4) * 512 + 512 + struct.unpack_from("<I", data, 0x248)[0]
    return data[start:start + struct.unpack_from("<I", data, 0x24c)[0]]


def unpack_cpio(data, folder):
    """every "newc" archive in data, as an initramfs is made of them. Names are ours to choose, so no path escapes."""
    at, n = 0, 0
    while at < len(data):
        if data[at:at + 6] not in (b"070701", b"070702"):
            if data[at] == 0:
                at += 1
                continue
            rest = os.path.join(folder, f"tail{n}")    # a compressed archive after a plain one
            with open(rest, "wb") as f:
                f.write(data[at:])
            return
        fields = [int(data[at + 6 + 8 * i:at + 14 + 8 * i], 16) for i in range(13)]
        mode, size, name_size = fields[1], fields[6], fields[11]
        name = data[at + 110:at + 110 + name_size - 1].decode("utf-8", "replace")
        start = (at + 110 + name_size + 3) & ~3
        at = (start + size + 3) & ~3
        parts = [p for p in name.split("/") if p not in ("", ".", "..")]
        kind = mode & 0o170000
        if name == "TRAILER!!!" or not parts or kind not in (0o100000, 0o120000):
            continue
        dest = os.path.join(folder, *parts)
        os.makedirs(os.path.dirname(dest), exist_ok=True)
        if os.path.lexists(dest):
            dest, n = f"{dest}#{n}", n + 1
        with open(dest, "wb") as f:
            f.write(data[start:start + size] + (b"/" if kind == 0o120000 else b""))


def hits(data, texts):
    """[(kind, shown)] for one file's bytes."""
    found, spans = [], []
    for text in texts:
        for wanted in (text.encode(), text.encode("utf-16-le")):
            at = data.find(wanted)
            while at >= 0:
                found.append(("own folder", data[at:at + 100]))
                spans.append((at, at + len(wanted)))
                at = data.find(wanted, at + 1)
    for pattern, wide in ((ANYONE, False), (WIDE, True)):
        for m in pattern.finditer(data):
            name = m.group(1)[::2] if wide else m.group(1)
            if name.decode().lower() in NOBODY or any(a <= m.start() < b for a, b in spans):
                continue
            found.append(("home of " + name.decode(), data[m.start():m.start() + 100]))
    return found


def run(args):
    if not shutil.which(args[0]):
        raise CannotLook(f"{args[0]} is not installed")
    done = subprocess.run(args, capture_output=True)
    if done.returncode:
        raise CannotLook(f"{args[0]} failed: {done.stderr.decode(errors='replace').strip()[:200]}")


def walk(path, shown, inner, opts, out):
    """path on disk, shown as the user knows it, inner = the path inside the outermost container."""
    if os.path.islink(path):
        target = os.readlink(path).encode()
        look(target + b"/", shown, opts, out)
        return
    if os.path.isdir(path):
        for n in sorted(os.listdir(path)):
            rel = n if inner is None else f"{inner}/{n}" if inner else n
            walk(os.path.join(path, n), f"{shown}/{n}", None if inner is None else rel, opts, out)
        return
    if inner is not None and any(inner == s or inner.startswith(s + "/") for s in opts.skip_inside):
        return
    if not os.path.isfile(path):
        return
    with open(path, "rb") as f:
        head = f.read(1024)
    with tempfile.TemporaryDirectory(prefix="check-paths-") as tmp:
        inside = os.path.join(tmp, "in")
        try:
            if head[:4] == b"PK\x03\x04" or (head[:2] == b"MZ" and zipfile.is_zipfile(path)):
                look_file(path, shown, opts, out)
                with zipfile.ZipFile(path) as z:
                    z.extractall(inside)
            elif head[:4] == b"hsqs":
                run(["unsquashfs", "-no-progress", "-no-xattrs", "-ignore-errors", "-no-exit-code", "-d", inside, path])
            elif head[512:520] == b"EFI PART":
                os.mkdir(inside)
                run(["mcopy", "-s", "-n", "-i", path + "@@1048576", "::*", inside])
            elif head[:2] == b"MZ" and ".initrd" in pe_sections(open(path, "rb").read()):
                os.mkdir(inside)
                for name, data in pe_sections(open(path, "rb").read()).items():
                    with open(os.path.join(inside, name.lstrip(".") or "section"), "wb") as f:
                        f.write(data)
            elif head[0x202:0x206] == b"HdrS":
                look_file(path, shown, opts, out)
                with open(path, "rb") as f:
                    code = kernel_code(f.read())
                os.mkdir(inside)
                with open(os.path.join(inside, "kernel-code"), "wb") as f:
                    f.write(code)
            elif head[:6] in (b"070701", b"070702"):
                os.mkdir(inside)
                with open(path, "rb") as f:
                    unpack_cpio(f.read(), inside)
            elif head[:2] == b"\x1f\x8b" or head[:4] == b"\x28\xb5\x2f\xfd" or head[:6] == b"\xfd7zXZ\0":
                plain = os.path.join(tmp, "plain")
                if head[:4] == b"\x28\xb5\x2f\xfd":
                    # a kernel appends the unpacked size behind the frame: zstd then complains after the data
                    with open(plain, "wb") as dst:
                        if subprocess.run(["zstd", "-q", "-d", "-c", path], stdout=dst, stderr=subprocess.PIPE).returncode \
                                and os.path.getsize(plain) == 0:
                            raise CannotLook(f"{shown}: zstd cannot unpack it")
                else:
                    opener = gzip.open if head[:2] == b"\x1f\x8b" else lzma.open
                    with opener(path) as src, open(plain, "wb") as dst:
                        shutil.copyfileobj(src, dst)
                walk(plain, shown, "" if inner is None else inner, opts, out)
                return
            elif head[257:262] == b"ustar":
                with tarfile.open(path) as t:
                    members = [m for m in t.getmembers() if m.isfile() or m.isdir()]
                    for m in t.getmembers():
                        if m.issym() or m.islnk():
                            look(m.linkname.encode() + b"/", f"{shown}/{m.name}", opts, out)
                        # the archive's own headers carry the packer's account and paths
                        look(f"{m.name}/".encode(), f"{shown} (entry names)", opts, out)
                    t.extractall(inside, members=members, filter="data")
            else:
                look_file(path, shown, opts, out)
                return
        except (zipfile.BadZipFile, tarfile.TarError, lzma.LZMAError, ValueError, EOFError, OSError, RuntimeError) as e:
            raise CannotLook(f"{shown}: {e}")
        walk(inside, shown, "", opts, out)


def look(data, shown, opts, out):
    found = hits(data, opts.texts)
    # firmware-file.py names the makers' notices macos-*; Qualcomm's for the QCA6390 quotes a build folder of theirs
    if "firmware" in shown.lower() or re.search(r"/LICENSES/macos-[^/]+$", shown):
        found = [f for f in found if f[0] == "own folder"]
    if found:
        out[shown].extend(found)


def look_file(path, shown, opts, out):
    with open(path, "rb") as f:
        look(f.read(), shown, opts, out)


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--forbid", action="append", default=[], help="a further text that must not be in a shipped file")
    p.add_argument("--skip-inside", action="append", default=[])
    p.add_argument("--report", action="store_true", help="one line per file and kind with counts, exit 0 even if found")
    p.add_argument("paths", nargs="+")
    opts = p.parse_args(argv)
    opts.texts = own_texts(opts.forbid)
    out = collections.defaultdict(list)
    try:
        for path in opts.paths:
            if not os.path.exists(path):
                raise CannotLook(f"{path} does not exist")
            walk(path, os.path.basename(path.rstrip("/")), None, opts, out)
    except CannotLook as e:
        print(f"check-paths: {e}", file=sys.stderr)
        return 2
    for shown, found in sorted(out.items()):
        for kind, n in sorted(collections.Counter(k for k, _ in found).items()):
            example = next(t for k, t in found if k == kind).split(b"\0\0")[0].replace(b"\0", b"")
            print(f"{shown}: {n} x {kind}: {re.sub(rb'[^ -~].*', b'', example, flags=re.S).decode()}")
    if out and not opts.report:
        print(f"check-paths: {len(out)} file(s) name a folder of a build machine. Build with path prefix maps "
              "(Rust: RUSTFLAGS in engine-bundle.sh; kexts: tools/m27/kext).", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
