//! Win32 clipboard. `GetClipboardSequenceNumber` tells when something new was copied. Text is
//! read natively; images go through arboard, which converts device-independent bitmaps.

use windows_sys::Win32::Foundation::{GlobalFree, HANDLE};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;

use crate::{Clipboard, ClipboardError, Content, Copied, Result};

struct Win {
    images: arboard::Clipboard,
    seen: u32,
    exclude: u32,
    history_flag: u32,
}

fn format(name: &str) -> u32 {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { RegisterClipboardFormatW(wide.as_ptr()) }
}

pub fn system() -> Result<Box<dyn Clipboard>> {
    Ok(Box::new(Win {
        images: super::arboard()?,
        seen: unsafe { GetClipboardSequenceNumber() },
        exclude: format("ExcludeClipboardContentFromMonitorProcessing"),
        history_flag: format("CanIncludeInClipboardHistory"),
    }))
}

/// Holds the clipboard open; closes it when dropped. Another app may hold it briefly, so
/// opening is retried a few times.
struct Open;

impl Open {
    fn new() -> Result<Self> {
        for _ in 0..5 {
            if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                return Ok(Open);
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        Err(ClipboardError::Unavailable(
            "another app is holding the clipboard".into(),
        ))
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

/// Read a format's data as bytes.
fn read(format: u32) -> Option<Vec<u8>> {
    unsafe {
        let handle = GetClipboardData(format);
        if handle.is_null() {
            return None;
        }
        let size = windows_sys::Win32::System::Memory::GlobalSize(handle as _);
        let ptr = GlobalLock(handle as _) as *const u8;
        if ptr.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(ptr, size).to_vec();
        GlobalUnlock(handle as _);
        Some(bytes)
    }
}

impl Win {
    fn concealed(&self) -> bool {
        if unsafe { IsClipboardFormatAvailable(self.exclude) } != 0 {
            return true;
        }
        if unsafe { IsClipboardFormatAvailable(self.history_flag) } != 0 {
            // A DWORD; 0 means "keep out of clipboard history".
            return read(self.history_flag).and_then(|b| {
                b.get(..4)
                    .map(|d| u32::from_le_bytes([d[0], d[1], d[2], d[3]]))
            }) == Some(0);
        }
        false
    }
}

impl Clipboard for Win {
    fn changed(&mut self) -> Result<Option<Copied>> {
        let seq = unsafe { GetClipboardSequenceNumber() };
        if seq == self.seen {
            return Ok(None);
        }
        self.seen = seq;
        let has_text = unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT as u32) } != 0;
        let (concealed, text) = {
            let _open = Open::new()?;
            let concealed = self.concealed();
            let text = if has_text {
                read(CF_UNICODETEXT as u32).map(|bytes| {
                    let wide: Vec<u16> = bytes
                        .chunks_exact(2)
                        .map(|c| u16::from_le_bytes([c[0], c[1]]))
                        .take_while(|&c| c != 0)
                        .collect();
                    String::from_utf16_lossy(&wide)
                })
            } else {
                None
            };
            (concealed, text)
        };
        let content = match text {
            Some(t) => Content::Text(t),
            None if concealed => return Ok(None),
            None => match super::read_image(&mut self.images) {
                Some(img) => Content::Image(img),
                None => return Ok(None),
            },
        };
        Ok(Some(Copied { content, concealed }))
    }

    fn set(&mut self, content: &Content) -> Result<()> {
        let text = match content {
            Content::Text(t) => t,
            Content::Image(img) => {
                super::write_image(&mut self.images, img)?;
                self.seen = unsafe { GetClipboardSequenceNumber() };
                return Ok(());
            }
        };
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let _open = Open::new()?;
        unsafe {
            EmptyClipboard();
            let bytes = wide.len() * 2;
            let mem = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if mem.is_null() {
                return Err(ClipboardError::Unavailable("out of memory".into()));
            }
            let ptr = GlobalLock(mem) as *mut u16;
            std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
            GlobalUnlock(mem);
            if SetClipboardData(CF_UNICODETEXT as u32, mem as HANDLE).is_null() {
                GlobalFree(mem);
                return Err(ClipboardError::Unavailable(
                    "couldn't set the clipboard".into(),
                ));
            }
        }
        self.seen = unsafe { GetClipboardSequenceNumber() };
        Ok(())
    }
}
