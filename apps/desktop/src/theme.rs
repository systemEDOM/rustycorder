//! Design tokens for Rustycorder — "Graphite & Signal" (dark theme, `docs/ux-spec.md` §7).
//!
//! Every colour, type style and spacing step the UI uses comes from this module. Widgets read
//! semantic tokens from [`Palette`] only; raw hex values live here.
//!
//! Fonts: Inter (UI: Regular/Medium/SemiBold) and JetBrains Mono (numbers, timers, shortcuts),
//! both SIL OFL 1.1, bundled under `apps/desktop/assets/fonts/` with their licence files and
//! registered through `AppSpec::fonts` for deterministic headless snapshots.
//!
//! Note: sRGB hex colours must go through `Color::srgb_u8`; `Color { r, g, b, a }` components are
//! linear RGB and render washed out for the same numbers.

use rune::Color;

/// Font family names registered with Rune's text engine.
pub const FONT_SANS: &str = "Inter";
pub const FONT_MONO: &str = "JetBrains Mono";

/// Spacing, radius and control-size steps (4 pt grid; controls 6, cards 10).
#[allow(dead_code)] // Complete token scale: some steps are reserved for upcoming overlays (HUD, dialogs).
pub mod metrics {
    pub const S1: f32 = 4.0;
    pub const S2: f32 = 8.0;
    pub const S3: f32 = 12.0;
    pub const S4: f32 = 16.0;
    pub const S5: f32 = 20.0;
    pub const S6: f32 = 24.0;
    pub const S8: f32 = 32.0;

    pub const SIDEBAR_W: f32 = 208.0;
    pub const PAGE_PAD: f32 = 32.0;
    pub const CONTROL_H: f32 = 36.0;
    pub const CONTROL_H_SM: f32 = 30.0;
    pub const R_CONTROL: f32 = 6.0;
    pub const R_CARD: f32 = 10.0;
    pub const ASSET_ROW_H: f32 = 68.0;
    pub const ASSET_ROW_PITCH: f32 = 76.0;
}

/// Type scale from `docs/ux-spec.md` §7: display 28/600, title 20/600, heading 16/600,
/// body 14/400, label 13/500, caption 12/400, timer-mono 14/600 (here 48/700 for the panel).
#[allow(dead_code)] // Complete type scale: larger steps are reserved for upcoming screens/overlays.
pub mod ts {
    use rune::TextStyle;

    pub const DISPLAY: TextStyle = TextStyle::new(28.0, 600.0).lh(34.0).tracking(-0.3);
    pub const TITLE: TextStyle = TextStyle::new(20.0, 600.0).lh(26.0).tracking(-0.1);
    pub const HEADING: TextStyle = TextStyle::new(16.0, 600.0).lh(22.0);
    pub const BODY: TextStyle = TextStyle::new(14.0, 400.0).lh(20.0);
    pub const BODY_MEDIUM: TextStyle = TextStyle::new(14.0, 500.0).lh(20.0);
    pub const BODY_SEMI: TextStyle = TextStyle::new(14.0, 600.0).lh(20.0);
    /// Supporting copy under titles and inside cards.
    pub const BODY_SMALL: TextStyle = TextStyle::new(13.0, 400.0).lh(18.0);
    pub const LABEL: TextStyle = TextStyle::new(13.0, 500.0).lh(18.0);
    pub const BUTTON: TextStyle = TextStyle::new(13.0, 600.0).lh(18.0);
    pub const CAPTION: TextStyle = TextStyle::new(12.0, 400.0).lh(17.0);
    pub const CAPTION_MEDIUM: TextStyle = TextStyle::new(12.0, 500.0).lh(17.0);
    pub const BRAND: TextStyle = TextStyle::new(17.0, 600.0).lh(22.0).tracking(-0.2);
    pub const SEGMENT: TextStyle = TextStyle::new(13.0, 500.0).lh(18.0);
    pub const SEGMENT_ON: TextStyle = TextStyle::new(13.0, 600.0).lh(18.0);
    /// Panel timer: JetBrains Mono Bold, tabular digits keep the width steady as time ticks.
    pub const TIMER: TextStyle = TextStyle::new(48.0, 700.0).lh(54.0).tracking(-1.0).mono();
    /// Sidebar chip timer and inline numeric readouts.
    pub const MONO_TIMER: TextStyle = TextStyle::new(14.0, 700.0).lh(18.0).mono();
    /// Meta lines, paths and shortcut hints.
    pub const MONO: TextStyle = TextStyle::new(12.0, 500.0).lh(17.0).mono();
    pub const MONO_SMALL: TextStyle = TextStyle::new(11.0, 500.0).lh(15.0).mono();
    /// Kind badges (RECORDING / SCREENSHOT) and compact instrument labels.
    pub const MONO_BADGE: TextStyle = TextStyle::new(10.5, 700.0).lh(14.0).tracking(0.6).mono();
}

fn c(r: u8, g: u8, b: u8) -> Color {
    Color::srgb_u8(r, g, b)
}

/// Resolved colours for the dark "Graphite & Signal" theme. Copyable and cheap.
#[derive(Clone, Copy)]
pub struct Palette {
    // Base tokens (docs/ux-spec.md §7, dark column).
    pub bg: Color,
    pub surface: Color,
    pub surface_high: Color,
    pub border: Color,
    pub text: Color,
    pub text_muted: Color,
    /// Record / primary accent.
    pub signal: Color,
    /// Selection and info accent.
    pub focus: Color,
    pub success: Color,
    /// Paused state.
    pub warning: Color,
    pub danger: Color,

