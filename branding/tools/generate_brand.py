#!/usr/bin/env python3
"""Generate Rustycorder brand assets (original artwork) from one geometry + token source.

Run from the repo root:
    python branding/tools/generate_brand.py

Outputs (all under branding/ except the app icon copy):
    app-icon.svg, favicon.svg, favicon.ico
    icon-512.png, icon-256.png, icon-128.png, icon-64.png, icon-32.png, icon-16.png
    logo-mark.svg, logo-mark-dark.svg, logo-mark-mono.svg
    logo-primary.svg / .png, logo-dark.svg / .png, wordmark.svg / wordmark-dark.svg
    logo-lockup.png (opaque navy field)
    tokens.json, brand-guide.md is hand-written (constants here must match it)
    apps/desktop/assets/icon-256.png

Dependency-free beyond Pillow (raster) and fontTools (outlined wordmark paths). The mark is
"The capture loop": a rounded-square frame loop with an open top-right corner and one bright
azure record dot seated in the opening. It is original artwork; no OmSoft or RustyTerm logo
geometry is copied.
"""
from __future__ import annotations

import json
import math
import os
import shutil
import sys

from PIL import Image, ImageDraw, ImageFont

try:
    from fontTools.pens.boundsPen import BoundsPen
    from fontTools.pens.svgPathPen import SVGPathPen
    from fontTools.pens.transformPen import TransformPen
    from fontTools.ttLib import TTFont
except ImportError:  # pragma: no cover - only the SVG wordmark needs it
    TTFont = None

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
BRAND_DIR = os.path.join(ROOT, "branding")
FONT_DIR = os.path.join(BRAND_DIR, "fonts")
FONT_BOLD = os.path.join(FONT_DIR, "Montserrat-Bold.ttf")
APP_ICON_COPY = os.path.join(ROOT, "apps", "desktop", "assets", "icon-256.png")

# ----- Mark geometry (64-unit grid) ----------------------------------------------------------

GRID = 64.0
TILE_RADIUS = 15.0
# Frame loop: rounded square, inset 12, corner radius 13.5, open at the top-right corner.
FRAME_INSET = 12.0
FRAME_RADIUS = 13.5
LOOP_STROKE = 8.2
GAP_TOP_X = 33.0    # start cap centre on the top edge
GAP_RIGHT_Y = 31.0  # end cap centre on the right edge
# Record dot seated in the opening.
DOT_CX, DOT_CY, DOT_R = 46.0, 18.0, 7.2

LOOP_PATH = (
    f"M{GAP_TOP_X:g} {FRAME_INSET:g} "
    f"H{FRAME_INSET + FRAME_RADIUS:g} "
    f"A{FRAME_RADIUS:g} {FRAME_RADIUS:g} 0 0 0 {FRAME_INSET:g} {FRAME_INSET + FRAME_RADIUS:g} "
    f"V{GRID - FRAME_INSET - FRAME_RADIUS:g} "
    f"A{FRAME_RADIUS:g} {FRAME_RADIUS:g} 0 0 0 {FRAME_INSET + FRAME_RADIUS:g} {GRID - FRAME_INSET:g} "
    f"H{GRID - FRAME_INSET - FRAME_RADIUS:g} "
    f"A{FRAME_RADIUS:g} {FRAME_RADIUS:g} 0 0 0 {GRID - FRAME_INSET:g} {GRID - FRAME_INSET - FRAME_RADIUS:g} "
    f"V{GAP_RIGHT_Y:g}"
)

# ----- Colors -------------------------------------------------------------------------------

NAVY = "#003473"
INK = "#001B3F"
WHITE = "#FFFFFF"
AZURE_ON_NAVY = "#5AA2FF"   # bright azure (accent shapes on navy)
AZURE_ON_LIGHT = "#0061FF"  # electric azure (accent shapes on light)
MONO_INK = "#0B1F3A"
TEXT_SOFT = "#2C4263"
TEXT_MUTED = "#4B5E78"

DARK = {
    "bg": "#001B3F",
    "surface": "#00214D",
    "surface_high": "#00295C",
    "border": "rgba(143,188,255,0.20)",
    "border_soft": "rgba(143,188,255,0.10)",
    "text": "#F2F7FF",
    "text_muted": "#9DB3D6",
    "signal": "#FF7A7A",
    "focus": "#5AA2FF",
    "focus_text": "#8FBCFF",
    "focus_ring": "#8FBCFF",
    "accent": "#5AA2FF",
    "ink": "#2A0808",
    "ink_dark": "#001B3F",
    "success": "#4FD6A0",
    "warning": "#FFB454",
    "danger": "#FF8A8A",
    "hover": "rgba(143,188,255,0.07)",
    "press": "rgba(143,188,255,0.12)",
    "signal_soft": "rgba(255,122,122,0.15)",
    "signal_line": "rgba(255,122,122,0.50)",
    "focus_soft": "rgba(90,162,255,0.16)",
    "focus_line": "rgba(90,162,255,0.56)",
    "focus_select": "#1F4E97",
    "warning_soft": "rgba(255,180,84,0.14)",
    "warning_line": "rgba(255,180,84,0.45)",
    "success_soft": "rgba(79,214,160,0.14)",
    "success_line": "rgba(79,214,160,0.45)",
    "danger_soft": "rgba(255,122,122,0.15)",
    "danger_line": "rgba(255,122,122,0.45)",
    "shadow": "rgba(0,6,20,0.55)",
    "scrim": "rgba(0,8,24,0.64)",
    "scrim_soft": "rgba(0,8,24,0.32)",
}

