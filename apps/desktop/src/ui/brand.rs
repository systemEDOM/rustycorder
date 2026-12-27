//! RustyCorder brand artwork for the UI: the vector **capture loop** mark drawn with Rune
//! `Shape` strokes (`El::stroke_svg`, no image memory) and the fixed brand colours.
//!
//! Geometry matches `branding/tools/generate_brand.py` (64-unit grid): a rounded frame loop
//! (inset 12, corner radius 13.5, stroke 8.2, open at the top-right corner) with one solid
//! record dot (centre 46, 18, radius 7.2) seated in the opening. The mark is original artwork
//! (`branding/brand-guide.md`); the window/taskbar icon is the raster `assets/icon-256.png`
//! installed once with `rune::set_app_icon`.

use rune::{Color, El, LineCap, Shape, canvas};

/// Bright azure (`azure.400`): the record dot on navy (never `#0061FF` on navy).
#[must_use]
pub fn azure_on_navy() -> Color {
    Color::srgb_u8(0x5A, 0xA2, 0xFF)
}

/// White loop on navy.
#[must_use]
pub fn loop_white() -> Color {
    Color::srgb_u8(0xFF, 0xFF, 0xFF)
}

/// Frame loop path: start cap on the top edge at x = 33, around the rounded frame, end cap on
/// the right edge at y = 31.
const MARK_LOOP: &str = "M33 12 H25.5 A13.5 13.5 0 0 0 12 25.5 V38.5 A13.5 13.5 0 0 0 25.5 52 H38.5 A13.5 13.5 0 0 0 52 38.5 V31";
/// Uniform loop stroke on the 64-unit grid.
const LOOP_STROKE: f32 = 8.2;
/// Record dot radius on the 64-unit grid; the dot sits at (46, 18) like the SVG artwork.
const DOT_R: f32 = 7.2;
/// A zero-length round-cap stroke at (46, 18) paints the record dot: its width scales with the
/// mark exactly like the loop stroke.
const MARK_DOT: &str = "M46 18 h0.01";

/// The RustyCorder mark at `size` points: a frame loop in `loop_color` with the record dot in
/// `dot_color` in its open top-right corner (64-unit grid geometry scaled to `size`).
/// Labelled as an image ("RustyCorder mark"); callers add the key.
#[must_use]
pub fn mark(loop_color: Color, dot_color: Color, size: f32) -> El {
    let k = size / 64.0;
    let shape = Shape::new()
        .view_box(64.0, 64.0)
        .stroke_svg(MARK_LOOP, LOOP_STROKE * k, LineCap::Round, loop_color)
        .stroke_svg(MARK_DOT, DOT_R * 2.0 * k, LineCap::Round, dot_color);
    canvas(shape)
        .size(size, size)
        .role("img")
        .label("RustyCorder mark")
}

/// The mark as used on the brand-navy rail: white loop + bright-azure record dot.
#[must_use]
pub fn rail_mark(size: f32) -> El {
    mark(loop_white(), azure_on_navy(), size)
}
