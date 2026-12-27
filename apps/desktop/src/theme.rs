//! Design tokens for RustyCorder — **"Navy & Azure"** (`branding/brand-guide.md`,
//! `branding/tokens.json`).
//!
//! `Palette::new(dark)` resolves the dark ("Noche") or light ("Día") application theme; the app
//! follows the OS light/dark setting (`Cx::system_dark()`). The sidebar rail is always brand
//! navy (`Palette::sidebar()`, built from [`SidebarPalette`]) in both themes, so the brand stays
//! constant while the rest of the UI follows the system.
//!
//! Recording affordance (brand guide §3.2): `signal` is the **record red** from the brand danger
//! family (`#FF7A7A` + ink `#2A0808` on dark, `#C4322B` + white on light) for record buttons,
//! recording badges, timeline keep ranges and the camera guide. Azure stays the interactive
//! accent: `focus`/`accent` = accent fill, `focus_text` = accent words/icons, `focus_ring` = 2 px
//! ring (distinct from the accent fill). Success green and warning amber remain status-only.
//!
//! Every widget reads semantic tokens from [`Palette`] only; raw hex values live here. Fonts:
//! Montserrat (UI + wordmark) and JetBrains Mono (numbers, timers, shortcuts), both SIL OFL 1.1,
//! bundled under `apps/desktop/assets/fonts/` with their licence files and registered through
//! `AppSpec::fonts` for deterministic headless snapshots.
//!
//! Note: sRGB hex colours must go through `Color::srgb_u8`; `Color { r, g, b, a }` components are
//! linear RGB and render washed out for the same numbers.

use rune::Color;

/// Font family names registered with Rune's text engine.
pub const FONT_SANS: &str = "Montserrat";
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

    pub const SIDEBAR_W: f32 = 240.0;
    pub const PAGE_PAD: f32 = 32.0;
    pub const CONTROL_H: f32 = 36.0;
    pub const CONTROL_H_SM: f32 = 30.0;
    pub const R_CONTROL: f32 = 6.0;
    pub const R_CARD: f32 = 10.0;
    pub const ASSET_ROW_H: f32 = 68.0;
    pub const ASSET_ROW_PITCH: f32 = 76.0;
}

/// Type scale: Montserrat (400/500/600/700) for UI copy and JetBrains Mono (500/700) for
/// numbers, timers and shortcut hints. Screen display titles and the wordmark are Bold (700).
#[allow(dead_code)] // Complete type scale: larger steps are reserved for upcoming screens/overlays.
pub mod ts {
    use rune::TextStyle;

    pub const DISPLAY: TextStyle = TextStyle::new(28.0, 700.0).lh(34.0).tracking(-0.3);
    pub const TITLE: TextStyle = TextStyle::new(20.0, 600.0).lh(26.0).tracking(-0.1);
    pub const HEADING: TextStyle = TextStyle::new(16.0, 600.0).lh(22.0);
    pub const BODY: TextStyle = TextStyle::new(14.0, 400.0).lh(20.0);
    pub const BODY_MEDIUM: TextStyle = TextStyle::new(14.0, 500.0).lh(20.0);
    pub const BODY_SEMI: TextStyle = TextStyle::new(14.0, 600.0).lh(20.0);
    /// Supporting copy under titles and inside cards.
    pub const BODY_SMALL: TextStyle = TextStyle::new(13.0, 400.0).lh(18.0);
    pub const LABEL: TextStyle = TextStyle::new(13.0, 500.0).lh(18.0);
    pub const BUTTON: TextStyle = TextStyle::new(13.0, 600.0).lh(19.0);
    pub const CAPTION: TextStyle = TextStyle::new(12.0, 400.0).lh(17.0);
    pub const CAPTION_MEDIUM: TextStyle = TextStyle::new(12.0, 500.0).lh(17.0);
    /// Wordmark ("RustyCorder"): Montserrat Bold, tracking −0.012 em (−0.2 px at 16 px).
    /// 16 px keeps the 240 pt rail wide enough for mark + wordmark + "by OmSoft" on one row
    /// with breathing room at the right padding.
    pub const BRAND: TextStyle = TextStyle::new(16.0, 700.0).lh(22.0).tracking(-0.2);
    /// Subdued "by OmSoft" credit set beside the wordmark on the same baseline (11 px).
    pub const BYLINE: TextStyle = TextStyle::new(11.0, 500.0).lh(15.0);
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

fn ca(r: u8, g: u8, b: u8, a: f32) -> Color {
    Color::srgb_u8(r, g, b).alpha(a)
}

/// Resolved colours for one appearance ("Noche" dark or "Día" light). Copyable and cheap; build
/// with [`Palette::new`] (content) or [`Palette::sidebar`] (always-navy rail).
#[derive(Clone, Copy)]
pub struct Palette {
    // Base tokens (branding/tokens.json → themes.<theme>.palette).
    pub bg: Color,
    pub surface: Color,
    pub surface_high: Color,
    pub border: Color,
    pub text: Color,
    pub text_muted: Color,
    /// Record red fill: record buttons, recording state, kept ranges, camera guide.
    pub signal: Color,
    /// Accent fill: primary buttons, selected segments, switch tracks, caret.
    pub focus: Color,
    /// Accent text and icons (safe for words on `surface`/`bg`/soft accents).
    pub focus_text: Color,
    /// 2 px focus ring colour, always distinct from the accent fill.
    pub focus_ring: Color,
    /// Accent fill for brand rules (same as `focus` on content themes; bright azure on the rail).
    pub accent: Color,
    pub success: Color,
    /// Paused / caution (amber). Text-safe value in both themes.
    pub warning: Color,
    pub danger: Color,

