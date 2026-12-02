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
    let wrapped = wrap_profile_key(&profile, &new_device.public());
    assert_eq!(new_device.unwrap_profile_key(&wrapped).unwrap(), profile);
    assert_eq!(
        DeviceKey::generate().unwrap_profile_key(&wrapped),
        Err(VaultError::Decrypt)
    );
    let restored = DeviceKey::from_bytes(new_device.to_bytes());
    assert_eq!(restored.public(), new_device.public());
}

#[test]
fn fingerprints_are_six_digits() {
    let fp = fingerprint(&DeviceKey::generate().public());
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
