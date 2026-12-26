//! Pure tests for the capture crate: PNG encoding, serde and error traits. No hardware.

use rustycorder_capture::{AudioCapture, AudioDevice, CaptureError, ScreenImage, encode_png};

fn sample_3x2() -> ScreenImage {
    ScreenImage {
        width: 3,
        height: 2,
        rgba: vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, // row 0: red, green, blue
            255, 255, 0, 255, 0, 255, 255, 255, 255, 0, 255,
            255, // row 1: yellow, cyan, magenta
        ],
    }
}

#[test]
fn encodes_3x2_rgba_png_with_signature_and_ihdr_dimensions() {
    let image = sample_3x2();
    let png = encode_png(&image).expect("encode 3x2 PNG");

    assert_eq!(
        &png[..8],
        &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
        "PNG signature"
    );
    assert_eq!(&png[12..16], b"IHDR", "first chunk must be IHDR");
    let width = u32::from_be_bytes([png[16], png[17], png[18], png[19]]);
    let height = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
    assert_eq!((width, height), (3, 2), "IHDR width/height big-endian");
    assert_eq!(png[24], 8, "bit depth must be 8");
    assert_eq!(png[25], 6, "colour type must be RGBA (6)");
    assert!(
        png.len() > 33,
        "PNG must contain encoded image data and IEND"
    );
    assert_eq!(&png[png.len() - 8..png.len() - 4], b"IEND");
}

#[test]
fn rejects_empty_and_mismatched_images() {
    let zero_width = ScreenImage {
        width: 0,
        height: 2,
        rgba: vec![0; 8],
    };
    assert!(matches!(
        encode_png(&zero_width),
        Err(CaptureError::EmptyImage)
    ));

    let zero_height = ScreenImage {
        width: 2,
        height: 0,
        rgba: vec![0; 8],
    };
    assert!(matches!(
        encode_png(&zero_height),
        Err(CaptureError::EmptyImage)
    ));

    let no_bytes = ScreenImage {
        width: 3,
        height: 2,
        rgba: Vec::new(),
    };
    assert!(matches!(
        encode_png(&no_bytes),
        Err(CaptureError::EmptyImage)
    ));

    let too_short = ScreenImage {
        width: 3,
        height: 2,
        rgba: vec![0; 23],
    };
    assert!(matches!(
        encode_png(&too_short),
        Err(CaptureError::Encode(_))
    ));

    let too_long = ScreenImage {
        width: 3,
        height: 2,
        rgba: vec![0; 25],
    };
    assert!(matches!(
        encode_png(&too_long),
        Err(CaptureError::Encode(_))
    ));
}

#[test]
fn audio_device_serde_round_trip() {
    let device = AudioDevice {
        id: "{0.0.1.00000000}.{d47eb25a-9588-4dc3-9842-932c867874ec}".to_owned(),
        name: "Microphone (Realtek(R) Audio)".to_owned(),
        is_default: true,
    };
    let json = serde_json::to_string(&device).expect("serialize AudioDevice");
    assert!(json.contains("\"is_default\":true"), "json: {json}");
    let parsed: AudioDevice = serde_json::from_str(&json).expect("deserialize AudioDevice");
    assert_eq!(parsed, device);

    let external: AudioDevice =
        serde_json::from_str(r#"{"id":"mic-1","name":"USB Mic","is_default":false}"#)
            .expect("deserialize external JSON");
    assert_eq!(external.id, "mic-1");
    assert_eq!(external.name, "USB Mic");
    assert!(!external.is_default);
}

#[test]
fn public_types_have_expected_thread_traits() {
    fn assert_send_sync<T: Send + Sync>() {}
    fn assert_send<T: Send>() {}
    assert_send_sync::<CaptureError>();
    assert_send_sync::<AudioDevice>();
    assert_send_sync::<ScreenImage>();
    assert_send::<AudioCapture>();
}

#[test]
fn errors_display_their_context() {
    let unsupported = CaptureError::Unsupported("windows only".to_owned());
    assert!(unsupported.to_string().contains("windows only"));

    let io = CaptureError::Io(std::io::Error::other("disk full"));
    assert!(io.to_string().contains("disk full"));

    let missing = CaptureError::NoSuchDevice("mic-42".to_owned());
    assert!(missing.to_string().contains("mic-42"));

    let area = CaptureError::InvalidArea("0x10".to_owned());
    assert!(area.to_string().contains("0x10"));
}
