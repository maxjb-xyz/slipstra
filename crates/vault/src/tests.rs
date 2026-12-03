use serde_json::json;
use slipstra_core::{Category, Item, Os, Scope};

use crate::*;

fn item(id: &str, scope: Scope, version: &str) -> Item {
    Item {
        id: id.into(),
        category: Category::Look,
        scope,
        version: version.parse().unwrap(),
        base: None,
        deleted: false,
        excluded_on: vec![],
        children: None,
        value: json!({ "dark": true }).as_object().unwrap().clone(),
    }
}

const V1: &str = "1764615600000-0000-a";
const V2: &str = "1764615600001-0000-a";

#[test]
fn seal_and_open_round_trip() {
    let vault = Vault::new(&ProfileKey::generate());
    let it = item("look:dark-mode", Scope::Everywhere, V1);
    let op = vault.seal(&it);
    assert_eq!(op.key.len(), 64);
    assert!(op
        .key
        .chars()
        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    assert!(!op.ciphertext.contains("dark-mode"));
    assert_eq!(vault.open(&op).unwrap(), it);
    // Fresh nonce every time.
    assert_ne!(vault.seal(&it).ciphertext, op.ciphertext);
}

#[test]
fn item_keys_are_stable_and_scope_specific() {
    let key = ProfileKey::generate();
    let (a, b) = (Vault::new(&key), Vault::new(&key));
    let other = Vault::new(&ProfileKey::generate());
    let k = |v: &Vault, s: Scope| v.item_key("look:dark-mode", &s);
    assert_eq!(k(&a, Scope::Everywhere), k(&b, Scope::Everywhere));
    assert_ne!(k(&a, Scope::Everywhere), k(&a, Scope::Os { os: Os::Macos }));
    assert_ne!(
        k(&a, Scope::Os { os: Os::Macos }),
        k(&a, Scope::Os { os: Os::Linux })
    );
    assert_ne!(k(&a, Scope::Everywhere), k(&other, Scope::Everywhere));
}

#[test]
fn tampering_is_detected() {
    let vault = Vault::new(&ProfileKey::generate());
    let op = vault.seal(&item("look:dark-mode", Scope::Everywhere, V1));

    // The hub bumps the version to win last-writer-wins.
    let mut bumped = op.clone();
    bumped.version = V2.parse().unwrap();
    assert_eq!(vault.open(&bumped), Err(VaultError::Decrypt));

    // The hub moves a ciphertext under another item's key.
    let other = vault.seal(&item("app:vscode", Scope::Everywhere, V1));
    let mut moved = op.clone();
    moved.key = other.key;
    assert_eq!(vault.open(&moved), Err(VaultError::Decrypt));

    // A flipped bit.
    let mut bytes = B64.decode(&op.ciphertext).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    let mut flipped = op.clone();
    flipped.ciphertext = B64.encode(bytes);
    assert_eq!(vault.open(&flipped), Err(VaultError::Decrypt));

    // Another profile's key.
    assert_eq!(
        Vault::new(&ProfileKey::generate()).open(&op),
        Err(VaultError::Decrypt)
    );
}

#[test]
fn approving_a_device_hands_over_the_profile_key() {
    let profile = ProfileKey::generate();
    let new_device = DeviceKey::generate();
    let public = new_device.public();
    assert_eq!(public.len(), device::HYBRID_PUBLIC_LEN);
    let wrapped = wrap_profile_key(&profile, &public).unwrap();
    assert_eq!(B64.decode(&wrapped).unwrap()[0], 2);
    assert_eq!(new_device.unwrap_profile_key(&wrapped).unwrap(), profile);
    assert_eq!(
        DeviceKey::generate().unwrap_profile_key(&wrapped),
        Err(VaultError::Decrypt)
    );
    // Fresh ephemeral keys and nonce every time.
    assert_ne!(wrap_profile_key(&profile, &public).unwrap(), wrapped);
}

#[test]
fn device_keys_survive_storage() {
    let key = DeviceKey::generate();
    let sealed = key.sealed_pq_secret();
    // The ML-KEM secret isn't stored in the clear.
    assert!(sealed.len() > 2400);
    let restored = DeviceKey::from_parts(key.x25519_secret(), &sealed).unwrap();
    assert_eq!(restored.public(), key.public());
    // Without the keychain half, the file is useless.
    assert_eq!(
        DeviceKey::from_parts(DeviceKey::generate().x25519_secret(), &sealed).err(),
        Some(VaultError::Decrypt)
    );
    let profile = ProfileKey::generate();
    let wrapped = wrap_profile_key(&profile, &key.public()).unwrap();
    assert_eq!(restored.unwrap_profile_key(&wrapped).unwrap(), profile);
}

#[test]
fn both_halves_are_needed_to_unwrap() {
    let profile = ProfileKey::generate();
    let device = DeviceKey::generate();
    let wrapped = wrap_profile_key(&profile, &device.public()).unwrap();
    // Same X25519 half, different ML-KEM half: the ML-KEM part alone stops it.
    let same_x = DeviceKey::with_new_pq(device.x25519_secret());
    assert_eq!(same_x.x25519_public(), device.x25519_public());
    assert_eq!(
        same_x.unwrap_profile_key(&wrapped),
        Err(VaultError::Decrypt)
    );
    // Any changed byte, in either ciphertext, is caught.
    let bytes = B64.decode(&wrapped).unwrap();
    for i in [1, 40, 40 + device::MLKEM_CIPHERTEXT_LEN, bytes.len() - 1] {
        let mut flipped = bytes.clone();
        flipped[i] ^= 1;
        assert_eq!(
            device.unwrap_profile_key(&B64.encode(&flipped)),
            Err(VaultError::Decrypt),
            "byte {i}"
        );
    }
}

#[test]
fn older_computers_are_handled() {
    let profile = ProfileKey::generate();
    let device = DeviceKey::generate();
    // Nothing new is wrapped to an X25519-only key.
    assert_eq!(
        wrap_profile_key(&profile, &device.x25519_public()),
        Err(VaultError::OlderDevice)
    );
    assert!(wrap_profile_key(&profile, &[0u8; 100]).is_err());
    // A key an older computer wrapped (X25519 only) still opens after this one updates.
    let old = device::wrap_profile_key_v1(&profile, &device.x25519_public());
    assert_eq!(device.unwrap_profile_key(&old).unwrap(), profile);
}

#[test]
fn fingerprints_are_six_digits() {
    let key = DeviceKey::generate();
    let fp = fingerprint(&key.public());
    // Covers the ML-KEM half too, not just X25519.
    assert_ne!(
        fingerprint(&DeviceKey::with_new_pq(key.x25519_secret()).public()),
        fp
    );
    assert_eq!(fp.len(), 7);
    assert!(fp.chars().enumerate().all(|(i, c)| if i == 3 {
        c == ' '
    } else {
        c.is_ascii_digit()
    }));
}

#[test]
fn recovery_codes_round_trip_and_catch_typos() {
    let key = ProfileKey::generate();
    let code = recovery_code(&key);
    assert_eq!(code.len(), 55 + 10);
    assert_eq!(parse_recovery_code(&code).unwrap(), key);
    let sloppy = code.to_lowercase().replace('-', " ").replace('0', "o");
    assert_eq!(parse_recovery_code(&sloppy).unwrap(), key);

    let mut chars: Vec<char> = code.chars().collect();
    let i = chars
        .iter()
        .position(|c| c.is_ascii_alphanumeric())
        .unwrap();
    chars[i] = if chars[i] == 'A' { 'B' } else { 'A' };
    let typo: String = chars.into_iter().collect();
    assert!(matches!(
        parse_recovery_code(&typo),
        Err(VaultError::RecoveryCode(_))
    ));
    assert!(parse_recovery_code("ABC").is_err());
    assert!(parse_recovery_code(&format!("{code}U")).is_err());
}

#[test]
fn verifier_is_stable_hex_and_not_the_key() {
    let key = ProfileKey::generate();
    let v = vault_verifier(&key);
    assert_eq!(v.len(), 64);
    assert_eq!(v, vault_verifier(&key));
    assert_ne!(v, hex(key.as_bytes()));
}

#[test]
fn blobs_round_trip_and_are_bound_to_their_id() {
    let key = ProfileKey::generate();
    let vault = Vault::new(&key);
    let png = b"\x89PNG not really".to_vec();
    let id = vault.blob_id(&png);
    assert_eq!(id.len(), 64);
    assert_eq!(id, vault.blob_id(&png));
    assert_ne!(id, Vault::new(&ProfileKey::generate()).blob_id(&png));
    let sealed = vault.seal_blob(&id, &png);
    assert_eq!(vault.open_blob(&id, &sealed).unwrap(), png);
    // Stored under another id, or by another account: refused.
    let other = vault.blob_id(b"other");
    assert!(vault.open_blob(&other, &sealed).is_err());
    assert!(Vault::new(&ProfileKey::generate())
        .open_blob(&id, &sealed)
        .is_err());
    let mut flipped = sealed.clone();
    *flipped.last_mut().unwrap() ^= 1;
    assert!(vault.open_blob(&id, &flipped).is_err());
}
