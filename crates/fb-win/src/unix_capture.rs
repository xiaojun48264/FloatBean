//! One-shot native helpers. Only the private pipe carries raw pixels.
use fb_core::{MonoTime, RectPx};
use fb_image::{CaptureError, DesktopFrame, FrameStatus, PhysicalTarget};
use std::io::{Read, Write};
use std::process::Child;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    ScreenCaptureKit,
    PipeWire,
    X11,
}

impl Backend {
    #[cfg(target_os = "linux")]
    pub fn current() -> Self {
        Self::linux(
            std::env::var("XDG_SESSION_TYPE")
                .unwrap_or_default()
                .as_str(),
            std::env::var_os("WAYLAND_DISPLAY").is_some()
                || std::env::var_os("WAYLAND_SOCKET").is_some(),
        )
    }

    #[cfg(any(target_os = "linux", test))]
    fn linux(session: &str, wayland: bool) -> Self {
        if wayland || session.eq_ignore_ascii_case("wayland") {
            Self::PipeWire
        } else {
            Self::X11
        }
    }

    #[cfg(target_os = "macos")]
    pub fn current() -> Self {
        Self::ScreenCaptureKit
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn open(self) -> Result<Session, CaptureError> {
        let mut command = match self {
            #[cfg(target_os = "linux")]
            Self::PipeWire | Self::X11 => {
                let mut cmd = Command::new("/usr/bin/python3");
                cmd.args([
                    "-I",
                    "-c",
                    include_str!("capture_linux.py"),
                    if self == Self::PipeWire {
                        "portal"
                    } else {
                        "x11"
                    },
                ]);
                cmd
            }
            #[cfg(target_os = "macos")]
            Self::ScreenCaptureKit => Command::new(
                std::env::current_exe()
                    .map_err(unavailable)?
                    .with_file_name("floatbean-sck"),
            ),
            _ => return Err(CaptureError::CaptureUnavailable),
        };
        Session::start(&mut command)
    }
}

fn unavailable(_: std::io::Error) -> CaptureError {
    CaptureError::CaptureUnavailable
}

type Pixels = (u32, u32, Vec<u8>);

fn read_frame(mut pipe: impl Read) -> Result<Pixels, CaptureError> {
    let mut word = || {
        let mut bytes = [0; 4];
        pipe.read_exact(&mut bytes).map_err(unavailable)?;
        Ok::<_, CaptureError>(u32::from_le_bytes(bytes))
    };
    let (w, h) = (word()?, word()?);
    let size = w
        .checked_mul(h)
        .filter(|n| (1..=33_554_432).contains(n))
        .ok_or(CaptureError::InvalidTarget)?;
    let mut rgba = vec![0; size as usize * 4];
    pipe.read_exact(&mut rgba).map_err(unavailable)?;
    Ok((w, h, rgba))
}

pub struct Session {
    child: Child,
    frame: Receiver<Result<Pixels, CaptureError>>,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Session {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn start(command: &mut Command) -> Result<Self, CaptureError> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(unavailable)?;
        let mut pipe = child.stdout.take().unwrap();
        let (ready_tx, ready) = mpsc::channel();
        let (frame_tx, frame) = mpsc::channel();
        let session = Self { child, frame };
        std::thread::Builder::new()
            .spawn(move || {
                let mut status = [0];
                if pipe.read_exact(&mut status).is_ok()
                    && ready_tx.send(status[0]).is_ok()
                    && status[0] == b'R'
                {
                    let _ = frame_tx.send(read_frame(pipe));
                }
            })
            .map_err(unavailable)?;
        match ready.recv_timeout(Duration::from_secs(60)) {
            Ok(b'R') => Ok(session),
            Ok(b'C') => Err(CaptureError::Cancelled),
            Err(mpsc::RecvTimeoutError::Timeout) => Err(CaptureError::TimedOut),
            _ => Err(CaptureError::CaptureUnavailable),
        }
    }

    pub fn acquire(
        mut self,
        clock: &impl fb_core::MonotonicClock,
        started: MonoTime,
        generation: u64,
    ) -> Result<(PhysicalTarget, DesktopFrame), CaptureError> {
        self.child
            .stdin
            .take()
            .unwrap()
            .write_all(b"G")
            .map_err(unavailable)?;
        let (width, height, rgba) =
            self.frame
                .recv_timeout(Duration::from_secs(1))
                .map_err(|e| match e {
                    mpsc::RecvTimeoutError::Timeout => CaptureError::TimedOut,
                    _ => CaptureError::CaptureUnavailable,
                })??;
        let target = PhysicalTarget {
            output: 1,
            rect_px: RectPx::new(0, 0, width, height),
            rotation: Default::default(),
        };
        let at = clock.now();
        if at <= started {
            return Err(CaptureError::FrameRejected(fb_image::FrameRejection::Stale));
        }
        Ok((
            target,
            DesktopFrame::new(width, height, rgba, at, generation, FrameStatus::Ready),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wayland_never_falls_back_to_xwayland() {
        assert_eq!(Backend::linux("wayland", false), Backend::PipeWire);
        assert_eq!(Backend::linux("x11", true), Backend::PipeWire);
        assert_eq!(Backend::linux("x11", false), Backend::X11);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn no_display_returns_no_frame() {
        let mut cmd = Command::new("/usr/bin/python3");
        cmd.env_remove("DISPLAY")
            .args(["-I", "-c", include_str!("capture_linux.py"), "x11"]);
        assert!(matches!(
            Session::start(&mut cmd),
            Err(CaptureError::CaptureUnavailable)
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cancellation_and_stalled_producer() {
        let mut cancel = Command::new("/usr/bin/python3");
        cancel.args(["-I", "-c", "print('C')"]);
        assert!(matches!(
            Session::start(&mut cancel),
            Err(CaptureError::Cancelled)
        ));
        let mut stall = Command::new("/usr/bin/python3");
        stall.args([
            "-I",
            "-c",
            "import time; print('R',flush=True); time.sleep(10)",
        ]);
        let session = Session::start(&mut stall).unwrap();
        struct Clock;
        impl fb_core::MonotonicClock for Clock {
            fn now(&self) -> MonoTime {
                MonoTime::from_millis(2)
            }
        }
        assert_eq!(
            session.acquire(&Clock, MonoTime::from_millis(1), 1),
            Err(CaptureError::TimedOut)
        );
    }

    #[test]
    fn bounded_rgba() {
        let mut packet = vec![1, 0, 0, 0, 1, 0, 0, 0, 13, 22, 31, 255];
        assert_eq!(
            read_frame(&packet[..]).unwrap(),
            (1, 1, vec![13, 22, 31, 255])
        );
        assert!(read_frame(&packet[..11]).is_err());
        packet[0] = 0;
        assert!(read_frame(&packet[..]).is_err());
        packet[..8].fill(255);
        assert!(read_frame(&packet[..]).is_err());
    }
}
