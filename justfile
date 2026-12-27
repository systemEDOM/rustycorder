# RustyCorder task runner. Every recipe is a plain cargo/powershell command so
# it works the same in PowerShell, cmd and sh. Run `just --list` to see recipes.
# Policy lives in AGENTS.md; evidence rules in docs/testing.md.

# List recipes.
default:
    @just --list

# Format the whole workspace.
fmt:
    cargo fmt --all

# Verify formatting without writing (gate).
fmt-check:
    cargo fmt --all -- --check

# Type-check default member crates (library crates).
check:
    cargo check --all-targets

# Type-check the Rune UI app.
check-ui:
    cargo check -p rustycorder

# Lint default member crates, warnings are errors (gate).
clippy:
    cargo clippy --all-targets -- -D warnings

# Lint the Rune UI app, warnings are errors.
clippy-ui:
    cargo clippy -p rustycorder --all-targets -- -D warnings

# Run tests for default member crates.
test:
    cargo test --all-targets

# Run doctests for default member crates.
test-doc:
    cargo test --doc

# Run UI tests for the Rune app (headless).
test-ui:
    cargo test -p rustycorder

# Enforce crate boundaries, Rune pin and unsafe policy (gate).
arch:
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts/check-arch.ps1

# Enforce license, source and advisory policy (requires cargo-deny).
deny:
    cargo deny check

# Full local gate: formatting, clippy, architecture, tests, doctests.
verify: fmt-check clippy arch test test-doc

# Build the release binary of the Rune UI app (lean Rune features, no devtools/tooling; debug and
# test builds keep the `tooling` default feature for --scene/--snap/--tree and the headless tests).
build:
    cargo build --release -p rustycorder --no-default-features

# Run the Rune UI app (debug).
ui:
    cargo run -p rustycorder

# Headless demo snapshot (UI evidence for PRs).
ui-snap:
    cargo run -p rustycorder -- --scene home --snap target/ui/home.png

# Headless accessibility tree dump (UI evidence for PRs).
ui-tree:
    cargo run -p rustycorder -- --scene home --tree target/ui/home.json

# Headless engine smoke (no window): 3 s lavfi synthetic recording in an isolated profile.
smoke:
    cargo run -p rustycorder -- --headless record --lavfi --seconds 3 --data-dir target/smoke/data --out target/smoke/smoke.mp4
