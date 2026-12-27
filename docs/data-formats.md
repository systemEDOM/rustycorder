# Data formats — RustyCorder

Canonical definitions for the on-disk library, SQLite schema, EDL, presets, bundle format and import rules.
Changing anything here means updating this file and adding/altering migrations in the same PR. Format versions
are never silently broken: a newer app reads the current version, and version bumps document the reader
compatibility window.

## 1. Runtime layout

```
Installed                              Portable (portable.txt beside exe, or writable data\ beside exe)
%LOCALAPPDATA%\RustyCorder\            <exe_dir>\data\
  rustycorder.db  (+ -wal, -shm)         rustycorder.db
  thumbnails\                            thumbnails\
  logs\rustycorder.log                   logs\rustycorder.log
  updater-state.json (M6)                updater-state.json (M6)

Library root (default %USERPROFILE%\Videos\RustyCorder; portable default <data_dir>\library; user-configurable)
  recordings\<asset-id>\<slug>.mp4        final shareable recording (H.264/AAC, +faststart)
  recordings\<asset-id>\work\seg-0001.mkv working segments kept for editing / recovery
  recordings\<asset-id>\work\cam.mkv      webcam track when recorded separately
  screenshots\Screenshot_YYYY-MM-DD_HH-MM-SS.png   (collision suffix -2, -3, …)
  thumbnails\<asset-id>.jpg               cache, regenerable, never exported as source of truth
  trash\<asset-id>\…                      soft-deleted files; purged after retention or on manual empty
```

- SQLite DB stores **library-relative** paths (forward slashes). Moving the library is a job that updates
  paths inside one transaction. The DB never stores absolute paths.
- `thumbnails\` in the data dir is a cache for library thumbnails; it can be deleted at any time.
- `RUSTYCORDER_DATA_DIR` overrides the data dir for tests/dev only (never used in production flows).
- Real user data is private: never read it in tests or agent sessions.

## 2. SQLite

- Engine: `rusqlite` (bundled SQLite), one write connection owned by the store worker thread. Pragmas on
  open: `foreign_keys=ON`, `journal_mode=WAL`, `synchronous=NORMAL`, `busy_timeout=5000`.
- Migrations: `rusqlite_migration`, embedded numbered SQL files (`migrations/0001_init.sql`), tracked by
  `PRAGMA user_version`. Flow: read version before touching anything → refuse `version > SUPPORTED`
  (`SchemaTooNew`, file untouched) → migrate inside a transaction → never edit a shipped migration.
- Conventions: IDs are UUIDv7 `TEXT` (sortable); timestamps are UTC milliseconds `INTEGER`; booleans are
  `INTEGER` 0/1 with `CHECK`; enums via `CHECK`; JSON payloads are versioned (`{"v":1,…}`) and validated on
  read with a typed fallback (corrupt JSON → row reported as invalid, never a crash).
- Soft delete: `assets.deleted_at_ms` / `projects.deleted_at_ms`; files move to `trash\` first, row updated,
  then trash purged by retention (default 30 days) or "Vaciar papelera".
- Clean shutdown: `PRAGMA wal_checkpoint(TRUNCATE)`. Backups use `VACUUM INTO '<file>'`, never a raw copy of an
  open DB. After an unclean shutdown run `PRAGMA quick_check`; on failure surface a recovery screen.

### 2.1 Schema `0001_init.sql`

```sql
CREATE TABLE projects (
  id            TEXT PRIMARY KEY,
  name          TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
  description   TEXT NOT NULL DEFAULT '',
  created_at_ms INTEGER NOT NULL,
  updated_at_ms INTEGER NOT NULL,
  deleted_at_ms INTEGER
);

