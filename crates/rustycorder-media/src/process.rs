//! Guarded child processes: every FFmpeg/FFprobe child lives in a Windows Job
//! Object (`KILL_ON_JOB_CLOSE`) and is spawned with `CREATE_NO_WINDOW`, never
//! through a shell and never as a bare `Child`.
//!
//! On non-Windows targets the same API exists without the Job Object so the
//! crate still compiles for portable checks; Windows is the supported host.

use std::ffi::OsString;
use std::io::{self, Read};
use std::path::Path;
use std::process::{
    Child, ChildStderr, ChildStdin, ChildStdout, Command, ExitStatus, Output, Stdio,
};
use std::thread;
use std::time::{Duration, Instant};

use crate::error::MediaError;

#[cfg(windows)]
use std::os::windows::io::AsRawHandle;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
use crate::win::job::JobObject;

/// `CREATE_NO_WINDOW`: no console window flashes for background FFmpeg jobs.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const KILL_EXIT_CODE: u32 = 1;
/// Poll interval while waiting for a child (try_wait + short sleep, no busy loop).
const POLL_INTERVAL: Duration = Duration::from_millis(20);
/// Maximum stderr bytes preserved in [`MediaError::ProcessFailed`].
pub(crate) const STDERR_TAIL_BYTES: usize = 2048;

/// A spawned child process guarded by a kill-on-close Job Object (Windows).
///
/// Dropping the guard kills and reaps the child, so no FFmpeg process can
/// outlive its owner even when a caller forgets to stop it.
pub struct GuardedChild {
    child: Child,
    #[cfg(windows)]
    job: JobObject,
}

impl GuardedChild {
    /// OS process id of the child.
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Takes the piped stdin handle (used to send `q\n` for a clean stop).
    pub fn take_stdin(&mut self) -> Option<ChildStdin> {
        self.child.stdin.take()
    }

    /// Takes the piped stdout handle (`-progress pipe:1` output).
    pub fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.child.stdout.take()
    }

    /// Takes the piped stderr handle (bounded error text).
    pub fn take_stderr(&mut self) -> Option<ChildStderr> {
        self.child.stderr.take()
    }

    /// Checks whether the child has exited without blocking.
    pub fn try_wait(&mut self) -> Result<Option<ExitStatus>, MediaError> {
        Ok(self.child.try_wait()?)
    }

    /// Kills the whole job (the child and any descendants) and the child itself.
    ///
    /// Killing an already-exited child is treated as success.
    pub fn kill(&mut self) -> Result<(), MediaError> {
        #[cfg(windows)]
        {
            // Terminate the job first so descendants cannot survive; ignore the
            // error here because `Child::kill`/`try_wait` below decide success.
            let _ = self.job.terminate(KILL_EXIT_CODE);
        }
        match self.child.kill() {
            Ok(()) => Ok(()),
            Err(err) => {
                // `Child::kill` reports "invalid argument" (or access denied on
                // some builds) when the process has already exited; confirm that
                // through `try_wait`, which also reaps it, and treat it as done.
                if err.kind() == io::ErrorKind::InvalidInput
                    || matches!(self.child.try_wait(), Ok(Some(_)))
                {
                    Ok(())
                } else {
                    Err(err.into())
                }
            }
        }
    }

    /// Blocks until the child exits and reaps it.
    pub fn wait(&mut self) -> Result<ExitStatus, MediaError> {
        Ok(self.child.wait()?)
    }

    /// Polls until the child exits or `timeout` elapses.
    ///
    /// Returns `Ok(None)` when the child is still running after the timeout;
    /// the caller decides whether to kill it. A timed-out child is never left
    /// unguarded: dropping the guard kills and reaps it.
    pub fn wait_timeout(&mut self, timeout: Duration) -> Result<Option<ExitStatus>, MediaError> {
        let started = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait()? {
                return Ok(Some(status));
            }
            let elapsed = started.elapsed();
            if elapsed >= timeout {
                return Ok(None);
            }
            thread::sleep(POLL_INTERVAL.min(timeout.saturating_sub(elapsed)));
        }
    }
}

