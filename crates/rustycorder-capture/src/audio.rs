//! WASAPI audio capture: device listing, microphone capture and system-audio loopback.
//!
//! Every stream is shared-mode, event-driven and converted by the Windows audio engine
//! (`AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM`) to interleaved stereo `f32` at 48 kHz — the
//! format FFmpeg expects on our PCM pipes. The only `unsafe` in this crate lives under
//! `src/win/`; this module is safe Rust on top of the `wasapi` crate.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use serde::{Deserialize, Serialize};

use crate::error::CaptureError;

/// Callback receiving interleaved stereo `f32` samples (L, R, L, R, ...) at 48 kHz.
///
/// Invoked on the dedicated audio worker thread; keep it short and non-blocking.
pub type AudioSink = Box<dyn FnMut(&[f32]) + Send>;

/// An active WASAPI audio endpoint (microphone / capture device).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioDevice {
    /// WASAPI endpoint id (`{0.0.1.00000000}.{...}`); pass it to [`spawn_microphone`].
    pub id: String,
    /// Friendly name for the UI (for example `Microphone (Realtek(R) Audio)`).
    pub name: String,
    /// True for the current default capture device (console role).
    pub is_default: bool,
}

/// Handle to a running audio capture worker thread.
///
/// Dropping the handle stops the stream and joins the worker, so audio capture cannot
/// outlive its handle. If the endpoint fails mid-stream the worker ends on its own and
/// [`AudioCapture::is_running`] becomes `false`.
pub struct AudioCapture {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl AudioCapture {
    /// Asks the worker to stop, waits for it to finish and releases the audio stream.
    ///
    /// Blocks for at most roughly one ~100 ms event-wait slice.
    pub fn stop(mut self) {
        self.stop_and_join();
    }

    /// Returns `true` while the worker thread is still running.
    pub fn is_running(&self) -> bool {
        self.handle
            .as_ref()
            .is_some_and(|handle| !handle.is_finished())
    }

    fn stop_and_join(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            // A panicking sink unwinds the worker; `stop()` still returns cleanly.
            let _ = handle.join();
        }
    }
}

impl Drop for AudioCapture {
    fn drop(&mut self) {
        self.stop_and_join();
    }
}

/// Lists active capture (microphone) endpoints, flagging the current default.
///
/// Initializes COM in the multithreaded apartment on the calling thread, so call it
/// from a worker thread, never from the UI thread.
pub fn list_microphones() -> Result<Vec<AudioDevice>, CaptureError> {
    #[cfg(windows)]
    {
        imp::list_microphones()
    }
    #[cfg(not(windows))]
    {
        Err(CaptureError::Unsupported("windows only".to_owned()))
    }
}

/// Starts capturing from a microphone into a 48 kHz stereo `f32` callback.
///
/// `device_id = None` opens the default capture device; `Some(id)` selects an endpoint
/// listed by [`list_microphones`] (an unknown id returns [`CaptureError::NoSuchDevice`]).
/// The call returns once the stream is running, or with an error if it could not start.
/// `sink` is called on the dedicated capture thread with interleaved L/R samples; it must
/// not block for long, and a panic in it unwinds the capture thread.
pub fn spawn_microphone(
    device_id: Option<&str>,
    sink: AudioSink,
) -> Result<AudioCapture, CaptureError> {
    #[cfg(windows)]
    {
        imp::spawn(imp::Source::Microphone(device_id.map(str::to_owned)), sink)
    }
    #[cfg(not(windows))]
    {
        let _ = (device_id, sink);
        Err(CaptureError::Unsupported("windows only".to_owned()))
    }
}

/// Starts capturing system audio (WASAPI loopback) of the default playback device.
///
/// Same format and callback rules as [`spawn_microphone`]: 48 kHz stereo `f32` on the
/// capture thread. Loopback of a silent device yields zero-filled packets on most drivers
/// and pauses between packets on others; the callback simply receives what the engine
/// produces.
pub fn spawn_system_audio(sink: AudioSink) -> Result<AudioCapture, CaptureError> {
    #[cfg(windows)]
    {
        imp::spawn(imp::Source::SystemLoopback, sink)
    }
    #[cfg(not(windows))]
    {
        let _ = sink;
        Err(CaptureError::Unsupported("windows only".to_owned()))
    }
}

