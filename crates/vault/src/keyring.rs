//! Key epochs: changing the profile key when a computer is removed.
//!
//! A removed computer still knows the profile key it had. So removing one makes a new profile
//! key (the next **epoch**) that only the remaining computers receive, and a new recovery code
//! (the recovery code is the current profile key). Everything written from then on is
//! encrypted under the new key, so the removed computer can't read it.
//!
//! Data written before stays where it is, encrypted under the older keys: re-encrypting it
//! would gain nothing, since the removed computer could already read it. The older keys are
//! kept in the **keyring**, which is stored on the server encrypted under the current key, so
//! any computer (or the recovery code) holding the current key can still read everything.
//!
//! Item keys and blob ids stay computed from the very first key (epoch 0), so the hub's
//! last-writer-wins per item carries on across epochs. A removed computer can still compute
//! those names; that only says which items change, and it no longer has access to the hub.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

use crate::{random, ProfileKey, Result, VaultError, NONCE_LEN};

const SEALED_FORMAT: u8 = 1;

/// The current profile key and every earlier one.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Keyring {
    epoch: u32,
    current: ProfileKey,
    /// Earlier keys, oldest first: `(epoch, key)` for every epoch below `epoch`.
    history: Vec<(u32, ProfileKey)>,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    epoch: u32,
    history: Vec<(u32, String)>,
}

impl Keyring {
    /// A vault that has never changed its key: epoch 0, no history.
    pub fn first(key: ProfileKey) -> Self {
        Self {
            epoch: 0,
            current: key,
            history: Vec::new(),
        }
    }

    pub fn epoch(&self) -> u32 {
        self.epoch
    }

    /// The current key: what's wrapped to computers and written out as the recovery code.
    pub fn current(&self) -> &ProfileKey {
        &self.current
    }

    /// The key of `epoch`, current or earlier.
    pub fn key(&self, epoch: u32) -> Option<&ProfileKey> {
        if epoch == self.epoch {
            return Some(&self.current);
        }
        self.history
            .iter()
            .find(|(e, _)| *e == epoch)
            .map(|(_, k)| k)
    }

    /// The first key, which item keys and blob ids are computed from.
    pub fn root(&self) -> &ProfileKey {
        self.history
            .first()
            .map(|(_, k)| k)
            .unwrap_or(&self.current)
    }

    /// The next epoch: a new random current key, with this one moved into the history.
    pub fn rotate(&self) -> Self {
        let mut history = self.history.clone();
        history.push((self.epoch, self.current.clone()));
        Self {
            epoch: self.epoch + 1,
            current: ProfileKey::generate(),
            history,
        }
    }

    /// Whether `newer` continues this keyring: it holds this keyring's current key under the
    /// same epoch, and every earlier one. A computer accepts a new key only if it does, which
    /// shows whoever made it knew the key this computer already has.
    pub fn is_continued_by(&self, newer: &Keyring) -> bool {
        newer.epoch > self.epoch
            && newer.key(self.epoch) == Some(&self.current)
            && self.history.iter().all(|(e, k)| newer.key(*e) == Some(k))
    }

    /// The history, encrypted under the current key, for the server. `None` at epoch 0, which
    /// has no history.
    pub fn seal(&self) -> Option<String> {
        if self.epoch == 0 {
            return None;
        }
        let stored = Stored {
            epoch: self.epoch,
            history: self
                .history
                .iter()
                .map(|(e, k)| (*e, B64.encode(k.as_bytes())))
                .collect(),
        };
        let mut json = serde_json::to_vec(&stored).expect("keyrings serialize");
        let nonce: [u8; NONCE_LEN] = random();
        let ct = cipher(&self.current)
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: &json,
                    aad: &aad(self.epoch),
                },
            )
            .expect("encryption with a valid key can't fail");
        json.zeroize();
        let mut out = vec![SEALED_FORMAT];
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        Some(B64.encode(out))
    }

    /// The keyring for `current` at `epoch`, opening the sealed history from the server.
    /// `sealed` must be present for any epoch above 0.
    pub fn open(current: ProfileKey, epoch: u32, sealed: Option<&str>) -> Result<Self> {
        if epoch == 0 {
            return Ok(Self::first(current));
        }
        let sealed = sealed.ok_or_else(|| VaultError::Damaged("the keyring is missing".into()))?;
        let bytes = B64
            .decode(sealed.trim())
            .map_err(|e| VaultError::Damaged(e.to_string()))?;
        let (&format, rest) = bytes
            .split_first()
            .ok_or_else(|| VaultError::Damaged("empty keyring".into()))?;
        if format != SEALED_FORMAT {
            return Err(VaultError::Format(format));
        }
        if rest.len() < NONCE_LEN {
            return Err(VaultError::Damaged("keyring too short".into()));
        }
        let (nonce, ct) = rest.split_at(NONCE_LEN);
        let mut json = cipher(&current)
            .decrypt(
                XNonce::from_slice(nonce),
                Payload {
                    msg: ct,
                    aad: &aad(epoch),
                },
            )
            .map_err(|_| VaultError::Decrypt)?;
        let stored: std::result::Result<Stored, _> = serde_json::from_slice(&json);
        json.zeroize();
        let stored = stored.map_err(|e| VaultError::Damaged(e.to_string()))?;
        if stored.epoch != epoch {
            return Err(VaultError::Mismatch);
        }
        let mut history = Vec::with_capacity(stored.history.len());
        for (e, k) in stored.history {
            let mut bytes = B64
                .decode(k)
                .map_err(|e| VaultError::Damaged(e.to_string()))?;
            let arr: std::result::Result<[u8; 32], _> = bytes.as_slice().try_into();
            bytes.zeroize();
            let arr = arr.map_err(|_| VaultError::Damaged("wrong key length".into()))?;
            history.push((e, ProfileKey::from_bytes(arr)));
        }
        // Every epoch below the current one, in order, exactly once.
        if history.len() != epoch as usize
            || history
                .iter()
                .enumerate()
                .any(|(i, (e, _))| *e as usize != i)
        {
            return Err(VaultError::Damaged("the keyring skips an epoch".into()));
        }
        Ok(Self {
            epoch,
            current,
            history,
        })
    }
}

fn cipher(key: &ProfileKey) -> XChaCha20Poly1305 {
    let mut k = key.derive("slipstra/v2/keyring");
    let c = XChaCha20Poly1305::new((&k).into());
    k.zeroize();
    c
}

fn aad(epoch: u32) -> Vec<u8> {
    format!("slipstra/v2/keyring\0{epoch}").into_bytes()
}
