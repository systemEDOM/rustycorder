#!/usr/bin/env python3
"""Build the RustyCorder promo assets consumed by the Bloodshot film `rustycorder_promo`.

Outputs (PNG) into --out (normally <bloodshot>/repo/assets/rustycorder):
  backdrop.png        1920x1080  "Navy & Azure" capture-loop plate: ink -> midnight -> navy
                                 gradient, azure/sky glows, subtle grid, cropped echoes of the
                                 RustyCorder loop mark, viewfinder corner brackets and vignette.
  glow.png            1024x1024  soft azure bloom with alpha (drawn drifting in the film).
  logo_horizontal.png           official dark lockup (branding/logo-dark.svg) rasterised at 2x
                                 on a transparent background, trimmed to ink + 8 px.
  logo_vertical.png             official symbol (branding/logo-mark-dark.svg) stacked above the
                                 official wordmark (branding/wordmark-dark.svg), transparent,
                                 trimmed to ink + 8 px.
  card_record.png / card_region.png / card_editor.png / card_projects.png
                       1068x705   framed cards (1000x625 synthetic demo screenshot, 24 px radius,
                                 sky hairline, soft navy shadow) built from docs/assets/:
                                 home-recording.png, region-picker-selected.png,
                                 editor-trimmed.png, projects-light.png.

The lockups are real brand artwork, never retyped or recoloured: they are rasterised from the
official SVGs with headless Chrome/Edge (transparent background). Everything else is procedural.

Usage:
  python make_assets.py --out C:/path/to/bloodshot/repo/assets/rustycorder
      [--repo C:/path/to/rustycorder] [--browser C:/path/to/chrome.exe]
      [--skip-logos]        keep existing logo_*.png in --out instead of re-rasterising them
Requires Python 3 with Pillow and NumPy, and Chrome or Edge for the lockups.
"""
import argparse
import glob
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

# ── Brand tokens (branding/tokens.json, "Navy & Azure") ────────────────────────────────────────
INK = '#001B3F'
MIDNIGHT = '#00214D'
NAVY = '#003473'
SUPPORT = '#004FA5'
AZURE = '#5AA2FF'
SKY = '#8FBCFF'
RECORD = '#FF7A7A'


def hex_rgb(h):
    if isinstance(h, (tuple, list)):
        return np.array(h[:3], dtype=np.float32)
    h = h.lstrip('#')
    return np.array([int(h[i:i + 2], 16) for i in (0, 2, 4)], dtype=np.float32)


def smoothstep(e0, e1, x):
    t = np.clip((x - e0) / (e1 - e0), 0.0, 1.0)
    return t * t * (3.0 - 2.0 * t)


def mix(a, b, t):
    t = t[..., None] if isinstance(t, np.ndarray) and t.ndim == 2 else t
    return a * (1.0 - t) + b * t


# ── Backdrop ───────────────────────────────────────────────────────────────────────────────────
def loop_polylines(k, ox, oy):
    """Sample the official RustyCorder loop path (64-unit grid) at scale k, offset (ox, oy).

    Path: M33 12 H25.5 A13.5 13.5 0 0 0 12 25.5 V38.5 A13.5 13.5 0 0 0 25.5 52 H38.5
          A13.5 13.5 0 0 0 52 38.5 V31  (round caps/joins) and the record dot at (46, 18) r 7.2.
    Returns (points, dot_center, dot_radius) in pixel coordinates.
    """
    pts = [(33.0, 12.0), (25.5, 12.0)]
    for deg in np.linspace(270.0, 180.0, 18)[1:]:
        a = np.radians(deg)
        pts.append((25.5 + 13.5 * np.cos(a), 25.5 + 13.5 * np.sin(a)))
    pts += [(12.0, 25.5), (12.0, 38.5)]
    for deg in np.linspace(180.0, 90.0, 18)[1:]:
        a = np.radians(deg)
        pts.append((25.5 + 13.5 * np.cos(a), 38.5 + 13.5 * np.sin(a)))
    pts += [(25.5, 52.0), (38.5, 52.0)]
    for deg in np.linspace(90.0, 0.0, 18)[1:]:
        a = np.radians(deg)
        pts.append((38.5 + 13.5 * np.cos(a), 38.5 + 13.5 * np.sin(a)))
    pts += [(52.0, 38.5), (52.0, 31.0)]
    s = k / 64.0
    pix = [(ox + u * s, oy + v * s) for u, v in pts]
    dot_c = (ox + 46.0 * s, oy + 18.0 * s)
    dot_r = 7.2 * s
    return pix, dot_c, dot_r


