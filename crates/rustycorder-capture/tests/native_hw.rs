//! Manual hardware smoke tests (M1-03): real desktop, real GDI screenshots and real WASAPI
//! endpoints. Every test is `#[ignore]`d so CI never runs them; run locally on a Windows
//! host with an interactive desktop:
//!
//! ```powershell
//! cargo test -p rustycorder-capture -- --ignored --test-threads=1
//! ```
//!
//! Captures stay in memory (never written to disk) and never touch the user's library.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use rustycorder_capture::{
    CaptureError, ScreenImage, capture_monitor, capture_rect, capture_virtual_desktop, encode_png,
    init_dpi_awareness, list_microphones, list_monitors, local_now, spawn_microphone,
    spawn_system_audio,
};

fn is_uniform(rgba: &[u8]) -> bool {
    let Some(first) = rgba.get(0..4) else {
        return true;
    };
    rgba.as_chunks::<4>()
        .0
        .iter()
        .all(|px| px.as_slice() == first)
}

fn rgb_nonzero_pixels(image: &ScreenImage) -> usize {
    image
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[0] != 0 || px[1] != 0 || px[2] != 0)
        .count()
}

fn opaque_everywhere(image: &ScreenImage) -> bool {
    image.rgba.as_chunks::<4>().0.iter().all(|px| px[3] == 255)
}

#[test]
#[ignore = "manual hardware smoke (M1-03): requires an interactive desktop and audio devices"]
fn monitors_and_rects() {
    init_dpi_awareness().expect("first init_dpi_awareness");
    init_dpi_awareness().expect("init_dpi_awareness must be idempotent");

    let now = local_now();
    println!("local_now: {now:?} ({})", now.file_stamp());
    assert!(
        (2000..=2200).contains(&now.year),
        "year out of range: {now:?}"
    );
    assert!((1..=12).contains(&now.month), "month out of range: {now:?}");
    assert!((1..=31).contains(&now.day), "day out of range: {now:?}");
    assert!(now.hour < 24, "hour out of range: {now:?}");
    assert!(now.minute < 60, "minute out of range: {now:?}");
    assert!(now.second <= 60, "second out of range: {now:?}");

    let monitors = list_monitors().expect("list_monitors");
    assert!(!monitors.is_empty(), "list_monitors returned no monitors");
    println!("monitors: {}", monitors.len());
    for (index, monitor) in monitors.iter().enumerate() {
        println!(
            "  [{index}] id={} display_index={} dxgi={}/{} rect=({}, {}) {}x{} primary={} name={:?}",
            monitor.id,
            monitor.display_index,
            monitor.dxgi_adapter,
            monitor.dxgi_output,
            monitor.x,
            monitor.y,
            monitor.width,
            monitor.height,
            monitor.primary,
            monitor.name
        );
        assert_eq!(
            monitor.display_index,
            u32::try_from(index).expect("monitor index fits u32"),
            "display_index must equal enumeration order"
        );
        assert!(!monitor.id.is_empty(), "monitor id must not be empty");
        assert!(
            monitor.width > 0 && monitor.height > 0,
            "monitor {} has zero size",
            monitor.id
        );
        assert_eq!(
            monitor.name,
            format!(
                "Display {} ({}x{})",
                index + 1,
                monitor.width,
                monitor.height
            )
        );
    }
    assert_eq!(
        monitors.iter().filter(|m| m.primary).count(),
        1,
        "exactly one primary monitor expected"
    );

    let (virtual_image, virtual_rect) = capture_virtual_desktop().expect("capture_virtual_desktop");
    println!(
        "virtual desktop: rect={virtual_rect:?}, image={}x{}",
        virtual_image.width, virtual_image.height
    );
    assert_eq!(virtual_image.width, virtual_rect.w);
    assert_eq!(virtual_image.height, virtual_rect.h);

    let min_x = monitors.iter().map(|m| i64::from(m.x)).min().unwrap_or(0);
    let min_y = monitors.iter().map(|m| i64::from(m.y)).min().unwrap_or(0);
    let max_x = monitors
        .iter()
        .map(|m| i64::from(m.x) + i64::from(m.width))
        .max()
        .unwrap_or(0);
    let max_y = monitors
        .iter()
        .map(|m| i64::from(m.y) + i64::from(m.height))
        .max()
        .unwrap_or(0);
    let vx = i64::from(virtual_rect.x);
    let vy = i64::from(virtual_rect.y);
    let vw = i64::from(virtual_rect.w);
    let vh = i64::from(virtual_rect.h);
    println!(
        "monitor union: origin=({min_x}, {min_y}) {}x{}",
        max_x - min_x,
        max_y - min_y
    );

    // Every monitor lies inside the virtual desktop bounds...
    assert!(
        min_x >= vx && min_y >= vy,
        "monitor rects start outside the virtual desktop"
    );
    assert!(
        max_x <= vx + vw && max_y <= vy + vh,
        "monitor rects extend outside the virtual desktop"
    );
    // ...and on a tightly packed layout the union fills it exactly (verified on this host).
    assert_eq!(
        (min_x, min_y, max_x - min_x, max_y - min_y),
        (vx, vy, vw, vh),
        "union of monitor rects must equal the virtual desktop bounds"
    );
}

