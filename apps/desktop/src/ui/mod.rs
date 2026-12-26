//! Rune view code: app shell (sidebar + content), toasts and shared widgets.
//!
//! Every screen renders from `&AppState` and the [`Palette`]; widgets here are reused across
//! screens and never read raw hex colours or do I/O.

pub mod brand;
pub mod editor;
pub mod editor_inspector;
pub mod home;
pub mod import_panel;
pub mod library;
pub mod projects;
pub mod quick_options;
pub mod recording_panel;
pub mod region;
pub mod settings;
pub mod sidebar;

use std::rc::Rc;

use rune::tok::motion;
use rune::{
    Align, Color, Cursor, Cx, El, ScrollSpec, TextEdit, Tx, col, el, row, text, text_input,
};
use rustycorder_app::ToastLevel;

use crate::state::{AppState, Screen};
use crate::theme::{
    Palette,
    metrics::{CONTROL_H, CONTROL_H_SM, PAGE_PAD, R_CARD, R_CONTROL},
    ts,
};
use sidebar::{boot_error_view, sidebar};

/// Root of every screen: sidebar, the active screen, then the toast overlay. The region picker
/// and the editor take over the whole window (no sidebar); the import preview overlays the
/// Projects screen under the toasts. While the region picker is open nothing else is reachable.
pub fn root(s: &AppState, cx: &mut Cx<AppState>, t: &Palette) -> El {
    let mut app = if let Some(picker) = &s.picker {
        region::view(s, cx, picker, t)
    } else if let Some(ed) = &s.editor {
        editor::view(ed, cx, t)
    } else {
        let main = if let Some(message) = &s.boot_error {
            boot_error_view(message, t)
        } else {
            match s.screen {
                Screen::Home => home::view(s, t),
                Screen::Library => library::view(s, t),
                Screen::Projects => projects::view(s, t),
                Screen::Settings => settings::view(s, t),
                // The editor always exists while `Screen::Editor` is active; fall back to Home.
                Screen::Editor => home::view(s, t),
            }
        };
        let shell = row()
            .key("app-root")
            .w_full()
            .h_full()
            .fill(t.bg)
            .child(sidebar(s, t))
            .child(main);
        match import_panel::overlay(s, cx, t) {
            Some(panel) => shell.child(panel),
            None => shell,
        }
    };
    if let Some(layer) = toasts_layer(s, t) {
        app = app.child(layer);
    }
    app
}

/// Scrollable page wrapper for Home, Projects and Settings (Library owns its own scroll
/// viewport so its rows can be virtualized).
pub fn page(key: &'static str, t: &Palette, content: El) -> El {
    col()
        .key(key)
        .w_full()
        .h_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .fill(t.bg)
        .scroll(ScrollSpec::default())
        .child(
            col()
                .key("page-body")
                .w_full()
                .padding(PAGE_PAD)
                .gap(24.0)
                .child(content),
        )
}

// ----- Toasts -------------------------------------------------------------------------------

fn toasts_layer(s: &AppState, t: &Palette) -> Option<El> {
    if s.toasts.is_empty() {
        return None;
    }
    let mut stack = col()
        .key("toasts")
        .pin(None, None, Some(24.0), Some(24.0))
        .items_end()
        .gap(8.0)
        .max_w(400.0);
    for toast in &s.toasts {
        let dot = match toast.level {
            ToastLevel::Success => t.success,
            ToastLevel::Warning => t.warning,
            ToastLevel::Error => t.danger,
            ToastLevel::Info => t.focus,
        };
        stack = stack.child(
            row()
                .key(format!("toast-{}", toast.id))
                .role("status")
                .w_fit()
                .max_w(400.0)
                .items_center()
                .gap(10.0)
                .px(14.0)
                .py(11.0)
                .radius(R_CARD)
                .fill(t.surface_high)
                .border(1.0, t.border)
                .shadow(10.0, 28.0, t.shadow)
                .child(el().size(8.0, 8.0).radius(4.0).fill(dot))
                .child(
                    text(toast.message.clone())
                        .font(ts::BODY_MEDIUM)
                        .color(t.text)
                        .wrap()
                        .max_w(340.0),
                ),
        );
    }
    Some(stack)
}

// ----- Shared widgets -----------------------------------------------------------------------

/// Visual family of a button.
#[derive(Clone, Copy)]
pub enum BtnKind {
    /// Focus fill: confirms/proceeds (Resume, Open Capture, Create project).
    Focus,
    /// Signal fill: confirms starting a recording (region picker "Start recording").
    Signal,
    /// Raised graphite surface with a hairline border (Pause, Refresh, Reveal).
    Neutral,
    /// Text-only destructive action (Cancel recording, Delete).
    GhostDanger,
}

