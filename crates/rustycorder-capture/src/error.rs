//! Error type shared by every capture primitive.

/// Errors returned by the capture layer.
///
/// User and environment failures are always values; the capture functions never
/// panic on bad geometry, missing devices or OS errors.
#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    /// A Win32, DXGI or GDI call failed.
    #[error("windows error: {0}")]
    Windows(String),
    /// I/O failure.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    /// A monitor id did not match any attached display.
    #[error("no such monitor: {0}")]
    NoSuchMonitor(String),
    /// An audio endpoint id did not match any active capture device.
    #[error("no such audio device: {0}")]
    NoSuchDevice(String),
    /// The requested capture area is empty, too large or over the pixel cap.
    #[error("invalid capture area: {0}")]
    InvalidArea(String),
    /// The image has zero dimensions or holds no pixel bytes.
    #[error("image is empty")]
    EmptyImage,
    /// PNG encoding failed or the pixel buffer does not match the dimensions.
    #[error("encode error: {0}")]
    Encode(String),
    /// WASAPI device setup or stream start-up failed.
    #[error("audio error: {0}")]
    Audio(String),
    /// The operation is not available on this platform.
    #[error("unsupported: {0}")]
    Unsupported(String),
}
