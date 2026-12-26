# UX spec and product flows — Rustycorder

Companion to `docs/architecture.md` (how it is built) and `docs/data-formats.md` (what is stored). This file
defines what the user sees and how the app should feel. Framework-independent: screens and tokens map onto
Rune/rune-kit, but the spec is the source of truth (ADR-0002).

## 1. Principles

1. **Capture in one action.** From the home screen or a global hotkey, a screenshot or a screen recording
   (monitor or region) starts without creating a project, choosing an output path or opening a library.
2. **Projects are optional.** Everything lands in the library; quick captures stay in “Capturas rápidas”.
   Projects group assets, default presets and bundle export when you want them.
3. **Fast and quiet.** Tray-first, instant hotkeys, no blocking spinners for local actions, no upsell, no
   telemetry consent screens, no account. Heavy work always shows progress and can be cancelled.
4. **The screen is sensitive.** Recording is always visible (tray icon state + HUD). Camera/mic are off unless
   used. Our own windows never appear in captures.
5. **Everything local.** Destructive actions are reversible (trash) or confirmed; nothing leaves the machine.
6. **Keyboard first, mouse friendly.** Every action reachable by keyboard; every interactive control has a
   role, label and visible focus.

## 2. Information architecture

Main window (sidebar): **Inicio** (quick capture) · **Biblioteca** · **Proyectos** · **Ajustes** (bottom).
Opened on demand from tray/hotkey/launch; closing hides to tray by default (setting). The Editor opens from a
library item / project asset / "Editar" after stopping a recording. Onboarding appears on first run.

Overlays (no taskbar entry, excluded from capture): **Region picker**, **Countdown**, **Recording HUD**,
**Toasts**, **Dialogs**.

Tray icon: idle / recording (red dot) / paused (amber dot), tooltip shows state + elapsed time when active.

## 3. Screens

### 3.1 Inicio — Captura rápida (default)
- Header: “Rustycorder” + state chip (`Listo`, `Grabando 00:42`, `Pausado`).
- **Capture cards (primary actions):**
  - **Grabar pantalla** — records the selected monitor (or the one under the mouse if it changed and
    “preguntar cada vez” is on; default = remembers last used).
  - **Grabar región** — opens the region picker, then records that region.
  - **Captura** — full screenshot of the selected monitor (or all monitors for “Pantalla completa” in the
    monitor dropdown: entries `Pantalla 1 · 1920×1080`, …, `Todas las pantallas`).
  - **Captura de región** — opens the region picker, saves the selected area.
- **Quick options row:** Monitor (select with thumbnail), Micrófono (`Sin audio`, system default, other mics),
  Cámara (toggle; off by default; M3), Audio del sistema (toggle; M3), and a “Más opciones” popover
  (fps 30/60, quality, countdown, cursor on/off) — these edit the active preset in place or ask to duplicate
  (presets CRUD lives in Settings/Projects; quick edits create a “Personalizado” preset).
- **Recent captures strip:** last 6 assets (thumbnail + name + duration/size); click opens viewer/editor.
- **Shortcut hints** on cards (`Ctrl+Shift+R`, etc.).
- While recording, the cards are replaced by a compact **recording panel**: timer, pause/resume, stop, “Abrir
  HUD”, note that the window hides while recording when that setting is on.

### 3.2 Biblioteca
- Toolbar: search field, segmented filter (`Todo` · `Grabaciones` · `Capturas`), sort (`Recientes` · `Nombre`),
  view toggle (grid · list).
- Grid: virtualized cards (16:9 thumbnail or checkered placeholder for loading), kind badge, name (inline
  rename F2), duration + resolution for recordings, dimensions + size for screenshots, relative date group
  headers (`Hoy`, `Ayer`, `Esta semana`, date).
- Item actions (hover menu + context menu): Abrir, Editar (recordings), Exportar video…, Mostrar en carpeta,
  Copiar ruta, Renombrar, Mover a proyecto ▸, Eliminar (→ trash, with toast + “Deshacer” while not purged).
- Empty state: illustration + “Aún no hay capturas” + buttons Grabar pantalla / Captura.
- Loading state: skeleton cards; thumbnails fade in as they arrive; errors show a small broken-thumb badge.