CREATE TABLE assets (
  id             TEXT PRIMARY KEY,
  project_id     TEXT REFERENCES projects(id) ON DELETE SET NULL,  -- NULL = quick capture
  kind           TEXT NOT NULL CHECK (kind IN ('recording','screenshot')),
  name           TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
  rel_path       TEXT NOT NULL UNIQUE,        -- library-relative, forward slashes
  thumb_rel_path TEXT,                        -- cache-relative (thumbnails\<id>.jpg), nullable
  bytes          INTEGER NOT NULL CHECK (bytes >= 0),
  sha256         TEXT CHECK (sha256 IS NULL OR length(sha256) = 64),
  duration_ms    INTEGER CHECK (duration_ms IS NULL OR duration_ms >= 0),
  width          INTEGER CHECK (width IS NULL OR width > 0),
  height         INTEGER CHECK (height IS NULL OR height > 0),
  fps            REAL,
  vcodec         TEXT,
  acodec         TEXT,
  created_at_ms  INTEGER NOT NULL,
  updated_at_ms  INTEGER NOT NULL,
  deleted_at_ms  INTEGER
);
CREATE INDEX idx_assets_created ON assets(created_at_ms DESC) WHERE deleted_at_ms IS NULL;
CREATE INDEX idx_assets_project ON assets(project_id) WHERE deleted_at_ms IS NULL;
CREATE INDEX idx_assets_kind    ON assets(kind, created_at_ms DESC) WHERE deleted_at_ms IS NULL;
CREATE INDEX idx_assets_sha256  ON assets(sha256);

CREATE TABLE edits (
  asset_id     TEXT PRIMARY KEY REFERENCES assets(id) ON DELETE CASCADE,
  revision     INTEGER NOT NULL DEFAULT 1 CHECK (revision >= 1),
  edl_json     TEXT NOT NULL,
  updated_at_ms INTEGER NOT NULL
);

CREATE TABLE exports (
  id              TEXT PRIMARY KEY,
  asset_id        TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
  result_asset_id TEXT REFERENCES assets(id) ON DELETE SET NULL,
  edl_sha256      TEXT NOT NULL,
  preset          TEXT NOT NULL,
  ffmpeg_version  TEXT NOT NULL,
  created_at_ms   INTEGER NOT NULL
);

CREATE TABLE presets (
  id            TEXT PRIMARY KEY,
  kind          TEXT NOT NULL CHECK (kind IN ('record','export')),
  name          TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 80),
  payload_json  TEXT NOT NULL,
  builtin       INTEGER NOT NULL DEFAULT 0 CHECK (builtin IN (0,1)),
  created_at_ms INTEGER NOT NULL,
  updated_at_ms INTEGER NOT NULL,
  UNIQUE (kind, name)
);

CREATE TABLE settings (
  key           TEXT PRIMARY KEY,
  value_json    TEXT NOT NULL,
  updated_at_ms INTEGER NOT NULL
);

CREATE TABLE tags (
  id   TEXT PRIMARY KEY,
  name TEXT NOT NULL UNIQUE COLLATE NOCASE
);
CREATE TABLE asset_tags (
  asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
  tag_id   TEXT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  PRIMARY KEY (asset_id, tag_id)
);

CREATE TABLE recording_sessions (
  id            TEXT PRIMARY KEY,
  asset_id      TEXT NOT NULL,
  plan_json     TEXT NOT NULL,
  work_dir_rel  TEXT NOT NULL,
  segments_json TEXT NOT NULL DEFAULT '[]',
  status        TEXT NOT NULL CHECK (status IN
                  ('arming','recording','paused','stopping','finalizing','completed','failed','recovered')),
  error         TEXT,
  started_at_ms INTEGER NOT NULL,
  ended_at_ms   INTEGER
);
CREATE INDEX idx_sessions_open ON recording_sessions(status) WHERE status NOT IN ('completed','failed','recovered');
```

### 2.2 Rules

- An asset row is inserted only **after** its file exists in the library (temp file → fsync → rename, then
  insert). Recording assets are inserted as `finalizing` placeholders? No: the work dir + `recording_sessions`
  journal cover the in-flight period; the `recordings\<id>\` folder is named by the final asset id from the
  start.
- `name` defaults: recordings → `Recording YYYY-MM-DD HH-MM-SS`; screenshots → `Screenshot YYYY-MM-DD HH-MM-SS`.
- Deleting a project never deletes assets: they move to quick captures (`project_id = NULL`).
- Search uses `name LIKE '%q%' ESCAPE '\'` (case-insensitive) on an indexed scan; no FTS needed for v1
  (documented revisit threshold: > 20k assets or tag search).
