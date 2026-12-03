//! The personal vault (ADR 0002).
//!
//! - A random 32-byte **profile key** is made on the first device and never leaves the user's
//!   devices unencrypted. Two subkeys are derived from it with HKDF-SHA256: one encrypts
//!   items, one computes item keys.
//! - **Item keys** are HMAC-SHA256 over the item id and scope layer, so the hub can do
//!   last-writer-wins per key without learning what the item is.
//! - **Items** are encrypted with XChaCha20-Poly1305 under a random nonce. The item key and
//!   version are bound in as associated data, so the hub can't move a ciphertext to another
//!   key or change its version without the device noticing.
//! - A new device gets the profile key **wrapped** to its public key by a device that already
//!   has it. A device key is hybrid, X25519 plus ML-KEM-768, so the wrapped key stays safe even
//!   against a future quantum computer (see [`device`]). Both screens show the same short
//!   [`fingerprint`] so the user can check they're approving the right computer.
//! - The **recovery code** is the current profile key written out for people, with a checksum.
//! - Removing a computer changes the profile key: see [`keyring`].

pub mod approval;
pub mod device;
pub mod keyring;
mod recovery;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use slipstra_core::{Hlc, Item, Scope};
use zeroize::{Zeroize, ZeroizeOnDrop};

pub use device::{fingerprint, wrap_profile_key, DeviceKey};
pub use keyring::Keyring;
pub use recovery::{parse_recovery_code, recovery_code};

const FORMAT: u8 = 1;
const FORMAT_EPOCH: u8 = 2;
pub(crate) const NONCE_LEN: usize = 24;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum VaultError {
    #[error("this data wasn't encrypted with your profile key, or it was changed")]
    Decrypt,
    #[error("unknown format {0}")]
    Format(u8),
    #[error("damaged data: {0}")]
    Damaged(String),
    #[error("item doesn't match its key or version")]
    Mismatch,
    #[error("that computer runs an older Slipstra: update it, then approve it")]
    OlderDevice,
    #[error("that approval code isn't right: {0}")]
    ApprovalCode(String),
    #[error("this key wasn't sent by a computer you approved with your code")]
    Unapproved,
    #[error("this was encrypted under key epoch {0}, which this computer doesn't have yet")]
    UnknownEpoch(u32),
    #[error("that recovery code isn't right: {0}")]
    RecoveryCode(String),
}

pub type Result<T> = std::result::Result<T, VaultError>;

pub(crate) fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    OsRng.fill_bytes(&mut b);
    b
}

/// The root secret of a personal vault.
#[derive(Clone, Zeroize, ZeroizeOnDrop, PartialEq, Eq)]
pub struct ProfileKey([u8; 32]);

impl std::fmt::Debug for ProfileKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ProfileKey(..)")
    }
}

impl ProfileKey {
    pub fn generate() -> Self {
        Self(random())
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub(crate) fn derive(&self, info: &str) -> [u8; 32] {
        let mut out = [0u8; 32];
        Hkdf::<Sha256>::new(None, &self.0)
            .expand(info.as_bytes(), &mut out)
            .expect("32 bytes is a valid HKDF output length");
        out
    }
}

/// A value derived from the profile key that the server stores only as a hash. A device that
/// knows the recovery code sends it to prove it holds the key, without revealing the key.
pub fn vault_verifier(profile: &ProfileKey) -> String {
    let mut v = profile.derive("slipstra/v1/vault-verifier");
    let out = hex(&v);
    v.zeroize();
    out
}

/// An item ready for the hub: the wire shape of `Op` in `apps/api/src/protocol.ts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SealedOp {
    pub key: String,
    pub version: Hlc,
    pub ciphertext: String,
}

/// Encrypts and decrypts items for one profile, under every key in its [`Keyring`].
///
/// Ciphertexts written at epoch 0 keep format 1: `0x01 | nonce | ct`, with no epoch. Later
/// epochs write format 2: `0x02 | epoch (u32, big-endian) | nonce | ct`, with the epoch bound
/// into the associated data.
pub struct Vault {
    epoch: u32,
    ciphers: std::collections::BTreeMap<u32, XChaCha20Poly1305>,
    mac_key: [u8; 32],
}

impl Drop for Vault {
    fn drop(&mut self) {
        self.mac_key.zeroize();
    }
}

fn scope_label(scope: &Scope) -> String {
    match scope {
        Scope::Everywhere => "everywhere".into(),
        Scope::Os { os } => format!(
            "os:{}",
            serde_json::to_value(os)
                .ok()
                .and_then(|v| v.as_str().map(String::from))
                .unwrap_or_default()
        ),
        Scope::Device { device_id } => format!("device:{device_id}"),
    }
}

impl Vault {
    /// A vault that has never changed its key.
    pub fn new(profile: &ProfileKey) -> Self {
        Self::with_keyring(&Keyring::first(profile.clone()))
    }

    pub fn with_keyring(keyring: &Keyring) -> Self {
        let mut ciphers = std::collections::BTreeMap::new();
        for epoch in 0..=keyring.epoch() {
            if let Some(key) = keyring.key(epoch) {
                let mut enc = key.derive("slipstra/v1/item-encryption");
                ciphers.insert(epoch, XChaCha20Poly1305::new((&enc).into()));
                enc.zeroize();
            }
        }
        Self {
            epoch: keyring.epoch(),
            ciphers,
            mac_key: keyring.root().derive("slipstra/v1/item-key"),
        }
    }

