# RustyCorder promo video

[`rustycorder-promo.mp4`](rustycorder-promo.mp4) — a 28-second, 1080p60 promo film for **RustyCorder** with a male English voiceover and an original synthesized soundtrack, rendered with the locally installed Bloodshot film engine (Blood 0.0.23, headless Windows build; Bloodshot is a separate tool, not a RustyCorder dependency). It lives under `branding/video/` only: it is **not referenced by the app, Cargo, `scripts/`, CI or packaging, and is never compiled or bundled** — `scripts/package-windows.ps1` copies only the root brand files (`brand-guide.md`, `tokens.json`, `favicon.ico`, `icon-*.png`, `logo-*.png`) into the portable ZIP, so this folder stays out of the app, the installer and both distributions.

**Naming rule.** The brand is **RustyCorder** (capital C, one word) everywhere it is read or shown: lockups, film prose, voiceover script, README. The GitHub repository slug stays lowercase: the close pill reads exactly `github.com/systemEDOM/rustycorder`. Technical identifiers and paths also stay lowercase (`namespace bloodshot.rustycorder_promo`, `rustycorder_promo.blood`, `rustycorder-promo.mp4`, `assets/rustycorder/`, `assets/fonts/rustycorder/`, `target/rustycorder_promo.wav`).

**v3 (rename refresh).** The repo completed its rename pass: brand text is **RustyCorder**, the sidebar no longer carries the old family line, the official lockups were regenerated with the new wordmark, and every demo snapshot in `docs/assets/` was regenerated (wider 240 pt sidebar, `RustyCorder by OmSoft`, footer with only `omsoft.com.mx` + `Demo data · synthetic`). This revision rebuilds all film PNG assets from the new lockups and snapshots (`make_assets.py` now reads the SVG viewBoxes so the wider wordmark is never stretched), updates the film's prose/title to `RustyCorder`, and refreshes the voiceover metadata. Storyboard, timing (27.85 s), on-screen copy, the English voiceover WAVs (byte-identical), the 112 BPM score, transition swells/risers and the layout are unchanged from v2. **v2** had added the English voiceover and the driving rhythm section; **v1** was the music-only first cut.

## Specs

| | |
|---|---|
| **File** | `rustycorder-promo.mp4` · 7,848,261 bytes (≈ 7.48 MiB), ≈ 2.25 Mbps |
| **Picture** | 1920 × 1080 (16:9), 60 fps, 1671 frames, H.264 High (Level 4.2), yuv420p, BT.709 limited range, ≈ 1,976 kbps, fast-start MP4 (`moov` before `mdat`) |
| **Duration** | 27.850 s (strictly between 15 and 30 s) — video and audio streams have the same duration |
| **Audio** | **AAC-LC stereo, 48 kHz**, ≈ 265 kbps (1306 frames) — original score + English voiceover, mixed and mastered in Bloodshot's audio engine (`Score` + `MixGraph` → 16-bit WAV → `AudioClip.single`) |
| **Loudness (WAV master)** | −14.01 LUFS integrated · −1.90 dBTP true peak · LRA 2.50 LU · BS.1770-4 target −14 LUFS with a −1.8 dBTP ceiling (0.3 dB below −1.5 so AAC overshoot still lands under spec) |
| **Loudness (decoded MP4 audio)** | −14.03 LUFS integrated · −1.77 dBTP true peak · LRA 2.49 LU · `ffmpeg ebur128=peak=true`: −14.0 LUFS / −1.8 dBFS; `volumedetect`: mean −16.7 dB, max −1.8 dB |
| **Signal QA** (`bloodshot qa --audio`, decoded MP4 audio) | passed (all 11 checks true) — −14.03 LUFS, −1.77 dBTP, LRA 2.49 LU, 0 clicks, 0 clipped samples, DC 0.00005, RMS −16.67 dBFS, max momentary −10.65 LUFS, stereo correlation 0.902, sub/side −59.7 dB, start/end edges clean (no chop) |
| **Picture QA** (`bloodshot qa --frames`, all 1671 decoded frames) | passed — 0 flash violations / 0 flash warnings (peak 1 general transition/s, 0 red), 0 black head/tail frames, 0 low-luma spans; the 8 frozen-span notes are the intentional reading holds of the beats and clear to 0 warnings once declared with `--hold` (0.4–3.1, 3.4–6.1, 6.9–10.4, 11.1–14.7, 15.5–19.0, 20.0–23.3, 23.7–27.86 s) |
| **Engine** | Bloodshot `rustycorder_promo`, 960 × 540 pt canvas at 2×, 1× shutter sample, deterministic |
| **Verify** | `.\bloodshot.cmd verify rustycorder_promo` → `CLEAN (1671 frames, 0 findings)` |
| **Render** | 1671 frames in 78.8 s (≈ 21.2 fps), wall time 83.8 s, on the machine's headless Windows (wgpu) build |
| **Poster** | [`poster.png`](poster.png) — 1920 × 1080 RGB still (1,037,549 bytes) of the settled close with the new `RustyCorder` lockup (frame f1620 = 27.0 s) |