- `recording_sessions.segments_json`: `[{"index":1,"file":"work/seg-0001.mkv","bytes":…,"duration_ms":…}]`.

### 2.3 Settings keys (JSON values)

| Key | Value |
|---|---|
| `library.root` | string path (absolute) |
| `library.trash_retention_days` | number (default 30) |
| `ffmpeg.path` | string or null (user override; bundled → PATH otherwise) |
| `record.default_preset` | preset id or `"builtin:1080p30"` |
| `export.default_preset` | preset id or `"builtin:mp4-high"` |
| `hotkeys` | object `{ "toggle_record": "Ctrl+Shift+R", "pause_resume": "Ctrl+Shift+P", "screenshot_full": "Ctrl+Shift+S", "screenshot_region": "Ctrl+Shift+A", "open_app": null }` |
| `general` | `{ "language": "en"|"es"|"system", "close_to_tray": true, "minimize_to_tray": false, "hide_window_while_recording": true, "countdown_s": 3 }` |
| `encoder.cache` | `{ "ffmpeg_version": "9.x", "gpu": "…", "working": ["h264_amf"], "probed_at_ms": 0 }` |
| `onboarding.done` | bool |
| `updater` (M6) | `{ "check_on_startup": true, "auto_download": false }` |

## 3. EDL v1 (non-destructive edit list)

Stored in `edits.edl_json`; `edits.revision` increments on each save and is checked by the app to reject stale
writes. Rendering happens only at export (or at webcam finalize). All rectangles are **normalized** (0..1 of
frame width/height) so EDLs survive resolution changes; all times are integer milliseconds.

```json
{
  "v": 1,
  "source": {
    "asset_id": "0193f0c2-7a1e-7c3a-9b1e-2f5a6c7d8e90",
    "duration_ms": 61234,
    "width": 1920, "height": 1080, "fps": 30,
    "audio": ["mic", "system"],
    "camera": { "file": "work/cam.mkv", "duration_ms": 61234 }
  },
  "keep": [
    { "in_ms": 1500, "out_ms": 38000 },
    { "in_ms": 40000, "out_ms": 59000 }
  ],
  "crop": { "x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0 },
  "overlays": [
    { "kind": "camera", "file": "work/cam.mkv",
      "rect": { "x": 0.72, "y": 0.70, "w": 0.25, "h": 0.25 }, "visible": true }
  ],
  "volume": { "mic": 1.0, "system": 0.8 },
  "output": { "preset": "mp4-high" }
}
```

Normalization rules (pure functions in `rustycorder-core`, tested):
- `keep`: non-empty; each `0 ≤ in < out ≤ source.duration_ms`; sorted by `in_ms`; overlapping/touching intervals
  merged; default = `[{"in_ms":0,"out_ms":duration_ms}]`.
- `crop`: optional; clamped to `[0,1]`; minimum size 0.05 × 0.05; default full frame (equivalent to `null`).
- `overlays`: at most one `camera` in v1; `rect` clamped so the overlay stays fully inside the frame; `file`
  must resolve inside the asset's own folder (path traversal rejected); ignored when the file is missing
  (export reports a warning, does not fail silently).
- `volume`: `[0.0, 2.0]`, default 1.0. `system`/`mic` absent = source not present.
- Unknown `v` → refuse to render with `EdlError::UnsupportedVersion`; UI shows "this edit was made by a newer
  version". Unknown fields inside v1 are rejected by serde (`deny_unknown_fields`) and reported as corrupt.

## 4. Presets

`record` payload example:

