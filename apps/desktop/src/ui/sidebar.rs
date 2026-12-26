//! Sidebar shell, brand header, bottom status chip, footer omsoft.com.mx credit and the startup
//! failure banner.
//!
//! The rail is always brand navy (`t.sidebar()`) in both themes: white capture-loop mark,
//! the "Rustycorder" wordmark with the small, subdued "by OmSoft" credit right beside it on
//! the same line, a compact descriptor, azure selected-row wash and tick, a sunken status
//! chip whose dots stay semantic (recording red, paused amber), and a tiny "omsoft.com.mx"
//! link in the footer.

use rune::{Color, Cursor, El, Tx, col, el, row, spacer, text};
use rustycorder_app::RecordingState;

use super::brand::rail_mark;
use crate::state::{AppState, Screen};
use crate::theme::{
    Palette, format_timecode,
    metrics::{PAGE_PAD, R_CARD, R_CONTROL, SIDEBAR_W},
    state_color, state_label, ts,
};

/// Destination of the rail's brand credit link (opens in the default browser).
pub const OMSOFT_URL: &str = "https://omsoft.com.mx";
/// Visible text of the credit link.
pub const OMSOFT_LABEL: &str = "omsoft.com.mx";

// ----- Sidebar ------------------------------------------------------------------------------

struct NavItem {
    screen: Screen,
    key: &'static str,
    label: &'static str,
    index: &'static str,
}

const NAV_ITEMS: &[NavItem] = &[
    NavItem {
        screen: Screen::Home,
        key: "nav-home",
        label: "Home",
        index: "01",
    },
    NavItem {
        screen: Screen::Library,
        key: "nav-library",
        label: "Library",
        index: "02",
    },
    NavItem {
        screen: Screen::Projects,
        key: "nav-projects",
        label: "Projects",
        index: "03",
    },
    NavItem {
        screen: Screen::Settings,
        key: "nav-settings",
        label: "Settings",
        index: "04",
    },
];

pub fn sidebar(s: &AppState, t: &Palette) -> El {
    // The rail is brand navy in every theme; only its subtree gets the sidebar palette.
    let t = &t.sidebar();
    let mut nav = col().key("nav").w_full().gap(4.0).mt(18.0);
    for item in NAV_ITEMS {
        let selected = s.screen == item.screen;
        let screen = item.screen;
        nav = nav.child(
            el().key(item.key)
                .role("button")
                .label(item.label)
                .a11y_selected(selected)
                .focusable(true)
                .w_full()
                .h(38.0)
                .items_center()
                .gap(8.0)
                .pl(8.0)
                .pr(10.0)
                .radius(R_CONTROL)
                .fill(if selected {
                    t.focus_soft
                } else {
                    Color::TRANSPARENT
                })
                .border(
                    1.0,
                    if selected {
                        t.focus_line
                    } else {
                        Color::TRANSPARENT
                    },
                )
                .hover(if selected {
                    Color::TRANSPARENT
                } else {
                    t.hover
                })
                .press_fill(t.press)
                .cursor(Cursor::Pointer)
                .focus_ring(2.0, 2.0, t.focus_ring)
                .press_on_return()
                .on_press(move |s: &mut AppState, _tx: &mut Tx| s.go(screen))
                .child(el().size(3.0, 16.0).radius(1.5).fill(if selected {
                    t.accent
                } else {
                    Color::TRANSPARENT
                }))
                .child(text(item.index).font(ts::MONO_SMALL).color(if selected {
                    t.focus_text
                } else {
                    t.text_muted
                }))
                .child(
                    text(item.label)
                        .font(if selected {
                            ts::BODY_SEMI
                        } else {
                            ts::BODY_MEDIUM
                        })
                        .color(if selected { t.text } else { t.text_muted }),
                ),
        );
    }

    col()
        .key("sidebar")
        .role("complementary")
        .label("Sidebar")
        .w(SIDEBAR_W)
        .min_w(SIDEBAR_W)
        .h_full()
        .fill(t.bg)
        .border_sides([0.0, 1.0, 0.0, 0.0], t.border)
        .px(14.0)
        .pt(20.0)
        .pb(14.0)
        .child(brand_header(t))
        .child(nav)
        .child(spacer())
        .child(status_chip(s, t))
        .child(brand_credit(t))
        .child(sidebar_meta(s, t))
}

