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
mod native {
    use super::{CaptureCapability, CaptureInitError};
    use fb_core::{CaptureId, MonoTime};
    use fb_image::{
        CaptureError, DesktopFrame, DisplayOutput, DisplayTopology, FrameSource, FrameStatus,
        PhysicalTarget, Rotation,
    };
    use std::collections::BTreeMap;
    use windows::Win32::Foundation::{E_ACCESSDENIED, E_FAIL, RECT};
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL};
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_FLAG, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
        D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, D3D11CreateDevice,
        ID3D11Device, ID3D11DeviceContext, ID3D11Resource, ID3D11Texture2D,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION, DXGI_MODE_ROTATION_IDENTITY,
        DXGI_MODE_ROTATION_ROTATE90, DXGI_MODE_ROTATION_ROTATE180, DXGI_MODE_ROTATION_ROTATE270,
    };
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_INVALID_CALL,
        DXGI_ERROR_UNSUPPORTED, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, IDXGIOutput1,
        IDXGIOutputDuplication, IDXGIResource,
    };
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows::core::Interface;

    #[derive(Debug)]
    struct OutputCapture {
        id: u64,
        bounds: RECT,
        dpi_percent: u16,
        rotation: Rotation,
        duplication: IDXGIOutputDuplication,
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        staging: Option<ID3D11Texture2D>,
        staging_size: (u32, u32),
    }

    #[derive(Debug)]
    pub struct DxgiFrameSource {
        outputs: BTreeMap<u64, OutputCapture>,
    }

    impl DxgiFrameSource {
        pub fn discover() -> Result<Self, CaptureInitError> {
            let factory =
                unsafe { CreateDXGIFactory1::<windows::Win32::Graphics::Dxgi::IDXGIFactory1>() }
                    .map_err(|_| CaptureInitError::DeviceUnavailable)?;
            let mut outputs = BTreeMap::new();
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
                        let output1: IDXGIOutput1 = output
                            .cast()
                            .map_err(|_| CaptureInitError::DeviceUnavailable)?;
                        let mut device = None;
                        let mut context = None;
                        let mut level = D3D_FEATURE_LEVEL(0);
                        unsafe {
                            D3D11CreateDevice(
                                &adapter,
                                D3D_DRIVER_TYPE_UNKNOWN,
                                Default::default(),
                                D3D11_CREATE_DEVICE_FLAG(0),
                                None,
                                D3D11_SDK_VERSION,
                                Some(&mut device),
                                Some(&mut level),
                                Some(&mut context),
                            )
                        }
                        .map_err(|error| classify_init(error.code()))?;
                        let device = device.ok_or(CaptureInitError::DeviceUnavailable)?;
                        let context = context.ok_or(CaptureInitError::DeviceUnavailable)?;
                        let duplication = unsafe { output1.DuplicateOutput(&device) }
                            .map_err(|error| classify_init(error.code()))?;
                        let id = desc.Monitor.0 as usize as u64;
                        let dpi_percent = monitor_dpi(desc.Monitor);
                        outputs.insert(
                            id,
                            OutputCapture {
                                id,
                                bounds: desc.DesktopCoordinates,
                                dpi_percent,
                                rotation: rotation(desc.Rotation),
                                duplication,
                                device,
                                context,
                                staging: None,
                                staging_size: (0, 0),
                            },
                        );
                    }
                    output_index += 1;
                }
                adapter_index += 1;
            }
            if outputs.is_empty() {
                return Err(CaptureInitError::NoOutputs);
            }
            Ok(Self { outputs })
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

    impl FrameSource for DxgiFrameSource {
        fn acquire(
            &mut self,
            _capture: CaptureId,
            target: PhysicalTarget,
            started_at: MonoTime,
            topology_generation: u64,
        ) -> Result<DesktopFrame, CaptureError> {
            let output = self.output_mut(target.output)?;
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource: Option<IDXGIResource> = None;
            let acquire = unsafe {
                output
                    .duplication
                    .AcquireNextFrame(1_000, &mut info, &mut resource)
            };
            if let Err(error) = acquire {
                return Err(classify_capture(error.code()));
            }
            let result = (|| {
                let resource = resource.ok_or(CaptureError::CaptureUnavailable)?;
                let source: ID3D11Texture2D = resource
                    .cast()
                    .map_err(|_| CaptureError::CaptureUnavailable)?;
                let mut source_desc = D3D11_TEXTURE2D_DESC::default();
                unsafe { source.GetDesc(&mut source_desc) };
                if source_desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
                    return Err(CaptureError::CaptureUnavailable);
                }
                if output.staging_size != (source_desc.Width, source_desc.Height) {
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
                    output.staging = staging;
                    output.staging_size = (source_desc.Width, source_desc.Height);
                }
                let staging = output
                    .staging
                    .as_ref()
                    .ok_or(CaptureError::CaptureUnavailable)?;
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
                    source_desc.Width,
                    source_desc.Height,
                    output.bounds,
                    target,
                    output.rotation,
                    started_at,
                    topology_generation,
                );
                unsafe { output.context.Unmap(staging, 0) };
                frame
            })();
            let release = unsafe { output.duplication.ReleaseFrame() };
            if release.is_err() && result.is_ok() {
                return Err(CaptureError::FrameRejected(
                    fb_image::FrameRejection::AccessLost,
                ));
            }
            result
        }
    }

    fn copy_crop(
        mapped: D3D11_MAPPED_SUBRESOURCE,
        source_width: u32,
        source_height: u32,
        bounds: RECT,
        target: PhysicalTarget,
        rotation: Rotation,
        started_at: MonoTime,
        topology_generation: u64,
    ) -> Result<DesktopFrame, CaptureError> {
        let relative_x = i64::from(target.rect_px.x) - i64::from(bounds.left);
        let relative_y = i64::from(target.rect_px.y) - i64::from(bounds.top);
        let width = target.rect_px.width;
        let height = target.rect_px.height;
        if relative_x < 0 || relative_y < 0 || width == 0 || height == 0 {
            return Err(CaptureError::InvalidTarget);
        }
        let right = relative_x as u64 + u64::from(width);
        let bottom = relative_y as u64 + u64::from(height);
        if right > u64::from(source_width) || bottom > u64::from(source_height) {
            return Err(CaptureError::InvalidTarget);
        }
        let row_pitch = mapped.RowPitch as usize;
        let source = mapped.pData as *const u8;
        let mut rgba = vec![
            0_u8;
            usize::try_from(u64::from(width) * u64::from(height) * 4)
                .map_err(|_| CaptureError::InvalidTarget)?
        ];
        for y in 0..height {
            for x in 0..width {
                let source_offset = (relative_y as usize + y as usize) * row_pitch
                    + (relative_x as usize + x as usize) * 4;
                let pixel = unsafe { std::slice::from_raw_parts(source.add(source_offset), 4) };
                // `PhysicalTarget` is already expressed in the desktop's physical orientation.
                // DXGI duplication exposes that same orientation, so rotation affects target
                // geometry in fb-image and does not require a second pixel transform here.
                let _ = rotation;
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
            MonoTime::from_millis(started_at.as_millis().saturating_add(1)),
            topology_generation,
            FrameStatus::Ready,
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
        let mut dpi_x = 96_u32;
        let mut dpi_y = 96_u32;
        let _ = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
        let dpi = dpi_x.max(dpi_y);
        u16::try_from((u64::from(dpi) * 100 + 48) / 96).unwrap_or(100)
    }

    fn classify_init(code: windows::core::HRESULT) -> CaptureInitError {
        if code == E_ACCESSDENIED {
            CaptureInitError::AccessDenied
        } else if code == DXGI_ERROR_UNSUPPORTED || code == E_FAIL {
            CaptureInitError::DeviceUnavailable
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
        } else if code == DXGI_ERROR_INVALID_CALL {
            CaptureError::CaptureUnavailable
        } else {
            CaptureError::CaptureUnavailable
        }
    }

    pub use DxgiFrameSource as NativeFrameSource;
}

#[cfg(windows)]
pub use native::NativeFrameSource;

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
