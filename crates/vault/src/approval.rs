//! The approval code: how a computer that already has the profile key and a new one prove
//! themselves to each other, without trusting the server in between.
//!
//! The new computer makes a random 8-character code and shows it. It never leaves that
//! computer except through the person, who types it on the computer approving it. Both
//! computers stretch it with Argon2id (64 MiB), salted with the new computer's public key, into
//! an approval key, and use that key for two HMAC-SHA256 tags:
//!
//! - the **device tag**, which the new computer publishes with its public key. The approving
//!   computer checks it before wrapping anything, so the server can't slip in a key of its
//!   own;
//! - the **wrap tag**, which the approving computer adds to the wrapped profile key. The new
//!   computer checks it before using the key, so the server can't hand it a key of its own.
//!
//! 40 bits typed by a person are enough because they are never checked online by anyone who
//! could guess: the server only sees the tags, and testing one guess against a tag costs a
//! 64 MiB Argon2id run, so trying them all would take thousands of core-years.

use argon2::{Algorithm, Argon2, Params, Version};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use hmac::{Hmac, Mac};
use rand_core::{OsRng, RngCore};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::{Result, VaultError};

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const CODE_LEN: usize = 8;
/// Separates the wrapped key from its wrap tag in what the server stores.
const TAG_SEPARATOR: char = '.';

/// A new random approval code, e.g. `"K7Q2-M9XD"`.
pub fn new_code() -> String {
    let mut out = String::with_capacity(CODE_LEN + 1);
    for i in 0..CODE_LEN {
        if i == CODE_LEN / 2 {
            out.push('-');
        }
        out.push(ALPHABET[(OsRng.next_u32() % 32) as usize] as char);
    }
    out
}

/// The code as typed, checked and normalized: case, spaces and dashes don't matter, and
/// O/I/L read as 0/1/1.
pub fn normalize_code(code: &str) -> Result<String> {
    let bad = |m: &str| VaultError::ApprovalCode(m.into());
    let mut out = String::with_capacity(CODE_LEN);
    for c in code.chars().filter(|c| !matches!(c, '-' | ' ')) {
        let c = match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        };
        if !ALPHABET.contains(&(c as u8)) || !c.is_ascii() {
            return Err(bad(&format!("'{c}' isn't used in approval codes")));
        }
        out.push(c);
    }
    if out.len() != CODE_LEN {
        return Err(bad("it's 8 characters, like K7Q2-M9XD"));
    }
    Ok(out)
}

/// The key both computers derive from the approval code and the new computer's public key.
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct ApprovalKey([u8; 32]);

impl ApprovalKey {
    /// Takes about a second: Argon2id with 64 MiB.
    pub fn derive(code: &str, device_public: &[u8]) -> Result<Self> {
        let code = normalize_code(code)?;
        let salt =
            Sha256::digest([b"slipstra/v1/approval-salt".as_slice(), device_public].concat());
        let params = Params::new(64 * 1024, 3, 1, Some(32)).expect("valid Argon2 parameters");
        let mut out = [0u8; 32];
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(code.as_bytes(), &salt, &mut out)
            .map_err(|e| VaultError::Damaged(e.to_string()))?;
        Ok(Self(out))
    }

    fn mac(&self, label: &[u8], parts: &[&[u8]]) -> Hmac<Sha256> {
        let mut mac =
            <Hmac<Sha256> as Mac>::new_from_slice(&self.0).expect("HMAC takes any key length");
        mac.update(label);
        for p in parts {
            mac.update(&(p.len() as u64).to_be_bytes());
            mac.update(p);
        }
        mac
    }

    fn tag(&self, label: &[u8], parts: &[&[u8]]) -> [u8; 32] {
        self.mac(label, parts).finalize().into_bytes().into()
    }

    /// Constant-time check of a base64 tag.
    fn check(&self, label: &[u8], parts: &[&[u8]], tag_b64: &str) -> bool {
        B64.decode(tag_b64.trim())
            .is_ok_and(|tag| self.mac(label, parts).verify_slice(&tag).is_ok())
    }

    /// The tag the new computer publishes with its public key.
    pub fn device_tag(&self, device_public: &[u8]) -> String {
        B64.encode(self.tag(b"slipstra/v1/approval/device", &[device_public]))
    }

    pub fn check_device_tag(&self, device_public: &[u8], tag: &str) -> bool {
        self.check(b"slipstra/v1/approval/device", &[device_public], tag)
    }

    /// The wrapped key with its wrap tag, as the server stores it: `<wrapped>.<tag>`.
    pub fn tag_wrapped(&self, device_public: &[u8], wrapped: &str) -> String {
        let tag = self.tag(
            b"slipstra/v1/approval/wrap",
            &[device_public, wrapped.as_bytes()],
        );
        format!("{wrapped}{TAG_SEPARATOR}{}", B64.encode(tag))
    }

    /// The wrapped key from [`ApprovalKey::tag_wrapped`], if its tag checks out.
    pub fn check_wrapped<'a>(&self, device_public: &[u8], tagged: &'a str) -> Result<&'a str> {
        let (wrapped, tag) = split_tagged(tagged);
        let tag = tag.ok_or(VaultError::Unapproved)?;
        if self.check(
            b"slipstra/v1/approval/wrap",
            &[device_public, wrapped.as_bytes()],
            tag,
        ) {
            Ok(wrapped)
        } else {
            Err(VaultError::Unapproved)
        }
    }
}

/// A wrapped key as stored, split into the wrapped key and its wrap tag, if it has one. Keys
/// wrapped when the profile key changes have none: those are checked against the keyring.
pub fn split_tagged(stored: &str) -> (&str, Option<&str>) {
    match stored.split_once(TAG_SEPARATOR) {
        Some((w, t)) => (w, Some(t)),
        None => (stored, None),
    }
}