LIGHT = {
    "bg": "#F3F6FB",
    "surface": "#FFFFFF",
    "surface_high": "#EAF1F9",
    "border": "#D7E1EE",
    "border_soft": "#E6EDF6",
    "text": "#0B1F3A",
    "text_muted": "#4B5E78",
    "signal": "#C4322B",
    "focus": "#0061FF",
    "focus_text": "#0052D9",
    "focus_ring": "#0047BF",
    "accent": "#0061FF",
    "ink": "#FFFFFF",
    "ink_dark": "#FFFFFF",
    "success": "#0B6B45",
    "warning": "#8A5608",
    "danger": "#B42318",
    "hover": "rgba(11,31,58,0.045)",
    "press": "rgba(11,31,58,0.08)",
    "signal_soft": "rgba(196,50,43,0.10)",
    "signal_line": "rgba(196,50,43,0.45)",
    "focus_soft": "rgba(0,97,255,0.10)",
    "focus_line": "rgba(0,97,255,0.42)",
    "focus_select": "#CFE2FF",
    "warning_soft": "rgba(242,169,59,0.16)",
    "warning_line": "rgba(242,169,59,0.55)",
    "success_soft": "rgba(15,122,79,0.10)",
    "success_line": "rgba(15,122,79,0.40)",
    "danger_soft": "rgba(180,35,24,0.10)",
    "danger_line": "rgba(180,35,24,0.40)",
    "shadow": "rgba(6,24,54,0.22)",
    "scrim": "rgba(3,15,36,0.48)",
    "scrim_soft": "rgba(3,15,36,0.20)",
}

SIDEBAR = {
    "bg": "#003473",
    "raised": "#00418A",
    "input_bg": "#00295C",
    "kbd_bg": "#00306A",
    "hover": "rgba(201,222,255,0.10)",
    "press": "#00214D",
    "hairline": "rgba(201,222,255,0.30)",
    "hairline_soft": "rgba(201,222,255,0.14)",
    "overlay_border": "rgba(201,222,255,0.34)",
    "text": "#F2F7FF",
    "text_soft": "#C9DEFF",
    "muted": "#A9C8F5",
    "faint": "#8FBCFF",
    "disabled": "rgba(242,247,255,0.40)",
    "accent": "#5AA2FF",
    "accent_ink": "#001B3F",
    "accent_soft": "rgba(90,162,255,0.16)",
    "accent_line": "rgba(143,188,255,0.60)",
    "accent_text": "#8FBCFF",
    "focus": "#8FBCFF",
    "success": "#4FD6A0",
    "success_soft": "rgba(79,214,160,0.16)",
    "success_text": "#4FD6A0",
    "warning": "#FFB454",
    "warning_soft": "rgba(255,180,84,0.16)",
    "warning_text": "#FFB454",
    "danger": "#FF7A7A",
    "danger_ink": "#2A0808",
    "danger_soft": "rgba(255,122,122,0.16)",
    "danger_text": "#FF8A8A",
    "scrim": "rgba(0,8,24,0.64)",
    "shadow": "rgba(0,6,20,0.55)",
    "shadow_soft": "rgba(0,6,20,0.35)",
}


# ----- Color helpers ------------------------------------------------------------------------

def parse_color(spec: str):
    """`#RRGGBB` or `rgba(r,g,b,a)` -> (r, g, b, a_float)."""
    spec = spec.strip()
    if spec.startswith("#"):
        h = spec[1:]
        return (int(h[0:2], 16), int(h[2:4], 16), int(h[4:6], 16), 1.0)
    assert spec.startswith("rgba("), spec
    parts = [p.strip() for p in spec[5:-1].split(",")]
    return (int(parts[0]), int(parts[1]), int(parts[2]), float(parts[3]))


def pil(spec: str):
    r, g, b, a = parse_color(spec)
    return (r, g, b, round(a * 255))


def lin(v: float) -> float:
    v /= 255.0
    return v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4


def srgb(v: float) -> float:
    return 12.92 * v if v <= 0.0031308 else 1.055 * (v ** (1.0 / 2.4)) - 0.055


def luminance(rgb) -> float:
    return 0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2])


def contrast(a, b) -> float:
    la, lb = luminance(a[:3]), luminance(b[:3])
    hi, lo = max(la, lb), min(la, lb)
    return (hi + 0.05) / (lo + 0.05)


def blend_over(fg_spec: str, bg_spec: str):
    """sRGB-encoded alpha blend of `fg` over opaque `bg` (matches Rune's default blending)."""
    fr, fg, fb, fa = parse_color(fg_spec)
    br, bg, bb, _ = parse_color(bg_spec)
    if fa >= 1.0:
        return (fr, fg, fb)
    # Channel values are already sRGB-encoded 0..255; Rune blends them in that space.
    return tuple(round(f * fa + b * (1 - fa)) for f, b in ((fr, br), (fg, bg), (fb, bb)))


def hex_of(rgb) -> str:
    return "#{:02X}{:02X}{:02X}".format(*rgb)


