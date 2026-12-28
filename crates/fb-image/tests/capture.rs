use fb_core::{CaptureId, MonoTime, RectPx, Snapshot, TestClock};
use fb_image::{
    CaptureCoordinator, CaptureError, CaptureIntent, DesktopFrame, DisplayOutput, DisplayTopology,
    FrameRejection, FrameSource, FrameStatus, HideReceipt, OverlayController, Rotation, SurfaceId,
};

#[derive(Default)]
struct FakeOverlay {
    surfaces: Vec<SurfaceId>,
    hidden: Vec<SurfaceId>,
    restored: Vec<SurfaceId>,
    confirm: bool,
}

impl OverlayController for FakeOverlay {
    fn surfaces(&mut self) -> Vec<SurfaceId> {
        self.surfaces.clone()
    }

    fn hide(&mut self, id: SurfaceId, _capture: CaptureId) -> Result<HideReceipt, CaptureError> {
        self.hidden.push(id);
        Ok(HideReceipt {
            surface: id,
            confirmed: self.confirm,
        })
    }

    fn restore(&mut self, id: SurfaceId, _capture: CaptureId) -> Result<(), CaptureError> {
        self.restored.push(id);
        Ok(())
    }
}

struct FakeFrames {
    frame: Option<DesktopFrame>,
}

impl FrameSource for FakeFrames {
    fn acquire(
        &mut self,
        _capture: CaptureId,
        _target: fb_image::PhysicalTarget,
        _started_at: MonoTime,
        _topology_generation: u64,
    ) -> Result<DesktopFrame, CaptureError> {
        self.frame.take().ok_or(CaptureError::CaptureUnavailable)
    }
}

struct SlowFrames {
    clock: TestClock,
}

impl FrameSource for SlowFrames {
    fn acquire(
        &mut self,
        _capture: CaptureId,
        _target: fb_image::PhysicalTarget,
        _started_at: MonoTime,
        _topology_generation: u64,
    ) -> Result<DesktopFrame, CaptureError> {
        self.clock.advance(1_001);
        Ok(ready_frame(7, 1_010))
    }
}

fn topology() -> DisplayTopology {
    DisplayTopology::new(
        7,
        vec![DisplayOutput::new(
            2,
            RectPx::new(-1920, 0, 1920, 1080),
            150,
        )],
    )
}

fn intent() -> CaptureIntent {
    CaptureIntent::new(
        CaptureId::new(9),
        2,
        RectPx::new(10, 20, 200, 100),
        Snapshot::at(MonoTime::from_millis(1_000), "now".into(), Vec::new()),
    )
}

fn ready_frame(generation: u64, at: u64) -> DesktopFrame {
    DesktopFrame::new(
        300,
        150,
        vec![0; 300 * 150 * 4],
        MonoTime::from_millis(at),
        generation,
        FrameStatus::Ready,
    )
}

#[test]
fn native_output_capture_keeps_odd_physical_edges_on_a_scaled_left_display() {
    let bounds = RectPx::new(-13, -2, 13, 9);
    let screen = DisplayOutput::new(8, bounds, 150);
    let mut surfaces = FakeOverlay::default();
    let mut frames = FakeFrames {
        frame: Some(DesktopFrame::new(
            13,
            9,
            vec![0; 13 * 9 * 4],
            MonoTime::from_millis(120),
            3,
            FrameStatus::Ready,
        )),
    };
    let mut coordinator = CaptureCoordinator::new(TestClock::new(100), &mut surfaces, &mut frames);
    let capture = coordinator
        .capture_output(
            DisplayTopology::new(3, vec![screen]),
            CaptureId::new(1),
            8,
            intent().snapshot,
        )
        .unwrap();
    assert_eq!(capture.target().rect_px, bounds);
    assert_eq!(capture.frame().rgba8.len(), 13 * 9 * 4);
}

#[test]
fn capture_hides_every_surface_and_restores_after_frame() {
    let clock = TestClock::new(1_000);
    let mut overlays = FakeOverlay {
        surfaces: vec![SurfaceId::new(1), SurfaceId::new(2)],
        confirm: true,
        ..Default::default()
    };
    let mut frames = FakeFrames {
        frame: Some(ready_frame(7, 1_010)),
    };
    let mut coordinator = CaptureCoordinator::new(clock.clone(), &mut overlays, &mut frames);
    let mut capture = coordinator
        .capture(topology(), intent())
        .expect("capture succeeds");
    assert!(!capture.is_restored());
    coordinator.restore(&mut capture).expect("restore succeeds");
    drop(coordinator);
    assert_eq!(overlays.hidden, vec![SurfaceId::new(1), SurfaceId::new(2)]);
    assert_eq!(
        overlays.restored,
        vec![SurfaceId::new(1), SurfaceId::new(2)]
    );
    assert_eq!(capture.target().rect_px, RectPx::new(-1905, 30, 300, 150));
}

#[test]
fn unconfirmed_surface_aborts_without_acquiring_a_frame() {
    let clock = TestClock::new(1_000);
    let mut overlays = FakeOverlay {
        surfaces: vec![SurfaceId::new(1)],
        confirm: false,
        ..Default::default()
    };
    let mut frames = FakeFrames {
        frame: Some(ready_frame(7, 1_010)),
    };
    let mut coordinator = CaptureCoordinator::new(clock, &mut overlays, &mut frames);
    assert_eq!(
        coordinator.capture(topology(), intent()),
        Err(CaptureError::HiddenSurface(SurfaceId::new(1)))
    );
    assert!(overlays.restored.is_empty());
    assert!(frames.frame.is_some());
}

