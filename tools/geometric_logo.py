# SPDX-License-Identifier: GPL-3.0-or-later
# Rebuild the Hematite logo as clean geometry from its raster artwork.
#
# The logo is a circle split into four pieces by an "H"-shaped gap: a top and
# bottom lobe and a left and right side piece. This script traces the
# artwork, then:
#   - fits an exact circle to the outer edge;
#   - extracts the two gap curves (the side pieces' inner edge and the
#     lobes' outline), averages each over its four mirrored occurrences, and
#     mirrors the result so the H is perfectly symmetric;
#   - samples each piece's vertical shading from the artwork.
# Output: an SVG built from circle arcs and smooth symmetric curves.
#
# Usage: python3 tools/geometric_logo.py <artwork.png> <out.svg>
# Needs Pillow.

import math
import sys

from PIL import Image, ImageFilter

src, out = sys.argv[1], sys.argv[2]
im = Image.open(src).convert("RGB")
W, H = im.size
px = im.load()
red = im.getchannel("R").filter(ImageFilter.GaussianBlur(1.5)).load()
T = 30.0


def f(x, y):
    if x < 0 or y < 0 or x >= W or y >= H:
        return 0.0
    return float(red[x, y])


# ------------------------------------------------------------------ trace (marching squares)

segs = {}


def add(a, b):
    segs.setdefault(a, []).append(b)
    segs.setdefault(b, []).append(a)


def point(eid):
    kind, x, y = eid
    if kind == "h":
        a, b = f(x, y), f(x + 1, y)
        return (x + (T - a) / (b - a), y)
    a, b = f(x, y), f(x, y + 1)
    return (x, y + (T - a) / (b - a))


CASES = {1: [(3, 0)], 2: [(0, 1)], 3: [(3, 1)], 4: [(1, 2)], 5: [(3, 0), (1, 2)], 6: [(0, 2)], 7: [(3, 2)],
         8: [(2, 3)], 9: [(0, 2)], 10: [(0, 1), (2, 3)], 11: [(1, 2)], 12: [(1, 3)], 13: [(0, 1)], 14: [(3, 0)]}
for y in range(-1, H):
    for x in range(-1, W):
        idx = (f(x, y) > T) | ((f(x + 1, y) > T) << 1) | ((f(x + 1, y + 1) > T) << 2) | ((f(x, y + 1) > T) << 3)
        if idx in (0, 15):
            continue
        edges = [("h", x, y), ("v", x + 1, y), ("h", x, y + 1), ("v", x, y)]
        for a, b in CASES[idx]:
            add(edges[a], edges[b])

loops, seen = [], set()
for start in segs:
    if start in seen:
        continue
    loop, prev, cur = [start], None, start
    seen.add(start)
    while True:
        nxt = [n for n in segs[cur] if n != prev and n not in seen]
        if not nxt:
            break
        prev, cur = cur, nxt[0]
        seen.add(cur)
        loop.append(cur)
    if len(loop) > 200:
        loops.append([point(e) for e in loop])
assert len(loops) == 4, f"expected 4 pieces, traced {len(loops)}"

# ------------------------------------------------------------------ circle fit (Kasa least squares on the rim)

allpts = [p for l in loops for p in l]
cx0 = sum(p[0] for p in allpts) / len(allpts)
cy0 = sum(p[1] for p in allpts) / len(allpts)
rmax = max(math.hypot(p[0] - cx0, p[1] - cy0) for p in allpts)
rim = [p for p in allpts if math.hypot(p[0] - cx0, p[1] - cy0) > 0.93 * rmax]


def solve3(m, v):
    # Cramer's rule for a 3x3 system.
    def det(a):
        return (a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1]) - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
                + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0]))
    d = det(m)
    res = []
    for i in range(3):
        mi = [row[:] for row in m]
        for r in range(3):
            mi[r][i] = v[r]
        res.append(det(mi) / d)
    return res