    // Derived tokens: alpha blends of the base palette, named by role so widgets never blend.
    /// Text and glyphs drawn on `signal` (record red) fills.
    pub ink: Color,
    /// Text drawn on `focus` / `accent` fills.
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
    /// Resolves the application theme: `true` = "Noche" (dark), `false` = "Día" (light).
    /// Mirrors `branding/tokens.json` → `themes.dark.palette` / `themes.light.palette`.
    #[must_use]
    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
                bg: c(0x00, 0x1B, 0x3F),
                surface: c(0x00, 0x21, 0x4D),
                surface_high: c(0x00, 0x29, 0x5C),
                border: ca(0x8F, 0xBC, 0xFF, 0.20),
                text: c(0xF2, 0xF7, 0xFF),
                text_muted: c(0x9D, 0xB3, 0xD6),
                signal: c(0xFF, 0x7A, 0x7A),
                focus: c(0x5A, 0xA2, 0xFF),
                focus_text: c(0x8F, 0xBC, 0xFF),
                focus_ring: c(0x8F, 0xBC, 0xFF),
                accent: c(0x5A, 0xA2, 0xFF),
                success: c(0x4F, 0xD6, 0xA0),
                warning: c(0xFF, 0xB4, 0x54),
                danger: c(0xFF, 0x8A, 0x8A),
                ink: c(0x2A, 0x08, 0x08),
                ink_dark: c(0x00, 0x1B, 0x3F),
                border_soft: ca(0x8F, 0xBC, 0xFF, 0.10),
                hover: ca(0x8F, 0xBC, 0xFF, 0.07),
                press: ca(0x8F, 0xBC, 0xFF, 0.12),
                signal_soft: ca(0xFF, 0x7A, 0x7A, 0.15),
                signal_line: ca(0xFF, 0x7A, 0x7A, 0.50),
                focus_soft: ca(0x5A, 0xA2, 0xFF, 0.16),
                focus_line: ca(0x5A, 0xA2, 0xFF, 0.56),
                focus_select: c(0x1F, 0x4E, 0x97),
                warning_soft: ca(0xFF, 0xB4, 0x54, 0.14),
                warning_line: ca(0xFF, 0xB4, 0x54, 0.45),
                success_soft: ca(0x4F, 0xD6, 0xA0, 0.14),
                success_line: ca(0x4F, 0xD6, 0xA0, 0.45),
                danger_soft: ca(0xFF, 0x7A, 0x7A, 0.15),
                danger_line: ca(0xFF, 0x7A, 0x7A, 0.45),
                shadow: ca(0x00, 0x06, 0x14, 0.55),
                scrim: ca(0x00, 0x08, 0x18, 0.64),
                scrim_soft: ca(0x00, 0x08, 0x18, 0.32),
            }
        } else {
            Self {
                bg: c(0xF3, 0xF6, 0xFB),
                surface: c(0xFF, 0xFF, 0xFF),
                surface_high: c(0xEA, 0xF1, 0xF9),
                border: c(0xD7, 0xE1, 0xEE),
                text: c(0x0B, 0x1F, 0x3A),
                text_muted: c(0x4B, 0x5E, 0x78),
                signal: c(0xC4, 0x32, 0x2B),
                focus: c(0x00, 0x61, 0xFF),
                focus_text: c(0x00, 0x52, 0xD9),
                focus_ring: c(0x00, 0x47, 0xBF),
                accent: c(0x00, 0x61, 0xFF),
                success: c(0x0B, 0x6B, 0x45),
                warning: c(0x8A, 0x56, 0x08),
                danger: c(0xB4, 0x23, 0x18),
                ink: c(0xFF, 0xFF, 0xFF),
                ink_dark: c(0xFF, 0xFF, 0xFF),
                border_soft: c(0xE6, 0xED, 0xF6),
                hover: ca(0x0B, 0x1F, 0x3A, 0.045),
                press: ca(0x0B, 0x1F, 0x3A, 0.08),
                signal_soft: ca(0xC4, 0x32, 0x2B, 0.10),
                signal_line: ca(0xC4, 0x32, 0x2B, 0.45),
                focus_soft: ca(0x00, 0x61, 0xFF, 0.10),
                focus_line: ca(0x00, 0x61, 0xFF, 0.42),
                focus_select: c(0xCF, 0xE2, 0xFF),
                warning_soft: ca(0xF2, 0xA9, 0x3B, 0.16),
                warning_line: ca(0xF2, 0xA9, 0x3B, 0.55),
                success_soft: ca(0x0F, 0x7A, 0x4F, 0.10),
                success_line: ca(0x0F, 0x7A, 0x4F, 0.40),
                danger_soft: ca(0xB4, 0x23, 0x18, 0.10),
                danger_line: ca(0xB4, 0x23, 0x18, 0.40),
                shadow: ca(0x06, 0x18, 0x36, 0.22),
                scrim: ca(0x03, 0x0F, 0x24, 0.48),
                scrim_soft: ca(0x03, 0x0F, 0x24, 0.20),
            }
        }
    }

    /// Dark "Noche" palette (convenience constructor for tests and future theme overrides).
    #[allow(dead_code)]
    #[must_use]
    pub fn dark() -> Self {
        Self::new(true)
    }

    /// Light "Día" palette (convenience constructor for tests and future theme overrides).
    #[allow(dead_code)]
    #[must_use]
    pub fn light() -> Self {
        Self::new(false)
    }

    /// Sidebar rail palette: the brand navy in every theme (Noche and Día alike). Mirrors
    /// `branding/tokens.json` → `sidebar` via [`SidebarPalette`]; `dark` is true because the
    /// rail is a dark navy surface, not because of the selected application theme.
    #[must_use]
    pub fn sidebar(&self) -> Self {
        let s = SidebarPalette::new();
        Self {
            bg: s.bg,
            surface: s.bg,
            surface_high: s.raised,
            border: s.hairline,
            text: s.text,
            text_muted: s.muted,
            // Recording stays semantic red on the rail; azure is the navigation accent.
            signal: s.danger,
            focus: s.focus,
            focus_text: s.accent_text,
            focus_ring: s.focus,
            accent: s.accent,
            success: s.success,
            warning: s.warning,
            danger: s.danger_text,
            ink: s.danger_ink,
            ink_dark: s.accent_ink,
            border_soft: s.hairline_soft,
            hover: s.hover,
            press: s.press,
            signal_soft: s.danger_soft,
            signal_line: s.danger.alpha(0.50),
            focus_soft: s.accent_soft,
            focus_line: s.accent_line,
            focus_select: s.accent.alpha(0.35),
            warning_soft: s.warning_soft,
            warning_line: s.warning.alpha(0.45),
            success_soft: s.success_soft,
            success_line: s.success.alpha(0.45),
            danger_soft: s.danger_soft,
            danger_line: s.danger_text.alpha(0.45),
            shadow: s.shadow,
            scrim: s.scrim,
            scrim_soft: s.shadow_soft,
        }
    }
}

