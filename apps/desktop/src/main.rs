//! Rustycorder desktop — Rune UI (M2 alpha).
//!
//! Run the app (live mode: opens `AppService` in the data dir discovered by `AppPaths`):
//!   cargo run -p rustycorder
//! Demo mode (synthetic data only; never opens SQLite or touches the library):
//!   RUSTYCORDER_DEMO=1 cargo run -p rustycorder
//! Headless evidence (debug builds; any tooling flag switches to demo mode):
//!   cargo run -p rustycorder -- --scene library --snap target/ui/library.png
//!   cargo run -p rustycorder -- --scene home --tree target/ui/home.json
//!   cargo run -p rustycorder -- --list-scenes
//! Our own engine CLI is unrelated and dispatched before Rune starts:
//!   rustycorder --headless <args...>
//!
//! Architecture:
//! * `main.rs` — boot (`--headless` bypass, demo detection, `AppService::open` before Rune),
//!   fonts, `AppSpec` (scenes, setup, poll, on_key), GPU-first launch (`CpuFirst::Off`) and the
//!   root `view`.
//! * `theme.rs` — "Navy & Azure" tokens (Noche/Día themes, always-navy sidebar), type scale,
//!   metrics and formatters.
//! * `state.rs` — `AppState`, screens, toast stack and every local transition (no I/O).
//! * `region.rs` — freeze-first region picker: picker state, pixel geometry and transitions.
//! * `bridge.rs` — worker job runner, event drain, job application and toast expiry (`poll`),
//!   including the clipboard payload prepared off the UI thread for saved screenshots.
//! * `demo.rs` — deterministic synthetic fixtures and `--scene` setups.
//! * `ui/` — shell (sidebar, toasts, shared widgets), the four screens and the region picker.

#![forbid(unsafe_code)]
// Release builds are GUI-subsystem executables: launching from Explorer/Start Menu must not open
// a console window. Debug builds keep the console for logs and Rune's headless dev-tooling flags
// (`--scene`, `--snap`, `--tree`, `--script`).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod actions;
mod bridge;
mod bundles;
mod demo;
mod editor;
mod editor_flow;
mod editor_session;
mod jobs;
mod region;
mod scenes;
mod state;
#[cfg(test)]
mod tests;
mod theme;
mod ui;

use rune::{AppSpec, CpuFirst, Cx, El, Key, KeyEvent, Tx, Waker};
use rustycorder_app::{AppPaths, AppService};
use state::{AppState, Boot, Screen};
use theme::Palette;

/// Bundled fonts (SIL OFL 1.1): Montserrat (Regular/Medium/SemiBold/Bold) for UI copy and the
/// wordmark, and JetBrains Mono (Medium/Bold) for numbers, timers and shortcut hints. Licence
/// files sit next to the fonts under `apps/desktop/assets/fonts/`.
///
/// Rune replaces its built-in Inter faces whenever `fonts` is non-empty (verified in the pinned
/// `rune-text` source), so Montserrat is registered here alongside JetBrains Mono; that also
/// keeps headless snapshots independent of the host's installed fonts. Rune resolves the
/// typographic family (name ID 16), so the four Montserrat files register as one family. Only
/// the weights the type scale uses are bundled (no ExtraBold 800, no JetBrains Mono 400).
pub const FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/Montserrat-Regular.ttf"),
    include_bytes!("../assets/fonts/Montserrat-Medium.ttf"),
    include_bytes!("../assets/fonts/Montserrat-SemiBold.ttf"),
    include_bytes!("../assets/fonts/Montserrat-Bold.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Medium.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf"),
];

/// Rustycorder app icon (PNG, 256×256, navy squircle + capture loop + azure record dot):
/// artwork generated from `branding/tools/generate_brand.py` and installed as the window and
/// taskbar icon with `rune::set_app_icon` before the app starts. Headless tooling ignores it.
pub const ICON_PNG: &[u8] = include_bytes!("../assets/icon-256.png");

/// Stateless initial state for Rune tooling runs and headless tests (demo Home, no service).
fn init() -> AppState {
    demo::home()
}

/// Captures Rune's waker and, in live mode, installs it on the service event queue and starts
/// the boot worker (monitors, microphones, defaults, assets, projects).
fn setup(s: &mut AppState, waker: Waker) {
    bridge::setup(s, waker);
}

/// Per-frame pump: service events in, worker job results in, toast expiry. No I/O happens here.
fn poll(s: &mut AppState, now: f64, tx: &mut Tx) -> bool {
    bridge::poll(s, now, tx)
}

