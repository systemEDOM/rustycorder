//! Headless CLI (`rustycorder --headless <command>`), running without Rune and without any
//! window. Used by tests, `scripts/bench.ps1` and power users.
//!
//! Commands (all print one JSON object to stdout; failures exit non-zero with a JSON error on
//! stderr). `probe` prints tool and hardware diagnostics. `record` records a monitor/region (or
//! the `--lavfi` synthetic source) for `--seconds` and saves the MP4; its options are
//! `--monitor N --region x,y,w,h --fps N --quality high|balanced|small --encoder
//! auto|nvenc|amf|qsv|mf|x264 --mic default|none|ID --system --no-cursor --seconds S --name NAME
//! --out FILE --stats FILE --lavfi --lavfi-audio`. `export` applies an edit list (`--asset ID
//! --keep "0-1000,2000-3000" --crop "x,y,w,h" --camera "x,y,w,h" --vol-mic F --vol-system F
//! --name NAME --out FILE`) to a recording, saves the edit and exports a new library asset.
//! `shot` takes a screenshot with `--monitor N`
//! or `--all` or `--rect x,y,w,h` and optional `--out FILE.png`. `library` lists assets with
//! `--search Q --kind recording|screenshot --limit N --offset N --include-deleted`. All commands
//! accept `--data-dir DIR` (isolated profile; tests/CI must pass a temp dir).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rustycorder_capture::{
    MonitorRef, capture_monitor, capture_rect, capture_virtual_desktop, list_microphones,
    list_monitors, local_now,
};
use rustycorder_core::{
    AssetKind, CapturePlan, EncoderPreference, NormRect, Overlay, OverlayKind, Quality,
    RecordingState, Rect, TimeRange,
};
use rustycorder_media::{Encoder, FfmpegSearch, FfmpegTools, probe_all};
use rustycorder_store::{AssetFilter, ProjectFilter};
use serde_json::{Value, json};

use crate::error::AppError;
use crate::events::AppEvent;
use crate::paths::AppPaths;
use crate::service::AppService;
use crate::supervisor::TestSource;

const USAGE: &str = "\
Usage: rustycorder --headless <command> [options]

Commands:
  probe      Print JSON diagnostics (data dirs, FFmpeg, encoders, monitors, microphones)
  record     Record a monitor/region (or --lavfi synthetic source) for --seconds and save it
  export     Apply an edit list to a recording and export a new MP4 asset
  shot       Take a screenshot (monitor/whole desktop/rect) into the library (+ optional --out)
  library    List library assets as JSON

Common options:
  --data-dir DIR   Use an isolated data directory (tests/CI; never the real profile)

record options:
  --monitor N            Monitor index (EnumDisplayMonitors order, default 0)
  --region x,y,w,h       Monitor-local physical-pixel region (even width/height)
  --fps N                Frame rate (10..=120, default 30)
  --quality high|balanced|small        (default balanced)
  --encoder auto|nvenc|amf|qsv|mf|x264 (default auto)
  --mic default|none|DEVICE_ID         (default none)
  --system               Also record system audio (WASAPI loopback)
  --no-cursor            Do not draw the mouse cursor
  --seconds S            Record for S seconds then stop (default 3)
  --name NAME            Display name for the library asset
  --out FILE             Also copy the final MP4 to FILE
  --stats FILE           Write the JSON summary to FILE
  --lavfi [--lavfi-audio]  Use a synthetic paced 640x360 test source (CI/tests)

export options:
  --asset ID             Recording asset id to edit (required)
  --keep RANGES          Comma-separated in-out milliseconds, e.g. \"0-1000,2000-3000\"
  --crop x,y,w,h         Normalized crop rect (fractions of frame width/height)
  --camera x,y,w,h       Normalized camera overlay rect (asset needs a camera track)
  --vol-mic F            Microphone volume 0.0..=2.0
  --vol-system F         System audio volume 0.0..=2.0
  --name NAME            Display name for the exported asset (default: \"<name> (edited)\")
  --out FILE             Also copy the exported MP4 to FILE

shot options:
  --monitor N | --all | --rect x,y,w,h   Source (default: monitor 0)
  --out FILE.png                          Also copy the PNG to FILE

library options:
  --search TEXT  --kind recording|screenshot  --limit N  --offset N  --include-deleted
";

enum CliError {
    Usage(String),
    Run(String),
}

impl From<AppError> for CliError {
    fn from(error: AppError) -> Self {
        Self::Run(error.to_string())
    }
}

impl From<std::io::Error> for CliError {
    fn from(error: std::io::Error) -> Self {
        Self::Run(error.to_string())
    }
}

impl From<rustycorder_capture::CaptureError> for CliError {
    fn from(error: rustycorder_capture::CaptureError) -> Self {
        Self::Run(error.to_string())
    }
}

/// Entry point used by `apps/desktop` before Rune starts. Returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    match dispatch(args) {
        Ok(()) => 0,
        Err(CliError::Usage(message)) => {
            eprintln!("{}", json!({ "error": message }));
            eprintln!("{USAGE}");
            2
        }
        Err(CliError::Run(message)) => {
            eprintln!("{}", json!({ "error": message }));
            1
        }
    }
}

