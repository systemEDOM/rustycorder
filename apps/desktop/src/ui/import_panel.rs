//! Import preview overlay for `.rcproj` bundles (M3-06 UI): a scrim + dialog card listing the
//! plan's projects, asset dispositions by category, edits/presets and warnings, with
//! Confirm ("Import") and Cancel. Rendered above the Projects screen and under toasts.

use rune::{Color, Cx, El, col, el, row, text};
use rustycorder_app::{ImportDisposition, ImportPlan};

use super::{BtnKind, badge, btn};
use crate::bundles::{
    disposition_badge, disposition_counts, disposition_label, disposition_summary, short_bundle_id,
};
use crate::state::AppState;
use crate::theme::{Palette, format_mb, ts};

/// Widest the dialog grows; narrower windows shrink it with a 24 pt margin per side.
const PANEL_W: f32 = 560.0;
/// Project rows listed before collapsing the rest into "+N more".
const MAX_PROJECT_ROWS: usize = 4;
/// Asset rows listed before collapsing the rest into "+N more".
const MAX_ASSET_ROWS: usize = 5;

/// Full-window scrim with the dialog card, or `None` when no import preview is open.
pub fn overlay(s: &AppState, cx: &mut Cx<AppState>, t: &Palette) -> Option<El> {
    let flow = s.import_flow.as_ref()?;
    let (win_w, win_h) = cx.window_size();
    let width = (win_w - 48.0).clamp(320.0, PANEL_W);
    let max_h = (win_h - 48.0).max(240.0);
    let plan = &flow.plan;
    let busy = flow.busy;

    let mut panel = col()
        .key("import-panel")
        .role("dialog")
        .label("Import bundle")
        .modal(true, |s: &mut AppState| s.cancel_import())
        .w(width)
        .max_h(max_h)
        .padding(20.0)
        .gap(12.0)
        .radius(14.0)
        .fill(t.surface)
        .border(1.0, t.border)
        .shadow(24.0, 64.0, t.shadow)
        .child(header(plan, t))
        .child(counts_row(plan, t))
        .child(projects_block(plan, t))
        .child(assets_block(plan, t));
    if !plan.warnings.is_empty() {
        panel = panel.child(warnings_block(plan, t));
    }
    panel = panel.child(
        row()
            .w_full()
            .justify_end()
            .gap(8.0)
            .items_center()
            .child(btn(
                "import-cancel",
                "Cancel",
                BtnKind::Neutral,
                !busy,
                t,
                |s: &mut AppState, _tx: &mut rune::Tx| s.cancel_import(),
            ))
            .child(btn(
                "import-confirm",
                if busy { "Importing…" } else { "Import" },
                BtnKind::Focus,
                !busy,
                t,
                |s: &mut AppState, tx: &mut rune::Tx| s.confirm_import(tx),
            )),
    );

    Some(
        el().key("import-scrim")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(t.scrim)
            .center()
            .child(panel),
    )
}

fn header(plan: &ImportPlan, t: &Palette) -> El {
    let meta = format!(
        "bundle {} · {} · app {} · exported {}",
        short_bundle_id(&plan.bundle_id),
        plan.scope,
        plan.app_version,
        plan.exported_at
    );
    row()
        .key("import-head")
        .w_full()
        .items_center()
        .gap(12.0)
        .child(
            el().size(36.0, 36.0)
                .min_w(36.0)
                .radius(10.0)
                .fill(t.focus_soft)
                .center()
                .child(
                    el().size(16.0, 12.0)
                        .radius(3.0)
                        .border(1.5, t.focus)
                        .center()
                        .child(el().size(4.0, 4.0).radius(2.0).fill(t.focus)),
                ),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text("Import bundle")
                        .key("import-title")
                        .font(ts::TITLE)
                        .color(t.text),
                )
                .child(
                    text(meta)
                        .key("import-meta")
                        .font(ts::MONO_SMALL)
                        .color(t.text_muted)
                        .truncate(),
                ),
        )
}

fn counts_row(plan: &ImportPlan, t: &Palette) -> El {
    let counts = disposition_counts(plan);
    row()
        .key("import-counts")
        .a11y_value(disposition_summary(counts))
        .w_full()
        .gap(6.0)
        .items_center()
        .flex_wrap()
        .child(
            text(format!("New: {}", counts.new))
                .key("import-count-new")
                .font(ts::BODY_MEDIUM)
                .color(t.success),
        )
        .child(text("·").font(ts::BODY_MEDIUM).color(t.text_muted))
        .child(
            text(format!("Already present: {}", counts.present))
                .key("import-count-present")
                .font(ts::BODY_MEDIUM)
                .color(t.text_muted),
        )
        .child(text("·").font(ts::BODY_MEDIUM).color(t.text_muted))
        .child(
            text(format!("Conflicts renamed: {}", counts.renamed))
                .key("import-count-renamed")
                .font(ts::BODY_MEDIUM)
                .color(t.warning),
        )
}

