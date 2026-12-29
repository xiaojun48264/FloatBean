//! Windows desktop capture boundary.
//!
//! The native implementation is deliberately kept behind `cfg(windows)`. Other targets expose
//! an explicit unavailable capability and never manufacture pixels. The desktop runtime may use
//! its deterministic `MemoryCaptureFrames` adapter on those targets.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureCapability {
    Available,
    Unavailable,
    AccessDenied,
    ProtectedContent,
    TopologyChanged,
    TimedOut,
    AccessLost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureInitError {
    UnsupportedPlatform,
    DeviceUnavailable,
    AccessDenied,
    NoOutputs,
}

#[cfg(not(windows))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowsCapture;

#[cfg(not(windows))]
impl WindowsCapture {
    pub const fn new() -> Self {
        Self
    }

    pub const fn capability(&self) -> CaptureCapability {
        CaptureCapability::Unavailable
    }

    pub const fn frame_source(&self) -> Result<(), CaptureInitError> {
        Err(CaptureInitError::UnsupportedPlatform)
    }
}

#[cfg(not(windows))]
impl Default for WindowsCapture {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(windows)]
struct PhysicalCoordinates(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT);

#[cfg(windows)]
impl PhysicalCoordinates {
    fn enter() -> Option<Self> {
        use windows::Win32::UI::HiDpi::*;
        let previous =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        (!previous.0.is_null()).then(|| Self(previous))
    }
}

