//! One live FFmpeg recording segment: guarded child process, audio pipes, progress and stderr
//! reader threads, and the clean-stop (`q`) sealing protocol.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStderr, ChildStdin, ChildStdout};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rustycorder_media::{
    Encoder, FfmpegTools, GuardedChild, ProgressParser, ProgressState, SegmentSource, SegmentSpec,
    run_probe, segment_args, spawn_guarded,
};

use crate::audio_pipe::{AudioPipe, AudioSource};
use crate::journal::JournalSegment;
use crate::journal::is_safe_file_name;
use crate::library::segment_file_name;
use crate::supervisor::StartRequest;

/// Time the supervisor waits for FFmpeg to exit after `q` before killing the Job Object.
pub(crate) const SEAL_TIMEOUT: Duration = Duration::from_secs(5);
/// Time an audio pipe may take to be accepted by FFmpeg and open its WASAPI device.
const PIPE_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Test-source media duration: long enough that the process only ends when sealed/killed.
const LAVFI_DURATION_S: f64 = 86_400.0;
/// Bytes of FFmpeg stderr kept for error messages.
const STDERR_TAIL_CAP: usize = 4096;

/// Messages from the stdout reader thread.
pub(crate) enum SegmentMsg {
    Progress(ProgressState),
    Eof,
}

/// A running FFmpeg segment plus everything needed to stop it cleanly.
pub(crate) struct LiveSegment {
    pub(crate) index: u32,
    pub(crate) file: PathBuf,
    pub(crate) stdin: Option<ChildStdin>,
    pub(crate) child: GuardedChild,
    pub(crate) progress_rx: Receiver<SegmentMsg>,
    pub(crate) stdout_thread: Option<JoinHandle<()>>,
    pub(crate) stderr_thread: Option<JoinHandle<()>>,
    pub(crate) stderr_buf: Arc<Mutex<String>>,
    pub(crate) pipes: Vec<AudioPipe>,
}