fn dispatch(args: &[String]) -> Result<(), CliError> {
    let Some((command, rest)) = args.split_first() else {
        print!("{USAGE}");
        return Ok(());
    };
    match command.as_str() {
        "help" | "--help" | "-h" => {
            print!("{USAGE}");
            Ok(())
        }
        "probe" => cmd_probe(rest),
        "record" => cmd_record(rest),
        "export" => cmd_export(rest),
        "shot" => cmd_shot(rest),
        "library" => cmd_library(rest),
        other => Err(CliError::Usage(format!("unknown command '{other}'"))),
    }
}

const BOOL_FLAGS: &[&str] = &[
    "all",
    "help",
    "include-deleted",
    "lavfi",
    "lavfi-audio",
    "no-cursor",
    "system",
];

struct Opts {
    flags: HashSet<String>,
    values: HashMap<String, String>,
}

impl Opts {
    fn parse(args: &[String]) -> Result<Self, CliError> {
        let mut flags = HashSet::new();
        let mut values = HashMap::new();
        let mut index = 0;
        while index < args.len() {
            let argument = &args[index];
            let Some(name) = argument.strip_prefix("--") else {
                return Err(CliError::Usage(format!(
                    "unexpected argument '{argument}' (options start with --)"
                )));
            };
            if BOOL_FLAGS.contains(&name) {
                flags.insert(name.to_string());
                index += 1;
                continue;
            }
            let Some(value) = args.get(index + 1) else {
                return Err(CliError::Usage(format!("option --{name} needs a value")));
            };
            values.insert(name.to_string(), value.clone());
            index += 2;
        }
        Ok(Self { flags, values })
    }

    fn flag(&self, name: &str) -> bool {
        self.flags.contains(name)
    }

    fn value(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    fn paths(&self) -> AppPaths {
        match self.value("data-dir") {
            Some(dir) => AppPaths::at(PathBuf::from(dir)),
            None => AppPaths::discover(),
        }
    }
}

fn round_ms(elapsed: Duration) -> f64 {
    (elapsed.as_secs_f64() * 1000.0 * 10.0).round() / 10.0
}

fn cmd_probe(rest: &[String]) -> Result<(), CliError> {
    let opts = Opts::parse(rest)?;
    let paths = opts.paths();

    let search = FfmpegSearch {
        bundled_dir: std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("ffmpeg"))),
        override_path: None,
    };
    let tools = FfmpegTools::locate(&search);
    let ffmpeg = match &tools {
        Ok(found) => json!({
            "version": found.version,
            "major": found.major,
            "ffmpeg": found.ffmpeg,
            "ffprobe": found.ffprobe,
        }),
        Err(e) => json!({ "error": e.to_string() }),
    };
    let encoders = match &tools {
        Ok(found) => {
            let matrix = probe_all(found);
            json!({
                "working": matrix.working.iter().map(|e| e.ffmpeg_name()).collect::<Vec<_>>(),
                "failed": matrix.failed.iter().map(|(e, why)| json!({ "encoder": e.ffmpeg_name(), "error": why })).collect::<Vec<_>>(),
                "elapsed_ms": matrix.attempted_ms,
            })
        }
        Err(_) => Value::Null,
    };
    let monitors = match list_monitors() {
        Ok(list) => json!(list),
        Err(e) => json!({ "error": e.to_string() }),
    };
    let microphones = match list_microphones() {
        Ok(list) => json!(list),
        Err(e) => json!({ "error": e.to_string() }),
    };

    let out = json!({
        "data_dir": paths.root,
        "library_root_default": paths.default_library_root,
        "portable": paths.portable,
        "ffmpeg": ffmpeg,
        "encoders": encoders,
        "monitors": monitors,
        "microphones": microphones,
    });
    println!("{out}");
    Ok(())
}