/// Rail header: white loop + bright-azure dot mark beside the "Rustycorder" wordmark
/// (Montserrat Bold), with the small, subdued "by OmSoft" credit on the wordmark's own
/// baseline right beside it and the compact descriptor underneath. The 232 pt rail leaves
/// 204 pt of content width: mark (30) + gap (6) + wordmark (~100) + gap (4) + credit (~60)
/// fits on one row at the natural type size, so the credit never wraps into its own line.
fn brand_header(t: &Palette) -> El {
    row()
        .key("brand")
        .w_full()
        .items_center()
        .gap(6.0)
        .child(rail_mark(30.0).key("brand-mark"))
        .child(
            col()
                .gap(0.0)
                .min_w(0.0)
                .child(
                    row()
                        .key("brand-line")
                        .items_baseline()
                        .gap(4.0)
                        .child(
                            text("Rustycorder")
                                .key("brand-wordmark")
                                .font(ts::BRAND)
                                .color(t.text),
                        )
                        .child(
                            text("by OmSoft")
                                .key("brand-by")
                                .font(ts::BYLINE)
                                .color(t.text_muted),
                        ),
                )
                .child(
                    text("Capture · local-only")
                        .font(ts::CAPTION)
                        .color(t.text_muted)
                        .truncate(),
                ),
        )
}

/// Footer credit: a tiny "omsoft.com.mx" link (opens the site in the default browser) above the
/// subdued "RustyTerm family" line. The link text aligns with the rail's text column while its
/// hit area and focus ring keep a little breathing room.
fn brand_credit(t: &Palette) -> El {
    col()
        .key("brand-credit")
        .w_full()
        .gap(2.0)
        .mt(10.0)
        .child(
            row().w_full().items_center().child(
                el().key("omsoft-link")
                    .href(OMSOFT_URL)
                    .label("omsoft.com.mx — opens in your browser")
                    .focusable(true)
                    .ml(-3.0)
                    .px(3.0)
                    .py(1.0)
                    .radius(3.0)
                    .hover(t.hover)
                    .press_fill(t.press)
                    .cursor(Cursor::Pointer)
                    .focus_ring(2.0, 1.0, t.focus_ring)
                    .press_on_return()
                    .child(text(OMSOFT_LABEL).font(ts::MONO_SMALL).color(t.focus_text)),
            ),
        )
        .child(
            text("RustyTerm family")
                .key("brand-family")
                .font(ts::CAPTION)
                .color(t.text_muted),
        )
}

fn sidebar_meta(s: &AppState, t: &Palette) -> El {
    let line = if s.demo {
        text("Demo data · synthetic")
            .font(ts::CAPTION)
            .color(t.text_muted)
    } else {
        text("v0.1.0 · local-only")
            .font(ts::MONO_SMALL)
            .color(t.text_muted)
    };
    el().key("sidebar-meta")
        .w_full()
        .mt(8.0)
        .items_center()
        .child(line)
}

fn status_chip(s: &AppState, t: &Palette) -> El {
    let state = s.snapshot.state;
    let color = state_color(state, t);
    let show_timer = matches!(state, RecordingState::Recording | RecordingState::Paused);
    let mut line = row()
        .key("status-chip")
        .w_full()
        .items_center()
        .gap(8.0)
        .child(el().size(8.0, 8.0).radius(4.0).fill(color))
        .child(text(state_label(state)).font(ts::LABEL).color(t.text))
        .child(spacer());
    if show_timer {
        line = line.child(
            text(format_timecode(s.snapshot.elapsed_ms))
                .font(ts::MONO_TIMER)
                .color(color),
        );
    }
    col()
        .w_full()
        .px(12.0)
        .py(10.0)
        .radius(R_CARD)
        .fill(t.press)
        .border(1.0, t.border_soft)
        .child(line)
}

// ----- Boot failure -------------------------------------------------------------------------

pub fn boot_error_view(message: &str, t: &Palette) -> El {
    col()
        .key("boot-error")
        .w_full()
        .h_full()
        .grow(1.0)
        .min_w(0.0)
        .fill(t.bg)
        .padding(PAGE_PAD)
        .center()
        .gap(12.0)
        .child(
            el().size(52.0, 52.0)
                .radius(14.0)
                .fill(t.danger_soft)
                .center()
                .child(text("!").font(ts::TITLE).color(t.danger)),
        )
        .child(
            text("Rustycorder couldn't open its data folder")
                .font(ts::TITLE)
                .color(t.text),
        )
        .child(
            text(message.to_string())
                .font(ts::MONO)
                .color(t.text_muted)
                .wrap()
                .max_w(560.0),
        )
        .child(
            text("Check that the folder is writable, then restart the app.")
                .font(ts::BODY)
                .color(t.text_muted),
        )
}