sxx = sum(x * x for x, _ in rim); syy = sum(y * y for _, y in rim); sxy = sum(x * y for x, y in rim)
sx = sum(x for x, _ in rim); sy = sum(y for _, y in rim); n = len(rim)
sz = [x * x + y * y for x, y in rim]
a_, b_, c_ = solve3([[sxx, sxy, sx], [sxy, syy, sy], [sx, sy, n]],
                    [sum(z * x for z, (x, _) in zip(sz, rim)), sum(z * y for z, (_, y) in zip(sz, rim)), sum(sz)])
CX, CY = a_ / 2, b_ / 2
R = math.sqrt(c_ + CX * CX + CY * CY)
print(f"circle centre ({CX:.1f}, {CY:.1f}) radius {R:.1f}")

# ------------------------------------------------------------------ pieces and their gap edges


def centroid(l):
    return sum(p[0] for p in l) / len(l), sum(p[1] for p in l) / len(l)


pieces = {}
for l in loops:
    mx, my = centroid(l)
    dx, dy = mx - CX, my - CY
    name = ("top" if dy < 0 else "bottom") if abs(dy) > abs(dx) else ("left" if dx < 0 else "right")
    pieces[name] = l
assert set(pieces) == {"top", "bottom", "left", "right"}, pieces.keys()


def gap_chain(l):
    """The part of a piece's outline that isn't on the rim: the longest run of off-rim points."""
    off = [math.hypot(p[0] - CX, p[1] - CY) < R - 4 for p in l]
    start = next(i for i in range(len(l)) if not off[i])  # rotate to begin on the rim
    rot = l[start:] + l[:start]
    offr = off[start:] + off[:start]
    best, cur = (0, 0), None
    for i, o in enumerate(offr + [False]):
        if o and cur is None:
            cur = i
        elif not o and cur is not None:
            if i - cur > best[1] - best[0]:
                best = (cur, i)
            cur = None
    return rot[best[0]:best[1]]


def to_local(p):
    return (p[0] - CX) / R, (p[1] - CY) / R  # unit circle coordinates


def resample(chain, n=120):
    d = [0.0]
    for i in range(1, len(chain)):
        d.append(d[-1] + math.dist(chain[i], chain[i - 1]))
    total = d[-1]
    outp, j = [], 0
    for k in range(n):
        t = total * k / (n - 1)
        while j < len(d) - 2 and d[j + 1] < t:
            j += 1
        u = (t - d[j]) / ((d[j + 1] - d[j]) or 1)
        outp.append((chain[j][0] + (chain[j + 1][0] - chain[j][0]) * u, chain[j][1] + (chain[j + 1][1] - chain[j][1]) * u))
    return outp


def half(chain, axis):
    """Split a symmetric chain at its middle (axis 'y': split where y crosses 0;
    'x': where x crosses 0) and return the half starting at the rim, ending at the axis."""
    c = [to_local(p) for p in chain]
    k = 1 if axis == "y" else 0
    mid = min(range(len(c)), key=lambda i: abs(c[i][k]) + (0 if 0.2 < i / len(c) < 0.8 else 10))
    a, b = c[: mid + 1], c[mid:][::-1]
    return a, b


def fold(p, fx, fy):
    return (p[0] * fx, p[1] * fy)


def average(halves):
    rs = [resample(h) for h in halves]
    return [(sum(r[i][0] for r in rs) / len(rs), sum(r[i][1] for r in rs) / len(rs)) for i in range(len(rs[0]))]


# Side pieces' inner edge: fold into the upper-left quadrant (x<0, y<0).
side_halves = []
for name, fx in (("left", 1), ("right", -1)):
    a, b = half(gap_chain(pieces[name]), "y")
    for h in (a, b):
        fy = -1 if sum(p[1] for p in h) > 0 else 1
        side_halves.append([fold(p, fx, fy) for p in h])
side = average(side_halves)

# Lobes' outline: fold into the upper-left quadrant too.
lobe_halves = []
for name, fy in (("top", 1), ("bottom", -1)):
    a, b = half(gap_chain(pieces[name]), "x")
    for h in (a, b):
        fx = -1 if sum(p[0] for p in h) > 0 else 1
        lobe_halves.append([fold(p, fx, fy) for p in h])
