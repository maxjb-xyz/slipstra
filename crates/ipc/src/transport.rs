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
        /// Named pipes reject remote clients, and their default security descriptor gives write
        /// access only to the creating user, SYSTEM and administrators. Phase 1 replaces that
        /// with an explicit DACL for the current user only.
        pub fn bind(path: &Path) -> std::io::Result<Self> {
            let next = ServerOptions::new()
                .first_pipe_instance(true)
                .reject_remote_clients(true)
                .create(path)?;
            Ok(Self {
                path: path.to_path_buf(),
                next,
            })
        }

        pub async fn accept(&mut self) -> std::io::Result<NamedPipeServer> {
            self.next.connect().await?;
            let fresh = ServerOptions::new()
                .reject_remote_clients(true)
                .create(&self.path)?;
            Ok(std::mem::replace(&mut self.next, fresh))
        }
    }
}
