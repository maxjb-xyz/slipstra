//! Where the device keeps its secrets: the device token, its X25519 key and the profile key.
//!
//! macOS Keychain and Windows Credential Manager on those systems. On Linux, a file only this
//! user can read in the agent's data folder until Secret Service support lands.

use std::path::PathBuf;

pub const DEVICE_TOKEN: &str = "device-token";
pub const DEVICE_KEY: &str = "device-key";
pub const PROFILE_KEY: &str = "profile-key";

pub trait SecretStore: Send + Sync {
    fn get(&self, name: &str) -> std::io::Result<Option<String>>;
    fn set(&self, name: &str, value: &str) -> std::io::Result<()>;
    fn delete(&self, name: &str) -> std::io::Result<()>;
}

/// The right store for this OS.
pub fn platform(data_dir: PathBuf) -> Box<dyn SecretStore> {
    #[cfg(any(target_os = "macos", windows))]
    {
        let _ = data_dir;
        Box::new(keychain::Keychain)
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        Box::new(FileStore::new(data_dir.join("secrets")))
    }
}

/// One file per secret, readable only by this user.
pub struct FileStore {
    dir: PathBuf,
}

impl FileStore {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }
}

impl SecretStore for FileStore {
    fn get(&self, name: &str) -> std::io::Result<Option<String>> {
        match std::fs::read_to_string(self.dir.join(name)) {
            Ok(v) => Ok(Some(v)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn set(&self, name: &str, value: &str) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let path = self.dir.join(name);
        let tmp = self.dir.join(format!("{name}.tmp"));
        #[cfg(unix)]
        {
            use std::io::Write;
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            std::fs::set_permissions(&self.dir, std::fs::Permissions::from_mode(0o700))?;
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)?;
            f.write_all(value.as_bytes())?;
        }
        #[cfg(not(unix))]
        std::fs::write(&tmp, value)?;
        std::fs::rename(tmp, path)
    }

    fn delete(&self, name: &str) -> std::io::Result<()> {
        match std::fs::remove_file(self.dir.join(name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

#[cfg(any(target_os = "macos", windows))]
mod keychain {
    use super::SecretStore;

    const SERVICE: &str = "app.slipstra.agent";

    pub struct Keychain;

    fn io(e: keyring::Error) -> std::io::Error {
        std::io::Error::other(e.to_string())
    }

    impl SecretStore for Keychain {
        fn get(&self, name: &str) -> std::io::Result<Option<String>> {
            match keyring::Entry::new(SERVICE, name)
                .map_err(io)?
                .get_password()
            {
                Ok(v) => Ok(Some(v)),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(e) => Err(io(e)),
            }
        }

        fn set(&self, name: &str, value: &str) -> std::io::Result<()> {
            keyring::Entry::new(SERVICE, name)
                .map_err(io)?
                .set_password(value)
                .map_err(io)
        }

        fn delete(&self, name: &str) -> std::io::Result<()> {
            match keyring::Entry::new(SERVICE, name)
                .map_err(io)?
                .delete_credential()
            {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(io(e)),
            }
        }
    }
}
