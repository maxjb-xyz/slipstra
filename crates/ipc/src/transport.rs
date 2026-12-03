//! Platform transport: a Unix domain socket on macOS and Linux, a named pipe on Windows.

use std::path::{Path, PathBuf};

#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
pub use windows::*;

#[cfg(unix)]
mod unix {
    use super::*;
    use tokio::net::{UnixListener, UnixStream};

    pub fn default_endpoint() -> PathBuf {
        let base = if cfg!(target_os = "macos") {
            std::env::var_os("HOME")
                .map(|h| PathBuf::from(h).join("Library/Application Support/Slipstra"))
        } else {
            std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("slipstra"))
        };
        base.unwrap_or_else(|| std::env::temp_dir().join("slipstra"))
            .join("agent.sock")
    }

    pub async fn connect(path: &Path) -> std::io::Result<UnixStream> {
        UnixStream::connect(path).await
    }

    pub struct Listener(UnixListener);

    impl Listener {
        pub fn bind(path: &Path) -> std::io::Result<Self> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            // A stale socket from a previous run blocks bind.
            let _ = std::fs::remove_file(path);
            let l = UnixListener::bind(path)?;
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
            Ok(Self(l))
        }

        /// Accept the next connection from a process running as this same user. Connections
        /// from other users are dropped, on top of the socket's 0600 permissions.
        pub async fn accept(&mut self) -> std::io::Result<UnixStream> {
            loop {
                let (stream, _) = self.0.accept().await?;
                if same_user(&stream) {
                    return Ok(stream);
                }
            }
        }
    }

    /// Whether the peer process runs as the user this process runs as.
    pub fn same_user(stream: &UnixStream) -> bool {
        // SAFETY: getuid has no preconditions and cannot fail.
        let me = unsafe { libc::getuid() };
        stream.peer_cred().map(|c| c.uid() == me).unwrap_or(false)
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use tokio::net::windows::named_pipe::{
        ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
    };

    pub fn default_endpoint() -> PathBuf {
        let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".into());
        PathBuf::from(format!(r"\\.\pipe\slipstra-agent-{user}"))
    }

    pub async fn connect(path: &Path) -> std::io::Result<NamedPipeClient> {
        ClientOptions::new().open(path)
    }

    pub struct Listener {
        path: PathBuf,
        next: NamedPipeServer,
    }

    impl Listener {
        /// The pipe rejects remote clients and has an explicit DACL that lets only the current
        /// user open it. (The default one also lets everyone, including anonymous, read it.)
        pub fn bind(path: &Path) -> std::io::Result<Self> {
            let next = create(path, true)?;
            Ok(Self {
                path: path.to_path_buf(),
                next,
            })
        }

        pub async fn accept(&mut self) -> std::io::Result<NamedPipeServer> {
            self.next.connect().await?;
            let fresh = create(&self.path, false)?;
            Ok(std::mem::replace(&mut self.next, fresh))
        }
    }

    /// One pipe instance with the current-user-only security descriptor.
    fn create(path: &Path, first: bool) -> std::io::Result<NamedPipeServer> {
        let sd = UserOnly::new()?;
        let mut attrs = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: 0,
        };
        // SAFETY: `attrs` and the descriptor it points to outlive the call.
        unsafe {
            ServerOptions::new()
                .first_pipe_instance(first)
                .reject_remote_clients(true)
                .create_with_security_attributes_raw(path, &mut attrs as *mut _ as *mut c_void)
        }
    }

    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, HANDLE};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
        TOKEN_USER,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    /// A security descriptor whose protected DACL grants full access to this process's user
    /// and nobody else, freed on drop.
    struct UserOnly(PSECURITY_DESCRIPTOR);

    impl Drop for UserOnly {
        fn drop(&mut self) {
            // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
            unsafe { LocalFree(self.0) };
        }
    }

    impl UserOnly {
        fn new() -> std::io::Result<Self> {
            let sid = current_user_sid()?;
            let sddl: Vec<u16> = format!("D:P(A;;GA;;;{sid})")
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            // SAFETY: `sddl` is NUL-terminated; `sd` receives a LocalAlloc'd descriptor.
            let ok = unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    sddl.as_ptr(),
                    SDDL_REVISION_1,
                    &mut sd,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(Self(sd))
        }
    }

    /// The SID of the user this process runs as, like `S-1-5-21-…`.
    fn current_user_sid() -> std::io::Result<String> {
        let mut token: HANDLE = std::ptr::null_mut();
        // SAFETY: plain Win32 calls; every handle and buffer is released below.
        unsafe {
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            let mut len = 0u32;
            GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut len);
            // u64s keep the buffer aligned for TOKEN_USER.
            let mut buf = vec![0u64; (len as usize).div_ceil(8)];
            let ok = GetTokenInformation(
                token,
                TokenUser,
                buf.as_mut_ptr() as *mut c_void,
                len,
                &mut len,
            );
            CloseHandle(token);
            if ok == 0 {
                return Err(std::io::Error::last_os_error());
            }
            let user = &*(buf.as_ptr() as *const TOKEN_USER);
            let mut text: *mut u16 = std::ptr::null_mut();
            if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            let n = (0..).take_while(|&i| *text.add(i) != 0).count();
            let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
            LocalFree(text as *mut c_void);
            Ok(sid)
        }
    }
}