# ----- Rasterisation (Pillow) ---------------------------------------------------------------

def frame_arc_pts():
    """Polyline of the open frame loop in 64-grid units (top gap -> left -> bottom -> right gap)."""
    pts = [(GAP_TOP_X, FRAME_INSET), (FRAME_INSET + FRAME_RADIUS, FRAME_INSET)]
    def arc(cx, cy, r, a0, a1, step=2.0):
        n = max(2, int(abs(a1 - a0) / step))
        return [
            (cx + r * math.cos(math.radians(a0 + (a1 - a0) * i / n)),
             cy + r * math.sin(math.radians(a0 + (a1 - a0) * i / n)))
            for i in range(n + 1)
        ]
    pts += arc(FRAME_INSET + FRAME_RADIUS, FRAME_INSET + FRAME_RADIUS, FRAME_RADIUS, 270, 180)
    pts += [(FRAME_INSET, FRAME_INSET + FRAME_RADIUS), (FRAME_INSET, GRID - FRAME_INSET - FRAME_RADIUS)]
    pts += arc(FRAME_INSET + FRAME_RADIUS, GRID - FRAME_INSET - FRAME_RADIUS, FRAME_RADIUS, 180, 90)
    pts += [(FRAME_INSET + FRAME_RADIUS, GRID - FRAME_INSET), (GRID - FRAME_INSET - FRAME_RADIUS, GRID - FRAME_INSET)]
    pts += arc(GRID - FRAME_INSET - FRAME_RADIUS, GRID - FRAME_INSET - FRAME_RADIUS, FRAME_RADIUS, 90, 0)
    pts += [(GRID - FRAME_INSET, GRID - FRAME_INSET - FRAME_RADIUS), (GRID - FRAME_INSET, GAP_RIGHT_Y)]
    return pts


def draw_symbol(draw: ImageDraw.ImageDraw, ox: float, oy: float, scale: float, loop_rgb, dot_rgb):
    """Draw the mark with its 64-grid origin at (ox, oy), `scale` px per grid unit."""
    w = LOOP_STROKE * scale
    r = w / 2.0
    pts = [(ox + x * scale, oy + y * scale) for x, y in frame_arc_pts()]
    # Thick polyline with round caps and joins: short segments plus a disc at every sample
    # (Pillow's `joint="curve"` leaves comb artifacts on dense arcs).
    width = max(1, round(w))
    for (x0, y0), (x1, y1) in zip(pts, pts[1:]):
        draw.line([(x0, y0), (x1, y1)], fill=loop_rgb, width=width)
    for x, y in pts:
        draw.ellipse([x - r, y - r, x + r, y + r], fill=loop_rgb)
    cx, cy, dr = ox + DOT_CX * scale, oy + DOT_CY * scale, DOT_R * scale
    draw.ellipse([cx - dr, cy - dr, cx + dr, cy + dr], fill=dot_rgb)


def render_icon_master(px: int = 2048) -> Image.Image:
    img = Image.new("RGBA", (px, px), (0, 0, 0, 0))
    draw = ImageDraw.Draw(img)
    draw.rounded_rectangle([0, 0, px - 1, px - 1], radius=TILE_RADIUS * px / GRID, fill=pil(NAVY))
    draw_symbol(draw, 0.0, 0.0, px / GRID, pil(WHITE), pil(AZURE_ON_NAVY))
    return img


def render_app_icon_png(px: int) -> Image.Image:
    return render_icon_master(2048).resize((px, px), Image.LANCZOS)


def render_mark_png(px: int, loop: str, dot: str) -> Image.Image:
    big = Image.new("RGBA", (px * 4, px * 4), (0, 0, 0, 0))
    draw_symbol(ImageDraw.Draw(big), 0.0, 0.0, px * 4 / GRID, pil(loop), pil(dot))
    return big.resize((px, px), Image.LANCZOS)


# ----- Wordmark (outlined via fontTools + raster via Pillow) --------------------------------

WORDMARK = "Rustycorder"
TRACKING_EM = -0.012


def load_font(px: float):
    return ImageFont.truetype(FONT_BOLD, size=round(px))


def wordmark_layout(cap_px: float):
    """Returns (font_px, total_advance_px, ink_bounds_px) for the tracked wordmark.

    ink_bounds_px is (x0, y0, x1, y1) relative to the pen origin on the baseline (y down).
    """
    font = load_font(cap_px / 0.7)
    size = font.size
    tracking = TRACKING_EM * size
    x = 0.0
    x0 = y0 = float("inf")
    x1 = y1 = float("-inf")
    for ch in WORDMARK:
        bbox = font.getbbox(ch, anchor="ls")
        x0 = min(x0, x + bbox[0])
        y0 = min(y0, bbox[1])
        x1 = max(x1, x + bbox[2])
        y1 = max(y1, bbox[3])
        x += font.getlength(ch) + tracking
    return size, x - tracking, (x0, y0, x1, y1)