#[test]
fn duplicate_surfaces_are_hidden_once_and_protected_frames_are_reported() {
    let clock = TestClock::new(1_000);
    let mut overlays = FakeOverlay {
        surfaces: vec![SurfaceId::new(1), SurfaceId::new(1)],
        confirm: true,
        ..Default::default()
    };
    let mut frames = FakeFrames {
        frame: Some(DesktopFrame::new(
            300,
            150,
            vec![0; 300 * 150 * 4],
            MonoTime::from_millis(1_010),
            7,
            FrameStatus::ProtectedContent,
        )),
    };
    let mut coordinator = CaptureCoordinator::new(clock, &mut overlays, &mut frames);
    let mut capture = coordinator
        .capture(topology(), intent())
        .expect("protected mask still returns available pixels");
    assert_eq!(capture.frame().status, FrameStatus::ProtectedContent);
    assert_eq!(capture.frame().rgba8.len(), 300 * 150 * 4);
    coordinator
        .restore(&mut capture)
        .expect("restore protected capture");
    assert_eq!(overlays.hidden, vec![SurfaceId::new(1)]);
    assert_eq!(overlays.restored, vec![SurfaceId::new(1)]);
}

#[test]
fn stale_or_changed_topology_frames_never_escape() {
    for (frame, error) in [
        (
            ready_frame(7, 1_000),
            CaptureError::FrameRejected(FrameRejection::Stale),
        ),
        (ready_frame(8, 1_010), CaptureError::TopologyChanged),
    ] {
        let clock = TestClock::new(1_000);
        let mut overlays = FakeOverlay {
            surfaces: vec![SurfaceId::new(1)],
            confirm: true,
            ..Default::default()
        };
        let mut frames = FakeFrames { frame: Some(frame) };
        let mut coordinator = CaptureCoordinator::new(clock, &mut overlays, &mut frames);
        assert_eq!(coordinator.capture(topology(), intent()), Err(error));
        assert_eq!(overlays.restored, vec![SurfaceId::new(1)]);
    }
}

#[test]
fn invalid_frame_size_is_rejected_after_hiding() {
    let clock = TestClock::new(1_000);
    let mut overlays = FakeOverlay {
        surfaces: vec![SurfaceId::new(1)],
        confirm: true,
        ..Default::default()
    };
    let mut frames = FakeFrames {
        frame: Some(DesktopFrame::new(
            300,
            200,
            vec![0; 4],
            MonoTime::from_millis(1_010),
            7,
            FrameStatus::Ready,
        )),
    };
    let mut coordinator = CaptureCoordinator::new(clock, &mut overlays, &mut frames);
    assert_eq!(
        coordinator.capture(topology(), intent()),
        Err(CaptureError::FrameRejected(FrameRejection::InvalidSize))
    );
    assert_eq!(overlays.restored, vec![SurfaceId::new(1)]);
}

#[test]
fn frame_extent_must_match_requested_physical_target() {
    let clock = TestClock::new(1_000);
    let mut overlays = FakeOverlay {
        surfaces: vec![SurfaceId::new(1)],
        confirm: true,
        ..Default::default()
    };
    let mut frames = FakeFrames {
        frame: Some(DesktopFrame::new(
            300,
            200,
            vec![0; 300 * 200 * 4],
            MonoTime::from_millis(1_010),
            7,
            FrameStatus::Ready,
        )),
    };
    let mut coordinator = CaptureCoordinator::new(clock, &mut overlays, &mut frames);
    assert_eq!(
        coordinator.capture(topology(), intent()),
        Err(CaptureError::FrameRejected(FrameRejection::InvalidSize))
    );
    assert_eq!(overlays.restored, vec![SurfaceId::new(1)]);
}

#[test]
fn rotated_output_swaps_physical_extent_without_losing_negative_origin() {
    let output = DisplayOutput::new(2, RectPx::new(-1200, -300, 1200, 1920), 100)
        .with_rotation(Rotation::Degrees90);
    let rect = output
        .physical_rect(RectPx::new(100, 200, 300, 400))
        .expect("valid rotated rectangle");
    assert_eq!(rect, RectPx::new(-1000, 1220, 400, 300));
}

#[test]
fn timeout_restores_surfaces_and_does_not_return_a_frame() {
    let clock = TestClock::new(1_000);
    let mut overlays = FakeOverlay {
        surfaces: vec![SurfaceId::new(1)],
        confirm: true,
        ..Default::default()
    };
    let mut frames = SlowFrames {
        clock: clock.clone(),
    };
    let mut coordinator = CaptureCoordinator::new(clock, &mut overlays, &mut frames);
    assert_eq!(
        coordinator.capture(topology(), intent()),
        Err(CaptureError::TimedOut)
    );
    assert_eq!(overlays.restored, vec![SurfaceId::new(1)]);
}

#[test]
fn unavailable_output_is_rejected_before_hiding_any_surface() {
    let clock = TestClock::new(1_000);
    let mut overlays = FakeOverlay {
        surfaces: vec![SurfaceId::new(1)],
        confirm: true,
        ..Default::default()
    };
    let mut frames = FakeFrames { frame: None };
    let mut coordinator = CaptureCoordinator::new(clock, &mut overlays, &mut frames);
    let mut missing = intent();
    missing.output = 99;
    assert_eq!(
        coordinator.capture(topology(), missing),
        Err(CaptureError::DisplayUnavailable)
    );
    assert!(overlays.hidden.is_empty());
}
