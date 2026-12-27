//! The clipboard owns a copy only after SetClipboardData succeeds.
use fb_image::{ClipboardError, ClipboardSink, MaskedCrop, SubmissionProtocol};
use windows::Win32::{
    Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND},
    System::{DataExchange::*, Memory::*, Ole::CF_DIB},
    UI::WindowsAndMessaging::*,
};
use windows::core::w;

pub struct WindowsClipboard<'a> {
    pub image: &'a MaskedCrop,
    pub authorization: SubmissionProtocol,
}

// 32-bit BI_RGB, bottom-up BGRX, no row padding required.
fn dib(image: &MaskedCrop) -> Vec<u8> {
    let size = image.extent();
    let mut bytes = vec![0; 40];
    bytes[0..4].copy_from_slice(&40u32.to_le_bytes());
    bytes[4..8].copy_from_slice(&size.width.to_le_bytes());
    bytes[8..12].copy_from_slice(&size.height.to_le_bytes());
    bytes[12..14].copy_from_slice(&1u16.to_le_bytes());
    bytes[14..16].copy_from_slice(&32u16.to_le_bytes());
    bytes.reserve(image.rgba8().len());
    for row in image.rgba8().chunks_exact(size.width as usize * 4).rev() {
        for pixel in row.as_chunks::<4>().0 {
            bytes.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
        }
    }
    bytes
}

struct Block(HGLOBAL);
impl Block {
    fn copy(bytes: &[u8]) -> Result<Self, ClipboardError> {
        unsafe {
            let block =
                Self(GlobalAlloc(GMEM_MOVEABLE, bytes.len()).map_err(|_| ClipboardError::Failed)?);
            let ptr = GlobalLock(block.0);
            if ptr.is_null() {
                return Err(ClipboardError::Failed);
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast(), bytes.len());
            let _ = GlobalUnlock(block.0);
            Ok(block)
        }
    }
    fn publish(self, format: u32) -> Result<(), ClipboardError> {
        unsafe { SetClipboardData(format, Some(HANDLE(self.0.0))) }
            .map_err(|_| ClipboardError::Failed)?;
        std::mem::forget(self);
        Ok(())
    }
}
impl Drop for Block {
    fn drop(&mut self) {
        unsafe {
            let _ = GlobalFree(Some(self.0));
        }
    }
}
struct Owner(HWND);
impl Drop for Owner {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}
struct Open;
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

impl ClipboardSink for WindowsClipboard<'_> {
    fn set_png(&mut self, png: &[u8]) -> Result<(), ClipboardError> {
        let bitmap = Block::copy(&dib(self.image))?;
        let encoded = Block::copy(png)?;
        let owner = Owner(
            unsafe {
                CreateWindowExW(
                    Default::default(),
                    w!("STATIC"),
                    w!(""),
                    Default::default(),
                    0,
                    0,
                    0,
                    0,
                    Some(HWND_MESSAGE),
                    None,
                    None,
                    None,
                )
            }
            .map_err(|_| ClipboardError::Failed)?,
        );
        if unsafe { OpenClipboard(Some(owner.0)) }.is_err() {
            std::thread::sleep(std::time::Duration::from_millis(20));
            return Err(ClipboardError::Busy);
        }
        let _open = Open;
        if !crate::interactive_session() || self.authorization.begin(self.image).is_err() {
            return Err(ClipboardError::Failed);
        }
        unsafe { EmptyClipboard() }.map_err(|_| ClipboardError::Failed)?;
        bitmap.publish(CF_DIB.0.into())?;
        // DIB is already committed. Also offer exact PNG to applications supporting it.
        let format = unsafe { RegisterClipboardFormatW(w!("PNG")) };
        if format != 0 {
            let _ = encoded.publish(format);
        }
        Ok(())
    }
}

#[test]
fn clipboard_uses_bottom_up_bgr_and_only_masked_pixels() {
    let mut editor = fb_image::EditorSession::new(
        fb_image::PixelExtent::new(1, 2),
        vec![1, 2, 3, 255, 4, 5, 6, 255],
        fb_core::RectPx::new(0, 0, 1, 2),
        fb_core::Revision::new(1),
    )
    .unwrap();
    editor
        .add_occlusion(
            fb_core::RectPx::new(0, 0, 1, 1),
            fb_image::MaskColor::new(0, 0, 0),
        )
        .unwrap();
    assert_eq!(
        &dib(&editor.masked_crop().unwrap())[40..],
        &[6, 5, 4, 255, 0, 0, 0, 255]
    );
}