struct BtnStyle {
    fill: Color,
    border: Option<Color>,
    fg: Color,
    hover: Option<Color>,
}

fn btn_style(kind: BtnKind, enabled: bool, t: &Palette) -> BtnStyle {
    if !enabled {
        return BtnStyle {
            fill: t.surface_high,
            border: Some(t.border),
            fg: t.text_muted,
            hover: None,
        };
    }
    match kind {
        BtnKind::Focus => BtnStyle {
            fill: t.focus,
            border: None,
            fg: t.ink_dark,
            hover: Some(t.ink_dark.alpha(0.18)),
        },
        BtnKind::Signal => BtnStyle {
            fill: t.signal,
            border: None,
            fg: t.ink,
            hover: Some(t.ink.alpha(0.14)),
        },
        BtnKind::Neutral => BtnStyle {
            fill: t.surface_high,
            border: Some(t.border),
            fg: t.text,
            hover: Some(t.press),
        },
        BtnKind::GhostDanger => BtnStyle {
            fill: Color::TRANSPARENT,
            border: None,
            fg: t.danger,
            hover: Some(t.danger_soft),
        },
    }
}

fn button(
    key: impl Into<String>,
    label: &str,
    kind: BtnKind,
    enabled: bool,
    small: bool,
    t: &Palette,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let style = btn_style(kind, enabled, t);
    let mut b = el()
        .key(key.into())
        .role("button")
        .label(label)
        .focusable(enabled)
        .h(if small { CONTROL_H_SM } else { CONTROL_H })
        .px(if small { 11.0 } else { 16.0 })
        .radius(R_CONTROL)
        .items_center()
        .justify_center()
        .fill(style.fill)
        .focus_ring(2.0, 2.0, t.focus_ring)
        .press_on_return()
        .child(
            text(label)
                .font(if small {
                    ts::CAPTION_MEDIUM
                } else {
                    ts::BUTTON
                })
                .color(style.fg),
        );
    if let Some(border) = style.border {
        b = b.border(1.0, border);
    }
    if let Some(hover) = style.hover {
        b = b.hover(hover);
    }
    if enabled {
        b.cursor(Cursor::Pointer).on_press(on_press)
    } else {
        b.disabled(true).opacity(0.55)
    }
}

/// Standard 36 pt button.
pub fn btn(
    key: impl Into<String>,
    label: &str,
    kind: BtnKind,
    enabled: bool,
    t: &Palette,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    button(key, label, kind, enabled, false, t, on_press)
}

/// Compact 30 pt button for row actions.
pub fn btn_small(
    key: impl Into<String>,
    label: &str,
    kind: BtnKind,
    enabled: bool,
    t: &Palette,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    button(key, label, kind, enabled, true, t, on_press)
}

/// Handler shared by the segment bars.
type PickHandler = Rc<dyn Fn(&mut AppState, &mut Tx, usize)>;

fn segment_bar(options: &[(String, &str, bool)], t: &Palette, on_pick: PickHandler) -> El {
    let mut bar = row()
        .h(CONTROL_H)
        .padding(3.0)
        .gap(2.0)
        .radius(R_CONTROL)
        .fill(t.bg)
        .border(1.0, t.border)
        .items_center();
    for (index, (key, label, selected)) in options.iter().enumerate() {
        let selected = *selected;
        let pick = Rc::clone(&on_pick);
        let mut seg = el()
            .key(key.clone())
            .role("button")
            .label(*label)
            .a11y_selected(selected)
            .focusable(true)
            .h(28.0)
            .px(11.0)
            .items_center()
            .justify_center()
            .cursor(Cursor::Pointer)
            .focus_ring(2.0, 1.0, t.focus_ring)
            .press_on_return()
            .fill(if selected {
                t.focus_soft
            } else {
                Color::TRANSPARENT
            })
            .hover(if selected {
                Color::TRANSPARENT
            } else {
                t.hover
            })
            .on_press(move |s: &mut AppState, tx: &mut Tx| pick(s, tx, index))
            .child(
                text(*label)
                    .font(if selected {
                        ts::SEGMENT_ON
                    } else {
                        ts::SEGMENT
                    })
                    .color(if selected { t.text } else { t.text_muted }),
            );
        if selected {
            seg = seg.border(1.0, t.focus_line);
        }
        bar = bar.child(seg);
    }
    bar
}

/// Segmented control: `options` are `(key, label, selected)` in display order.
pub fn segmented(
    options: &[(&str, &str, bool)],
    t: &Palette,
    on_pick: impl Fn(&mut AppState, &mut Tx, usize) + 'static,
) -> El {
    let owned: Vec<(String, &str, bool)> = options
        .iter()
        .map(|(key, label, selected)| ((*key).to_string(), *label, *selected))
        .collect();
    segment_bar(&owned, t, Rc::new(on_pick))
}

