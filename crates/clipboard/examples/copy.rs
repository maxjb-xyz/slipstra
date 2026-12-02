//! Manual testing on Linux: `copy <text>` copies like another app would (and keeps serving the
//! copy until something else is copied); `copy` with no text prints the clipboard.

fn main() {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use arboard::SetExtLinux;
        let mut board = arboard::Clipboard::new().expect("clipboard");
        match std::env::args().nth(1) {
            Some(text) => board.set().wait().text(text).expect("set"),
            None => println!("{}", board.get_text().unwrap_or_default()),
        }
    }
}
