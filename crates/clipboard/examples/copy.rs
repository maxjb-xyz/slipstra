//! Manual testing on Linux, acting like another app:
//!
//! - `copy <text>` copies text, `copy --image <width> <height>` copies a generated picture;
//!   both keep serving the copy until something else is copied;
//! - `copy` prints the clipboard: its text, or the image's size and a checksum.

fn main() {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use arboard::SetExtLinux;
        use std::hash::{DefaultHasher, Hash, Hasher};
        let args: Vec<String> = std::env::args().skip(1).collect();
        let mut board = arboard::Clipboard::new().expect("clipboard");
        match args.first().map(String::as_str) {
            Some("--image") => {
                let w: usize = args[1].parse().unwrap();
                let h: usize = args[2].parse().unwrap();
                let bytes: Vec<u8> = (0..w * h)
                    .flat_map(|i| [(i % 256) as u8, (i / w % 256) as u8, 128, 255])
                    .collect();
                board
                    .set()
                    .wait()
                    .image(arboard::ImageData {
                        width: w,
                        height: h,
                        bytes: bytes.into(),
                    })
                    .expect("set image");
            }
            Some(text) => board.set().wait().text(text).expect("set"),
            None => match board.get_text() {
                Ok(t) => println!("{t}"),
                Err(_) => match board.get_image() {
                    Ok(i) => {
                        let mut h = DefaultHasher::new();
                        i.bytes.hash(&mut h);
                        println!("image {}x{} {:x}", i.width, i.height, h.finish());
                    }
                    Err(_) => println!("(empty)"),
                },
            },
        }
    }
}