def stroke_mask(W, H, polylines, width, ss=2, dots=None):
    """Antialiased coverage mask (float 0..1) for round-capped/joined polylines and dots."""
    big = Image.new('L', (W * ss, H * ss), 0)
    d = ImageDraw.Draw(big)
    r = width * ss * 0.5
    for pts in polylines:
        p2 = [(x * ss, y * ss) for x, y in pts]
        d.line(p2, fill=255, width=int(round(width * ss)), joint='curve')
        for (x, y) in (p2[0], p2[-1]):
            d.ellipse([x - r, y - r, x + r, y + r], fill=255)
    if dots:
        for (cx, cy, rad) in dots:
            d.ellipse([(cx - rad) * ss, (cy - rad) * ss, (cx + rad) * ss, (cy + rad) * ss], fill=255)
    return np.asarray(big.resize((W, H), Image.LANCZOS), dtype=np.float32) / 255.0


def composite(img, rgb, alpha):
    a = alpha[..., None]
    return img * (1.0 - a) + rgb * a


def make_backdrop(out_path, W=1920, H=1080, seed=20261226):
    yy, xx = np.mgrid[0:H, 0:W].astype(np.float32)
    # 1. Base gradient, blended in sRGB: ink -> midnight -> navy along a gentle diagonal.
    dx, dy = 0.80 * W, 0.90 * H
    t = np.clip((xx * dx + yy * dy) / (dx * dx + dy * dy), 0.0, 1.0)
    c0, c1, c2 = hex_rgb(INK), hex_rgb(MIDNIGHT), hex_rgb(NAVY)
    img = np.where((t < 0.52)[..., None],
                   mix(c0, c1, np.clip(t / 0.52, 0.0, 1.0)),
                   mix(c1, c2, np.clip((t - 0.52) / 0.48, 0.0, 1.0))).astype(np.float32)

    # 2. Soft glows: azure upper right, deep blue lower left, sky top left, azure lower right and
    #    a faint record-red whisper that ties the plate to the capture dot.
    glows = [
        # (cx, cy, r, rgb, peak alpha, falloff power)
        (1520.0, 140.0, 660.0, hex_rgb('#0061FF'), 0.52, 2.0),
        (130.0, 870.0, 700.0, hex_rgb(SUPPORT), 0.46, 2.0),
        (300.0, 90.0, 480.0, hex_rgb(SKY), 0.13, 2.3),
        (1690.0, 930.0, 430.0, hex_rgb(AZURE), 0.15, 2.3),
        (1250.0, 470.0, 330.0, hex_rgb(RECORD), 0.050, 2.2),
    ]
    for cx, cy, r, rgb, a0, p in glows:
        d = np.sqrt((xx - cx) ** 2 + (yy - cy) ** 2) / r
        a = a0 * np.clip(1.0 - d, 0.0, 1.0) ** p
        img = composite(img, rgb, a)

    # 3. Faint grid: 88 px cells, white 5.5 %, radial fade around the optical centre.
    cell, lw = 88.0, 1.6
    gx = np.abs(((xx + cell * 0.5) % cell) - cell * 0.5)
    gy = np.abs(((yy + cell * 0.5) % cell) - cell * 0.5)
    cov = np.maximum(np.clip((lw * 0.5 - gx) / 0.9 + 0.5, 0.0, 1.0),
                     np.clip((lw * 0.5 - gy) / 0.9 + 0.5, 0.0, 1.0))
    rr = np.sqrt(((xx / W - 0.5) / 0.62) ** 2 + ((yy / H - 0.46) / 0.62) ** 2)
    fade = np.where(rr < 0.62, 1.0 - 0.50 * (rr / 0.62), 0.50 * np.clip(1.0 - (rr - 0.62) / 0.40, 0.0, 1.0))
    ga = cov * fade * 0.055
    img = composite(img, np.float32(255.0), ga)

    # 4. Oversized capture-loop echoes of the RustyCorder mark (rounded frame loop with its open
    #    top-right corner and record dot), cropped by the plate edges. Original artwork geometry.
    echoes = [
        # (k, ox, oy, stroke_px, stroke_alpha, dot_alpha)  — hairline crops of the loop mark
        (1050.0, -430.0, -420.0, 2.6, 0.085, 0.0),    # top-left, cropped by both edges
        (1180.0, 1240.0, 250.0, 2.8, 0.085, 0.0),     # bottom-right, cropped; dot off-frame
        (150.0, 1684.0, 34.0, 4.8, 0.110, 0.190),     # small complete echo, top-right
    ]
    for k, ox, oy, sw, a_s, a_d in echoes:
        pts, (dcx, dcy), dr = loop_polylines(k, ox, oy)
        ms = stroke_mask(W, H, [pts], sw)
        md = stroke_mask(W, H, [], 0, dots=[(dcx, dcy, dr)])
        img = composite(img, hex_rgb(AZURE), md * a_d)
        img = composite(img, np.float32(255.0), ms * a_s)

    # 5. Viewfinder corner brackets: a quiet frame around every beat.
    inset, arm, th = 26.0, 40.0, 2.2
    polylines = []
    for (cx, cy, sx, sy) in [(inset, inset, 1, 1), (W - inset, inset, -1, 1),
                             (inset, H - inset, 1, -1), (W - inset, H - inset, -1, -1)]:
        polylines.append([(cx + sx * arm, cy), (cx, cy), (cx, cy + sy * arm)])
    mb = stroke_mask(W, H, polylines, th)
    img = composite(img, hex_rgb(SKY), mb * 0.34)

    # 6. Gentle vignette for depth and card contrast.
    rc = np.sqrt((xx - W * 0.5) ** 2 + (yy - H * 0.5) ** 2) / np.sqrt((W * 0.5) ** 2 + (H * 0.5) ** 2)
    img = img * (1.0 - 0.22 * smoothstep(0.60, 1.03, rc))[..., None]

    # 7. Fine dither so 8-bit gradients do not band.
    rng = np.random.default_rng(seed)
    img = img + rng.uniform(-0.5, 0.5, size=(H, W, 1)).astype(np.float32)
    out = np.clip(np.rint(img), 0, 255).astype(np.uint8)
    Image.fromarray(out, 'RGB').save(out_path, optimize=True)
    print('backdrop', out_path, out.shape)


