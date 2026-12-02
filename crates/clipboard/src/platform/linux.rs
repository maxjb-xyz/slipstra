//! X11 and Wayland through arboard. There's no change counter, so the text is compared with
//! the last one seen.

use crate::{Clipboard, ClipboardError, Copied, Result};

struct Linux {
    board: arboard::Clipboard,
    last: Option<String>,
}

pub fn system() -> Result<Box<dyn Clipboard>> {
    let mut board =
        arboard::Clipboard::new().map_err(|e| ClipboardError::Unavailable(e.to_string()))?;
    let last = board.get_text().ok();
    Ok(Box::new(Linux { board, last }))
}

impl Clipboard for Linux {
    fn changed(&mut self) -> Result<Option<Copied>> {
        let Ok(text) = self.board.get_text() else {
            return Ok(None);
        };
        if self.last.as_deref() == Some(text.as_str()) {
            return Ok(None);
        }
        self.last = Some(text.clone());
        Ok(Some(Copied {
            text,
            concealed: false,
        }))
    }

    fn set(&mut self, text: &str) -> Result<()> {
        self.board
            .set_text(text)
            .map_err(|e| ClipboardError::Unavailable(e.to_string()))?;
        self.last = Some(text.to_string());
        Ok(())
    }
}