/// Brand-navy sidebar tokens, identical in both themes. Mirrors `branding/tokens.json` →
/// `sidebar` (contrast on `#003473`: text 11.2:1, soft 8.8:1, muted 7.1:1, sky 6.2:1,
/// accent ink on bright azure 6.6:1, status text 4.8–6.9:1, focus ring 6.2:1).
#[derive(Clone, Copy)]
#[allow(dead_code)] // Full rail token set from branding/tokens.json → sidebar: tests assert every
// contrast pair and future rail widgets read the remaining tokens.
pub struct SidebarPalette {
    /// Brand navy field (`navy.700`, `#003473`).
    pub bg: Color,
    /// Raised navy (`navy.600`-ish `#00418A`) for open rows and tiles.
    pub raised: Color,
    /// Sunken navy for inputs (`ink.800`).
    pub input_bg: Color,
    pub kbd_bg: Color,
    /// 10 % ice wash for hover states.
    pub hover: Color,
    /// Sunken navy (`ink.850`) for press states and the status chip.
    pub press: Color,
    pub hairline: Color,
    pub hairline_soft: Color,
    pub overlay_border: Color,
    /// Primary text (`azure.050`).
    pub text: Color,
    /// Secondary text (`azure.200`).
    pub text_soft: Color,
    /// Inactive labels and metadata (`#A9C8F5`).
    pub muted: Color,
    /// Placeholders, counts and accent icons (`azure.300` sky).
    pub faint: Color,
    pub disabled: Color,
    /// Bright azure fill for rail accents (`azure.400`, never `#0061FF` on navy).
    pub accent: Color,
    /// Ink text on the accent fill (`ink.900`).
    pub accent_ink: Color,
    /// Selected row wash (16 % bright azure over the rail).
    pub accent_soft: Color,
    /// Selected row outline (60 % sky).
    pub accent_line: Color,
    /// Accent text on navy (sky).
    pub accent_text: Color,
    /// Focus ring on navy (sky).
    pub focus: Color,
    pub success: Color,
    pub success_soft: Color,
    pub success_text: Color,
    pub warning: Color,
    pub warning_soft: Color,
    pub warning_text: Color,
    /// Recording red on navy.
    pub danger: Color,
    pub danger_ink: Color,
    pub danger_soft: Color,
    pub danger_text: Color,
    pub scrim: Color,
    pub shadow: Color,
    pub shadow_soft: Color,
}

