# ADR-0004 — Storage: SQLite (rusqlite bundled) + files on disk + EDL JSON + `.rcproj` bundles

- **Status:** Accepted
- **Date:** 2026-12-25
- **Related:** `docs/data-formats.md`, `docs/architecture.md` §8, ADR-0005

## Context

The app keeps a library of recordings and screenshots, optional projects, destructive-free edits, presets,
settings and tags. It must be fully local, crash-safe, easy to back up and move between machines (import/export),
and simple enough for agents to maintain. Media files are large (GBs); metadata is small and relational.

## Decision

1. **SQLite via `rusqlite` with the `bundled` feature** (single write connection owned by the store worker
   thread; WAL, `synchronous=NORMAL`, `foreign_keys=ON`, `busy_timeout=5000`). No `sqlx`/async, no alternative
   embedded DB. `PRAGMA user_version` + `rusqlite_migration` with numbered, immutable SQL migration files; a DB
   from a newer schema is refused untouched.
2. **Metadata in SQLite, bytes on disk.** Media files live under a user-configurable library root in
   well-known folders; the DB stores library-relative paths, hashes and facts (`duration_ms`, `width`, `height`,
   `fps`, codecs, bytes). No video/image blobs in SQLite. Thumbnails are a regenerable cache.
3. **UUIDv7 text IDs** for projects, assets, edits, presets, exports, sessions; UTC millisecond timestamps;
   soft delete (`deleted_at_ms`) with files moved to `trash/`.
4. **Assets carry `project_id NULL` for quick captures** (no pseudo-project rows); projects are plain containers
   with a default preset. Deleting a project moves its assets to quick captures.
5. **Editing is non-destructive:** one EDL JSON document per asset (`edits.edl_json`, revision-checked,
   normalized/validated in `rustycorder-core`); rendering happens only at export/finalize. Normalized EDL tables
   are rejected for v1 as over-engineering.
6. **Import/export uses logical bundles (`.rcproj`):** ZIP with `manifest.json`, `data/export.json` (logical
   rows, no rowids or local paths), content-addressed `media/<sha256>.<ext>` and optional thumbnails. Import is
   probe → preview plan → apply inside one transaction; IDs are remapped on conflict, assets deduped by sha256,
   nothing overwritten; strict zip/path/size/ratio guards. No raw DB snapshots travel through bundles. Backups
   use the same bundle for the library and `VACUUM INTO` for the DB (manual restore documented).
7. **Crash safety:** atomic file writes (temp in destination dir → fsync → rename) before row inserts; short
   transactions; `recording_sessions` journal + reconciler for recordings; WAL checkpoint on clean exit;
   `quick_check` after unclean shutdown.
8. **Writes only through `rustycorder-store`**; the UI never touches SQLite. `core` defines domain types; `store`
   maps rows ↔ domain with typed validation errors on corrupt data (no panics).

## Consequences

### Positive
- One file DB, zero configuration, battle-tested engine, fast local queries, FTS available later if needed.
- Media stays inspectable on disk; users can open files in Explorer/VLC; backups/exports are portable ZIPs.
- Bundle format is reviewable JSON + files, independent of SQLite internals, with a clear security model.

### Negative / costs
- WAL does not work on network shares/OneDrive-synced folders: data dir stays under `%LOCALAPPDATA%` (or
  portable `data\`) and must not be roamed.
- A custom bundle format and its security guards are code we own and must test (malicious archive suite).
- Without FTS, search is `LIKE`-based; revisit when the library exceeds ~20k assets.

## Alternatives considered

| Alternative | Why not |
|---|---|
| `sqlx` + async | Pulls a runtime and offline-prep complexity for no benefit in a single-writer desktop app |
| `turso`/`limbo`, `redb`, `sled` | Pre-1.0/unproven for this use or no SQL/joins/FTS; `sled` stale |
| Media as BLOBs | DB bloat, slow VACUUM/backups, streaming pain |
| Raw DB file as export format | Schema/version coupling, unsafe to merge, leaks absolute paths, opaque to users |
| Normalized timeline tables in v1 | Premature; EDL v1 covers trim/crop/overlay/volume and renders identically |