## Storyboard

English copy throughout (eyebrows are short tracked uppercase labels; everything else is sentence case; no exclamation marks, no emoji, no hype words). Timing is locked to one shared musical clock: **112 BPM, 4/4, 13 bars = 52 beats = 27.857 s**, with cuts on bar lines and half-bars (frames at 60 fps: 0, 193, 386, 643, 900, 1157, 1414, 1671). Motion is calm ease-out only — `cubic-bezier(0.22, 1, 0.36, 1)` in, `cubic-bezier(0.4, 0, 1, 1)` out, no bounces. Every group is a pre-comp layer that rises, fades and (for cards) settles from 0.955× scale with a 5 px defocus blur; the lockups are only moved and faded as whole images, never redrawn, recoloured or retyped.

| Time (s) | Beat (beats) | On-screen copy (exact) | Picture |
|---|---|---|---|
| 0.00 – 3.22 | Brand open (0–6) | `LOCAL-FIRST CAPTURE FOR WINDOWS` · **RustyCorder** (vertical lockup: official symbol above the official `RustyCorder` wordmark) · **by OmSoft** | Navy plate, tracked eyebrow, official vertical lockup, hairline-ruled byline |
| 3.22 – 6.43 | Tagline (6–12) | **Capture it.** / **Keep it yours.** · *A fast, local-first screen recorder, screenshot tool and editor for Windows.* | Two-line tagline (line 2 in sky), rounded cursor-bar divider, descriptor line |
| 6.43 – 10.72 | RECORD (12–20) | `RECORD` · **Screen or region.** / **Pause and resume.** · Mic and system audio, / hardware H.264 encoders. | `card_record.png` — refreshed `docs/assets/home-recording.png` (recording timer 00:42, Pause / Stop, encoder stats; sidebar `RustyCorder by OmSoft`) |
| 10.72 – 15.00 | SCREENSHOTS (20–28) | `SCREENSHOTS` · **Select a region.** / **Copied and saved.** · A full-resolution PNG in / your library, ready to paste. | `card_region.png` — refreshed `docs/assets/region-picker-selected.png` (frozen desktop, 640 × 360 region, drag hints) |
| 15.00 – 19.28 | EDITOR (28–36) | `EDITOR` · **Trim and crop.** / **Place the camera.** · Non-destructive edits, / export when you are ready. | `card_editor.png` — refreshed `docs/assets/editor-trimmed.png` (trimmed timeline, crop guide, CAM overlay) |
| 19.28 – 23.57 | PROJECTS & BUNDLES (36–44) | `PROJECTS & BUNDLES` · **Share a project** / **as one .rcproj file.** · Import with a preview: / new, present or renamed. | `card_projects.png` — refreshed `docs/assets/projects-light.png` (light "Día" theme, navy brand rail with `RustyCorder by OmSoft`; Export .rcproj / Export backup / Import bundle) |
| 23.57 – 27.85 | Close (44–52) | `LOCAL-FIRST CAPTURE FOR WINDOWS` · **RustyCorder** (horizontal lockup) · **by OmSoft** · Open source · MIT OR Apache-2.0 · Local-first · `github.com/systemEDOM/rustycorder` · omsoft.com.mx | Centered lockup, byline, licence line, outlined URL pill (lowercase repo slug), small mono site credit; settles and holds to the last frame |

