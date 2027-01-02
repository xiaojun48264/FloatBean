//! Capture only the bound application window. Rune's border, controls and
//! preview are separate from the source, even for maximized windows.
use super::*;
use crate::capture::{CaptureWindow, PhysicalCoordinates};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use windows::{
    Graphics::{
        Capture::*,
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::{LPARAM, POINT, WPARAM},
        Graphics::Gdi::{ClientToScreen, ScreenToClient},
        System::WinRT::{Direct3D11::*, Graphics::Capture::IGraphicsCaptureItemInterop},
        UI::WindowsAndMessaging::*,
    },
};

pub(super) fn frame_pool(
    output: &OutputCapture,
    profile: OutputColorProfile,
    size: SizeInt32,
    buffers: i32,
) -> windows::core::Result<Direct3D11CaptureFramePool> {
    let dxgi: windows::Win32::Graphics::Dxgi::IDXGIDevice = output.device.cast()?;
    let device: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }?.cast()?;
    let create =
        |format| Direct3D11CaptureFramePool::CreateFreeThreaded(&device, format, buffers, size);
    if profile.is_hdr()
        && let Ok(pool) = create(DirectXPixelFormat::R16G16B16A16Float)
    {
        return Ok(pool);
    }
    create(DirectXPixelFormat::B8G8R8A8UIntNormalized)
}

#[derive(Debug)]
pub struct WindowStream {
    window: CaptureWindow,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    crop: fb_core::RectPx,
    size: SizeInt32,
    target: PhysicalTarget,
    center: POINT,
    profile: OutputColorProfile,
}

impl Drop for WindowStream {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

fn classify(e: windows::core::Error) -> CaptureError {
    classify_capture(e.code())
}

fn input_stamp() -> Option<i64> {
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    let (mut now, mut frequency) = (0, 0);
    unsafe {
        QueryPerformanceFrequency(&mut frequency).ok()?;
        QueryPerformanceCounter(&mut now).ok()?;
    }
    (i128::from(now) * 10_000_000 / i128::from(frequency))
        .try_into()
        .ok()
}

fn capture_frame(
    hwnd: windows::Win32::Foundation::HWND,
    window: CaptureWindow,
    size: SizeInt32,
) -> Result<RECT, CaptureError> {
    let fits = |r: RECT| r.right - r.left == size.Width && r.bottom - r.top == size.Height;
    if fits(window.frame) {
        return Ok(window.frame);
    }
    let mut outer = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut outer) }.map_err(classify)?;
    if fits(outer) {
        return Ok(outer);
    }
    // Borderless and maximized applications can expose only the client
    // surface through WGC. Never guess offsets or stretch an unmatched image.
    let mut client = RECT::default();
    let mut origin = POINT::default();
    unsafe { GetClientRect(hwnd, &mut client) }.map_err(classify)?;
    if fits(client) && unsafe { ClientToScreen(hwnd, &mut origin) }.as_bool() {
        return Ok(RECT {
            left: origin.x,
            top: origin.y,
            right: origin.x + size.Width,
            bottom: origin.y + size.Height,
        });
    }
    Err(CaptureError::InvalidTarget)
}

impl DxgiFrameSource {
    pub fn scroll_window(
        &mut self,
        window: CaptureWindow,
        output_id: u64,
        crop: fb_core::RectPx,
    ) -> Result<WindowStream, CaptureError> {
        let _dpi = PhysicalCoordinates::enter().ok_or(CaptureError::CaptureUnavailable)?;
        if !crate::interactive_session() {
            return Err(CaptureError::Cancelled);
        }
        let hwnd = window.checked_handle().ok_or(CaptureError::InvalidTarget)?;
        let output = self.output_mut(output_id)?;
        output.validate()?;
        let b = window.bounds;
        if crop.width < 16
            || crop.height < 24
            || crop.x < b.x
            || crop.y < b.y
            || i64::from(crop.x) + i64::from(crop.width) > i64::from(b.x) + i64::from(b.width)
            || i64::from(crop.y) + i64::from(crop.height) > i64::from(b.y) + i64::from(b.height)
        {
            return Err(CaptureError::InvalidTarget);
        }
        let factory = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(classify)?;
        let item: GraphicsCaptureItem =
            unsafe { factory.CreateForWindow(hwnd) }.map_err(classify)?;
        let size = item.Size().map_err(classify)?;
        let frame = capture_frame(hwnd, window, size)?;
        let x = window.screen.x + crop.x;
        let y = window.screen.y + crop.y;
        if x < frame.left
            || y < frame.top
            || i64::from(x) + i64::from(crop.width) > i64::from(frame.right)
            || i64::from(y) + i64::from(crop.height) > i64::from(frame.bottom)
        {
            return Err(CaptureError::InvalidTarget);
        }
        // read_texture maps relative to output.bounds. Map the window-local
        // offset into that same coordinate system before copying the texture.
        let target = PhysicalTarget {
            output: output_id,
            rotation: Rotation::Degrees0,
            rect_px: fb_core::RectPx::new(
                output.bounds.left + (x - frame.left),
                output.bounds.top + (y - frame.top),
                crop.width,
                crop.height,
            ),
        };
        let center = POINT {
            x: x + (crop.width / 2) as i32,
            y: y + (crop.height / 2) as i32,
        };
        let profile = query_output_color_profile(&output.output);
        let pool = frame_pool(output, profile, size, 2).map_err(classify)?;
        let session = pool.CreateCaptureSession(&item).map_err(classify)?;
        let stream = WindowStream {
            window,
            pool,
            session,
            crop,
            size,
            target,
            center,
            profile,
        };
        stream
            .session
            .SetIsCursorCaptureEnabled(false)
            .map_err(classify)?;
        stream.session.StartCapture().map_err(classify)?;
        Ok(stream)
    }
}

