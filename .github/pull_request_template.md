## Summary

<!-- One card from PLAN.md. What changed and why (2-4 lines). Card: M?-?? -->

## How verified

<!-- Paste the evidence required by docs/testing.md §3 for every change type in this diff.
     Commands + results, e.g.:
     - `just verify` → fmt/clippy/arch/test/doctest green (N tests)
     - `cargo test -p rustycorder-store` → ...
     - `just ui-snap` → target/ui/home.png (attach/describe)
     - ffprobe facts: duration=..., streams=..., resolution=... -->

## UI evidence (if the UI changed)

<!-- Snapshot paths, tree excerpt, script/scenario used. Demo scenes only — no real desktop content. -->

## Checklist

- [ ] One card, one focused change; stayed inside the write scope.
- [ ] Crate boundaries / unsafe policy respected (`just arch`).
- [ ] Tests added/updated for the behavior (never weakened to pass).
- [ ] Docs updated (`docs/...`, ADR if a decision/dependency changed).
- [ ] `PLAN.md` updated (status + inline evidence) if a card is completed.
- [ ] No real library data, captured media, secrets, generated DBs or exports committed.
- [ ] Performance-sensitive change measured (or explained why not applicable).
- [ ] Manual hardware smoke noted as pending where automation cannot cover it.

## Para ti (Rust)

<!-- 3-6 lines in Spanish: qué cambió, cómo probarlo, y un concepto de Rust/arquitectura para aprender. -->