#[cfg(windows)]
mod imp {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{self, SyncSender};
    use std::thread;

    use wasapi::{
        AudioCaptureClient, AudioClient, Device, DeviceEnumerator, DeviceState, Direction, Handle,
        SampleType, StreamMode, WasapiError, WaveFormat, initialize_mta,
    };

    use super::{AudioCapture, AudioDevice, AudioSink};
    use crate::error::CaptureError;

    /// Stream format requested from the audio engine for every source.
    const SAMPLE_RATE_HZ: usize = 48_000;
    const CHANNELS: usize = 2;
    const BITS_PER_SAMPLE: usize = 32;
    /// Event wait slice: bounds `stop()` latency even when the device stays silent.
    const WAIT_TIMEOUT_MS: u32 = 100;

    pub(super) enum Source {
        Microphone(Option<String>),
        SystemLoopback,
    }

    /// Why stream start-up failed; sent from the worker thread to `spawn`.
    enum StartError {
        NoSuchDevice(String),
        Audio(String),
    }

    impl From<StartError> for CaptureError {
        fn from(err: StartError) -> Self {
            match err {
                StartError::NoSuchDevice(id) => CaptureError::NoSuchDevice(id),
                StartError::Audio(msg) => CaptureError::Audio(msg),
            }
        }
    }

    fn audio_err(context: &str, err: impl std::fmt::Display) -> StartError {
        StartError::Audio(format!("{context}: {err}"))
    }

    pub(super) fn list_microphones() -> Result<Vec<AudioDevice>, CaptureError> {
        // COM is per thread and the wasapi crate never initializes it. S_FALSE (already
        // initialized) and failure are both non-fatal here: a real COM failure surfaces
        // as an error from DeviceEnumerator::new below.
        let _ = initialize_mta();
        let enumerator = DeviceEnumerator::new()
            .map_err(|err| CaptureError::Audio(format!("audio device enumerator: {err}")))?;
        let collection = enumerator
            .get_device_collection(Direction::Capture)
            .map_err(|err| CaptureError::Audio(format!("enumerate capture devices: {err}")))?;
        let count = collection
            .get_nbr_devices()
            .map_err(|err| CaptureError::Audio(format!("capture device count: {err}")))?;
        // A machine without a default endpoint is not an enumeration failure.
        let default_id = enumerator
            .get_default_device(Direction::Capture)
            .ok()
            .and_then(|device| device.get_id().ok());

        let mut devices = Vec::with_capacity(count as usize);
        for index in 0..count {
            let device = collection
                .get_device_at_index(index)
                .map_err(|err| CaptureError::Audio(format!("capture device {index}: {err}")))?;
            // The collection already lists active endpoints; re-check in case the device
            // was removed or disabled between enumeration and the property reads.
            match device.get_state() {
                Ok(DeviceState::Active) => {}
                Ok(_) => continue,
                Err(err) => {
                    return Err(CaptureError::Audio(format!(
                        "capture device {index} state: {err}"
                    )));
                }
            }
            let id = device
                .get_id()
                .map_err(|err| CaptureError::Audio(format!("capture device {index} id: {err}")))?;
            let name = device.get_friendlyname().unwrap_or_else(|_| id.clone());
            let is_default = default_id.as_deref() == Some(id.as_str());
            devices.push(AudioDevice {
                id,
                name,
                is_default,
            });
        }
        Ok(devices)
    }

    pub(super) fn spawn(source: Source, sink: AudioSink) -> Result<AudioCapture, CaptureError> {
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), StartError>>(1);

        let handle = thread::Builder::new()
            .name("rustycorder-audio".to_owned())
            .spawn(move || worker(source, sink, worker_stop, ready_tx))
            .map_err(|err| CaptureError::Audio(format!("spawn audio thread: {err}")))?;