fn section_label(label: &str, t: &Palette) -> El {
    text(label).font(ts::CAPTION_MEDIUM).color(t.text_muted)
}

fn disposition_colors(disposition: ImportDisposition, t: &Palette) -> (Color, Color) {
    match disposition {
        ImportDisposition::New => (t.success, t.success_soft),
        ImportDisposition::AlreadyPresent => (t.text_muted, t.surface_high),
        ImportDisposition::ConflictRenamed => (t.warning, t.warning_soft),
    }
}

fn projects_block(plan: &ImportPlan, t: &Palette) -> El {
    let mut block = col()
        .key("import-projects")
        .w_full()
        .gap(4.0)
        .child(section_label("Projects", t));
    if plan.projects.is_empty() {
        return block.child(
            text("No projects in this bundle")
                .font(ts::BODY_SMALL)
                .color(t.text_muted),
        );
    }
    for project in plan.projects.iter().take(MAX_PROJECT_ROWS) {
        let (color, _) = disposition_colors(project.disposition, t);
        block = block.child(
            row()
                .key(format!("import-project-{}", project.source_id))
                .w_full()
                .items_center()
                .gap(8.0)
                .child(
                    text(project.name.clone())
                        .font(ts::BODY_SMALL)
                        .color(t.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    text(disposition_label(project.disposition))
                        .font(ts::CAPTION_MEDIUM)
                        .color(color),
                ),
        );
    }
    let hidden = plan.projects.len().saturating_sub(MAX_PROJECT_ROWS);
    if hidden > 0 {
        block = block.child(
            text(format!("+{hidden} more"))
                .font(ts::CAPTION)
                .color(t.text_muted),
        );
    }
    block
}

fn assets_block(plan: &ImportPlan, t: &Palette) -> El {
    let mut block = col().key("import-assets").w_full().gap(4.0).child(
        row()
            .w_full()
            .items_center()
            .justify_between()
            .gap(8.0)
            .child(section_label("Assets", t))
            .child(
                text(format!("Edits: {} · Presets: {}", plan.edits, plan.presets))
                    .key("import-extra")
                    .font(ts::MONO_SMALL)
                    .color(t.text_muted),
            ),
    );
    for asset in plan.assets.iter().take(MAX_ASSET_ROWS) {
        let (fg, bg) = disposition_colors(asset.disposition, t);
        block = block.child(
            row()
                .key(format!("import-asset-{}", asset.source_id))
                .w_full()
                .items_center()
                .gap(8.0)
                .child(badge(disposition_badge(asset.disposition), fg, bg))
                .child(
                    text(asset.name.clone())
                        .font(ts::BODY_SMALL)
                        .color(if asset.disposition == ImportDisposition::AlreadyPresent {
                            t.text_muted
                        } else {
                            t.text
                        })
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    text(format_mb(asset.bytes))
                        .font(ts::MONO_SMALL)
                        .color(t.text_muted),
                ),
        );
    }
    let hidden = plan.assets.len().saturating_sub(MAX_ASSET_ROWS);
    if hidden > 0 {
        block = block.child(
            text(format!("+{hidden} more"))
                .font(ts::CAPTION)
                .color(t.text_muted),
        );
    }
    block
}

fn warnings_block(plan: &ImportPlan, t: &Palette) -> El {
    let mut block = col().key("import-warnings").w_full().gap(3.0);
    for warning in plan.warnings.iter().take(3) {
        block = block.child(
            row()
                .w_full()
                .items_start()
                .gap(6.0)
                .child(el().size(6.0, 6.0).mt(5.0).radius(3.0).fill(t.warning))
                .child(
                    text(warning.clone())
                        .font(ts::CAPTION)
                        .color(t.text_muted)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                ),
        );
    }
    let hidden = plan.warnings.len().saturating_sub(3);
    if hidden > 0 {
        block = block.child(
            text(format!("+{hidden} more warnings"))
                .font(ts::CAPTION)
                .color(t.text_muted),
        );
    }
    block
}
