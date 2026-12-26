# Contributing to Rustycorder

Thanks for helping! Rustycorder is a local-first screen recorder, screenshot tool and lightweight editor for
Windows, mostly developed by AI coding agents steered by a human maintainer.

## Before you start

1. Read [`AGENTS.md`](AGENTS.md) — non-negotiable invariants, crate boundaries, code rules and workflow.
2. Read [`PLAN.md`](PLAN.md) — the single task board. Pick a card (or propose one); one card = one PR.
3. Read the docs relevant to your card: [`docs/architecture.md`](docs/architecture.md),
   [`docs/data-formats.md`](docs/data-formats.md), [`docs/testing.md`](docs/testing.md),
   [`docs/performance.md`](docs/performance.md), [`docs/security.md`](docs/security.md), the ADRs and the
   skills in `.opencode/skills/`.

## Development setup

```powershell
. .\scripts\dev-env.ps1
just --list
just verify
cargo run -p rustycorder
```

- Rust 1.101.0 via `rust-toolchain.toml`. Windows primary (MSVC in CI, GNU host works locally with MinGW
  binutils on PATH). Linux can build/test the library crates; the UI targets Windows first.
- FFmpeg 9.x + FFprobe on PATH for recording/export work (tests generate synthetic `lavfi` media; they never
  touch real devices or your real library).
- No new dependency, MCP server, plugin or skill without an ADR entry and maintainer approval
  (see ADR-0005). No marketplace skills or HTTP skill catalogs.

## Pull requests

- One card per PR, small and reviewable; update `PLAN.md` status + evidence and the affected docs in the
  same PR.
- Evidence required by `docs/testing.md` §3 for every change type in the diff. UI changes: headless
  snapshots/tree from demo scenes. Media changes: ffprobe facts and bench numbers.
- Use the PR template and end your description with a short Spanish **“Para ti (Rust)”** summary (what
  changed, how to try it, one concept worth learning).
- Never commit real screen captures, your library, secrets, generated DBs/exports or `target/`.
- Only maintainers merge to `main`, tag releases and change scope/branding.

## Commit messages

Imperative summary, optional `feat:` / `fix:` / `docs:` / `chore:` / `test:` prefix. Branches:
`feat/…`, `fix/…`, `docs/…`, `chore/…`, `test/…`.
