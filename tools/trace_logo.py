# SPDX-License-Identifier: GPL-3.0-or-later
# Trace the Hematite logo artwork (a flat-shaded raster on black) into
# docs/images/logo.svg plus PNGs, and the GUI assets (tintable mask + icon).
#
# Usage: python3 tools/trace_logo.py <artwork.png> <out-dir> [max-filter 3] [threshold 110] [blur 1.5]
# Then copy: logo.svg, logo-512.png, logo-128.png -> docs/images/;
#            logo-mask-256.png -> crates/hematite-gui/assets/logo-mask.png;
#            logo-icon-256.png -> crates/hematite-gui/assets/logo-icon.png.
# Needs Pillow. Pieces must be separated by dark gaps.
# Trace the Hematite logo raster into a smooth SVG and build app assets.
import sys, math
from PIL import Image
RADIUS_SIZE = int(sys.argv[3]) if len(sys.argv) > 3 else 41
THRESH = float(sys.argv[4]) if len(sys.argv) > 4 else 110.0
BLUR = float(sys.argv[5]) if len(sys.argv) > 5 else 2.5

src, outdir = sys.argv[1], sys.argv[2]
im = Image.open(src).convert("RGB")
W, H = im.size
px = im.load()
from PIL import ImageFilter
red = im.getchannel("R").filter(ImageFilter.GaussianBlur(BLUR))
local = red.filter(ImageFilter.MaxFilter(RADIUS_SIZE))
rp, lp = red.load(), local.load()
# Brightness relative to the local maximum: shadow bands between pieces are
# dark *relative to their neighbours*, while the dark lower half of the
# sphere is dark everywhere around it. Pure black stays 0 either way.
R = [[(rp[x, y] * 255.0 / max(lp[x, y], 40)) if rp[x, y] > 10 else 0.0 for x in range(W)] for y in range(H)]

T = THRESH
# Padded scalar field so every contour closes.
def f(x, y):
    if x < 0 or y < 0 or x >= W or y >= H:
        return 0.0
    return R[y][x]

# Marching squares on pixel centres; edge ids make loops join exactly.
segs = {}
def add(a, b):
    segs.setdefault(a, []).append(b)
    segs.setdefault(b, []).append(a)

def point(eid):
    kind, x, y = eid
    if kind == 'h':
        a, b = f(x, y), f(x + 1, y)
        t = (T - a) / (b - a)
        return (x + t, y)
    a, b = f(x, y), f(x, y + 1)
    t = (T - a) / (b - a)
    return (x, y + t)

for y in range(-1, H):
    for x in range(-1, W):
        c0 = f(x, y) > T; c1 = f(x + 1, y) > T
        c2 = f(x + 1, y + 1) > T; c3 = f(x, y + 1) > T
        idx = c0 | (c1 << 1) | (c2 << 2) | (c3 << 3)
        if idx in (0, 15):
            continue
        top = ('h', x, y); right = ('v', x + 1, y); bottom = ('h', x, y + 1); left = ('v', x, y)
        table = {1: [(left, top)], 2: [(top, right)], 3: [(left, right)], 4: [(right, bottom)],
                 5: [(left, top), (right, bottom)], 6: [(top, bottom)], 7: [(left, bottom)],
                 8: [(bottom, left)], 9: [(top, bottom)], 10: [(top, right), (bottom, left)],
                 11: [(right, bottom)], 12: [(right, left)], 13: [(top, right)], 14: [(left, top)]}
        for a, b in table[idx]:
            add(a, b)

loops = []
seen = set()
for start in segs:
    if start in seen:
        continue
    loop = [start]; seen.add(start); prev = None; cur = start
    while True:
        nxt = [n for n in segs[cur] if n != prev and n not in seen]
        if not nxt:
            break
        prev, cur = cur, nxt[0]
        seen.add(cur); loop.append(cur)
    if len(loop) > 8:
        loops.append([point(e) for e in loop])

def area(p):
    return 0.5 * sum(p[i][0] * p[i - 1][1] - p[i - 1][0] * p[i][1] for i in range(len(p)))

