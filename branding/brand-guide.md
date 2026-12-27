# RustyCorder Brand Guide

Version 1.0 · December 2026 · Companion files: [`tokens.json`](tokens.json) (machine-readable tokens: colors, themes Noche/Día, sidebar, icon sizes, verified contrast pairs) · [`fonts/`](fonts) (bundled Montserrat, SIL OFL 1.1) · Generator: [`tools/generate_brand.py`](tools/generate_brand.py) (Pillow + fontTools, no other dependencies).

---

## 1. Brand at a glance

| | |
|---|---|
| **Name** | RustyCorder (one word, capital R and capital C — never "Rustycorder", "Rusty Corder" or "RUSTYCORDER") |
| **Descriptor** | Local-first screen recorder, screenshot tool and light editor |
| **Tagline** | **EN:** Capture it. Keep it yours. · **ES:** Captúralo. Se queda contigo. |
| **Personality** | Calm, technical, precise, unobtrusive. A quiet tool that stays out of the frame. |
| **Idea** | **The capture loop** — the frame that wraps around the moment |
| **Category** | Windows screen recorder, screenshot tool and non-destructive editor: local library, optional projects, `.rcproj` bundles, FFmpeg sidecar. No accounts, cloud sync or telemetry. |

**Origin of the visual language.** RustyCorder borrows the visual grammar of [omsoft.com.mx](https://omsoft.com.mx) (Uruapan, Michoacán) — deep, confident blues, generous rounding, connected rounded-loop forms and a calm, professional tone — sharing the **Navy & Azure** visual language with [RustyTerm](https://github.com/systemEDOM/rustyterm). The mark, wordmark, app icon and all files in `branding/` are **original artwork**. No OmSoft logo, files or trademarks are copied or included, and no RustyTerm mark geometry (closed loop, tangent chevron or cursor bar) is reused: RustyCorder's symbol is an open rounded frame with a record dot at its corner. Do not present RustyCorder as an official OmSoft product, partner or endorsement without written authorization from OmSoft.

---

## 2. Logo

### 2.1 Concept — "the capture loop"

![RustyCorder mark](logo-mark.svg)

One continuous loop, one accent:

1. **The frame loop** — a rounded-square capture frame drawn with one uniform stroke (round caps and joins). It wraps the screen like a viewfinder or a crop frame: the product captures a rectangle of the world and keeps it.
2. **The open corner** — the loop does not close at the top-right. The gap is deliberate: capture always stays open to the next moment.
3. **The record dot** — a single solid bright-azure disc sits in that opening. It is the only accent colour and the only filled shape: the recording, the screenshot, the moment being captured.

The mark never changes parts: the loop is never closed, the dot is never outlined and no second accent is added.

### 2.2 Construction (64-unit grid)

| Element | Geometry |
|---|---|
| Tile (app icon) | 64 × 64 rounded square, corner radius **15**, fill `navy.700` `#003473`, transparent corners |
| Frame loop | rounded square inset **12** (x/y 12 → 52), corner radius **13.5**, stroke **8.2**, round caps/joins |
| Opening | loop ends at the top edge **x = 33** and the right edge **y = 31** (both round caps) |
| Record dot | solid circle centre **(46, 18)**, radius **7.2** |
| Loop path | `M33 12 H25.5 A13.5 13.5 0 0 0 12 25.5 V38.5 A13.5 13.5 0 0 0 25.5 52 H38.5 A13.5 13.5 0 0 0 52 38.5 V31` |

At 16 px the loop reads as a rounded frame with a bright dot at the top-right corner. The dot never touches the loop caps: at least 2 grid units of clear navy separate them.

### 2.3 Versions and files

| Version | Files | Use on |
|---|---|---|
| App icon / favicon | `app-icon.svg`, `favicon.svg`, `favicon.ico`, `icon-16/32/64/128/256/512.png` | Windows executable, installer, taskbar, title bar, browser tab, README header |
| Symbol | `logo-mark.svg` (navy loop + `#0061FF` dot), `logo-mark-dark.svg` (white loop + `#5AA2FF` dot), `logo-mark-mono.svg` (single `currentColor`) | Avatars, rail/toolbar marks, one-colour print, watermarks |
| Horizontal lockup, light | `logo-primary.svg`, `logo-primary.png` (1440 × 424, transparent) | White / `#F3F6FB` / `#F2F7FF` surfaces, light README |
| Horizontal lockup, dark | `logo-dark.svg`, `logo-dark.png` (1440 × 424, transparent) | Navy fields `#001B3F`–`#003473`, dark README |
| Banner lockup | `logo-lockup.png` (1680 × 568, opaque navy field with soft glow) | README hero, release notes headers, social preview |
| Wordmark only | `wordmark.svg`, `wordmark-dark.svg` | When the symbol already appears nearby |

Wordmark: **Montserrat Bold (700)**, tracking −0.012 em, one word with capital R and capital C ("RustyCorder"). The SVGs are outlined paths (no font dependency); the PNGs are rendered from the same layout. The bundled TTFs are third-party OFL files, not part of the logo.

### 2.4 Clear space, sizes and lockup

- **Clear space:** keep at least **0.5 × loop ink height** free on every side. All lockup files already include it.
- **Horizontal lockup:** symbol box height = **2.32 ×** wordmark cap height; gap = **0.30 ×** cap height from the dot's right ink edge to the left edge of the "R"; the loop's bottom ink rests on the wordmark baseline. Minimum width **140 px**; below 24 px use the icon or symbol files, never the lockup.
- **Symbol minimum:** 16 px.
- **App icon:** use the delivered navy squircle (radius 15/64, transparent corners). Do not rebuild the tile from the bare symbol or add a second border.

### 2.5 Do / Don't

| Do | Don't |
|---|---|
| Use the dark lockup on `#001B3F`, `#00214D`, `#00295C`, `#002F6C`, `#003473` | Place `#0061FF` accents on navy (2.4:1) or any lockup on azure/mid-blues |
| Use the light lockup on white, `#F3F6FB`, `#F2F7FF` | Recolour the loop, swap the dot for another accent, add gradients/shadows/bevels |
| Keep the 0.5 × loop-height clear space | Close the top-right opening, rotate, stretch, outline or add a second dot |
| Use the mono symbol for one-colour contexts | Retype the wordmark in another weight/font or write "Rustycorder" |
| Pair the brand with real screenshots (synthetic demo data only) | Animate or blink the mark or the dot in the logo |
| Credit "omsoft.com.mx" in the app rail | Imply OmSoft built, endorses or hosts RustyCorder without written permission |

---

## 3. Color

### 3.1 Core palette

| Name | Token | Hex | Role |
|---|---|---|---|
| Ink | `ink.900` | `#001B3F` | Dark canvas, deepest field |
| Midnight | `ink.850` | `#00214D` | Dark panels, raised dark surfaces |
| Deep | `ink.800` | `#00295C` | Highest dark surface, sunken rail fields |
| Harbor | `ink.750` | `#002F6C` | Dark selected states |
| **Navy** | `navy.700` | `#003473` | **Brand navy**: app icon tile, sidebar rail, light lockup |
| Support blue | `navy.600` | `#004FA5` | Gradients and glows |
| **Electric azure** | `azure.500` | `#0061FF` | **Accent on light**: dot in light lockup, primary fill, links |
| **Bright azure** | `azure.400` | `#5AA2FF` | **Accent on navy**: dot in dark lockup, rail accent, dark primary fill |
| Sky | `azure.300` | `#8FBCFF` | Accent words/icons on navy, light-theme dark accents (`#0052D9` for words on white) |
| Ice / Mist / Paper | `azure.200/100/050` | `#C9DEFF` / `#E6F0FF` / `#F2F7FF` | Washes, selected rows, soft brand fills |
| Neutral | `neutral.white` + slate ramp | `#FFFFFF`, `#F3F6FB` … `#0F172A` | Panels, borders, quiet text |

**Accent rule.** `#0061FF` is for light surfaces; `#5AA2FF` is the same accent lifted for navy; `#8FBCFF` (sky) is for words/icons on navy; `#0052D9` is accent text on light surfaces. Status colours never borrow the accent.

### 3.2 Application themes — Noche (dark) and Día (light)

The app follows the **OS light/dark setting** (`Cx::system_dark()` in `main.rs::view`): "Noche" on a dark system, "Día" on a light one. There is no in-app theme switch in v0.1. The rail never changes (see 3.4). `Palette::new(dark)` in `apps/desktop/src/theme.rs` maps 1:1 to `tokens.json` → `themes.<theme>.palette`. Headless snapshots pick the theme with Rune's `--theme dark|light` flag, which flips `Env::system_dark` (so `--scene home --theme light --snap` renders Día).

| Role (Palette field) | Noche (dark) | Día (light) | Use |
|---|---|---|---|
| Canvas `bg` | `#001B3F` | `#F3F6FB` | Window and page field |
| Panel `surface` | `#00214D` | `#FFFFFF` | Cards, rows, dialogs |
| Control fill `surface_high` | `#00295C` | `#EAF1F9` | Neutral buttons, inputs inside cards, toggle tracks |
| Hairline `border` | `rgba(143,188,255,.20)` | `#D7E1EE` | Card and control outlines |
| Soft hairline `border_soft` | `rgba(143,188,255,.10)` | `#E6EDF6` | Dividers |
| Text `text` | `#F2F7FF` | `#0B1F3A` | Primary copy |
| Muted text `text_muted` | `#9DB3D6` | `#4B5E78` | Metadata, captions, placeholders |
| **Accent fill** `focus` / `accent` | `#5AA2FF` | `#0061FF` | Primary buttons, selected segments, controls |
| Text on accent `ink_dark` | `#001B3F` | `#FFFFFF` | Labels on accent fills |
| Accent text `focus_text` | `#8FBCFF` | `#0052D9` | Links, hints, accent badges on light |
| Focus ring `focus_ring` | `#8FBCFF` | `#0047BF` | 2 px ring, 2 px offset |
| Accent subtle `focus_soft` | `rgba(90,162,255,.16)` | `rgba(0,97,255,.10)` | Selected segments, icon tiles, guide tint |
| Accent line `focus_line` | `rgba(90,162,255,.56)` | `rgba(0,97,255,.42)` | Selected segment outline |
| **Record red** `signal` | `#FF7A7A` | `#C4322B` | Recording affordance: record buttons, recording badges, timeline kept ranges, camera guide |
| Text on record `ink` | `#2A0808` | `#FFFFFF` | Labels on record red |
| Record soft/line `signal_soft` / `signal_line` | `rgba(255,122,122,.15 / .50)` | `rgba(196,50,43,.10 / .45)` | Badges, state dots, recording card border |
| Success `success` | `#4FD6A0` | `#0B6B45` | Saved, active encoder, export strip |
| Warning `warning` | `#FFB454` | `#8A5608` | Paused, unsaved-changes chip, warnings |
| Danger `danger` | `#FF8A8A` | `#B42318` | Errors, failed state, delete actions |
| Hover / press | `rgba(143,188,255,.07 / .12)` | `rgba(11,31,58,.045 / .08)` | Pointer states |
| Shadow / scrim | `rgba(0,6,20,.55)` / `rgba(0,8,24,.64)` | `rgba(6,24,54,.22)` / `rgba(3,15,36,.48)` | Elevation and modal dim |

**Recording affordance (decision).** Screen recording is the product's primary action, so it keeps its own colour: **record red**, taken from the brand danger family (`#FF7A7A` fill with `#2A0808` ink on dark; `#C4322B` fill with white ink on light). Azure stays the interactive accent (primary/confirm buttons, focus, selection) and the brand dot; green and amber remain status-only. This keeps "Record"/"Stop" unmistakably red in both themes and leaves azure for "do the next thing" (Export, Create, Edit, Save). Record fills pass 7.3:1 (dark) and 5.5:1 (light); record badges and state labels on their soft fills pass 4.69:1 or better.

**Accessibility.** Every text and control pairing used by the UI meets WCAG 2.2 AA (body text ≥ 4.5:1, large text / focus rings / meaningful controls ≥ 3:1); the measured list lives in `tokens.json` → `accessibility.verifiedPairs` and is asserted by the UI test `palette_contrast_meets_aa_both_themes`. Disabled labels, decorative dividers and hover washes are exempt.

### 3.3 Status colors

| Role | Dark (Noche) | Light (Día) | Notes |
|---|---|---|---|
| Success | fill/text `#4FD6A0`, soft `rgba(79,214,160,.14)` | text `#0B6B45`, soft `rgba(15,122,79,.10)` | Saved state, export success, active encoder |
| Warning | fill/text `#FFB454`, soft `rgba(255,180,84,.14)` | text `#8A5608`, soft `rgba(242,169,59,.16)` | Paused, dirty/unsaved, bundle conflicts |
| Danger / record | fill `#FF7A7A`, text `#FF8A8A`, ink `#2A0808` | fill `#C4322B`, text `#B42318`, ink `#FFFFFF` | Failed state, errors; the fill doubles as record red |

### 3.4 Sidebar — brand navy in every theme

Only the rest of the UI switches between Noche, Día and the OS; the left rail (240 pt) is always `navy.700` `#003473` (identical tokens in both themes, `Palette::sidebar()`):

- Text `#F2F7FF` (11.2:1 on the rail), secondary `#C9DEFF` (8.8:1), muted `#A9C8F5` (7.1:1), sky accent words/icons `#8FBCFF` (6.2:1).
- Selected navigation row: 16 % bright-azure wash (`accent_soft`, ≈ `#0E4689` over the rail), 1 px sky-accent outline (`rgba(143,188,255,.60)`), a 3 px bright-azure left tick and sky mono index; label in `#F2F7FF`. Hover is a 10 % ice wash; press is `#00214D`.
- Brand header: the white vector mark (30 pt) with its bright-azure dot (`#5AA2FF`, never `#0061FF` on navy) beside "RustyCorder" in Montserrat Bold 16, with the small subdued **"by OmSoft"** credit (Montserrat Medium 11, muted `#A9C8F5`) on the wordmark's own baseline right beside the name; the descriptor "Capture · local-only" sits below the wordmark. The 240 pt rail is sized so mark + wordmark + credit share one row at these sizes with room to spare at the right padding; the credit is never a separate footer line.
- Status chip sits on sunken navy `#00214D`; state colours stay semantic (recording red, paused amber, error red, idle muted).
- Footer: a tiny **"omsoft.com.mx"** link (`https://omsoft.com.mx`, opens in the default browser; mono 11 in sky `#8FBCFF`, with hover/press and focus ring), above the build/demo note.
- The rail's app-drawn mark is a vector (`El::stroke_svg`, 64-unit grid geometry scaled to the element size), never a bitmap; the window/taskbar icon is the rasterised app icon (`rune::set_app_icon` with `assets/icon-256.png` embedded via `include_bytes!`).

---

## 4. Typography

| Family | Role | Bundled weights | License |
|---|---|---|---|
| **Montserrat** | UI, display, wordmark, labels | Regular 400, Medium 500, SemiBold 600, Bold 700 | SIL OFL 1.1 — © The Montserrat Project Authors |
| **JetBrains Mono** | Numbers, timers, shortcuts, paths, technical meta | Medium 500, Bold 700 | SIL OFL 1.1 — © The JetBrains Mono Project Authors |

Rune resolves Montserrat's typographic family (name ID 16), so the four files register as one family. ExtraBold 800 and JetBrains Mono Regular 400 are not used by the app and are not bundled. Type scale lives in `theme.rs` → `ts` (display 28/700, title 20/600, heading 16/600, wordmark 16/700 tracking −0.2 px, brand byline 11/500, body 14/400, labels 13/500, captions 12, mono badges 10.5/700). Sentence case everywhere; no all-caps labels except short badge tokens. OFL licence texts sit next to the fonts under `apps/desktop/assets/fonts/`.

---

## 5. App icon and favicon

- Navy squircle `#003473` (radius 15/64), white frame loop, bright-azure record dot `#5AA2FF`; transparent corners; no border or shadow inside the bitmap.
- Use `icon-256.png` for the window/taskbar icon (`rune::set_app_icon`, embedded in the binary), `icon-512.png` for stores/docs, `favicon.ico` (16/32/48/256) and `favicon.svg` for web, and the `icon-*` sizes for installer artwork. The icon must read at **16 px**; never redraw it from the bare symbol.
- Regenerate everything with `python branding/tools/generate_brand.py` (from the repo root); it also refreshes `tokens.json` contrast pairs and copies `icon-256.png` into `apps/desktop/assets/`.

---

## 6. Motion and voice

- State changes only: 90 ms press, 120 ms hover, 200 ms overlays, 220 ms toasts; no looping decoration, no animated brand mark, no blinking logo dot.
- Voice: sentence case, second person, no hype or exclamation marks ("Recording saved", "Exported "Cut clip"", "Import bundle"). Errors state cause and next step plainly.

---

*RustyCorder brand v1.0 · Original artwork and tokens, generated by `branding/tools/generate_brand.py`. The deep-blue palette, rounded geometry and calm tone are inspired by [omsoft.com.mx](https://omsoft.com.mx) and shared with the [RustyTerm](https://github.com/systemEDOM/rustyterm) project; OmSoft's and RustyTerm's names, logos and trademarks remain the property of their owners. Montserrat and JetBrains Mono are third-party SIL OFL 1.1 fonts, unmodified from their upstream releases.*
