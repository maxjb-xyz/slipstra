//! Clipboard history: watching the clipboard on each OS, and the rules for the synced history.
//!
//! Each copy is a synced item `clip:<millis>-<random>` (category `clipboard`, everywhere) with
//! `{ "kind", "from", "fromName", "at" }` plus, for text, `"text"` (up to [`MAX_BYTES`]) and,
//! for images, `"blob"`, `"width"`, `"height"` and `"bytes"`. An image is a PNG (up to
//! [`MAX_IMAGE_BYTES`]) stored encrypted in R2 under the blob id. The history keeps the newest
//! [`MAX_ENTRIES`] copies from the last [`MAX_AGE_MILLIS`]; older ones are deleted.
//!
//! Copies that a password manager marks as concealed are never recorded:
//!
//! - macOS: `org.nspasteboard.ConcealedType` (and `TransientType`) on the pasteboard;
//! - Windows: the `ExcludeClipboardContentFromMonitorProcessing` format, or
//!   `CanIncludeInClipboardHistory` set to 0.
//!
//! - Linux: the `x-kde-passwordManagerHint` type (KeePassXC and KDE's tools set it), on
//!   Wayland compositors with the data-control protocol and on X11.
//!
//! Sync is off until the person turns it on: the synced item `setting:clipboard-sync`
//! with `{ "enabled": true }`.

mod platform;

use serde_json::{json, Map, Value};
use slipstra_core::{Category, Hlc, Item, Scope};

pub use platform::system;

pub const SETTING_ID: &str = "setting:clipboard-sync";
pub const PREFIX: &str = "clip:";
pub const MAX_ENTRIES: usize = 100;
pub const MAX_AGE_MILLIS: u64 = 7 * 24 * 60 * 60 * 1000;
pub const MAX_BYTES: usize = 64 * 1024;
/// Largest image kept, as PNG.
pub const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;
/// Largest image read off the clipboard, in pixels (about a 8K screenshot).
pub const MAX_PIXELS: u64 = 7680 * 4320;
/// The R2 blob kind for clipboard images.
pub const BLOB_KIND: &str = "clip";
/// A copy from another computer goes on this clipboard only if it's this fresh.
pub const DELIVER_WITHIN_MILLIS: u64 = 2 * 60 * 1000;

#[derive(Debug, thiserror::Error)]
pub enum ClipboardError {
    #[error("clipboard isn't available: {0}")]
    Unavailable(String),
}

pub type Result<T> = std::result::Result<T, ClipboardError>;

/// An image as PNG.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    Text(String),
    Image(Image),
}

/// What was just copied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copied {
    pub content: Content,
    /// A password manager asked for this copy to be left out of history.
    pub concealed: bool,
}

/// The system clipboard, behind a trait so the agent can be tested with a fake.
pub trait Clipboard: Send {
    /// What was copied since the last call, if anything: text or an image.
    fn changed(&mut self) -> Result<Option<Copied>>;
    /// Put text or an image on the clipboard. It isn't reported back by `changed`.
    fn set(&mut self, content: &Content) -> Result<()>;
}

/// Encode RGBA pixels as PNG.
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Image> {
    let mut png = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut png, width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut w = enc.write_header().map_err(unavailable)?;
        w.write_image_data(rgba).map_err(unavailable)?;
    }
    Ok(Image { png, width, height })
}

/// Decode a PNG to RGBA pixels: `(width, height, rgba)`.
pub fn decode_png(png_bytes: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    let mut dec = png::Decoder::new(png_bytes);
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = dec.read_info().map_err(unavailable)?;
    let (w, h) = (reader.info().width, reader.info().height);
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(ClipboardError::Unavailable("image too large".into()));
    }
    let mut buf = vec![0; reader.output_buffer_size()];
    let frame = reader.next_frame(&mut buf).map_err(unavailable)?;
    buf.truncate(frame.buffer_size());
    let rgba = match frame.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf
            .chunks_exact(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Indexed => {
            return Err(ClipboardError::Unavailable("unexpected indexed PNG".into()))
        }
    };
    Ok((w, h, rgba))
}

fn unavailable(e: impl std::fmt::Display) -> ClipboardError {
    ClipboardError::Unavailable(e.to_string())
}

/// Whether `item` is a clipboard history entry.
pub fn is_clip(item: &Item) -> bool {
    item.category == Category::Clipboard && item.id.starts_with(PREFIX)
}