impl WindowStream {
    /// On some static or occluded windows WGC returns only the initial
    /// snapshot. Request a fresh snapshot of the same item after scrolling.
    pub fn refresh(&mut self, source: &mut DxgiFrameSource) -> Result<(), CaptureError> {
        if !crate::interactive_session() {
            return Err(CaptureError::Cancelled);
        }
        *self = source.scroll_window(self.window, self.target.output, self.crop)?;
        Ok(())
    }

    /// Query accessibility providers on a separate MTA. Revocation is checked
    /// after discovery, immediately before either input path. Never send both.
    pub fn send_input(&self, upward: bool, permit: Arc<AtomicBool>) -> mpsc::Receiver<Option<i64>> {
        let window = self.window;
        let center = self.center;
        let (tx, rx) = mpsc::channel();
        let _ = std::thread::Builder::new()
            .name("capture-scroll".into())
            .spawn(move || {
                let mut stamp = None;
                let mut attempted = false;
                let mut ok = window.scroll_control(center, upward, || {
                    attempted = true;
                    stamp = input_stamp();
                    stamp.is_some() && permit.load(Ordering::Acquire)
                });
                if !attempted && permit.load(Ordering::Acquire) {
                    stamp = input_stamp();
                    ok = stamp.is_some() && Self::wheel(window, center, upward, &permit).is_ok();
                }
                let _ = tx.send(if ok { stamp } else { None });
            });
        rx
    }

    /// Deliver exactly one detent to the scrollable child at the selection
    /// center. Never change focus, move the cursor, or inject global input.
    fn wheel(
        window: CaptureWindow,
        center: POINT,
        upward: bool,
        permit: &AtomicBool,
    ) -> Result<(), CaptureError> {
        let _dpi = PhysicalCoordinates::enter().ok_or(CaptureError::CaptureUnavailable)?;
        if !crate::interactive_session() {
            return Err(CaptureError::Cancelled);
        }
        let root = window.checked_handle().ok_or(CaptureError::InvalidTarget)?;
        let mut child = root;
        unsafe {
            for _ in 0..24 {
                let mut local = center;
                if !ScreenToClient(child, &mut local).as_bool() {
                    break;
                }
                let found = ChildWindowFromPointEx(
                    child,
                    local,
                    CWP_SKIPINVISIBLE | CWP_SKIPDISABLED | CWP_SKIPTRANSPARENT,
                );
                if found.0.is_null() || found == child {
                    break;
                }
                child = found;
            }
            if child != root && !IsChild(root, child).as_bool() {
                return Err(CaptureError::InvalidTarget);
            }
            let delta: i16 = if upward { 120 } else { -120 };
            let pt = center.x as u16 as usize | ((center.y as u16 as usize) << 16);
            if !permit.load(Ordering::Acquire) {
                return Err(CaptureError::Cancelled);
            }
            PostMessageW(
                Some(child),
                WM_MOUSEWHEEL,
                WPARAM((delta as u16 as usize) << 16),
                LPARAM(pt as isize),
            )
            .map_err(classify)
        }
    }

    pub fn read(
        &self,
        source: &mut DxgiFrameSource,
        now: MonoTime,
        generation: u64,
        after: Option<i64>,
    ) -> Result<Option<DesktopFrame>, CaptureError> {
        let _dpi = PhysicalCoordinates::enter().ok_or(CaptureError::CaptureUnavailable)?;
        if !crate::interactive_session() {
            return Err(CaptureError::Cancelled);
        }
        self.window
            .checked_handle()
            .ok_or(CaptureError::InvalidTarget)?;
        let frame = match self.pool.TryGetNextFrame() {
            Ok(f) => f,
            Err(e) if e.code().is_ok() => return Ok(None),
            Err(e) => return Err(classify(e)),
        };
        let output = source.output_mut(self.target.output)?;
        output.validate()?;
        if let Some(stamp) = after
            && frame.SystemRelativeTime().map_err(classify)?.Duration < stamp
        {
            frame.Close().map_err(classify)?;
            return Ok(None);
        }
        if frame.ContentSize().map_err(classify)? != self.size {
            return Err(CaptureError::InvalidTarget);
        }
        let access: IDirect3DDxgiInterfaceAccess =
            frame.Surface().and_then(|v| v.cast()).map_err(classify)?;
        let texture: ID3D11Texture2D = unsafe { access.GetInterface() }.map_err(classify)?;
        let result = read_texture(
            output,
            &texture,
            self.profile,
            self.target,
            now,
            generation,
            false,
        )
        .map(Some);
        drop(texture);
        drop(access);
        frame.Close().map_err(classify)?;
        result
    }
}
