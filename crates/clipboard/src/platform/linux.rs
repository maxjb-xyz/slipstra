//! X11 and Wayland through arboard. There's no change counter, so the text (or, less often,
//! the image) is compared with the last one seen.

use std::hash::{DefaultHasher, Hash, Hasher};

use crate::{Clipboard, Content, Copied, Result};

/// Reading an image means copying all its pixels, so images are checked only every few polls.
const IMAGE_EVERY: u32 = 5;

struct Linux {
    board: arboard::Clipboard,
    last_text: Option<String>,
    last_image: Option<u64>,
    tick: u32,
}

fn hash(bytes: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

pub fn system() -> Result<Box<dyn Clipboard>> {
    let mut board = super::arboard()?;
    let last_text = board.get_text().ok();
    let last_image = board.get_image().ok().map(|i| hash(&i.bytes));
    Ok(Box::new(Linux {
        board,
        last_text,
        last_image,
        tick: 0,
    }))
}

impl Clipboard for Linux {
    fn changed(&mut self) -> Result<Option<Copied>> {
        if let Ok(text) = self.board.get_text() {
            if self.last_text.as_deref() == Some(text.as_str()) {
                return Ok(None);
            }
            self.last_text = Some(text.clone());
            return Ok(Some(Copied {
                content: Content::Text(text),
                concealed: false,
            }));
        }
        self.tick = self.tick.wrapping_add(1);
        if self.tick % IMAGE_EVERY != 0 {
            return Ok(None);
        }
        let Ok(raw) = self.board.get_image() else {
            return Ok(None);
        };
        let h = hash(&raw.bytes);
        if self.last_image == Some(h) {
            return Ok(None);
        }
        self.last_image = Some(h);
        self.last_text = None;
        Ok(super::read_image(&mut self.board).map(|img| Copied {
            content: Content::Image(img),
            concealed: false,
        }))
    }

    fn set(&mut self, content: &Content) -> Result<()> {
        match content {
            Content::Text(text) => {
                self.board
                    .set_text(text)
                    .map_err(|e| crate::ClipboardError::Unavailable(e.to_string()))?;
                self.last_text = Some(text.clone());
            }
            Content::Image(img) => {
                super::write_image(&mut self.board, img)?;
                self.last_text = None;
                self.last_image = self.board.get_image().ok().map(|i| hash(&i.bytes));
            }
        }
        Ok(())
    }
}