/// Global keys not consumed by a focused control: Ctrl+1..4 jump between screens. While the
/// region picker is open, Enter confirms a valid selection and Esc cancels back to Home.
/// The import preview cancels on Esc and confirms on Enter; the editor owns Esc (back),
/// Delete (remove at playhead), S (split), Ctrl+Z/Y (undo/redo) and Ctrl+E (export).
fn on_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.boot_error.is_some() {
        return false;
    }
    if s.picker.is_some() {
        if ev.key == Key::Escape {
            s.cancel_region_picker(tx);
            return true;
        }
        if ev.key == Key::Enter {
            s.confirm_region_picker(tx);
            return true;
        }
        return false;
    }
    if s.import_flow.is_some() {
        if ev.key == Key::Escape {
            s.cancel_import();
            return true;
        }
        if ev.key == Key::Enter {
            s.confirm_import(tx);
            return true;
        }
        return false;
    }
    if s.editor.is_some() {
        if ev.key == Key::Escape {
            s.editor_back(tx);
            return true;
        }
        if ev.key == Key::Delete {
            s.editor_remove();
            return true;
        }
        if ev.is_command('z') {
            s.editor_undo();
            return true;
        }
        if ev.is_command('y') {
            s.editor_redo();
            return true;
        }
        if ev.is_command('e') {
            s.editor_export(tx);
            return true;
        }
        let plain = !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt && !ev.mods.logo;
        if let Key::Text(text) = &ev.key
            && plain
            && text.eq_ignore_ascii_case("s")
        {
            s.editor_split();
            return true;
        }
        return false;
    }
    const NAV: [(char, Screen); 4] = [
        ('1', Screen::Home),
        ('2', Screen::Library),
        ('3', Screen::Projects),
        ('4', Screen::Settings),
    ];
    for (digit, screen) in NAV {
        if ev.is_command(digit) {
            if s.screen != screen {
                s.screen = screen;
            }
            return true;
        }
    }
    false
}

/// Root view: sidebar + active screen (or the full-window region picker) + toast overlay,
/// rendered from `AppState`. The content follows the OS light/dark setting ("Día"/"Noche");
/// the sidebar rail stays brand navy in both themes (`Palette::sidebar`).
fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let theme = Palette::new(cx.system_dark());
    ui::root(s, cx, &theme)
}

/// App specification shared by the live binary, Rune headless tooling and tests.
#[must_use]
pub fn spec() -> AppSpec<AppState> {
    let mut spec = AppSpec {
        scenes: demo::SCENES,
        fonts: FONTS,
        families: (theme::FONT_SANS, theme::FONT_MONO),
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        ..AppSpec::new("Rustycorder", (1120.0, 720.0), init, view)
    };
    spec.min_size = Some((900.0, 600.0));
    spec
}

/// Demo mode when `RUSTYCORDER_DEMO` is truthy or any Rune tooling flag is on the command line.
/// Demo runs never open `AppService` and never touch the database, library or filesystem.
#[must_use]
pub fn demo_requested(args: &[String]) -> bool {
    if let Some(value) = std::env::var_os("RUSTYCORDER_DEMO") {
        let value = value.to_string_lossy().trim().to_ascii_lowercase();
        if !(value.is_empty() || value == "0" || value == "false") {
            return true;
        }
    }
    const TOOLING: &[&str] = &[
        "--scene",
        "--list-scenes",
        "--snap",
        "--tree",
        "--script",
        "--help",
        "-h",
    ];
    args.iter().any(|arg| {
        TOOLING
            .iter()
            .any(|flag| arg == flag || arg.starts_with(&format!("{flag}=")))
    })
}

/// Live boot: opens the data directory and `AppService` before Rune starts. Opening may emit
/// recovery toasts; the first `poll` drains them. Failures become a banner screen.
fn boot_live() -> Boot {
    let paths = AppPaths::discover();
    match AppService::open(paths) {
        Ok(service) => Boot::Live(service),
        Err(err) => Boot::Failed(err.to_string()),
    }
}

fn main() {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    // Our own headless engine CLI must be dispatched before Rune parses arguments.
    if raw.first().map(String::as_str) == Some("--headless") {
        std::process::exit(rustycorder_app::cli::run(&raw[1..]));
    }
    // Window/taskbar icon: the brand navy squircle with the capture loop (ignored by headless
    // tooling runs, which never open a window).
    let _ = rune::set_app_icon(ICON_PNG);
    let boot = if demo_requested(&raw) {
        Boot::Demo
    } else {
        boot_live()
    };
    // GPU-first boot: release builds omit Rune's CPU-first boot painter (`cpu-boot` is not in the
    // lean feature set), and `CpuFirst::Off` states that explicitly so the window opens directly
    // on the GPU instead of painting a software startup frame (RUNE_CPU_FIRST still overrides it).
    spec()
        .with_init(move || AppState::boot(boot))
        .cpu_first(CpuFirst::Off)
        .run();
}
