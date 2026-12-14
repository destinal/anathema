#!/usr/bin/env python3
"""Make an Apple16X50Serial override the kernel matches at boot.

usage: gen_serial_override.py OUT.kext SRC_Apple16X50Serial.kext

The 27.3 kext has no OSBundleRequired. With no kernelmanagerd running, the kernel only sends the personalities of kexts
that have one to the IOCatalogue at boot, so a PCI 16550 (QEMU -device pci-serial) stays without a driver and no
/dev/cu.* appears, although the kext is in the collection. The copy sets OSBundleRequired = Root in its Info.plist, and
its two default queue sizes are raised (queues() below, byte-checked); nothing else changes.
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
    queues(os.path.join(out, 'Contents', 'MacOS', 'Apple16X50Serial'))


# activatePort sizes the receive and transmit queues at 2 KiB when no client set them, and IOSerialBSDClient never
# does. QEMU feeds the UART as fast as the guest empties it, so a 4 KiB adb message overran the receive queue as soon
# as the reader lagged (a 1 MiB push stalled half way). 0x8000 is the most Apple16X50Queue::setSize takes; with it a
# 1 MiB push and pull keep their hashes.
QUEUE_SITES = (0x2a82, 0x2a99)       # movl $0x800, %esi in com_apple_driver_16X50UARTSync::activatePort(), 27.3


def queues(binary):
    import struct
    d = bytearray(open(binary, 'rb').read())
    base = 0
    if struct.unpack_from('>I', d, 0)[0] == 0xcafebabe:
        for i in range(struct.unpack_from('>I', d, 4)[0]):
            cpu, _, off, _, _ = struct.unpack_from('>iiIII', d, 8 + 20 * i)
            if cpu == 0x01000007:
                base = off
        if not base:
            sys.exit('no x86_64 slice in ' + binary)
    for site in QUEUE_SITES:
        if d[base + site:base + site + 5] != bytes.fromhex('be00080000'):
            sys.exit('unexpected bytes at 0x%x in %s' % (site, binary))
        d[base + site:base + site + 5] = bytes.fromhex('be00800000')
    open(binary, 'wb').write(d)
    print('Apple16X50Serial override: serial queues 32 KiB')


if __name__ == '__main__':
    main()
