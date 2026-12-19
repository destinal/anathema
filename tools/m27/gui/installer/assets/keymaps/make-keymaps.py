#!/usr/bin/env python3
"""Writes keymaps.txt: what each key types in each keyboard layout the installer offers.

The boot image reads keys from the kernel as key codes; turning a code into a character is the layout's job.
Rather than carry libxkbcommon and its data files in the image, the tables are worked out here, once, from
xkeyboard-config (MIT/X11 licences) with libxkbcommon on the build host, and compiled into the installer.

    make-keymaps.py > keymaps.txt        (needs libxkbcommon and /usr/share/X11/xkb)

Format: "@id<TAB>name" starts a layout; then one line per key: evdev code and the character (hex code point) at
the four levels plain, Shift, AltGr, Shift+AltGr. A dead key is 0x110000 + the code point of its accent.
"D accent base result" lines after the layouts say what a dead key and a letter make together.
Only layouts whose letter keys type Latin letters are kept: account names and passwords are typed here, and
macOS's login window must be able to take the same password.
"""
import ctypes
import ctypes.util
import sys
import unicodedata
import xml.etree.ElementTree as ET

xkb = ctypes.CDLL(ctypes.util.find_library("xkbcommon"))


class Names(ctypes.Structure):
    _fields_ = [(n, ctypes.c_char_p) for n in ("rules", "model", "layout", "variant", "options")]


xkb.xkb_context_new.restype = ctypes.c_void_p
xkb.xkb_keymap_new_from_names.restype = ctypes.c_void_p
xkb.xkb_keymap_new_from_names.argtypes = [ctypes.c_void_p, ctypes.POINTER(Names), ctypes.c_int]
xkb.xkb_keymap_key_get_syms_by_level.argtypes = [ctypes.c_void_p, ctypes.c_uint32, ctypes.c_uint32, ctypes.c_uint32, ctypes.POINTER(ctypes.POINTER(ctypes.c_uint32))]
xkb.xkb_keymap_num_levels_for_key.argtypes = [ctypes.c_void_p, ctypes.c_uint32, ctypes.c_uint32]
xkb.xkb_keysym_to_utf32.argtypes = [ctypes.c_uint32]
xkb.xkb_keysym_to_utf32.restype = ctypes.c_uint32
xkb.xkb_keysym_get_name.argtypes = [ctypes.c_uint32, ctypes.c_char_p, ctypes.c_size_t]
xkb.xkb_keymap_unref.argtypes = [ctypes.c_void_p]
ctx = xkb.xkb_context_new(0)

DEAD = {
    "dead_grave": 0x300, "dead_acute": 0x301, "dead_circumflex": 0x302, "dead_tilde": 0x303, "dead_macron": 0x304,
    "dead_breve": 0x306, "dead_abovedot": 0x307, "dead_diaeresis": 0x308, "dead_abovering": 0x30A,
    "dead_doubleacute": 0x30B, "dead_caron": 0x30C, "dead_cedilla": 0x327, "dead_ogonek": 0x328,
    "dead_belowdot": 0x323, "dead_stroke": 0x338, "dead_hook": 0x309, "dead_horn": 0x31B, "dead_belowcomma": 0x326,
}
# the character a dead key gives when followed by a space
SPACING = {0x300: "`", 0x301: "´", 0x302: "^", 0x303: "~", 0x304: "¯", 0x306: "˘", 0x307: "˙", 0x308: "¨",
           0x30A: "˚", 0x30B: "˝", 0x30C: "ˇ", 0x327: "¸", 0x328: "˛"}


def level(keymap, code, lvl):
    syms = ctypes.POINTER(ctypes.c_uint32)()
    if lvl >= xkb.xkb_keymap_num_levels_for_key(keymap, code + 8, 0):
        return 0
    n = xkb.xkb_keymap_key_get_syms_by_level(keymap, code + 8, 0, lvl, ctypes.byref(syms))
    if n != 1:
        return 0
    buf = ctypes.create_string_buffer(64)
    xkb.xkb_keysym_get_name(syms[0], buf, 64)
    name = buf.value.decode()
    if name in DEAD:
        return 0x110000 + DEAD[name]
    u = xkb.xkb_keysym_to_utf32(syms[0])
    return u if u >= 0x20 and u != 0x7f else 0


