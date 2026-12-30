//! Windows DXGI Desktop Duplication and WGC fallback capture implementation.

use super::{CaptureCapability, CaptureInitError};
use fb_core::{CaptureId, MonoTime};
use fb_image::{
    CaptureError, DesktopFrame, DisplayOutput, DisplayTopology, FrameSource, FrameStatus,
    PhysicalTarget, Rotation,
};
use std::collections::BTreeMap;
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
    DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SDR_WHITE_LEVEL,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes,
    QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows::Win32::Foundation::{E_ACCESSDENIED, ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Resource, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709, DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020,
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_MODE_ROTATION,
    DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_ROTATE90, DXGI_MODE_ROTATION_ROTATE180,
    DXGI_MODE_ROTATION_ROTATE270,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
    IDXGIOutput1, IDXGIOutput5, IDXGIOutput6, IDXGIOutputDuplication, IDXGIResource,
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
        let desc = unsafe { self.output.GetDesc() }.map_err(|_| CaptureError::TopologyChanged)?;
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
        let _dpi = super::PhysicalCoordinates::enter().ok_or(CaptureError::CaptureUnavailable)?;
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
                let desc = unsafe { output.GetDesc() }.map_err(|_| CaptureInitError::NoOutputs)?;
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
        // Warm up WinRT Graphics Capture and HDR LUT during discovery so the very first
        // screenshot does not burn cold DLL/table initialization inside the capture deadline.
        let _ = windows::Graphics::Capture::GraphicsCaptureSession::IsSupported();
        for output in outputs.values() {
            if let OutputColorProfile::Hdr { sdr_white_scale } =
                query_output_color_profile(&output.output)
            {
                let _ = cached_scrgb_f16_srgb_lut(sdr_white_scale);
            }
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
                    let height = (i64::from(output.bounds.bottom) - i64::from(output.bounds.top))
                        .max(0) as u32;
                    DisplayOutput::new(
                        output.id,
                        fb_core::RectPx::new(output.bounds.left, output.bounds.top, width, height),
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
    let check =
        |info: &DXGI_OUTDUPL_FRAME_INFO| frame_time(info, 1000, 10000, MonoTime::from_millis(30));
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
        let _dpi = super::PhysicalCoordinates::enter().ok_or(CaptureError::CaptureUnavailable)?;
        let (_, trigger) = self
            .trigger
            .take()
            .filter(|(id, _)| *id == capture)
            .ok_or(CaptureError::Cancelled)?;
        let mut frequency = 0;
        unsafe { windows::Win32::System::Performance::QueryPerformanceFrequency(&mut frequency) }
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
        let color_profile = query_output_color_profile(&output.output);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        let duplication = match create_duplication(output, color_profile) {
            Ok(duplication) => duplication,
            Err(e) if e.code() == E_ACCESSDENIED => return Err(classify_capture(e.code())),
            Err(_) => {
                let frame = monitor_frame(
                    output,
                    color_profile,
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
        };
        // The first notification often contains only cursor metadata. Keep the
        // same duplication alive until a new desktop presentation arrives.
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
                        color_profile,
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
                            fb_image::FrameRejection::CursorOnly | fb_image::FrameRejection::Stale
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
                color_profile,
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

#[derive(Debug, Clone, Copy, PartialEq)]
enum OutputColorProfile {
    Sdr,
    /// Windows HDR composition (scRGB linear FP16 where 1.0 = 80 nits and SDR white sits
    /// at `sdr_white_scale = SDRWhiteLevel / 1000.0`).
    Hdr {
        sdr_white_scale: f32,
    },
}

impl OutputColorProfile {
    const fn is_hdr(self) -> bool {
        matches!(self, Self::Hdr { .. })
    }

    const fn sdr_white_scale(self) -> f32 {
        match self {
            Self::Sdr => 1.0,
            Self::Hdr { sdr_white_scale } => sdr_white_scale,
        }
    }
}

fn create_duplication(
    output: &OutputCapture,
    color_profile: OutputColorProfile,
) -> windows::core::Result<IDXGIOutputDuplication> {
    if color_profile.is_hdr()
        && let Ok(output5) = output.output.cast::<IDXGIOutput5>()
    {
        let formats = [DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_B8G8R8A8_UNORM];
        if let Ok(duplication) = unsafe { output5.DuplicateOutput1(&output.device, 0, &formats) } {
            return Ok(duplication);
        }
    }
    unsafe { output.output.DuplicateOutput(&output.device) }
}

fn query_output_color_profile(output: &IDXGIOutput1) -> OutputColorProfile {
    let dxgi_hdr = output
        .cast::<IDXGIOutput6>()
        .ok()
        .and_then(|output6| unsafe { output6.GetDesc1().ok() })
        .is_some_and(|desc| {
            matches!(
                desc.ColorSpace,
                DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020
                    | DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709
            )
        });

    let device_name = match unsafe { output.GetDesc() } {
        Ok(desc) => desc.DeviceName,
        Err(_) => {
            return if dxgi_hdr {
                OutputColorProfile::Hdr {
                    sdr_white_scale: 1.0,
                }
            } else {
                OutputColorProfile::Sdr
            };
        }
    };

    if let Some((display_hdr, sdr_white_scale)) = query_display_config_color(&device_name) {
        if dxgi_hdr || display_hdr {
            return OutputColorProfile::Hdr { sdr_white_scale };
        }
        return OutputColorProfile::Sdr;
    }

    if dxgi_hdr {
        OutputColorProfile::Hdr {
            sdr_white_scale: 1.0,
        }
    } else {
        OutputColorProfile::Sdr
    }
}

fn query_display_config_color(device_name: &[u16; 32]) -> Option<(bool, f32)> {
    let target_name = wide_str_slice(device_name);
    if target_name.is_empty() {
        return None;
    }

    let mut paths = Vec::new();
    let mut modes = Vec::new();
    for _ in 0..2 {
        let mut path_count = 0_u32;
        let mut mode_count = 0_u32;
        let status = unsafe {
            GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
        };
        if status != ERROR_SUCCESS || path_count == 0 {
            return None;
        }
        paths.resize(path_count as usize, DISPLAYCONFIG_PATH_INFO::default());
        modes.resize(mode_count as usize, DISPLAYCONFIG_MODE_INFO::default());
        let status = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                None,
            )
        };
        if status == ERROR_SUCCESS {
            paths.truncate(path_count as usize);
            break;
        }
        if status != ERROR_INSUFFICIENT_BUFFER {
            return None;
        }
    }

    for path in &paths {
        let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                adapterId: path.sourceInfo.adapterId,
                id: path.sourceInfo.id,
            },
            ..Default::default()
        };
        let src_ok = unsafe {
            DisplayConfigGetDeviceInfo(&mut src.header as *mut DISPLAYCONFIG_DEVICE_INFO_HEADER)
        } == 0;
        if !src_ok || wide_str_slice(&src.viewGdiDeviceName) != target_name {
            continue;
        }

        let mut adv = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
                size: std::mem::size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>() as u32,
                adapterId: path.targetInfo.adapterId,
                id: path.targetInfo.id,
            },
            ..Default::default()
        };
        let adv_ok = unsafe {
            DisplayConfigGetDeviceInfo(&mut adv.header as *mut DISPLAYCONFIG_DEVICE_INFO_HEADER)
        } == 0;
        let adv_bits = if adv_ok {
            unsafe { adv.Anonymous.value }
        } else {
            0
        };
        // Bit 1: advancedColorEnabled (HDR active); Bit 2: wideColorEnforced (Windows 11 ACM).
        let hdr_enabled = (adv_bits & 0b10) != 0 && (adv_bits & 0b100) == 0;

        let mut sdr = DISPLAYCONFIG_SDR_WHITE_LEVEL {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                size: std::mem::size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32,
                adapterId: path.targetInfo.adapterId,
                id: path.targetInfo.id,
            },
            ..Default::default()
        };
        let sdr_ok = unsafe {
            DisplayConfigGetDeviceInfo(&mut sdr.header as *mut DISPLAYCONFIG_DEVICE_INFO_HEADER)
        } == 0;
        let sdr_white_scale = if sdr_ok && sdr.SDRWhiteLevel > 0 {
            (sdr.SDRWhiteLevel as f32 / 1000.0).clamp(0.5, 16.0)
        } else {
            1.0
        };
        return Some((hdr_enabled, sdr_white_scale));
    }
    None
}

