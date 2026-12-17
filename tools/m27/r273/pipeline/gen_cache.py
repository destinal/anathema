#!/usr/bin/env python3
"""Build the target's x86_64 dyld shared caches from the host's Rosetta cryptex: patch, then re-sign with 4 KiB pages.

usage: gen_cache.py OUTDIR [ROSETTA_ROOT]
ROSETTA_ROOT may also be an earlier build of this payload cache (a host that has moved past 26C5056a has no original
cache left): patches already present are skipped, missing ones applied, and every file is re-signed again.
50-payload.sh passes $CACHE_SRC here when it is set.

Writes OUTDIR/<rel> for every cache file in CACHES (rel = path on the target), ready to drop on the target as is.
Every patch site is checked against its expected original bytes first; any mismatch (a host that isn't 27.3
26C5056a) stops the build, since the offsets are build specific (re-port with tools/m27/cacheport.py).

M27_GPU_ACCEL=1 (opt-in GPU builds: virtio-3d + anametal) leaves out the patches tagged GPU_OFF, i.e. fix40, so
CoreDisplay may use IOPresentment again (IOSurface display surfaces, the only way SkyLight keeps CompositorMetal for a
display; gpu-cleanroom spec 02/03 step 3), and applies GPU_ON (CoreDisplay's vendor classifier: an IOFramebuffer
class it doesn't know, i.e. AnathemaFB, counts as Intel graphics instead of "unknown", the only vendor that keeps
both IOPresentment and WSAA on and still gets display-pipe info; spec 05 section 3). Every GPU_ON site is checked with
its surrounding bytes too. Either way, a site that an earlier payload cache has in the other state is put back,
so one source cache serves both kinds of build. IOPresentment itself stays off through fix39's preferences
unless M27_GPU_IOP=1 too (guest/apply.sh): with IOP on, std VGA does not show the desktop yet.

Re-signing (the x86_64 kernel rejects the Rosetta caches' 16 KiB pages): tools/m27/resign_cache.py computes a 4 KiB
code directory over the patched file; the new superblob is written at codeSignatureOffset (overwriting, the file grows
if it is bigger, exactly like the fix passes' `dd conv=notrunc`) and its size at header offset 0x30.
"""
import os, shutil, struct, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
RESIGN = os.path.normpath(os.path.join(HERE, '..', '..', 'resign_cache.py'))

MAIN = 'System/Library/dyld/dyld_shared_cache_x86_64'
CACHES = [MAIN] + [f'{MAIN}.0{i}' for i in range(1, 7)] + [
    'System/DriverKit/System/Library/dyld/dyld_shared_cache_x86_64',
    'System/DriverKit/System/Library/dyld/dyld_shared_cache_x86_64.symbols',
]

# (file, offset, old hex, new hex, what) -- 27.3 26C5056a, INSTALLER_INVENTORY.md section 3 / tools/m27/cache273.md
PATCHES = [
    (MAIN, 127250272, '803d16', '31c0c3', 'fix40 CoreDisplay UseIOPresentment() -> false'),  # GPU_OFF
    (MAIN, 127477335, '740a', '9090', 'fix42 MetalDevice assert'),
    (MAIN, 96363027, 'e8c030faff', '0f1f440000', 'fix43 SkyLight display-state header decode'),
    (MAIN, 96365144, '05', '7f', 'fix45 mode gate'),
    (MAIN, 96366544, '04', '7f', 'fix45 record gate'),
    (MAIN, 287514501, '0f847b0f0000', '660f1f440000', 'fix63 ogl prepare_layers_roi assert'),
    (MAIN + '.06', 545962601, '741c', 'eb1c', 'fix273m libsecinit skip AppSandbox'),
    (MAIN, 355387396, '554889e5', '31c0c390', 'fix273m sandbox_init_with_parameters -> 0'),
    (MAIN, 355398258, '554889e5', '31c0c390', 'fix273m sandbox_apply_bytecode -> 0'),
    (MAIN, 239446580, '55', 'c3', 'fix273o TCCAccessLaunchDisclosurePromptIfNeeded -> ret'),
    (MAIN, 133792766, '7510', 'eb10', 'fix273y libxpc _xpc_objc_main sandbox_check trap skipped'),
    (MAIN, 99416983, '742e', 'eb2e', 'fix273cs SkyLight XSecureCursorPositionTakeAssertion always refused (a UserNotificationCenter alert took it and then every app activation was denied)'),
    (MAIN, 144165337, '9b04000000', '1b48abbbfa', 'unwind273 libdispatch CIE personality -> ___objc_personality_v0'),
]