def table(layout, variant):
    names = Names(b"evdev", b"pc105", layout.encode(), variant.encode(), b"")
    km = xkb.xkb_keymap_new_from_names(ctx, ctypes.byref(names), 0)
    if not km:
        return None
    rows = {}
    # the typing block and the keypad; function and navigation keys do not depend on the layout
    for code in list(range(2, 14)) + list(range(16, 28)) + list(range(30, 42)) + list(range(43, 54)) + [57, 86] + [55, 71, 72, 73, 74, 75, 76, 77, 78, 79, 80, 81, 82, 83, 98]:
        lv = [level(km, code, i) for i in range(4)]
        if 71 <= code <= 83 or code in (55, 98):
            # keypad: the digits (the level Num Lock selects), not the arrows
            digits = [level(km, code, i) for i in range(2)]
            pick = next((d for d in reversed(digits) if d and chr(d) in "0123456789.,+-*/"), 0)
            lv = [pick, pick, 0, 0]
        if any(lv):
            rows[code] = lv
    xkb.xkb_keymap_unref(km)
    return rows


def latin(rows):
    # most of the letter keys type Latin letters (not all: Dvorak has punctuation on some of them)
    keys = list(range(16, 26)) + list(range(30, 39)) + list(range(44, 51))
    first = (rows.get(c, [0])[0] for c in keys)
    return sum(1 for v in first if 0 < v < 0x110000 and "LATIN" in unicodedata.name(chr(v), "")) >= 20


def main():
    root = ET.parse("/usr/share/X11/xkb/rules/evdev.xml").getroot()
    # layouts first by what people look for: English, then the rest by name
    wanted = []
    for lay in root.iter("layout"):
        ci = lay.find("configItem")
        lid, name = ci.findtext("name"), ci.findtext("description")
        wanted.append((lid, "", name))
        for var in lay.iter("variant"):
            vi = var.find("configItem")
            wanted.append((lid, vi.findtext("name"), vi.findtext("description")))
    keep_variants = {
        ("us", "intl"), ("us", "altgr-intl"), ("us", "dvorak"), ("us", "colemak"), ("us", "colemak_dh"), ("us", "workman"), ("us", "mac"),
        ("gb", "extd"), ("gb", "mac"), ("de", "nodeadkeys"), ("de", "mac"), ("de", "neo"), ("fr", "oss"), ("fr", "bepo"), ("fr", "mac"), ("fr", "azerty"),
        ("ch", "fr"), ("ch", "de_mac"), ("ch", "fr_mac"), ("ca", "multix"), ("ca", "eng"), ("es", "cat"), ("es", "mac"), ("latam", "nodeadkeys"), ("br", "nodeadkeys"),
        ("pt", "mac"), ("it", "mac"), ("be", "nodeadkeys"), ("pl", "qwertz"), ("cz", "qwerty"), ("sk", "qwerty"), ("hu", "nodeadkeys"), ("se", "nodeadkeys"), ("se", "mac"),
        ("no", "nodeadkeys"), ("no", "mac"), ("dk", "nodeadkeys"), ("dk", "mac"), ("fi", "mac"), ("tr", "f"), ("nl", "mac"), ("ie", "CloGaelach"),
    }
    out, deads = [], set()
    for lid, var, name in wanted:
        if var and (lid, var) not in keep_variants:
            continue
        if lid in ("custom", "brai", "epo", "apl", "bqn"):
            continue
        rows = table(lid, var)
        if not rows or not latin(rows):
            continue
        ident = lid + (f":{var}" if var else "")
        out.append((0 if lid == "us" else 1 if lid == "gb" else 2, name, ident, rows))
        deads.update(v - 0x110000 for r in rows.values() for v in r if v >= 0x110000)
    out.sort(key=lambda t: (t[0], t[1] if t[0] == 2 else ""))
    print("# Generated by make-keymaps.py from xkeyboard-config. Do not edit.")
    for _, name, ident, rows in out:
        print(f"@{ident}\t{name}")
        for code in sorted(rows):
            print(code, " ".join(f"{v:x}" for v in rows[code]))
    for d in sorted(deads):
        if d in SPACING:
            print(f"D {d:x} 20 {ord(SPACING[d]):x}")
        for base in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ":
            c = unicodedata.normalize("NFC", base + chr(d))
            if len(c) == 1:
                print(f"D {d:x} {ord(base):x} {ord(c):x}")
    print(f"{len(out)} layouts", file=sys.stderr)


main()