def lockup_metrics(cap_px: float):
    """Layout of the horizontal lockup relative to (0, 0) = mark box top-left, baseline at y=0."""
    s = 2.32 * cap_px
    mark_box_h = s
    loop_ink_h = (56.1 - 7.9) / GRID * s
    clear = 0.5 * loop_ink_h
    mark_y = -56.1 / GRID * s
    dot_right = 53.2 / GRID * s
    text_x = dot_right + 0.30 * cap_px
    return {
        "cap": cap_px,
        "symbol_box": s,
        "mark_y": mark_y,
        "mark_box_h": mark_box_h,
        "loop_ink_h": loop_ink_h,
        "clear": clear,
        "text_x": text_x,
        "mark_ink_left": 7.9 / GRID * s,
    }


def render_lockup_rgba(cap_px: float, loop: str, dot: str, text_color: str, supersample: int = 2):
    """Horizontal lockup on transparent; returns (image, info dict with final-px metrics)."""
    m = lockup_metrics(cap_px)
    k = supersample
    s = m["symbol_box"] * k
    cap = cap_px * k
    pad = math.ceil(m["clear"] * k) + 8 * k
    font_size, total_adv, (tx0, ty0, tx1, ty1) = wordmark_layout(cap)
    # Canvas generous, then crop to ink + clear space.
    mark_y = -56.1 / GRID * s
    baseline_y = pad + 56.1 / GRID * s  # loop bottom ink at baseline
    origin_x = pad - 7.9 / GRID * s     # so mark ink starts at x = pad
    text_x = origin_x + (m["text_x"] / cap_px) * cap
    w = int(math.ceil(text_x + tx1 + pad + 4 * k))
    h = int(math.ceil(baseline_y + max(ty1, 0) + pad + 4 * k))
    w = max(w, int(math.ceil(text_x + total_adv + pad)))
    img = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    draw = ImageDraw.Draw(img)
    draw_symbol(draw, origin_x, baseline_y + mark_y, s / GRID, pil(loop), pil(dot))
    font = load_font(font_size)
    tracking = TRACKING_EM * font_size
    cursor = text_x
    for ch in WORDMARK:
        draw.text((cursor, baseline_y), ch, font=font, fill=pil(text_color), anchor="ls")
        cursor += font.getlength(ch) + tracking
    bbox = img.getbbox()
    # Crop to ink plus clear space (clear is defined on the final 1x scale).
    clear_px = round(m["clear"] * k)
    x0 = bbox[0] - clear_px
    y0 = bbox[1] - clear_px
    x1 = bbox[2] + clear_px
    y1 = bbox[3] + clear_px
    sheet = Image.new("RGBA", (x1 - x0, y1 - y0), (0, 0, 0, 0))
    sheet.alpha_composite(img.crop((x0, y0, x1, y1)), (0, 0))
    final = sheet.resize((round(sheet.width / k), round(sheet.height / k)), Image.LANCZOS)
    info = {
        "width": final.width,
        "height": final.height,
        "clear_px": round(m["clear"]),
        "cap_px": cap_px,
        "symbol_px": round(m["symbol_box"]),
        "loop_ink_h_px": round(m["loop_ink_h"]),
    }
    return final, info


def render_banner(lockup: Image.Image) -> Image.Image:
    """Opaque navy field with the dark lockup centred (the header/social lockup)."""
    pad_x, pad_y = 120, 72
    w, h = lockup.width + 2 * pad_x, lockup.height + 2 * pad_y
    bg = Image.new("RGBA", (w, h), (0, 0, 0, 255))
    px = bg.load()
    # Brand field gradient: linear 152deg #001B3F -> #00214D -> #003473 plus a soft azure glow.
    c0, c1, c2 = parse_color("#001B3F")[:3], parse_color("#00214D")[:3], parse_color("#003473")[:3]
    for y in range(h):
        for x in range(w):
            u, v = x / (w - 1), y / (h - 1)
            t = max(0.0, min(1.0, 0.28 * u + 0.72 * v))
            if t < 0.56:
                f = t / 0.56
                col = [c0[i] + (c1[i] - c0[i]) * f for i in range(3)]
            else:
                f = (t - 0.56) / 0.44
                col = [c1[i] + (c2[i] - c1[i]) * f for i in range(3)]
            # Soft sky glow, top-right, kept away from the wordmark's contrast-critical area.
            gx, gy = (u - 0.86) * 1.25, (v - 0.05) * 1.6
            glow = max(0.0, 1.0 - math.sqrt(gx * gx + gy * gy)) ** 2 * 0.22
            col = [col[i] + (143 - col[i]) * glow for i in range(3)]
            px[x, y] = (round(col[0]), round(col[1]), round(col[2]), 255)
    bg.alpha_composite(lockup, (pad_x, pad_y))
    return bg


# ----- SVG writers --------------------------------------------------------------------------

def svg_header(view_w: float, view_h: float, title: str, width=None, height=None) -> str:
    w = f' width="{width}"' if width else ""
    h = f' height="{height}"' if height else ""
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {view_w:g} {view_h:g}"{w}{h} '
        f'role="img" aria-labelledby="rc-title">\n'
        f'  <title id="rc-title">{title}</title>\n'
    )


def mark_group(loop: str, dot: str, extra: str = "") -> str:
    """The symbol in its 64-unit grid (no tile)."""
    return (
        f'  <g fill="none" stroke-linecap="round" stroke-linejoin="round"{extra}>\n'
        f'    <path d="{LOOP_PATH}" fill="none" stroke="{loop}" stroke-width="{LOOP_STROKE:g}" '
        f'stroke-linecap="round" stroke-linejoin="round"/>\n'
        f'    <circle cx="{DOT_CX:g}" cy="{DOT_CY:g}" r="{DOT_R:g}" fill="{dot}"/>\n'
        f'  </g>\n'
    )