GPU_ACCEL = os.environ.get('M27_GPU_ACCEL', '0') == '1'
GPU_OFF = {'fix40 CoreDisplay UseIOPresentment() -> false'}
# (file, offset, old hex, new hex, what, context hex with the site as '..') -- applied only with M27_GPU_ACCEL=1.
# 26C62: GetGPUVendorForFramebufferService's site is at 128084084 (same context).
GPU_ON = [
    (MAIN, 128108660, '01', '02', 'gpu1 CoreDisplay GetGPUVendorForFramebufferService unknown -> IG',
     '4883f8ff0f94c0b9..00000041bf08000000440f44f9'),
]


def main():
    out = sys.argv[1]
    root = sys.argv[2] if len(sys.argv) > 2 else '/System/Volumes/Preboot/Cryptexes/Rosetta'
    for rel in CACHES:
        src, dst = os.path.join(root, rel), os.path.join(out, rel)
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        shutil.copyfile(src, dst + '.tmp')
        with open(dst + '.tmp', 'r+b') as f:
            for prel, off, old, new, what, ctx in GPU_ON:
                if prel != rel:
                    continue
                pre = ctx.index('..') // 2
                f.seek(off - pre)
                have = f.read(len(ctx) // 2 - 1 + len(old) // 2).hex()
                site = have[pre * 2:pre * 2 + len(old)]
                if have[:pre * 2] + '..' + have[pre * 2 + len(old):] != ctx or site not in (old, new):
                    sys.exit(f'{rel}+{off}: context {have} does not match {ctx} ({what}); host cache is not 27.3 26C5056a')
                want = new if GPU_ACCEL else old
                if site != want:
                    f.seek(off)
                    f.write(bytes.fromhex(want))
                print(f'{"patched" if GPU_ACCEL else "left out"} {rel}+{off} {site}->{want} {what}'
                      f'{" (restored)" if site != want and not GPU_ACCEL else ""} (M27_GPU_ACCEL={int(GPU_ACCEL)})')
            for prel, off, old, new, what in PATCHES:
                if prel != rel:
                    continue
                f.seek(off)
                have = f.read(len(old) // 2).hex()
                if GPU_ACCEL and what in GPU_OFF:
                    if have == new:  # from an earlier payload cache that has it: restore the original bytes
                        f.seek(off)
                        f.write(bytes.fromhex(old))
                        print(f'restored {rel}+{off} {new}->{old} {what} (M27_GPU_ACCEL=1)')
                    elif have == old:
                        print(f'left out {rel}+{off} {what} (M27_GPU_ACCEL=1)')
                    else:
                        sys.exit(f'{rel}+{off}: expected {old} or {new}, found {have} ({what})')
                    continue
                if have == new:
                    # rebuilding from an earlier payload cache (the host may have moved past 26C5056a): already there
                    print(f'already {rel}+{off} {what}')
                    continue
                if have != old:
                    sys.exit(f'{rel}+{off}: expected {old}, found {have} ({what}); host cache is not 27.3 26C5056a')
                f.seek(off)
                f.write(bytes.fromhex(new))
                print(f'patched {rel}+{off} {old}->{new} {what}')
        r = subprocess.run([sys.executable, RESIGN, dst + '.tmp', dst + '.tmp'], capture_output=True, text=True, check=True)
        sig = open(dst + '.tmp.sig', 'rb').read()
        with open(dst + '.tmp', 'r+b') as f:
            hdr = f.read(0x38)
            sig_off = struct.unpack_from('<Q', hdr, 0x28)[0]
            f.seek(sig_off)
            f.write(sig)
            f.seek(0x30)
            f.write(struct.pack('<Q', len(sig)))
        os.remove(dst + '.tmp.sig')
        os.chmod(dst + '.tmp', 0o755)
        os.replace(dst + '.tmp', dst)
        print('signed', rel, r.stdout.strip())


if __name__ == '__main__':
    main()
