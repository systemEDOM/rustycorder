//! M0 platform spike for Rustycorder: proves the Windows primitives that
//! `rustycorder-capture` / `rustycorder-media` will use.
//!
//! Sections:
//!   A. DXGI monitor enumeration (physical pixels, after PerMonitorV2 DPI init)
//!   B. GDI screenshot (BitBlt + GetDIBits -> RGBA -> PNG via `png`)
//!   C. WASAPI device enumeration, default mic capture, default-render loopback
//!   D. Named pipe (interprocess) -> FFmpeg raw f32le PCM input -> ffprobe
//!   E. Job Object with KILL_ON_JOB_CLOSE reaping a CREATE_NO_WINDOW child
//!
//! Throwaway code: `unsafe` is used freely here; see FINDINGS.md for the
//! production recipes and pitfalls.

use std::ffi::c_void;
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::mem::size_of;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use interprocess::os::windows::named_pipe::{PipeListenerOptions, PipeMode, pipe_mode};
use wasapi::{
    Device, DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat, initialize_mta,
};
use windows::Win32::Foundation::{CloseHandle, HANDLE, RECT};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_MODE_ROTATION, DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_ROTATE90,
    DXGI_MODE_ROTATION_ROTATE180, DXGI_MODE_ROTATION_ROTATE270, DXGI_MODE_ROTATION_UNSPECIFIED,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_NOT_FOUND, DXGI_OUTPUT_DESC, IDXGIFactory1,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
    CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits,
    RGBQUAD, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_BASIC_PROCESS_ID_LIST, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation, QueryInformationJobObject,
    SetInformationJobObject,
};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CMONITORS, SM_CXVIRTUALSCREEN, SM_CXSCREEN, SM_CYSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};
use windows::core::PCWSTR;

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn main() {
    let started = Instant::now();
    println!("== Rustycorder M0 platform spike ==");

    // Must run before any window/DC exists; every later section assumes physical pixels.
    let dpi = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    println!("SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2) -> {dpi:?}");

    let sections: [(&str, fn() -> Res<()>); 5] = [
        ("A dxgi monitors", section_a_dxgi),
        ("B gdi screenshot", section_b_gdi),
        ("C wasapi audio", section_c_wasapi),
        ("D pipe -> ffmpeg", section_d_pipe),
        ("E job object", section_e_job),
    ];
    let mut failed = 0usize;
    for (label, run) in sections {
        println!("\n----- [{label}] -----");
        let t0 = Instant::now();
        match run() {
            Ok(()) => println!("[{label}] PASS ({:.1} ms)", t0.elapsed().as_secs_f64() * 1000.0),
            Err(e) => {
                failed += 1;
                println!("[{label}] FAIL: {e}");
            }
        }
    }
    println!(
        "\n== done: {}/5 sections passed, total {:.1} ms ==",
        5 - failed,
        started.elapsed().as_secs_f64() * 1000.0
    );
    if failed > 0 {
        std::process::exit(1);
    }
}

fn spike_target_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("target")
}

// ---------------------------------------------------------------------------
// A. DXGI monitors
// ---------------------------------------------------------------------------

fn utf16_z(units: &[u16]) -> String {
    let len = units.iter().position(|&c| c == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..len])
}

fn rotation_name(rot: DXGI_MODE_ROTATION) -> String {
    if rot == DXGI_MODE_ROTATION_IDENTITY {
        "IDENTITY".to_owned()
    } else if rot == DXGI_MODE_ROTATION_ROTATE90 {
        "ROTATE90".to_owned()
    } else if rot == DXGI_MODE_ROTATION_ROTATE180 {
        "ROTATE180".to_owned()
    } else if rot == DXGI_MODE_ROTATION_ROTATE270 {
        "ROTATE270".to_owned()
    } else if rot == DXGI_MODE_ROTATION_UNSPECIFIED {
        "UNSPECIFIED".to_owned()
    } else {
        format!("UNKNOWN({})", rot.0)
    }
}