def write_app_icon_svg(path: str, title: str):
    body = svg_header(GRID, GRID, title, 64, 64)
    body += f'  <rect width="{GRID:g}" height="{GRID:g}" rx="{TILE_RADIUS:g}" fill="{NAVY}"/>\n'
    body += mark_group(WHITE, AZURE_ON_NAVY)
    body += "</svg>\n"
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(body)


def load_ttfont():
    if TTFont is None:
        return None
    return TTFont(FONT_BOLD)


def outlined_wordmark(tt, color: str, cap_px: float, pen_x: float, baseline_y: float):
    """Returns (svg path elements string, ink bbox px, advance px) for the tracked wordmark."""
    upm = tt["head"].unitsPerEm
    hmtx = tt["hmtx"]
    cmap = tt.getBestCmap()
    glyphs = tt.getGlyphSet()
    k = cap_px / 0.7 / upm  # font units -> px (Montserrat cap height is 0.7 em)
    tracking_units = TRACKING_EM * upm
    cursor = 0.0
    paths = []
    bx0 = by0 = float("inf")
    bx1 = by1 = float("-inf")
    for ch in WORDMARK:
        gname = cmap[ord(ch)]
        adv = hmtx[gname][0]
        svg_pen = SVGPathPen(glyphs, ntos=lambda v: f"{v:.2f}")
        tpen = TransformPen(svg_pen, (k, 0, 0, -k, pen_x + cursor * k, baseline_y))
        glyphs[gname].draw(tpen)
        d = svg_pen.getCommands()
        if d:
            paths.append(f'    <path d="{d}"/>')
        bpen = BoundsPen(glyphs)
        glyphs[gname].draw(bpen)
        if bpen.bounds:
            xmin, ymin, xmax, ymax = bpen.bounds
            bx0 = min(bx0, pen_x + (cursor + xmin) * k)
            bx1 = max(bx1, pen_x + (cursor + xmax) * k)
            by0 = min(by0, baseline_y - ymax * k)
            by1 = max(by1, baseline_y - ymin * k)
        cursor += adv + tracking_units
    body = f'  <g fill="{color}">\n' + "\n".join(paths) + "\n  </g>\n"
    return body, (bx0, by0, bx1, by1)


def write_lockup_svg(path: str, title: str, loop: str, dot: str, word_color: str):
    tt = load_ttfont()
    if tt is None:
        print("fontTools missing: skipping SVG lockups/wordmark")
        return
    cap = 120.0
    m = lockup_metrics(cap)
    s = m["symbol_box"]
    k = s / GRID
    # Work with baseline at y = 0 first, then shift everything into a padded viewBox.
    mark_x, mark_y = 0.0, -56.1 / GRID * s
    text_x = m["text_x"]
    word_svg, (wx0, wy0, wx1, wy1) = outlined_wordmark(tt, word_color, cap, text_x, 0.0)
    # Ink bounds including the symbol (loop ink x 7.9..52? dot reaches x 53.2, y 10.8).
    ix0 = min(7.9 / GRID * s, wx0)
    ix1 = max(53.2 / GRID * s, wx1)
    iy0 = min(7.9 / GRID * s, wy0)
    iy1 = max(56.1 / GRID * s, wy1)
    clear = 0.5 * m["loop_ink_h"]
    ox, oy = -(ix0 - clear), -(iy0 - clear)
    vx, vy = ox, oy
    vw = (ix1 - ix0) + 2 * clear
    vh = (iy1 - iy0) + 2 * clear
    body = svg_header(round(vw, 2), round(vh, 2), title, round(vw), round(vh))
    body += f'  <g transform="translate({ox + mark_x:.2f} {oy + mark_y:.2f}) scale({k:.5f})">\n'
    body += f'    <path d="{LOOP_PATH}" fill="none" stroke="{loop}" stroke-width="{LOOP_STROKE:g}" '
    body += 'stroke-linecap="round" stroke-linejoin="round"/>\n'
    body += f'    <circle cx="{DOT_CX:g}" cy="{DOT_CY:g}" r="{DOT_R:g}" fill="{dot}"/>\n'
    body += "  </g>\n"
    body += f'  <g transform="translate({ox:.2f} {oy:.2f})">\n' + word_svg + "  </g>\n"
    body += "</svg>\n"
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(body)


def write_wordmark_svg(path: str, title: str, color: str):
    tt = load_ttfont()
    if tt is None:
        return
    cap = 120.0
    word_svg, (x0, y0, x1, y1) = outlined_wordmark(tt, color, cap, 0.0, 0.0)
    pad = 24.0
    vw, vh = (x1 - x0) + 2 * pad, (y1 - y0) + 2 * pad
    body = svg_header(round(vw, 2), round(vh, 2), title, round(vw), round(vh))
    body += f'  <g transform="translate({-x0 + pad:.2f} {-y0 + pad:.2f})">\n' + word_svg + "  </g>\n"
    body += "</svg>\n"
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(body)