```json
{ "v": 1, "fps": 30, "quality": "high", "encoder": "auto", "cursor": true,
  "countdown_s": 3, "hide_window": true,
  "audio": { "mic": "default", "system": false, "system_volume": 0.8 },
  "camera": { "enabled": false, "corner": "bottom-right", "size": 0.22 } }
```

`export` payload example: `{ "v": 1, "container": "mp4", "vcodec": "h264", "quality": "high", "fps": "source" }`.

Builtin presets are seeded on first run (and re-seeded if missing, `builtin=1`, not deletable, editable by
"Duplicate"): record `1080p30`, `1080p60`, `4K30`; export `mp4-high`, `mp4-balanced`, `mp4-small`.

## 5. Bundle format `.rcproj` (projects and library export/import)

A bundle is a plain ZIP (deflate, no encryption, no symlinks). Extension `.rcproj` for project/library
exports; the same container is used for full-library backups.

```
manifest.json            required, ≤ 4 MiB, UTF-8, no BOM
data/export.json         required, logical rows (no rowids, no absolute/local paths)
media/<sha256>.<ext>     content-addressed media referenced by assets
thumbnails/<sha256>.jpg  optional cached thumbnails (foreign bundles only; validated by name, never extracted)
```

`manifest.json`:

```json
{
  "format": "rustycorder-bundle",
  "format_version": 1,
  "bundle_id": "0193f0c2-…",
  "scope": "project",
  "app_version": "0.1.0",
  "exported_at": "2026-12-25T18:03:22Z",
  "counts": { "projects": 1, "assets": 12, "edits": 4, "presets": 1 },
  "files": [
    { "path": "media/3f2a…c1.mp4", "sha256": "3f2a…c1", "bytes": 10485760, "kind": "media" }
  ]
}
```

`data/export.json` (v1): `{ "v": 1, "projects": [...], "assets": [...], "edits": [...],
"presets": [...] }` (tags are not part of bundle v1). Asset rows reference media as `"media": "media/<sha256>.<ext>"`
and carry `"thumbnail": null` on export (bundle-relative, never the local `rel_path`); foreign `thumbnails/<sha256>.jpg`
entries validate against the name rules above and are ignored. `scope: "project"` exports exactly one project + its
live assets/edits and zero presets; `"library"` exports everything not deleted (including quick captures) plus all
presets. `manifest.files` lists every `media/...` entry (`"kind": "media"`); counts are informational and recomputed
from the rows on import (mismatches surface as probe warnings, never trusted for allocation). Rejections surface as
`StoreError::Bundle { code, detail }` with stable codes (`zip_slip`, `bad_manifest`, `bad_export`, `hash_mismatch`,
`size_mismatch`, `zip_bomb`, `too_large`, `unsupported_version`, `unexpected_entry`, `unlisted_entry`, `missing_entry`,
`missing_media`, …).

### 5.1 Export job

Background job: snapshot rows inside one read transaction → deterministic ordering (by id) → write ZIP entries
compressed (media stored with deflate level 1 or stored; already-compressed video gains nothing from level 9)
→ hash each media file while streaming (or reuse stored `sha256` after re-verifying size/mtime policy: always
recompute on export) → write `manifest.json` last → temp `.part` file → fsync → rename to the user-chosen
destination. Progress events throttled to ≤ 4 Hz; cancel removes the `.part`. Missing media file for a row →
job fails with a clear error listing the asset name (no silent skip).

### 5.2 Import rules (security-critical)

1. **Probe (no writes outside a staging dir):** open ZIP with `zip` crate; verify `manifest.json` first
   (`format`, `format_version ≤ 1`, `scope` allowed). Limits: ≤ 20,000 entries, manifest ≤ 4 MiB, export ≤ 64 MiB,
   per-file uncompressed ≤ 16 GiB (streamed), total uncompressed ≤ 128 GiB, and for any entry > 1 MiB whose
   compressed size is known, reject ratio > 200:1 (zip-bomb guard). Reject entries that: start with `/` or a
   drive letter or `\\` (UNC), contain `..` segments, contain `:` (NTFS ADS), contain NUL/control chars, end
   with `/` unless a directory entry (all directory entries are rejected as `unexpected_entry`), duplicate or
   case-insensitively collide with another entry, are not listed in `manifest.files` (except `manifest.json`,
   `data/export.json` and ignored `thumbnails/<sha256>.jpg`), or have unknown kinds. Unknown `format_version` → clean error.