fn section_a_dxgi() -> Res<()> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
    let mut output_count = 0usize;
    let mut attached_count = 0usize;
    let mut union: Option<RECT> = None;
    let mut adapter_idx = 0u32;
    loop {
        let adapter = match unsafe { factory.EnumAdapters1(adapter_idx) } {
            Ok(a) => a,
            Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(e) => return Err(e.into()),
        };
        let adesc = unsafe { adapter.GetDesc1()? };
        println!(
            "adapter[{adapter_idx}] name={:?} vendor=0x{:04X} device=0x{:04X} dedicated_vram={} MiB",
            utf16_z(&adesc.Description),
            adesc.VendorId,
            adesc.DeviceId,
            adesc.DedicatedVideoMemory / (1024 * 1024)
        );
        let mut output_idx = 0u32;
        loop {
            let output = match unsafe { adapter.EnumOutputs(output_idx) } {
                Ok(o) => o,
                Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(e) => return Err(e.into()),
            };
            let desc: DXGI_OUTPUT_DESC = unsafe { output.GetDesc()? };
            let r = desc.DesktopCoordinates;
            let attached = desc.AttachedToDesktop.as_bool();
            println!(
                "adapter[{adapter_idx}]/output[{output_idx}] DeviceName={} AttachedToDesktop={} Rotation={} \
                 DesktopCoordinates=(left={}, top={}, right={}, bottom={}) size={}x{} Monitor=0x{:X}",
                utf16_z(&desc.DeviceName),
                attached,
                rotation_name(desc.Rotation),
                r.left,
                r.top,
                r.right,
                r.bottom,
                r.right - r.left,
                r.bottom - r.top,
                desc.Monitor.0 as usize
            );
            output_count += 1;
            if attached {
                attached_count += 1;
                union = Some(match union {
                    Some(u) => RECT {
                        left: u.left.min(r.left),
                        top: u.top.min(r.top),
                        right: u.right.max(r.right),
                        bottom: u.bottom.max(r.bottom),
                    },
                    None => r,
                });
            }
            output_idx += 1;
        }
        adapter_idx += 1;
    }

    let (vx, vy, vw, vh, monitors, sw, sh) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
            GetSystemMetrics(SM_CMONITORS),
            GetSystemMetrics(SM_CXSCREEN),
            GetSystemMetrics(SM_CYSCREEN),
        )
    };
    println!(
        "DXGI: {output_count} output(s) across {adapter_idx} adapter(s), {attached_count} attached to desktop"
    );
    if let Some(u) = union {
        println!(
            "DXGI union of attached outputs: (left={}, top={}, right={}, bottom={}) = {}x{}",
            u.left,
            u.top,
            u.right,
            u.bottom,
            u.right - u.left,
            u.bottom - u.top
        );
    }
    println!(
        "GDI metrics (DPI-aware): virtual screen origin=({vx},{vy}) size={vw}x{vh}, SM_CMONITORS={monitors}, primary={sw}x{sh}"
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// B. GDI screenshot
// ---------------------------------------------------------------------------

struct Captured {
    width: i32,
    height: i32,
    rgba: Vec<u8>,
    gdi_ms: f64,
}

fn capture_rect_gdi(x: i32, y: i32, w: i32, h: i32) -> Res<Captured> {
    if w <= 0 || h <= 0 {
        return Err(format!("invalid capture size {w}x{h}").into());
    }
    let t0 = Instant::now();
    unsafe {
        let hdc_screen = GetDC(None);
        if hdc_screen.is_invalid() {
            return Err("GetDC(NULL) returned a null HDC".into());
        }
        let hdc_mem = CreateCompatibleDC(Some(hdc_screen));
        if hdc_mem.is_invalid() {
            ReleaseDC(None, hdc_screen);
            return Err("CreateCompatibleDC failed".into());
        }
        let hbmp = CreateCompatibleBitmap(hdc_screen, w, h);
        if hbmp.is_invalid() {
            let _ = DeleteDC(hdc_mem);
            ReleaseDC(None, hdc_screen);
            return Err("CreateCompatibleBitmap failed".into());
        }

        // Classic GDI sequence: select -> BitBlt -> deselect -> GetDIBits.
        // GetDIBits fails while the bitmap is still selected into a DC.
        let old = SelectObject(hdc_mem, hbmp.into());
        let blt = BitBlt(hdc_mem, 0, 0, w, h, Some(hdc_screen), x, y, SRCCOPY | CAPTUREBLT);
        SelectObject(hdc_mem, old);

        let pixels: Result<Vec<u8>, String> = (|| {
            blt.map_err(|e| format!("BitBlt failed: {e}"))?;
            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // negative = top-down rows
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [RGBQUAD::default()],
            };
            let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
            let lines = GetDIBits(
                hdc_mem,
                hbmp,
                0,
                h as u32,
                Some(buf.as_mut_ptr().cast()),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            if lines != h {
                return Err(format!("GetDIBits returned {lines} scan lines, expected {h}"));
            }
            Ok(buf)
        })();

        let _ = DeleteObject(hbmp.into());
        let _ = DeleteDC(hdc_mem);
        ReleaseDC(None, hdc_screen);

        let mut bgra = pixels?;
        let gdi_ms = t0.elapsed().as_secs_f64() * 1000.0;
        // 32bpp BI_RGB is BGRA with an undefined (usually 0) alpha byte.
        for px in bgra.chunks_exact_mut(4) {
            px.swap(0, 2);
            px[3] = 255;
        }
        Ok(Captured { width: w, height: h, rgba: bgra, gdi_ms })
    }
}

fn report_pixels(label: &str, width: i32, height: i32, rgba: &[u8]) {
    let pixels = (width as usize) * (height as usize);
    let (mut nonblack, mut sum_r, mut sum_g, mut sum_b) = (0usize, 0u64, 0u64, 0u64);
    for px in rgba.chunks_exact(4) {
        if px[0] != 0 || px[1] != 0 || px[2] != 0 {
            nonblack += 1;
        }
        sum_r += px[0] as u64;
        sum_g += px[1] as u64;
        sum_b += px[2] as u64;
    }
    let n = pixels.max(1) as u64;
    println!(
        "  [{label}] {}x{} non-black={:.1}% avg_rgb=({:.1},{:.1},{:.1})",
        width,
        height,
        100.0 * nonblack as f64 / pixels.max(1) as f64,
        sum_r as f64 / n as f64,
        sum_g as f64 / n as f64,
        sum_b as f64 / n as f64
    );
}

fn encode_png(
    path: &Path,
    width: u32,
    height: u32,
    rgba: &[u8],
    compression: png::Compression,
) -> Res<(u64, f64)> {
    let t0 = Instant::now();
    let file = BufWriter::new(File::create(path)?);
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(compression);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgba)?;
    writer.finish()?;
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    Ok((std::fs::metadata(path)?.len(), ms))
}