/// [`segmented`] with owned keys, for controls whose keys are built from a prefix
/// (`ed-vol-mic-50`, `ed-crop-50`, …).
pub fn segmented_keys(
    options: &[(String, &str, bool)],
    t: &Palette,
    on_pick: impl Fn(&mut AppState, &mut Tx, usize) + 'static,
) -> El {
    segment_bar(options, t, Rc::new(on_pick))
}

/// Shortcut hint chip (JetBrains Mono).
pub fn kbd(label: &str, t: &Palette) -> El {
    el().px(7.0)
        .py(3.0)
        .radius(5.0)
        .fill(t.surface_high)
        .border(1.0, t.border)
        .child(text(label).font(ts::MONO_SMALL).color(t.text_muted))
}

/// Uppercase mono kind badge.
pub fn badge(label: &str, fg: Color, bg: Color) -> El {
    el().px(7.0)
        .py(3.0)
        .radius(4.0)
        .fill(bg)
        .child(text(label).font(ts::MONO_BADGE).color(fg))
}

/// Accent tile with the screen-frame glyph shared by the region actions and the picker bar:
/// a rounded soft-filled square holding an accent screen outline with its centre dot.
pub fn frame_tile(accent: Color, soft: Color, size: f32) -> El {
    let glyph_w = (size * 0.5).round();
    let glyph_h = (size * 0.36).round();
    let dot = (glyph_h * 0.46).round();
    el().size(size, size)
        .min_w(size)
        .radius(10.0)
        .fill(soft)
        .center()
        .child(
            el().size(glyph_w, glyph_h)
                .radius(3.0)
                .border(1.5, accent)
                .center()
                .child(el().size(dot, dot).radius(dot / 2.0).fill(accent)),
        )
}

/// Select-like picker button with a caption row (title left, hint right) and the value inside.
pub fn picker(
    key: &str,
    title: &str,
    value: &str,
    hint: &str,
    t: &Palette,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    col()
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .gap(8.0)
                .child(text(title.to_string()).font(ts::LABEL).color(t.text_muted))
                .child(
                    text(hint.to_string())
                        .font(ts::CAPTION_MEDIUM)
                        .color(t.focus_text),
                ),
        )
        .child(
            el().key(key)
                .role("button")
                .label(format!("{title}: {value}"))
                .a11y_value(value)
                .focusable(true)
                .w_full()
                .h(CONTROL_H)
                .px(12.0)
                .items_center()
                .radius(R_CONTROL)
                .fill(t.surface_high)
                .border(1.0, t.border)
                .hover(t.press)
                .cursor(Cursor::Pointer)
                .focus_ring(2.0, 2.0, t.focus_ring)
                .press_on_return()
                .on_press(on_press)
                .child(
                    text(value.to_string())
                        .font(ts::BODY_MEDIUM)
                        .color(t.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                ),
        )
}

/// Toggle switch bound to `AppState`.
pub fn switch(
    key: &str,
    label: &str,
    on: bool,
    t: &Palette,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    el().key(key)
        .role("switch")
        .label(label)
        .checked(on)
        .focusable(true)
        .size(40.0, 24.0)
        .radius(12.0)
        .fill(if on { t.focus } else { t.surface_high })
        .border(1.0, if on { t.focus } else { t.border })
        .cursor(Cursor::Pointer)
        .focus_ring(2.0, 2.0, t.focus_ring)
        .press_on_return()
        .on_press(on_press)
        .child(
            el().size(16.0, 16.0)
                .radius(8.0)
                .fill(if on { t.ink_dark } else { t.text_muted })
                .absolute(if on { 20.0 } else { 3.0 }, 3.0)
                .motion(motion::SNAPPY),
        )
}

/// Shared single-line text field bound to a `TextEdit` in `AppState`.
pub fn field_input(
    key: &str,
    label: &str,
    placeholder: &str,
    edit: &TextEdit,
    lens: fn(&mut AppState) -> &mut TextEdit,
    t: &Palette,
) -> El {
    text_input(edit, ts::BODY)
        .key(key)
        .label(label)
        .color(t.text)
        .fill(Color::TRANSPARENT)
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .h(34.0)
        .single_line()
        .align_y(Align::Center)
        .placeholder(placeholder, t.text_muted)
        .caret(t.focus, t.focus_select)
        .on_edit(lens)
        .on_input_change(|s: &mut AppState, _tx: &mut Tx| s.bump())
}
