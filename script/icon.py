#!/usr/bin/env python3
"""Render QStar's app icon: a Q with a sparkle tail, set in a block of clear glass.

    python3 script/icon.py            -> assets/icon.png + assets/AppIcon.icns

The block fills the icon edge to edge (macOS masks it to the icon shape).
Its middle is flat, so the mark reads crisp and black; toward the rim the
glass rounds over, bending the view inward, and each wavelength bends a
little differently, so the mark smears into spectral fringes at the edge.

Needs numpy and Pillow; `iconutil` (macOS) builds the .icns.
"""
import os
import subprocess
import sys
import tempfile

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

SS = 2048          # render size; downsampled to 1024 for smooth edges
OUT = 1024

y, x = np.mgrid[0:SS, 0:SS].astype(np.float32)
U = (x / SS) * 2 - 1           # -1 .. 1, left to right
V = 1 - (y / SS) * 2           # -1 .. 1, bottom to top
px = 2.0 / SS


def smooth(e0, e1, t):
    t = np.clip((t - e0) / (e1 - e0), 0, 1)
    return t * t * (3 - 2 * t)


def cover(sd):
    """Signed distance (negative inside) -> antialiased ink coverage."""
    return np.clip(0.5 - sd / (px * 1.2), 0, 1)


# ------------------------------------------------------------ the mark
# QStar: a bold ring makes the Q, and a four-point sparkle sitting on its
# lower right is the Q's tail. A small sparkle keeps it company. The tips
# reach into the glass rim and smear. Drawn once as an ink map (1 = black),
# then looked up through the glass.
def sparkle(cx, cy, w, h, turn=0.0, n=0.60):
    """Coverage of a 4-point star |x/w|^n + |y/h|^n <= 1 (n < 1 curves the
    sides in), rasterised from its outline at twice the size."""
    t = np.linspace(0, 2 * np.pi, 2000, endpoint=False)
    c, s_ = np.cos(t), np.sin(t)
    lx = w * np.sign(c) * np.abs(c) ** (2 / n)
    ly = h * np.sign(s_) * np.abs(s_) ** (2 / n)
    x_ = cx + lx * np.cos(turn) - ly * np.sin(turn)
    y_ = cy + lx * np.sin(turn) + ly * np.cos(turn)
    big = SS * 2
    pts = list(zip(((x_ + 1) / 2 * big).tolist(), ((1 - y_) / 2 * big).tolist()))
    im = Image.new('L', (big, big), 0)
    ImageDraw.Draw(im).polygon(pts, fill=255)
    return np.asarray(im.resize((SS, SS), Image.LANCZOS), np.float32) / 255


def grow(mask, by):
    """Dilate a coverage mask by about `by` (U/V units), with rounded corners."""
    r = by / px
    im = Image.fromarray((mask * 255).astype(np.uint8)).filter(ImageFilter.GaussianBlur(r / 2))
    return smooth(0.02, 0.10, np.asarray(im, np.float32) / 255)


Q_C = np.array([-0.12, 0.12])          # ring centre
Q_R, Q_W = 0.49, 0.11                  # ring mid radius, half-width
GAP = 0.045                            # white gap where the sparkle crosses the ring
tail_at = Q_C + 0.74 * np.array([np.cos(np.deg2rad(-45)), np.sin(np.deg2rad(-45))])

ring_sd = np.abs(np.hypot(U - Q_C[0], V - Q_C[1]) - Q_R) - Q_W
# turned 45 degrees and long along the diagonal: one tip pierces the ring,
# the other runs out into the corner
star = sparkle(tail_at[0], tail_at[1], 0.27, 0.58, np.deg2rad(45))
small = sparkle(0.56, 0.58, 0.14, 0.14)

ink = cover(ring_sd) * (1 - grow(star, GAP))             # ring, cut around the sparkle
ink = np.maximum(ink, star)
ink = np.maximum(ink, small)
ink = ink.astype(np.float32)


def sample(img, u, v):
    """Bilinear lookup of `img` at U/V coordinates (clamped at the border)."""
    fx = np.clip((u + 1) / 2 * SS - 0.5, 0, SS - 1.001)
    fy = np.clip((1 - v) / 2 * SS - 0.5, 0, SS - 1.001)
    x0, y0 = fx.astype(np.int32), fy.astype(np.int32)
    ax, ay = fx - x0, fy - y0
    a, b = img[y0, x0], img[y0, x0 + 1]
    c, d = img[y0 + 1, x0], img[y0 + 1, x0 + 1]
    return (a + (b - a) * ax) * (1 - ay) + (c + (d - c) * ax) * ay


# ------------------------------------------------------------ the glass
# Rounded square the size of the canvas, with the macOS icon's corner.
R = 0.45
qx, qy = np.abs(U) - (1 - R), np.abs(V) - (1 - R)
outside = np.hypot(np.maximum(qx, 0), np.maximum(qy, 0)) + np.minimum(np.maximum(qx, qy), 0) - R
depth = -outside                                  # distance in from the edge
# inward direction (minus the gradient of `outside`)
corner = (qx > 0) & (qy > 0)
nrm = np.maximum(np.hypot(qx, qy), 1e-6)
gx = np.where(corner, qx / nrm, (qx > qy) * 1.0) * np.sign(U)
gy = np.where(corner, qy / nrm, (qy >= qx) * 1.0) * np.sign(V)
gx, gy = -gx, -gy