fn save_png_variants(stem: &str, dir: &Path, width: i32, height: i32, rgba: &[u8]) -> Res<()> {
    for (tag, compression) in [("fast", png::Compression::Fast), ("fastest", png::Compression::Fastest)] {
        let path = dir.join(format!("{stem}-{tag}.png"));
        let (bytes, ms) = encode_png(&path, width as u32, height as u32, rgba, compression)?;
        println!(
            "  [{stem}] png[{tag}] {}x{} -> {} bytes in {ms:.2} ms ({})",
            width,
            height,
            bytes,
            path.display()
        );
    }
    Ok(())
}

fn section_b_gdi() -> Res<()> {
    let out_dir = spike_target_dir();
    std::fs::create_dir_all(&out_dir)?;

    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let primary = capture_rect_gdi(0, 0, sw, sh)?;
    println!(
        "primary (0,0 {}x{}): BitBlt(SRCCOPY|CAPTUREBLT)+GetDIBits+RGBA {:.2} ms",
        primary.width, primary.height, primary.gdi_ms
    );
    report_pixels("primary", primary.width, primary.height, &primary.rgba);
    save_png_variants("spike-shot-primary", &out_dir, primary.width, primary.height, &primary.rgba)?;

    let (vx, vy, vw, vh) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    let vd = capture_rect_gdi(vx, vy, vw, vh)?;
    println!(
        "virtual desktop ({vx},{vy} {}x{}): BitBlt(SRCCOPY|CAPTUREBLT)+GetDIBits+RGBA {:.2} ms",
        vd.width, vd.height, vd.gdi_ms
    );
    report_pixels("virtual-desktop", vd.width, vd.height, &vd.rgba);
    save_png_variants("spike-shot-virtualdesktop", &out_dir, vd.width, vd.height, &vd.rgba)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// C. WASAPI devices + capture + loopback
// ---------------------------------------------------------------------------

#[derive(Default)]
struct CaptureReport {
    mix_format: String,
    capture_format: String,
    device_period_hns: (i64, i64),
    buffer_frames: u32,
    elapsed_ms: f64,
    first_packet_ms: Option<f64>,
    wait_timeouts: u64,
    packets: u64,
    packets_with_data: u64,
    silent_flag_packets: u64,
    discontinuity_packets: u64,
    frames: u64,
    samples: u64,
    nonzero_samples: u64,
    peak: f32,
    rms: f32,
    sum_sq: f64,
}

fn capture_with_wasapi(
    device: &Device,
    client_direction: Direction,
    duration: Duration,
    wait_timeout_ms: u32,
) -> Res<CaptureReport> {
    let mut client = device.get_iaudioclient()?;
    let mix = client.get_mixformat()?;
    let capture_format = WaveFormat::new(32, 32, SampleType::Float, 48000, 2, None);
    let periods = client.get_device_period()?;
    // Shared mode + event driven + autoconvert to 48 kHz stereo f32.
    // On a render device this same call sets AUDCLNT_STREAMFLAGS_LOOPBACK because
    // client_direction (Capture) differs from the device direction (Render).
    let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: periods.0 };
    client.initialize_client(&capture_format, client_direction, mode, None)?;
    let event = client.set_get_eventhandle()?;
    let buffer_frames = client.get_buffer_size()?;
    let capture = client.get_audiocaptureclient()?;
    let block = capture_format.get_blockalign() as usize;
    let mut buf = vec![0u8; buffer_frames as usize * 2 * block];

    let mut rep = CaptureReport {
        mix_format: mix.to_string(),
        capture_format: capture_format.to_string(),
        device_period_hns: periods,
        buffer_frames,
        ..Default::default()
    };

    let start = Instant::now();
    client.start_stream()?;
    while start.elapsed() < duration {
        let remaining = duration.saturating_sub(start.elapsed());
        let timeout = wait_timeout_ms.min(remaining.as_millis().max(1) as u32).max(1);
        if event.wait_for_event(timeout).is_err() {
            // Shared-mode loopback can stay silent (no event) when nothing renders.
            rep.wait_timeouts += 1;
        }
        // Drain whatever is ready, signalled or not, so a missed event never loses packets.
        loop {
            match capture.get_next_packet_size()? {
                Some(0) | None => break,
                Some(_) => {}
            }
            let (frames, info) = capture.read_from_device(&mut buf)?;
            if frames == 0 {
                break;
            }
            if rep.first_packet_ms.is_none() && frames > 0 {
                rep.first_packet_ms = Some(start.elapsed().as_secs_f64() * 1000.0);
            }
            rep.packets += 1;
            rep.frames += frames as u64;
            if info.flags.silent {
                rep.silent_flag_packets += 1;
            }
            if info.flags.data_discontinuity {
                rep.discontinuity_packets += 1;
            }
            let bytes = frames as usize * block;
            let mut any = false;
            for chunk in buf[..bytes].chunks_exact(4) {
                let v = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                if v != 0.0 {
                    any = true;
                    rep.nonzero_samples += 1;
                }
                let a = v.abs();
                if a > rep.peak {
                    rep.peak = a;
                }
                rep.sum_sq += (v as f64) * (v as f64);
                rep.samples += 1;
            }
            if any {
                rep.packets_with_data += 1;
            }
        }
    }
    rep.elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    client.stop_stream()?;
    if rep.samples > 0 {
        rep.rms = (rep.sum_sq / rep.samples as f64).sqrt() as f32;
    }
    Ok(rep)
}

