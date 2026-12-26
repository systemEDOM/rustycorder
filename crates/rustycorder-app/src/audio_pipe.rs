//! Audio capture → named-pipe writers feeding FFmpeg raw PCM inputs.
//!
//! One pipe per source (`\\.\pipe\rustycorder-<session>-<mic|system>`). The supervisor creates
//! the listener **before** spawning FFmpeg (FFmpeg opens the pipe as a client input
//! `-f f32le -ar 48000 -ac 2 -i \\.\pipe\<name>`), spawns FFmpeg, then waits for the writer to
//! confirm it accepted the connection and opened the WASAPI stream (`wait_connected`). Any
//! failure is reported as an error value so the supervisor can fail cleanly instead of recording
//! a broken stream. On successful connection the capture thread writes interleaved stereo f32 LE
//! bytes straight into the pipe inside the WASAPI callback; stopping the handle joins both the
//! capture and writer threads and closes the stream (FFmpeg sees EOF).

use std::io::{self, Write};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use interprocess::os::windows::named_pipe::{PipeListenerOptions, PipeMode, pipe_mode};
use rustycorder_capture::{AudioCapture, spawn_microphone, spawn_system_audio};

use crate::error::AppError;

/// Prefix for every audio pipe created by Rustycorder.
pub const PIPE_PREFIX: &str = "rustycorder";

/// Result sent from the pipe writer thread: capture connected, or a failure reason.
type ConnectedResult = Result<(), String>;

/// Which audio source a pipe carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioSource {
    /// Microphone: `None` = system default capture device, `Some(id)` = specific endpoint id.
    Mic(Option<String>),
    /// System audio: WASAPI loopback of the default render device.
    System,
}

impl AudioSource {
    /// Short tag used in the pipe name and logs.
    pub fn tag(&self) -> &'static str {
        match self {
            Self::Mic(_) => "mic",
            Self::System => "system",
        }
    }

    /// Full named-pipe path for a session. Session ids are UUIDs (hex + hyphens only).
    pub fn pipe_path(&self, session_id: &str) -> String {
        format!(r"\\.\pipe\{PIPE_PREFIX}-{session_id}-{}", self.tag())
    }
}

/// Simple blocking stop latch (flag + condvar) so the writer thread waits without polling.
#[derive(Debug, Default)]
struct StopSignal {
    stopped: Mutex<bool>,
    cv: Condvar,
}

impl StopSignal {
    fn signal(&self) {
        let mut guard = self.stopped.lock().unwrap_or_else(|p| p.into_inner());
        *guard = true;
        self.cv.notify_all();
    }

    fn is_signalled(&self) -> bool {
        *self.stopped.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Blocks up to `timeout` (or until signalled); returns true when signalled.
    fn wait_timeout(&self, timeout: Duration) -> bool {
        let guard = self.stopped.lock().unwrap_or_else(|p| p.into_inner());
        if *guard {
            return true;
        }
        let (guard, _) = self
            .cv
            .wait_timeout(guard, timeout)
            .unwrap_or_else(|p| p.into_inner());
        *guard
    }
}

/// Live audio pipe: owns the writer thread and the connection handshake.
pub struct AudioPipe {
    pipe_path: String,
    stop: Arc<StopSignal>,
    connected: Receiver<Result<(), String>>,
    join: Option<JoinHandle<()>>,
}

impl AudioPipe {
    /// Creates the named-pipe listener and starts the writer thread. Must be called **before**
    /// spawning FFmpeg. The returned handle must be polled with [`AudioPipe::wait_connected`]
    /// once FFmpeg is running.
    pub fn start(session_id: &str, source: AudioSource) -> Result<Self, AppError> {
        let pipe_path = source.pipe_path(session_id);
        let listener = PipeListenerOptions::new()
            .path(pipe_path.as_str())
            .mode(PipeMode::Bytes)
            .create_send_only::<pipe_mode::Bytes>()
            .map_err(|e| AppError::InvalidInput(format!("audio pipe {pipe_path}: {e}")))?;
        let stop = Arc::new(StopSignal::default());
        let (tx, rx): (SyncSender<ConnectedResult>, Receiver<ConnectedResult>) =
            mpsc::sync_channel(1);
        let thread_stop = Arc::clone(&stop);
        let join = thread::Builder::new()
            .name(format!("audio-pipe-{}", source.tag()))
            .spawn(move || writer_thread(listener, source, thread_stop, tx))
            .map_err(|e| AppError::Io(io::Error::other(format!("spawn audio pipe thread: {e}"))))?;
        Ok(Self {
            pipe_path,
            stop,
            connected: rx,
            join: Some(join),
        })
    }

    /// Named-pipe path passed to FFmpeg (`-i <path>`).
    pub fn pipe_path(&self) -> &str {
        &self.pipe_path
    }

