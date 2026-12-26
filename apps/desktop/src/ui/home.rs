//! Home — quick capture: header, the whole-screen pair and the compact region pair. The quick
//! options row, the active recording panel, the failure card and the last-saved strip live in
//! the sibling `quick_options` and `recording_panel` modules. HUD, tray icon and global hotkeys
//! are not part of this pass, so no disabled placeholders are rendered for them.

use rune::{Cursor, El, Tx, col, el, row, text};

use super::quick_options::quick_options;
use super::recording_panel::{error_card, last_saved_strip, recording_panel};
use super::{frame_tile, kbd, page};
use crate::region::RegionIntent;
use crate::state::{AppState, quality_label};
use crate::theme::{Palette, metrics::R_CARD, ts};

pub fn view(s: &AppState, t: &Palette) -> El {
    let mut content = col().key("home-content").w_full().gap(24.0).child(
        col()
            .gap(6.0)
            .child(text("Capture").font(ts::DISPLAY).color(t.text))
            .child(
                text("Record your screen or grab a screenshot — everything lands in your library.")
                    .font(ts::BODY)
                    .color(t.text_muted)
                    .wrap(),
            ),
    );

    if s.recording_active() {
        // While a session is live the capture cards give way to the recording panel.
        content = content.child(recording_panel(s, t));
    } else {
        if s.recording_failed() {
            content = content.child(error_card(s, t));
        }
        // The whole-screen pair and the compact region pair read as one capture block.
        content = content.child(
            col()
                .w_full()
                .gap(12.0)
                .child(capture_cards(s, t))
                .child(region_cards(t)),
        );
        content = content.child(quick_options(s, t));
    }

    if let Some(name) = &s.last_saved {
        content = content.child(last_saved_strip(name, t));
    }

    content = content.child(
        text("Tray icon, recording HUD and global hotkeys arrive in the next milestone.")
            .font(ts::CAPTION)
            .color(t.text_muted),
    );

    page("screen-home", t, content)
}

// ----- Capture cards ------------------------------------------------------------------------

fn record_icon(t: &Palette) -> El {
    el().size(52.0, 52.0)
        .min_w(52.0)
        .radius(12.0)
        .fill(t.signal)
        .center()
        .child(el().size(16.0, 16.0).radius(8.0).fill(t.ink))
}

fn shot_icon(t: &Palette) -> El {
    el().size(52.0, 52.0)
        .min_w(52.0)
        .radius(12.0)
        .fill(t.surface_high)
        .border(1.0, t.border)
        .center()
        .child(
            el().size(26.0, 18.0)
                .radius(4.0)
                .border(1.5, t.focus)
                .center()
                .child(el().size(8.0, 8.0).radius(4.0).fill(t.focus)),
        )
}

fn capture_cards(s: &AppState, t: &Palette) -> El {
    let (record_sub, shot_sub) = if s.selected_monitor().is_some() {
        (
            format!(
                "Records {} · {} fps · {} · {}",
                s.monitor_short(),
                s.defaults.fps,
                quality_label(s.defaults.quality),
                s.audio_short()
            ),
            format!("Full PNG of {}, saved to your library.", s.monitor_value()),
        )
    } else {
        (
            "No display detected yet — connect a monitor and refresh.".to_string(),
            "Waiting for a display to capture.".to_string(),
        )
    };
    row()
        .key("capture-cards")
        .w_full()
        .gap(16.0)
        .child(capture_card(
            "record-primary",
            "Record screen",
            &record_sub,
            "Ctrl+Shift+R",
            record_icon(t),
            true,
            t,
            |s: &mut AppState, tx: &mut Tx| s.start_recording(tx),
        ))
        .child(capture_card(
            "screenshot-primary",
            "Take screenshot",
            &shot_sub,
            "Ctrl+Shift+S",
            shot_icon(t),
            false,
            t,
            |s: &mut AppState, tx: &mut Tx| s.take_screenshot(tx),
        ))
}

#[allow(clippy::too_many_arguments)] // One card builder: identity, copy, icon, accent and handler.
fn capture_card(
    key: &str,
    title: &str,
    subtitle: &str,
    shortcut: &str,
    icon: El,
    primary: bool,
    t: &Palette,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    el().key(key)
        .role("button")
        .label(title)
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .h(152.0)
        .padding(20.0)
        .gap(16.0)
        .items_center()
        .radius(R_CARD)
        .fill(t.surface)
        .border(1.0, if primary { t.signal_line } else { t.border })
        .hover(t.hover)
        .cursor(Cursor::Pointer)
        .focus_ring(2.0, 2.0, t.focus_ring)
        .press_on_return()
        .on_press(on_press)
        .child(icon)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                // The shortcut hint wraps under the title on narrow windows instead of clipping.
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(10.0)
                        .flex_wrap()
                        .child(text(title).font(ts::TITLE).color(t.text))
                        .child(kbd(shortcut, t)),
                )
                // Two-line reservation keeps both card titles on the same baseline whether the
                // copy wraps or not.
                .child(
                    text(subtitle.to_string())
                        .font(ts::BODY_SMALL)
                        .color(t.text_muted)
                        .wrap()
                        .min_h(36.0),
                ),
        )
}

// ----- Region capture actions ---------------------------------------------------------------

fn region_cards(t: &Palette) -> El {
    row()
        .key("region-cards")
        .w_full()
        .gap(16.0)
        .child(region_card(
            "record-region",
            "Record region",
            "Record just the area you pick",
            frame_tile(t.signal, t.signal_soft, 36.0),
            t,
            |s: &mut AppState, tx: &mut Tx| s.begin_region_capture(RegionIntent::Record, tx),
        ))
        .child(region_card(
            "screenshot-region",
            "Capture region",
            "Capture just the area you pick",
            frame_tile(t.focus, t.focus_soft, 36.0),
            t,
            |s: &mut AppState, tx: &mut Tx| s.begin_region_capture(RegionIntent::Screenshot, tx),
        ))
}

/// Compact secondary card: opens the freeze-first region picker.
fn region_card(
    key: &str,
    title: &str,
    subtitle: &str,
    icon: El,
    t: &Palette,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    el().key(key)
        .role("button")
        .label(title)
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .h(66.0)
        .px(14.0)
        .gap(12.0)
        .items_center()
        .radius(R_CARD)
        .fill(t.surface)
        .border(1.0, t.border)
        .hover(t.hover)
        .cursor(Cursor::Pointer)
        .focus_ring(2.0, 2.0, t.focus_ring)
        .press_on_return()
        .on_press(on_press)
        .child(icon)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(title).font(ts::HEADING).color(t.text))
                .child(
                    text(subtitle)
                        .font(ts::CAPTION)
                        .color(t.text_muted)
                        .truncate(),
                ),
        )
}