def make_glow(out_path, size=1024):
    yy, xx = np.mgrid[0:size, 0:size].astype(np.float32)
    c = (size - 1) * 0.5
    d = np.sqrt((xx - c) ** 2 + (yy - c) ** 2) / c
    a = np.clip(1.0 - d, 0.0, 1.0) ** 2.3 * 0.55
    # Azure core drifting to sky at the rim.
    k = np.clip(d, 0.0, 1.0)[..., None]
    rgb = mix(np.array([90, 162, 255], dtype=np.float32), np.array([143, 188, 255], dtype=np.float32), k[..., 0])
    rgba = np.zeros((size, size, 4), dtype=np.uint8)
    rgba[..., :3] = np.clip(np.rint(rgb), 0, 255).astype(np.uint8)
    rgba[..., 3] = np.clip(np.rint(a * 255.0), 0, 255).astype(np.uint8)
    Image.fromarray(rgba, 'RGBA').save(out_path, optimize=True)
    print('glow', out_path)


# ── Cards ──────────────────────────────────────────────────────────────────────────────────────
def rounded_mask(w, h, radius, ss=4):
    big = Image.new('L', (w * ss, h * ss), 0)
    d = ImageDraw.Draw(big)
    d.rounded_rectangle([0, 0, w * ss - 1, h * ss - 1], radius=radius * ss, fill=255)
    return big.resize((w, h), Image.LANCZOS)