fn parse_quality(raw: Option<&str>) -> Result<Quality, CliError> {
    match raw.unwrap_or("balanced") {
        "high" => Ok(Quality::High),
        "balanced" => Ok(Quality::Balanced),
        "small" => Ok(Quality::Small),
        other => Err(CliError::Usage(format!("unknown quality '{other}'"))),
    }
}

fn parse_encoder(raw: Option<&str>) -> Result<EncoderPreference, CliError> {
    match raw.unwrap_or("auto") {
        "auto" => Ok(EncoderPreference::Auto),
        "nvenc" => Ok(EncoderPreference::Nvenc),
        "amf" => Ok(EncoderPreference::Amf),
        "qsv" => Ok(EncoderPreference::Qsv),
        "mf" => Ok(EncoderPreference::Mf),
        "x264" | "libx264" => Ok(EncoderPreference::X264),
        other => Err(CliError::Usage(format!("unknown encoder '{other}'"))),
    }
}

fn parse_rect(raw: &str) -> Result<Rect, CliError> {
    let parts: Vec<&str> = raw.split(',').collect();
    if parts.len() != 4 {
        return Err(CliError::Usage(
            "--rect/--region expects x,y,w,h (four comma-separated integers)".to_string(),
        ));
    }
    let parse_i32 = |part: &str, what: &str| -> Result<i32, CliError> {
        part.trim()
            .parse::<i32>()
            .map_err(|_| CliError::Usage(format!("invalid {what} in '{raw}'")))
    };
    let x = parse_i32(parts[0], "x")?;
    let y = parse_i32(parts[1], "y")?;
    let w = parse_i32(parts[2], "width")?;
    let h = parse_i32(parts[3], "height")?;
    if w <= 0 || h <= 0 {
        return Err(CliError::Usage(format!(
            "width and height must be positive in '{raw}'"
        )));
    }
    Ok(Rect::new(x, y, w as u32, h as u32))
}

fn parse_number<T: std::str::FromStr>(opts: &Opts, name: &str) -> Result<Option<T>, CliError> {
    match opts.value(name) {
        None => Ok(None),
        Some(raw) => raw
            .trim()
            .parse::<T>()
            .map(Some)
            .map_err(|_| CliError::Usage(format!("invalid value '{raw}' for --{name}"))),
    }
}

fn cmd_record(rest: &[String]) -> Result<(), CliError> {
    let opts = Opts::parse(rest)?;
    let service = AppService::open(opts.paths())?;
    let result = run_record(&opts, &service);
    // Always stop the supervisor; `shutdown` joins the thread (idle after success/failure).
    service.shutdown();
    result
}