# ----- tokens.json --------------------------------------------------------------------------

def verified_pairs():
    pairs = []

    def add(label, fg, bg):
        ratio = contrast(fg, bg)
        pairs.append({"pair": label, "ratio": round(ratio, 2)})
        return ratio

    for name, t in (("dark (Noche)", DARK), ("light (Día)", LIGHT)):
        add(f"text on bg ({name})", parse_color(t["text"]), parse_color(t["bg"]))
        add(f"text on surface ({name})", parse_color(t["text"]), parse_color(t["surface"]))
        add(f"text on surface_high ({name})", parse_color(t["text"]), parse_color(t["surface_high"]))
        add(f"text_muted on bg ({name})", parse_color(t["text_muted"]), parse_color(t["bg"]))
        add(f"text_muted on surface ({name})", parse_color(t["text_muted"]), parse_color(t["surface"]))
        add(f"text_muted on surface_high ({name})", parse_color(t["text_muted"]), parse_color(t["surface_high"]))
        add(f"accent ink on focus fill ({name})", parse_color(t["ink_dark"]), parse_color(t["focus"]))
        add(f"ink on signal fill ({name})", parse_color(t["ink"]), parse_color(t["signal"]))
        add(f"focus_text on surface ({name})", parse_color(t["focus_text"]), parse_color(t["surface"]))
        add(f"focus_text on bg ({name})", parse_color(t["focus_text"]), parse_color(t["bg"]))
        for role in ("signal", "success", "warning", "danger"):
            add(f"{role} on surface ({name})", parse_color(t[role]), parse_color(t["surface"]))
            soft_bg = blend_over(t[f"{role}_soft"], t["surface"])
            add(f"{role} on {role}_soft over surface ({name})", parse_color(t[role]), soft_bg)
        add(
            f"focus_text on focus_soft over surface ({name})",
            parse_color(t["focus_text"]),
            blend_over(t["focus_soft"], t["surface"]),
        )
        add(f"focus_ring on bg ({name})", parse_color(t["focus_ring"]), parse_color(t["bg"]))
        add(f"focus_ring on surface ({name})", parse_color(t["focus_ring"]), parse_color(t["surface"]))
        add(f"focus_ring on surface_high ({name})", parse_color(t["focus_ring"]), parse_color(t["surface_high"]))
    sb = SIDEBAR
    navy = parse_color(sb["bg"])
    add("sidebar: text on bg", parse_color(sb["text"]), navy)
    add("sidebar: text_soft on bg", parse_color(sb["text_soft"]), navy)
    add("sidebar: muted on bg", parse_color(sb["muted"]), navy)
    add("sidebar: sky (accent_text/faint) on bg", parse_color(sb["accent_text"]), navy)
    add("sidebar: sky on selected wash", parse_color(sb["accent_text"]), blend_over(sb["accent_soft"], sb["bg"]))
    add("sidebar: muted on selected wash", parse_color(sb["muted"]), blend_over(sb["accent_soft"], sb["bg"]))
    add("sidebar: text on selected wash", parse_color(sb["text"]), blend_over(sb["accent_soft"], sb["bg"]))
    add("sidebar: accent_ink on accent (bright azure)", parse_color(sb["accent_ink"]), parse_color(sb["accent"]))
    add("sidebar: focus ring on bg", parse_color(sb["focus"]), navy)
    add("sidebar: sky on status chip (press)", parse_color(sb["accent_text"]), parse_color(sb["press"]))
    for role in ("success", "warning", "danger"):
        add(f"sidebar: {role}_text on bg", parse_color(sb[f"{role}_text"]), navy)
        add(f"sidebar: {role}_text on status chip (press)", parse_color(sb[f"{role}_text"]), parse_color(sb["press"]))
    add("sidebar: signal red (recording dot) on bg", parse_color(sb["danger"]), navy)
    add("sidebar: signal red on status chip (press)", parse_color(sb["danger"]), parse_color(sb["press"]))
    add("logo: white loop on navy.700", (255, 255, 255), parse_color(NAVY))
    add("logo: bright azure dot on navy.700", parse_color(AZURE_ON_NAVY), parse_color(NAVY))
    add("logo: navy loop on white", parse_color(NAVY), (255, 255, 255))
    add("logo: electric azure dot on white", parse_color(AZURE_ON_LIGHT), (255, 255, 255))
    return pairs