    // Derived tokens: alpha blends of the base palette, named by role so widgets never blend.
    /// Text and glyphs drawn on `signal` / `focus` fills.
    pub ink: Color,
    /// Text drawn on the light `focus` fill.
    pub ink_dark: Color,
    /// Resting hairline for quiet dividers.
    pub border_soft: Color,
    /// Pointer hover overlay on interactive cards and rows.
    pub hover: Color,
    /// Pointer press / stronger hover overlay.
    pub press: Color,
    pub signal_soft: Color,
    pub signal_line: Color,
    pub focus_soft: Color,
    pub focus_line: Color,
    /// Text selection highlight inside fields.
    pub focus_select: Color,
    pub warning_soft: Color,
    pub warning_line: Color,
    pub success_soft: Color,
    pub success_line: Color,
    pub danger_soft: Color,
    pub danger_line: Color,
    /// Elevation shadow for toasts and popovers.
    pub shadow: Color,
    /// Dim layer drawn over the frozen frame outside the region picker selection.
    pub scrim: Color,
    /// Lighter dim over the frozen frame while the region picker has no selection yet.
    pub scrim_soft: Color,
}

impl Palette {
    /// Dark "Graphite & Signal" palette (default for this pass).
    #[must_use]
    pub fn dark() -> Self {
        let signal = c(0xFF, 0x5A, 0x4E);
        let focus = c(0x5A, 0xA9, 0xFF);
        let success = c(0x3D, 0xD6, 0x8C);
        let warning = c(0xF5, 0xB8, 0x4D);
        let danger = c(0xE5, 0x48, 0x4D);
        Self {
            bg: c(0x0E, 0x10, 0x14),
            surface: c(0x15, 0x18, 0x1E),
            surface_high: c(0x1D, 0x22, 0x2B),
            border: c(0x2A, 0x31, 0x3D),
            text: c(0xE9, 0xED, 0xF3),
            text_muted: c(0x98, 0xA2, 0xB3),
            signal,
            focus,
            success,
            warning,
            danger,
            ink: c(0xFF, 0xFF, 0xFF),
            ink_dark: c(0x0E, 0x10, 0x14),
            border_soft: c(0x2A, 0x31, 0x3D).alpha(0.55),
            hover: c(0xFF, 0xFF, 0xFF).alpha(0.045),
            press: c(0xFF, 0xFF, 0xFF).alpha(0.085),
            signal_soft: signal.alpha(0.14),
            signal_line: signal.alpha(0.45),
            focus_soft: focus.alpha(0.14),
            focus_line: focus.alpha(0.50),
            focus_select: focus.alpha(0.35),
            warning_soft: warning.alpha(0.14),
            warning_line: warning.alpha(0.45),
            success_soft: success.alpha(0.14),
            success_line: success.alpha(0.45),
            danger_soft: danger.alpha(0.14),
            danger_line: danger.alpha(0.45),
            shadow: c(0x00, 0x00, 0x00).alpha(0.45),
            scrim: c(0x00, 0x00, 0x00).alpha(0.58),
            scrim_soft: c(0x00, 0x00, 0x00).alpha(0.32),
        }
    }
}

/// Formats a millisecond duration as `MM:SS` (minutes are not capped at 59).
#[must_use]
pub fn format_timecode(ms: u64) -> String {
    let total = ms / 1000;
    format!("{:02}:{:02}", total / 60, total % 60)
}

/// Formats a byte count as megabytes with one decimal (`1.8 MB`).
#[must_use]
pub fn format_mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_048_576.0)
}

/// Human label for a recording state used by the status chip and the recording panel.
#[must_use]
pub fn state_label(state: rustycorder_app::RecordingState) -> &'static str {
    use rustycorder_app::RecordingState as S;
    match state {
        S::Idle | S::Completed | S::Cancelled => "Idle",
        S::Arming => "Arming…",
        S::Recording => "Recording",
        S::Paused => "Paused",
        S::Stopping | S::Finalizing => "Finalizing…",
        S::Failed => "Error",
    }
}

/// Accent colour token for a recording state (dot, label and card hairline).
#[must_use]
pub fn state_color(state: rustycorder_app::RecordingState, t: &Palette) -> Color {
    use rustycorder_app::RecordingState as S;
    match state {
        S::Arming | S::Paused => t.warning,
        S::Recording => t.signal,
        S::Stopping | S::Finalizing => t.focus,
        S::Failed => t.danger,
        S::Idle | S::Completed | S::Cancelled => t.text_muted,
    }
}

/// Hairline colour for cards that frame a recording state.
#[must_use]
pub fn state_line(state: rustycorder_app::RecordingState, t: &Palette) -> Color {
    use rustycorder_app::RecordingState as S;
    match state {
        S::Arming | S::Paused => t.warning_line,
        S::Recording => t.signal_line,
        S::Stopping | S::Finalizing => t.focus_line,
        S::Failed => t.danger_line,
        S::Idle | S::Completed | S::Cancelled => t.border,
    }
}

/// Soft background companion for [`state_color`].
#[must_use]
pub fn state_soft(state: rustycorder_app::RecordingState, t: &Palette) -> Color {
    use rustycorder_app::RecordingState as S;
    match state {
        S::Arming | S::Paused => t.warning_soft,
        S::Recording => t.signal_soft,
        S::Stopping | S::Finalizing => t.focus_soft,
        S::Failed => t.danger_soft,
        S::Idle | S::Completed | S::Cancelled => t.surface_high,
    }
}
