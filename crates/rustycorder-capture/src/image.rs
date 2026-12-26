//! In-memory RGBA screenshot buffer, capture-area validation and PNG encoding.

use crate::error::CaptureError;

/// Maximum accepted width or height of a single capture, in pixels.
pub(crate) const MAX_CAPTURE_DIM: u32 = 32_768;
/// Maximum accepted number of pixels of a single capture (800 MB as RGBA8).
pub(crate) const MAX_CAPTURE_PIXELS: u64 = 200_000_000;

/// A straight (non-premultiplied) RGBA8 image, top-down rows.
///
/// Images produced by this crate always satisfy `rgba.len() == width * height * 4`
/// and have alpha forced to `255`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenImage {
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Interleaved RGBA8 pixels in row-major order.
    pub rgba: Vec<u8>,
}

/// Validates requested capture bounds before any OS resource is created.
pub(crate) fn validate_capture_area(width: u32, height: u32) -> Result<(), CaptureError> {
    if width == 0 || height == 0 {
        return Err(CaptureError::InvalidArea(format!(
            "capture size must be non-zero, got {width}x{height}"
        )));
    }
    if width > MAX_CAPTURE_DIM || height > MAX_CAPTURE_DIM {
        return Err(CaptureError::InvalidArea(format!(
            "capture size {width}x{height} exceeds the {MAX_CAPTURE_DIM} px per-side limit"
        )));
    }
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MAX_CAPTURE_PIXELS {
        return Err(CaptureError::InvalidArea(format!(
            "capture size {width}x{height} ({pixels} pixels) exceeds the {MAX_CAPTURE_PIXELS} pixel limit"
        )));
    }
    Ok(())
}

/// Encodes `image` as an RGBA8 PNG using fast compression and returns the file bytes.
///
/// # Errors
///
/// - [`CaptureError::EmptyImage`] when a dimension is zero or `rgba` is empty.
/// - [`CaptureError::Encode`] when `rgba.len()` is not `width * height * 4` or the
///   PNG encoder fails.
pub fn encode_png(image: &ScreenImage) -> Result<Vec<u8>, CaptureError> {
    if image.width == 0 || image.height == 0 || image.rgba.is_empty() {
        return Err(CaptureError::EmptyImage);
    }
    let expected = expected_rgba_len(image.width, image.height).ok_or_else(|| {
        CaptureError::Encode(format!(
            "image dimensions {}x{} overflow the pixel buffer size",
            image.width, image.height
        ))
    })?;
    if image.rgba.len() != expected {
        return Err(CaptureError::Encode(format!(
            "RGBA buffer has {} bytes, expected {expected} for {}x{}",
            image.rgba.len(),
            image.width,
            image.height
        )));
    }

    // `png` 0.18 consumes the writer in `finish()`, so encode into a borrowed `Vec<u8>`
    // and take the bytes back once the writer has been dropped.
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, image.width, image.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder
            .write_header()
            .map_err(|err| CaptureError::Encode(format!("PNG header: {err}")))?;
        writer
            .write_image_data(&image.rgba)
            .map_err(|err| CaptureError::Encode(format!("PNG data: {err}")))?;
        writer
            .finish()
            .map_err(|err| CaptureError::Encode(format!("PNG finish: {err}")))?;
    }
    Ok(bytes)
}

fn expected_rgba_len(width: u32, height: u32) -> Option<usize> {
    (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_area_validation_enforces_bounds_and_pixel_cap() {
        assert!(validate_capture_area(1920, 1080).is_ok());
        assert!(validate_capture_area(1, 1).is_ok());
        assert!(validate_capture_area(32_768, 1).is_ok());
        assert!(validate_capture_area(1, 32_768).is_ok());
        assert!(matches!(
            validate_capture_area(0, 1080),
            Err(CaptureError::InvalidArea(_))
        ));
        assert!(matches!(
            validate_capture_area(1920, 0),
            Err(CaptureError::InvalidArea(_))
        ));
        assert!(matches!(
            validate_capture_area(32_769, 1),
            Err(CaptureError::InvalidArea(_))
        ));
        assert!(matches!(
            validate_capture_area(1, 32_769),
            Err(CaptureError::InvalidArea(_))
        ));
        // Per-side limit passes but the 200M pixel cap rejects 32768^2.
        assert!(matches!(
            validate_capture_area(32_768, 32_768),
            Err(CaptureError::InvalidArea(_))
        ));
        // Exact cap boundary: 20_000 * 10_000 == 200_000_000 is allowed.
        assert!(validate_capture_area(20_000, 10_000).is_ok());
        assert!(matches!(
            validate_capture_area(20_001, 10_000),
            Err(CaptureError::InvalidArea(_))
        ));
    }

    #[test]
    fn png_contains_signature_ihdr_and_image_bytes() {
        let image = ScreenImage {
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 255, 0, 255],
        };
        let png = encode_png(&image).expect("encode 2x1 PNG");
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(&png[16..20], &2u32.to_be_bytes());
        assert_eq!(&png[20..24], &1u32.to_be_bytes());
        // 8-bit depth, RGBA colour type.
        assert_eq!(png[24], 8);
        assert_eq!(png[25], 6);
    }
}
