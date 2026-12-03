//! Device keys and handing the profile key to a newly approved computer.
//!
//! A device key is **hybrid**: an X25519 key pair plus an ML-KEM-768 key pair. Its public key
//! is the two public keys side by side (32 + 1184 bytes). To approve a computer, a computer that
//! already holds the profile key runs both key exchanges against it, combines the two shared
//! secrets with HKDF-SHA256, and encrypts the profile key with XChaCha20-Poly1305 under the
//! result. Reading the wrapped key means breaking **both** X25519 and ML-KEM-768, so a copy
//! taken from the server today stays safe against a future quantum computer, and a flaw found
//! later in the young ML-KEM still leaves X25519 standing.
//!
//! The combiner hashes both shared secrets together with the ephemeral X25519 key, the
//! ML-KEM ciphertext and the recipient's whole public key, in the spirit of X-Wing.
//!
//! Wrapped key, format 2: `0x02 | ephemeral X25519 public (32) | ML-KEM ciphertext (1088) |
//! nonce (24) | encrypted profile key (48)`, in standard base64. Format 1 (X25519 only, from
//! earlier versions) can still be read, so a computer an older one approved isn't stranded,
//! but it's never written.
//!
//! Storage: the X25519 secret is 32 bytes and lives in the OS keychain as before. The ML-KEM
//! secret is 2400 bytes, too big for Windows Credential Manager, so it's kept in a file,
//! encrypted under a key derived from the X25519 secret: [`DeviceKey::sealed_pq_secret`].

use aws_lc_rs::kem::{Ciphertext, DecapsulationKey, EncapsulationKey, ML_KEM_768};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroize;

use crate::{random, ProfileKey, Result, VaultError, NONCE_LEN};

/// Length of an X25519 public key: what older computers registered.
pub const X25519_PUBLIC_LEN: usize = 32;
/// Length of an ML-KEM-768 encapsulation key.
pub const MLKEM_PUBLIC_LEN: usize = 1184;
/// Length of an ML-KEM-768 ciphertext.
pub const MLKEM_CIPHERTEXT_LEN: usize = 1088;
/// Length of a hybrid device public key.
pub const HYBRID_PUBLIC_LEN: usize = X25519_PUBLIC_LEN + MLKEM_PUBLIC_LEN;

const WRAP_V1: u8 = 1;
const WRAP_V2: u8 = 2;
const PQ_STORAGE_FORMAT: u8 = 1;
const PQ_STORAGE_AAD: &[u8] = b"slipstra/v2/device-pq-secret";

/// Whether `public` is a hybrid device public key, as opposed to an older X25519-only one.
pub fn is_hybrid(public: &[u8]) -> bool {
    public.len() == HYBRID_PUBLIC_LEN
}

/// A device's long-term key, used to receive the profile key when it's approved.
pub struct DeviceKey {
    x: StaticSecret,
    pq: DecapsulationKey,
    /// The ML-KEM encapsulation key. aws-lc-rs can't derive it from a key loaded from bytes,
    /// so it's kept here; FIPS 203 places it inside the secret key at [`EK_IN_DK`].
    ek: Vec<u8>,
}

/// Where the encapsulation key sits in an ML-KEM-768 decapsulation key (FIPS 203, 7.1):
/// `dk_PKE (1152) | ek (1184) | H(ek) (32) | z (32)`.
const EK_IN_DK: std::ops::Range<usize> = 1152..1152 + MLKEM_PUBLIC_LEN;

impl DeviceKey {
    pub fn generate() -> Self {
        Self::with_new_pq(random())
    }

    /// An older computer's X25519 secret with a new ML-KEM half: how a computer that signed in
    /// before hybrid keys gets one. The X25519 half, and so the X25519 public key the server
    /// already has, stays the same.
    pub fn with_new_pq(x25519_secret: [u8; 32]) -> Self {
        let pq = DecapsulationKey::generate(&ML_KEM_768)
            .expect("ML-KEM-768 key generation doesn't fail");
        let ek = pq
            .encapsulation_key()
            .and_then(|k| k.key_bytes().map(|b| b.as_ref().to_vec()))
            .expect("a new ML-KEM key has a public key");
        Self {
            x: StaticSecret::from(x25519_secret),
            pq,
            ek,
        }
    }

    /// Rebuild a key from the X25519 secret and the sealed ML-KEM secret
    /// ([`DeviceKey::sealed_pq_secret`]).
    pub fn from_parts(x25519_secret: [u8; 32], sealed_pq: &[u8]) -> Result<Self> {
        let x = StaticSecret::from(x25519_secret);
        let (&format, rest) = sealed_pq
            .split_first()
            .ok_or_else(|| VaultError::Damaged("empty device key".into()))?;
        if format != PQ_STORAGE_FORMAT {
            return Err(VaultError::Format(format));
        }
        if rest.len() < NONCE_LEN {
            return Err(VaultError::Damaged("device key too short".into()));
        }
        let (nonce, ct) = rest.split_at(NONCE_LEN);
        let mut secret = storage_cipher(&x)
            .decrypt(
                XNonce::from_slice(nonce),
                Payload {
                    msg: ct,
                    aad: PQ_STORAGE_AAD,
                },
            )
            .map_err(|_| VaultError::Decrypt)?;
        let pq = DecapsulationKey::new(&ML_KEM_768, &secret);
        let ek = secret.get(EK_IN_DK).map(<[u8]>::to_vec);
        secret.zeroize();
        let (Ok(pq), Some(ek)) = (pq, ek) else {
            return Err(VaultError::Damaged("not an ML-KEM-768 key".into()));
        };
        Ok(Self { x, pq, ek })
    }