/// Spawns one segment process for `req` at `index` (1-based) inside `work_dir`.
///
/// Order matters: audio pipe listeners are created first so they exist when FFmpeg opens them;
/// the child is spawned with piped stdio inside a Job Object; then each audio pipe waits for
/// FFmpeg to connect and for WASAPI capture to start. Any failure kills the child, stops the
/// pipes and returns a human-readable reason — no partial state is left running.
pub(crate) fn spawn_segment(
    tools: &FfmpegTools,
    req: &StartRequest,
    encoder: Encoder,
    audio_sources: &[AudioSource],
    work_dir: &Path,
    index: u32,
) -> Result<LiveSegment, String> {
    let file = work_dir.join(segment_file_name(index));
    let _ = fs::remove_file(&file);

    let mut pipes: Vec<AudioPipe> = Vec::with_capacity(audio_sources.len());
    for source in audio_sources {
        match AudioPipe::start(&req.session_id, source.clone()) {
            Ok(pipe) => pipes.push(pipe),
            Err(e) => {
                for pipe in pipes {
                    pipe.stop();
                }
                return Err(format!("audio pipe setup failed: {e}"));
            }
        }
    }
    let pipe_paths: Vec<String> = pipes.iter().map(|p| p.pipe_path().to_string()).collect();

    let source = match &req.test_source {
        Some(t) => SegmentSource::Lavfi {
            width: t.width,
            height: t.height,
            fps: req.plan.fps,
            duration_s: LAVFI_DURATION_S,
            with_audio: t.with_audio,
            realtime: t.realtime,
        },
        None => SegmentSource::GfxCapture {
            monitor_idx: req.plan.monitor.display_index,
            monitor_width: req.plan.monitor.width,
            monitor_height: req.plan.monitor.height,
            region: req.plan.region,
        },
    };
    let spec = SegmentSpec {
        source,
        fps: req.plan.fps,
        cursor: req.plan.cursor,
        encoder,
        quality: req.plan.quality,
        audio_pipes: pipe_paths,
        output: file.clone(),
    };
    let args = match segment_args(&spec) {
        Ok(args) => args,
        Err(e) => {
            for pipe in pipes {
                pipe.stop();
            }
            return Err(format!("invalid recording arguments: {e}"));
        }
    };
    let mut child = match spawn_guarded(&tools.ffmpeg, &args, true) {
        Ok(child) => child,
        Err(e) => {
            for pipe in pipes {
                pipe.stop();
            }
            return Err(format!("could not start FFmpeg: {e}"));
        }
    };
    let (Some(stdin), Some(stdout), Some(stderr)) =
        (child.take_stdin(), child.take_stdout(), child.take_stderr())
    else {
        let _ = child.kill();
        let _ = child.wait_timeout(Duration::from_secs(2));
        for pipe in pipes {
            pipe.stop();
        }
        return Err("FFmpeg stdio was not piped".to_string());
    };

    let (progress_tx, progress_rx) = mpsc::channel::<SegmentMsg>();
    let stdout_thread = match thread::Builder::new()
        .name(format!("seg-progress-{index}"))
        .spawn(move || read_progress(stdout, progress_tx))
    {
        Ok(handle) => handle,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait_timeout(Duration::from_secs(2));
            for pipe in pipes {
                pipe.stop();
            }
            return Err(format!("spawn progress reader: {e}"));
        }
    };

    let stderr_buf: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let stderr_sink = Arc::clone(&stderr_buf);
    let stderr_thread = match thread::Builder::new()
        .name(format!("seg-stderr-{index}"))
        .spawn(move || read_stderr(stderr, stderr_sink))
    {
        Ok(handle) => handle,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait_timeout(Duration::from_secs(2));
            let _ = stdout_thread.join();
            for pipe in pipes {
                pipe.stop();
            }
            return Err(format!("spawn stderr reader: {e}"));
        }
    };

    // Wait until FFmpeg connected to each audio pipe and WASAPI capture started, while checking
    // that FFmpeg is still alive (a bad argv would otherwise block until the connect timeout).
    for pipe in &pipes {
        if let Err(reason) = pipe.wait_connected_or(PIPE_CONNECT_TIMEOUT, || {
            matches!(child.try_wait(), Ok(None))
        }) {
            let _ = child.kill();
            let _ = child.wait_timeout(Duration::from_secs(2));
            let _ = stdout_thread.join();
            let _ = stderr_thread.join();
            let tail = stderr_tail_of(&stderr_buf);
            for pipe in pipes {
                pipe.stop();
            }
            return Err(if tail.is_empty() {
                format!("audio device error: {reason}")
            } else {
                format!("audio device error: {reason} ({tail})")
            });
        }
    }

    Ok(LiveSegment {
        index,
        file,
        stdin: Some(stdin),
        child,
        progress_rx,
        stdout_thread: Some(stdout_thread),
        stderr_thread: Some(stderr_thread),
        stderr_buf,
        pipes,
    })
}

