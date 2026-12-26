use rustycorder_core::capture::clamp_even_region;
use rustycorder_core::state::{Effect, RecordingEvent as Ev};
use rustycorder_core::{
    AudioPlan, CameraPlan, CapturePlan, Edl, EdlError, EdlSource, EncoderPreference, MonitorRef,
    NormRect, Overlay, OverlayKind, PlanError, Quality, RecordingEvent as E, RecordingState as S,
    Rect, TimeRange, Volume, is_valid_id, new_id, step,
};

fn monitor() -> MonitorRef {
    MonitorRef {
        id: r"\\.\DISPLAY1".to_string(),
        display_index: 0,
        dxgi_adapter: 0,
        dxgi_output: 0,
        name: "Pantalla 1".to_string(),
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
        primary: true,
    }
}

fn source() -> EdlSource {
    EdlSource {
        asset_id: new_id(),
        duration_ms: 60_000,
        width: 1920,
        height: 1080,
        fps: 30.0,
        audio: vec!["mic".to_string()],
        camera: None,
    }
}

#[test]
fn ids_are_valid_and_unique() {
    let a = new_id();
    let b = new_id();
    assert!(is_valid_id(&a));
    assert!(is_valid_id(&b));
    assert_ne!(a, b);
    assert!(!is_valid_id("not-an-id"));
}

#[test]
fn capture_plan_accepts_full_monitor_and_valid_region() {
    let mut plan = CapturePlan::monitor(monitor());
    assert_eq!(plan.validate(), Ok(()));
    assert_eq!(plan.effective_region(), Rect::new(0, 0, 1920, 1080));

    plan.region = Some(Rect::new(100, 50, 640, 360));
    plan.fps = 60;
    plan.audio = AudioPlan {
        mic: Some("device-1".into()),
        system: true,
    };
    plan.encoder = EncoderPreference::Nvenc;
    plan.quality = Quality::High;
    plan.camera = Some(CameraPlan {
        device_id: "cam-1".into(),
        width: 1280,
        height: 720,
        fps: 30,
    });
    assert_eq!(plan.validate(), Ok(()));
    assert_eq!(plan.effective_region(), Rect::new(100, 50, 640, 360));
}

#[test]
fn capture_plan_rejects_bad_values() {
    let mut plan = CapturePlan::monitor(monitor());

    plan.fps = 5;
    assert_eq!(plan.validate(), Err(PlanError::InvalidFps));
    plan.fps = 30;

    plan.region = Some(Rect::new(0, 0, 641, 360));
    assert_eq!(plan.validate(), Err(PlanError::RegionNotEven));
    plan.region = Some(Rect::new(0, 0, 640, 1));
    assert_eq!(plan.validate(), Err(PlanError::RegionNotEven));
    plan.region = Some(Rect::new(-2, 0, 640, 360));
    assert_eq!(plan.validate(), Err(PlanError::RegionOutOfBounds));
    plan.region = Some(Rect::new(1500, 0, 640, 360));
    assert_eq!(plan.validate(), Err(PlanError::RegionOutOfBounds));
    plan.region = Some(Rect::new(0, 900, 640, 360));
    assert_eq!(plan.validate(), Err(PlanError::RegionOutOfBounds));
    plan.region = None;

    plan.audio.mic = Some("   ".into());
    assert_eq!(plan.validate(), Err(PlanError::EmptyMicId));
    plan.audio.mic = None;

    plan.monitor.width = 0;
    assert_eq!(plan.validate(), Err(PlanError::InvalidMonitor));
    plan.monitor = monitor();

    plan.camera = Some(CameraPlan {
        device_id: "cam".into(),
        width: 100,
        height: 120,
        fps: 30,
    });
    assert_eq!(plan.validate(), Err(PlanError::InvalidCamera));
}