impl Drop for GuardedChild {
    fn drop(&mut self) {
        // `try_wait` reaps an already-exited child and caches its status.
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            return;
        }
        #[cfg(windows)]
        {
            let _ = self.job.terminate(KILL_EXIT_CODE);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Spawns `program` with `args` (never a shell) inside a Job Object.
///
/// When `piped` is true stdin/stdout/stderr are piped (recording segments need
/// stdin for `q`, stdout for `-progress pipe:1` and stderr for errors);
/// otherwise all three are connected to the null device (probe/finalize jobs).
/// On Windows the child is created with `CREATE_NO_WINDOW`.
pub fn spawn_guarded(
    program: &Path,
    args: &[OsString],
    piped: bool,
) -> Result<GuardedChild, MediaError> {
    if piped {
        spawn_with(
            program,
            args,
            Stdio::piped(),
            Stdio::piped(),
            Stdio::piped(),
        )
    } else {
        spawn_with(program, args, Stdio::null(), Stdio::null(), Stdio::null())
    }
}

fn spawn_with(
    program: &Path,
    args: &[OsString],
    stdin: Stdio,
    stdout: Stdio,
    stderr: Stdio,
) -> Result<GuardedChild, MediaError> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(stdin)
        .stdout(stdout)
        .stderr(stderr);
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);

    // Create the job before spawning so a failure here cannot leak a child.
    #[cfg(windows)]
    let job = JobObject::new_kill_on_close()?;

    let child = command.spawn().map_err(|source| MediaError::Spawn {
        program: program.display().to_string(),
        source,
    })?;

    #[cfg(windows)]
    let child = {
        let mut child = child;
        // `Child::as_raw_handle` borrows the live process handle owned by
        // `child`; AssignProcessToJobObject does not take ownership of it.
        let process = windows::Win32::Foundation::HANDLE(child.as_raw_handle());
        if let Err(err) = job.assign_handle(process) {
            // Never leave an unguarded child behind if assignment fails.
            let _ = child.kill();
            let _ = child.wait();
            return Err(err);
        }
        child
    };

    Ok(GuardedChild {
        child,
        #[cfg(windows)]
        job,
    })
}

/// Runs `program` to completion with null stdin and captured stdout/stderr.
///
/// The child is guarded like [`spawn_guarded`]; pipes are drained on reader
/// threads so a chatty child can never deadlock on a full pipe. On timeout the
/// job is killed and reaped, and [`MediaError::Timeout`] is returned.
pub fn run_capture(
    program: &Path,
    args: &[OsString],
    timeout: Duration,
) -> Result<Output, MediaError> {
    let started = Instant::now();
    let mut guard = spawn_with(program, args, Stdio::null(), Stdio::piped(), Stdio::piped())?;

    let stdout = guard
        .take_stdout()
        .ok_or_else(|| MediaError::Io(io::Error::other("stdout pipe was not created for child")))?;
    let stderr = guard
        .take_stderr()
        .ok_or_else(|| MediaError::Io(io::Error::other("stderr pipe was not created for child")))?;
    let stdout_reader = thread::spawn(move || read_all(stdout));
    let stderr_reader = thread::spawn(move || read_all(stderr));

    let status = loop {
        match guard.try_wait()? {
            Some(status) => break status,
            None => {
                let elapsed = started.elapsed();
                if elapsed >= timeout {
                    let _ = guard.kill();
                    let _ = guard.wait();
                    let _ = stdout_reader.join();
                    let _ = stderr_reader.join();
                    return Err(MediaError::Timeout {
                        what: program_name(program),
                        ms: u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX),
                    });
                }
                thread::sleep(POLL_INTERVAL.min(timeout.saturating_sub(elapsed)));
            }
        }
    };

    // The child exited; its pipe ends are closed, so the readers finish.
    let stdout = stdout_reader.join().unwrap_or_default();
    let stderr = stderr_reader.join().unwrap_or_default();
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

fn read_all(mut reader: impl Read) -> Vec<u8> {
    let mut buffer = Vec::new();
    let _ = reader.read_to_end(&mut buffer);
    buffer
}

fn program_name(program: &Path) -> String {
    program
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| program.display().to_string())
}

/// Lossily decodes the last at most [`STDERR_TAIL_BYTES`] of `bytes`, trimmed.
///
/// The returned `String` is also at most [`STDERR_TAIL_BYTES`] bytes even when
/// lossy decoding replaces invalid sequences with multi-byte characters.
pub(crate) fn stderr_tail(bytes: &[u8]) -> String {
    let start = bytes.len().saturating_sub(STDERR_TAIL_BYTES);
    let mut text = String::from_utf8_lossy(&bytes[start..]).into_owned();
    if text.len() > STDERR_TAIL_BYTES {
        let mut cut = text.len() - STDERR_TAIL_BYTES;
        while !text.is_char_boundary(cut) {
            cut += 1;
        }
        text = text[cut..].to_owned();
    }
    text.trim().to_string()
}