Feature beats share a persistent brand bug (top-left horizontal lockup, 112 × 21.1 pt at 62, 28.5 pt) and four bottom-centre progress pills (22 × 4.5 pt; active pill bright azure `#5AA2FF`, resting pills sky at 30 %). The light-theme Projects card is the colour counterpoint that shows RustyCorder following Windows light/dark while the rail stays brand navy. Every card is a real, synthetic-demo screenshot from `docs/assets/` — no real recordings, library or profile was read or written. In the refreshed snapshots the sidebar footers show only `omsoft.com.mx` and `Demo data · synthetic` (the old family line is gone); the cards still carry their own alpha-era in-app labels (for example the "next milestone" note on the Recording card), which are screenshot content, not film copy.

## Voiceover

A male American English narration generated with **Microsoft Edge TTS (`edge-tts` 7.4.2), voice `en-US-GuyNeural`, rate +10 %, pitch −12 Hz**, decoded to 48 kHz stereo 16-bit PCM, trimmed to its speech bounds (20 ms lead-in, 70 ms tail-out) and stored as seven WAV clips in `source/assets/voice/`. It is the energetic-male read the brief asked for: **median of the line-median F0 = 152.7 Hz** (per line 144.5–169.3 Hz), 21.9 s of speech across seven lines. `source/make_vo.py` regenerates the clips from the script below and writes `vo_manifest.json` (copy, voice, rate, pitch, measured duration and F0 per line). The WAVs are **byte-identical to v2**: the opening line changed only in brand casing (`RustyCorder`, same letters and pronunciation), so the stored audio, duration, level and F0 are unchanged.

| Beat | Cue (s) | Speech ends (s) | Voiceover line (exact) | File |
|---|---|---|---|---|
| Brand open | 0.42 | 2.95 | RustyCorder: local-first capture for Windows. | `vo_1_open.wav` |
| Tagline | 3.55 | 5.92 | Capture it. Keep it yours. | `vo_2_tagline.wav` |
| RECORD | 6.80 | 10.47 | Record screen or region, pause and resume, with mic and system audio. | `vo_3_record.wav` |
| SCREENSHOTS | 11.05 | 14.62 | Pick a region. It's copied and saved, ready to paste. | `vo_4_screenshots.wav` |
| EDITOR | 15.35 | 18.60 | Trim, crop, place the camera, and export whenever you're ready. | `vo_5_editor.wav` |
| PROJECTS & BUNDLES | 19.65 | 22.90 | Bundle a project into one file, and preview every import first. | `vo_6_bundles.wav` |
| Close | 23.92 | 27.16 | Open source and local-first. Keep it yours. | `vo_7_close.wav` |

Every line starts after its beat's cut so the downbeat hit, the arp entry and the incoming reverse swell stay clear, and every line ends before the next cut; the close line ends 0.7 s before the last frame so the Cadd9/G chimes and the tail fade close the film.

**Mix (three-bus `MixGraph`):** the mastered music bounce is trimmed `MUSIC_BUS_GAIN_DB = −1.5 dB` on the music bus; each narration clip is levelled by `MixGraph.add_voice` to −18 dBFS active RMS plus `VO_LEAD_DB = +3.5 dB` on the centred dry voice bus; the music bus is sidechain-ducked `VO_DUCK_DB = −6.5 dB` (soft knee, 12 ms lookahead, 8 ms attack, 240 ms release, −34 dB threshold) so it breathes back between lines and pumps under speech; the sum is mastered to −14.0 LUFS with a −1.8 dBTP ceiling. Measured on the final WAV: voice-window RMS −16.5 dBFS versus −23.8/−19.1/−18.5/−18.0/−18.0/−17.4 dBFS in the music-only gaps (p95 short-term RMS −11.9 vs −15.8 dBFS), 0 clipped samples, 0 clicks.

## Soundtrack

