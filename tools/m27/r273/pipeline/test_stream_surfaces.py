#!/usr/bin/env python3
"""fix273dm: run its nine bytes (x86_64 only): the number at rbx becomes 8 when it is smaller, and nothing but rcx changes."""
import ctypes, mmap, os, platform, struct, sys, unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gen_cache

DEFAULT, LEAST = (next(p for p in gen_cache.PATCHES if p[5].startswith(n)) for n in ('fix273ds ', 'fix273dm '))
OLD, NEW = bytes.fromhex(LEAST[3]), bytes.fromhex(LEAST[4])
NUMBER, SAVED = 0x100, 0x800               # places in the data page: the stream's number, and what the registers held afterwards
KEPT = {'48b8': 0x11, '48ba': 0x22, '48be': 0x33, '48bf': 0x44, '49b8': 0x55, '49b9': 0x66, '49ba': 0x77, '49bb': 0x88,
        '49bc': 0x99, '49bd': 0xAA, '49be': 0xBB}
STORE = '49894700 49895708 49897710 49897f18 4d894720 4d894f28 4d895730 4d895f38 4d896740 4d896f48 4d897750 49895f58 49896760'


def run(number):
    """-> the number afterwards, after a look at the registers and the memory that must stay"""
    code, data = mmap.mmap(-1, 4096, prot=7), mmap.mmap(-1, 4096)
    c, d = (ctypes.addressof(ctypes.c_char.from_buffer(m)) for m in (code, data))
    data[:] = b'\x5a' * 4096
    data[NUMBER:NUMBER + 4] = struct.pack('<i', number)
    imm = lambda op, v: bytes.fromhex(op) + struct.pack('<Q', v)
    # r15 = where to store, rbx = the number's place, rsp before into SAVED + 0x68
    body = bytes.fromhex('53554154415541564157') + imm('49bf', d + SAVED) + imm('48bb', d + NUMBER) + bytes.fromhex('49896768')
    body += b''.join(imm(op, v) for op, v in KEPT.items()) + NEW + bytes.fromhex(STORE + '415f415e415d415c5d5bc3')
    code[:len(body)] = body
    ctypes.CFUNCTYPE(None)(c)()
    *kept, rbx, rsp, rsp_before = struct.unpack('<14Q', data[SAVED:SAVED + 112])
    assert (kept, rbx, rsp) == (list(KEPT.values()), d + NUMBER, rsp_before), 'a register that must stay has changed'
    after = struct.unpack('<i', data[NUMBER:NUMBER + 4])[0]
    assert set(data[:NUMBER] + data[NUMBER + 4:SAVED] + data[SAVED + 112:]) == {0x5a}, 'something else was written'
    return after


class StreamSurfaces(unittest.TestCase):
    @unittest.skipUnless(platform.machine() in ('x86_64', 'AMD64') and platform.system() == 'Linux', 'runs x86_64 code')
    def test_never_fewer_than_eight(self):
        for n in (-2**31, -1, 0, 1, 2, 3, 7, 8, 9, 12, 255, 256, 2**31 - 1):
            with self.subTest(n=n):
                self.assertEqual(run(n), max(n, 8))

    def test_same_size_and_number(self):
        self.assertEqual((len(OLD), len(NEW)), (9, 9))
        self.assertEqual(LEAST[:2], DEFAULT[:2])
        self.assertEqual(NEW[1], struct.unpack('<I', bytes.fromhex(DEFAULT[4])[8:])[0])


if __name__ == '__main__':
    unittest.main()