def rdp(pts, eps):
    if len(pts) < 3:
        return pts
    (x1, y1), (x2, y2) = pts[0], pts[-1]
    dx, dy = x2 - x1, y2 - y1
    norm = math.hypot(dx, dy) or 1e-9
    best, idx = 0, 0
    for i in range(1, len(pts) - 1):
        d = abs(dy * pts[i][0] - dx * pts[i][1] + x2 * y1 - y2 * x1) / norm
        if d > best:
            best, idx = d, i
    if best > eps:
        return rdp(pts[: idx + 1], eps)[:-1] + rdp(pts[idx:], eps)
    return [pts[0], pts[-1]]

def simplify_closed(p, eps):
    far = max(range(len(p)), key=lambda i: (p[i][0] - p[0][0]) ** 2 + (p[i][1] - p[0][1]) ** 2)
    a = rdp(p[: far + 1], eps)
    b = rdp(p[far:] + [p[0]], eps)
    return a[:-1] + b[:-1]

loops = [l for l in loops if abs(area(l)) > 800]
loops = [simplify_closed(l, 1.1) for l in loops]

xs = [x for l in loops for x, _ in l]; ys = [y for l in loops for _, y in l]
minx, maxx, miny, maxy = min(xs), max(xs), min(ys), max(ys)
side = max(maxx - minx, maxy - miny) * 1.04
cx, cy = (minx + maxx) / 2, (miny + maxy) / 2
ox, oy = cx - side / 2, cy - side / 2
S = 512.0 / side
def tr(p):
    return ((p[0] - ox) * S, (p[1] - oy) * S)

def bezier_path(p):
    p = [tr(q) for q in p]
    n = len(p)
    d = [f"M{p[0][0]:.2f},{p[0][1]:.2f}"]
    for i in range(n):
        p0, p1, p2, p3 = p[i - 1], p[i], p[(i + 1) % n], p[(i + 2) % n]
        c1 = (p1[0] + (p2[0] - p0[0]) / 6, p1[1] + (p2[1] - p0[1]) / 6)
        c2 = (p2[0] - (p3[0] - p1[0]) / 6, p2[1] - (p3[1] - p1[1]) / 6)
        d.append(f"C{c1[0]:.2f},{c1[1]:.2f} {c2[0]:.2f},{c2[1]:.2f} {p2[0]:.2f},{p2[1]:.2f}")
    d.append("Z")
    return "".join(d)

def inside(pt, poly):
    x, y = pt; c = False; n = len(poly)
    for i in range(n):
        (x1, y1), (x2, y2) = poly[i], poly[i - 1]
        if (y1 > y) != (y2 > y) and x < (x2 - x1) * (y - y1) / (y2 - y1) + x1:
            c = not c
    return c

# Outer loops contain no other loop's first point... classify by nesting depth.
depth = [sum(inside(l[0], o) for j, o in enumerate(loops) if j != i) for i, l in enumerate(loops)]
outers = [i for i, d in enumerate(depth) if d % 2 == 0]
groups = {i: [i] for i in outers}
for i, d in enumerate(depth):
    if d % 2 == 1:
        parent = min((o for o in outers if inside(loops[i][0], loops[o])), key=lambda o: abs(area(loops[o])))
        groups[parent].append(i)