#[test]
#[ignore = "manual hardware smoke (M1-03): requires an interactive desktop and audio devices"]
fn screenshot_monitor_and_region() {
    init_dpi_awareness().expect("init_dpi_awareness");
    let monitors = list_monitors().expect("list_monitors");
    assert!(!monitors.is_empty(), "no monitors to capture");

    // Bounds validation happens before any GDI resource is created.
    assert!(matches!(
        capture_rect(0, 0, 0, 1),
        Err(CaptureError::InvalidArea(_))
    ));
    assert!(matches!(
        capture_rect(0, 0, 1, 0),
        Err(CaptureError::InvalidArea(_))
    ));
    assert!(matches!(
        capture_rect(0, 0, 32_769, 1),
        Err(CaptureError::InvalidArea(_))
    ));
    assert!(matches!(
        capture_rect(0, 0, 20_000, 20_000),
        Err(CaptureError::InvalidArea(_))
    ));

    let mut primary: Option<(_, ScreenImage)> = None;
    let mut failures: Vec<String> = Vec::new();
    for monitor in &monitors {
        let started = Instant::now();
        match capture_monitor(monitor) {
            Ok(image) => {
                let ms = started.elapsed().as_secs_f64() * 1000.0;
                let nonzero = rgb_nonzero_pixels(&image);
                let total = image.width as usize * image.height as usize;
                println!(
                    "capture_monitor {} -> {}x{} in {:.1} ms ({} rgba bytes, {:.1}% non-black RGB, uniform={})",
                    monitor.id,
                    image.width,
                    image.height,
                    ms,
                    image.rgba.len(),
                    100.0 * nonzero as f64 / total.max(1) as f64,
                    is_uniform(&image.rgba)
                );
                assert_eq!(
                    (image.width, image.height),
                    (monitor.width, monitor.height),
                    "dimensions mismatch for {}",
                    monitor.id
                );
                assert_eq!(
                    image.rgba.len(),
                    image.width as usize * image.height as usize * 4,
                    "RGBA buffer length mismatch for {}",
                    monitor.id
                );
                assert!(
                    opaque_everywhere(&image),
                    "alpha must be forced to 255 for {}",
                    monitor.id
                );
                assert!(
                    image.rgba.iter().any(|&b| b != 0),
                    "capture of {} is all zero bytes",
                    monitor.id
                );
                assert!(
                    !is_uniform(&image.rgba),
                    "capture of {} is a single flat colour (locked or blank desktop?)",
                    monitor.id
                );
                if monitor.primary {
                    primary = Some((monitor.clone(), image));
                }
            }
            Err(err) => {
                println!("capture_monitor {} FAILED: {err}", monitor.id);
                failures.push(format!("{}: {err}", monitor.id));
            }
        }
    }
    assert!(failures.is_empty(), "monitor captures failed: {failures:?}");
    let (primary_monitor, primary_image) = primary.expect("primary monitor was not captured");

    // 64x64 region at the primary monitor's physical origin vs. the same crop of a full
    // capture grabbed immediately before it. Desktop content can animate between two grabs,
    // so exact pixel equality is reported; the assertion only catches geometry bugs.
    let mut exact = false;
    let mut best_ratio = 0.0f64;
    for attempt in 1..=3 {
        let full = capture_monitor(&primary_monitor).expect("primary re-capture");
        let region =
            capture_rect(primary_monitor.x, primary_monitor.y, 64, 64).expect("64x64 region");
        assert_eq!((region.width, region.height), (64, 64));
        assert_eq!(region.rgba.len(), 64 * 64 * 4);
        assert!(opaque_everywhere(&region), "region alpha must be 255");
        assert!(
            !is_uniform(&region.rgba),
            "64x64 region capture is a single flat colour"
        );

        let full_stride = full.width as usize * 4;
        let mut same_pixels = 0usize;
        for row in 0..64usize {
            let region_row = &region.rgba[row * 64 * 4..(row + 1) * 64 * 4];
            let full_row = &full.rgba[row * full_stride..row * full_stride + 64 * 4];
            same_pixels += region_row
                .as_chunks::<4>()
                .0
                .iter()
                .zip(full_row.as_chunks::<4>().0)
                .filter(|(a, b)| a == b)
                .count();
        }
        let ratio = same_pixels as f64 / (64.0 * 64.0);
        best_ratio = best_ratio.max(ratio);
        println!(
            "64x64 region vs full-capture crop (attempt {attempt}): {same_pixels}/4096 identical pixels ({:.2}%)",
            ratio * 100.0
        );
        if same_pixels == 64 * 64 {
            exact = true;
            break;
        }
    }
    println!(
        "region crop comparison: exact={exact} best_match={:.2}%",
        best_ratio * 100.0
    );
    assert!(
        best_ratio >= 0.25,
        "64x64 region capture does not resemble the full capture crop (best {:.1}% pixels match)",
        best_ratio * 100.0
    );

    // Virtual desktop capture: dimensions must equal the SM_* bounds returned alongside it.
    let started = Instant::now();
    let (virtual_image, virtual_rect) = capture_virtual_desktop().expect("capture_virtual_desktop");
    let virtual_ms = started.elapsed().as_secs_f64() * 1000.0;
    println!(
        "capture_virtual_desktop -> {}x{} in {:.1} ms, rect={virtual_rect:?}",
        virtual_image.width, virtual_image.height, virtual_ms
    );
    assert_eq!(
        (virtual_image.width, virtual_image.height),
        (virtual_rect.w, virtual_rect.h)
    );
    assert_eq!(
        virtual_image.rgba.len(),
        virtual_image.width as usize * virtual_image.height as usize * 4
    );
    assert!(opaque_everywhere(&virtual_image));
    assert!(
        !is_uniform(&virtual_image.rgba),
        "virtual desktop capture is a single flat colour"
    );

    // PNG encode of the primary capture (1920x1080 on the reference host).
    let started = Instant::now();
    let png = encode_png(&primary_image).expect("encode_png(primary)");
    let png_ms = started.elapsed().as_secs_f64() * 1000.0;
    println!(
        "encode_png {}x{} -> {} bytes in {:.1} ms (debug profile; use --release for real timings)",
        primary_image.width,
        primary_image.height,
        png.len(),
        png_ms
    );
    assert!(
        png.len() > 5 * 1024,
        "PNG of {}x{} is suspiciously small: {} bytes",
        primary_image.width,
        primary_image.height,
        png.len()
    );
    assert_eq!(
        &png[..8],
        &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
        "PNG signature"
    );
    assert_eq!(&png[12..16], b"IHDR");
    let ihdr_w = u32::from_be_bytes([png[16], png[17], png[18], png[19]]);
    let ihdr_h = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
    assert_eq!(
        (ihdr_w, ihdr_h),
        (primary_image.width, primary_image.height)
    );
    assert!(
        png_ms < 2000.0,
        "encode_png took {png_ms:.1} ms (limit 2000 ms)"
    );
}

