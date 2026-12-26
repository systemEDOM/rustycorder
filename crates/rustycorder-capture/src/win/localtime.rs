//! Local wall-clock time via `GetLocalTime`.

use rustycorder_core::LocalStamp;
use windows::Win32::System::SystemInformation::GetLocalTime;

/// Reads the current local time from the OS clock.
pub(crate) fn local_now() -> LocalStamp {
    // SAFETY: GetLocalTime takes no arguments and returns a fully initialized SYSTEMTIME.
    let st = unsafe { GetLocalTime() };
    LocalStamp {
        year: st.wYear,
        month: st.wMonth as u8,
        day: st.wDay as u8,
        hour: st.wHour as u8,
        minute: st.wMinute as u8,
        second: st.wSecond as u8,
    }
}
