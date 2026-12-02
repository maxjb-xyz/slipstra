//! Where the device keeps its secrets: the device token, its X25519 key and the profile key.
//!
//! Windows Credential Manager on Windows. On macOS and Linux, files only this user can read in
//! the agent's data folder. macOS stays off the login keychain until builds carry a Developer
//! ID signature: an ad-hoc signed agent changes identity with every update, so the keychain
//! asks for the login password again and again and "Always Allow" never sticks.
//!
//! Whatever the store, secrets are read once per launch and kept in memory ([`Cached`]), and a
//! failed read is remembered rather than retried, so nothing can prompt in a loop.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

pub const DEVICE_TOKEN: &str = "device-token";
pub const DEVICE_KEY: &str = "device-key";
pub const PROFILE_KEY: &str = "profile-key";

pub trait SecretStore: Send + Sync {
    fn get(&self, name: &str) -> std::io::Result<Option<String>>;
    fn set(&self, name: &str, value: &str) -> std::io::Result<()>;
    fn delete(&self, name: &str) -> std::io::Result<()>;
}

/// The right store for this OS, behind a once-per-launch cache.
pub fn platform(data_dir: PathBuf) -> Box<dyn SecretStore> {
    #[cfg(windows)]
    {
        let _ = data_dir;
        Box::new(Cached::new(keychain::Keychain))
    }
    #[cfg(not(windows))]
    {
        let dir = data_dir.join("secrets");
        #[cfg(target_os = "macos")]
        import_from_keychain(&data_dir, &dir);
        Box::new(Cached::new(FileStore::new(dir)))
    }
}

/// Earlier macOS builds kept the secrets in the login keychain. Copy them into the secrets
/// folder once, through Apple's own `security` tool: its signature never changes, so the
/// keychain's "Always Allow" works for it, unlike for an ad-hoc signed agent. Runs only when
/// this computer is signed in and has no secrets folder yet, and never twice.
#[cfg(target_os = "macos")]
fn import_from_keychain(data_dir: &std::path::Path, dir: &std::path::Path) {
    let marker = dir.join(".imported-from-keychain");
    if !data_dir.join("account.json").exists() || dir.join(DEVICE_TOKEN).exists() || marker.exists()
    {
        return;
    }
    let files = FileStore::new(dir.to_path_buf());
    for name in [DEVICE_TOKEN, DEVICE_KEY, PROFILE_KEY] {
        let out = std::process::Command::new("/usr/bin/security")
            .args([
                "find-generic-password",
                "-s",
                "app.slipstra.agent",
                "-a",
                name,
                "-w",
            ])
            .output();
        if let Some(out) = out.ok().filter(|o| o.status.success()) {
            let value = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
            if !value.is_empty() {
                let _ = files.set(name, &value);
            }
        }
    }
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(marker, "");
}

/// What a launch has learned about one secret.
#[derive(Clone)]
enum Known {
    Value(Option<String>),
    /// The store refused. Kept until the agent restarts, so it is asked only once.
    Failed(String),
}

/// Reads each secret from the store at most once per launch and keeps it in memory. Writes go
/// to the store first and to memory once they succeed. A write of the value already held,
/// or a delete of a secret that isn't there, doesn't touch the store.
pub struct Cached<S> {
    inner: S,
    known: Mutex<HashMap<String, Known>>,
}

impl<S: SecretStore> Cached<S> {
    pub fn new(inner: S) -> Self {
        Self {
            inner,
            known: Mutex::new(HashMap::new()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Known>> {
        self.known.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn refused(e: &str) -> std::io::Error {
    std::io::Error::other(format!(
        "couldn't read Slipstra's saved keys ({e}). Quit and reopen Slipstra to try again."
    ))
}

impl<S: SecretStore> SecretStore for Cached<S> {
    fn get(&self, name: &str) -> std::io::Result<Option<String>> {
        // Held across the read, so two callers at once still read the store only once.
        let mut known = self.lock();
        let k = match known.get(name) {
            Some(k) => k.clone(),
            None => {
                let k = match self.inner.get(name) {
                    Ok(v) => Known::Value(v),
                    Err(e) => Known::Failed(e.to_string()),
                };
                known.insert(name.to_string(), k.clone());
                k
            }
        };
        match k {
            Known::Value(v) => Ok(v),
            Known::Failed(e) => Err(refused(&e)),
        }
    }

    fn set(&self, name: &str, value: &str) -> std::io::Result<()> {
        let mut known = self.lock();
        if matches!(known.get(name), Some(Known::Value(Some(v))) if v == value) {
            return Ok(());
        }
        self.inner.set(name, value)?;
        known.insert(name.to_string(), Known::Value(Some(value.to_string())));
        Ok(())
    }

    fn delete(&self, name: &str) -> std::io::Result<()> {
        let mut known = self.lock();
        if matches!(known.get(name), Some(Known::Value(None))) {
            return Ok(());
        }
        self.inner.delete(name)?;
        known.insert(name.to_string(), Known::Value(None));
        Ok(())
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

#[cfg(windows)]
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A store that counts every call and can be told to refuse.
    #[derive(Default)]
    struct Counting {
        calls: AtomicUsize,
        refuse: bool,
        values: Mutex<HashMap<String, String>>,
    }

    impl SecretStore for Counting {
        fn get(&self, name: &str) -> std::io::Result<Option<String>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if self.refuse {
                return Err(std::io::Error::other("user denied access"));
            }
            Ok(self.values.lock().unwrap().get(name).cloned())
        }
        fn set(&self, name: &str, value: &str) -> std::io::Result<()> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.values
                .lock()
                .unwrap()
                .insert(name.into(), value.into());
            Ok(())
        }
        fn delete(&self, name: &str) -> std::io::Result<()> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.values.lock().unwrap().remove(name);
            Ok(())
        }
    }

    #[test]
    fn each_secret_is_read_once_per_launch() {
        let c = Cached::new(Counting::default());
        for _ in 0..50 {
            assert_eq!(c.get(DEVICE_TOKEN).unwrap(), None);
            assert_eq!(c.get(PROFILE_KEY).unwrap(), None);
        }
        assert_eq!(c.inner.calls.load(Ordering::SeqCst), 2);

        c.set(DEVICE_TOKEN, "t").unwrap();
        c.set(DEVICE_TOKEN, "t").unwrap();
        c.delete(PROFILE_KEY).unwrap();
        assert_eq!(c.get(DEVICE_TOKEN).unwrap().as_deref(), Some("t"));
        assert_eq!(c.inner.calls.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn a_refused_read_is_not_retried() {
        let c = Cached::new(Counting {
            refuse: true,
            ..Default::default()
        });
        for _ in 0..50 {
            let e = c.get(DEVICE_TOKEN).unwrap_err();
            assert!(e.to_string().contains("Quit and reopen Slipstra"));
        }
        assert_eq!(c.inner.calls.load(Ordering::SeqCst), 1);
    }
}
