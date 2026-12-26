//! Sidebar shell, bottom status chip and the startup failure banner.

use rune::{Color, Cursor, El, Tx, col, el, row, spacer, text};
use rustycorder_app::RecordingState;

use crate::state::{AppState, Screen};
use crate::theme::{
    Palette, format_timecode,
    metrics::{PAGE_PAD, R_CARD, R_CONTROL, SIDEBAR_W},
    state_color, state_label, ts,
};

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
    let mut nav = col().key("nav").w_full().gap(4.0).mt(28.0);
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
                .h(36.0)
                .items_center()
                .gap(8.0)
                .pl(8.0)
                .pr(10.0)
                .radius(R_CONTROL)
                .fill(if selected {
                    t.surface_high
                } else {
                    Color::TRANSPARENT
                })
                .hover(if selected {
                    Color::TRANSPARENT
                } else {
                    t.hover
                })
                .cursor(Cursor::Pointer)
                .focus_ring(2.0, 2.0, t.focus)
                .press_on_return()
                .on_press(move |s: &mut AppState, _tx: &mut Tx| s.go(screen))
                .child(el().size(3.0, 14.0).radius(1.5).fill(if selected {
                    t.signal
                } else {
                    Color::TRANSPARENT
                }))
                .child(text(item.index).font(ts::MONO_SMALL).color(if selected {
                    t.signal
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

    let mut side = col()
        .key("sidebar")
        .w(SIDEBAR_W)
        .min_w(SIDEBAR_W)
        .h_full()
        .fill(t.surface)
        .border_sides([0.0, 1.0, 0.0, 0.0], t.border)
        .px(14.0)
        .pt(20.0)
        .pb(16.0)
        .child(
            row()
                .key("brand")
                .w_full()
                .items_center()
                .gap(10.0)
                .child(
                    el().size(32.0, 32.0)
                        .radius(9.0)
                        .fill(t.surface_high)
                        .border(1.0, t.border)
                        .center()
                        .child(el().size(10.0, 10.0).radius(5.0).fill(t.signal)),
                )
                .child(
                    col()
                        .gap(1.0)
                        .min_w(0.0)
                        .child(text("Rustycorder").font(ts::BRAND).color(t.text))
                        .child(
                            text("Local · no cloud")
                                .font(ts::CAPTION)
                                .color(t.text_muted)
                                .truncate(),
                        ),
                ),
        )
        .child(nav)
        .child(spacer())
        .child(status_chip(s, t));
    let footer_text = if s.demo {
        text("Demo data · synthetic")
            .font(ts::CAPTION)
            .color(t.text_muted)
    } else {
        text("v0.1.0 · local-only")
            .font(ts::MONO_SMALL)
            .color(t.text_muted)
    };
    side = side.child(el().w_full().mt(10.0).items_center().child(footer_text));
    side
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
        .fill(t.bg)
        .border(1.0, t.border)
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
