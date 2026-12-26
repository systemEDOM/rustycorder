//! Process DPI awareness: PerMonitorV2 so all geometry is in physical pixels.

use windows::Win32::Foundation::ERROR_ACCESS_DENIED;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::core::HRESULT;

use crate::error::CaptureError;

/// Sets PerMonitorV2 process DPI awareness.
///
/// Idempotent: `ERROR_ACCESS_DENIED` means the awareness was already set (by an earlier
/// call or the process manifest) and is treated as success.
pub(crate) fn init_dpi_awareness() -> Result<(), CaptureError> {
    // SAFETY: SetProcessDpiAwarenessContext takes a plain DPI context constant and has no
    // pointer or lifetime preconditions; failure is reported through the return value.
    let result =
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    match result {
        Ok(()) => Ok(()),
        // ERROR_ACCESS_DENIED => awareness already set for this process: idempotent success.
        Err(err) if err.code() == HRESULT::from_win32(ERROR_ACCESS_DENIED.0) => Ok(()),
        Err(err) => Err(CaptureError::Windows(format!(
            "SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2) failed: {err}"
        ))),
    }
}