lobe = average(lobe_halves)


def snap(curve, axis):
    """Make the curve meet the rim cleanly and end on the symmetry axis.

    Points within a few pixels of the rim are unreliable (the rim and the gap
    blur together), so drop them and extend the curve along its last good
    direction until it meets the circle exactly."""
    while len(curve) > 3 and math.hypot(*curve[0]) > 0.95:
        curve = curve[1:]
    (x0, y0), (x1, y1) = curve[1], curve[0]
    dx, dy = x1 - x0, y1 - y0
    # Solve |p0 + t*d| = 1 for t > 0.
    a, b, c = dx * dx + dy * dy, 2 * (x0 * dx + y0 * dy), x0 * x0 + y0 * y0 - 1
    t = (-b + math.sqrt(max(0.0, b * b - 4 * a * c))) / (2 * a)
    curve[0] = (x0 + dx * t, y0 + dy * t)
    x, y = curve[-1]
    curve[-1] = (x, 0.0) if axis == "y" else (0.0, y)
    return curve


side = snap(side, "y")
lobe = snap(lobe, "x")


def rdp(pts, eps):
    if len(pts) < 3:
        return pts
    (x1, y1), (x2, y2) = pts[0], pts[-1]
    dx, dy = x2 - x1, y2 - y1
    norm = math.hypot(dx, dy) or 1e-9
    best, idx = 0.0, 0
    for i in range(1, len(pts) - 1):
        d = abs(dy * pts[i][0] - dx * pts[i][1] + x2 * y1 - y2 * x1) / norm
        if d > best:
            best, idx = d, i
    if best > eps:
        return rdp(pts[: idx + 1], eps)[:-1] + rdp(pts[idx:], eps)
    return [pts[0], pts[-1]]


EPS = float(sys.argv[3]) if len(sys.argv) > 3 else 0.0012
side = rdp(side, EPS)
lobe = rdp(lobe, EPS)
print(f"side curve {len(side)} points, lobe curve {len(lobe)} points")

# ------------------------------------------------------------------ SVG geometry (viewBox 512, centre 256)

S = 512.0
SC = 240.0  # circle radius in the viewBox
O = S / 2


def P(p):
    return (O + p[0] * SC, O + p[1] * SC)


def smooth_open(pts, start_tangent=None):
    """Cubic Béziers through pts (Catmull-Rom), returned as 'C ...' segments."""
    out_ = []
    n_ = len(pts)
    for i in range(n_ - 1):
        p0 = pts[i - 1] if i > 0 else (2 * pts[0][0] - pts[1][0], 2 * pts[0][1] - pts[1][1])
        p1, p2 = pts[i], pts[i + 1]
        p3 = pts[i + 2] if i + 2 < n_ else (2 * pts[-1][0] - pts[-2][0], 2 * pts[-1][1] - pts[-2][1])
        c1 = (p1[0] + (p2[0] - p0[0]) / 6, p1[1] + (p2[1] - p0[1]) / 6)
        c2 = (p2[0] - (p3[0] - p1[0]) / 6, p2[1] - (p3[1] - p1[1]) / 6)
        out_.append(f"C{c1[0]:.2f},{c1[1]:.2f} {c2[0]:.2f},{c2[1]:.2f} {p2[0]:.2f},{p2[1]:.2f}")
    return " ".join(out_)


def mirrored_curve(halfpts, axis):
    """Full symmetric curve: the half from the rim to the axis, then its mirror back to the rim.
    Mirroring the points around the axis point makes the tangent there perpendicular."""
    if axis == "y":
        other = [(x, -y) for x, y in reversed(halfpts[:-1])]
    else:
        other = [(-x, y) for x, y in reversed(halfpts[:-1])]
    return halfpts + other