/// Seals a running segment: sends `q` on stdin, waits up to [`SEAL_TIMEOUT`] for a clean exit,
/// stops audio pipes, joins reader threads, validates the file and probes its duration.
pub(crate) fn seal_segment(
    tools: &FfmpegTools,
    mut live: LiveSegment,
) -> Result<JournalSegment, String> {
    if let Some(mut stdin) = live.stdin.take() {
        let _ = stdin.write_all(b"q\n");
        let _ = stdin.flush();
    }

    let deadline = Instant::now() + SEAL_TIMEOUT;
    let mut status = None;
    let mut wait_error: Option<String> = None;
    loop {
        match live.child.try_wait() {
            Ok(Some(exit)) => {
                status = Some(exit);
                break;
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(e) => {
                wait_error = Some(format!("waiting for FFmpeg: {e}"));
                break;
            }
        }
    }

    let mut timed_out = false;
    if wait_error.is_none() && status.is_none() {
        timed_out = true;
        let _ = live.child.kill();
        let _ = live.child.wait_timeout(Duration::from_secs(3));
    }

    for pipe in live.pipes.drain(..) {
        pipe.stop();
    }
    if let Some(handle) = live.stdout_thread.take() {
        let _ = handle.join();
    }
    if let Some(handle) = live.stderr_thread.take() {
        let _ = handle.join();
    }
    let tail = stderr_tail_of(&live.stderr_buf);
    let with_tail = |msg: String| {
        if tail.is_empty() {
            msg
        } else {
            format!("{msg} ({tail})")
        }
    };

    if let Some(err) = wait_error {
        return Err(with_tail(err));
    }
    if timed_out {
        return Err(with_tail("FFmpeg did not stop within 5 s".to_string()));
    }
    let Some(exit) = status else {
        return Err(with_tail("FFmpeg exit status was lost".to_string()));
    };
    if !exit.success() {
        return Err(with_tail(format!("FFmpeg exited with {exit}")));
    }

    let bytes = fs::metadata(&live.file).map(|m| m.len()).unwrap_or(0);
    if bytes == 0 {
        return Err(with_tail(format!(
            "segment file is empty after sealing: {}",
            live.file.display()
        )));
    }
    let probe = run_probe(tools, &live.file, Duration::from_secs(15))
        .map_err(|e| format!("probe sealed segment: {e}"))?;
    if probe.duration_ms <= 0 {
        return Err("sealed segment has zero duration".to_string());
    }
    let file_name = live
        .file
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    if !is_safe_file_name(&file_name) {
        return Err("sealed segment file name is invalid".to_string());
    }
    Ok(JournalSegment {
        index: live.index,
        file: file_name,
        bytes,
        duration_ms: probe.duration_ms,
    })
}

/// Kills a live segment (job + child), stops its pipes, joins reader threads and returns the
/// stderr tail. Used on failures and cancellation.
pub(crate) fn abort_live(mut live: LiveSegment) -> String {
    let _ = live.child.kill();
    let _ = live.child.wait_timeout(Duration::from_secs(3));
    for pipe in live.pipes.drain(..) {
        pipe.stop();
    }
    if let Some(handle) = live.stdout_thread.take() {
        let _ = handle.join();
    }
    if let Some(handle) = live.stderr_thread.take() {
        let _ = handle.join();
    }
    stderr_tail_of(&live.stderr_buf)
}

fn read_progress(mut stdout: ChildStdout, tx: Sender<SegmentMsg>) {
    let mut parser = ProgressParser::new();
    let mut buf = [0u8; 4096];
    loop {
        match stdout.read(&mut buf) {
            Ok(0) => {
                let _ = tx.send(SegmentMsg::Eof);
                return;
            }
            Ok(n) => {
                let chunk = String::from_utf8_lossy(&buf[..n]);
                for state in parser.feed(&chunk) {
                    if tx.send(SegmentMsg::Progress(state)).is_err() {
                        return;
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                let _ = tx.send(SegmentMsg::Eof);
                return;
            }
        }
    }
}

fn read_stderr(mut stderr: ChildStderr, sink: Arc<Mutex<String>>) {
    let mut buf = [0u8; 2048];
    loop {
        match stderr.read(&mut buf) {
            Ok(0) => return,
            Ok(n) => append_tail(&sink, &String::from_utf8_lossy(&buf[..n])),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        }
    }
}

/// Appends `text` to a bounded tail buffer, keeping at most [`STDERR_TAIL_CAP`] bytes from the end.
fn append_tail(sink: &Arc<Mutex<String>>, text: &str) {
    let mut guard = sink.lock().unwrap_or_else(|p| p.into_inner());
    guard.push_str(text);
    if guard.len() > STDERR_TAIL_CAP {
        let mut cut = guard.len() - STDERR_TAIL_CAP;
        while cut < guard.len() && !guard.is_char_boundary(cut) {
            cut += 1;
        }
        guard.drain(..cut);
    }
}

/// Current stderr tail (trimmed).
pub(crate) fn stderr_tail_of(sink: &Arc<Mutex<String>>) -> String {
    sink.lock()
        .unwrap_or_else(|p| p.into_inner())
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stderr_tail_is_bounded_and_keeps_the_end() {
        let sink = Arc::new(Mutex::new(String::new()));
        for i in 0..2000 {
            append_tail(&sink, &format!("line-{i:04} "));
        }
        let tail = stderr_tail_of(&sink);
        assert!(tail.len() <= STDERR_TAIL_CAP);
        assert!(tail.ends_with("line-1999"));
        assert!(!tail.contains("line-0000"));
    }

    #[test]
    fn stderr_tail_respects_utf8_boundaries() {
        let sink = Arc::new(Mutex::new(String::new()));
        for _ in 0..3000 {
            append_tail(&sink, "ñ");
        }
        let tail = stderr_tail_of(&sink);
        assert!(tail.len() <= STDERR_TAIL_CAP);
        assert!(tail.chars().all(|c| c == 'ñ'));
    }
}
