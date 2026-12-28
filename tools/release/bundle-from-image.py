#!/usr/bin/env python3
"""Takes the core bundle out of a published installer image (anathema-online-installer-*.img, unpacked).

    bundle-from-image.py IMAGE.img OUT.tar.gz

tools/m27/gui/image/build.sh wants a core bundle, and releases publish none. The image has everything of it: the
installer's system carries /opt/anathema with the engine, the loader, the kexts, the Metal layer and Anathema.app (the
one part that can only be built on macOS). Take the image from the project's own release and check it against that
release's SHA256SUMS first. Needs mtools and zstd."""
import importlib.util, json, pathlib, subprocess, sys, tarfile, tempfile

here = pathlib.Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location('mkefi', here.parent / 'm27/gui/image/mkefi.py')
mkefi = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mkefi)


def unpack(b, root, want):
    """the wanted files of cpio archives (newc) lying one behind the other"""
    at = 0
    while (at := b.find(b'070701', at)) >= 0:
        h = [int(b[at + 6 + 8 * i:at + 14 + 8 * i], 16) for i in range(13)]
        mode, size, namesize = h[1], h[6], h[11]
        name = b[at + 110:at + 109 + namesize].decode().removeprefix('./')
        data = at + 110 + namesize + 3 & ~3
        at = data + size + 3 & ~3
        if not name.startswith(want) or '..' in name.split('/'):
            continue
        p = root / name
        kind = mode >> 12
        if kind == 4:
            p.mkdir(parents=True, exist_ok=True)
        elif kind == 8:
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(b[data:data + size])
            p.chmod(mode & 0o755)
        else:
            sys.exit(f'bundle-from-image.py: {name} is neither a file nor a folder')


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    img, out = map(pathlib.Path, sys.argv[1:])
    with tempfile.TemporaryDirectory(dir=out.resolve().parent) as t:
        t = pathlib.Path(t)
        # mkimage.py puts the one partition at 1 MiB
        subprocess.run(['mcopy', '-n', '-i', f'{img}@@1M', '::/EFI/BOOT/BOOTX64.EFI', str(t / 'installer.efi')], check=True)
        (t / 'initrd').write_bytes(mkefi.get((t / 'installer.efi').read_bytes(), '.initrd'))
        root = t / 'root'
        cpio = subprocess.run(['zstd', '-dcq', str(t / 'initrd')], stdout=subprocess.PIPE, check=True).stdout
        unpack(cpio, root, ('opt/anathema/', 'etc/anathema/versions.json'))
        core = root / 'opt/anathema'
        for f in ('anathema-core', 'assets/BOOTX64.EFI', 'assets/Anathema.app/Contents/Info.plist'):
            if not (core / f).is_file():
                sys.exit(f'bundle-from-image.py: the image has no {f}')
        v = json.loads((root / 'etc/anathema/versions.json').read_text())
        (core / 'BUILD-INFO.txt').write_text(f"Anathema {v['release']} core bundle ({v['bundle']}), taken out of {img.name}, engine {v['engine_commit']}\n")
        with tarfile.open(out, 'w:gz') as tar:
            tar.add(core, 'anathema-core-bundle')
    print(f"{out}: Anathema {v['release']}, {len(list_kexts(out))} kexts, Anathema.app")


def list_kexts(tgz):
    with tarfile.open(tgz) as tar:
        return {n.split('/')[2] for n in tar.getnames() if n.count('/') >= 2 and n.split('/')[2].endswith('.kext')}


if __name__ == '__main__':
    main()