fn print_capture_report(label: &str, r: &CaptureReport) {
    let ratio = if r.samples > 0 { r.nonzero_samples as f64 / r.samples as f64 } else { 0.0 };
    println!(
        "  [{label}] mix_format={:?} capture_format={:?}",
        r.mix_format, r.capture_format
    );
    println!(
        "  [{label}] device_period_hns={:?} buffer_frames={} elapsed={:.1} ms wait_timeouts={} first_packet_ms={:?}",
        r.device_period_hns, r.buffer_frames, r.elapsed_ms, r.wait_timeouts, r.first_packet_ms
    );
    println!(
        "  [{label}] packets={} packets_with_data={} silent_flag_packets={} discontinuity_packets={} frames={} bytes_f32stereo={} ({:.1} ms @48k)",
        r.packets,
        r.packets_with_data,
        r.silent_flag_packets,
        r.discontinuity_packets,
        r.frames,
        r.frames * 8,
        r.frames as f64 / 48.0
    );
    println!(
        "  [{label}] samples={} nonzero_samples={} nonzero_ratio={:.4} peak={:.4} rms={:.4}",
        r.samples, r.nonzero_samples, ratio, r.peak, r.rms
    );
}

fn list_devices(enumerator: &DeviceEnumerator, label: &str, dir: Direction) -> Res<()> {
    let coll = enumerator.get_device_collection(dir)?;
    let n = coll.get_nbr_devices()?;
    println!("{label} endpoints (active): {n}");
    for i in 0..n {
        let dev = coll.get_device_at_index(i)?;
        let name = dev.get_friendlyname().unwrap_or_else(|e| format!("<error: {e}>"));
        let state = dev.get_state().map(|s| s.to_string()).unwrap_or_else(|e| format!("<error: {e}>"));
        let fmt = dev.get_device_format().map(|f| f.to_string()).unwrap_or_else(|e| format!("<error: {e}>"));
        let id = dev.get_id().unwrap_or_else(|e| format!("<error: {e}>"));
        println!("  [{i}] name={name:?} state={state} device_format=[{fmt}]");
        println!("      id={id}");
    }
    let def = enumerator.get_default_device(dir)?;
    println!(
        "  DEFAULT {label}: name={:?}",
        def.get_friendlyname().unwrap_or_else(|e| format!("<error: {e}>"))
    );
    println!("  DEFAULT {label}: id={}", def.get_id().unwrap_or_else(|e| format!("<error: {e}>")));
    Ok(())
}