### 3.3 Proyectos
- List: cards with name, asset count, last updated; “Nuevo proyecto” (name, optional description); delete
  (assets move to quick captures — never deleted).
- Project detail: editable name/description, default record preset selector, asset grid (same component as
  library, filtered), actions: **Exportar proyecto (.rcproj)**, **Importar bundle…**, “Mover capturas aquí”
  (from library multi-select or item menu), delete project.
- Empty state: “Este proyecto aún no tiene capturas” + quick record buttons that will record into this project.

### 3.4 Editor (M4)
- Header: back, asset name, undo/redo, **Exportar** (primary). Unsaved-changes indicator (autosave makes it
  brief).
- Stage: frame preview of the source at the playhead (letterboxed 16:9), crop handles when crop mode is
  active; filmstrip timeline below with keep-ranges, trim handles, split marker, playhead (drag/click to
  scrub), zoom slider; keyboard: `S` split at playhead, `Delete` remove selected range, `Ctrl+Z/Y`
  undo/redo, `Ctrl+E` export, `Esc` back.
- Inspector (right): Crop (none / custom via drag or numeric %, reset) · Camera (visible toggle, corner presets
  `↖ ↗ ↙ ↘`, size slider 10–40 %, only when the asset has a camera track) · Audio (mic volume, system volume,
  mute) · Output (export preset).
- Preview note: v1 shows frame-at-playhead (refreshed after scrub idle, cached); no motion playback in-app.
- Export dialog: output name (default `<name> (editado)`), preset, destination (`Biblioteca` default —
  produces a new asset; optional external folder), Export. Bottom **export drawer**: list with progress bars,
  cancel, completed actions (Abrir, Mostrar en carpeta, Copiar ruta).

### 3.5 Ajustes
Sections (left nav inside the screen or stacked):
- **General:** library folder (picker), language (`English` / `Español` / `Sistema`), close to tray, minimize
  to tray, hide window while recording, countdown seconds.
- **Grabación:** default record preset, fps default, quality, encoder (`Automático` — shows the detected
  encoder: NVENC/AMF/QSV/MF/x264 or “modo compatibilidad”), cursor capture, “Abrir editor al detener” toggle.
- **Audio:** default mic, system audio default on/off, system volume.
- **Atajos:** table of actions with current shortcut + “Cambiar” capture control; conflict/unregisterable
  shortcuts show an inline error (“Usado por otra aplicación”) and keep the previous binding.
- **Almacenamiento:** library size, open folder, “Vaciar papelera”, export backup / import bundle, restore
  instructions link.
- **Actualizaciones (M6):** version, status, check/download/restart, release notes preview, toggles.
- **Acerca de:** version, license (MIT OR Apache-2.0), third-party notices (FFmpeg, fonts), links to docs.

### 3.6 Onboarding (first run)
3 short steps in one window: (1) welcome + privacy line (todo local, sin cuenta); (2) choose library folder
(default suggested) and show shortcuts; (3) done → “Abrir Rustycorder” / “Solo bandeja”. Records
`onboarding.done`.

## 4. Overlays

- **Region picker:** on a capture-region action, freeze the monitor under the cursor and show it full-screen
  *(alpha 2: implemented as a full-window modal in the main window over the frozen monitor frame, with the
  same drag/dim/label/Enter/Esc behavior; true per-display OS overlay windows are the later polish)*
  (one overlay per monitor, covering the virtual desktop) with dimmed outside area; drag to draw a rectangle
  (live W×H label in physical pixels near the cursor); adjust handles before confirming; `Enter` or mouse-up
  confirms (mouse-up confirms only if drag > 4 px; handles refine while still in the picker), `Esc` cancels,
  right-click cancels. Crosshair cursor; magnifier/zoom lens is a stretch (not v1). Snapshot is taken before
  the overlay appears, so overlay chrome never enters the screenshot/recording.
- **Countdown:** large 3-2-1 numerals centered on the capture target, non-activating, excluded from capture;
  skipped when countdown = 0.
- **Recording HUD:** small top-center pill (draggable between the top corners only if easy): red dot + elapsed
  time, Pause/Resume button, Stop button, mic indicator (muted/unmuted). Always on top, no taskbar entry,
  excluded from capture. Clicking Pause/Stop works without activating the main window.
