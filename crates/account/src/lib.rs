//! The device's side of accounts: sign in with an email code, create or join the personal
//! vault, approve and revoke other computers, recover with the recovery code.
//!
//! Non-secret state lives in `account.json` in the agent's data folder; the device token,
//! the device key and the profile key live in the [`store::SecretStore`].

pub mod api;
pub mod store;

use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use slipstra_vault::{
    fingerprint, parse_recovery_code, recovery_code, vault_verifier, wrap_profile_key, DeviceKey,
    ProfileKey, Vault,
};

use api::Api;
use store::{SecretStore, DEVICE_KEY, DEVICE_TOKEN, PROFILE_KEY};

#[derive(Debug, thiserror::Error)]
pub enum AccountError {
    #[error("not signed in")]
    NotSignedIn,
    #[error("{0}")]
    SignedOut(String),
    #[error("can't reach Slipstra: {0}")]
    Network(String),
    #[error("{0}")]
    Server(String),
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Vault(#[from] slipstra_vault::VaultError),
    #[error("keychain: {0}")]
    Store(#[from] std::io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, AccountError>;

/// What the app shows about this computer's account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountState {
    pub api_url: String,
    pub email: String,
    pub account_id: String,
    pub device_id: String,
    /// `pending`, `approved`, or `revoked`.
    pub status: String,
    /// Six digits to compare with the approving computer's screen.
    pub fingerprint: String,
    /// Whether this computer holds the profile key and can sync.
    #[serde(default)]
    pub has_vault: bool,
}

/// Result of entering the emailed code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignedIn {
    pub state: AccountState,
    /// Set only when this sign-in created the account. Shown once, never stored.
    pub recovery_code: Option<String>,
}

/// Another computer on the account, as this one sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSummary {
    pub id: String,
    pub name: String,
    pub os: String,
    pub status: String,
    pub fingerprint: String,
    pub this_device: bool,
    pub created_at: u64,
}

fn decode_key(b64: &str) -> Result<[u8; 32]> {
    B64.decode(b64.trim())
        .ok()
        .and_then(|v| <[u8; 32]>::try_from(v).ok())
        .ok_or_else(|| AccountError::Invalid("stored key is damaged".into()))
}

fn valid_device_id(id: &str) -> Result<&str> {
    if !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        Ok(id)
    } else {
        Err(AccountError::Invalid(format!("{id} isn't a device id")))
    }
}

pub struct Account {
    state_path: PathBuf,
    secrets: Box<dyn SecretStore>,
}

impl Account {
    pub fn new(data_dir: &Path, secrets: Box<dyn SecretStore>) -> Self {
        Self {
            state_path: data_dir.join("account.json"),
            secrets,
        }
    }

