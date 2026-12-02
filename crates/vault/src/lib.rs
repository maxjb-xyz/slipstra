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
//! - A new device gets the profile key **wrapped** to its X25519 public key by a device that
//!   already has it. Both screens show the same short [`fingerprint`] so the user can check
//!   they're approving the right computer.
//! - The **recovery code** is the profile key written out for people, with a checksum.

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
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::{Zeroize, ZeroizeOnDrop};

pub use recovery::{parse_recovery_code, recovery_code};

const FORMAT: u8 = 1;
const NONCE_LEN: usize = 24;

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
    #[error("that recovery code isn't right: {0}")]
    RecoveryCode(String),
}

pub type Result<T> = std::result::Result<T, VaultError>;

fn random<const N: usize>() -> [u8; N] {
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

    fn derive(&self, info: &str) -> [u8; 32] {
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

/// Encrypts and decrypts items for one profile.
pub struct Vault {
    cipher: XChaCha20Poly1305,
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
    pub fn new(profile: &ProfileKey) -> Self {
        let mut enc = profile.derive("slipstra/v1/item-encryption");
        let cipher = XChaCha20Poly1305::new((&enc).into());
        enc.zeroize();
        Self {
            cipher,
            mac_key: profile.derive("slipstra/v1/item-key"),
        }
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

    fn aad(key: &str, version: &Hlc) -> Vec<u8> {
        format!("slipstra/v1\0{key}\0{version}").into_bytes()
    }

    pub fn seal(&self, item: &Item) -> SealedOp {
        let key = self.item_key(&item.id, &item.scope);
        let plaintext = serde_json::to_vec(item).expect("items always serialize");
        let nonce: [u8; NONCE_LEN] = random();
        let ct = self
            .cipher
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: &plaintext,
                    aad: &Self::aad(&key, &item.version),
                },
            )
            .expect("encryption with a valid key can't fail");
        let mut out = Vec::with_capacity(1 + NONCE_LEN + ct.len());
        out.push(FORMAT);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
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

    fn blob_aad(id: &str) -> Vec<u8> {
        format!("slipstra/v1\0blob\0{id}").into_bytes()
    }

    /// Encrypt a blob for upload under `id`.
    pub fn seal_blob(&self, id: &str, content: &[u8]) -> Vec<u8> {
        let nonce: [u8; NONCE_LEN] = random();
        let ct = self
            .cipher
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: content,
                    aad: &Self::blob_aad(id),
                },
            )
            .expect("encryption with a valid key can't fail");
        let mut out = Vec::with_capacity(1 + NONCE_LEN + ct.len());
        out.push(FORMAT);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        out
    }

    /// Decrypt a downloaded blob and check it is the content `id` names.
    pub fn open_blob(&self, id: &str, sealed: &[u8]) -> Result<Vec<u8>> {
        let (&format, rest) = sealed
            .split_first()
            .ok_or_else(|| VaultError::Damaged("empty".into()))?;
        if format != FORMAT {
            return Err(VaultError::Format(format));
        }
        if rest.len() < NONCE_LEN {
            return Err(VaultError::Damaged("too short".into()));
        }
        let (nonce, ct) = rest.split_at(NONCE_LEN);
        let content = self
            .cipher
            .decrypt(
                XNonce::from_slice(nonce),
                Payload {
                    msg: ct,
                    aad: &Self::blob_aad(id),
                },
            )
            .map_err(|_| VaultError::Decrypt)?;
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
        let (&format, rest) = bytes
            .split_first()
            .ok_or_else(|| VaultError::Damaged("empty".into()))?;
        if format != FORMAT {
            return Err(VaultError::Format(format));
        }
        if rest.len() < NONCE_LEN {
            return Err(VaultError::Damaged("too short".into()));
        }
        let (nonce, ct) = rest.split_at(NONCE_LEN);
        let plaintext = self
            .cipher
            .decrypt(
                XNonce::from_slice(nonce),
                Payload {
                    msg: ct,
                    aad: &Self::aad(&op.key, &op.version),
                },
            )
            .map_err(|_| VaultError::Decrypt)?;
        let item: Item =
            serde_json::from_slice(&plaintext).map_err(|e| VaultError::Damaged(e.to_string()))?;
        if item.version != op.version || self.item_key(&item.id, &item.scope) != op.key {
            return Err(VaultError::Mismatch);
        }
        Ok(item)
    }
}

