#!/usr/bin/env python3
"""Make an Apple16X50Serial override the kernel matches at boot.

usage: gen_serial_override.py OUT.kext SRC_Apple16X50Serial.kext

The 27.3 kext has no OSBundleRequired. With no kernelmanagerd running, the kernel only sends the personalities of kexts
that have one to the IOCatalogue at boot, so a PCI 16550 (QEMU -device pci-serial) stays without a driver and no
/dev/cu.* appears, although the kext is in the collection. The copy differs only in OSBundleRequired = Root in its
Info.plist; the binary is Apple's.
"""
import os, plistlib, shutil, sys


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    out, src = sys.argv[1], sys.argv[2]
    shutil.rmtree(out, ignore_errors=True)
    shutil.copytree(src, out, symlinks=True)
    ip = os.path.join(out, 'Contents', 'Info.plist')
    with open(ip, 'rb') as f:
        p = plistlib.load(f)
    if p.get('CFBundleIdentifier') != 'com.apple.driver.Apple16X50Serial':
        sys.exit(src + ' is not Apple16X50Serial')
    if 'PCI 16X50 Serial Port' not in p.get('IOKitPersonalities', {}):
        sys.exit('no PCI 16X50 Serial Port personality in ' + src)
    if p.get('OSBundleRequired') not in (None, 'Root'):
        sys.exit('unexpected OSBundleRequired %r in %s' % (p['OSBundleRequired'], src))
    p['OSBundleRequired'] = 'Root'
    with open(ip, 'wb') as f:
        plistlib.dump(p, f)
    print('Apple16X50Serial override: OSBundleRequired = Root')


if __name__ == '__main__':
    main()