/// Plays `seconds` of a stereo f32 48 kHz sine on the default render device using
/// WASAPI shared/event-driven mode. Calls `on_started` right after `start_stream()`.
/// Returns after the tone has been written and the stream stopped.
fn play_tone(
    frequency: f64,
    seconds: f64,
    amplitude: f32,
    on_started: &mut dyn FnMut(),
) -> Res<()> {
    initialize_mta().ok()?;
    let enumerator = DeviceEnumerator::new()?;
    let device = enumerator.get_default_device(Direction::Render)?;
    let mut client = device.get_iaudioclient()?;
    let format = WaveFormat::new(32, 32, SampleType::Float, 48000, 2, None);
    let (def_period, _min_period) = client.get_device_period()?;
    let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: def_period };
    client.initialize_client(&format, Direction::Render, mode, None)?;
    let event = client.set_get_eventhandle()?;
    let render = client.get_audiorenderclient()?;

    const SR: u32 = 48000;
    let total_frames = (seconds * SR as f64).round() as u64;
    let make_chunk = |frames: usize, first_frame: u64| -> Vec<u8> {
        let mut data = Vec::with_capacity(frames * 8);
        for i in 0..frames {
            let t = (first_frame + i as u64) as f64 / SR as f64;
            let v = (2.0 * std::f64::consts::PI * frequency * t).sin() as f32 * amplitude;
            data.extend_from_slice(&v.to_le_bytes());
            data.extend_from_slice(&v.to_le_bytes());
        }
        data
    };

    // Pre-fill the buffer before starting so playback begins with real samples.
    let mut written = 0u64;
    let first = (client.get_available_space_in_frames()? as u64).min(total_frames) as usize;
    render.write_to_device(&make_chunk(first, 0), None)?;
    written += first as u64;
    client.start_stream()?;
    on_started();

    while written < total_frames {
        if event.wait_for_event(1000).is_err() {
            break;
        }
        let space = client.get_available_space_in_frames()? as usize;
        let n = space.min((total_frames - written) as usize);
        if n > 0 {
            render.write_to_device(&make_chunk(n, written), None)?;
            written += n as u64;
        }
    }
    // Let the device drain the last buffer before stopping.
    thread::sleep(Duration::from_millis(80));
    client.stop_stream()?;
    Ok(())
}

