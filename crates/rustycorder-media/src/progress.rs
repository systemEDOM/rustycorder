//! Incremental parser for FFmpeg's `-progress pipe:1` output.
//!
//! FFmpeg emits blocks of `key=value` lines terminated by
//! `progress=continue` or `progress=end`. The parser accepts arbitrary chunk
//! boundaries (a line may be split across chunks), ignores unknown keys,
//! tolerates `N/A` values and returns one [`ProgressState`] per completed
//! block.

/// One parsed progress block from `-progress pipe:1`.
///
/// Values mirror FFmpeg's keys: `frame`, `fps`, `out_time_us`, `drop_frames`,
/// `dup_frames`, `speed`, `total_size` and `progress` (`done`). Fields that
/// FFmpeg reported as `N/A` (or omitted) keep their default (`0`, or `None` for
/// `speed`). `out_time_us` may be negative in the first block of a run (FFmpeg
/// reports an initial offset); callers clamp for display.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProgressState {
    /// Number of encoded frames (`frame=`).
    pub frame: u64,
    /// Encoding speed in frames per second (`fps=`).
    pub fps: f64,
    /// Output timestamp in microseconds (`out_time_us=`, may be negative).
    pub out_time_us: i64,
    /// Dropped frames (`drop_frames=`).
    pub drop_frames: u64,
    /// Duplicated frames (`dup_frames=`).
    pub dup_frames: u64,
    /// Encoding speed relative to realtime (`speed=1.02x`), `None` for `N/A`.
    pub speed: Option<f64>,
    /// Bytes written so far (`total_size=`), `0` when `N/A`.
    pub total_size: u64,
    /// `true` when this block ended with `progress=end`.
    pub done: bool,
}

/// Stateful, incremental `-progress pipe:1` parser.
///
/// Call [`ProgressParser::feed`] with each decoded stdout chunk; complete
/// blocks are returned in order. Incomplete trailing lines stay buffered until
/// the next feed.
#[derive(Debug, Default)]
pub struct ProgressParser {
    buffer: String,
    pending: ProgressState,
}

impl ProgressParser {
    /// Creates an empty parser.
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds a chunk of FFmpeg progress output and returns every block that was
    /// completed by this chunk.
    pub fn feed(&mut self, chunk: &str) -> Vec<ProgressState> {
        let mut states = Vec::new();
        // Move the partial-line buffer out so lines can borrow it while the
        // pending block is updated mutably.
        let mut buffer = std::mem::take(&mut self.buffer);
        buffer.push_str(chunk);

        let mut consumed = 0;
        while let Some(offset) = buffer[consumed..].find('\n') {
            let line_end = consumed + offset;
            process_line(&mut self.pending, &buffer[consumed..line_end], &mut states);
            consumed = line_end + 1;
        }
        if consumed > 0 {
            buffer.drain(..consumed);
        }
        self.buffer = buffer;
        states
    }
}

fn process_line(pending: &mut ProgressState, raw_line: &str, states: &mut Vec<ProgressState>) {
    let line = raw_line.trim_end_matches('\r');
    if line.is_empty() {
        return;
    }
    let Some((key, value)) = line.split_once('=') else {
        return;
    };
    let key = key.trim();
    let value = value.trim();
    match key {
        "frame" => {
            if let Ok(parsed) = value.parse::<u64>() {
                pending.frame = parsed;
            }
        }
        "fps" => {
            if let Some(parsed) = parse_finite(value) {
                pending.fps = parsed;
            }
        }
        "out_time_us" => {
            if let Ok(parsed) = value.parse::<i64>() {
                pending.out_time_us = parsed;
            }
        }
        "drop_frames" => {
            if let Ok(parsed) = value.parse::<u64>() {
                pending.drop_frames = parsed;
            }
        }
        "dup_frames" => {
            if let Ok(parsed) = value.parse::<u64>() {
                pending.dup_frames = parsed;
            }
        }
        "total_size" => {
            if let Ok(parsed) = value.parse::<u64>() {
                pending.total_size = parsed;
            }
        }
        "speed" => {
            pending.speed = parse_speed(value);
        }
        "progress" => {
            let done = match value {
                "end" => true,
                "continue" => false,
                // Unknown progress values are malformed lines; ignore them
                // instead of emitting a half-understood block.
                _ => return,
            };
            // Take the accumulated block (resetting to defaults) so missing or
            // N/A fields in the next block cannot inherit stale values.
            let mut state = std::mem::take(pending);
            state.done = done;
            states.push(state);
        }
        // Unknown keys (bitrate, out_time_ms, out_time, stream_*_q, ...) are
        // intentionally ignored.
        _ => {}
    }
}

fn parse_finite(raw: &str) -> Option<f64> {
    let value = raw.trim().parse::<f64>().ok()?;
    value.is_finite().then_some(value)
}

fn parse_speed(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    let without_x = trimmed
        .strip_suffix('x')
        .or_else(|| trimmed.strip_suffix('X'))
        .unwrap_or(trimmed)
        .trim();
    parse_finite(without_x)
}