impl SidebarPalette {
    #[must_use]
    pub fn new() -> Self {
        Self {
            bg: c(0x00, 0x34, 0x73),
            raised: c(0x00, 0x41, 0x8A),
            input_bg: c(0x00, 0x29, 0x5C),
            kbd_bg: c(0x00, 0x30, 0x6A),
            hover: ca(0xC9, 0xDE, 0xFF, 0.10),
            press: c(0x00, 0x21, 0x4D),
            hairline: ca(0xC9, 0xDE, 0xFF, 0.30),
            hairline_soft: ca(0xC9, 0xDE, 0xFF, 0.14),
            overlay_border: ca(0xC9, 0xDE, 0xFF, 0.34),
            text: c(0xF2, 0xF7, 0xFF),
            text_soft: c(0xC9, 0xDE, 0xFF),
            muted: c(0xA9, 0xC8, 0xF5),
            faint: c(0x8F, 0xBC, 0xFF),
            disabled: ca(0xF2, 0xF7, 0xFF, 0.40),
            accent: c(0x5A, 0xA2, 0xFF),
            accent_ink: c(0x00, 0x1B, 0x3F),
            accent_soft: ca(0x5A, 0xA2, 0xFF, 0.16),
            accent_line: ca(0x8F, 0xBC, 0xFF, 0.60),
            accent_text: c(0x8F, 0xBC, 0xFF),
            focus: c(0x8F, 0xBC, 0xFF),
            success: c(0x4F, 0xD6, 0xA0),
            success_soft: ca(0x4F, 0xD6, 0xA0, 0.16),
            success_text: c(0x4F, 0xD6, 0xA0),
            warning: c(0xFF, 0xB4, 0x54),
            warning_soft: ca(0xFF, 0xB4, 0x54, 0.16),
            warning_text: c(0xFF, 0xB4, 0x54),
            danger: c(0xFF, 0x7A, 0x7A),
            danger_ink: c(0x2A, 0x08, 0x08),
            danger_soft: ca(0xFF, 0x7A, 0x7A, 0.16),
            danger_text: c(0xFF, 0x8A, 0x8A),
            scrim: ca(0x00, 0x08, 0x18, 0.64),
            shadow: ca(0x00, 0x06, 0x14, 0.55),
            shadow_soft: ca(0x00, 0x06, 0x14, 0.35),
        }
    }
}

impl Default for SidebarPalette {
    fn default() -> Self {
        Self::new()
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