/// A device's long-term X25519 key, used to receive the profile key when it's approved.
pub struct DeviceKey(StaticSecret);

impl DeviceKey {
    pub fn generate() -> Self {
        Self(StaticSecret::from(random::<32>()))
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(StaticSecret::from(bytes))
    }

    pub fn to_bytes(&self) -> [u8; 32] {
        self.0.to_bytes()
    }

    pub fn public(&self) -> [u8; 32] {
        PublicKey::from(&self.0).to_bytes()
    }

    /// Decrypt a profile key another device wrapped for this one.
    pub fn unwrap_profile_key(&self, wrapped: &str) -> Result<ProfileKey> {
        let bytes = B64
            .decode(wrapped)
            .map_err(|e| VaultError::Damaged(e.to_string()))?;
        if bytes.len() < 1 + 32 + NONCE_LEN || bytes[0] != FORMAT {
            return Err(VaultError::Damaged("not a wrapped key".into()));
        }
        let eph: [u8; 32] = bytes[1..33].try_into().expect("length checked");
        let nonce = &bytes[33..33 + NONCE_LEN];
        let ct = &bytes[33 + NONCE_LEN..];
        let shared = self.0.diffie_hellman(&PublicKey::from(eph));
        let cipher = wrap_cipher(shared.as_bytes(), &eph, &self.public());
        let mut key = cipher
            .decrypt(XNonce::from_slice(nonce), ct)
            .map_err(|_| VaultError::Decrypt)?;
        let arr: [u8; 32] = key
            .as_slice()
            .try_into()
            .map_err(|_| VaultError::Damaged("wrong key length".into()))?;
        key.zeroize();
        Ok(ProfileKey::from_bytes(arr))
    }
}

fn wrap_cipher(shared: &[u8; 32], eph: &[u8; 32], recipient: &[u8; 32]) -> XChaCha20Poly1305 {
    let mut info = b"slipstra/v1/wrap".to_vec();
    info.extend_from_slice(eph);
    info.extend_from_slice(recipient);
    let mut k = [0u8; 32];
    Hkdf::<Sha256>::new(None, shared)
        .expand(&info, &mut k)
        .expect("32 bytes is a valid HKDF output length");
    let cipher = XChaCha20Poly1305::new((&k).into());
    k.zeroize();
    cipher
}

/// Encrypt the profile key so only the device holding `recipient`'s secret can read it.
pub fn wrap_profile_key(profile: &ProfileKey, recipient: &[u8; 32]) -> String {
    let eph = StaticSecret::from(random::<32>());
    let eph_pub = PublicKey::from(&eph).to_bytes();
    let shared = eph.diffie_hellman(&PublicKey::from(*recipient));
    let cipher = wrap_cipher(shared.as_bytes(), &eph_pub, recipient);
    let nonce: [u8; NONCE_LEN] = random();
    let ct = cipher
        .encrypt(XNonce::from_slice(&nonce), profile.as_bytes().as_slice())
        .expect("encryption with a valid key can't fail");
    let mut out = vec![FORMAT];
    out.extend_from_slice(&eph_pub);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    B64.encode(out)
}

/// Six digits both devices show during approval, e.g. `"482 019"`.
pub fn fingerprint(public: &[u8; 32]) -> String {
    let d = Sha256::digest([b"slipstra/v1/fingerprint".as_slice(), public].concat());
    let n = u32::from_be_bytes([d[0], d[1], d[2], d[3]]) % 1_000_000;
    format!("{:03} {:03}", n / 1000, n % 1000)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests;