- **Toasts:** bottom-right in the main window; system notification/tray balloon when the main window is
  hidden: “Captura guardada y copiada”, “Grabación guardada · Abrir · Mostrar en carpeta”, “Recuperada una
  grabación interrumpida”, errors with a short cause + action.

## 5. Core flows

1. **First run:** launch → onboarding → tray ready + hotkeys registered → main window (Inicio) or tray only.
2. **Quick screenshot (full):** `Ctrl+Shift+S` (or Captura) → capture monitor under cursor → PNG saved to
   library, copied to clipboard, DB row → toast. No window opens; total ≤ 250 ms.
3. **Screenshot region:** `Ctrl+Shift+A` → freeze snapshot → region picker → rectangle → crop snapshot → save
   + clipboard + toast.
4. **Quick record (monitor):** `Ctrl+Shift+R` (or Grabar pantalla) → countdown (per preset) → HUD + tray red →
   main window hides (default) → FFmpeg segment(s) + audio pipes → pause/resume via HUD/tray/hotkey → stop via
   HUD/tray/hotkey → finalize (concat + remux + optional audio mix/webcam overlay) → MP4 in library + toast
   with Abrir / Mostrar en carpeta.
5. **Region record:** Grabar región (or tray → Grabar región) → region picker → recording uses that rect
   (monitor-local physical pixels) → same as flow 4.
6. **Mic / no audio:** quick options choose device or `Sin audio`; no mic available → `Sin audio` selected
   with inline note; recording never blocked by missing devices.
7. **System audio + camera (M3):** toggles in quick options; live mic/camera meters/preview only while the
   main window is visible and not recording (camera preview requires explicit toggle).
8. **Projects & bundles (M3):** new project → record into it / move captures → Exportar proyecto → `.rcproj`
   file; import: choose file → preview (Nuevas · Ya existentes · Conflictos → se importan como nuevas) → Importar
   → toast with counts; imported assets appear in library.
9. **Edit & export (M4):** open recording → Editor → trim/split/crop/camera/volume → Exportar → progress in
   drawer → new asset in library → Abrir.
10. **Crash recovery:** app killed while recording → relaunch → reconciler finalizes/ adopts segments → toast
    “Recuperada una grabación interrumpida” and the asset is listed (marked `Recuperada` if it needs remux).
11. **Errors:** FFmpeg missing/incompatible → banner in Inicio + Ajustes with path/version and “Buscar de
    nuevo”; disk full → recording fails with clear cause and keeps partial segments; hotkey conflict → inline
    error in Ajustes and a one-time toast.

## 6. Keyboard shortcuts (defaults; configurable in Ajustes)

| Action | Default | Scope |
|---|---|---|
| Iniciar/detener grabación (última configuración) | `Ctrl+Shift+R` | global |
| Pausar/reanudar grabación | `Ctrl+Shift+P` | global |
| Captura completa (guardar + copiar) | `Ctrl+Shift+S` | global |
| Captura de región | `Ctrl+Shift+A` | global |
| Abrir Rustycorder | none (tray) | global |
| Navegar secciones | `Ctrl+1` … `Ctrl+4` | app |
| Buscar en biblioteca | `Ctrl+F` | app |
| Ajustes | `Ctrl+,` | app |
| Abrir seleccionado / Editar (biblioteca) | `Enter` / `E` | app |
| Renombrar | `F2` | app |
| Eliminar (a papelera) | `Delete` | app |
| Volver / cerrar diálogo | `Esc` | app |
| Editor: dividir en el cabezal | `S` | editor |
| Editor: exportar | `Ctrl+E` | editor |
| Editor: deshacer / rehacer | `Ctrl+Z` / `Ctrl+Y` | editor |

`PrintScreen` is intentionally not a default (Snipping Tool often owns it); it can be assigned manually if
registerable. Registration failures are always shown, never silent.

## 7. Visual language ("Navy & Azure")

Rustycorder shares the **Navy & Azure** visual family of RustyTerm (inspired by omsoft.com.mx's deep-blue,
rounded-loop language; all artwork is original). Source of truth: `branding/brand-guide.md`,
`branding/tokens.json` and `apps/desktop/src/theme.rs`.