    /// The X25519 secret, for the OS keychain.
    pub fn x25519_secret(&self) -> [u8; 32] {
        self.x.to_bytes()
    }

    /// The ML-KEM secret, encrypted under a key derived from the X25519 secret, for a file
    /// beside the keychain entry. Reading it needs the keychain entry too.
    pub fn sealed_pq_secret(&self) -> Vec<u8> {
        let bytes = self
            .pq
            .key_bytes()
            .expect("an ML-KEM key can be written out");
        let nonce: [u8; NONCE_LEN] = random();
        let ct = storage_cipher(&self.x)
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: bytes.as_ref(),
                    aad: PQ_STORAGE_AAD,
                },
            )
            .expect("encryption with a valid key can't fail");
        let mut out = Vec::with_capacity(1 + NONCE_LEN + ct.len());
        out.push(PQ_STORAGE_FORMAT);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        out
    }

    /// The X25519 public key alone: what an older version of this computer registered.
    pub fn x25519_public(&self) -> [u8; 32] {
        PublicKey::from(&self.x).to_bytes()
    }

    /// The hybrid public key: X25519 then ML-KEM-768, [`HYBRID_PUBLIC_LEN`] bytes.
    pub fn public(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HYBRID_PUBLIC_LEN);
        out.extend_from_slice(&self.x25519_public());
        out.extend_from_slice(&self.ek);
        out
    }

    /// Decrypt a profile key another device wrapped for this one.
    pub fn unwrap_profile_key(&self, wrapped: &str) -> Result<ProfileKey> {
        let bytes = B64
            .decode(wrapped)
            .map_err(|e| VaultError::Damaged(e.to_string()))?;
        match bytes.first() {
            Some(&WRAP_V2) => self.unwrap_v2(&bytes[1..]),
            Some(&WRAP_V1) => self.unwrap_v1(&bytes[1..]),
            _ => Err(VaultError::Damaged("not a wrapped key".into())),
        }
    }

    fn unwrap_v2(&self, bytes: &[u8]) -> Result<ProfileKey> {
        if bytes.len() < X25519_PUBLIC_LEN + MLKEM_CIPHERTEXT_LEN + NONCE_LEN {
            return Err(VaultError::Damaged("not a wrapped key".into()));
        }
        let (eph, rest) = bytes.split_at(X25519_PUBLIC_LEN);
        let (kem_ct, rest) = rest.split_at(MLKEM_CIPHERTEXT_LEN);
        let (nonce, ct) = rest.split_at(NONCE_LEN);
        let eph: [u8; 32] = eph.try_into().expect("length checked");
        let x_shared = self.x.diffie_hellman(&PublicKey::from(eph));
        let pq_shared = self
            .pq
            .decapsulate(Ciphertext::from(kem_ct))
            .map_err(|_| VaultError::Decrypt)?;
        let cipher = hybrid_cipher(
            pq_shared.as_ref(),
            x_shared.as_bytes(),
            &eph,
            kem_ct,
            &self.public(),
        );
        open_profile_key(&cipher, nonce, ct)
    }

    fn unwrap_v1(&self, bytes: &[u8]) -> Result<ProfileKey> {
        if bytes.len() < X25519_PUBLIC_LEN + NONCE_LEN {
            return Err(VaultError::Damaged("not a wrapped key".into()));
        }
        let eph: [u8; 32] = bytes[..32].try_into().expect("length checked");
        let nonce = &bytes[32..32 + NONCE_LEN];
        let ct = &bytes[32 + NONCE_LEN..];
        let shared = self.x.diffie_hellman(&PublicKey::from(eph));
        let mut info = b"slipstra/v1/wrap".to_vec();
        info.extend_from_slice(&eph);
        info.extend_from_slice(&self.x25519_public());
        let cipher = derive_cipher(shared.as_bytes(), &info);
        open_profile_key(&cipher, nonce, ct)
    }
}

fn storage_cipher(x: &StaticSecret) -> XChaCha20Poly1305 {
    let mut secret = x.to_bytes();
    let cipher = derive_cipher(&secret, b"slipstra/v2/device-pq-storage");
    secret.zeroize();
    cipher
}

fn derive_cipher(ikm: &[u8], info: &[u8]) -> XChaCha20Poly1305 {
    let mut k = [0u8; 32];
    Hkdf::<Sha256>::new(None, ikm)
        .expand(info, &mut k)
        .expect("32 bytes is a valid HKDF output length");
    let cipher = XChaCha20Poly1305::new((&k).into());
    k.zeroize();
    cipher
}