fn run_record(opts: &Opts, service: &AppService) -> Result<(), CliError> {
    let lavfi = opts.flag("lavfi");
    let seconds = parse_number::<f64>(opts, "seconds")?.unwrap_or(3.0);
    if !(0.1..=3600.0).contains(&seconds) {
        return Err(CliError::Usage(
            "--seconds must be between 0.1 and 3600".into(),
        ));
    }
    // Synthetic sources never touch the real display list (works on headless CI runners).
    let monitor = if lavfi {
        MonitorRef {
            id: "lavfi".to_string(),
            display_index: 0,
            dxgi_adapter: 0,
            dxgi_output: 0,
            name: "Synthetic 1920x1080".to_string(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            primary: true,
        }
    } else {
        let monitors = service.monitors()?;
        let monitor_index = parse_number::<usize>(opts, "monitor")?.unwrap_or(0);
        monitors.get(monitor_index).cloned().ok_or_else(|| {
            CliError::Run(format!(
                "monitor index {monitor_index} is out of range ({} monitors found)",
                monitors.len()
            ))
        })?
    };

    let mut plan = CapturePlan::monitor(monitor);
    plan.region = match opts.value("region") {
        Some(raw) => Some(parse_rect(raw)?),
        None => None,
    };
    plan.fps = parse_number::<u32>(opts, "fps")?.unwrap_or(30);
    plan.quality = parse_quality(opts.value("quality"))?;
    plan.encoder = parse_encoder(opts.value("encoder"))?;
    plan.cursor = !opts.flag("no-cursor");
    plan.output_name = opts.value("name").map(str::to_string);
    if lavfi {
        plan.audio.mic = None;
        plan.audio.system = false;
    } else {
        plan.audio.mic = match opts.value("mic") {
            None | Some("none") => None,
            Some("default") => Some("default".to_string()),
            Some(id) => Some(id.to_string()),
        };
        plan.audio.system = opts.flag("system");
    }
    let test_source = if lavfi {
        Some(TestSource {
            width: 640,
            height: 360,
            realtime: true,
            with_audio: opts.flag("lavfi-audio"),
        })
    } else {
        None
    };

    let started = Instant::now();
    let handle = service.start_recording(plan, test_source)?;

    // `--seconds` counts from the moment the supervisor actually reports `Recording`: arming
    // includes the one-time encoder probe and process startup (about a second in a fresh CLI).
    let deadline = started + Duration::from_secs_f64(seconds) + Duration::from_secs(180);
    let mut recording_since: Option<Instant> = None;
    let mut stop_sent = false;
    let mut finalized: Option<(String, PathBuf)> = None;
    let mut failure: Option<String> = None;
    let mut events: Vec<AppEvent> = Vec::new();

    loop {
        events.clear();
        let _ = service
            .events()
            .wait_timeout(&mut events, Duration::from_millis(100));
        collect_finalized(&events, &mut finalized);
        if finalized.is_some() && !stop_sent {
            // Should not happen for a paced source; keep the result and bail out of waiting.
            break;
        }
        let snapshot = service.snapshot();
        if snapshot.state == RecordingState::Recording && recording_since.is_none() {
            recording_since = Some(Instant::now());
        }
        if snapshot.state == RecordingState::Failed || snapshot.state == RecordingState::Cancelled {
            failure = Some(
                snapshot
                    .last_error
                    .clone()
                    .unwrap_or_else(|| "recording failed".to_string()),
            );
            break;
        }
        if !stop_sent {
            let recorded_for = recording_since.map(|t| t.elapsed()).unwrap_or_default();
            if recorded_for >= Duration::from_secs_f64(seconds)
                && matches!(
                    snapshot.state,
                    RecordingState::Recording | RecordingState::Paused
                )
            {
                service.stop_recording()?;
                stop_sent = true;
            }
        } else if finalized.is_some()
            || matches!(
                snapshot.state,
                RecordingState::Idle | RecordingState::Completed | RecordingState::Failed
            )
        {
            // One more drain so a RecordingFinalized emitted together with the transition is seen.
            events.clear();
            service.events().try_drain(&mut events);
            collect_finalized(&events, &mut finalized);
            if snapshot.state == RecordingState::Failed && finalized.is_none() {
                failure = Some(
                    snapshot
                        .last_error
                        .clone()
                        .unwrap_or_else(|| "recording failed".to_string()),
                );
            }
            break;
        }
        if Instant::now() >= deadline {
            failure = Some("timed out waiting for the recording to finish".to_string());
            break;
        }
    }

    if let Some(reason) = failure {
        return Err(CliError::Run(format!("recording failed: {reason}")));
    }
    let Some((asset_id, path)) = finalized else {
        return Err(CliError::Run(
            "recording finished without producing a file".to_string(),
        ));
    };
    let asset = service.get_asset(&asset_id)?;
    let mut out_copy: Option<String> = None;
    if let Some(out) = opts.value("out") {
        let out_path = PathBuf::from(out);
        if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&path, &out_path)?;
        out_copy = Some(out_path.to_string_lossy().to_string());
    }
    let summary = json!({
        "asset_id": asset_id,
        "session_id": handle.session_id,
        "path": path,
        "out": out_copy,
        "requested_seconds": seconds,
        "wall_ms": round_ms(started.elapsed()),
        "duration_ms": asset.as_ref().and_then(|a| a.duration_ms),
        "width": asset.as_ref().and_then(|a| a.width),
        "height": asset.as_ref().and_then(|a| a.height),
        "fps": asset.as_ref().and_then(|a| a.fps),
        "vcodec": asset.as_ref().and_then(|a| a.vcodec.clone()),
        "acodec": asset.as_ref().and_then(|a| a.acodec.clone()),
        "bytes": asset.as_ref().map(|a| a.bytes),
        "name": asset.as_ref().map(|a| a.name.clone()),
    });
    if let Some(stats_path) = opts.value("stats") {
        let stats_path = PathBuf::from(stats_path);
        if let Some(parent) = stats_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        fs::write(
            &stats_path,
            serde_json::to_vec_pretty(&summary).unwrap_or_default(),
        )?;
    }
    println!("{summary}");
    Ok(())
}