#[test]
fn clamp_region_stays_inside_and_even() {
    let m = monitor();
    assert_eq!(
        clamp_even_region(&m, Rect::new(100, 100, 333, 217)),
        Some(Rect::new(100, 100, 332, 216))
    );
    // Position is kept when inside the monitor; width/height clamp to the edge.
    assert_eq!(
        clamp_even_region(&m, Rect::new(1900, 1070, 500, 500)),
        Some(Rect::new(1900, 1070, 20, 10))
    );
    // Entirely outside clamps to the last 2x2 even corner.
    assert_eq!(
        clamp_even_region(&m, Rect::new(5000, 5000, 10, 10)),
        Some(Rect::new(1918, 1078, 2, 2))
    );
    // Negative origin is clamped into the monitor.
    assert_eq!(
        clamp_even_region(&m, Rect::new(-50, -50, 640, 360)),
        Some(Rect::new(0, 0, 590, 310))
    );
    let small = MonitorRef {
        width: 1,
        ..monitor()
    };
    assert_eq!(clamp_even_region(&small, Rect::new(0, 0, 10, 10)), None);
}

#[test]
fn state_machine_accepts_happy_path_with_pauses() {
    let s = S::Idle;
    let (s, fx) = step(s, E::StartRequested).unwrap();
    assert_eq!(s, S::Arming);
    assert!(fx.is_empty());

    let (s, fx) = step(s, E::Armed).unwrap();
    assert_eq!(s, S::Recording);
    assert_eq!(fx, vec![rustycorder_core::Effect::StartSegment]);

    let (s, fx) = step(s, E::PauseRequested).unwrap();
    assert_eq!(s, S::Paused);
    assert_eq!(fx, vec![rustycorder_core::Effect::SealSegment]);

    let (s, fx) = step(s, E::ResumeRequested).unwrap();
    assert_eq!(s, S::Recording);
    assert_eq!(fx, vec![rustycorder_core::Effect::StartSegment]);

    let (s, fx) = step(s, E::PauseRequested).unwrap();
    assert_eq!(
        (s, fx),
        (S::Paused, vec![rustycorder_core::Effect::SealSegment])
    );

    let (s, fx) = step(s, E::StopRequested).unwrap();
    assert_eq!((s, fx), (S::Stopping, vec![]));

    let (s, fx) = step(s, E::SegmentsSealed).unwrap();
    assert_eq!(
        (s, fx),
        (S::Finalizing, vec![rustycorder_core::Effect::Finalize])
    );

    let (s, fx) = step(s, E::Finalized).unwrap();
    assert_eq!((s, fx), (S::Completed, vec![]));
    assert!(s.is_terminal());

    let (s, _) = step(s, E::Reset).unwrap();
    assert_eq!(s, S::Idle);
}

#[test]
fn state_machine_rejects_every_invalid_pair() {
    use Effect::{Cancel, Cleanup, Finalize, SealSegment, StartSegment};

    let all_states = [
        S::Idle,
        S::Arming,
        S::Recording,
        S::Paused,
        S::Stopping,
        S::Finalizing,
        S::Completed,
        S::Failed,
        S::Cancelled,
    ];
    let all_events = [
        Ev::StartRequested,
        Ev::Armed,
        Ev::ArmFailed,
        Ev::PauseRequested,
        Ev::ResumeRequested,
        Ev::StopRequested,
        Ev::SegmentsSealed,
        Ev::Finalized,
        Ev::FinalizeFailed,
        Ev::Fatal,
        Ev::CancelRequested,
        Ev::Reset,
    ];

    // The complete accepted transition table (state, event) -> (next, effects).
    let valid: &[(S, Ev, S, &[Effect])] = &[
        (S::Idle, Ev::StartRequested, S::Arming, &[]),
        (S::Arming, Ev::Armed, S::Recording, &[StartSegment]),
        (S::Arming, Ev::ArmFailed, S::Failed, &[Cleanup]),
        (S::Recording, Ev::PauseRequested, S::Paused, &[SealSegment]),
        (
            S::Paused,
            Ev::ResumeRequested,
            S::Recording,
            &[StartSegment],
        ),
        (S::Recording, Ev::StopRequested, S::Stopping, &[SealSegment]),
        (S::Paused, Ev::StopRequested, S::Stopping, &[]),
        (S::Stopping, Ev::SegmentsSealed, S::Finalizing, &[Finalize]),
        (S::Finalizing, Ev::Finalized, S::Completed, &[]),
        (S::Finalizing, Ev::FinalizeFailed, S::Failed, &[]),
        (S::Arming, Ev::Fatal, S::Failed, &[Cleanup]),
        (S::Recording, Ev::Fatal, S::Failed, &[Cleanup]),
        (S::Paused, Ev::Fatal, S::Failed, &[Cleanup]),
        (S::Stopping, Ev::Fatal, S::Failed, &[Cleanup]),
        (S::Arming, Ev::CancelRequested, S::Cancelled, &[Cancel]),
        (S::Recording, Ev::CancelRequested, S::Cancelled, &[Cancel]),
        (S::Paused, Ev::CancelRequested, S::Cancelled, &[Cancel]),
        (S::Stopping, Ev::CancelRequested, S::Cancelled, &[Cancel]),
        (S::Finalizing, Ev::CancelRequested, S::Cancelled, &[Cancel]),
        (S::Completed, Ev::Reset, S::Idle, &[]),
        (S::Failed, Ev::Reset, S::Idle, &[]),
        (S::Cancelled, Ev::Reset, S::Idle, &[]),
    ];

    let mut accepted = 0usize;
    for state in all_states {
        for event in all_events {
            let result = step(state, event);
            match valid.iter().find(|(s, e, _, _)| *s == state && *e == event) {
                Some((_, _, next, effects)) => {
                    accepted += 1;
                    let (got_state, got_effects) = result.expect("valid transition");
                    assert_eq!(got_state, *next, "{state:?} + {event:?}");
                    assert_eq!(got_effects, effects.to_vec(), "{state:?} + {event:?}");
                }
                None => {
                    assert_eq!(
                        result,
                        Err(rustycorder_core::TransitionError { state, event }),
                        "expected rejection for {state:?} + {event:?}"
                    );
                }
            }
        }
    }
    assert_eq!(accepted, valid.len());
    assert_eq!(accepted, 22);
}