    pub fn state(&self) -> Result<Option<AccountState>> {
        match std::fs::read(&self.state_path) {
            Ok(b) => Ok(Some(serde_json::from_slice(&b)?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn save(&self, state: &AccountState) -> Result<()> {
        if let Some(dir) = self.state_path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.state_path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(state)?)?;
        std::fs::rename(tmp, &self.state_path)?;
        Ok(())
    }

    fn signed_in(&self) -> Result<(AccountState, String, Api)> {
        let state = self.state()?.ok_or(AccountError::NotSignedIn)?;
        let token = self
            .secrets
            .get(DEVICE_TOKEN)?
            .ok_or(AccountError::NotSignedIn)?;
        let api = Api::new(&state.api_url);
        Ok((state, token, api))
    }

    /// This device's key, made on first use and kept across sign-ins.
    fn device_key(&self) -> Result<DeviceKey> {
        if let Some(b64) = self.secrets.get(DEVICE_KEY)? {
            return Ok(DeviceKey::from_bytes(decode_key(&b64)?));
        }
        let key = DeviceKey::generate();
        self.secrets.set(DEVICE_KEY, &B64.encode(key.to_bytes()))?;
        Ok(key)
    }

    fn profile_key(&self) -> Result<Option<ProfileKey>> {
        self.secrets
            .get(PROFILE_KEY)?
            .map(|b64| decode_key(&b64).map(ProfileKey::from_bytes))
            .transpose()
    }

    fn store_profile_key(&self, key: &ProfileKey) -> Result<()> {
        self.secrets.set(PROFILE_KEY, &B64.encode(key.as_bytes()))?;
        Ok(())
    }

    /// The vault for syncing, once this computer is approved and holds the profile key.
    pub fn vault(&self) -> Result<Option<Vault>> {
        Ok(self.profile_key()?.map(|k| Vault::new(&k)))
    }

    /// The device token for the sync connection.
    pub fn token(&self) -> Result<Option<String>> {
        Ok(self.secrets.get(DEVICE_TOKEN)?)
    }

    /// Encrypt and upload a blob of `kind` (e.g. "clip"); returns its id.
    pub async fn upload_blob(&self, kind: &str, content: &[u8]) -> Result<String> {
        let (_, token, api) = self.signed_in()?;
        let vault = self.vault()?.ok_or(AccountError::NotSignedIn)?;
        let id = vault.blob_id(content);
        let sealed = vault.seal_blob(&id, content);
        api.put_blob(&token, kind, &id, sealed).await?;
        Ok(id)
    }

    /// Download and decrypt a blob, checking it's the content its id names.
    pub async fn download_blob(&self, kind: &str, id: &str) -> Result<Vec<u8>> {
        let (_, token, api) = self.signed_in()?;
        let vault = self.vault()?.ok_or(AccountError::NotSignedIn)?;
        let sealed = api.get_blob(&token, kind, id).await?;
        Ok(vault.open_blob(id, &sealed)?)
    }

    /// The API this computer signed in to, if any.
    pub fn api_url(&self) -> Option<String> {
        self.state().ok().flatten().map(|s| s.api_url)
    }

    /// Publish a setup page from this computer; answers `{ id, url }`.
    pub async fn publish_setup(&self, body: &serde_json::Value) -> Result<serde_json::Value> {
        let (_, token, api) = self.signed_in()?;
        api.publish_setup(&token, body).await
    }

    pub async fn my_setups(&self) -> Result<serde_json::Value> {
        let (_, token, api) = self.signed_in()?;
        api.my_setups(&token).await
    }

    pub async fn delete_setup(&self, id: &str) -> Result<()> {
        let (_, token, api) = self.signed_in()?;
        api.delete_setup(&token, id).await
    }

    /// Step 1: email a code.
    pub async fn start_sign_in(api_url: &str, email: &str) -> Result<()> {
        Api::new(api_url).start(email).await
    }

    /// Step 2: enter the code. The first computer on an account creates the vault and gets the
    /// recovery code; later ones wait for approval.
    pub async fn finish_sign_in(
        &self,
        api_url: &str,
        email: &str,
        code: &str,
        device_name: &str,
        os: &str,
    ) -> Result<SignedIn> {
        let device = self.device_key()?;
        let public = device.public();
        let api = Api::new(api_url);
        let res = api
            .verify(email, code, device_name, os, &B64.encode(public))
            .await?;
        self.secrets.set(DEVICE_TOKEN, &res.token)?;
        // A different account's profile key must never be reused.
        self.secrets.delete(PROFILE_KEY)?;
        let mut recovery = None;
        if res.new_account {
            let key = ProfileKey::generate();
            self.store_profile_key(&key)?;
            api.set_verifier(&res.token, &vault_verifier(&key)).await?;
            recovery = Some(recovery_code(&key));
        }
        let state = AccountState {
            api_url: api_url.trim_end_matches('/').into(),
            email: email.trim().to_lowercase(),
            account_id: res.account_id,
            device_id: res.device_id,
            status: res.status,
            fingerprint: fingerprint(&public),
            has_vault: res.new_account,
        };
        self.save(&state)?;
        Ok(SignedIn {
            state,
            recovery_code: recovery,
        })
    }

    /// Check with the server; a newly approved computer picks up its profile key here.
    pub async fn refresh(&self) -> Result<AccountState> {
        let (mut state, token, api) = self.signed_in()?;
        let me = match api.me(&token).await {
            Ok(me) => me,
            Err(AccountError::SignedOut(_)) => {
                state.status = "revoked".into();
                state.has_vault = false;
                self.secrets.delete(PROFILE_KEY)?;
                self.secrets.delete(DEVICE_TOKEN)?;
                self.save(&state)?;
                return Ok(state);
            }
            Err(e) => return Err(e),
        };
        state.status = me.status.clone();
        if me.status == "approved" && self.profile_key()?.is_none() {
            if let Some(wrapped) = &me.wrapped_key {
                let key = self.device_key()?.unwrap_profile_key(wrapped)?;
                self.store_profile_key(&key)?;
            }
        }
        state.has_vault = self.profile_key()?.is_some();
        self.save(&state)?;
        Ok(state)
    }

    pub async fn devices(&self) -> Result<Vec<DeviceSummary>> {
        let (state, token, api) = self.signed_in()?;
        Ok(api
            .devices(&token)
            .await?
            .into_iter()
            .map(|d| DeviceSummary {
                fingerprint: decode_key(&d.public_key)
                    .map(|k| fingerprint(&k))
                    .unwrap_or_default(),
                this_device: d.id == state.device_id,
                id: d.id,
                name: d.name,
                os: d.os,
                status: d.status,
                created_at: d.created_at,
            })
            .collect())
    }

    /// Approve a waiting computer: hand it the profile key, encrypted to its device key.
    /// The person should first check that its fingerprint matches what that computer shows.
    pub async fn approve(&self, device_id: &str) -> Result<()> {
        let id = valid_device_id(device_id)?;
        let (_, token, api) = self.signed_in()?;
        let key = self.profile_key()?.ok_or_else(|| {
            AccountError::Invalid("this computer can't approve others until it's approved".into())
        })?;
        let target = api
            .devices(&token)
            .await?
            .into_iter()
            .find(|d| d.id == id && d.status == "pending")
            .ok_or_else(|| AccountError::Invalid("no computer waiting with that id".into()))?;
        let wrapped = wrap_profile_key(&key, &decode_key(&target.public_key)?);
        api.approve(&token, id, &wrapped).await
    }

    pub async fn revoke(&self, device_id: &str) -> Result<()> {
        let id = valid_device_id(device_id)?;
        let (_, token, api) = self.signed_in()?;
        api.revoke(&token, id).await
    }

    /// Approve this computer with the recovery code instead of another computer.
    pub async fn recover(&self, code: &str) -> Result<AccountState> {
        let key = parse_recovery_code(code)?;
        let (_, token, api) = self.signed_in()?;
        api.recover(&token, &vault_verifier(&key)).await?;
        self.store_profile_key(&key)?;
        self.refresh().await
    }

    /// Sign this computer out: revoke it on the server if possible and forget its secrets.
    /// The device key is kept so the computer keeps one identity.
    pub async fn sign_out(&self) -> Result<()> {
        if let Ok((state, token, api)) = self.signed_in() {
            let _ = api.revoke(&token, &state.device_id).await;
        }
        self.secrets.delete(DEVICE_TOKEN)?;
        self.secrets.delete(PROFILE_KEY)?;
        match std::fs::remove_file(&self.state_path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::store::FileStore;
    use super::*;

    #[test]
    fn file_store_round_trips_and_is_private() {
        let dir = tempfile::tempdir().unwrap();
        let s = FileStore::new(dir.path().join("secrets"));
        assert_eq!(s.get("x").unwrap(), None);
        s.set("x", "secret").unwrap();
        assert_eq!(s.get("x").unwrap().as_deref(), Some("secret"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join("secrets/x"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        s.delete("x").unwrap();
        s.delete("x").unwrap();
        assert_eq!(s.get("x").unwrap(), None);
    }

    #[test]
    fn device_key_is_created_once() {
        let dir = tempfile::tempdir().unwrap();
        let a = Account::new(dir.path(), Box::new(FileStore::new(dir.path().join("s"))));
        let k1 = a.device_key().unwrap().public();
        assert_eq!(a.device_key().unwrap().public(), k1);
        assert!(a.vault().unwrap().is_none());
        assert!(a.state().unwrap().is_none());
    }

    #[test]
    fn device_ids_are_checked_before_use_in_urls() {
        assert!(valid_device_id("dev_abc123").is_ok());
        assert!(valid_device_id("../accounts").is_err());
        assert!(valid_device_id("").is_err());
    }

    #[tokio::test]
    async fn signed_out_calls_fail_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let a = Account::new(dir.path(), Box::new(FileStore::new(dir.path().join("s"))));
        assert!(matches!(a.devices().await, Err(AccountError::NotSignedIn)));
        assert!(matches!(a.refresh().await, Err(AccountError::NotSignedIn)));
        a.sign_out().await.unwrap();
    }
}