fn collect_finalized(events: &[AppEvent], finalized: &mut Option<(String, PathBuf)>) {
    for event in events {
        if let AppEvent::RecordingFinalized { asset_id, path } = event {
            *finalized = Some((asset_id.clone(), path.clone()));
        }
    }
}

fn cmd_export(rest: &[String]) -> Result<(), CliError> {
    let opts = Opts::parse(rest)?;
    let asset_id = opts
        .value("asset")
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| CliError::Usage("export requires --asset <ID>".into()))?
        .to_owned();
    let service = AppService::open(opts.paths())?;
    let result = run_export(&opts, &service, &asset_id);
    service.shutdown();
    result
}

/// Parses `--keep "in-out,in-out"` (milliseconds, `0 <= in < out` per range).
/// Sorting, merging and bounds against the source duration are left to
/// `Edl::normalize` in `save_edit`/`export_edit`.
fn parse_keep(raw: &str) -> Result<Vec<TimeRange>, CliError> {
    let mut ranges = Vec::new();
    for piece in raw.split(',') {
        let piece = piece.trim();
        let Some((start, end)) = piece.split_once('-') else {
            return Err(CliError::Usage(format!(
                "invalid keep range '{piece}' (expected in-out milliseconds, e.g. 0-1000)"
            )));
        };
        let parse_ms = |text: &str, what: &str| -> Result<i64, CliError> {
            text.trim()
                .parse::<i64>()
                .map_err(|_| CliError::Usage(format!("invalid {what} in keep range '{piece}'")))
        };
        let in_ms = parse_ms(start, "start")?;
        let out_ms = parse_ms(end, "end")?;
        if in_ms < 0 || out_ms <= in_ms {
            return Err(CliError::Usage(format!(
                "invalid keep range '{piece}' (need 0 <= in < out)"
            )));
        }
        ranges.push(TimeRange { in_ms, out_ms });
    }
    if ranges.is_empty() {
        return Err(CliError::Usage(
            "--keep needs at least one in-out range".into(),
        ));
    }
    Ok(ranges)
}

/// Parses a normalized rectangle (`x,y,w,h`); range/clamping rules live in
/// `Edl::normalize`, which reports invalid sizes as a run error.
fn parse_norm_rect(raw: &str, option: &str) -> Result<NormRect, CliError> {
    let parts: Vec<&str> = raw.split(',').collect();
    if parts.len() != 4 {
        return Err(CliError::Usage(format!(
            "{option} expects x,y,w,h (four comma-separated numbers)"
        )));
    }
    let parse = |index: usize, label: &str| -> Result<f64, CliError> {
        parts[index]
            .trim()
            .parse::<f64>()
            .map_err(|_| CliError::Usage(format!("invalid {label} in '{raw}' for {option}")))
    };
    Ok(NormRect {
        x: parse(0, "x")?,
        y: parse(1, "y")?,
        w: parse(2, "width")?,
        h: parse(3, "height")?,
    })
}

