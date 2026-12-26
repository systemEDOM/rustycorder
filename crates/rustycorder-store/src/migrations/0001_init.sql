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