#[test]
fn edl_default_normalizes_round_trip() {
    let src = source();
    let edl = Edl::default_for(src.clone());
    let normalized = edl.normalize().unwrap();
    assert_eq!(normalized, edl);
    assert_eq!(normalized.kept_duration_ms(), 60_000);
    assert!(normalized.crop.is_none());

    let json = serde_json::to_string(&normalized).unwrap();
    let back: Edl = serde_json::from_str(&json).unwrap();
    assert_eq!(back, normalized);
    let normalized_again = back.normalize().unwrap();
    assert_eq!(normalized_again, normalized);
}

#[test]
fn edl_normalize_sorts_merges_and_clamps() {
    let mut edl = Edl::default_for(source());
    edl.keep = vec![
        TimeRange {
            in_ms: 40_000,
            out_ms: 50_000,
        },
        TimeRange {
            in_ms: 1_000,
            out_ms: 10_000,
        },
        TimeRange {
            in_ms: 9_000,
            out_ms: 15_000,
        },
        TimeRange {
            in_ms: 50_000,
            out_ms: 55_000,
        },
    ];
    edl.crop = Some(NormRect {
        x: 0.9,
        y: -0.2,
        w: 0.5,
        h: 2.0,
    });
    edl.overlays = vec![Overlay {
        kind: OverlayKind::Camera,
        file: "work/cam.mkv".into(),
        rect: NormRect {
            x: -1.0,
            y: 0.8,
            w: 0.25,
            h: 0.25,
        },
        visible: true,
    }];
    edl.volume = Volume {
        mic: 1.0,
        system: 0.5,
    };
    let normalized = edl.normalize().unwrap();
    assert_eq!(
        normalized.volume,
        Volume {
            mic: 1.0,
            system: 0.5
        }
    );
    assert_eq!(
        normalized.keep,
        vec![
            TimeRange {
                in_ms: 1_000,
                out_ms: 15_000
            },
            TimeRange {
                in_ms: 40_000,
                out_ms: 55_000
            },
        ]
    );
    assert_eq!(normalized.kept_duration_ms(), 29_000);
    assert_eq!(
        normalized.crop,
        Some(NormRect {
            x: 0.5,
            y: 0.0,
            w: 0.5,
            h: 1.0
        })
    );
    let overlay = &normalized.overlays[0];
    assert_eq!(
        overlay.rect,
        NormRect {
            x: 0.0,
            y: 0.75,
            w: 0.25,
            h: 0.25
        }
    );

    // Mixing full-frame crop normalizes to None.
    let mut full = Edl::default_for(source());
    full.crop = Some(NormRect::full());
    assert!(full.normalize().unwrap().crop.is_none());

    // Volume out of range is rejected rather than clamped.
    let mut bad_volume = Edl::default_for(source());
    bad_volume.volume = Volume {
        mic: 2.5,
        system: -1.0,
    };
    assert_eq!(bad_volume.normalize(), Err(EdlError::InvalidVolume));
}