def write_tokens(path: str):
    pairs = verified_pairs()
    tokens = {
        "$meta": {
            "name": "Rustycorder brand & UI tokens",
            "version": "1.0.0",
            "date": "2026-12-26",
            "description": "Machine-readable companion to branding/brand-guide.md. themes.<theme>.palette maps 1:1 to Palette in apps/desktop/src/theme.rs; sidebar is identical in both themes (Palette::sidebar()).",
            "origin": "Original Rustycorder artwork and tokens. The deep-blue, rounded-loop language is inspired by omsoft.com.mx, the same visual family as RustyTerm; no OmSoft or RustyTerm logo, trademark or asset is copied.",
            "canonicalDocs": ["branding/brand-guide.md"],
            "generator": "branding/tools/generate_brand.py",
        },
        "brand": {
            "name": "Rustycorder",
            "wordmark": "Rustycorder",
            "case": "One word, capital R only (never 'RustyCorder', 'Rusty Corder' or 'RUSTYCORDER').",
            "descriptor": "Local-first screen recorder, screenshot tool and light editor",
            "tagline": {"en": "Capture it. Keep it yours.", "es": "Captúralo. Se queda contigo."},
            "concept": "The capture loop: a rounded viewfinder frame drawn with one uniform white/ink stroke; its top-right corner stays open, and a single bright-azure record dot sits in that opening - the moment being captured.",
            "family": "Navy & Azure family shared with RustyTerm; brand credit to omsoft.com.mx.",
        },
        "colors": {
            "ink": {"900": "#001B3F", "850": "#00214D", "800": "#00295C", "750": "#002F6C"},
            "navy": {"700": NAVY, "600": "#004FA5"},
            "azure": {
                "500": AZURE_ON_LIGHT, "400": AZURE_ON_NAVY, "300": "#8FBCFF",
                "200": "#C9DEFF", "100": "#E6F0FF", "050": "#F2F7FF",
            },
            "neutral": {
                "white": "#FFFFFF", "slate50": "#F8FAFC", "slate100": "#F1F5F9", "slate200": "#E2E8F0",
                "slate300": "#CBD5E1", "slate400": "#94A3B8", "slate500": "#64748B", "slate600": "#475569",
                "slate700": "#334155", "slate800": "#1E293B", "slate900": "#0F172A",
            },
            "text": {"ink": "#0B1F3A", "inkSoft": TEXT_SOFT, "inkMuted": TEXT_MUTED, "inkFaint": "#5A6D87"},
            "semantic": {
                "success": {"lightText": "#0B6B45", "darkText": "#4FD6A0"},
                "warning": {"lightText": "#8A5608", "darkText": "#FFB454", "amberFill": "#F2A93B"},
                "danger": {"lightFill": "#C4322B", "lightText": "#B42318", "darkFill": "#FF7A7A", "darkText": "#FF8A8A"},
            },
            "accentRule": "#0061FF shapes on light surfaces, #5AA2FF shapes on navy, #8FBCFF (sky) or #0052D9 for accent words; #0061FF on navy is only 2.4:1 and is never an accent there.",
        },
        "typography": {
            "families": {
                "sans": {"family": "Montserrat", "weights": {"regular": 400, "medium": 500, "semibold": 600, "bold": 700}, "license": "SIL OFL 1.1", "bundled": ["Montserrat-Regular.ttf", "Montserrat-Medium.ttf", "Montserrat-SemiBold.ttf", "Montserrat-Bold.ttf"]},
                "mono": {"family": "JetBrains Mono", "weights": {"medium": 500, "bold": 700}, "license": "SIL OFL 1.1", "bundled": ["JetBrainsMono-Medium.ttf", "JetBrainsMono-Bold.ttf"]},
            },
            "wordmark": {"family": "Montserrat", "weight": 700, "trackingEm": TRACKING_EM, "text": WORDMARK},
        },
        "logo": {
            "grid": 64,
            "tile": {"radius": TILE_RADIUS, "fill": NAVY},
            "frame": {"inset": FRAME_INSET, "cornerRadius": FRAME_RADIUS, "stroke": LOOP_STROKE, "cap": "round"},
            "opening": {"topEdgeEndX": GAP_TOP_X, "rightEdgeEndY": GAP_RIGHT_Y},
            "dot": {"cx": DOT_CX, "cy": DOT_CY, "r": DOT_R},
            "loopPath": LOOP_PATH,
            "clearSpace": "0.5x loop ink height on every side (lockup files bake it in)",
            "minWidth": {"horizontal": 140, "symbol": 16, "favicon": 16},
            "lockupRule": "symbol box height = 2.32x wordmark cap height; gap = 0.30x cap height from the dot's right ink edge to the R; loop bottom ink rests on the baseline",
            "colors": {
                "onLight": {"loop": NAVY, "dot": AZURE_ON_LIGHT, "wordmark": NAVY},
                "onDark": {"loop": "#FFFFFF", "dot": AZURE_ON_NAVY, "wordmark": "#F2F7FF"},
                "mono": {"loop": "currentColor", "dot": "currentColor"},
            },
        },
        "icon": {
            "master": "app-icon.svg",
            "pngSizes": [16, 32, 64, 128, 256, 512],
            "icoSizes": [16, 32, 48, 256],
            "tile": {"fill": NAVY, "radius": TILE_RADIUS},
            "appCopy": "apps/desktop/assets/icon-256.png (included via include_bytes! and rune::set_app_icon)",
        },
        "themes": {
            "dark": {"name": "Noche", "appearance": "dark", "palette": DARK},
            "light": {"name": "Día", "appearance": "light", "palette": LIGHT},
        },
        "sidebar": {
            "note": "Brand-navy rail in every theme (Palette::sidebar()); only the rest of the UI follows Noche/Día or the OS setting. Recording dots/status keep the semantic red/amber status colors on the rail; navigation uses bright azure and the ice wash.",
            **SIDEBAR,
        },
        "recordingAffordance": {
            "decision": "signal = record red from the brand danger family (dark #FF7A7A with ink #2A0808, light #C4322B with white); azure stays the interactive accent (focus/accent) and the brand dot; success green and warning amber remain status-only.",
            "pairs": {
                "ink on signal (dark)": round(contrast(parse_color(DARK["ink"]), parse_color(DARK["signal"])), 2),
                "ink on signal (light)": round(contrast(parse_color(LIGHT["ink"]), parse_color(LIGHT["signal"])), 2),
            },
        },
        "accessibility": {"target": "WCAG 2.2 AA: body text >= 4.5:1, large text / controls / focus rings >= 3:1", "verifiedPairs": pairs},
    }
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        json.dump(tokens, f, indent=2, ensure_ascii=False)
        f.write("\n")
    return pairs


