//! Projects — optional grouping for recordings, presets and bundles. Quick captures never
//! need a project; deleting one returns its captures to Quick captures. The header also owns
//! the bundle actions (import `.rcproj`, export a library backup) and every row exports itself.

use rune::{El, Tx, col, el, row, text};
use rustycorder_app::Project;

use super::{BtnKind, btn, btn_small, field_input, page};
use crate::state::AppState;
use crate::theme::{Palette, metrics::R_CARD, ts};

pub fn view(s: &AppState, t: &Palette) -> El {
    let can_create = !s.project_name.text.trim().is_empty();
    let can_bundle = !s.bundle_busy && s.import_flow.is_none();
    let mut content = col()
        .key("projects-content")
        .w_full()
        .gap(20.0)
        .child(header(t, can_bundle))
        .child(create_row(s, t, can_create));
    if s.projects.is_empty() {
        content = content.child(empty_projects(t));
    } else {
        let mut list = col().key("project-list").w_full().gap(10.0);
        for project in &s.projects {
            list = list.child(project_card(project, !s.bundle_busy, t));
        }
        content = content.child(list);
    }
    page("screen-projects", t, content)
}

fn header(t: &Palette, can_bundle: bool) -> El {
    row()
        .key("projects-header")
        .w_full()
        .items_start()
        .justify_between()
        .gap(16.0)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .child(
                    text("Projects")
                        .key("projects-title")
                        .font(ts::DISPLAY)
                        .color(t.text),
                )
                .child(
                    text("Group recordings, presets and bundles when you need them — quick captures need no project.")
                        .font(ts::BODY)
                        .color(t.text_muted)
                        .wrap(),
                ),
        )
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(btn(
                    "bundle-import",
                    "Import bundle…",
                    BtnKind::Neutral,
                    can_bundle,
                    t,
                    |s: &mut AppState, tx: &mut Tx| s.on_import_bundle(tx),
                ))
                .child(btn(
                    "bundle-export-library",
                    "Export backup…",
                    BtnKind::Neutral,
                    can_bundle,
                    t,
                    |s: &mut AppState, tx: &mut Tx| s.on_export_backup(tx),
                )),
        )
}

fn input_box(key: &str, field: El, width: Option<f32>, t: &Palette) -> El {
    let mut b = el()
        .key(key)
        .h(36.0)
        .px(12.0)
        .items_center()
        .radius(crate::theme::metrics::R_CONTROL)
        .fill(t.bg)
        .border(1.0, t.border)
        .child(field);
    b = match width {
        Some(w) => b.w(w).min_w(w),
        None => b.grow(1.0).min_w(0.0),
    };
    b
}

fn create_row(s: &AppState, t: &Palette, can_create: bool) -> El {
    let name_field = field_input(
        "project-name-input",
        "Project name",
        "Project name",
        &s.project_name,
        |s: &mut AppState| &mut s.project_name,
        t,
    );
    let desc_field = field_input(
        "project-desc-input",
        "Description (optional)",
        "Description (optional)",
        &s.project_desc,
        |s: &mut AppState| &mut s.project_desc,
        t,
    );
    row()
        .key("project-create-row")
        .w_full()
        .items_center()
        .gap(10.0)
        .padding(14.0)
        .radius(R_CARD)
        .fill(t.surface)
        .border(1.0, t.border)
        .child(input_box("project-name-box", name_field, Some(220.0), t))
        .child(input_box("project-desc-box", desc_field, None, t))
        .child(btn(
            "project-create",
            "Create project",
            BtnKind::Focus,
            can_create,
            t,
            |s: &mut AppState, tx: &mut Tx| s.create_project(tx),
        ))
}

fn project_card(project: &Project, can_export: bool, t: &Palette) -> El {
    let id = project.id.clone();
    let export_id = project.id.clone();
    let export_name = project.name.clone();
    let description = if project.description.trim().is_empty() {
        "No description".to_string()
    } else {
        project.description.clone()
    };
    row()
        .key(format!("project-{}", project.id))
        .w_full()
        .items_center()
        .gap(14.0)
        .padding(16.0)
        .radius(R_CARD)
        .fill(t.surface)
        .border(1.0, t.border)
        .child(
            el().size(36.0, 36.0)
                .min_w(36.0)
                .radius(9.0)
                .fill(t.surface_high)
                .border(1.0, t.border)
                .center()
                .child(el().size(14.0, 11.0).radius(3.0).border(1.5, t.focus)),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(4.0)
                .child(
                    text(project.name.clone())
                        .font(ts::HEADING)
                        .color(t.text)
                        .truncate(),
                )
                .child(
                    text(description)
                        .font(ts::BODY_SMALL)
                        .color(t.text_muted)
                        .truncate(),
                ),
        )
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(btn_small(
                    format!("project-export-{}", project.id),
                    "Export .rcproj",
                    BtnKind::Neutral,
                    can_export,
                    t,
                    move |s: &mut AppState, tx: &mut Tx| {
                        s.on_export_project(export_id.clone(), export_name.clone(), tx);
                    },
                ))
                .child(btn_small(
                    format!("project-delete-{}", project.id),
                    "Delete",
                    BtnKind::GhostDanger,
                    true,
                    t,
                    move |s: &mut AppState, tx: &mut Tx| s.delete_project(id.clone(), tx),
                )),
        )
}

fn empty_projects(t: &Palette) -> El {
    col()
        .key("projects-empty")
        .w_full()
        .items_center()
        .gap(8.0)
        .padding(32.0)
        .radius(R_CARD)
        .fill(t.surface)
        .border(1.0, t.border)
        .border_dash(5.0, 4.0)
        .child(text("No projects yet").font(ts::TITLE).color(t.text))
        .child(
            text("Create one above to group recordings, presets and bundles. Everything else stays in Quick captures.")
                .font(ts::BODY_SMALL)
                .color(t.text_muted)
                .wrap()
                .max_w(460.0),
        )
}