- **Sidebar = brand constant.** The rail is always brand navy (`#003473`, white/sky text, bright-azure
  accent) in both themes, showing the mark, `Rustycorder` with a small `by OmSoft` on the same baseline,
  and a small `omsoft.com.mx` link plus `RustyTerm family` in the footer.
- **Content = OS-following light/dark.** `Palette::new(cx.system_dark())` resolves **"Noche"** (dark) or
  **"Día"** (light); there is no in-app theme switch (follow the OS). Semantic tokens only in widgets.

| Token | Noche (dark) | Día (light) |
|---|---|---|
| `bg` | `#001B3F` | `#F3F6FB` |
| `surface` | `#00214D` | `#FFFFFF` |
| `surface_high` | `#00295C` | `#EAF1F9` |
| `border` | rgba(143,188,255,.20) | `#D7E1EE` |
| `text` / `text_muted` | `#F2F7FF` / `#9DB3D6` | `#0B1F3A` / `#4B5E78` |
| `signal` (record red) | `#FF7A7A` | `#C4322B` |
| `focus` (accent fill) | `#5AA2FF` | `#0061FF` |
| `focus_text` / `focus_ring` | `#8FBCFF` / `#8FBCFF` | `#0052D9` / `#0047BF` |
| `success` / `warning` / `danger` | `#4FD6A0` / `#FFB454` / `#FF8A8A` | `#0B6B45` / `#8A5608` / `#B42318` |

- **Type:** UI font bundled **Montserrat** (Regular/Medium/SemiBold/Bold; display 28/700, title 20/600,
  heading 16/600, body 14/400, label 13/500, caption 12/400, wordmark 16/700 + byline 11/500); numbers,
  timers and shortcuts **JetBrains Mono** (Medium/Bold; timer-mono 14/700). Both SIL OFL 1.1 with licence
  files for deterministic headless snapshots.
- **Spacing:** 4 · 8 · 12 · 16 · 24 · 32; control height 32 (compact 28, large 44 for capture cards).
- **Radii:** 6 (controls) · 10 (cards) · 14 (dialogs/popovers) · full (pills). **Elevation:** dialog/popover
  shadow only; restrained borders otherwise.
- **Motion:** 120–200 ms snappy springs for hover/press/overlay enter; none for the recording timer; respect
  reduced-motion if Rune exposes it.
- **Components:** shared recorder widgets live in `apps/desktop/src/ui/` (capture cards, rows, segmented
  controls, switch, region selection layer, editor timeline/inspector, import dialog) and read palette
  tokens only; never duplicated per screen.
- **Icon/logo:** original "capture ring" mark (rounded loop + record dot), navy squircle app icon delivered
  in `branding/` (`icon-16/32/64/128/256/512.png`, `favicon.ico`, SVG sources, light/dark lockups, guide,
  tokens). In the app: vector mark drawn from the SVG path in the sidebar, `icon-256.png` via
  `rune::set_app_icon` for window/taskbar/Alt+Tab, embedded `.ico` in the `.exe` and Inno Setup installer.

## 8. Accessibility and language

- Every interactive control: `role`, `label`, keyboard reachable, visible focus ring (2 px `focus`). Overlays
  are dialogs (`role=dialog`, labelled) with Esc cancel, Enter confirm, focus trapped while open, focus
  restored on close. Live regions announce recording state changes, capture saved, export finished, errors.
  Timer text has an accessible label (“Grabando, 42 segundos”).
- Contrast ≥ 4.5:1 for body text, ≥ 3:1 for large text/controls; verified when tokens change.
- Strings live in one place per locale (EN default, ES in M5-04); no hard-coded user-facing text in widgets.
  Dates/times respect system locale; file names use stable ASCII-safe patterns.

## 9. Error, empty and loading states (must exist before a card is done)

Empty (no assets, no projects, no search results, no hotkeys?), loading (skeletons, progress with cancel),
error (FFmpeg missing, encoder failure, no mic, camera busy, disk full, bundle invalid, schema too new,
export failed) — each with a short human cause and one primary action. Never a bare “Something went wrong”
and never a silent failure.