fn run_export(opts: &Opts, service: &AppService, asset_id: &str) -> Result<(), CliError> {
    let doc = service.open_editor(asset_id)?;
    let mut edl = doc.edl.clone();

    if let Some(raw) = opts.value("keep") {
        edl.keep = parse_keep(raw)?;
    }
    if let Some(raw) = opts.value("crop") {
        edl.crop = Some(parse_norm_rect(raw, "--crop")?);
    }
    if let Some(raw) = opts.value("camera") {
        let rect = parse_norm_rect(raw, "--camera")?;
        let Some(camera) = doc.edl.source.camera.as_ref() else {
            return Err(CliError::Run(format!(
                "--camera requires a camera track on asset {asset_id}"
            )));
        };
        let overlay = Overlay {
            kind: OverlayKind::Camera,
            file: camera.file.clone(),
            rect,
            visible: true,
        };
        match edl
            .overlays
            .iter_mut()
            .find(|item| item.kind == OverlayKind::Camera)
        {
            Some(existing) => *existing = overlay,
            None => edl.overlays.push(overlay),
        }
    }
    if let Some(value) = parse_number::<f64>(opts, "vol-mic")? {
        edl.volume.mic = value;
    }
    if let Some(value) = parse_number::<f64>(opts, "vol-system")? {
        edl.volume.system = value;
    }

    // Persist the (normalized) edit first so the editor reopens with it; the
    // export then renders the same EDL into a new library asset.
    service.save_edit(asset_id, doc.revision, &edl)?;
    let exported = service.export_edit(asset_id, &edl, opts.value("name"))?;

    let mut out_copy: Option<String> = None;
    if let Some(out) = opts.value("out") {
        let out_path = PathBuf::from(out);
        if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&exported.path, &out_path)?;
        out_copy = Some(out_path.to_string_lossy().into_owned());
    }

    let asset = &exported.asset;
    let summary = json!({
        "export_id": exported.export_id,
        "asset_id": asset.id,
        "source_asset_id": asset_id,
        "path": exported.path,
        "out": out_copy,
        "name": asset.name,
        "duration_ms": asset.duration_ms,
        "width": asset.width,
        "height": asset.height,
        "fps": asset.fps,
        "vcodec": asset.vcodec,
        "acodec": asset.acodec,
        "bytes": asset.bytes,
    });
    println!("{summary}");
    Ok(())
}

fn cmd_shot(rest: &[String]) -> Result<(), CliError> {
    let opts = Opts::parse(rest)?;
    let service = AppService::open(opts.paths())?;
    let result = run_shot(&opts, &service);
    service.shutdown();
    result
}

fn run_shot(opts: &Opts, service: &AppService) -> Result<(), CliError> {
    let started = Instant::now();
    let image = if opts.flag("all") {
        capture_virtual_desktop()?.0
    } else if let Some(raw) = opts.value("rect") {
        let rect = parse_rect(raw)?;
        capture_rect(rect.x, rect.y, rect.w, rect.h)?
    } else {
        let index = parse_number::<usize>(opts, "monitor")?.unwrap_or(0);
        let monitors = list_monitors()?;
        let monitor = monitors.get(index).ok_or_else(|| {
            CliError::Run(format!(
                "monitor index {index} is out of range ({} monitors found)",
                monitors.len()
            ))
        })?;
        capture_monitor(monitor)?
    };
    let capture_ms = round_ms(started.elapsed());
    let stamp = local_now();
    let saved = service.save_screenshot(&image, &stamp)?;
    let mut out_copy: Option<String> = None;
    if let Some(out) = opts.value("out") {
        let out_path = PathBuf::from(out);
        if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&saved.path, &out_path)?;
        out_copy = Some(out_path.to_string_lossy().to_string());
    }
    let out = json!({
        "asset_id": saved.asset_id,
        "rel_path": saved.rel_path,
        "path": saved.path,
        "out": out_copy,
        "width": saved.width,
        "height": saved.height,
        "bytes": saved.bytes,
        "capture_ms": capture_ms,
        "total_ms": round_ms(started.elapsed()),
    });
    println!("{out}");
    Ok(())
}

fn cmd_library(rest: &[String]) -> Result<(), CliError> {
    let opts = Opts::parse(rest)?;
    let service = AppService::open(opts.paths())?;
    let result = run_library(&opts, &service);
    service.shutdown();
    result
}

fn run_library(opts: &Opts, service: &AppService) -> Result<(), CliError> {
    let kind = match opts.value("kind") {
        None => None,
        Some("recording") => Some(AssetKind::Recording),
        Some("screenshot") => Some(AssetKind::Screenshot),
        Some(other) => return Err(CliError::Usage(format!("unknown kind '{other}'"))),
    };
    let filter = AssetFilter {
        project: ProjectFilter::Any,
        kind,
        search: opts.value("search").map(str::to_string),
        include_deleted: opts.flag("include-deleted"),
        limit: parse_number::<u32>(opts, "limit")?.unwrap_or(200),
        offset: parse_number::<u32>(opts, "offset")?.unwrap_or(0),
    };
    let assets = service.list_assets(&filter)?;
    let total = service.count_assets(&filter)?;
    let out = json!({
        "count": total,
        "returned": assets.len(),
        "assets": assets,
    });
    println!("{out}");
    Ok(())
}

/// Re-exported for the UI's preview helper/tests: maps encoder names for display chips.
pub fn encoder_display_name(encoder: Encoder) -> &'static str {
    encoder.ffmpeg_name()
}