    /// Waits until the writer thread accepted FFmpeg's connection **and** started WASAPI capture.
    /// Returns the failure reason (device missing/busy, pipe never connected, …) as a value.
    pub fn wait_connected(&self, timeout: Duration) -> Result<(), String> {
        match self.connected.recv_timeout(timeout) {
            Ok(result) => result,
            Err(_) => Err("audio pipe did not report a connection state".to_string()),
        }
    }

    /// Waits for the connection handshake while `alive` keeps returning true (e.g. the FFmpeg
    /// child is still running). Returns an error if `alive` turns false, the deadline passes, or
    /// the writer thread stopped without a result. Never blocks longer than ~`timeout`.
    pub fn wait_connected_or(
        &self,
        timeout: Duration,
        mut alive: impl FnMut() -> bool,
    ) -> Result<(), String> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            match self.connected.try_recv() {
                Ok(result) => return result,
                Err(mpsc::TryRecvError::Disconnected) => {
                    return Err("audio pipe thread stopped unexpectedly".to_string());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
            if !alive() {
                return Err("FFmpeg exited before opening the audio pipe".to_string());
            }
            if std::time::Instant::now() >= deadline {
                return Err("timed out waiting for the audio pipe connection".to_string());
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Signals the writer to stop and waits for it (stops WASAPI capture, joins, closes the pipe).
    pub fn stop(mut self) {
        self.signal_stop();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }

    fn signal_stop(&self) {
        self.stop.signal();
    }
}

impl Drop for AudioPipe {
    fn drop(&mut self) {
        self.signal_stop();
        if let Some(join) = self.join.take() {
            // Joining in Drop is bounded: capture stop waits at most one WASAPI event timeout.
            let _ = join.join();
        }
    }
}

fn writer_thread(
    listener: interprocess::os::windows::named_pipe::PipeListener<
        pipe_mode::None,
        pipe_mode::Bytes,
    >,
    source: AudioSource,
    stop: Arc<StopSignal>,
    connected: SyncSender<Result<(), String>>,
) {
    if let Err(e) = listener.set_nonblocking(true) {
        let _ = connected.send(Err(format!("pipe nonblocking: {e}")));
        return;
    }
    // Wait for FFmpeg to open the pipe as a client; bail out promptly when stopped.
    let stream = loop {
        if stop.is_signalled() {
            let _ = connected.send(Err("audio pipe stopped before FFmpeg connected".to_string()));
            return;
        }
        match listener.accept() {
            Ok(stream) => break stream,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                let _ = stop.wait_timeout(Duration::from_millis(5));
            }
            Err(e) => {
                let _ = connected.send(Err(format!("accept audio pipe: {e}")));
                return;
            }
        }
    };

    let capture_result = start_capture(source, stream, Arc::clone(&stop));
    let capture: AudioCapture = match capture_result {
        Ok(capture) => {
            let _ = connected.send(Ok(()));
            capture
        }
        Err(reason) => {
            let _ = connected.send(Err(reason));
            return;
        }
    };

    // Wait for the supervisor to request stop; the capture thread streams meanwhile.
    while !stop.wait_timeout(Duration::from_millis(500)) {}
    capture.stop();
}

/// Starts WASAPI capture whose sink streams little-endian f32 stereo bytes into the pipe.
fn start_capture(
    source: AudioSource,
    mut stream: interprocess::os::windows::named_pipe::PipeStream<
        pipe_mode::None,
        pipe_mode::Bytes,
    >,
    stop: Arc<StopSignal>,
) -> Result<AudioCapture, String> {
    let mut bytes: Vec<u8> = Vec::with_capacity(4096 * 8);
    let sink = move |samples: &[f32]| {
        if stop.is_signalled() {
            return;
        }
        bytes.clear();
        for sample in samples {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        if stream.write_all(&bytes).is_err() {
            // FFmpeg closed the pipe (sealed/killed): stop capturing on the next check.
            stop.signal();
        }
    };
    match source {
        AudioSource::Mic(device_id) => spawn_microphone(device_id.as_deref(), Box::new(sink))
            .map_err(|e| format!("microphone capture: {e}")),
        AudioSource::System => {
            spawn_system_audio(Box::new(sink)).map_err(|e| format!("system audio capture: {e}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::AudioSource;

    #[test]
    fn pipe_paths_are_session_scoped_and_tagged() {
        let session = "0193f0c2-7a1e-7c3a-9b1e-2f5a6c7d8e90";
        assert_eq!(
            AudioSource::Mic(None).pipe_path(session),
            format!(r"\\.\pipe\rustycorder-{session}-mic")
        );
        assert_eq!(
            AudioSource::Mic(Some("dev-1".into())).pipe_path(session),
            format!(r"\\.\pipe\rustycorder-{session}-mic")
        );
        assert_eq!(
            AudioSource::System.pipe_path(session),
            format!(r"\\.\pipe\rustycorder-{session}-system")
        );
        assert_eq!(AudioSource::Mic(None).tag(), "mic");
        assert_eq!(AudioSource::System.tag(), "system");
    }
}