#[cfg(windows)]
impl Drop for PhysicalCoordinates {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(self.0);
        }
    }
}
#[cfg(windows)]
mod native {
    use super::{CaptureCapability, CaptureInitError};
    use fb_core::{CaptureId, MonoTime};
    use fb_image::{
        CaptureError, DesktopFrame, DisplayOutput, DisplayTopology, FrameSource, FrameStatus,
        PhysicalTarget, Rotation,
    };
    use std::collections::BTreeMap;
    use windows::Win32::Foundation::{E_ACCESSDENIED, RECT};
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL};
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
        D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
        D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Resource, ID3D11Texture2D,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION, DXGI_MODE_ROTATION_IDENTITY,
        DXGI_MODE_ROTATION_ROTATE90, DXGI_MODE_ROTATION_ROTATE180, DXGI_MODE_ROTATION_ROTATE270,
    };
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT,
        DXGI_OUTDUPL_FRAME_INFO, IDXGIOutput1, IDXGIResource,
    };
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows::core::Interface;

    #[derive(Debug)]
    struct OutputCapture {
        id: u64,
        bounds: RECT,
        dpi_percent: u16,
        rotation: Rotation,
        output: IDXGIOutput1,
        device: ID3D11Device,
        context: ID3D11DeviceContext,
    }

    impl OutputCapture {
        fn validate(&self) -> Result<(), CaptureError> {
            let desc =
                unsafe { self.output.GetDesc() }.map_err(|_| CaptureError::TopologyChanged)?;
            if !desc.AttachedToDesktop.as_bool()
                || desc.Monitor.0 as usize as u64 != self.id
                || desc.DesktopCoordinates != self.bounds
                || rotation(desc.Rotation) != self.rotation
                || monitor_dpi(desc.Monitor) != self.dpi_percent
            {
                return Err(CaptureError::TopologyChanged);
            }
            Ok(())
        }
    }

    #[derive(Debug)]
    pub struct DxgiFrameSource {
        outputs: BTreeMap<u64, OutputCapture>,
        factory: windows::Win32::Graphics::Dxgi::IDXGIFactory1,
        attached: usize,
        trigger: Option<(CaptureId, i64)>,
    }

    impl DxgiFrameSource {
        pub fn validate_topology(&self) -> Result<(), CaptureError> {
            let _dpi =
                super::PhysicalCoordinates::enter().ok_or(CaptureError::CaptureUnavailable)?;
            use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CMONITORS};
            let count = unsafe { GetSystemMetrics(SM_CMONITORS) };
            // An attached screen may have no D3D device. It still counts towards
            // SM_CMONITORS, but must never be used as a capture target.
            if !unsafe { self.factory.IsCurrent() }.as_bool()
                || usize::try_from(count).ok() != Some(self.attached)
            {
                return Err(CaptureError::TopologyChanged);
            }
            for output in self.outputs.values() {
                output.validate()?;
            }
            Ok(())
        }

        pub fn discover() -> Result<Self, CaptureInitError> {
            let _dpi =
                super::PhysicalCoordinates::enter().ok_or(CaptureInitError::DeviceUnavailable)?;
            let factory =
                unsafe { CreateDXGIFactory1::<windows::Win32::Graphics::Dxgi::IDXGIFactory1>() }
                    .map_err(|_| CaptureInitError::DeviceUnavailable)?;
            let mut outputs = BTreeMap::new();
            let mut attached = std::collections::BTreeSet::new();
            let mut access_denied = false;
            let mut adapter_index = 0;
            loop {
                let adapter = match unsafe { factory.EnumAdapters1(adapter_index) } {
                    Ok(adapter) => adapter,
                    Err(_) => break,
                };
                let mut output_index = 0;
                loop {
                    let output = match unsafe { adapter.EnumOutputs(output_index) } {
                        Ok(output) => output,
                        Err(_) => break,
                    };
                    let desc =
                        unsafe { output.GetDesc() }.map_err(|_| CaptureInitError::NoOutputs)?;
                    if desc.AttachedToDesktop.as_bool() {
                        attached.insert(desc.Monitor.0 as usize);
                        let output1: IDXGIOutput1 = match output.cast() {
                            Ok(output1) => output1,
                            Err(_) => {
                                output_index += 1;
                                continue;
                            }
                        };
                        let mut device = None;
                        let mut context = None;
                        let mut level = D3D_FEATURE_LEVEL(0);
                        let device_result = unsafe {
                            D3D11CreateDevice(
                                &adapter,
                                D3D_DRIVER_TYPE_UNKNOWN,
                                Default::default(),
                                // Desktop duplication surfaces are BGRA textures. Request the
                                // capability explicitly so WARP and older drivers do not reject
                                // the staging/copy path even when the default device flags omit it.
                                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                                None,
                                D3D11_SDK_VERSION,
                                Some(&mut device),
                                Some(&mut level),
                                Some(&mut context),
                            )
                        };
                        if let Err(error) = device_result {
                            let code = error.code();
                            if classify_init(code) == CaptureInitError::AccessDenied {
                                access_denied = true;
                            }
                            // Headless and software adapters can expose outputs but cannot
                            // create a duplication device. Keep enumerating real adapters.
                            output_index += 1;
                            continue;
                        }
                        let device = device.ok_or(CaptureInitError::DeviceUnavailable)?;
                        let context = context.ok_or(CaptureInitError::DeviceUnavailable)?;
                        let id = desc.Monitor.0 as usize as u64;
                        let dpi_percent = monitor_dpi(desc.Monitor);
                        outputs.insert(
                            id,
                            OutputCapture {
                                id,
                                bounds: desc.DesktopCoordinates,
                                dpi_percent,
                                rotation: rotation(desc.Rotation),
                                output: output1,
                                device,
                                context,
                            },
                        );
                    }
                    output_index += 1;
                }
                adapter_index += 1;
            }
            if outputs.is_empty() {
                return Err(if access_denied {
                    CaptureInitError::AccessDenied
                } else {
                    CaptureInitError::NoOutputs
                });
            }
            Ok(Self {
                outputs,
                factory,
                attached: attached.len(),
                trigger: None,
            })
        }

        pub const fn capability(&self) -> CaptureCapability {
            CaptureCapability::Available
        }

        /// Return the physical desktop topology observed while the duplication objects were
        /// created. Callers keep this value with the capture intent so a later generation cannot
        /// reuse the frame.
        pub fn topology(&self, generation: u64) -> DisplayTopology {
            DisplayTopology::new(
                generation,
                self.outputs
                    .values()
                    .map(|output| {
                        let width = (i64::from(output.bounds.right) - i64::from(output.bounds.left))
                            .max(0) as u32;
                        let height = (i64::from(output.bounds.bottom)
                            - i64::from(output.bounds.top))
                        .max(0) as u32;
                        DisplayOutput::new(
                            output.id,
                            fb_core::RectPx::new(
                                output.bounds.left,
                                output.bounds.top,
                                width,
                                height,
                            ),
                            output.dpi_percent,
                        )
                        .with_rotation(output.rotation)
                    })
                    .collect(),
            )
        }

        fn output_mut(&mut self, id: u64) -> Result<&mut OutputCapture, CaptureError> {
            self.outputs
                .get_mut(&id)
                .ok_or(CaptureError::DisplayUnavailable)
        }
    }

    fn frame_time(
        info: &DXGI_OUTDUPL_FRAME_INFO,
        trigger: i64,
        frequency: i64,
        start: MonoTime,
    ) -> Result<(MonoTime, bool), CaptureError> {
        use fb_image::FrameRejection;
        let rejected = |reason| CaptureError::FrameRejected(reason);
        if info.LastPresentTime == 0 {
            return Err(rejected(FrameRejection::CursorOnly));
        }
        if info.LastPresentTime <= trigger || frequency <= 0 {
            return Err(rejected(FrameRejection::Stale));
        }
        let ticks = (info.LastPresentTime - trigger) as u128;
        let elapsed = (ticks * 1000).div_ceil(frequency as u128);
        if elapsed > 1000 {
            return Err(CaptureError::TimedOut);
        }
        Ok((
            MonoTime::from_millis(start.as_millis().saturating_add(elapsed as u64)),
            info.ProtectedContentMaskedOut.as_bool(),
        ))
    }

    #[test]
    fn frame_metadata_rejects_mouse_and_prehide_but_keeps_masked_frames() {
        use fb_image::FrameRejection;
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let check = |info: &DXGI_OUTDUPL_FRAME_INFO| {
            frame_time(info, 1000, 10000, MonoTime::from_millis(30))
        };
        assert_eq!(
            check(&info),
            Err(CaptureError::FrameRejected(FrameRejection::CursorOnly))
        );
        info.LastPresentTime = 995;
        assert_eq!(
            check(&info),
            Err(CaptureError::FrameRejected(FrameRejection::Stale))
        );
        info.LastPresentTime = 1250;
        info.ProtectedContentMaskedOut = true.into();
        assert_eq!(check(&info), Ok((MonoTime::from_millis(55), true)));
        info.ProtectedContentMaskedOut = false.into();
        assert_eq!(check(&info), Ok((MonoTime::from_millis(55), false)));
    }

    #[test]
    fn denied_access_never_qualifies_as_a_masked_texture() {
        assert_eq!(
            classify_init(E_ACCESSDENIED),
            CaptureInitError::AccessDenied
        );
        assert_eq!(
            classify_capture(E_ACCESSDENIED),
            CaptureError::FrameRejected(fb_image::FrameRejection::ProtectedContent)
        );
    }

    #[test]
    #[ignore = "requires interactive Windows desktop; injects stale monitor count only"]
    fn live_topology_invalidation_and_rediscovery() {
        let mut source = DxgiFrameSource::discover().unwrap();
        source.validate_topology().unwrap();
        source.attached += 1;
        assert_eq!(
            source.validate_topology(),
            Err(CaptureError::TopologyChanged)
        );
        let mut fresh = DxgiFrameSource::discover().unwrap();
        fresh.validate_topology().unwrap();
        let display = fresh.topology(2).outputs[0];
        let id = CaptureId::new(2);
        fresh.prepare(id).unwrap();
        let frame = fresh
            .acquire(
                id,
                PhysicalTarget {
                    output: display.id,
                    rect_px: fb_core::RectPx::new(display.bounds_px.x, display.bounds_px.y, 32, 32),
                    rotation: display.rotation,
                },
                MonoTime::from_millis(0),
                2,
            )
            .unwrap();
        assert_eq!(frame.topology_generation, 2);
    }

    impl FrameSource for DxgiFrameSource {
        fn prepare(&mut self, capture: CaptureId) -> Result<(), CaptureError> {
            let mut origin = 0;
            unsafe { windows::Win32::System::Performance::QueryPerformanceCounter(&mut origin) }
                .map_err(|_| CaptureError::CaptureUnavailable)?;
            self.trigger = Some((capture, origin));
            Ok(())
        }
        fn acquire(
            &mut self,
            capture: CaptureId,
            target: PhysicalTarget,
            started_at: MonoTime,
            topology_generation: u64,
        ) -> Result<DesktopFrame, CaptureError> {
            let _dpi =
                super::PhysicalCoordinates::enter().ok_or(CaptureError::CaptureUnavailable)?;
            let (_, trigger) = self
                .trigger
                .take()
                .filter(|(id, _)| *id == capture)
                .ok_or(CaptureError::Cancelled)?;
            let mut frequency = 0;
            unsafe {
                windows::Win32::System::Performance::QueryPerformanceFrequency(&mut frequency)
            }
            .map_err(|_| CaptureError::CaptureUnavailable)?;
            self.validate_topology()?;
            let output = self.output_mut(target.output)?;
            if target.rotation != output.rotation {
                return Err(CaptureError::TopologyChanged);
            }
            // Create duplication only after the UI acknowledged hiding every surface.
            unsafe { windows::Win32::Graphics::Dwm::DwmFlush() }
                .map_err(|_| CaptureError::CaptureUnavailable)?;

            output.validate()?;
            let duplication = unsafe { output.output.DuplicateOutput(&output.device) }
                .map_err(|e| classify_capture(e.code()))?;
            // The first notification often contains only cursor metadata. Keep the
            // same duplication alive until a new desktop presentation arrives.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
            let first_present = std::time::Instant::now();
            let mut allow_fallback = true;
            let (resource, captured_at, protected_content) = loop {
                let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                if remaining.is_zero() {
                    return Err(CaptureError::TimedOut);
                }
                let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
                let mut resource: Option<IDXGIResource> = None;
                let wait = first_present_wait(first_present.elapsed(), remaining, allow_fallback);
                if let Err(e) = unsafe {
                    duplication.AcquireNextFrame(wait.as_millis() as u32, &mut info, &mut resource)
                } {
                    if allow_fallback && e.code() == DXGI_ERROR_WAIT_TIMEOUT {
                        drop(duplication);
                        let frame = monitor_frame(
                            output,
                            target,
                            started_at,
                            topology_generation,
                            trigger,
                            frequency,
                            deadline,
                        )?;
                        self.validate_topology()?;
                        return Ok(frame);
                    }
                    return Err(classify_capture(e.code()));
                }
                // A cursor-only notification is not a desktop presentation. Never switch
                // capture paths after observing a protected-content indication.
                allow_fallback &= !info.ProtectedContentMaskedOut.as_bool();
                let timing = if crate::interactive_session() {
                    frame_time(&info, trigger, frequency, started_at)
                } else {
                    Err(CaptureError::Cancelled)
                };
                match timing {
                    Ok((at, masked)) => break (resource, at, masked),
                    Err(error) => {
                        unsafe { duplication.ReleaseFrame() }
                            .map_err(|e| classify_capture(e.code()))?;
                        if !matches!(
                            error,
                            CaptureError::FrameRejected(
                                fb_image::FrameRejection::CursorOnly
                                    | fb_image::FrameRejection::Stale
                            )
                        ) {
                            return Err(error);
                        }
                        output.validate()?;
                    }
                }
            };
            let result = (|| {
                output.validate()?;
                let resource = resource.ok_or(CaptureError::CaptureUnavailable)?;
                let source: ID3D11Texture2D = resource
                    .cast()
                    .map_err(|_| CaptureError::CaptureUnavailable)?;
                read_texture(
                    output,
                    &source,
                    target,
                    captured_at,
                    topology_generation,
                    protected_content,
                )
            })();
            let release = unsafe { duplication.ReleaseFrame() };
            if release.is_err() && result.is_ok() {
                return Err(CaptureError::FrameRejected(
                    fb_image::FrameRejection::AccessLost,
                ));
            }
            self.validate_topology()?;
            result
        }
    }

    fn read_texture(
        output: &OutputCapture,
        source: &ID3D11Texture2D,
        target: PhysicalTarget,
        captured_at: MonoTime,
        topology_generation: u64,
        protected_content: bool,
    ) -> Result<DesktopFrame, CaptureError> {
        let mut source_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { source.GetDesc(&mut source_desc) };
        if source_desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            return Err(CaptureError::CaptureUnavailable);
        }
        // Do not retain the full desktop texture beyond this transaction.
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: source_desc.Width,
            Height: source_desc.Height,
            MipLevels: 1,
            ArraySize: 1,
            Format: source_desc.Format,
            SampleDesc: source_desc.SampleDesc,
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut staging = None;
        unsafe {
            output
                .device
                .CreateTexture2D(&staging_desc, None, Some(&mut staging))
        }
        .map_err(|_| CaptureError::CaptureUnavailable)?;
        let staging = staging.as_ref().ok_or(CaptureError::CaptureUnavailable)?;
        let src_resource: ID3D11Resource = source
            .cast()
            .map_err(|_| CaptureError::CaptureUnavailable)?;
        let dst_resource: ID3D11Resource = staging
            .cast()
            .map_err(|_| CaptureError::CaptureUnavailable)?;
        unsafe { output.context.CopyResource(&dst_resource, &src_resource) };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            output
                .context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
        }
        .map_err(|_| CaptureError::CaptureUnavailable)?;
        let frame = copy_crop(
            mapped,
            (source_desc.Width, source_desc.Height),
            output.bounds,
            target,
            captured_at,
            topology_generation,
            protected_content,
        );
        unsafe { output.context.Unmap(staging, 0) };
        frame
    }

    fn monitor_time(
        stamp: i64,
        trigger: i64,
        frequency: i64,
        start: MonoTime,
    ) -> Result<MonoTime, CaptureError> {
        // WGC timestamps are 100 ns QPC units. Compare before rounding to ms.
        let elapsed = i128::from(stamp) * i128::from(frequency) - i128::from(trigger) * 10_000_000;
        if elapsed <= 0 || frequency <= 0 {
            return Err(CaptureError::FrameRejected(fb_image::FrameRejection::Stale));
        }
        let ms = (elapsed as u128).div_ceil(frequency as u128 * 10_000);
        if ms > 1000 {
            return Err(CaptureError::TimedOut);
        }
        Ok(MonoTime::from_millis(
            start.as_millis().saturating_add(ms as u64),
        ))
    }

    #[test]
    fn monitor_time_compares_qpc_ticks_before_rounding() {
        let at = |stamp| monitor_time(stamp, 3000, 3_000_000, MonoTime::from_millis(42));
        assert_eq!(
            at(10_000),
            Err(CaptureError::FrameRejected(fb_image::FrameRejection::Stale))
        );
        assert_eq!(at(10_001), Ok(MonoTime::from_millis(43)));
        assert_eq!(at(10_010_000), Ok(MonoTime::from_millis(1042)));
        assert_eq!(at(10_010_001), Err(CaptureError::TimedOut));
    }

    fn first_present_wait(
        elapsed: std::time::Duration,
        remaining: std::time::Duration,
        allow_fallback: bool,
    ) -> std::time::Duration {
        if allow_fallback {
            remaining.min(std::time::Duration::from_millis(250).saturating_sub(elapsed))
        } else {
            remaining
        }
    }

    #[test]
    fn cursor_updates_do_not_consume_the_fallback_budget() {
        use std::time::Duration;
        let ms = Duration::from_millis;
        assert_eq!(first_present_wait(ms(0), ms(1000), true), ms(250));
        assert_eq!(first_present_wait(ms(240), ms(760), true), ms(10));
        assert_eq!(first_present_wait(ms(251), ms(749), true), ms(0));
        assert_eq!(first_present_wait(ms(251), ms(749), false), ms(749));
    }

    // Duplication can open but never signal a fresh desktop update.
    fn monitor_frame(
        output: &OutputCapture,
        target: PhysicalTarget,
        started_at: MonoTime,
        generation: u64,
        trigger: i64,
        frequency: i64,
        deadline: std::time::Instant,
    ) -> Result<DesktopFrame, CaptureError> {
        use windows::{
            Graphics::{
                Capture::*,
                DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
            },
            Win32::System::WinRT::{Direct3D11::*, Graphics::Capture::IGraphicsCaptureItemInterop},
        };
        output.validate()?;
        if !crate::interactive_session() {
            return Err(CaptureError::Cancelled);
        }
        let classify = |e: windows::core::Error| classify_capture(e.code());

        // Use windows-core's activation factory and implicit MTA. Tearing down
        // a per-frame apartment races the free-threaded pool on the next shot.
        if !GraphicsCaptureSession::IsSupported().map_err(classify)? {
            return Err(CaptureError::TimedOut);
        }
        let factory = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(classify)?;
        let monitor = unsafe { output.output.GetDesc() }
            .map_err(classify)?
            .Monitor;
        let item: GraphicsCaptureItem =
            unsafe { factory.CreateForMonitor(monitor) }.map_err(classify)?;
        let size = item.Size().map_err(classify)?;
        if size.Width != output.bounds.right - output.bounds.left
            || size.Height != output.bounds.bottom - output.bounds.top
        {
            return Err(CaptureError::TopologyChanged);
        }
        let dxgi: windows::Win32::Graphics::Dxgi::IDXGIDevice =
            output.device.cast().map_err(classify)?;
        let device: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
            .and_then(|v| v.cast())
            .map_err(classify)?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            1,
            size,
        )
        .map_err(classify)?;
        let session = pool.CreateCaptureSession(&item).map_err(classify)?;
        let result = (|| {
            session.SetIsCursorCaptureEnabled(false).map_err(classify)?;
            session.StartCapture().map_err(classify)?;
            while std::time::Instant::now() < deadline {
                let frame = match pool.TryGetNextFrame() {
                    Ok(f) => f,
                    Err(e) if e.code().is_ok() => {
                        std::thread::sleep(std::time::Duration::from_millis(4));
                        continue;
                    }
                    Err(e) => return Err(classify(e)),
                };
                if !crate::interactive_session() {
                    return Err(CaptureError::Cancelled);
                }
                output.validate()?;
                if frame.ContentSize().map_err(classify)? != size {
                    return Err(CaptureError::TopologyChanged);
                }
                let stamp = frame.SystemRelativeTime().map_err(classify)?.Duration;
                let captured_at = monitor_time(stamp, trigger, frequency, started_at)?;
                let access: IDirect3DDxgiInterfaceAccess =
                    frame.Surface().and_then(|v| v.cast()).map_err(classify)?;
                let texture: ID3D11Texture2D =
                    unsafe { access.GetInterface() }.map_err(classify)?;
                // Graphics Capture delivers desktop orientation, even on portrait monitors.
                return read_texture(
                    output,
                    &texture,
                    PhysicalTarget {
                        rotation: Rotation::Degrees0,
                        ..target
                    },
                    captured_at,
                    generation,
                    false,
                );
            }
            Err(CaptureError::TimedOut)
        })();
        let _ = session.Close();
        let _ = pool.Close();
        result
    }

    #[test]
    fn unrotated_crop_preserves_masked_pixels_and_skips_padding() {
        let mut bytes = [
            0u8, 0, 0, 255, 3, 2, 1, 255, 99, 99, 99, 99, 0, 0, 0, 255, 0, 0, 0, 255, 99, 99, 99,
            99,
        ];
        let frame = copy_crop(
            D3D11_MAPPED_SUBRESOURCE {
                pData: bytes.as_mut_ptr().cast(),
                RowPitch: 12,
                ..Default::default()
            },
            (2, 2),
            RECT {
                left: -2,
                top: 0,
                right: 0,
                bottom: 2,
            },
            PhysicalTarget {
                output: 1,
                rect_px: fb_core::RectPx::new(-1, 0, 1, 2),
                rotation: Rotation::Degrees0,
            },
            MonoTime::from_millis(1),
            1,
            true,
        )
        .unwrap();
        assert_eq!(frame.status, FrameStatus::ProtectedContent);
        assert_eq!(frame.rgba8, [1, 2, 3, 255, 0, 0, 0, 255]);
    }

    #[test]
    fn rotated_left_monitor_discards_row_padding_and_maps_bgra_to_rgba() {
        let mut pixels = [
            3u8, 2, 1, 255, 6, 5, 4, 255, 99, 99, 99, 99, 9, 8, 7, 255, 12, 11, 10, 255, 99, 99,
            99, 99, 15, 14, 13, 255, 18, 17, 16, 255, 99, 99, 99, 99,
        ];
        let mapped = D3D11_MAPPED_SUBRESOURCE {
            pData: pixels.as_mut_ptr().cast(),
            RowPitch: 12,
            ..Default::default()
        };
        let bounds = RECT {
            left: -3,
            top: 0,
            right: 0,
            bottom: 2,
        };
        let target = PhysicalTarget {
            output: 1,
            rect_px: fb_core::RectPx::new(-2, 0, 2, 2),
            rotation: Rotation::Degrees90,
        };
        let frame = copy_crop(
            mapped,
            (2, 3),
            bounds,
            target,
            MonoTime::from_millis(1),
            1,
            false,
        )
        .unwrap();
        assert_eq!(
            frame.rgba8,
            [7, 8, 9, 255, 1, 2, 3, 255, 10, 11, 12, 255, 4, 5, 6, 255]
        );
    }

    fn copy_crop(
        mapped: D3D11_MAPPED_SUBRESOURCE,
        (source_width, source_height): (u32, u32),
        bounds: RECT,
        target: PhysicalTarget,
        captured_at: MonoTime,
        topology_generation: u64,
        protected_content: bool,
    ) -> Result<DesktopFrame, CaptureError> {
        let rotation = target.rotation;
        let relative_x = i64::from(target.rect_px.x) - i64::from(bounds.left);
        let relative_y = i64::from(target.rect_px.y) - i64::from(bounds.top);
        let width = target.rect_px.width;
        let height = target.rect_px.height;
        if relative_x < 0 || relative_y < 0 || width == 0 || height == 0 {
            return Err(CaptureError::InvalidTarget);
        }
        let right = relative_x as u64 + u64::from(width);
        let bottom = relative_y as u64 + u64::from(height);
        let (display_width, display_height) = match rotation {
            Rotation::Degrees90 | Rotation::Degrees270 => (source_height, source_width),
            _ => (source_width, source_height),
        };
        if right > u64::from(display_width)
            || bottom > u64::from(display_height)
            || mapped.pData.is_null()
            || u64::from(mapped.RowPitch) < u64::from(source_width) * 4
        {
            return Err(CaptureError::InvalidTarget);
        }
        let row_pitch = mapped.RowPitch as usize;
        let source = mapped.pData as *const u8;
        let size = width
            .checked_mul(height)
            .and_then(|n| n.checked_mul(4))
            .ok_or(CaptureError::InvalidTarget)? as usize;
        let mut rgba = Vec::new();
        rgba.try_reserve_exact(size)
            .map_err(|_| CaptureError::CaptureUnavailable)?;
        rgba.resize(size, 0);
        for y in 0..height {
            if rotation == Rotation::Degrees0 {
                // Rows are contiguous except for the GPU pitch. Convert each row
                // without doing rotation and bounds arithmetic for every pixel.
                let start =
                    (relative_y as usize + y as usize) * row_pitch + relative_x as usize * 4;
                let stride = width as usize * 4;
                let dst = y as usize * stride;
                // SAFETY: the validated crop fits the mapped texture and its pitch.
                let row = unsafe { std::slice::from_raw_parts(source.add(start), stride) };
                let out = &mut rgba[dst..dst + stride];
                out.copy_from_slice(row);
                for pixel in out.as_chunks_mut::<4>().0 {
                    let [b, g, r, a] = *pixel;
                    *pixel = [r, g, b, a];
                }
                continue;
            }
            for x in 0..width {
                let px = relative_x as u32 + x;
                let py = relative_y as u32 + y;
                let (sx, sy) = match rotation {
                    Rotation::Degrees0 => (px, py),
                    Rotation::Degrees90 => (py, source_height - 1 - px),
                    Rotation::Degrees180 => (source_width - 1 - px, source_height - 1 - py),
                    Rotation::Degrees270 => (source_width - 1 - py, px),
                };
                let source_offset = sy as usize * row_pitch + sx as usize * 4;
                let pixel = unsafe { std::slice::from_raw_parts(source.add(source_offset), 4) };
                let (dx, dy) = (x, y);
                let destination = usize::try_from((dy * width + dx) * 4)
                    .map_err(|_| CaptureError::InvalidTarget)?;
                rgba[destination..destination + 4]
                    .copy_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
            }
        }
        Ok(DesktopFrame::new(
            width,
            height,
            rgba,
            captured_at,
            topology_generation,
            if protected_content {
                FrameStatus::ProtectedContent
            } else {
                FrameStatus::Ready
            },
        ))
    }

    fn rotation(value: DXGI_MODE_ROTATION) -> Rotation {
        match value {
            DXGI_MODE_ROTATION_IDENTITY => Rotation::Degrees0,
            DXGI_MODE_ROTATION_ROTATE90 => Rotation::Degrees90,
            DXGI_MODE_ROTATION_ROTATE180 => Rotation::Degrees180,
            DXGI_MODE_ROTATION_ROTATE270 => Rotation::Degrees270,
            _ => Rotation::Degrees0,
        }
    }

    fn monitor_dpi(monitor: windows::Win32::Graphics::Gdi::HMONITOR) -> u16 {
        query_monitor_dpi(monitor).unwrap_or(100)
    }

    pub(crate) fn query_monitor_dpi(
        monitor: windows::Win32::Graphics::Gdi::HMONITOR,
    ) -> Option<u16> {
        let mut dpi_x = 96_u32;
        let mut dpi_y = 96_u32;
        unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }.ok()?;
        let dpi = dpi_x.max(dpi_y);
        u16::try_from((u64::from(dpi) * 100 + 48) / 96)
            .ok()
            .filter(|v| *v > 0)
    }

    fn classify_init(code: windows::core::HRESULT) -> CaptureInitError {
        if code == E_ACCESSDENIED {
            CaptureInitError::AccessDenied
        } else {
            CaptureInitError::DeviceUnavailable
        }
    }

    fn classify_capture(code: windows::core::HRESULT) -> CaptureError {
        if code == DXGI_ERROR_WAIT_TIMEOUT {
            CaptureError::TimedOut
        } else if code == DXGI_ERROR_ACCESS_LOST {
            CaptureError::FrameRejected(fb_image::FrameRejection::AccessLost)
        } else if code == E_ACCESSDENIED {
            CaptureError::FrameRejected(fb_image::FrameRejection::ProtectedContent)
        } else {
            CaptureError::CaptureUnavailable
        }
    }

    pub use DxgiFrameSource as NativeFrameSource;
}