BEVEL = 0.32                                      # width of the rounded rim
s = np.clip(1 - depth / BEVEL, 0, 1)              # 0 in the flat middle .. 1 at the edge
# How far inward the glass looks. Growing almost as fast as the distance to
# the edge shrinks, so whatever sits where the rim starts is stretched out
# across it.
slope = BEVEL * 0.85 * s ** 1.4
swirl = 0.35 * s ** 2                             # curl the smear a little
ox = gx * np.cos(swirl) - gy * np.sin(swirl)
oy = gx * np.sin(swirl) + gy * np.cos(swirl)

STRENGTH = 1.0
SPREAD = 0.12                                     # radial: violet looks a little deeper
SIDEWAYS = 0.55                                   # and splits sideways along the rim
N = 16


STOPS = np.array([[1.0, 0.08, 0.20], [0.95, 0.0, 0.70], [0.20, 0.15, 1.0], [0.0, 0.55, 1.0], [0.0, 0.80, 1.0]], np.float32)


def spectrum(t):
    """Red -> magenta -> blue -> cyan: the fringe colours of thick glass."""
    f = t * (len(STOPS) - 1)
    i = min(int(f), len(STOPS) - 2)
    return STOPS[i] + (STOPS[i + 1] - STOPS[i]) * (f - i)


# the rim also blurs what it bends
soft = np.asarray(Image.fromarray((ink * 255).astype(np.uint8)).filter(ImageFilter.GaussianBlur(10)), np.float32) / 255
blend = smooth(0.15, 0.9, s)

img = np.zeros((SS, SS, 3), np.float32)
weights = np.zeros(3, np.float32)
for i in range(N):
    tt = i / (N - 1)
    kk = STRENGTH * (1 + SPREAD * (tt - 0.5) * 2) * slope
    side = SIDEWAYS * (tt - 0.5) * 2 * slope
    su, sv = U + ox * kk - oy * side, V + oy * kk + ox * side
    seen = 1 - (sample(ink, su, sv) * (1 - blend) + sample(soft, su, sv) * blend)   # light through the glass
    col = spectrum(tt)
    img += seen[..., None] * col[None, None]
    weights += col
img /= weights[None, None]

# push the fringes toward the saturated look of real dispersion
grey = img.mean(-1, keepdims=True)
img = np.clip(grey + (img - grey) * (1.0 + 2.6 * s[..., None]), 0, 1)

# paper behind the glass: a soft, cool white
paper = 0.975 - 0.035 * (1 - (V + 1) / 2)
img *= paper[..., None]

# glass body: a whisper of grey-blue in the rim
rim_tint = smooth(0.35, 1.0, s) * (0.10 - 0.05 * (V + 1) / 2)
img = img * (1 - rim_tint[..., None]) + rim_tint[..., None] * np.array([0.55, 0.62, 0.70], np.float32)

# edge highlights: a bright inner line, a darker hairline at the very edge
hl = np.exp(-((depth - 0.018) / 0.007) ** 2) * (0.55 + 0.45 * smooth(-0.6, 0.8, V - U * 0.3))
img = img + (1 - img) * hl[..., None] * 0.85
edge = np.exp(-((depth - 0.004) / 0.004) ** 2)
img *= (1 - 0.18 * edge)[..., None]
# soft reflection across the upper glass
refl = smooth(0.15, 0.95, V - 0.25 * U) * smooth(1.0, 0.6, s) * 0.06
img = img + (1 - img) * refl[..., None]

img = np.clip(img, 0, 1)
img += (np.random.default_rng(1).random((SS, SS, 1)).astype(np.float32) - 0.5) / 255
rgb = Image.fromarray((np.clip(img, 0, 1) * 255 + 0.5).astype(np.uint8))
full = rgb.resize((OUT, OUT), Image.LANCZOS)

root = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'assets')
out_png = sys.argv[1] if len(sys.argv) > 1 else os.path.join(root, 'icon.png')

# icon.png (README, Dock icon for a bare `cargo run` binary): nothing masks
# it there, so cut the rounded shape here.
mask = Image.fromarray((np.clip(0.5 - outside / (px * 1.5), 0, 1) * 255).astype(np.uint8)).resize((OUT, OUT), Image.LANCZOS)
masked = full.convert('RGBA')
masked.putalpha(mask)
masked.resize((512, 512), Image.LANCZOS).save(out_png, optimize=True)
if '--keep-full' in sys.argv:
    full.save(os.path.splitext(out_png)[0] + '-full.png')

if len(sys.argv) <= 1:
    # AppIcon.icns: full-bleed squares; macOS applies its own icon mask.
    with tempfile.TemporaryDirectory() as tmp:
        iconset = os.path.join(tmp, 'AppIcon.iconset')
        os.mkdir(iconset)
        for base in (16, 32, 128, 256, 512):
            for scale in (1, 2):
                n = base * scale
                name = f'icon_{base}x{base}' + ('@2x' if scale == 2 else '') + '.png'
                full.resize((n, n), Image.LANCZOS).save(os.path.join(iconset, name))
        subprocess.run(['iconutil', '-c', 'icns', iconset, '-o', os.path.join(root, 'AppIcon.icns')], check=True)
    print('wrote assets/icon.png and assets/AppIcon.icns')