fn play_tone_thread(ack: mpsc::Sender<Result<(), String>>) -> Result<(), String> {
    let mut acked = false;
    let res = play_tone(440.0, 2.3, 0.3, &mut || {
        acked = true;
        let _ = ack.send(Ok(()));
    });
    match res {
        Ok(()) => Ok(()),
        Err(e) => {
            let msg = e.to_string();
            if !acked {
                let _ = ack.send(Err(msg.clone()));
            }
            Err(msg)
        }
    }
}

fn section_c_wasapi() -> Res<()> {
    initialize_mta().ok()?;
    println!("wasapi::initialize_mta() -> OK");
    let enumerator = DeviceEnumerator::new()?;
    list_devices(&enumerator, "capture/mic", Direction::Capture)?;
    list_devices(&enumerator, "render/playback", Direction::Render)?;

    println!("\n-- default mic capture: EventsShared autoconvert -> 48 kHz stereo f32, 2.0 s --");
    let mic = enumerator.get_default_device(Direction::Capture)?;
    let mic_report = capture_with_wasapi(&mic, Direction::Capture, Duration::from_secs(2), 500)?;
    print_capture_report("mic", &mic_report);

    let render = enumerator.get_default_device(Direction::Render)?;
    println!("\n-- loopback phase 1: default render device, nothing playing, 1.0 s --");
    let silent = capture_with_wasapi(&render, Direction::Capture, Duration::from_millis(1000), 250)?;
    print_capture_report("loopback-idle", &silent);

    println!(
        "\n-- loopback phase 2: render 440 Hz sine (2.3 s) while capturing loopback 1.8 s --"
    );
    let (ack_tx, ack_rx) = mpsc::channel::<Result<(), String>>();
    let render_thread = thread::spawn(move || play_tone_thread(ack_tx));
    match ack_rx.recv_timeout(Duration::from_secs(3)) {
        Ok(Ok(())) => println!("  render stream started (ack received)"),
        Ok(Err(e)) => {
            let _ = render_thread.join();
            return Err(format!("tone render failed: {e}").into());
        }
        Err(e) => {
            let _ = render_thread.join();
            return Err(format!("tone render did not start: {e}").into());
        }
    }
    let tone = capture_with_wasapi(&render, Direction::Capture, Duration::from_millis(1800), 250)?;
    print_capture_report("loopback-tone", &tone);
    match render_thread.join() {
        Ok(Ok(())) => println!("  tone render thread: OK"),
        Ok(Err(e)) => println!("  tone render thread: FAILED: {e}"),
        Err(_) => println!("  tone render thread: panicked"),
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// D. Named pipe -> FFmpeg
// ---------------------------------------------------------------------------

fn wait_child_timeout(child: &mut Child, timeout: Duration) -> Res<ExitStatus> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if start.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("child did not exit within {timeout:?}; killed").into());
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn read_stderr(child: &mut Child) -> String {
    let mut s = String::new();
    if let Some(mut err) = child.stderr.take() {
        let _ = err.read_to_string(&mut s);
    }
    s.trim().to_owned()
}

fn section_d_pipe() -> Res<()> {
    let out_dir = spike_target_dir();
    std::fs::create_dir_all(&out_dir)?;
    let out_file = out_dir.join("spike-pipe.mkv");
    let _ = std::fs::remove_file(&out_file);

    let pipe_base = format!("rustycorder-spike-{}", std::process::id());
    let pipe_path = format!(r"\\.\pipe\{pipe_base}");
    // interprocess: server side is send-only, byte mode; path MUST include \\.\pipe\.
    let listener = PipeListenerOptions::new()
        .path(pipe_path.as_str())
        .mode(PipeMode::Bytes)
        .create_send_only::<pipe_mode::Bytes>()?;
    println!("  interprocess listener created at {pipe_path}");

    let mut child = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-nostdin",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x240:rate=30",
            "-f",
            "f32le",
            "-ar",
            "48000",
            "-ac",
            "2",
            "-i",
            &pipe_path,
            "-t",
            "2",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-c:a",
            "aac",
            "-f",
            "matroska",
            out_file.to_str().ok_or("non-UTF-8 output path")?,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()?;
    let pid = child.id();
    println!("  spawned ffmpeg pid={pid} (CREATE_NO_WINDOW), waiting for it to open the pipe");

    // accept() blocks until a client connects; run it on a thread so we can detect
    // an ffmpeg that dies before connecting instead of hanging forever.
    let (conn_tx, conn_rx) = mpsc::channel();
    let accept_thread = thread::spawn(move || {
        let _ = conn_tx.send(listener.accept());
    });
    let t0 = Instant::now();
    let accepted = loop {
        match conn_rx.recv_timeout(Duration::from_millis(50)) {
            Ok(res) => break res,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Some(status) = child.try_wait()? {
                    return Err(format!(
                        "ffmpeg exited before connecting ({status:?}); stderr={:?}; accept thread left blocked",
                        read_stderr(&mut child)
                    )
                    .into());
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err("accept thread ended without a result".into());
            }
        }
    };
    let mut stream = accepted?;
    println!(
        "  ffmpeg connected as pipe client after {:.1} ms (accept thread {})",
        t0.elapsed().as_secs_f64() * 1000.0,
        if accept_thread.is_finished() { "finished" } else { "still running" }
    );

    // Write 2.0 s of 440 Hz stereo f32le @ 48 kHz in 20 ms chunks, paced ~real time.
    const SR: usize = 48000;
    const CHUNK: usize = 960; // 20 ms
    let total_frames = 2 * SR;
    let mut written = 0usize;
    let t_write = Instant::now();
    while written < total_frames {
        let n = CHUNK.min(total_frames - written);
        let mut buf = Vec::with_capacity(n * 8);
        for i in 0..n {
            let t = (written + i) as f64 / SR as f64;
            let v = (2.0 * std::f64::consts::PI * 440.0 * t).sin() as f32 * 0.3;
            buf.extend_from_slice(&v.to_le_bytes());
            buf.extend_from_slice(&v.to_le_bytes());
        }
        stream.write_all(&buf)?;
        written += n;
        thread::sleep(Duration::from_millis(20));
    }
    stream.flush()?;
    drop(stream); // closes the server handle -> ffmpeg sees EOF on the PCM input
    println!(
        "  wrote {} bytes ({} frames = 2.0 s f32le stereo 48k) in {:.1} ms, closed pipe",
        written * 8,
        written,
        t_write.elapsed().as_secs_f64() * 1000.0
    );

    let status = wait_child_timeout(&mut child, Duration::from_secs(15))?;
    let stderr = read_stderr(&mut child);
    println!(
        "  ffmpeg exit={status:?} total={:.1} ms stderr={:?}",
        t0.elapsed().as_secs_f64() * 1000.0,
        stderr
    );
    if !status.success() {
        return Err(format!("ffmpeg failed: {stderr}").into());
    }
    let out_str = out_file.to_str().ok_or("non-UTF-8 output path")?;
    println!("  output: {out_str} ({} bytes)", std::fs::metadata(&out_file)?.len());

    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration:stream=codec_type,codec_name,channels,sample_rate,width,height",
            "-of",
            "json",
            out_str,
        ])
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .output()?;
    let probe_out = String::from_utf8_lossy(&probe.stdout);
    let probe_err = String::from_utf8_lossy(&probe.stderr);
    println!("  ffprobe exit={:?} stderr={:?}", probe.status.code(), probe_err.trim());
    println!("  ffprobe json: {}", probe_out.trim().replace(['\n', '\r'], " "));
    if !probe.status.success() {
        return Err("ffprobe failed".into());
    }
    if !probe_out.contains("\"codec_type\": \"video\"") || !probe_out.contains("\"codec_type\": \"audio\"") {
        return Err(format!("ffprobe output missing video/audio stream: {}", probe_out.trim()).into());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// E. Job Object kill-on-close
// ---------------------------------------------------------------------------

fn section_e_job() -> Res<()> {
    unsafe {
        let job = CreateJobObjectW(None, PCWSTR::null())?;
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const c_void,
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )?;
        println!(
            "  CreateJobObjectW + SetInformationJobObject(JobObjectExtendedLimitInformation, KILL_ON_JOB_CLOSE) -> OK (job=0x{:X})",
            job.0 as usize
        );

        // Same kind of child the recorder spawns: a real ffmpeg kept alive by -re.
        let mut child = Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "error",
                "-re",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x240:rate=15",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-f",
                "null",
                "-",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()?;
        let pid = child.id();
        AssignProcessToJobObject(job, HANDLE(child.as_raw_handle()))?;

        let mut list = JOBOBJECT_BASIC_PROCESS_ID_LIST::default();
        QueryInformationJobObject(
            Some(job),
            JobObjectBasicProcessIdList,
            &mut list as *mut _ as *mut c_void,
            size_of::<JOBOBJECT_BASIC_PROCESS_ID_LIST>() as u32,
            None,
        )?;
        println!(
            "  spawned ffmpeg pid={pid} (CREATE_NO_WINDOW, -re testsrc2 -> null) and assigned it; job pid list: assigned_processes={} pids_in_list={} pid[0]={}",
            list.NumberOfAssignedProcesses, list.NumberOfProcessIdsInList, list.ProcessIdList[0]
        );

        thread::sleep(Duration::from_millis(400)); // let ffmpeg start encoding
        let alive_before = child.try_wait()?.is_none();
        println!("  after 400 ms, before CloseHandle(job): child alive={alive_before}");

        let t0 = Instant::now();
        CloseHandle(job)?;
        let mut status = None;
        while t0.elapsed() < Duration::from_secs(5) {
            if let Some(s) = child.try_wait()? {
                status = Some(s);
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        match status {
            Some(s) => {
                println!(
                    "  after CloseHandle(job): child reaped in {:.2} ms, success={} exit_code={:?}",
                    t0.elapsed().as_secs_f64() * 1000.0,
                    s.success(),
                    s.code()
                );
                Ok(())
            }
            None => {
                let _ = child.kill();
                Err("child still alive 5 s after closing the job handle".into())
            }
        }
    }
}
