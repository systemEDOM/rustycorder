//! Project repository: create, list, fetch, update and soft-delete projects.

use rusqlite::{OptionalExtension, Row, params};

use crate::db::Db;
use crate::error::StoreError;
use crate::models::{Project, normalize_project_name, validate_description};

const PROJECT_COLUMNS: &str = "id, name, description, created_at_ms, updated_at_ms, deleted_at_ms";

fn map_project_row(row: &Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        id: row.get(0)?,
        name: row.get(1)?,
        description: row.get(2)?,
        created_at_ms: row.get(3)?,
        updated_at_ms: row.get(4)?,
        deleted_at_ms: row.get(5)?,
    })
}

impl Db {
    /// Creates a live project. `name` is trimmed and validated (1..=120 chars);
    /// `description` may be empty (at most 2000 chars).
    pub fn create_project(
        &mut self,
        name: &str,
        description: &str,
        now_ms: i64,
    ) -> Result<Project, StoreError> {
        let name = normalize_project_name(name)?;
        validate_description(description)?;
        let project = Project {
            id: rustycorder_core::new_id(),
            name: name.to_owned(),
            description: description.to_owned(),
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
            deleted_at_ms: None,
        };
        self.conn.execute(
            "INSERT INTO projects (id, name, description, created_at_ms, updated_at_ms, deleted_at_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5, NULL)",
            params![
                project.id,
                project.name,
                project.description,
                project.created_at_ms,
                project.updated_at_ms
            ],
        )?;
        Ok(project)
    }

    /// Lists projects ordered by `updated_at_ms DESC, id DESC`.
    ///
    /// Soft-deleted projects are included only when `include_deleted` is true.
    pub fn list_projects(&self, include_deleted: bool) -> Result<Vec<Project>, StoreError> {
        let sql = if include_deleted {
            format!("SELECT {PROJECT_COLUMNS} FROM projects ORDER BY updated_at_ms DESC, id DESC")
        } else {
            format!(
                "SELECT {PROJECT_COLUMNS} FROM projects WHERE deleted_at_ms IS NULL \
                 ORDER BY updated_at_ms DESC, id DESC"
            )
        };
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], map_project_row)?;
        let projects = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(projects)
    }

    /// Fetches a project by id, including soft-deleted rows (check `deleted_at_ms`).
    pub fn get_project(&self, id: &str) -> Result<Option<Project>, StoreError> {
        let sql = format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE id = ?1");
        let project = self
            .conn
            .query_row(&sql, [id], map_project_row)
            .optional()?;
        Ok(project)
    }

    /// Updates the name and description of a live project.
    ///
    /// Returns [`StoreError::NotFound`] when the project does not exist or is soft-deleted.
    pub fn update_project(
        &mut self,
        id: &str,
        name: &str,
        description: &str,
        now_ms: i64,
    ) -> Result<Project, StoreError> {
        let name = normalize_project_name(name)?;
        validate_description(description)?;
        let changed = self.conn.execute(
            "UPDATE projects SET name = ?1, description = ?2, updated_at_ms = ?3 \
             WHERE id = ?4 AND deleted_at_ms IS NULL",
            params![name, description, now_ms, id],
        )?;
        if changed == 0 {
            return Err(StoreError::NotFound(format!("project {id}")));
        }
        self.get_project(id)?
            .ok_or_else(|| StoreError::NotFound(format!("project {id}")))
    }

    /// Soft-deletes a project and returns its live assets to quick captures.
    ///
    /// In one transaction: marks the project deleted and sets `project_id = NULL`
    /// plus `updated_at_ms = now_ms` on every non-deleted asset of the project.
    /// Assets and their files are never deleted here. Returns `false` when there
    /// is no live project with that id.
    pub fn soft_delete_project(&mut self, id: &str, now_ms: i64) -> Result<bool, StoreError> {
        let tx = self.conn.transaction()?;
        let changed = tx.execute(
            "UPDATE projects SET deleted_at_ms = ?1, updated_at_ms = ?1 \
             WHERE id = ?2 AND deleted_at_ms IS NULL",
            params![now_ms, id],
        )?;
        if changed == 0 {
            return Ok(false);
        }
        tx.execute(
            "UPDATE assets SET project_id = NULL, updated_at_ms = ?1 \
             WHERE project_id = ?2 AND deleted_at_ms IS NULL",
            params![now_ms, id],
        )?;
        tx.commit()?;
        Ok(true)
    }
}
