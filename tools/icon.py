"""Draws the mark: the face of a polecat. Its eyes are a pair of poles.

Writes web/icon.svg, crates/app/assets/icon.png and crates/app/assets/polecat.ico. Needs Pillow.
The app draws the same shapes itself, see `logo` in crates/app/src/app.rs.
"""
import math
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
LIGHT, DARK, EYE = "#e3eaef", "#0e1317", "#e76624"

EAR = (0.68, -0.54, 0.26)
SKULL, SNOUT = (-0.14, 0.90, 0.60), (0.66, 0.28, 0.30)
MASK = [(0, -0.24), (0.40, -0.40), (0.89, -0.24), (0.70, 0.12), (0.36, 0.30), (0.16, 0.18), (0, 0.02)]
EDGE = 0.09


def oval(y, a, b, n=72):
    return [(a * math.cos(2 * math.pi * i / n), y + b * math.sin(2 * math.pi * i / n)) for i in range(n)]


def around(points):
    """The convex hull."""
    points = sorted(points)

    def half(q):
        h = []
        for x in q:
            while len(h) > 1 and (h[-1][0] - h[-2][0]) * (x[1] - h[-2][1]) <= (h[-1][1] - h[-2][1]) * (x[0] - h[-2][0]):
                h.pop()
            h.append(x)
        return h[:-1]

    return half(points) + half(points[::-1])


def shapes():
    """From back to front: ("oval", x, y, a, b, color) or ("form", points, color)."""
    out = []
    for grow, color in ((EDGE, DARK), (0, LIGHT)):
        out += [("oval", s * EAR[0], EAR[1], EAR[2] + grow, EAR[2] + grow, color) for s in (-1, 1)]
        face = [oval(y, a + grow, b + grow) for y, a, b in (SKULL, SNOUT)]
        out.append(("form", around(face[0] + face[1]), color))
    for s in (-1, 1):
        out.append(("oval", s * EAR[0], EAR[1], 0.125, 0.125, DARK))
        # A little over the middle, so that no gap shows between the halves.
        out.append(("form", [(s * (x if x else -0.01), y) for x, y in MASK], DARK))
        out.append(("oval", s * 0.42, -0.07, 0.165, 0.165, EYE))
    return out + [("oval", 0, 0.72, 0.17, 0.125, DARK)]


def picture(n):
    k = 8 * n if n < 128 else 4 * n
    im = Image.new("RGBA", (k, k), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    at = lambda v: (v + 1.05) / 2.1 * k
    for kind, *s in shapes():
        if kind == "oval":
            x, y, a, b, color = s
            d.ellipse([at(x - a), at(y - b), at(x + a), at(y + b)], fill=color)
        else:
            d.polygon([(at(x), at(y)) for x, y in s[0]], fill=s[1])
    return im.resize((n, n), Image.LANCZOS)


def main():
    svg = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="-1.05 -1.05 2.1 2.1">'
    for kind, *s in shapes():
        if kind == "oval":
            x, y, a, b, color = s
            svg += f'<ellipse cx="{x:g}" cy="{y:g}" rx="{a:g}" ry="{b:g}" fill="{color}"/>'
        else:
            svg += f'<path d="M{" L".join(f"{x:.3f} {y:.3f}" for x, y in s[0])}Z" fill="{s[1]}"/>'
    (ROOT / "web/icon.svg").write_text(svg + "</svg>\n", encoding="utf-8", newline="\n")
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    images = [picture(n) for n in sizes]
    images[-1].save(ROOT / "crates/app/assets/polecat.ico", sizes=[(n, n) for n in sizes], append_images=images[:-1])
    picture(128).save(ROOT / "crates/app/assets/icon.png", optimize=True)


main()