    /// The epoch new ciphertexts are written under.
    pub fn epoch(&self) -> u32 {
        self.epoch
    }

    /// The opaque hub key for an item id on a scope layer: 64 lowercase hex characters.
    pub fn item_key(&self, id: &str, scope: &Scope) -> String {
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(&self.mac_key)
            .expect("HMAC takes any key length");
        mac.update(b"item\0");
        mac.update(id.as_bytes());
        mac.update(b"\0");
        mac.update(scope_label(scope).as_bytes());
        hex(&mac.finalize().into_bytes())
    }

    /// Encrypt `msg` under the current epoch. `context` is bound in as associated data.
    fn encrypt(&self, context: &str, msg: &[u8]) -> Vec<u8> {
        let nonce: [u8; NONCE_LEN] = random();
        let cipher = &self.ciphers[&self.epoch];
        let (header, aad) = if self.epoch == 0 {
            (vec![FORMAT], format!("slipstra/v1\0{context}"))
        } else {
            let mut h = vec![FORMAT_EPOCH];
            h.extend_from_slice(&self.epoch.to_be_bytes());
            (h, format!("slipstra/v2\0{}\0{context}", self.epoch))
        };
        let ct = cipher
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg,
                    aad: aad.as_bytes(),
                },
            )
            .expect("encryption with a valid key can't fail");
        let mut out = Vec::with_capacity(header.len() + NONCE_LEN + ct.len());
        out.extend_from_slice(&header);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        out
    }

    /// Decrypt what [`Vault::encrypt`] wrote, under whichever epoch it names.
    fn decrypt(&self, context: &str, bytes: &[u8]) -> Result<Vec<u8>> {
        let (&format, rest) = bytes
            .split_first()
            .ok_or_else(|| VaultError::Damaged("empty".into()))?;
        let (epoch, aad, rest) = match format {
            FORMAT => (0, format!("slipstra/v1\0{context}"), rest),
            FORMAT_EPOCH => {
                if rest.len() < 4 {
                    return Err(VaultError::Damaged("too short".into()));
                }
                let (e, rest) = rest.split_at(4);
                let epoch = u32::from_be_bytes(e.try_into().expect("length checked"));
                (epoch, format!("slipstra/v2\0{epoch}\0{context}"), rest)
            }
            f => return Err(VaultError::Format(f)),
        };
        if rest.len() < NONCE_LEN {
            return Err(VaultError::Damaged("too short".into()));
        }
        let cipher = self
            .ciphers
            .get(&epoch)
            .ok_or(VaultError::UnknownEpoch(epoch))?;
        let (nonce, ct) = rest.split_at(NONCE_LEN);
        cipher
            .decrypt(
                XNonce::from_slice(nonce),
                Payload {
                    msg: ct,
                    aad: aad.as_bytes(),
                },
            )
            .map_err(|_| VaultError::Decrypt)
    }

    pub fn seal(&self, item: &Item) -> SealedOp {
        let key = self.item_key(&item.id, &item.scope);
        let plaintext = serde_json::to_vec(item).expect("items always serialize");
        let out = self.encrypt(&format!("{key}\0{}", item.version), &plaintext);
        SealedOp {
            key,
            version: item.version.clone(),
            ciphertext: B64.encode(out),
        }
    }

    /// The opaque id for a blob (an image or file stored outside the log): 64 hex characters,
    /// keyed so the server can't tell what's inside. The same content gets the same id.
    pub fn blob_id(&self, content: &[u8]) -> String {
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(&self.mac_key)
            .expect("HMAC takes any key length");
        mac.update(b"blob\0");
        mac.update(&Sha256::digest(content));
        hex(&mac.finalize().into_bytes())
    }

    /// Encrypt a blob for upload under `id`.
    pub fn seal_blob(&self, id: &str, content: &[u8]) -> Vec<u8> {
        self.encrypt(&format!("blob\0{id}"), content)
    }

    /// Decrypt a downloaded blob and check it is the content `id` names.
    pub fn open_blob(&self, id: &str, sealed: &[u8]) -> Result<Vec<u8>> {
        let content = self.decrypt(&format!("blob\0{id}"), sealed)?;
        if self.blob_id(&content) != id {
            return Err(VaultError::Mismatch);
        }
        Ok(content)
    }

    /// Decrypt an op and check the item inside really belongs to its key and version.
    pub fn open(&self, op: &SealedOp) -> Result<Item> {
        let bytes = B64
            .decode(&op.ciphertext)
            .map_err(|e| VaultError::Damaged(e.to_string()))?;
        let plaintext = self.decrypt(&format!("{}\0{}", op.key, op.version), &bytes)?;
        let item: Item =
            serde_json::from_slice(&plaintext).map_err(|e| VaultError::Damaged(e.to_string()))?;
        if item.version != op.version || self.item_key(&item.id, &item.scope) != op.key {
            return Err(VaultError::Mismatch);
        }
        Ok(item)
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests;