/// Both shared secrets go in as key material; everything either side sent or holds publicly
/// goes in as context, so neither ciphertext can be swapped or reused for another recipient.
fn hybrid_cipher(
    pq_shared: &[u8],
    x_shared: &[u8; 32],
    eph: &[u8; 32],
    kem_ct: &[u8],
    recipient: &[u8],
) -> XChaCha20Poly1305 {
    let mut ikm = Vec::with_capacity(64);
    ikm.extend_from_slice(pq_shared);
    ikm.extend_from_slice(x_shared);
    let mut info = b"slipstra/v2/wrap\0x25519-mlkem768\0".to_vec();
    info.extend_from_slice(eph);
    info.extend_from_slice(kem_ct);
    info.extend_from_slice(recipient);
    let cipher = derive_cipher(&ikm, &info);
    ikm.zeroize();
    cipher
}

fn open_profile_key(cipher: &XChaCha20Poly1305, nonce: &[u8], ct: &[u8]) -> Result<ProfileKey> {
    let mut key = cipher
        .decrypt(XNonce::from_slice(nonce), ct)
        .map_err(|_| VaultError::Decrypt)?;
    let arr: std::result::Result<[u8; 32], _> = key.as_slice().try_into();
    key.zeroize();
    arr.map(ProfileKey::from_bytes)
        .map_err(|_| VaultError::Damaged("wrong key length".into()))
}

/// Encrypt the profile key so only the device holding `recipient`'s secrets can read it.
/// `recipient` must be a hybrid public key: an older computer's X25519-only key is refused
/// with [`VaultError::OlderDevice`], so nothing new is wrapped without ML-KEM.
pub fn wrap_profile_key(profile: &ProfileKey, recipient: &[u8]) -> Result<String> {
    if recipient.len() == X25519_PUBLIC_LEN {
        return Err(VaultError::OlderDevice);
    }
    if !is_hybrid(recipient) {
        return Err(VaultError::Damaged("not a device public key".into()));
    }
    let (x_pub, ek) = recipient.split_at(X25519_PUBLIC_LEN);
    let x_pub: [u8; 32] = x_pub.try_into().expect("length checked");
    let ek = EncapsulationKey::new(&ML_KEM_768, ek)
        .map_err(|_| VaultError::Damaged("not an ML-KEM-768 key".into()))?;
    let (kem_ct, pq_shared) = ek
        .encapsulate()
        .map_err(|_| VaultError::Damaged("ML-KEM encapsulation failed".into()))?;

    let eph = StaticSecret::from(random::<32>());
    let eph_pub = PublicKey::from(&eph).to_bytes();
    let x_shared = eph.diffie_hellman(&PublicKey::from(x_pub));

    let cipher = hybrid_cipher(
        pq_shared.as_ref(),
        x_shared.as_bytes(),
        &eph_pub,
        kem_ct.as_ref(),
        recipient,
    );
    let nonce: [u8; NONCE_LEN] = random();
    let ct = cipher
        .encrypt(XNonce::from_slice(&nonce), profile.as_bytes().as_slice())
        .expect("encryption with a valid key can't fail");
    let mut out = Vec::with_capacity(1 + 32 + MLKEM_CIPHERTEXT_LEN + NONCE_LEN + ct.len());
    out.push(WRAP_V2);
    out.extend_from_slice(&eph_pub);
    out.extend_from_slice(kem_ct.as_ref());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(B64.encode(out))
}

/// Six digits both devices show during approval, e.g. `"482 019"`. Taken over the whole
/// public key, so both the X25519 and the ML-KEM half are covered.
pub fn fingerprint(public: &[u8]) -> String {
    let d = Sha256::digest([b"slipstra/v1/fingerprint".as_slice(), public].concat());
    let n = u32::from_be_bytes([d[0], d[1], d[2], d[3]]) % 1_000_000;
    format!("{:03} {:03}", n / 1000, n % 1000)
}

/// Wrap the old way (X25519 only), so tests can check older wrapped keys still open.
#[cfg(test)]
pub(crate) fn wrap_profile_key_v1(profile: &ProfileKey, recipient: &[u8; 32]) -> String {
    let eph = StaticSecret::from(random::<32>());
    let eph_pub = PublicKey::from(&eph).to_bytes();
    let shared = eph.diffie_hellman(&PublicKey::from(*recipient));
    let mut info = b"slipstra/v1/wrap".to_vec();
    info.extend_from_slice(&eph_pub);
    info.extend_from_slice(recipient);
    let cipher = derive_cipher(shared.as_bytes(), &info);
    let nonce: [u8; NONCE_LEN] = random();
    let ct = cipher
        .encrypt(XNonce::from_slice(&nonce), profile.as_bytes().as_slice())
        .unwrap();
    let mut out = vec![WRAP_V1];
    out.extend_from_slice(&eph_pub);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    B64.encode(out)
}
