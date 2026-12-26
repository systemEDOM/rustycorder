//! GDI screen capture: `BitBlt` from the screen DC into a 32bpp DIB, converted to RGBA8.

use std::mem::size_of;

use rustycorder_core::Rect;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
    CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, HBITMAP, HDC,
    HGDIOBJ, RGBQUAD, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

use crate::error::CaptureError;
use crate::image::{ScreenImage, validate_capture_area};

/// Captures a physical-pixel rectangle of the virtual desktop (`x`/`y` may be negative).
pub(crate) fn capture_rect(
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<ScreenImage, CaptureError> {
    super::dpi::init_dpi_awareness()?;
    validate_capture_area(width, height)?;
    let w = width as i32;
    let h = height as i32;

    // SAFETY: GetDC(None) returns the screen DC in virtual-screen coordinates; it has no
    // preconditions and is released exactly once by the ScreenDc guard.
    let screen_hdc = unsafe { GetDC(None) };
    if screen_hdc.is_invalid() {
        return Err(CaptureError::Windows("GetDC(NULL) failed".to_owned()));
    }
    let screen = ScreenDc(screen_hdc);

    // SAFETY: screen.0 is a live DC; CreateCompatibleDC creates a new memory DC or an
    // invalid handle, which is checked below and cleaned up by the guard.
    let mem_hdc = unsafe { CreateCompatibleDC(Some(screen.0)) };
    if mem_hdc.is_invalid() {
        return Err(CaptureError::Windows(
            "CreateCompatibleDC failed".to_owned(),
        ));
    }
    let mem = MemoryDc(mem_hdc);

    // SAFETY: screen.0 is a live screen DC and w/h are validated to 1..=32768.
    let bitmap_handle = unsafe { CreateCompatibleBitmap(screen.0, w, h) };
    if bitmap_handle.is_invalid() {
        return Err(CaptureError::Windows(
            "CreateCompatibleBitmap failed".to_owned(),
        ));
    }
    let bitmap = Bitmap(bitmap_handle);

    // Select the bitmap; GetDIBits below requires it to be deselected again first.
    let selection = Selection::select(mem.0, bitmap.0)?;
    // SAFETY: mem.0 is a memory DC with a w x h bitmap selected, screen.0 is the screen DC,
    // and BitBlt copies w x h physical pixels from (x, y) in virtual-screen coordinates.
    let blt = unsafe {
        BitBlt(
            mem.0,
            0,
            0,
            w,
            h,
            Some(screen.0),
            x,
            y,
            SRCCOPY | CAPTUREBLT,
        )
    };
    // MUST deselect before GetDIBits: a selected bitmap makes GetDIBits return 0 lines.
    selection.restore()?;
    blt.map_err(|err| CaptureError::Windows(format!("BitBlt failed: {err}")))?;

    let mut bmi = bitmap_info_top_down_32bpp(w, -h);
    let mut rgba = vec![0u8; width as usize * height as usize * 4];
    // SAFETY: mem.0 is a live memory DC, bitmap.0 is a live bitmap no longer selected into
    // any DC, `rgba` is exactly w*h*4 writable bytes, and `bmi` describes a top-down
    // 32bpp BI_RGB DIB with `height` scan lines.
    let lines = unsafe {
        GetDIBits(
            mem.0,
            bitmap.0,
            0,
            height,
            Some(rgba.as_mut_ptr().cast()),
            &mut bmi,
            DIB_RGB_COLORS,
        )
    };
    if lines != h {
        return Err(CaptureError::Windows(format!(
            "GetDIBits returned {lines} scan lines, expected {h}"
        )));
    }
    convert_bgra_to_rgba(&mut rgba);
    Ok(ScreenImage {
        width,
        height,
        rgba,
    })
}

/// Captures the whole virtual desktop; bounds come from the DPI-aware SM_* metrics.
pub(crate) fn capture_virtual_desktop() -> Result<(ScreenImage, Rect), CaptureError> {
    super::dpi::init_dpi_awareness()?;
    let rect = virtual_desktop_rect();
    let image = capture_rect(rect.x, rect.y, rect.w, rect.h)?;
    Ok((image, rect))
}

/// Virtual-screen bounds in physical pixels (`SM_X/Y/CXV/CYVIRTUALSCREEN`).
pub(crate) fn virtual_desktop_rect() -> Rect {
    // SAFETY: GetSystemMetrics takes a metric index constant and has no preconditions; the
    // virtual-screen indices return the origin and size in physical pixels once the process
    // is PerMonitorV2 DPI aware.
    let (x, y, w, h) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    Rect::new(x, y, w.max(0) as u32, h.max(0) as u32)
}

/// 32bpp BI_RGB top-down DIB: negative `biHeight` means rows are stored top-down.
fn bitmap_info_top_down_32bpp(width: i32, height: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: height,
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
    }
}

