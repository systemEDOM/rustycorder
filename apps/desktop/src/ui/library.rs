//! Library — searchable, filterable, virtualized list of captures (`El::virtual_rows`).
//!
//! Search filters the already-loaded rows client-side (case-insensitive on the name); the kind
//! filter narrows by asset kind. Refreshing, deleting and revealing go through worker jobs.

use std::borrow::Cow;
use std::rc::Rc;

use rune::{Cursor, El, GrowthSpec, ScrollSpec, Tx, col, el, row, text};
use rustycorder_app::{Asset, AssetKind};

use super::{BtnKind, badge, btn, btn_small, field_input, segmented};
use crate::state::{AppState, KindFilter, Screen};
use crate::theme::{
    Palette, format_mb, format_timecode,
    metrics::{ASSET_ROW_H, ASSET_ROW_PITCH, PAGE_PAD, R_CARD, R_CONTROL},
    ts,
};

fn plural(count: usize, one: &str, many: &str) -> String {
    if count == 1 {
        one.to_string()
    } else {
        many.to_string()
    }
}

pub fn view(s: &AppState, t: &Palette) -> El {
    let indices = s.filtered_indices();
    let total = s.library.len();
    let shown = indices.len();
    let count_text = if !s.library_loaded {
        "Loading captures…".to_string()
    } else if shown == total {
        format!("{total} {}", plural(total, "capture", "captures"))
    } else {
        format!("{shown} of {total} captures")
    };

    let header = row()
        .key("library-header")
        .w_full()
        .items_start()
        .justify_between()
        .gap(16.0)
        .child(
            col()
                .gap(6.0)
                .child(
                    text("Library")
                        .key("library-title")
                        .font(ts::DISPLAY)
                        .color(t.text),
                )
                .child(text(count_text).font(ts::BODY).color(t.text_muted)),
        )
        .child(btn(
            "lib-refresh",
            "Refresh",
            BtnKind::Neutral,
            true,
            t,
            |s: &mut AppState, _tx: &mut Tx| s.refresh_library(),
        ));

    let filter = s.filter;
    let kinds = [
        ("lib-kind-all", "All", filter == KindFilter::All),
        (
            "lib-kind-recording",
            "Recordings",
            filter == KindFilter::Recordings,
        ),
        (
            "lib-kind-screenshot",
            "Screenshots",
            filter == KindFilter::Screenshots,
        ),
    ];
    let toolbar = row()
        .key("lib-toolbar")
        .w_full()
        .items_center()
        .gap(12.0)
        .child(search_box(s, t))
        .child(segmented(&kinds, t, |s: &mut AppState, _tx: &mut Tx, i| {
            let picked = match i {
                0 => KindFilter::All,
                1 => KindFilter::Recordings,
                _ => KindFilter::Screenshots,
            };
            s.set_filter(picked);
        }));

    let body = if !s.library_loaded {
        centered(
            "lib-loading",
            vec![text("Loading captures…").font(ts::BODY).color(t.text_muted)],
        )
    } else if total == 0 {
        empty_library(t)
    } else if shown == 0 {
        no_matches(t)
    } else {
        asset_list(t, Rc::new(indices))
    };

    col()
        .key("screen-library")
        .w_full()
        .h_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .fill(t.bg)
        .padding(PAGE_PAD)
        .gap(16.0)
        .child(header)
        .child(toolbar)
        .child(body)
}

fn centered(key: &'static str, children: Vec<El>) -> El {
    col()
        .key(key)
        .w_full()
        .grow(1.0)
        .center()
        .gap(10.0)
        .children(children)
}

fn empty_library(t: &Palette) -> El {
    centered(
        "lib-empty",
        vec![
            el().size(56.0, 56.0)
                .radius(14.0)
                .fill(t.surface)
                .border(1.0, t.border)
                .center()
                .child(el().size(24.0, 16.0).radius(4.0).border(1.5, t.focus)),
            text("No captures yet").font(ts::TITLE).color(t.text),
            text("Record your screen or take a screenshot and it will show up here.")
                .font(ts::BODY)
                .color(t.text_muted),
            el().mt(6.0).child(btn(
                "go-home",
                "Open Capture",
                BtnKind::Focus,
                true,
                t,
                |s: &mut AppState, _tx: &mut Tx| s.go(Screen::Home),
            )),
        ],
    )
}

fn no_matches(t: &Palette) -> El {
    centered(
        "lib-no-match",
        vec![
            text("No captures match your filters")
                .font(ts::TITLE)
                .color(t.text),
            text("Try a different name or switch the kind filter back to All.")
                .font(ts::BODY)
                .color(t.text_muted),
            el().mt(6.0).child(btn(
                "lib-clear-filters",
                "Clear filters",
                BtnKind::Neutral,
                true,
                t,
                |s: &mut AppState, _tx: &mut Tx| s.clear_filters(),
            )),
        ],
    )
}