        // Start-up handshake: never hand out a silently dead capture.
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(AudioCapture {
                stop,
                handle: Some(handle),
            }),
            Ok(Err(err)) => {
                // The worker reports the error and returns; reap it before returning.
                let _ = handle.join();
                Err(err.into())
            }
            Err(_) => {
                let _ = handle.join();
                Err(CaptureError::Audio(
                    "audio capture thread exited during start-up".to_owned(),
                ))
            }
        }
    }

    fn worker(
        source: Source,
        mut sink: AudioSink,
        stop: Arc<AtomicBool>,
        ready: SyncSender<Result<(), StartError>>,
    ) {
        // COM is per thread; MTA is required for WASAPI. S_FALSE means COM was already
        // initialized on this thread and is fine; a real failure surfaces on enumeration.
        let _ = initialize_mta();

        let mut session = match open_session(source) {
            Ok(session) => session,
            Err(err) => {
                let _ = ready.send(Err(err));
                return;
            }
        };
        if let Err(err) = session.client.start_stream() {
            let _ = ready.send(Err(audio_err("start audio stream", err)));
            return;
        }
        // Signal the caller only after the stream is live so a returned handle is running.
        if ready.send(Ok(())).is_err() {
            // Caller disappeared during start-up; shut the stream down cleanly.
            let _ = session.client.stop_stream();
            return;
        }

        while !stop.load(Ordering::Acquire) {
            // A wait timeout is normal (loopback can stay silent) and a device error is not
            // fatal by itself: always drain so a missed event never loses queued packets.
            let _ = session.event.wait_for_event(WAIT_TIMEOUT_MS);
            if stop.load(Ordering::Acquire) {
                break;
            }
            if session.drain(&mut *sink).is_err() {
                // There is no error channel after start-up; ending the loop makes
                // `is_running()` false so the supervisor can react and reopen the device.
                break;
            }
        }
        let _ = session.client.stop_stream();
    }

    /// Owns the started audio client and the preallocated packet buffers.
    struct Session {
        client: AudioClient,
        event: Handle,
        capture: AudioCaptureClient,
        /// Raw bytes of one or more packets; `read_from_device` writes into this.
        byte_buf: Vec<u8>,
        /// Interleaved `f32` samples converted from `byte_buf`, reused every packet.
        sample_buf: Vec<f32>,
        block_align: usize,
        channels: usize,
    }

    fn open_session(source: Source) -> Result<Session, StartError> {
        let enumerator =
            DeviceEnumerator::new().map_err(|err| audio_err("audio device enumerator", err))?;
        let device: Device = match source {
            Source::Microphone(None) => enumerator
                .get_default_device(Direction::Capture)
                .map_err(|err| audio_err("default microphone", err))?,
            Source::Microphone(Some(id)) => {
                find_capture_device(&enumerator, &id)?.ok_or(StartError::NoSuchDevice(id))?
            }
            Source::SystemLoopback => enumerator
                .get_default_device(Direction::Render)
                .map_err(|err| audio_err("default playback device", err))?,
        };

        let mut client = device
            .get_iaudioclient()
            .map_err(|err| audio_err("open audio client", err))?;
        // Informational only: the stream is opened in the fixed format below and the engine
        // converts from the endpoint's real mix format (autoconvert). Do not derive the
        // stream format from `get_device_format()`, which reports the endpoint format.
        let _mix_format = client.get_mixformat();
        let desired = WaveFormat::new(
            BITS_PER_SAMPLE,
            BITS_PER_SAMPLE,
            SampleType::Float,
            SAMPLE_RATE_HZ,
            CHANNELS,
            None,
        );
        let (default_period_hns, _min_period_hns) = client
            .get_device_period()
            .map_err(|err| audio_err("audio device period", err))?;
        let mode = StreamMode::EventsShared {
            autoconvert: true,
            buffer_duration_hns: default_period_hns,
        };
        // Direction::Capture for microphones AND render-device loopback: wasapi adds
        // AUDCLNT_STREAMFLAGS_LOOPBACK when the client direction differs from the
        // endpoint's direction (render), which is how loopback is requested in 0.28.
        client
            .initialize_client(&desired, Direction::Capture, mode, None)
            .map_err(|err| audio_err("initialize audio stream", err))?;
        let event = client
            .set_get_eventhandle()
            .map_err(|err| audio_err("audio event handle", err))?;
        let buffer_frames = client
            .get_buffer_size()
            .map_err(|err| audio_err("audio buffer size", err))?;
        let capture = client
            .get_audiocaptureclient()
            .map_err(|err| audio_err("audio capture client", err))?;

        let block_align = desired.get_blockalign() as usize;
        let channels = usize::from(desired.get_nchannels());
        if channels != CHANNELS || block_align != CHANNELS * std::mem::size_of::<f32>() {
            return Err(StartError::Audio(format!(
                "unexpected stream format: {channels} channels, {block_align} bytes/frame \
                 (expected {CHANNELS} x f32)"
            )));
        }
        // 2x slack like the verified spike: `read_from_device` needs at least one full
        // device buffer per call and a packet can span the whole buffer.
        let max_frames = buffer_frames as usize * 2;
        Ok(Session {
            client,
            event,
            capture,
            byte_buf: vec![0u8; max_frames * block_align],
            sample_buf: vec![0f32; max_frames * channels],
            block_align,
            channels,
        })
    }

    fn find_capture_device(
        enumerator: &DeviceEnumerator,
        wanted: &str,
    ) -> Result<Option<Device>, StartError> {
        let collection = enumerator
            .get_device_collection(Direction::Capture)
            .map_err(|err| audio_err("enumerate capture devices", err))?;
        let count = collection
            .get_nbr_devices()
            .map_err(|err| audio_err("capture device count", err))?;
        for index in 0..count {
            let device = collection
                .get_device_at_index(index)
                .map_err(|err| audio_err("capture device", err))?;
            // Skip endpoints whose id cannot be read; the requested id simply won't match.
            if let Ok(id) = device.get_id()
                && id == wanted
            {
                return Ok(Some(device));
            }
        }
        Ok(None)
    }

    impl Session {
        /// Drains every queued packet and forwards converted samples to `sink`.
        ///
        /// Steady state allocates nothing: both buffers are reused for every packet.
        fn drain(&mut self, sink: &mut (dyn FnMut(&[f32]) + Send)) -> Result<(), WasapiError> {
            loop {
                let packet_frames = match self.capture.get_next_packet_size()? {
                    Some(frames) if frames > 0 => frames as usize,
                    _ => break,
                };
                let needed_bytes = packet_frames * self.block_align;
                if needed_bytes > self.byte_buf.len() {
                    // Rare: a packet larger than 2x the device buffer. Grow once; steady
                    // state never reaches this branch.
                    self.byte_buf.resize(needed_bytes, 0);
                    self.sample_buf.resize(packet_frames * self.channels, 0.0);
                }
                // `read_from_device` fills at most `byte_buf.len() / block_align` frames and
                // returns the number of frames it wrote (bytes = frames * block_align).
                let (frames_read, _info) = self.capture.read_from_device(&mut self.byte_buf)?;
                let frames = frames_read as usize;
                if frames == 0 {
                    break;
                }
                let sample_count = frames * self.channels;
                let byte_count = frames * self.block_align;
                if sample_count > self.sample_buf.len() {
                    self.sample_buf.resize(sample_count, 0.0);
                }
                // Negotiated format is little-endian 32-bit float, interleaved L/R: each
                // sample occupies 4 bytes, each frame `channels` samples.
                for (sample, raw) in self.sample_buf[..sample_count]
                    .iter_mut()
                    .zip(self.byte_buf[..byte_count].as_chunks::<4>().0)
                {
                    *sample = f32::from_le_bytes(*raw);
                }
                sink(&self.sample_buf[..sample_count]);
            }
            Ok(())
        }
    }
}
