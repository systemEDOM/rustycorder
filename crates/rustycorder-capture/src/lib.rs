#![deny(unsafe_code)]
//! Windows capture primitives for RustyCorder: monitors, screenshots, PNG encoding and audio.
//!
//! All geometry is in physical pixels with PerMonitorV2 DPI awareness
//! ([`init_dpi_awareness`], also called implicitly by the monitor and screenshot functions).
//! Coordinates are virtual-screen coordinates and may be negative when a monitor sits left
//! of or above the primary display.
//!
//! * Monitors: `EnumDisplayMonitors` order (0-based `display_index`, matching
//!   `gfxcapture=monitor_idx`) joined with DXGI `(adapter, output)` indices.
//! * Screenshots: GDI `BitBlt` + `GetDIBits` into straight RGBA8, encoded with `png`.
//! * Audio: WASAPI 0.28 shared-mode event-driven capture (microphones and render loopback)
//!   converted to interleaved stereo `f32` at 48 kHz on a dedicated worker thread.
//!
//! `unsafe` is denied crate-wide; only `src/win/` modules opt in locally and every block
//! carries a `// SAFETY:` comment (docs/architecture.md §3, docs/security.md §4). On
//! non-Windows targets every hardware function returns [`CaptureError::Unsupported`].

mod audio;
mod error;
mod image;

#[cfg(windows)]
mod win;

pub use audio::{
    AudioCapture, AudioDevice, AudioSink, list_microphones, spawn_microphone, spawn_system_audio,
};
pub use error::CaptureError;
pub use image::{ScreenImage, encode_png};
pub use rustycorder_core::{LocalStamp, MonitorRef, Rect};

#[cfg(not(windows))]
fn unsupported<T>() -> Result<T, CaptureError> {
    Err(CaptureError::Unsupported("windows only".to_owned()))
}

/// Sets the process DPI awareness to PerMonitorV2 so all geometry is in physical pixels.
///
/// Idempotent: returns `Ok(())` when awareness was already set by an earlier call or the
/// process manifest (`ERROR_ACCESS_DENIED`). Call it before creating any window; monitor
/// and screenshot functions also call it implicitly.
pub fn init_dpi_awareness() -> Result<(), CaptureError> {
    #[cfg(windows)]
    {
        win::dpi::init_dpi_awareness()
    }
    #[cfg(not(windows))]
    {
        unsupported()
    }
}

/// Returns the current local wall-clock time as a [`LocalStamp`].
///
/// On non-Windows targets this returns an all-zero stamp.
pub fn local_now() -> LocalStamp {
    #[cfg(windows)]
    {
        win::localtime::local_now()
    }
    #[cfg(not(windows))]
    {
        LocalStamp {
            year: 0,
            month: 0,
            day: 0,
            hour: 0,
            minute: 0,
            second: 0,
        }
    }
}

/// Lists attached display monitors in `EnumDisplayMonitors` order.
///
/// `display_index` equals the returned array index (the order FFmpeg's
/// `gfxcapture=monitor_idx` uses). `dxgi_adapter`/`dxgi_output` are joined from DXGI by
/// device name and stay `0`/`0` when no attached output matches.
pub fn list_monitors() -> Result<Vec<MonitorRef>, CaptureError> {
    #[cfg(windows)]
    {
        win::monitors::list_monitors()
    }
    #[cfg(not(windows))]
    {
        unsupported()
    }
}

/// Captures a rectangle of the virtual desktop into a straight RGBA8 image.
///
/// `x`/`y` are physical virtual-screen coordinates and may be negative. `width`/`height`
/// must be in `1..=32768` with at most 200,000,000 pixels, otherwise
/// [`CaptureError::InvalidArea`] is returned. The mouse cursor is not included.
pub fn capture_rect(x: i32, y: i32, width: u32, height: u32) -> Result<ScreenImage, CaptureError> {
    #[cfg(windows)]
    {
        win::screenshot::capture_rect(x, y, width, height)
    }
    #[cfg(not(windows))]
    {
        let _ = (x, y, width, height);
        unsupported()
    }
}

/// Captures the whole area of `monitor` (placement as returned by [`list_monitors`]).
pub fn capture_monitor(monitor: &MonitorRef) -> Result<ScreenImage, CaptureError> {
    #[cfg(windows)]
    {
        capture_rect(monitor.x, monitor.y, monitor.width, monitor.height)
    }
    #[cfg(not(windows))]
    {
        let _ = monitor;
        unsupported()
    }
}

/// Captures the entire virtual desktop and returns the image with its physical bounds.
///
/// Bounds come from `GetSystemMetrics(SM_X/Y/CXV/CYVIRTUALSCREEN)` under PerMonitorV2.
pub fn capture_virtual_desktop() -> Result<(ScreenImage, Rect), CaptureError> {
    #[cfg(windows)]
    {
        win::screenshot::capture_virtual_desktop()
    }
    #[cfg(not(windows))]
    {
        unsupported()
    }
}
