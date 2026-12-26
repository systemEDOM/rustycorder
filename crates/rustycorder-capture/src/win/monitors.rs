//! Monitor enumeration: `EnumDisplayMonitors` order joined with DXGI `(adapter, output)`.

use std::mem::size_of;

use rustycorder_core::MonitorRef;
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ERROR_NOT_FOUND, IDXGIFactory1};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
use windows::core::BOOL;

use crate::error::CaptureError;

/// One GDI monitor as reported by `EnumDisplayMonitors` / `GetMonitorInfoW`.
struct GdiMonitor {
    device: String,
    rect: RECT,
    primary: bool,
}

/// One attached DXGI output and the `(adapter, output)` pair that addresses it.
struct DxgiOutput {
    device: String,
    adapter: u32,
    output: u32,
}

/// State shared with the `EnumDisplayMonitors` callback during one synchronous call.
struct EnumContext {
    monitors: Vec<GdiMonitor>,
    query_failed: bool,
}

/// Truncates a NUL-terminated UTF-16 buffer and converts it lossily to `String`.
fn utf16_z(units: &[u16]) -> String {
    let len = units.iter().position(|&c| c == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..len])
}

// SAFETY: the callback is only invoked synchronously by EnumDisplayMonitors with a live
// HMONITOR and the LPARAM we passed: a pointer to the EnumContext owned by
// `enumerate_monitors`, which outlives the whole call and is not aliased elsewhere.
unsafe extern "system" fn collect_monitor(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _clip: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    if lparam.0 == 0 {
        return BOOL(1);
    }
    // SAFETY: lparam is the pointer to the live EnumContext owned by enumerate_monitors for
    // the duration of the synchronous EnumDisplayMonitors call; callbacks run sequentially.
    let ctx = unsafe { &mut *(lparam.0 as *mut EnumContext) };
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: hmonitor is a live monitor handle supplied by EnumDisplayMonitors and `info`
    // is a valid MONITORINFOEXW with cbSize set, as GetMonitorInfoW requires.
    let ok = unsafe { GetMonitorInfoW(hmonitor, &mut info.monitorInfo) };
    if ok.as_bool() {
        ctx.monitors.push(GdiMonitor {
            device: utf16_z(&info.szDevice),
            rect: info.monitorInfo.rcMonitor,
            primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        });
    } else {
        ctx.query_failed = true;
    }
    BOOL(1) // TRUE = keep enumerating
}

fn enumerate_monitors() -> Result<Vec<GdiMonitor>, CaptureError> {
    let mut ctx = EnumContext {
        monitors: Vec::new(),
        query_failed: false,
    };
    // SAFETY: passing no DC and no clip rect enumerates all display monitors; the callback
    // is a valid `extern "system"` function and `&mut ctx` stays alive and in place for the
    // whole synchronous call.
    let ok = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(collect_monitor),
            LPARAM(std::ptr::from_mut(&mut ctx) as isize),
        )
    };
    if !ok.as_bool() {
        return Err(CaptureError::Windows(
            "EnumDisplayMonitors failed".to_owned(),
        ));
    }
    if ctx.query_failed {
        return Err(CaptureError::Windows(
            "GetMonitorInfoW failed for a display monitor".to_owned(),
        ));
    }
    Ok(ctx.monitors)
}

/// Attached DXGI outputs with their `(adapter, output)` indices.
///
/// A DXGI failure is not fatal: the indices are hints for the ddagrab fallback, so an empty
/// list leaves them at their `(0, 0)` default while GDI enumeration still succeeds.
fn dxgi_outputs() -> Vec<DxgiOutput> {
    let mut outputs = Vec::new();
    // SAFETY: CreateDXGIFactory1 takes no arguments and returns an owned COM interface or
    // an error; no aliasing or lifetime preconditions apply.
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return outputs;
    };
    let mut adapter_index = 0u32;
    loop {
        // SAFETY: factory is a live DXGI factory; EnumAdapters1 returns DXGI_ERROR_NOT_FOUND
        // once the adapter index is past the last adapter.
        let adapter = match unsafe { factory.EnumAdapters1(adapter_index) } {
            Ok(adapter) => adapter,
            Err(_) => break,
        };
        let mut output_index = 0u32;
        loop {
            // SAFETY: adapter is a live adapter; EnumOutputs returns DXGI_ERROR_NOT_FOUND
            // once the output index is past the last output of this adapter.
            let output = match unsafe { adapter.EnumOutputs(output_index) } {
                Ok(output) => output,
                Err(err) if err.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(_) => break,
            };
            // SAFETY: output is a live IDXGIOutput; GetDesc fills a DXGI_OUTPUT_DESC with no
            // pointer arguments of our own.
            let desc = unsafe { output.GetDesc() };
            if let Ok(desc) = desc
                && desc.AttachedToDesktop.as_bool()
            {
                outputs.push(DxgiOutput {
                    device: utf16_z(&desc.DeviceName),
                    adapter: adapter_index,
                    output: output_index,
                });
            }
            output_index += 1;
        }
        adapter_index += 1;
    }
    outputs
}

/// Enumerates attached monitors in `EnumDisplayMonitors` order and joins each with the
/// matching DXGI output by device name (case-insensitive).
pub(crate) fn list_monitors() -> Result<Vec<MonitorRef>, CaptureError> {
    super::dpi::init_dpi_awareness()?;
    let raw = enumerate_monitors()?;
    let dxgi = dxgi_outputs();
    let mut monitors = Vec::with_capacity(raw.len());
    for (index, monitor) in raw.into_iter().enumerate() {
        let width = (monitor.rect.right - monitor.rect.left).max(0) as u32;
        let height = (monitor.rect.bottom - monitor.rect.top).max(0) as u32;
        let (dxgi_adapter, dxgi_output) = dxgi
            .iter()
            .find(|output| output.device.eq_ignore_ascii_case(&monitor.device))
            .map_or((0, 0), |output| (output.adapter, output.output));
        monitors.push(MonitorRef {
            id: monitor.device,
            display_index: index as u32,
            dxgi_adapter,
            dxgi_output,
            name: format!("Display {} ({}x{})", index + 1, width, height),
            x: monitor.rect.left,
            y: monitor.rect.top,
            width,
            height,
            primary: monitor.primary,
        });
    }
    Ok(monitors)
}
