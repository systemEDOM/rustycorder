//! Manual hardware probe for `rustycorder-capture`.
//!
//! Prints monitors and microphones, captures the primary monitor and writes the PNG to
//! `target/hw_probe.png` at the repository root (ignored by git; never commit captures).
//!
//! ```powershell
//! cargo run -p rustycorder-capture --example hw_probe --release
//! ```

use std::path::PathBuf;
use std::time::Instant;

use rustycorder_capture::{
    capture_monitor, encode_png, init_dpi_awareness, list_microphones, list_monitors, local_now,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    init_dpi_awareness()?;
    println!("local now: {}", local_now().display());

    let monitors = list_monitors()?;
    println!("monitors: {}", monitors.len());
    for monitor in &monitors {
        println!(
            "  id={} display_index={} dxgi={}/{} rect=({}, {}) {}x{} primary={} name={:?}",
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
    }

    let mics = list_microphones()?;
    println!("microphones: {}", mics.len());
    for mic in &mics {
        println!(
            "  name={:?} default={} id={}",
            mic.name, mic.is_default, mic.id
        );
    }

    let primary = monitors
        .iter()
        .find(|monitor| monitor.primary)
        .or_else(|| monitors.first())
        .ok_or("no monitors found")?;
    let started = Instant::now();
    let image = capture_monitor(primary)?;
    let capture_ms = started.elapsed().as_secs_f64() * 1000.0;
    let started = Instant::now();
    let png = encode_png(&image)?;
    let encode_ms = started.elapsed().as_secs_f64() * 1000.0;

    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/hw_probe.png");
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&out, &png)?;
    println!(
        "captured {}x{} in {capture_ms:.1} ms, encoded {} bytes of PNG in {encode_ms:.1} ms -> {}",
        image.width,
        image.height,
        png.len(),
        out.display()
    );
    Ok(())
}