fn wide_str_slice(buf: &[u16]) -> &[u16] {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    &buf[..end]
}

fn read_texture(
    output: &OutputCapture,
    source: &ID3D11Texture2D,
    color_profile: OutputColorProfile,
    target: PhysicalTarget,
    captured_at: MonoTime,
    topology_generation: u64,
    protected_content: bool,
) -> Result<DesktopFrame, CaptureError> {
    let mut source_desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { source.GetDesc(&mut source_desc) };
    if source_desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
        && source_desc.Format != DXGI_FORMAT_R16G16B16A16_FLOAT
    {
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
    let frame = if source_desc.Format == DXGI_FORMAT_R16G16B16A16_FLOAT {
        copy_crop_scrgb_f16(
            mapped,
            (source_desc.Width, source_desc.Height),
            output.bounds,
            target,
            color_profile.sdr_white_scale(),
            captured_at,
            topology_generation,
            protected_content,
        )
    } else {
        copy_crop(
            mapped,
            (source_desc.Width, source_desc.Height),
            output.bounds,
            target,
            captured_at,
            topology_generation,
            protected_content,
        )
    };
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
        remaining.min(std::time::Duration::from_millis(35).saturating_sub(elapsed))
    } else {
        remaining
    }
}

#[test]
fn cursor_updates_do_not_consume_the_fallback_budget() {
    use std::time::Duration;
    let ms = Duration::from_millis;
    assert_eq!(first_present_wait(ms(0), ms(1000), true), ms(35));
    assert_eq!(first_present_wait(ms(25), ms(975), true), ms(10));
    assert_eq!(first_present_wait(ms(36), ms(964), true), ms(0));
    assert_eq!(first_present_wait(ms(36), ms(964), false), ms(964));
}