#[test]
#[ignore = "manual hardware smoke (M1-03): requires an interactive desktop and audio devices"]
fn audio_devices_and_capture() {
    let mics = list_microphones().expect("list_microphones");
    assert!(!mics.is_empty(), "no active capture endpoints found");
    println!("capture endpoints: {}", mics.len());
    let mut default_count = 0usize;
    for mic in &mics {
        if mic.is_default {
            default_count += 1;
        }
        println!(
            "  name={:?} default={} id={}",
            mic.name, mic.is_default, mic.id
        );
    }
    assert!(
        default_count <= 1,
        "more than one default microphone flagged"
    );
    println!(
        "default microphone: {:?}",
        mics.iter().find(|m| m.is_default).map(|m| m.name.as_str())
    );

    // Default microphone for ~1 s: 48 kHz stereo f32 -> ~48k frames, ~96k samples.
    let frames = Arc::new(AtomicU64::new(0));
    let odd_chunks = Arc::new(AtomicU64::new(0));
    let peak_bits = Arc::new(AtomicU32::new(0));
    let cb_frames = Arc::clone(&frames);
    let cb_odd = Arc::clone(&odd_chunks);
    let cb_peak = Arc::clone(&peak_bits);
    let capture = spawn_microphone(
        None,
        Box::new(move |samples: &[f32]| {
            if samples.len() % 2 != 0 {
                cb_odd.fetch_add(1, Ordering::Relaxed);
            }
            cb_frames.fetch_add((samples.len() / 2) as u64, Ordering::Relaxed);
            let mut peak = f32::from_bits(cb_peak.load(Ordering::Relaxed));
            for &sample in samples {
                let magnitude = sample.abs();
                if magnitude > peak {
                    peak = magnitude;
                }
            }
            cb_peak.store(peak.to_bits(), Ordering::Relaxed);
        }),
    )
    .expect("spawn_microphone(default)");
    assert!(capture.is_running(), "capture thread should be running");
    thread::sleep(Duration::from_millis(1000));
    let stop_started = Instant::now();
    capture.stop();
    let stop_ms = stop_started.elapsed().as_secs_f64() * 1000.0;
    let mic_frames = frames.load(Ordering::Relaxed);
    let mic_peak = f32::from_bits(peak_bits.load(Ordering::Relaxed));
    println!(
        "default mic: {mic_frames} frames (~{:.1} ms @48k) in 1.0 s, peak={mic_peak:.5}, stop() took {stop_ms:.1} ms",
        mic_frames as f64 / 48.0
    );
    assert_eq!(
        odd_chunks.load(Ordering::Relaxed),
        0,
        "sink received a chunk with an odd number of samples"
    );
    assert!(
        mic_frames > 10_000,
        "expected > 10_000 frames from the default mic in 1 s, got {mic_frames}"
    );
    assert!(mic_peak.is_finite(), "peak must be finite");
    assert!(stop_ms < 1000.0, "microphone stop() took {stop_ms:.1} ms");

    // Unknown endpoint id is a typed error, never a silently dead handle.
    match spawn_microphone(Some("no-such-id"), Box::new(|_samples: &[f32]| {})) {
        Ok(unexpected) => {
            unexpected.stop();
            panic!("spawn_microphone(no-such-id) unexpectedly succeeded");
        }
        Err(err) => {
            println!("spawn_microphone(no-such-id) -> {err}");
            assert!(
                matches!(&err, CaptureError::NoSuchDevice(id) if id == "no-such-id"),
                "expected NoSuchDevice(no-such-id), got {err:?}"
            );
        }
    }

    // System audio loopback of the default render device: runs ~0.7 s and must stop promptly.
    // Idle loopback may deliver zero frames or zero-filled packets; only liveness matters here.
    let loop_frames = Arc::new(AtomicU64::new(0));
    let loop_nonzero = Arc::new(AtomicU64::new(0));
    let loop_odd = Arc::new(AtomicU64::new(0));
    let loop_peak_bits = Arc::new(AtomicU32::new(0));
    let cb_frames = Arc::clone(&loop_frames);
    let cb_nonzero = Arc::clone(&loop_nonzero);
    let cb_odd = Arc::clone(&loop_odd);
    let cb_peak = Arc::clone(&loop_peak_bits);
    let capture = spawn_system_audio(Box::new(move |samples: &[f32]| {
        if samples.len() % 2 != 0 {
            cb_odd.fetch_add(1, Ordering::Relaxed);
        }
        cb_frames.fetch_add((samples.len() / 2) as u64, Ordering::Relaxed);
        let mut peak = f32::from_bits(cb_peak.load(Ordering::Relaxed));
        for &sample in samples {
            if sample != 0.0 {
                cb_nonzero.fetch_add(1, Ordering::Relaxed);
            }
            let magnitude = sample.abs();
            if magnitude > peak {
                peak = magnitude;
            }
        }
        cb_peak.store(peak.to_bits(), Ordering::Relaxed);
    }))
    .expect("spawn_system_audio");
    assert!(capture.is_running(), "loopback thread should be running");
    thread::sleep(Duration::from_millis(700));
    let stop_started = Instant::now();
    capture.stop();
    let stop_ms = stop_started.elapsed().as_secs_f64() * 1000.0;
    let vd_frames = loop_frames.load(Ordering::Relaxed);
    let vd_nonzero = loop_nonzero.load(Ordering::Relaxed);
    let vd_peak = f32::from_bits(loop_peak_bits.load(Ordering::Relaxed));
    println!(
        "system audio loopback: {vd_frames} frames (~{:.1} ms @48k), {vd_nonzero} non-zero samples, peak={vd_peak:.5}, stop() took {stop_ms:.1} ms",
        vd_frames as f64 / 48.0
    );
    assert_eq!(
        loop_odd.load(Ordering::Relaxed),
        0,
        "loopback sink received a chunk with an odd number of samples"
    );
    assert!(vd_peak.is_finite(), "loopback peak must be finite");
    assert!(stop_ms < 1000.0, "system audio stop() took {stop_ms:.1} ms");
}