fn search_box(s: &AppState, t: &Palette) -> El {
    let field = field_input(
        "lib-search",
        "Search captures by name",
        "Search by name",
        &s.search,
        |s: &mut AppState| &mut s.search,
        t,
    );
    // Grows up to 340 pt on wide windows and gives room back to the kind filter when narrow.
    let mut box_row = row()
        .key("lib-search-box")
        .grow(1.0)
        .max_w(340.0)
        .min_w(160.0)
        .h(36.0)
        .items_center()
        .gap(6.0)
        .px(12.0)
        .radius(R_CONTROL)
        .fill(t.surface)
        .border(1.0, t.border)
        .child(field);
    if !s.search.text.is_empty() {
        box_row = box_row.child(
            el().key("lib-search-clear")
                .role("button")
                .label("Clear search")
                .focusable(true)
                .px(6.0)
                .py(3.0)
                .radius(4.0)
                .cursor(Cursor::Pointer)
                .hover(t.hover)
                .focus_ring(2.0, 1.0, t.focus_ring)
                .press_on_return()
                .on_press(|s: &mut AppState, _tx: &mut Tx| s.clear_search())
                .child(text("Clear").font(ts::CAPTION_MEDIUM).color(t.focus_text)),
        );
    }
    box_row
}

fn asset_list(t: &Palette, indices: Rc<Vec<usize>>) -> El {
    let count = indices.len();
    let keys_idx = Rc::clone(&indices);
    let build_idx = Rc::clone(&indices);
    let palette = *t;
    col()
        .key("lib-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(
            col()
                .key("lib-list")
                .w_full()
                .gap(ASSET_ROW_PITCH - ASSET_ROW_H)
                .growth(GrowthSpec::default())
                .virtual_rows(
                    count,
                    ASSET_ROW_PITCH,
                    move |s: &AppState, i| {
                        Cow::Owned(format!("asset-{}", s.library[keys_idx[i]].id))
                    },
                    move |s: &AppState, i| asset_row(&palette, &s.library[build_idx[i]]),
                ),
        )
}

fn tile(asset: &Asset, t: &Palette) -> El {
    let glyph = match asset.kind {
        AssetKind::Recording => el().size(12.0, 12.0).radius(3.0).fill(t.signal),
        AssetKind::Screenshot => el().size(20.0, 14.0).radius(3.0).border(1.5, t.focus),
    };
    el().size(64.0, 40.0)
        .min_w(64.0)
        .radius(6.0)
        .fill(t.bg)
        .border(1.0, t.border)
        .center()
        .child(glyph)
}

/// Mono meta line: `h264 · aac · 01:12 · 2560×1440 · 80.3 MB` for recordings and
/// `2560×1440 · 1.8 MB` for screenshots (codec names only appear when the row has them).
fn meta_line(asset: &Asset) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(codec) = &asset.vcodec {
        parts.push(codec.clone());
    }
    if let Some(codec) = &asset.acodec {
        parts.push(codec.clone());
    }
    if asset.kind == AssetKind::Recording
        && let Some(ms) = asset.duration_ms
    {
        parts.push(format_timecode(ms.max(0) as u64));
    }
    if let (Some(w), Some(h)) = (asset.width, asset.height) {
        parts.push(format!("{w}×{h}"));
    }
    parts.push(format_mb(asset.bytes));
    parts.join(" · ")
}

fn asset_row(t: &Palette, asset: &Asset) -> El {
    let (kind_label, kind_fg, kind_bg) = match asset.kind {
        AssetKind::Recording => ("RECORDING", t.signal, t.signal_soft),
        AssetKind::Screenshot => ("SCREENSHOT", t.focus_text, t.focus_soft),
    };
    let reveal_id = asset.id.clone();
    let delete_id = asset.id.clone();
    let mut actions = row().gap(8.0);
    // Only recordings can be opened in the editor; screenshots have no Edit action.
    if asset.kind == AssetKind::Recording {
        let edit_id = asset.id.clone();
        actions = actions.child(btn_small(
            format!("lib-edit-{}", asset.id),
            "Edit",
            BtnKind::Focus,
            true,
            t,
            move |s: &mut AppState, tx: &mut Tx| s.open_editor_for(edit_id.clone(), tx),
        ));
    }
    let actions = actions
        .child(btn_small(
            format!("lib-reveal-{}", asset.id),
            "Reveal",
            BtnKind::Neutral,
            true,
            t,
            move |s: &mut AppState, tx: &mut Tx| s.reveal_asset(reveal_id.clone(), tx),
        ))
        .child(btn_small(
            format!("lib-delete-{}", asset.id),
            "Delete",
            BtnKind::GhostDanger,
            true,
            t,
            move |s: &mut AppState, tx: &mut Tx| s.delete_asset(delete_id.clone(), tx),
        ));
    row()
        .key(format!("asset-{}", asset.id))
        .w_full()
        .h(ASSET_ROW_H)
        .items_center()
        .gap(14.0)
        .px(14.0)
        .radius(R_CARD)
        .fill(t.surface)
        .border(1.0, t.border)
        .hover(t.hover)
        .child(tile(asset, t))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(5.0)
                .child(
                    row()
                        .items_center()
                        .gap(10.0)
                        .child(badge(kind_label, kind_fg, kind_bg))
                        .child(
                            text(asset.name.clone())
                                .font(ts::BODY_SEMI)
                                .color(t.text)
                                .grow(1.0)
                                .min_w(0.0)
                                .truncate(),
                        ),
                )
                .child(
                    text(meta_line(asset))
                        .font(ts::MONO)
                        .color(t.text_muted)
                        .truncate(),
                ),
        )
        .child(actions)
}