// Duplication can open but never signal a fresh desktop update.
#[allow(clippy::too_many_arguments)]
fn monitor_frame(
    output: &OutputCapture,
    color_profile: OutputColorProfile,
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
    let pool = if color_profile.is_hdr() {
        Direct3D11CaptureFramePool::CreateFreeThreaded(
            &device,
            DirectXPixelFormat::R16G16B16A16Float,
            1,
            size,
        )
        .or_else(|_| {
            Direct3D11CaptureFramePool::CreateFreeThreaded(
                &device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                1,
                size,
            )
        })
    } else {
        Direct3D11CaptureFramePool::CreateFreeThreaded(
            &device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            1,
            size,
        )
    }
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
            let captured_at = match monitor_time(stamp, trigger, frequency, started_at) {
                Ok(at) => at,
                // All hidden surfaces already acknowledged hiding and DwmFlush() +
                // first_present_wait completed before WGC started. On a static desktop
                // WGC delivers one post-flush snapshot whose timestamp predates `trigger`
                // and will not emit a second frame; accept it instead of timing out.
                Err(CaptureError::FrameRejected(fb_image::FrameRejection::Stale)) => {
                    MonoTime::from_millis(started_at.as_millis().saturating_add(1))
                }
                Err(error) => return Err(error),
            };
            let access: IDirect3DDxgiInterfaceAccess =
                frame.Surface().and_then(|v| v.cast()).map_err(classify)?;
            let texture: ID3D11Texture2D = unsafe { access.GetInterface() }.map_err(classify)?;
            // Graphics Capture delivers desktop orientation, even on portrait monitors.
            return read_texture(
                output,
                &texture,
                color_profile,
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
        0u8, 0, 0, 255, 3, 2, 1, 255, 99, 99, 99, 99, 0, 0, 0, 255, 0, 0, 0, 255, 99, 99, 99, 99,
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
        3u8, 2, 1, 255, 6, 5, 4, 255, 99, 99, 99, 99, 9, 8, 7, 255, 12, 11, 10, 255, 99, 99, 99,
        99, 15, 14, 13, 255, 18, 17, 16, 255, 99, 99, 99, 99,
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

struct CropLayout {
    relative_x: u32,
    relative_y: u32,
    width: u32,
    height: u32,
    source_width: u32,
    source_height: u32,
    row_pitch: usize,
    rotation: Rotation,
}

fn validate_crop_layout(
    mapped: D3D11_MAPPED_SUBRESOURCE,
    (source_width, source_height): (u32, u32),
    bounds: RECT,
    target: PhysicalTarget,
    bytes_per_pixel: u64,
) -> Result<CropLayout, CaptureError> {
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
        || u64::from(mapped.RowPitch) < u64::from(source_width) * bytes_per_pixel
    {
        return Err(CaptureError::InvalidTarget);
    }
    Ok(CropLayout {
        relative_x: relative_x as u32,
        relative_y: relative_y as u32,
        width,
        height,
        source_width,
        source_height,
        row_pitch: mapped.RowPitch as usize,
        rotation,
    })
}

fn allocate_rgba_buffer(width: u32, height: u32) -> Result<Vec<u8>, CaptureError> {
    let size = width
        .checked_mul(height)
        .and_then(|n| n.checked_mul(4))
        .ok_or(CaptureError::InvalidTarget)? as usize;
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(size)
        .map_err(|_| CaptureError::CaptureUnavailable)?;
    rgba.resize(size, 0);
    Ok(rgba)
}

fn copy_crop(
    mapped: D3D11_MAPPED_SUBRESOURCE,
    source_size: (u32, u32),
    bounds: RECT,
    target: PhysicalTarget,
    captured_at: MonoTime,
    topology_generation: u64,
    protected_content: bool,
) -> Result<DesktopFrame, CaptureError> {
    let layout = validate_crop_layout(mapped, source_size, bounds, target, 4)?;
    let source = mapped.pData as *const u8;
    let mut rgba = allocate_rgba_buffer(layout.width, layout.height)?;
    for y in 0..layout.height {
        if layout.rotation == Rotation::Degrees0 {
            // Rows are contiguous except for the GPU pitch. Convert each row
            // without doing rotation and bounds arithmetic for every pixel.
            let start = (layout.relative_y as usize + y as usize) * layout.row_pitch
                + layout.relative_x as usize * 4;
            let stride = layout.width as usize * 4;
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
        for x in 0..layout.width {
            let px = layout.relative_x + x;
            let py = layout.relative_y + y;
            let (sx, sy) = match layout.rotation {
                Rotation::Degrees0 => (px, py),
                Rotation::Degrees90 => (py, layout.source_height - 1 - px),
                Rotation::Degrees180 => {
                    (layout.source_width - 1 - px, layout.source_height - 1 - py)
                }
                Rotation::Degrees270 => (layout.source_width - 1 - py, px),
            };
            let source_offset = sy as usize * layout.row_pitch + sx as usize * 4;
            let pixel = unsafe { std::slice::from_raw_parts(source.add(source_offset), 4) };
            let destination = usize::try_from((y * layout.width + x) * 4)
                .map_err(|_| CaptureError::InvalidTarget)?;
            rgba[destination..destination + 4]
                .copy_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
        }
    }
    Ok(DesktopFrame::new(
        layout.width,
        layout.height,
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

/// Convert an IEEE-754 binary16 (FP16) bit pattern to `f32`.
fn f16_bits_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits >> 15);
    let exp = u32::from((bits >> 10) & 0x1F);
    let mant = u32::from(bits & 0x03FF);
    if exp == 0 {
        if mant == 0 {
            return f32::from_bits(sign << 31);
        }
        let value = (mant as f32) * (1.0_f32 / 16_777_216.0_f32);
        return if sign != 0 { -value } else { value };
    }
    if exp == 31 {
        let f32_bits = (sign << 31) | 0x7F80_0000 | (mant << 13);
        return f32::from_bits(f32_bits);
    }
    let f32_bits = (sign << 31) | ((exp + 112) << 23) | (mant << 13);
    f32::from_bits(f32_bits)
}

/// Encode a normalized linear sRGB channel `[0.0, 1.0]` to 8-bit sRGB (IEC 61966-2-1).
fn linear_to_srgb_u8(linear: f32) -> u8 {
    if !linear.is_finite() || linear <= 0.0 {
        return 0;
    }
    if linear >= 1.0 {
        return 255;
    }
    let srgb = if linear <= 0.003_130_8 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    };
    (srgb * 255.0 + 0.5).clamp(0.0, 255.0) as u8
}

/// Precompute a 64 KiB branchless table mapping every FP16 bit pattern (`0x0000..=0xFFFF`)
/// in scRGB linear space (`1.0 = 80 nits`, SDR white = `sdr_white_scale`) to sRGB `u8`.
/// Negative and NaN bit patterns map to `0`; `+Inf` maps to `255`.
fn build_scrgb_f16_srgb_lut(sdr_white_scale: f32) -> Box<[u8; 65_536]> {
    let inv_white = 1.0 / sdr_white_scale.max(0.5);
    let mut lut = vec![0_u8; 65_536].into_boxed_slice();
    for (bits, slot) in lut.iter_mut().take(0x7C01).enumerate() {
        let bits = bits as u16;
        if bits == 0x7C00 {
            *slot = 255;
            continue;
        }
        let linear = f16_bits_to_f32(bits) * inv_white;
        *slot = linear_to_srgb_u8(linear);
    }
    lut.try_into().expect("LUT length is 65536")
}

#[inline]
fn lookup_scrgb_f16(lut: &[u8; 65_536], bits: u16) -> u8 {
    lut[bits as usize]
}

type ScrgbLutEntry = (u32, std::sync::Arc<[u8; 65_536]>);

fn cached_scrgb_f16_srgb_lut(sdr_white_scale: f32) -> std::sync::Arc<[u8; 65_536]> {
    use std::sync::{Arc, Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<Option<ScrgbLutEntry>>> = OnceLock::new();
    let key = sdr_white_scale.max(0.5).to_bits();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock()
        && let Some((cached_key, lut)) = guard.as_ref()
        && *cached_key == key
    {
        return Arc::clone(lut);
    }
    let built: Arc<[u8; 65_536]> = Arc::from(build_scrgb_f16_srgb_lut(sdr_white_scale));
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((key, Arc::clone(&built)));
    }
    built
}

/// Convert one unrotated row of `width` FP16 RGBA pixels to RGBA8 using the branchless 64 KiB LUT.
///
/// # Safety
/// - `src` must be valid for reading `width * 8` bytes.
/// - `dst` must be valid for writing `width * 4` bytes without aliasing `src`.
/// - `lut` must point to a 65,536-byte lookup table.
unsafe fn convert_scrgb_f16_row(src: *const u8, dst: *mut u8, width: usize, lut: *const u8) {
    let mut s = src as *const u16;
    let mut d = dst as *mut u32;
    let end = unsafe { d.add(width) };
    while d < end {
        let r = unsafe { *lut.add(std::ptr::read_unaligned(s) as usize) };
        let g = unsafe { *lut.add(std::ptr::read_unaligned(s.add(1)) as usize) };
        let b = unsafe { *lut.add(std::ptr::read_unaligned(s.add(2)) as usize) };
        // Desktop frames are opaque; DWM FP16 surfaces may leave alpha undefined.
        unsafe {
            std::ptr::write_unaligned(d, u32::from_ne_bytes([r, g, b, 255]));
            s = s.add(4);
            d = d.add(1);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn copy_crop_scrgb_f16(
    mapped: D3D11_MAPPED_SUBRESOURCE,
    source_size: (u32, u32),
    bounds: RECT,
    target: PhysicalTarget,
    sdr_white_scale: f32,
    captured_at: MonoTime,
    topology_generation: u64,
    protected_content: bool,
) -> Result<DesktopFrame, CaptureError> {
    let layout = validate_crop_layout(mapped, source_size, bounds, target, 8)?;
    let lut = cached_scrgb_f16_srgb_lut(sdr_white_scale);
    let source = mapped.pData as *const u8;
    let mut rgba = allocate_rgba_buffer(layout.width, layout.height)?;
    if layout.rotation == Rotation::Degrees0 {
        let width = layout.width as usize;
        let height = layout.height as usize;
        let dst_stride = width * 4;
        let row_pitch = layout.row_pitch;
        let base_src = unsafe {
            source.add(layout.relative_y as usize * row_pitch + layout.relative_x as usize * 8)
        } as usize;
        let lut_addr = lut.as_ptr() as usize;
        let threads = if width.saturating_mul(height) >= 262_144 {
            std::thread::available_parallelism()
                .map(usize::from)
                .unwrap_or(4)
                .clamp(1, 8)
        } else {
            1
        };
        if threads > 1 {
            let rows_per_band = height.div_ceil(threads).max(1);
            let band_bytes = rows_per_band * dst_stride;
            std::thread::scope(|scope| {
                for (band_idx, band) in rgba.chunks_mut(band_bytes).enumerate() {
                    let y_start = band_idx * rows_per_band;
                    let band_rows = band.len() / dst_stride;
                    scope.spawn(move || {
                        let lut_ptr = lut_addr as *const u8;
                        for row_offset in 0..band_rows {
                            let src_row =
                                (base_src + (y_start + row_offset) * row_pitch) as *const u8;
                            // SAFETY: validated crop bounds fit the mapped staging texture and
                            // `band` owns disjoint rows of `rgba` for the duration of the scope.
                            unsafe {
                                convert_scrgb_f16_row(
                                    src_row,
                                    band.as_mut_ptr().add(row_offset * dst_stride),
                                    width,
                                    lut_ptr,
                                );
                            }
                        }
                    });
                }
            });
        } else {
            let lut_ptr = lut.as_ptr();
            for y in 0..height {
                let src_row = (base_src + y * row_pitch) as *const u8;
                // SAFETY: validated crop bounds fit the mapped staging texture and `rgba`.
                unsafe {
                    convert_scrgb_f16_row(
                        src_row,
                        rgba.as_mut_ptr().add(y * dst_stride),
                        width,
                        lut_ptr,
                    );
                }
            }
        }
    } else {
        for y in 0..layout.height {
            for x in 0..layout.width {
                let px = layout.relative_x + x;
                let py = layout.relative_y + y;
                let (sx, sy) = match layout.rotation {
                    Rotation::Degrees0 => (px, py),
                    Rotation::Degrees90 => (py, layout.source_height - 1 - px),
                    Rotation::Degrees180 => {
                        (layout.source_width - 1 - px, layout.source_height - 1 - py)
                    }
                    Rotation::Degrees270 => (layout.source_width - 1 - py, px),
                };
                let source_offset = sy as usize * layout.row_pitch + sx as usize * 8;
                let src_px = unsafe { std::slice::from_raw_parts(source.add(source_offset), 8) };
                let r = u16::from_le_bytes([src_px[0], src_px[1]]);
                let g = u16::from_le_bytes([src_px[2], src_px[3]]);
                let b = u16::from_le_bytes([src_px[4], src_px[5]]);
                let destination = usize::try_from((y * layout.width + x) * 4)
                    .map_err(|_| CaptureError::InvalidTarget)?;
                rgba[destination..destination + 4].copy_from_slice(&[
                    lookup_scrgb_f16(&lut, r),
                    lookup_scrgb_f16(&lut, g),
                    lookup_scrgb_f16(&lut, b),
                    255,
                ]);
            }
        }
    }
    Ok(DesktopFrame::new(
        layout.width,
        layout.height,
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

#[test]
fn scrgb_f16_normalization_recovers_sdr_white_and_midgray_without_clipping() {
    // IEEE-754 f16 bit patterns:
    // 0.0 = 0x0000, -0.5 = 0xB800, 3.0 = 0x4200, 0.6475 ≈ 0.21586 * 3.0 = 0x392E,
    // 2.6875 ≈ 0.896 * 3.0 (#F3F3F3) = 0x4160, 6.0 (HDR highlight) = 0x4600, NaN = 0x7E00.
    assert_eq!(f16_bits_to_f32(0x0000), 0.0);
    assert_eq!(f16_bits_to_f32(0x3C00), 1.0);
    assert_eq!(f16_bits_to_f32(0x4200), 3.0);
    assert_eq!(f16_bits_to_f32(0xB800), -0.5);

    let lut = build_scrgb_f16_srgb_lut(3.0);
    // SDR black and negative wide-gamut values map to 0.
    assert_eq!(lookup_scrgb_f16(&lut, 0x0000), 0);
    assert_eq!(lookup_scrgb_f16(&lut, 0xB800), 0);
    assert_eq!(lookup_scrgb_f16(&lut, 0x7E00), 0);
    // SDR white at 240 nits (3.0) maps cleanly to 255.
    assert_eq!(lookup_scrgb_f16(&lut, 0x4200), 255);
    // True HDR highlight (480 nits = 6.0) saturates cleanly to 255 without wrapping.
    assert_eq!(lookup_scrgb_f16(&lut, 0x4600), 255);
    // SDR mid-gray (sRGB 128 => linear ~0.21586 => 0.6476 at 3.0x white level).
    let mid = lookup_scrgb_f16(&lut, 0x392E);
    assert!((127..=129).contains(&mid), "expected ~128, got {mid}");
    // Explorer light surface (#F3F3F3 = 243 => linear ~0.896 => ~2.688 at 3.0x white level)
    // would clip to 255 under 8-bit capture, but stays distinct (~243) here.
    let light_gray = lookup_scrgb_f16(&lut, 0x4160);
    assert!(
        (242..=244).contains(&light_gray),
        "expected ~243, got {light_gray}"
    );
}

#[test]
fn scrgb_f16_crop_handles_pitch_and_rotation() {
    let px = |r: u16, g: u16, b: u16, a: u16| -> [u8; 8] {
        let [r0, r1] = r.to_le_bytes();
        let [g0, g1] = g.to_le_bytes();
        let [b0, b1] = b.to_le_bytes();
        let [a0, a1] = a.to_le_bytes();
        [r0, r1, g0, g1, b0, b1, a0, a1]
    };
    // 2x1 FP16 texture with 4 bytes of row padding (pitch = 20).
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&px(0x4200, 0x0000, 0x392E, 0x0000)); // (white, 0, ~128, alpha=0)
    bytes.extend_from_slice(&px(0x0000, 0x4200, 0x0000, 0x3C00)); // (0, white, 0, alpha=1)
    bytes.extend_from_slice(&[0xEE; 4]);

    let frame = copy_crop_scrgb_f16(
        D3D11_MAPPED_SUBRESOURCE {
            pData: bytes.as_mut_ptr().cast(),
            RowPitch: 20,
            ..Default::default()
        },
        (2, 1),
        RECT {
            left: 0,
            top: 0,
            right: 2,
            bottom: 1,
        },
        PhysicalTarget {
            output: 1,
            rect_px: fb_core::RectPx::new(0, 0, 2, 1),
            rotation: Rotation::Degrees0,
        },
        3.0,
        MonoTime::from_millis(5),
        1,
        false,
    )
    .unwrap();
    assert_eq!(frame.rgba8[0], 255);
    assert_eq!(frame.rgba8[1], 0);
    assert!((127..=129).contains(&frame.rgba8[2]));
    assert_eq!(frame.rgba8[3], 255);
    assert_eq!(&frame.rgba8[4..8], &[0, 255, 0, 255]);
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

pub(crate) fn query_monitor_dpi(monitor: windows::Win32::Graphics::Gdi::HMONITOR) -> Option<u16> {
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