def make_card(src_path, out_path, w=1000, h=625, margin=(34, 30, 34, 50), radius=24,
              border_px=3, border_rgba=(143, 188, 255, 112), shadow_blur=16, shadow_dy=11,
              shadow_rgba=(0, 7, 24, 155)):
    ml, mt, mr, mb = margin
    W, H = w + ml + mr, h + mt + mb
    canvas = Image.new('RGBA', (W, H), (0, 0, 0, 0))

    # Soft navy shadow from the rounded silhouette.
    mask = rounded_mask(w, h, radius)
    sh = Image.new('L', (W, H), 0)
    sh.paste(mask, (ml, mt + shadow_dy))
    sh = sh.filter(ImageFilter.GaussianBlur(shadow_blur))
    sha = np.asarray(sh, dtype=np.float32) * (shadow_rgba[3] / 255.0)
    shadow = np.zeros((H, W, 4), dtype=np.uint8)
    shadow[..., 0], shadow[..., 1], shadow[..., 2] = shadow_rgba[0], shadow_rgba[1], shadow_rgba[2]
    shadow[..., 3] = np.clip(np.rint(sha), 0, 255).astype(np.uint8)
    canvas.alpha_composite(Image.fromarray(shadow, 'RGBA'))

    # Screenshot clipped to its rounded card (2x-supersampled mask for clean corners).
    shot = Image.open(src_path).convert('RGB').resize((w, h), Image.LANCZOS).convert('RGBA')
    hi = rounded_mask(w, h, radius, ss=4)
    shot.putalpha(hi)
    layer = Image.new('RGBA', (W, H), (0, 0, 0, 0))
    layer.paste(shot, (ml, mt))
    canvas.alpha_composite(layer)

    # Hairline sky border drawn inside the edge, plus a faint inner top highlight.
    ss = 4
    border = Image.new('RGBA', (W * ss, H * ss), (0, 0, 0, 0))
    bd = ImageDraw.Draw(border)
    x0, y0 = ml * ss, mt * ss
    x1, y1 = (ml + w) * ss - 1, (mt + h) * ss - 1
    bd.rounded_rectangle([x0, y0, x1, y1], radius=radius * ss, outline=border_rgba, width=border_px * ss)
    bd.line([(x0 + (radius + 6) * ss, y0 + (border_px + 1) * ss),
             (x1 - (radius + 6) * ss, y0 + (border_px + 1) * ss)],
            fill=(214, 232, 255, 34), width=ss)
    border = border.resize((W, H), Image.LANCZOS)
    canvas.alpha_composite(border)

    canvas.save(out_path, optimize=True)
    print('card', out_path, canvas.size)


# ── Official lockups (rasterised from the brand SVGs, never retyped) ───────────────────────────
def find_browser(explicit):
    cands = []
    if explicit:
        cands.append(explicit)
    for env in ('PROGRAMFILES', 'PROGRAMFILES(X86)', 'LOCALAPPDATA'):
        base = os.environ.get(env)
        if not base:
            continue
        cands += [
            os.path.join(base, 'Google', 'Chrome', 'Application', 'chrome.exe'),
            os.path.join(base, 'Microsoft', 'Edge', 'Application', 'msedge.exe'),
        ]
    for c in cands:
        if c and os.path.isfile(c):
            return c
    return None


def headless_shot(browser, url, size, out_png, work):
    profile = os.path.join(work, 'profile')
    cmd = [browser, '--headless=new', '--disable-gpu', '--hide-scrollbars', '--no-first-run',
           '--default-background-color=00000000', f'--window-size={size[0]},{size[1]}',
           f'--user-data-dir={profile}', f'--screenshot={out_png}', url]
    r = subprocess.run(cmd, capture_output=True, text=True, timeout=90)
    if r.returncode != 0 or not os.path.isfile(out_png):
        raise RuntimeError(f'headless screenshot failed ({r.returncode}): {r.stderr[-400:]}')


def trim_logo(src_path, out_path, pad=8):
    im = Image.open(src_path).convert('RGBA')
    a = np.asarray(im)[..., 3]
    ys, xs = np.where(a > 8)
    box = (max(0, xs.min() - pad), max(0, ys.min() - pad),
           min(im.width, xs.max() + 1 + pad), min(im.height, ys.max() + 1 + pad))
    out = im.crop(box)
    out.save(out_path, optimize=True)
    print('logo', out_path, out.size, 'aspect %.4f' % (out.width / out.height))


def svg_viewbox(path):
    """(width, height) of an SVG's viewBox, read from the file so brand refreshes never stretch it."""
    head = Path(path).read_text(encoding='utf-8')[:800]
    m = re.search(r'viewBox="([0-9.\- ]+)"', head)
    if not m:
        raise RuntimeError(f'no viewBox in {path}')
    parts = [float(v) for v in m.group(1).split()]
    if len(parts) != 4 or parts[2] <= 0.0 or parts[3] <= 0.0:
        raise RuntimeError(f'bad viewBox in {path}: {m.group(1)!r}')
    return parts[2], parts[3]


