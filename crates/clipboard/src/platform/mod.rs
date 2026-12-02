//! The system clipboard on each OS.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::system;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use self::windows::system;

#[cfg(all(unix, not(target_os = "macos")))]
mod linux;
#[cfg(all(unix, not(target_os = "macos")))]
pub use linux::system;

use crate::{decode_png, encode_png, ClipboardError, Image, Result, MAX_PIXELS};

/// The image on the clipboard as PNG, if there is one of a sensible size.
pub(crate) fn read_image(board: &mut arboard::Clipboard) -> Option<Image> {
    let img = board.get_image().ok()?;
    if img.width == 0 || img.height == 0 || (img.width as u64) * (img.height as u64) > MAX_PIXELS {
        return None;
    }
    encode_png(img.width as u32, img.height as u32, &img.bytes).ok()
}

pub(crate) fn write_image(board: &mut arboard::Clipboard, image: &Image) -> Result<()> {
    let (w, h, rgba) = decode_png(&image.png)?;
    board
        .set_image(arboard::ImageData {
            width: w as usize,
            height: h as usize,
            bytes: rgba.into(),
        })
        .map_err(|e| ClipboardError::Unavailable(e.to_string()))
}

pub(crate) fn arboard() -> Result<arboard::Clipboard> {
    arboard::Clipboard::new().map_err(|e| ClipboardError::Unavailable(e.to_string()))
}
