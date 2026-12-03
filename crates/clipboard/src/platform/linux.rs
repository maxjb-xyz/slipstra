//! X11 and Wayland through arboard. There's no change counter, so the text (or, less often,
//! the image) is compared with the last one seen.
//!
//! Password managers mark a copy with the `x-kde-passwordManagerHint` type (KeePassXC sets it
//! to `secret`). arboard can't list types, so each new copy's types are read directly: with
//! wl-clipboard-rs on Wayland, and by asking the X server for the clipboard's `TARGETS` on
//! X11. A copy that has the hint is concealed.

use std::hash::{DefaultHasher, Hash, Hasher};

use crate::{Clipboard, Content, Copied, Result};

/// Reading an image means copying all its pixels, so images are checked only every few polls.
const IMAGE_EVERY: u32 = 5;

/// The type password managers add to a copy that shouldn't be kept in history.
const PASSWORD_MANAGER_HINT: &str = "x-kde-passwordManagerHint";

struct Linux {
    board: arboard::Clipboard,
    x11: Option<hint::X11>,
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
        x11: hint::X11::connect(),
        last_text,
        last_image,
        tick: 0,
    }))
}

impl Linux {
    /// Whether the copy on the clipboard now carries the password-manager hint.
    fn concealed(&mut self) -> bool {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            if let Some(types) = hint::wayland_types() {
                return types.iter().any(|t| t == PASSWORD_MANAGER_HINT);
            }
        }
        self.x11
            .as_ref()
            .is_some_and(|x| x.has_target(PASSWORD_MANAGER_HINT))
    }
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
                concealed: self.concealed(),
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
        let concealed = self.concealed();
        Ok(super::read_image(&mut self.board).map(|img| Copied {
            content: Content::Image(img),
            concealed,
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

mod hint {
    use std::time::{Duration, Instant};

    use wl_clipboard_rs::paste::{get_mime_types, ClipboardType, Seat};
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, CreateWindowAux, WindowClass};
    use x11rb::protocol::Event;
    use x11rb::rust_connection::RustConnection;
    use x11rb::{COPY_DEPTH_FROM_PARENT, CURRENT_TIME, NONE};

    /// The clipboard's types on Wayland, or `None` when the compositor doesn't offer the
    /// data-control protocol (then X11, through XWayland, is tried).
    pub fn wayland_types() -> Option<Vec<String>> {
        match get_mime_types(ClipboardType::Regular, Seat::Unspecified) {
            Ok(types) => Some(types.into_iter().collect()),
            // An empty clipboard has no types; that's an answer, not a failure.
            Err(wl_clipboard_rs::paste::Error::ClipboardEmpty)
            | Err(wl_clipboard_rs::paste::Error::NoSeats) => Some(Vec::new()),
            Err(_) => None,
        }
    }

    /// A connection to the X server and a hidden window to receive the clipboard's `TARGETS`.
    pub struct X11 {
        conn: RustConnection,
        window: u32,
        clipboard: u32,
        targets: u32,
        property: u32,
    }

    impl X11 {
        pub fn connect() -> Option<Self> {
            std::env::var_os("DISPLAY")?;
            let (conn, screen) = RustConnection::connect(None).ok()?;
            let root = conn.setup().roots.get(screen)?.root;
            let window = conn.generate_id().ok()?;
            conn.create_window(
                COPY_DEPTH_FROM_PARENT,
                window,
                root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_OUTPUT,
                0,
                &CreateWindowAux::new(),
            )
            .ok()?;
            let atom = |name: &str| -> Option<u32> {
                Some(
                    conn.intern_atom(false, name.as_bytes())
                        .ok()?
                        .reply()
                        .ok()?
                        .atom,
                )
            };
            let (clipboard, targets, property) = (
                atom("CLIPBOARD")?,
                atom("TARGETS")?,
                atom("SLIPSTRA_TARGETS")?,
            );
            conn.flush().ok()?;
            Some(Self {
                conn,
                window,
                clipboard,
                targets,
                property,
            })
        }

        /// Whether the clipboard's owner offers `name` among its targets. Waits at most a
        /// quarter of a second for the owner; no answer counts as no.
        pub fn has_target(&self, name: &str) -> bool {
            self.targets()
                .zip(self.existing_atom(name))
                .is_some_and(|(targets, wanted)| targets.contains(&wanted))
        }

        /// The atom for `name` if the X server has one: if nobody ever made it, nobody offers it.
        fn existing_atom(&self, name: &str) -> Option<u32> {
            let atom = self
                .conn
                .intern_atom(true, name.as_bytes())
                .ok()?
                .reply()
                .ok()?
                .atom;
            (atom != NONE).then_some(atom)
        }

        fn targets(&self) -> Option<Vec<u32>> {
            let c = &self.conn;
            c.convert_selection(
                self.window,
                self.clipboard,
                self.targets,
                self.property,
                CURRENT_TIME,
            )
            .ok()?;
            c.flush().ok()?;
            let deadline = Instant::now() + Duration::from_millis(250);
            loop {
                match c.poll_for_event().ok()? {
                    Some(Event::SelectionNotify(e)) if e.requestor == self.window => {
                        if e.property == NONE {
                            return Some(Vec::new());
                        }
                        let reply = c
                            .get_property(true, self.window, self.property, AtomEnum::ATOM, 0, 4096)
                            .ok()?
                            .reply()
                            .ok()?;
                        return Some(reply.value32()?.collect());
                    }
                    Some(_) => {}
                    None if Instant::now() > deadline => return None,
                    None => std::thread::sleep(Duration::from_millis(5)),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::hint::X11;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{
        AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, PropMode, SelectionNotifyEvent,
        WindowClass, SELECTION_NOTIFY_EVENT,
    };
    use x11rb::protocol::Event;
    use x11rb::rust_connection::RustConnection;
    use x11rb::wrapper::ConnectionExt as _;
    use x11rb::{COPY_DEPTH_FROM_PARENT, CURRENT_TIME};

    /// Owns the clipboard and answers `TARGETS` with `offered`, like a password manager would.
    fn own_clipboard(offered: &'static [&'static str]) -> std::sync::mpsc::Receiver<()> {
        let (ready, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (conn, screen) = RustConnection::connect(None).unwrap();
            let root = conn.setup().roots[screen].root;
            let win = conn.generate_id().unwrap();
            conn.create_window(
                COPY_DEPTH_FROM_PARENT,
                win,
                root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_OUTPUT,
                0,
                &CreateWindowAux::new(),
            )
            .unwrap();
            let atom = |n: &str| {
                conn.intern_atom(false, n.as_bytes())
                    .unwrap()
                    .reply()
                    .unwrap()
                    .atom
            };
            let clipboard = atom("CLIPBOARD");
            let targets = atom("TARGETS");
            let list: Vec<u32> = offered.iter().map(|n| atom(n)).collect();
            conn.set_selection_owner(win, clipboard, CURRENT_TIME)
                .unwrap();
            conn.flush().unwrap();
            ready.send(()).unwrap();
            while let Ok(event) = conn.wait_for_event() {
                if let Event::SelectionRequest(r) = event {
                    if r.target == targets {
                        conn.change_property32(
                            PropMode::REPLACE,
                            r.requestor,
                            r.property,
                            AtomEnum::ATOM,
                            &list,
                        )
                        .unwrap();
                    }
                    let notify = SelectionNotifyEvent {
                        response_type: SELECTION_NOTIFY_EVENT,
                        sequence: 0,
                        time: r.time,
                        requestor: r.requestor,
                        selection: r.selection,
                        target: r.target,
                        property: if r.target == targets { r.property } else { 0 },
                    };
                    conn.send_event(false, r.requestor, EventMask::NO_EVENT, notify)
                        .unwrap();
                    conn.flush().unwrap();
                }
            }
        });
        wait
    }

    /// Runs only with an X server (`DISPLAY`), e.g. under Xvfb.
    #[test]
    fn sees_the_password_manager_hint_on_x11() {
        if std::env::var_os("DISPLAY").is_none() || std::env::var_os("WAYLAND_DISPLAY").is_some() {
            return;
        }
        let x = X11::connect().expect("an X server");
        own_clipboard(&["TARGETS", "UTF8_STRING"]).recv().unwrap();
        assert!(!x.has_target(super::PASSWORD_MANAGER_HINT));
        own_clipboard(&["TARGETS", "UTF8_STRING", "x-kde-passwordManagerHint"])
            .recv()
            .unwrap();
        assert!(x.has_target(super::PASSWORD_MANAGER_HINT));
    }
}