#[cfg(windows)]
pub use native::NativeFrameSource;

#[cfg(windows)]
pub(crate) use native::query_monitor_dpi;

#[cfg(windows)]
#[derive(Debug)]
pub struct WindowsCapture {
    source: native::NativeFrameSource,
}

#[cfg(windows)]
impl WindowsCapture {
    pub fn new() -> Result<Self, CaptureInitError> {
        Ok(Self {
            source: native::NativeFrameSource::discover()?,
        })
    }

    pub const fn capability(&self) -> CaptureCapability {
        self.source.capability()
    }

    pub fn pointer_output(&self) -> Result<u64, fb_image::CaptureError> {
        use windows::Win32::{
            Foundation::POINT,
            Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromPoint},
            UI::WindowsAndMessaging::GetCursorPos,
        };
        let _dpi =
            PhysicalCoordinates::enter().ok_or(fb_image::CaptureError::CaptureUnavailable)?;
        let mut point = POINT::default();
        unsafe { GetCursorPos(&mut point) }
            .map_err(|_| fb_image::CaptureError::DisplayUnavailable)?;
        let id = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONULL) }.0 as usize as u64;
        if id == 0 {
            Err(fb_image::CaptureError::DisplayUnavailable)
        } else {
            Ok(id)
        }
    }

    pub fn frame_source(&self) -> Result<&native::NativeFrameSource, CaptureInitError> {
        Ok(&self.source)
    }

    pub fn frame_source_mut(&mut self) -> Result<&mut native::NativeFrameSource, CaptureInitError> {
        Ok(&mut self.source)
    }

    pub fn topology(&self, generation: u64) -> fb_image::DisplayTopology {
        self.source.topology(generation)
    }
}

