"""frames.py: what census_vm.py reads out of QEMU screendumps (binary PPM): brightness, a panel that opened,
a welcome sheet's Continue button."""
from pathlib import Path


def ppm(path):
    d = Path(path).read_bytes()
    parts, pos = [], 0
    while len(parts) < 4:
        end = pos
        while d[end:end + 1] not in (b" ", b"\n", b"\t"):
            end += 1
        if d[pos:pos + 1] == b"#":
            end = d.index(b"\n", pos)
        else:
            parts.append(d[pos:end])
        pos = end + 1
    return int(parts[1]), int(parts[2]), d[pos:]


def looks(path):
    w, h, px = ppm(path)
    step = max(1, (w * h) // 20000)
    n = bright = colour = 0
    for i in range(0, w * h, step):
        r, g, b = px[3 * i], px[3 * i + 1], px[3 * i + 2]
        bright += r + g + b
        colour += max(r, g, b) - min(r, g, b)
        n += 1
    top = [px[3 * (y * w + x) + c] for y in range(4, 20, 4) for x in range(w // 4, 3 * w // 4, 16) for c in range(3)]
    return {"brightness": bright / (3 * n), "colour": colour / n, "top": sum(top) / len(top), "w": w, "h": h}


def changed(a_path, b_path, box):
    """Share of pixels in box (x0, y0, x1, y1, as fractions of the screen) that differ between two frames: whether
    a click opened a panel there. Other windows can change in between too, so this is a hint, not a proof."""
    w, h, pa = ppm(a_path)
    _, _, pb = ppm(b_path)
    x0, y0, x1, y1 = int(box[0] * w), int(box[1] * h), int(box[2] * w), int(box[3] * h)
    n = d = 0
    for y in range(y0, y1, 4):
        for x in range(x0, x1, 4):
            i = 3 * (y * w + x)
            n += 1
            d += max(abs(pa[i + c] - pb[i + c]) for c in range(3)) > 24
    return round(d / max(n, 1), 3)


def continue_button(path):
    """The centre of a welcome sheet's Continue button, or None: a light grey pill (r=g=b, 185..230) at least 90 px
    wide with lighter text in it, in the lower middle of the screen (App Store, Notes, Photos look alike)."""
    w, h, px = ppm(path)

    def grey(x, y):
        i = 3 * (y * w + x)
        r, g, b = px[i], px[i + 1], px[i + 2]
        return 185 <= r <= 230 and abs(r - g) < 6 and abs(g - b) < 6

    best = None
    for y in range(int(h * 0.6), int(h * 0.92), 2):
        run = greys = start = 0
        for x in range(int(w * 0.45), int(w * 0.8)):
            i = 3 * (y * w + x)
            g = grey(x, y)
            light = px[i] > 235 and px[i + 1] > 235 and px[i + 2] > 235
            if g or (run and light):
                if not run:
                    start = x
                run += 1
                greys += g
            else:
                # a pill: mostly grey, some text in it, grey a few rows above and below its middle
                cx = start + run // 2
                j = 3 * (y * w + start - 25)
                band = 95 <= px[j] <= 175 and abs(px[j] - px[j + 1]) < 8 and abs(px[j + 1] - px[j + 2]) < 8
                # App Store's welcome sheet only: its Continue sits on a darker grey band. Maps' "Enable
                # Notifications" and App Store's next "Turn On" look the same on white and must not be clicked.
                if (90 <= run <= 220 and greys >= 0.6 * run and run - greys >= 3 and grey(start + 4, y - 6)
                        and grey(start + 4, y + 6) and band and (best is None or run > best[2])):
                    best = (cx, y, run)
                run = greys = 0
    return None if best is None else (best[0], best[1])