/// 32bpp BI_RGB is BGRA with an undefined (usually 0) alpha byte: swap R/B, force opaque.
fn convert_bgra_to_rgba(pixels: &mut [u8]) {
    for px in pixels.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
        px[3] = 255;
    }
}

/// Owned screen DC from `GetDC(None)`, released with `ReleaseDC(None, _)` on drop.
struct ScreenDc(HDC);

impl Drop for ScreenDc {
    fn drop(&mut self) {
        // SAFETY: self.0 came from GetDC(None) and is released exactly once here.
        unsafe {
            ReleaseDC(None, self.0);
        }
    }
}

/// Owned memory DC from `CreateCompatibleDC`, deleted with `DeleteDC` on drop.
struct MemoryDc(HDC);

impl Drop for MemoryDc {
    fn drop(&mut self) {
        // SAFETY: self.0 is a live memory DC that nothing is selected into; dropped once.
        unsafe {
            let _ = DeleteDC(self.0);
        }
    }
}

/// Owned bitmap from `CreateCompatibleBitmap`, deleted with `DeleteObject` on drop.
///
/// Declared after `MemoryDc`, so it is dropped (deselected by `Selection` first) before
/// the memory DC is deleted.
struct Bitmap(HBITMAP);

impl Drop for Bitmap {
    fn drop(&mut self) {
        // SAFETY: self.0 is a live bitmap; Selection::restore deselects it before Drop runs.
        unsafe {
            let _ = DeleteObject(self.0.into());
        }
    }
}

/// Restores the previous GDI object selected into a DC, on explicit `restore()` or on drop.
struct Selection {
    mem: HDC,
    old: HGDIOBJ,
    active: bool,
}

impl Selection {
    fn select(mem: HDC, bitmap: HBITMAP) -> Result<Self, CaptureError> {
        // SAFETY: mem is a live memory DC and bitmap is a live bitmap compatible with it.
        let old = unsafe { SelectObject(mem, bitmap.into()) };
        if old.is_invalid() {
            return Err(CaptureError::Windows(
                "SelectObject(bitmap) failed".to_owned(),
            ));
        }
        Ok(Self {
            mem,
            old,
            active: true,
        })
    }

    fn restore(mut self) -> Result<(), CaptureError> {
        self.restore_inner()
    }

    fn restore_inner(&mut self) -> Result<(), CaptureError> {
        if !self.active {
            return Ok(());
        }
        self.active = false;
        // SAFETY: self.old was returned by SelectObject for this same live DC; restoring it
        // deselects the bitmap and returns the bitmap handle (non-null on success).
        let previous = unsafe { SelectObject(self.mem, self.old) };
        if previous.is_invalid() {
            return Err(CaptureError::Windows(
                "SelectObject(restore) failed".to_owned(),
            ));
        }
        Ok(())
    }
}

impl Drop for Selection {
    fn drop(&mut self) {
        let _ = self.restore_inner();
    }
}