def shade(group):
    """Fit brightness = a*x + b*y + c over the piece's pixels; return gradient line and stops."""
    poly = loops[group[0]]
    holes = [loops[h] for h in group[1:]]
    xs_ = [p[0] for p in poly]; ys_ = [p[1] for p in poly]
    samples = []
    for y in range(int(min(ys_)), int(max(ys_)) + 1, 4):
        for x in range(int(min(xs_)), int(max(xs_)) + 1, 4):
            if inside((x, y), poly) and not any(inside((x, y), h) for h in holes):
                r, g, b = px[x, y]
                if r > 25:
                    samples.append((x, y, r, g, b))
    n = len(samples)
    mx = sum(s_[0] for s_ in samples) / n; my = sum(s_[1] for s_ in samples) / n; mr = sum(s_[2] for s_ in samples) / n
    sxx = sum((s_[0] - mx) ** 2 for s_ in samples); syy = sum((s_[1] - my) ** 2 for s_ in samples)
    sxy = sum((s_[0] - mx) * (s_[1] - my) for s_ in samples)
    sxr = sum((s_[0] - mx) * (s_[2] - mr) for s_ in samples); syr = sum((s_[1] - my) * (s_[2] - mr) for s_ in samples)
    det = sxx * syy - sxy * sxy or 1.0
    a = (sxr * syy - syr * sxy) / det; b = (syr * sxx - sxr * sxy) / det
    norm = math.hypot(a, b) or 1.0
    ux, uy = -a / norm, -b / norm  # direction from bright to dark
    proj = [(s_[0] - mx) * ux + (s_[1] - my) * uy for s_ in samples]
    lo, hi = min(proj), max(proj)
    bins = [[0, 0, 0, 0] for _ in range(8)]
    for s_, t in zip(samples, proj):
        k = min(7, int((t - lo) / (hi - lo + 1e-9) * 8))
        bins[k][0] += s_[2]; bins[k][1] += s_[3]; bins[k][2] += s_[4]; bins[k][3] += 1
    stops = [((k + 0.5) / 8, "#%02x%02x%02x" % (r // c, g // c, b_ // c)) for k, (r, g, b_, c) in enumerate(bins) if c]
    p1 = tr((mx + ux * lo, my + uy * lo)); p2 = tr((mx + ux * hi, my + uy * hi))
    return p1, p2, stops

defs = []
paths = []
for gi, (outer, members) in enumerate(sorted(groups.items(), key=lambda kv: -abs(area(loops[kv[0]])))):
    p1, p2, stops = shade(members)
    stop_xml = "".join(f'<stop offset="{o:.3f}" stop-color="{c}"/>' for o, c in stops)
    defs.append(f'    <linearGradient id="shade{gi}" gradientUnits="userSpaceOnUse" x1="{p1[0]:.1f}" y1="{p1[1]:.1f}" x2="{p2[0]:.1f}" y2="{p2[1]:.1f}">{stop_xml}</linearGradient>')
    d = " ".join(bezier_path(loops[i]) for i in members)
    paths.append(f'  <path fill="url(#shade{gi})" fill-rule="evenodd" d="{d}"/>')

svg = f'''<?xml version="1.0" encoding="UTF-8"?>
<!-- Hematite logo. Part of the Hematite project, GPL-3.0-or-later. -->
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512" width="512" height="512">
  <title>Hematite</title>
  <defs>
{chr(10).join(defs)}
  </defs>
{chr(10).join(paths)}
</svg>
'''
open(f"{outdir}/logo.svg", "w").write(svg)
print("loops", len(loops), "groups", len(groups), "points", sum(len(l) for l in loops), "svg bytes", len(svg))

# App assets, cropped to the same square as the SVG.
box = (int(ox), int(oy), int(ox + side), int(oy + side))
crop = im.crop(box)
cw, ch = crop.size
cp = crop.load()
rmax = 235.0
mask = Image.new("RGBA", crop.size); mp = mask.load()
icon = Image.new("RGBA", crop.size); ip = icon.load()
for y in range(ch):
    for x in range(cw):
        r, g, b = cp[x, y]
        a = max(0.0, min(1.0, (r - 6) / 22.0))
        lum = max(0, min(255, int(r / rmax * 255)))
        mp[x, y] = (lum, lum, lum, int(a * 255))
        ip[x, y] = (r, g, b, int(a * 255))
mask.resize((256, 256), Image.LANCZOS).save(f"{outdir}/logo-mask-256.png")
icon.resize((256, 256), Image.LANCZOS).save(f"{outdir}/logo-icon-256.png")
icon.resize((512, 512), Image.LANCZOS).save(f"{outdir}/logo-512.png")
icon.resize((128, 128), Image.LANCZOS).save(f"{outdir}/logo-128.png")
print("assets written")
