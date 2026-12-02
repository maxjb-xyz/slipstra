//! NSPasteboard. `changeCount` tells when something new was copied. Text is read natively;
//! images go through arboard, which converts TIFF and PNG pasteboard data.

use objc2::rc::Retained;
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
use objc2_foundation::NSString;

use crate::{Clipboard, ClipboardError, Content, Copied, Result};

/// Types password managers put on the pasteboard to keep a copy out of history.
/// See <http://nspasteboard.org>.
const SKIP_TYPES: [&str; 2] = [
    "org.nspasteboard.ConcealedType",
    "org.nspasteboard.TransientType",
];

struct Mac {
    board: Retained<NSPasteboard>,
    images: arboard::Clipboard,
    seen: isize,
}

// The general pasteboard is safe to use from any one thread at a time; the agent only touches
// it from its clipboard thread.
unsafe impl Send for Mac {}

pub fn system() -> Result<Box<dyn Clipboard>> {
    let board = NSPasteboard::generalPasteboard();
    let seen = board.changeCount();
    Ok(Box::new(Mac {
        board,
        images: super::arboard()?,
        seen,
    }))
}

impl Clipboard for Mac {
    fn changed(&mut self) -> Result<Option<Copied>> {
        let count = self.board.changeCount();
        if count == self.seen {
            return Ok(None);
        }
        self.seen = count;
        let concealed = self.board.types().is_some_and(|types| {
            types
                .iter()
                .any(|t| SKIP_TYPES.iter().any(|s| t.to_string() == *s))
        });
        let text = unsafe { self.board.stringForType(NSPasteboardTypeString) };
        let content = match text {
            Some(t) => Content::Text(t.to_string()),
            None if concealed => return Ok(None),
            None => match super::read_image(&mut self.images) {
                Some(img) => Content::Image(img),
                None => return Ok(None),
            },
        };
        Ok(Some(Copied { content, concealed }))
    }

    fn set(&mut self, content: &Content) -> Result<()> {
        let result = match content {
            Content::Text(text) => {
                self.board.clearContents();
                let ok = unsafe {
                    self.board
                        .setString_forType(&NSString::from_str(text), NSPasteboardTypeString)
                };
                if ok {
                    Ok(())
                } else {
                    Err(ClipboardError::Unavailable(
                        "the pasteboard refused the text".into(),
                    ))
                }
            }
            Content::Image(img) => super::write_image(&mut self.images, img),
        };
        self.seen = self.board.changeCount();
        result
    }
}