#[test]
fn edl_normalize_rejects_invalid_edits() {
    let base = Edl::default_for(source());

    let mut edl = base.clone();
    edl.v = 2;
    assert_eq!(edl.normalize(), Err(EdlError::UnsupportedVersion(2)));

    let mut edl = base.clone();
    edl.keep.clear();
    assert_eq!(edl.normalize(), Err(EdlError::EmptyKeep));

    let mut edl = base.clone();
    edl.keep = vec![TimeRange {
        in_ms: 60_001,
        out_ms: 60_001,
    }];
    assert_eq!(edl.normalize(), Err(EdlError::InvalidRange));

    let mut edl = base.clone();
    edl.keep = vec![TimeRange {
        in_ms: -1,
        out_ms: 10,
    }];
    assert_eq!(edl.normalize(), Err(EdlError::InvalidRange));

    let mut edl = base.clone();
    edl.keep = vec![TimeRange {
        in_ms: 0,
        out_ms: 60_001,
    }];
    assert_eq!(edl.normalize(), Err(EdlError::InvalidRange));

    let mut edl = base.clone();
    edl.crop = Some(NormRect {
        x: 0.0,
        y: 0.0,
        w: 0.01,
        h: 0.5,
    });
    assert_eq!(edl.normalize(), Err(EdlError::InvalidRect));

    let mut edl = base.clone();
    edl.crop = Some(NormRect {
        x: f64::NAN,
        y: 0.0,
        w: 0.5,
        h: 0.5,
    });
    assert_eq!(edl.normalize(), Err(EdlError::InvalidRect));

    for bad in [
        "/abs/cam.mkv",
        "../cam.mkv",
        "work/../../x.mkv",
        r"work\cam.mkv",
        "c:cam.mkv",
        "",
    ] {
        let mut edl = base.clone();
        edl.overlays = vec![Overlay {
            kind: OverlayKind::Camera,
            file: bad.into(),
            rect: NormRect {
                x: 0.0,
                y: 0.0,
                w: 0.25,
                h: 0.25,
            },
            visible: true,
        }];
        assert_eq!(edl.normalize(), Err(EdlError::UnsafeFile), "file {bad:?}");
    }

    let mut edl = base.clone();
    let ov = Overlay {
        kind: OverlayKind::Camera,
        file: "work/cam.mkv".into(),
        rect: NormRect {
            x: 0.0,
            y: 0.0,
            w: 0.25,
            h: 0.25,
        },
        visible: true,
    };
    edl.overlays = vec![ov.clone(), ov];
    assert_eq!(edl.normalize(), Err(EdlError::TooManyOverlays));

    let mut edl = base.clone();
    edl.source.audio = vec!["speaker".into()];
    assert_eq!(
        edl.normalize(),
        Err(EdlError::UnknownAudio("speaker".into()))
    );

    let mut edl = base.clone();
    edl.output.preset = "   ".into();
    assert_eq!(edl.normalize(), Err(EdlError::EmptyPreset));

    let mut edl = base.clone();
    edl.source.duration_ms = 0;
    assert_eq!(edl.normalize(), Err(EdlError::InvalidSource));

    let mut edl = base.clone();
    edl.source.camera = Some(rustycorder_core::CameraSource {
        file: "../cam.mkv".into(),
        duration_ms: 1000,
    });
    assert_eq!(edl.normalize(), Err(EdlError::UnsafeFile));
}

#[test]
fn edl_rejects_unknown_fields_and_invalid_json() {
    let edl = Edl::default_for(source());
    let mut value = serde_json::to_value(&edl).unwrap();
    value["surprise"] = serde_json::json!(true);
    assert!(serde_json::from_value::<Edl>(value).is_err());

    let mut value = serde_json::to_value(&edl).unwrap();
    value["v"] = serde_json::json!(99);
    let parsed: Edl = serde_json::from_value(value).unwrap();
    assert_eq!(parsed.normalize(), Err(EdlError::UnsupportedVersion(99)));
}