**Original score, composed in Bloodshot's `Score` DSL and rendered entirely in-engine** (no samples, no external audio, `KitBank.empty()`), 48 kHz stereo, 27.85 s, then mixed with the narration and mastered to the 16-bit WAV master → AAC-LC in the MP4:

- **Clock and form** — 112 BPM, 4/4, 13 bars. Every cut lands on a bar line or half-bar of this grid, so picture and sound share one beat clock.
- **Key and harmony** — E minor lifting to **G major** for the close, with a plagal **Cadd9/G** resolve under the fade. One chord per bar: `Em(add9) | Cmaj9 | Gadd9 | G | D/F# | Em7 | Cmaj7 | Am7 | D6/9 | Cmaj9 | Dsus4→D | G | Cadd9/G`. The second half of bar 11 resolves Dsus4 to D (G → F#) under a climbing arpeggio.
- **Voices** — warm FM glass pads (5–6 micro-detuned voices per chord, slow-bloom attacks in the open and tagline), eighth-note glass arpeggios (entering on the tagline's second half), an original bell-register lead melody (octave 3–4, longer decays) through the four feature beats, sparse opening bells, and closing chimes (`B5 + G5` on the lift, `C6 + G5 + E6` over Cadd9/G).
- **Driving rhythm section (v2, unchanged in v3)** — four-on-the-floor kick accented on beats 1 and 3 with an extra pickup on every "and of 4"; backbeat clap + rim on beats 2 and 4 from the first feature bar; 16th-note closed hats with accented offbeat 8ths and open-hat lifts on the "and of 4" of bars 5, 7, 9, 11 and on the "and of 2" of bar 8; a tagline build of eight rising eighth-note closed hats plus two soft kicks (beats 10 and 11) into the feature section; and an eighth-note sub-bass pulse (16th pickups on the "a of 1" and "a of 3", accents on beats 1 and 3, fifth on the "and of 4") with a grittier bass rack, a D2 pedal under the first two bars (G/D then D), then E2, C2, A1, D2, C2, D2; D2 → G2 → C2 → G2 in the close. The close keeps the kick + open-hat sizzle + soft G1 boom (1.0 s decay) on beat 44 and adds a fading heartbeat kick on beats 46, 48 and 50.
- **Transitions** — reverse-reverb swells cresting on beats 6, 12, 20, 28, 36, 44 and 48, plus two noise risers (into the feature section and into the D build); unchanged since v1.
- **Master** — music bounce: sidechain pump −3.5 dB, shared FDN space, mono below 120 Hz, breath-out tail fade from beat 49.0, BS.1770-4 target −13.5 LUFS / −1.3 dBTP as the un-mixed bed. Final score + voiceover mix: −14.0 LUFS / −1.8 dBTP ceiling. Measured: WAV master −14.01 LUFS / −1.90 dBTP / LRA 2.50 LU; decoded MP4 −14.03 LUFS / −1.77 dBTP (no clipping, 0 clicks). Per-section loudness on the final mix: open −14.8, tagline −15.9, RECORD −12.9, SCREENSHOTS −14.1, EDITOR −13.8, BUNDLES −13.7, close −13.4 LUFS.

The track is an original composition written for this film (own tempo, key, progression, bass groove, arpeggios and lead melody); it deliberately reuses no melody or material from the RustyTerm promo, and no third-party or copyrighted recording.

## What is in `source/`

| File | Purpose |
|---|---|
| `rustycorder_promo.blood` | The complete film (v3): `namespace bloodshot.rustycorder_promo`, 2D layout, layer transforms, all copy, shot list on the 60 fps frame clock, the `build_score` soundtrack and the `MixGraph` narration mix. Exact copy of the film that produced the MP4. |
| `make_assets.py` | Regenerates every PNG asset from the repo's brand SVGs and `docs/assets/*.png`. Reads each SVG's own viewBox for the lockup rasterisation, so the wider `RustyCorder` wordmark is never stretched. Needs Python 3 with Pillow and NumPy plus Chrome or Edge. |
| `make_vo.py` | Regenerates the seven voiceover WAVs and `assets/voice/vo_manifest.json` with `edge-tts` (needs network to the Edge TTS service) and FFmpeg. Not needed for a normal re-render, because the WAVs are stored. |
| `assets/backdrop.png` | 1920 × 1080 opaque "capture loop" plate (unchanged, 1,017,979 B): ink → midnight → navy gradient, azure / sky glows with a faint record-red whisper, 88 px grid at 5.5 % with radial fade, two oversized hairline echoes of the RustyCorder loop mark cropped by the top-left and bottom-right corners, one complete small echo top right, viewfinder corner brackets, vignette, dithered. |
| `assets/glow.png` | 1024 × 1024 transparent azure → sky bloom (unchanged, 93,836 B), drawn drifting slowly across the film. |
| `assets/logo_horizontal.png` | Official dark lockup `branding/logo-dark.svg` (viewBox 1542.27 × 580.9, `RustyCorder`) rasterised at 2× on transparency, trimmed to ink + 8 px: **2683 × 506**, aspect 5.3024, 60,576 B. Filmed at 364 × 68.7 pt (close) and 112 × 21.1 pt (bug). The wordmark is the real outlined artwork, never retyped. |
| `assets/logo_vertical.png` | Official symbol `branding/logo-mark-dark.svg` stacked above the official wordmark `branding/wordmark-dark.svg` (viewBox 1133.31 × 209.83, `RustyCorder`), transparent, trimmed to ink + 8 px: **744 × 341**, aspect 2.1818, 19,632 B. Filmed at 344 × 157.7 pt (open). |
| `assets/card_record.png`, `card_region.png`, `card_editor.png`, `card_projects.png` | 1068 × 705 framed cards (1000 × 625 screenshot, 24 px radius, 3 px sky hairline at ~44 %, top inner highlight, soft navy shadow) rebuilt from the refreshed `home-recording.png` (106,921 B), `region-picker-selected.png` (91,118 B), `editor-trimmed.png` (130,738 B) and `projects-light.png` (122,533 B). |
| `assets/voice/vo_1_open.wav` … `vo_7_close.wav` | Trimmed 48 kHz stereo 16-bit voiceover clips, byte-identical to v2 (485,804 / 455,084 / 704,684 / 685,484 / 624,044 / 624,044 / 621,164 B). |
| `assets/voice/vo_manifest.json` | Voiceover manifest (2,461 B): copy (`RustyCorder: local-first capture for Windows.` in line 1), voice, rate, pitch, cue time, measured duration, RMS/peak and median F0 for each line. |

Fonts are not duplicated in `source/`: the film registers **Montserrat** Regular/Medium/SemiBold/Bold from `branding/fonts/` and **JetBrains Mono Medium** from `apps/desktop/assets/fonts/` (see [re-rendering](#re-rendering)).

## Re-rendering

Prerequisites: this repo, the local Bloodshot install (`C:\Users\edom_\BloodProjects\bloodshot`, Blood 0.0.23) and the fonts above. Replace `<bloodshot>` with the Bloodshot install root (the folder containing `bloodshot.cmd` and `repo\`).

```powershell
# 1. Film source (new example folder; no manifest edit needed)
New-Item -ItemType Directory -Force "<bloodshot>\repo\src\examples\rustycorder"
Copy-Item "branding\video\source\rustycorder_promo.blood" "<bloodshot>\repo\src\examples\rustycorder\"

# 2. Generated assets: PNGs at the asset root, voiceover WAVs under voice\
New-Item -ItemType Directory -Force "<bloodshot>\repo\assets\rustycorder\voice"
Copy-Item "branding\video\source\assets\*.png" "<bloodshot>\repo\assets\rustycorder\"
Copy-Item "branding\video\source\assets\voice\*.wav" "<bloodshot>\repo\assets\rustycorder\voice\"

# 3. Fonts (four Montserrat weights + JetBrains Mono Medium)
New-Item -ItemType Directory -Force "<bloodshot>\repo\assets\fonts\rustycorder"
Copy-Item "branding\fonts\Montserrat-*.ttf" "<bloodshot>\repo\assets\fonts\rustycorder\"
Copy-Item "apps\desktop\assets\fonts\JetBrainsMono-Medium.ttf" "<bloodshot>\repo\assets\fonts\rustycorder\"

# 4. Verify and render (run from <bloodshot>; <rustycorder> is your checkout of this repo)
.\bloodshot.cmd verify rustycorder_promo          # CLEAN (1671 frames, 0 findings)
.\bloodshot.cmd render rustycorder_promo "<rustycorder>\branding\video\rustycorder-promo.mp4"
```

The default render is 1920 × 1080 at 60 fps, H.264 High (yuv420p), 48 kHz stereo AAC, with the score and narration mixed to `target/rustycorder_promo.wav` and attached to the film, and takes roughly a minute and a half on the reference machine. To inspect a single settled frame: `.\bloodshot.cmd frame rustycorder_promo f520 out.png` (520 = 8.67 s, the RECORD beat) or `f1620` (27.0 s, the close; same frame as `poster.png`). `--no-audio` renders a silent copy if ever needed.

To rebuild the PNG assets from the current `branding/` SVGs and `docs/assets/` snapshots instead of copying `source/assets/` (drop `--skip-logos` to re-rasterise the lockups with headless Chrome/Edge), and optionally re-synthesize the narration (needs `edge-tts` and network; the stored WAVs are the reviewed ones):

```powershell
python branding\video\source\make_assets.py --out "<bloodshot>\repo\assets\rustycorder" --skip-logos
python branding\video\source\make_vo.py --out "<bloodshot>\repo\assets\rustycorder\voice"
```

## Implementation notes and limitations

- **Audio is on by default.** `build_scene()` bounces the score, loads the seven narration clips with `bloodshot.read_wav`, mixes them through `bloodshot.MixGraph` (`add_music`, `add_voice` ×7, `music_duck`, `target_lufs = −14.0`, `max_dbtp = −1.8`), writes the mastered sum to `target/rustycorder_promo.wav` and attaches it with `AudioClip.single`; the default `render` muxes it as AAC into the MP4. `.\bloodshot.cmd qa --audio` on the WAV master and `ffmpeg -af ebur128=peak=true` on the decoded MP4 audio agree on loudness; the decoded stream has no clipping, no long silent gaps and ends on the planned tail fade. The −1.8 dBTP ceiling is deliberate: at −1.5 dBTP the decoded AAC overshot to −1.43 dBTP in v1, so the ceiling was lowered until the decoded MP4 measured ≤ −1.5 dBTP.
- **Neither the score nor the voiceover has been auditioned by ear in this environment.** The voice was chosen and verified by measurement (voice settings, per-line speech duration vs. beat window, median F0 ≈ 152.7 Hz, clean trims); the mix was balanced with Bloodshot's objective audio QA (BS.1770-4 loudness, true peak, LRA, per-section loudness, octave-band profile, stereo correlation, clicks, DC, sub/side, edge chops, voice-window vs. gap RMS) and cross-checked against the equivalent RustyTerm narration mix. The audio is unchanged from v2; give the finished MP4 one listen before publishing.
- **The voice is synthetic.** It is generated by the online Microsoft Edge TTS service through `edge-tts`; re-run `make_vo.py` only if you accept that the service may return slightly different audio, and check Microsoft's terms for your intended use (or record a human read of the same script through the same `vo_*.wav` file names).
- **Rename refresh (v3) touched assets and metadata only.** The film's painter, layout, copy constants, timing and transitions are the v2 ones; the only film-source edits are the `RustyCorder` prose/title, the lockup constants/source comment that follow the new PNG aspect ratios, and the regenerated images. `verify` still reports 1671 frames, 0 findings; the audio stream is unchanged (same loudness, levels and bytes-per-frame budget as v2); the picture differs from v2 only inside the lockups and the four screenshot cards. No `RustyCorder` with lowercase C is rendered anywhere: the brand reads **RustyCorder** in the open lockup, close lockup, brand bug and card sidebars, while the close pill keeps the lowercase repository slug `github.com/systemEDOM/rustycorder`.
- **Fonts are registered globally, not via `Scene.fonts`.** `rustycorder_promo_scene()` registers each face in the process-wide text host before building the scene (same approach as the reference film), so verify and the render host both resolve them. Listing the faces in `Scene.fonts` makes the CPU verifier compare Montserrat's true advance against the narrower SF user-face estimate and report false `text_overflow` findings, so the film leaves `fonts` out with a comment.
- **Type weight.** All copy is set through the same registered-face `v.text_box` path as the reference RustyTerm film; in that path the registered Montserrat faces render at the family's default (regular) optical weight, while the small tracked eyebrows and "by OmSoft" use the measured `Stage.type_line` path (SemiBold). The layout was measured with Pillow against the real TTFs so every line has comfortable clearance in its column.
- **Screenshot text is image content.** All UI inside the cards is the refreshed app snapshots from `docs/assets/` (synthetic demo data); the only copy the film draws itself is listed in the storyboard. The refreshed snapshots show `RustyCorder by OmSoft` in the sidebar and only `omsoft.com.mx` + `Demo data · synthetic` in the footer (no family line).
- **Cards are 16:10 framings of 14:9 snapshots.** Like the reference film, the 2240 × 1440 screenshots are resampled into a 1000 × 625 card window (about 2.8 % horizontal squeeze, imperceptible at video scale).
- **Poster.** `poster.png` is a lossless 1920 × 1080 RGB still of frame f1620 (27.0 s, the fully settled close with the new `RustyCorder` lockup), rendered with `bloodshot frame rustycorder_promo f1620` and flattened to opaque RGB; the MP4 itself holds that frame through f1670.
- **Bloodshot scope.** Only the existing example (`src/examples/rustycorder/rustycorder_promo.blood`), its assets (`assets/rustycorder/*.png` and `assets/rustycorder/voice/*.wav`) and fonts (`assets/fonts/rustycorder/*.ttf`) were touched in the local Bloodshot repo; no engine, tool, script or RustyTerm files were modified, and nothing was committed there.
- **Container note.** The reference pipeline muxes AAC from FFmpeg; the MP4 is standard H.264 High + AAC-LC and was decoded end to end with FFmpeg for the checks above.
- **How the checks were run.** `ffmpeg -v error -i rustycorder-promo.mp4 -map 0:a:0 -c:a pcm_s16le final_audio.wav` then `bloodshot qa --audio final_audio.wav --json` and `ffmpeg -i rustycorder-promo.mp4 -map 0:a:0 -af ebur128=peak=true -f null -`; picture QA: `ffmpeg -xerror -i rustycorder-promo.mp4 -map 0:v:0 -fps_mode passthrough qa_frames/%06d.png` (1671 frames, 0.73 GB in a temp folder) then `bloodshot qa --frames qa_frames --fps 60 --hold 0.4..3.1 --hold 3.4..6.1 --hold 6.9..10.4 --hold 11.1..14.7 --hold 15.5..19.0 --hold 20.0..23.3 --hold 23.7..27.86 --json`. Both temp outputs were deleted afterwards.

## Licences

- **RustyCorder artwork, logo lockups, brand copy, screenshots and this film:** original RustyCorder work, project licence **MIT OR Apache-2.0** (screenshots contain synthetic demo data only). The backdrop echoes and the vertical lockup are built from the project's own `branding/` SVG artwork.
- **Montserrat** (© The Montserrat Project Authors) and **JetBrains Mono** (© The JetBrains Mono Project Authors): **SIL Open Font License 1.1**. The licence texts ship beside the fonts in [`branding/fonts/OFL-Montserrat.txt`](../fonts/OFL-Montserrat.txt) and `apps/desktop/assets/fonts/OFL-JetBrainsMono.txt`; the TTF files are used unmodified and are not duplicated in `branding/video/`. The generated PNGs in `source/assets/` embed glyph shapes rendered from those fonts and the project's own artwork.
- **Score:** original, composed for this film and synthesized inside Bloodshot — no third-party music, samples or recordings.
- **Voiceover:** synthesized narration (`en-US-GuyNeural`) generated with `edge-tts` against Microsoft Edge's online text-to-speech service; the script is original RustyCorder copy. Review Microsoft's applicable terms before public or commercial distribution, or substitute a recorded human read.
- **Bloodshot** is a separate locally installed tool; this folder only carries the film source it consumes, authored for this repository.
