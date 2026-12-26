//! Minimal Job Object wrapper with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
//!
//! An FFmpeg child assigned to this job dies when the last handle to the job
//! closes (including when the Rust process crashes), so a recording can never
//! leave an orphan encoder behind.

use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows::core::PCWSTR;

use crate::error::MediaError;

/// Owned handle to an anonymous Windows Job Object.
///
/// The job is configured once with kill-on-close; dropping the wrapper closes
/// the handle, which terminates every process still assigned to the job.
pub(crate) struct JobObject {
    handle: HANDLE,
}

// SAFETY: a job object handle is a kernel handle that may be used from any
// thread; this wrapper is its unique owner and closes it exactly once in Drop.
unsafe impl Send for JobObject {}

impl JobObject {
    /// Creates an anonymous job object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
    pub(crate) fn new_kill_on_close() -> Result<Self, MediaError> {
        // SAFETY: no security attributes are requested and the name is null, so
        // CreateJobObjectW creates an anonymous job and returns an owned handle
        // (or an error, which is mapped below).
        let handle = unsafe { CreateJobObjectW(None, PCWSTR::null()) }
            .map_err(|err| MediaError::JobObject(format!("CreateJobObjectW failed: {err}")))?;
        let job = Self { handle };

        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

        // SAFETY: `limits` is initialized, lives through the call, and matches
        // the information class and byte length; `job.handle` is valid and
        // owned by `job`.
        let result = unsafe {
            SetInformationJobObject(
                job.handle,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast::<c_void>(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        result.map_err(|err| {
            MediaError::JobObject(format!("SetInformationJobObject failed: {err}"))
        })?;
        Ok(job)
    }

    /// Assigns a live process handle to the job.
    ///
    /// The handle is borrowed for this call only; the caller keeps ownership.
    pub(crate) fn assign_handle(&self, process: HANDLE) -> Result<(), MediaError> {
        // SAFETY: `self.handle` is a valid owned job handle and `process` is a
        // live process handle borrowed from the caller's `Child`
        // (`Child::as_raw_handle`); neither handle is consumed.
        let result = unsafe { AssignProcessToJobObject(self.handle, process) };
        result
            .map_err(|err| MediaError::JobObject(format!("AssignProcessToJobObject failed: {err}")))
    }

    /// Terminates every process currently assigned to the job.
    pub(crate) fn terminate(&self, code: u32) -> Result<(), MediaError> {
        // SAFETY: `self.handle` is a valid job handle owned by this wrapper; the
        // call only requests termination and keeps the handle valid.
        let result = unsafe { TerminateJobObject(self.handle, code) };
        result.map_err(|err| MediaError::JobObject(format!("TerminateJobObject failed: {err}")))
    }
}

impl Drop for JobObject {
    fn drop(&mut self) {
        // SAFETY: `self.handle` came from CreateJobObjectW, is valid until this
        // point, and is closed exactly once here (no other owner exists).
        let _ = unsafe { CloseHandle(self.handle) };
    }
}