2. **Extract to staging** (`tempfile::tempdir_in(library_root)`): stream each media file, hash while writing
   with `create_new`, compare sha256 + byte length to manifest **and** to the name; mismatch aborts. Reject any
   media extension not in `{mp4, mkv, webm, mov}` (videos) or `{png, jpg, jpeg, webp}` (screenshots). Thumbnails
   are never extracted.
3. **Validate logical data:** parse `export.json` strictly (`deny_unknown_fields`), validate EDLs with the core
   normalizer, reject asset kinds not matching extension family, reject absolute paths, reject any `file`
   reference inside an EDL leaving the asset folder.
4. **Preview plan** (no DB writes): classify each project/asset against the local DB as `New`, `AlreadyPresent`
   or `ConflictRenamed`: `AlreadyPresent` when an asset's sha256 matches a live local asset (or an earlier asset
   in the same bundle) → no row is inserted and no bytes are copied (the existing asset stays canonical; its edit
   from the bundle is skipped); `ConflictRenamed` when a bundle UUID already exists locally with different content
   → import under a fresh UUIDv7 with name suffixed " (imported)" (projects always, assets unless already ending
   with it, truncated to name limits). Presets are planned only when `(kind, name)` is free locally and earlier
   in the bundle. Return counts + warnings; UI shows them before "Importar".
5. **Apply**: validation/staging finishes before the transaction; inside one `BEGIN IMMEDIATE` transaction the plan
   is recomputed and applied: insert projects (id remap), then assets — media is copied from staging with
   `create_new` + fsync to `recordings/<asset-id>/<sanitized stem>.<ext>` (recordings) or
   `screenshots/<sanitized stem>.<ext>` (screenshots), suffixing `-2`, `-3`… when the file or `rel_path` exists, then
   the row is inserted; edits follow with remapped asset ids (revision kept from the bundle, `updated_at_ms = now`);
   non-colliding presets are inserted (fresh UUID if the preset id is taken, colliding `(kind, name)` skipped and
   counted). Any error rolls back the DB and best-effort removes files copied during this apply. Keep original
   `created_at_ms`; set `updated_at_ms = now` and `deleted_at_ms = NULL`.
6. Imported EDLs never reference files outside their asset folder; imported media is never fed to FFmpeg before
   validation; every FFmpeg call on library files uses validated absolute paths, `-protocol_whitelist file`,
   no shell, `-nostdin`.
7. Never import raw `.sqlite` snapshots through the bundle path. Full restore is a documented manual procedure
   (close app → replace DB with `VACUUM INTO` snapshot → restore library folder → open). The restore doc lives
   in README/docs; a UI-assisted restore lands only with its own card + tests.

### 5.3 Export "video only"

"Export video" (library item or editor) writes a single MP4 to a user-chosen path via the export pipeline
(temp `.part` → rename) and records an `exports` row; it never modifies the source asset or its working files.

## 6. Versioning policy

- Schema migrations: append-only SQL files; `SUPPORTED_SCHEMA_VERSION` in `rustycorder-store`.
- EDL `v`: bump only for breaking changes; bumping requires an ADR entry + migration of stored `edits.edl_json`
  (or a lazy read-time upgrade function with tests).
- Bundle `format_version`: bump on breaking layout/semantic changes; reader accepts `≤ current` and documents
  at least the previous version when a bump lands.
- Presets/settings JSON: each payload carries `"v"`; missing fields fall back to defaults, unknown future `v`
  is ignored safely (settings) or rejected with a clear message (presets used for export).