# ----- Main ---------------------------------------------------------------------------------

def main() -> int:
    os.makedirs(BRAND_DIR, exist_ok=True)
    os.makedirs(FONT_DIR, exist_ok=True)
    if not os.path.exists(FONT_BOLD):
        print(f"Missing {FONT_BOLD}: copy the Montserrat files into branding/fonts/ first", file=sys.stderr)
        return 1

    # Tile icons.
    write_app_icon_svg(os.path.join(BRAND_DIR, "app-icon.svg"), "Rustycorder app icon")
    write_app_icon_svg(os.path.join(BRAND_DIR, "favicon.svg"), "Rustycorder")
    master = render_icon_master(2048)
    for px in (512, 256, 128, 64, 32, 16):
        master.resize((px, px), Image.LANCZOS).save(os.path.join(BRAND_DIR, f"icon-{px}.png"))
    master.resize((256, 256), Image.LANCZOS).save(
        os.path.join(BRAND_DIR, "favicon.ico"), format="ICO", sizes=[(16, 16), (32, 32), (48, 48), (256, 256)]
    )

    # Symbol variants (SVG).
    mark_head = f'  <title id="rc-title">'
    with open(os.path.join(BRAND_DIR, "logo-mark.svg"), "w", encoding="utf-8", newline="\n") as f:
        f.write(svg_header(GRID, GRID, "Rustycorder symbol") + mark_group(NAVY, AZURE_ON_LIGHT) + "</svg>\n")
    with open(os.path.join(BRAND_DIR, "logo-mark-dark.svg"), "w", encoding="utf-8", newline="\n") as f:
        f.write(svg_header(GRID, GRID, "Rustycorder symbol (dark surfaces)") + mark_group(WHITE, AZURE_ON_NAVY) + "</svg>\n")
    with open(os.path.join(BRAND_DIR, "logo-mark-mono.svg"), "w", encoding="utf-8", newline="\n") as f:
        f.write(svg_header(GRID, GRID, "Rustycorder symbol (mono)") + mark_group("currentColor", "currentColor") + "</svg>\n")

    # Horizontal lockups (PNG on transparent + SVG with outlined wordmark).
    primary, info_p = render_lockup_rgba(112.0, NAVY, AZURE_ON_LIGHT, NAVY)
    primary.save(os.path.join(BRAND_DIR, "logo-primary.png"))
    dark, info_d = render_lockup_rgba(112.0, WHITE, AZURE_ON_NAVY, "#F2F7FF")
    dark.save(os.path.join(BRAND_DIR, "logo-dark.png"))
    banner = render_banner(dark)
    banner.save(os.path.join(BRAND_DIR, "logo-lockup.png"))
    write_lockup_svg(os.path.join(BRAND_DIR, "logo-primary.svg"), "Rustycorder", NAVY, AZURE_ON_LIGHT, NAVY)
    write_lockup_svg(os.path.join(BRAND_DIR, "logo-dark.svg"), "Rustycorder (dark surfaces)", WHITE, AZURE_ON_NAVY, "#F2F7FF")
    write_wordmark_svg(os.path.join(BRAND_DIR, "wordmark.svg"), "Rustycorder wordmark", NAVY)
    write_wordmark_svg(os.path.join(BRAND_DIR, "wordmark-dark.svg"), "Rustycorder wordmark (dark surfaces)", "#F2F7FF")

    pairs = write_tokens(os.path.join(BRAND_DIR, "tokens.json"))

    # App icon copy for include_bytes! in apps/desktop.
    os.makedirs(os.path.dirname(APP_ICON_COPY), exist_ok=True)
    shutil.copyfile(os.path.join(BRAND_DIR, "icon-256.png"), APP_ICON_COPY)

    # Minimal sanity checks on the AA pairs.
    body_pairs = [
        p for p in pairs
        if " on " in p["pair"] and not any(k in p["pair"] for k in ("ring", "logo:", "accent_ink", "ink on", "wash", "signal red", "sidebar: sky", "sidebar: focus"))
    ]
    worst = min(body_pairs, key=lambda p: p["ratio"])
    print(f"lockups: primary {info_p['width']}x{info_p['height']} dark {info_d['width']}x{info_d['height']} banner {banner.width}x{banner.height}")
    print(f"tokens: {len(pairs)} verified pairs; lowest body pair: {worst['ratio']} ({worst['pair']})")
    low = [p for p in pairs if p["ratio"] < 3.0]
    if low:
        print("WARNING: pairs below 3:1:", low)
    body_low = [p for p in body_pairs if p["ratio"] < 4.5]
    if body_low:
        print("WARNING: body pairs below 4.5:1:", body_low)
    return 0


if __name__ == "__main__":
    sys.exit(main())