def arc_to(p_from, p_to, through):
    """SVG arc on the circle from p_from to p_to passing near direction `through`."""
    a0 = math.atan2(p_from[1], p_from[0])
    a1 = math.atan2(p_to[1], p_to[0])
    at = math.atan2(through[1], through[0])
    # Positive (screen-clockwise) sweep from a0 to a1:
    cw = (a1 - a0) % (2 * math.pi)
    t_cw = (at - a0) % (2 * math.pi)
    if t_cw < cw:
        sweep, span = 1, cw
    else:
        sweep, span = 0, 2 * math.pi - cw
    large = 1 if span > math.pi else 0
    q = P(p_to)
    return f"A{SC:.2f},{SC:.2f} 0 {large} {sweep} {q[0]:.2f},{q[1]:.2f}"


def piece_path(curve, through):
    pts = [P(p) for p in curve]
    d = f"M{pts[0][0]:.2f},{pts[0][1]:.2f} " + smooth_open(pts) + " " + arc_to(curve[-1], curve[0], through) + " Z"
    return d


side_full = mirrored_curve(side, "y")  # upper-left exit -> lower-left exit (left piece)
lobe_full = mirrored_curve(lobe, "x")  # upper-left exit -> upper-right exit (top lobe)

paths = {
    "left": piece_path(side_full, (-1, 0)),
    "right": piece_path([(-x, y) for x, y in side_full], (1, 0)),
    "top": piece_path(lobe_full, (0, -1)),
    "bottom": piece_path([(x, -y) for x, y in lobe_full], (0, 1)),
}

# ------------------------------------------------------------------ shading per piece (vertical gradients)


def inside(pt, poly):
    x, y = pt
    c = False
    for i in range(len(poly)):
        (x1, y1), (x2, y2) = poly[i], poly[i - 1]
        if (y1 > y) != (y2 > y) and x < (x2 - x1) * (y - y1) / (y2 - y1) + x1:
            c = not c
    return c


def stops_for(names, nbins=10):
    bins = [[0, 0, 0, 0] for _ in range(nbins)]
    for name in names:
        poly = pieces[name]
        ys = [p[1] for p in poly]
        xs = [p[0] for p in poly]
        y0, y1 = min(ys), max(ys)
        for y in range(int(y0), int(y1) + 1, 3):
            for x in range(int(min(xs)), int(max(xs)) + 1, 3):
                if inside((x, y), poly) and f(x, y) > 40:
                    r, g, b = px[x, y]
                    k = min(nbins - 1, int((y - y0) / (y1 - y0) * nbins))
                    bins[k][0] += r; bins[k][1] += g; bins[k][2] += b; bins[k][3] += 1
    return [((k + 0.5) / nbins, "#%02x%02x%02x" % (r // c, g // c, b // c)) for k, (r, g, b, c) in enumerate(bins) if c]


shades = {"side": stops_for(["left", "right"]), "top": stops_for(["top"]), "bottom": stops_for(["bottom"])}


def gradient(gid, stops):
    s = "".join(f'<stop offset="{o:.2f}" stop-color="{c}"/>' for o, c in stops)
    return f'    <linearGradient id="{gid}" x1="0" y1="0" x2="0" y2="1">{s}</linearGradient>'


svg = f'''<?xml version="1.0" encoding="UTF-8"?>
<!-- Hematite logo: a circle split into four pieces by a symmetric H.
     Generated by tools/geometric_logo.py. Part of the Hematite project, GPL-3.0-or-later. -->
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512" width="512" height="512">
  <title>Hematite</title>
  <defs>
{gradient("side", shades["side"])}
{gradient("top", shades["top"])}
{gradient("bottom", shades["bottom"])}
  </defs>
  <path fill="url(#top)" d="{paths["top"]}"/>
  <path fill="url(#bottom)" d="{paths["bottom"]}"/>
  <path fill="url(#side)" d="{paths["left"]}"/>
  <path fill="url(#side)" d="{paths["right"]}"/>
</svg>
'''
open(out, "w").write(svg)
print(f"wrote {out} ({len(svg)} bytes)")