def make_logos(repo, out_dir, browser_arg):
    browser = find_browser(browser_arg)
    if not browser:
        raise RuntimeError('No Chrome/Edge found for lockup rasterisation (pass --browser or --skip-logos)')
    brand = Path(repo) / 'branding'
    with tempfile.TemporaryDirectory(prefix='rc_assets_') as work:
        def uri(p):
            return Path(p).resolve().as_uri()

        # Horizontal lockup: branding/logo-dark.svg rasterised at 2x of its own viewBox.
        for src in ('logo-dark.svg', 'logo-mark-dark.svg', 'wordmark-dark.svg'):
            if not (brand / src).is_file():
                raise RuntimeError(f'missing brand artwork: {brand / src}')
        vb_w, vb_h = svg_viewbox(brand / 'logo-dark.svg')
        w, h = int(round(vb_w * 2.0)), int(round(vb_h * 2.0))
        html = (f'<!doctype html><html><head><meta charset="utf-8"><style>html,body{{margin:0;padding:0;'
                f'background:transparent;overflow:hidden}}img{{display:block;width:{w}px;height:{h}px}}'
                f'</style></head><body><img src="{uri(brand / "logo-dark.svg")}"></body></html>')
        hp = Path(work) / 'h.html'
        hp.write_text(html, encoding='utf-8')
        raw_h = str(Path(work) / 'logo_h_raw.png')
        headless_shot(browser, hp.as_uri(), (w, h), raw_h, work)
        trim_logo(raw_h, os.path.join(out_dir, 'logo_horizontal.png'))

        # Vertical lockup: official symbol above the official wordmark (both dark-surface art);
        # the wordmark keeps its true aspect from wordmark-dark.svg's own viewBox.
        wm_w, wm_h = svg_viewbox(brand / 'wordmark-dark.svg')
        W2, H2 = 960, 520
        html = (
            '<!doctype html><html><head><meta charset="utf-8"><style>'
            'html,body{margin:0;padding:0;background:transparent;overflow:hidden}'
            f'#stack{{width:{W2}px;height:{H2}px;display:flex;flex-direction:column;align-items:center;'
            'justify-content:center;gap:-10px}'
            f'#mk{{display:block;width:236px;height:236px}}'
            f'#wm{{display:block;width:760px;height:{760 * wm_h / wm_w:.3f}px;margin-top:-6px}}'
            '</style></head><body><div id="stack">'
            f'<img id="mk" src="{uri(brand / "logo-mark-dark.svg")}">'
            f'<img id="wm" src="{uri(brand / "wordmark-dark.svg")}">'
            '</div></body></html>')
        vp = Path(work) / 'v.html'
        vp.write_text(html, encoding='utf-8')
        raw_v = str(Path(work) / 'logo_v_raw.png')
        headless_shot(browser, vp.as_uri(), (W2, H2), raw_v, work)
        trim_logo(raw_v, os.path.join(out_dir, 'logo_vertical.png'))


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('--repo', default=str(Path(__file__).resolve().parents[3]))
    ap.add_argument('--out', required=True)
    ap.add_argument('--browser', default=None, help='Chrome/Edge executable for lockup rasterisation')
    ap.add_argument('--skip-logos', action='store_true',
                    help='keep logo_horizontal.png / logo_vertical.png already present in --out')
    args = ap.parse_args()
    repo = Path(args.repo).resolve()
    out_dir = Path(args.out).resolve()
    os.makedirs(out_dir, exist_ok=True)

    make_backdrop(os.path.join(out_dir, 'backdrop.png'))
    make_glow(os.path.join(out_dir, 'glow.png'))

    cards = {
        'card_record.png': 'home-recording.png',
        'card_region.png': 'region-picker-selected.png',
        'card_editor.png': 'editor-trimmed.png',
        'card_projects.png': 'projects-light.png',
    }
    for dst, src in cards.items():
        src_path = repo / 'docs' / 'assets' / src
        if not src_path.is_file():
            raise RuntimeError(f'missing screenshot: {src_path}')
        make_card(str(src_path), os.path.join(out_dir, dst))

    if args.skip_logos:
        for name in ('logo_horizontal.png', 'logo_vertical.png'):
            if not os.path.isfile(os.path.join(out_dir, name)):
                raise RuntimeError(f'--skip-logos set but {name} is missing from {out_dir}')
            print('logo kept', os.path.join(out_dir, name))
    else:
        make_logos(repo, out_dir, args.browser)


if __name__ == '__main__':
    main()