/// Whether the synced profile has clipboard sync switched on.
pub fn enabled(items: &[Item]) -> bool {
    items
        .iter()
        .filter(|i| i.id == SETTING_ID && !i.deleted && i.scope == Scope::Everywhere)
        .max_by(|a, b| a.version.cmp(&b.version))
        .and_then(|i| i.value.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn item(id: String, category: Category, value: Value) -> Item {
    let Value::Object(value) = value else {
        unreachable!("values are built as objects")
    };
    Item {
        id,
        category,
        scope: Scope::Everywhere,
        version: Hlc {
            millis: 0,
            counter: 0,
            node: "local".into(),
        },
        base: None,
        deleted: false,
        excluded_on: vec![],
        children: None,
        value,
    }
}

/// The setting item that switches clipboard sync on or off on every computer.
pub fn setting(enabled: bool) -> Item {
    item(
        SETTING_ID.into(),
        Category::Setting,
        json!({ "enabled": enabled }),
    )
}

/// Whether a copy should be recorded at all.
pub fn keep(copied: &Copied) -> bool {
    if copied.concealed {
        return false;
    }
    match &copied.content {
        Content::Text(t) => !t.trim().is_empty() && t.len() <= MAX_BYTES,
        Content::Image(i) => !i.png.is_empty() && i.png.len() <= MAX_IMAGE_BYTES,
    }
}

fn new_id(now_millis: u64) -> String {
    let rand = uuid::Uuid::new_v4().simple().to_string();
    format!("{PREFIX}{now_millis:013}-{}", &rand[..8])
}

/// A new text entry, copied on device `from` (shown as `from_name`) at `now_millis`.
pub fn entry(text: &str, from: &str, from_name: &str, now_millis: u64) -> Item {
    item(
        new_id(now_millis),
        Category::Clipboard,
        json!({ "kind": "text", "text": text, "from": from, "fromName": from_name, "at": now_millis }),
    )
}

/// A new image entry for an image already uploaded as blob `blob`.
pub fn image_entry(
    image: &Image,
    blob: &str,
    from: &str,
    from_name: &str,
    now_millis: u64,
) -> Item {
    item(
        new_id(now_millis),
        Category::Clipboard,
        json!({
            "kind": "image",
            "blob": blob,
            "width": image.width,
            "height": image.height,
            "bytes": image.png.len(),
            "from": from,
            "fromName": from_name,
            "at": now_millis,
        }),
    )
}

/// The blob id of an image entry.
pub fn blob(item: &Item) -> Option<&str> {
    item.value.get("blob").and_then(Value::as_str)
}

/// Whether two entries hold the same copy (same text, or the same image).
pub fn same_copy(a: &Item, b: &Item) -> bool {
    match (blob(a), blob(b)) {
        (Some(x), Some(y)) => x == y,
        (None, None) => text(a) == text(b),
        _ => false,
    }
}

/// When an entry was copied.
pub fn copied_at(item: &Item) -> u64 {
    item.value.get("at").and_then(Value::as_u64).unwrap_or(0)
}

/// The entry's text.
pub fn text(item: &Item) -> &str {
    item.value.get("text").and_then(Value::as_str).unwrap_or("")
}

/// Live history entries, newest first.
pub fn history(items: &[Item]) -> Vec<&Item> {
    let mut out: Vec<&Item> = items.iter().filter(|i| is_clip(i) && !i.deleted).collect();
    out.sort_by(|a, b| copied_at(b).cmp(&copied_at(a)).then(b.id.cmp(&a.id)));
    out
}

/// Tombstones for entries past the limits: older than [`MAX_AGE_MILLIS`] or beyond the
/// newest [`MAX_ENTRIES`].
pub fn prune(items: &[Item], now_millis: u64) -> Vec<Item> {
    history(items)
        .into_iter()
        .enumerate()
        .filter(|(n, i)| {
            *n >= MAX_ENTRIES || now_millis.saturating_sub(copied_at(i)) > MAX_AGE_MILLIS
        })
        .map(|(_, i)| Item {
            deleted: true,
            value: Map::new(),
            ..i.clone()
        })
        .collect()
}

/// Copies from other computers that should go on this clipboard, oldest first, so each one
/// also lands in the system's clipboard history (Windows Win+V, KDE Klipper) and the newest
/// ends up on the clipboard. Only copies made after `after` (the last copy made here or put
/// here) and within [`DELIVER_WITHIN_MILLIS`] qualify, and none older than a copy made here.
pub fn to_deliver<'a>(
    items: &'a [Item],
    this_device: &str,
    after: u64,
    now_millis: u64,
) -> Vec<&'a Item> {
    let mut out: Vec<&Item> = history(items)
        .into_iter()
        .take_while(|i| {
            let from = i.value.get("from").and_then(Value::as_str).unwrap_or("");
            let at = copied_at(i);
            from != this_device
                && at > after
                && now_millis.saturating_sub(at) <= DELIVER_WITHIN_MILLIS
        })
        .collect();
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 24 * 60 * 60 * 1000;
    const NOW: u64 = 1_796_000_000_000;

    #[test]
    fn records_only_plain_text_copies() {
        let c = |text: &str, concealed| Copied {
            content: Content::Text(text.into()),
            concealed,
        };
        assert!(keep(&c("hello", false)));
        assert!(!keep(&c("hunter2", true)));
        assert!(!keep(&c("   \n", false)));
        assert!(!keep(&c(&"x".repeat(MAX_BYTES + 1), false)));
        let img = |png: Vec<u8>, concealed| Copied {
            content: Content::Image(Image {
                png,
                width: 1,
                height: 1,
            }),
            concealed,
        };
        assert!(keep(&img(vec![1; 10], false)));
        assert!(!keep(&img(vec![1; 10], true)));
        assert!(!keep(&img(vec![1; MAX_IMAGE_BYTES + 1], false)));
    }

    #[test]
    fn png_round_trips() {
        let rgba: Vec<u8> = (0..4 * 3 * 2).map(|n| n as u8).collect();
        let img = encode_png(3, 2, &rgba).unwrap();
        assert_eq!((img.width, img.height), (3, 2));
        assert_eq!(decode_png(&img.png).unwrap(), (3, 2, rgba));
        assert!(decode_png(b"not a png").is_err());
    }

    #[test]
    fn image_entries_compare_by_blob() {
        let img = Image {
            png: vec![1],
            width: 1,
            height: 1,
        };
        let a = image_entry(&img, "b1", "laptop", "Laptop", NOW);
        let b = image_entry(&img, "b1", "desktop", "Desktop", NOW + 1);
        let c = image_entry(&img, "b2", "laptop", "Laptop", NOW);
        let t = entry("b1", "laptop", "Laptop", NOW);
        assert!(same_copy(&a, &b));
        assert!(!same_copy(&a, &c));
        assert!(!same_copy(&a, &t));
        assert_eq!(a.value["kind"], "image");
        assert_eq!(blob(&a), Some("b1"));
    }

    #[test]
    fn setting_is_off_until_turned_on() {
        assert!(!enabled(&[]));
        let mut on = setting(true);
        on.version = "1796000000000-0000-a".parse().unwrap();
        assert!(enabled(&[on.clone()]));
        let mut off = setting(false);
        off.version = "1796000000001-0000-b".parse().unwrap();
        assert!(!enabled(&[on, off]));
    }

    #[test]
    fn prunes_old_and_extra_entries() {
        let mut items: Vec<Item> = (0..MAX_ENTRIES as u64 + 5)
            .map(|n| entry(&format!("copy {n}"), "laptop", "Laptop", NOW - n * 1000))
            .collect();
        items.push(entry("old", "laptop", "Laptop", NOW - 8 * DAY));
        let gone = prune(&items, NOW);
        assert_eq!(gone.len(), 6);
        assert!(gone.iter().all(|i| i.deleted && i.value.is_empty()));
        let kept = history(&items);
        assert_eq!(text(kept[0]), "copy 0");
    }

    #[test]
    fn delivers_only_fresh_copies_from_elsewhere() {
        let mine = entry("mine", "laptop", "Laptop", NOW - 5000);
        let theirs = entry("theirs", "desktop", "Desktop", NOW - 1000);
        let items = vec![mine.clone(), theirs.clone()];
        let ids = |v: Vec<&Item>| v.into_iter().map(|i| i.id.clone()).collect::<Vec<_>>();
        assert_eq!(
            ids(to_deliver(&items, "laptop", NOW - 5000, NOW)),
            vec![theirs.id]
        );
        // Copied here after it arrived: leave the clipboard alone.
        assert!(to_deliver(&items, "laptop", NOW - 500, NOW).is_empty());
        // Too old.
        assert!(to_deliver(&items, "laptop", 0, NOW + DELIVER_WITHIN_MILLIS + 1).is_empty());
        // Our own copy is the newest.
        assert!(to_deliver(&items, "desktop", 0, NOW).is_empty());
    }

    #[test]
    fn delivers_every_new_copy_oldest_first() {
        let mine = entry("mine", "laptop", "Laptop", NOW - 9000);
        let first = entry("first", "desktop", "Desktop", NOW - 3000);
        let second = entry("second", "phone", "Phone", NOW - 2000);
        let items = vec![second.clone(), mine, first.clone()];
        let got: Vec<_> = to_deliver(&items, "laptop", 0, NOW)
            .into_iter()
            .map(|i| i.id.clone())
            .collect();
        // Stops at the copy made here.
        assert_eq!(got, [first.id.clone(), second.id.clone()]);
        // Already put here up to `first`.
        let got: Vec<_> = to_deliver(&items, "laptop", copied_at(&first), NOW)
            .into_iter()
            .map(|i| i.id.clone())
            .collect();
        assert_eq!(got, [second.id]);
    }
}