#[cfg(windows)]
impl fb_image::FrameSource for WindowsCapture {
    fn prepare(&mut self, capture: fb_core::CaptureId) -> Result<(), fb_image::CaptureError> {
        self.source.prepare(capture)
    }
    fn acquire(
        &mut self,
        capture: fb_core::CaptureId,
        target: fb_image::PhysicalTarget,
        started_at: fb_core::MonoTime,
        topology_generation: u64,
    ) -> Result<fb_image::DesktopFrame, fb_image::CaptureError> {
        self.source
            .acquire(capture, target, started_at, topology_generation)
    }
}

#[cfg(windows)]
impl fb_image::CaptureBackend for WindowsCapture {
    fn kind(&self) -> fb_image::BackendKind {
        fb_image::BackendKind::Dxgi
    }

    fn capabilities(&self) -> fb_image::BackendCapabilities {
        fb_image::BackendCapabilities {
            frame_capture: true,
            multi_monitor: true,
            topology: true,
            protected_content_reporting: true,
            permission_required: false,
        }
    }

    fn topology(
        &self,
        generation: u64,
    ) -> Result<fb_image::DisplayTopology, fb_image::BackendError> {
        Ok(self.topology(generation))
    }

    fn probe(&self) -> Result<(), fb_image::BackendError> {
        self.source
            .validate_topology()
            .map_err(|error| match error {
                fb_image::CaptureError::TopologyChanged => fb_image::BackendError::TopologyChanged,
                _ => fb_image::BackendError::DeviceUnavailable,
            })
    }
}
