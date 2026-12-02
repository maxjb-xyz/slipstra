//! NSPasteboard. `changeCount` tells when something new was copied.

use objc2::rc::Retained;
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
use objc2_foundation::NSString;

use crate::{Clipboard, Copied, Result};

/// Types password managers put on the pasteboard to keep a copy out of history.
/// See <http://nspasteboard.org>.
const SKIP_TYPES: [&str; 2] = [
    "org.nspasteboard.ConcealedType",
    "org.nspasteboard.TransientType",
];

struct Mac {
    board: Retained<NSPasteboard>,
    seen: isize,
}

// NSPasteboard's general pasteboard is safe to use from any one thread at a time; the agent
// only touches it from its clipboard task.
unsafe impl Send for Mac {}

pub fn system() -> Result<Box<dyn Clipboard>> {
    let board = NSPasteboard::generalPasteboard();
    let seen = board.changeCount();
    Ok(Box::new(Mac { board, seen }))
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
        Ok(text.map(|t| Copied {
            text: t.to_string(),
            concealed,
        }))
    }

    fn set(&mut self, text: &str) -> Result<()> {
        self.board.clearContents();
        let ok = unsafe {
            self.board
                .setString_forType(&NSString::from_str(text), NSPasteboardTypeString)
        };
        self.seen = self.board.changeCount();
        if ok {
            Ok(())
        } else {
            Err(crate::ClipboardError::Unavailable(
                "the pasteboard refused the text".into(),
            ))
        }
    }
}
