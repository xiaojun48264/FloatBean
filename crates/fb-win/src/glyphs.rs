use windows::Win32::{
    Foundation::{COLORREF, RECT},
    Graphics::Gdi::*,
};
use windows::core::w;

/// Render a single line into a temporary monochrome coverage mask. GDI never sees the crop.
pub fn rasterize(text: &str, available: u32) -> Option<(u32, u32, Vec<u8>)> {
    let mut units: Vec<_> = text.encode_utf16().take(4096).collect();
    let width = available.min(units.len() as u32 * 18 + 4).min(16384);
    if width == 0 || units.is_empty() {
        return None;
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -20,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    unsafe {
        let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let dc = CreateCompatibleDC(None);
        let font = CreateFontW(
            -15,
            0,
            0,
            0,
            500,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            0,
            w!("Microsoft YaHei UI"),
        );
        let result = if dc.is_invalid() || bits.is_null() || font.is_invalid() {
            None
        } else {
            let previous = SelectObject(dc, bitmap.into());
            let old_font = SelectObject(dc, font.into());
            let len = width as usize * 20 * 4;
            std::ptr::write_bytes(bits.cast::<u8>(), 0, len);
            let _ = SetTextColor(dc, COLORREF(0x00ffffff));
            SetBkMode(dc, TRANSPARENT);
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: width as i32,
                bottom: 20,
            };
            let painted = DrawTextW(
                dc,
                &mut units,
                &mut rect,
                DT_NOPREFIX | DT_SINGLELINE | DT_LEFT,
            );
            let _ = GdiFlush();
            SelectObject(dc, old_font);
            SelectObject(dc, previous);
            (painted > 0).then(|| {
                (
                    width,
                    20,
                    std::slice::from_raw_parts(bits.cast::<u8>(), len)
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|p| p[1])
                        .collect(),
                )
            })
        };
        let _ = DeleteDC(dc);
        let _ = DeleteObject(font.into());
        let _ = DeleteObject(bitmap.into());
        result
    }
}

/// Render a single line at an explicit pixel size into a tightly fitted monochrome coverage mask.
pub fn rasterize_sized(text: &str, available: u32, font_px: u32) -> Option<(u32, u32, Vec<u8>)> {
    let font_px = font_px.clamp(10, 96);
    let height = (font_px + (font_px / 4).max(4)).min(128);
    let max_width = available.min(16384);
    let mut units: Vec<_> = text.encode_utf16().take(4096).collect();
    if max_width == 0 || units.is_empty() {
        return None;
    }
    unsafe {
        let dc = CreateCompatibleDC(None);
        let font = CreateFontW(
            -(font_px as i32),
            0,
            0,
            0,
            500,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            0,
            w!("Microsoft YaHei UI"),
        );
        let result = if dc.is_invalid() || font.is_invalid() {
            None
        } else {
            let old_font = SelectObject(dc, font.into());
            let mut measured = RECT::default();
            let _ = DrawTextW(
                dc,
                &mut units,
                &mut measured,
                DT_CALCRECT | DT_NOPREFIX | DT_SINGLELINE,
            );
            let width = (measured.right - measured.left)
                .max(0)
                .min(max_width as i32) as u32;
            let rendered = if width == 0 {
                None
            } else {
                let info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: width as i32,
                        biHeight: -(height as i32),
                        biPlanes: 1,
                        biBitCount: 32,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut bits = std::ptr::null_mut();
                match CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                    Ok(bitmap) => {
                        let out = if bits.is_null() {
                            None
                        } else {
                            let previous = SelectObject(dc, bitmap.into());
                            let len = width as usize * height as usize * 4;
                            std::ptr::write_bytes(bits.cast::<u8>(), 0, len);
                            let _ = SetTextColor(dc, COLORREF(0x00ffffff));
                            SetBkMode(dc, TRANSPARENT);
                            let mut rect = RECT {
                                left: 0,
                                top: 0,
                                right: width as i32,
                                bottom: height as i32,
                            };
                            let painted = DrawTextW(
                                dc,
                                &mut units,
                                &mut rect,
                                DT_NOPREFIX | DT_SINGLELINE | DT_LEFT | DT_VCENTER,
                            );
                            let _ = GdiFlush();
                            SelectObject(dc, previous);
                            (painted > 0).then(|| {
                                (
                                    width,
                                    height,
                                    std::slice::from_raw_parts(bits.cast::<u8>(), len)
                                        .as_chunks::<4>()
                                        .0
                                        .iter()
                                        .map(|p| p[1])
                                        .collect(),
                                )
                            })
                        };
                        let _ = DeleteObject(bitmap.into());
                        out
                    }
                    Err(_) => None,
                }
            };
            SelectObject(dc, old_font);
            rendered
        };
        if !dc.is_invalid() {
            let _ = DeleteDC(dc);
        }
        if !font.is_invalid() {
            let _ = DeleteObject(font.into());
        }
        result
    }
}

#[test]
fn system_font_renders_different_chinese_glyphs() {
    let a = rasterize("浮", 60).unwrap().2;
    let b = rasterize("豆", 60).unwrap().2;
    assert!(a.iter().any(|v| *v > 0));
    assert!(a != b);
}

#[test]
fn rasterize_sized_returns_distinct_heights_and_non_empty_coverage() {
    let (w14, h14, cov14) = rasterize_sized("Hello", 400, 14).unwrap();
    let (w32, h32, cov32) = rasterize_sized("Hello", 400, 32).unwrap();
    assert_ne!(h14, h32);
    assert!(h32 > h14);
    assert!(w32 > w14);
    assert!(w14 > 0 && w14 < 400);
    assert_eq!(cov14.len(), (w14 * h14) as usize);
    assert_eq!(cov32.len(), (w32 * h32) as usize);
    assert!(cov14.iter().any(|v| *v > 0));
    assert!(cov32.iter().any(|v| *v > 0));
}
