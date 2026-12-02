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
