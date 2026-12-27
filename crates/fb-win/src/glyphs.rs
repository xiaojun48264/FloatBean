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

#[test]
fn system_font_renders_different_chinese_glyphs() {
    let a = rasterize("浮", 60).unwrap().2;
    let b = rasterize("豆", 60).unwrap().2;
    assert!(a.iter().any(|v| *v > 0));
    assert!(a != b);
}
