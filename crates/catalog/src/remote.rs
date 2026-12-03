//! The generated app catalog: thousands of apps matched across winget, Homebrew, Flathub,
//! Arch and the AUR by the API's scheduled job (`apps/api/src/catalog`), on top of the
//! hand-written apps in `catalog/apps`.
//!
//! The agent downloads it from `GET /v1/catalog/apps` and trusts it only when its Ed25519
//! signature checks out against the key built in from `catalog/signing-key.pub`, and, in a
//! build with a key in `catalog/signing-key-mldsa65.pub`, its ML-DSA-65 signature too: a
//! hybrid signature, so forging one takes breaking both. A verified
//! copy is kept in the data folder, so a computer that's offline, or an API that's down,
//! keeps the last good catalog; with no good copy at all, the built-in catalog is used.
//!
//! Hand-written apps always win: a generated app is dropped when its id or any of its
//! packages is already in the built-in catalog.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use base64::Engine as _;
use serde::Deserialize;

use crate::{CatalogApp, Packages};

/// The catalog format this agent reads.
pub const FORMAT: u32 = 1;

/// The public half of the catalog signing key, or `none` until one is made.
const SIGNING_KEY: &str = include_str!("../../../catalog/signing-key.pub");

/// The public half of the ML-DSA-65 catalog key, or `none` until one is made.
const SIGNING_KEY_PQ: &str = include_str!("../../../catalog/signing-key-mldsa65.pub");

/// An ML-DSA-65 public key's length in bytes.
const ML_DSA_65_PUBLIC_LEN: usize = 1952;

/// The signing key, if this build has one.
pub fn signing_key() -> Option<[u8; 32]> {
    decode_key(SIGNING_KEY)
}

/// The ML-DSA-65 signing key, if this build has one. With it, a catalog needs both signatures.
fn pq_signing_key() -> Option<Vec<u8>> {
    decode_pq_key(SIGNING_KEY_PQ)
}

fn decode_pq_key(text: &str) -> Option<Vec<u8>> {
    let key = base64::engine::general_purpose::STANDARD
        .decode(text.trim())
        .ok()?;
    (key.len() == ML_DSA_65_PUBLIC_LEN).then_some(key)
}

fn decode_key(text: &str) -> Option<[u8; 32]> {
    base64::engine::general_purpose::STANDARD
        .decode(text.trim())
        .ok()?
        .try_into()
        .ok()
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RemoteError {
    #[error("this build has no catalog signing key")]
    NoKey,
    #[error("the catalog's signature doesn't check out")]
    BadSignature,
    #[error("the catalog isn't readable: {0}")]
    Invalid(String),
    #[error("the catalog is older than the one already here")]
    Older,
}

#[derive(Debug, Clone, Deserialize)]
struct RemoteApp {
    id: String,
    name: String,
    #[serde(default)]
    aliases: Vec<String>,
    packages: Packages,
    #[serde(default)]
    confidence: BTreeMap<String, f32>,
    #[serde(default)]
    bundles: Vec<String>,
    #[serde(default)]
    homepage: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct RemoteCatalog {
    format: u32,
    generated_at: String,
    apps: Vec<RemoteApp>,
}

/// A verified generated catalog.
#[derive(Debug, Clone, PartialEq)]
pub struct Generated {
    /// When the API built it, an RFC 3339 time.
    pub generated_at: String,
    pub apps: BTreeMap<String, CatalogApp>,
}

/// Package ids the generator would also refuse: plain names a package manager can only
/// take as a package.
fn plain_package(key: &str, id: &str) -> bool {
    let mut chars = id.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_ascii_alphanumeric());
    let rest_ok = id.len() <= 128
        && id.chars().all(|c| match key {
            "winget" | "flatpak" => c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'),
            _ => {
                c.is_ascii_lowercase()
                    || c.is_ascii_digit()
                    || matches!(c, '@' | '.' | '_' | '+' | '-')
            }
        });
    first_ok && rest_ok
}

fn valid_app(app: &RemoteApp) -> bool {
    let id_ok = !app.id.is_empty()
        && app.id.len() <= 80
        && app
            .id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    let converted = CatalogApp {
        id: app.id.clone(),
        name: app.name.clone(),
        aliases: vec![],
        packages: app.packages.clone(),
        commands: vec![],
        alternatives: Default::default(),
        configs: vec![],
        bundles: vec![],
        homepage: None,
        confidence: BTreeMap::new(),
        generated: true,
        sign_in: None,
    };
    let packages = converted.package_list();
    id_ok
        && !app.name.trim().is_empty()
        && !packages.is_empty()
        && packages.iter().all(|(k, v)| plain_package(k, v))
        && !(app.packages.brew.is_some() && app.packages.brew_cask.is_some())
        && app
            .confidence
            .values()
            .all(|c| c.is_finite() && (0.0..=1.0).contains(c))
}

/// Check `bytes` against `signature` with `key` (and this build's ML-DSA-65 key, if it has
/// one), then read it. `signature` is the Ed25519 signature in standard base64, then a space
/// and the ML-DSA-65 one when there is one. Apps that don't pass the same checks as
/// hand-written ones are left out rather than failing the lot.
pub fn verify(bytes: &[u8], signature: &str, key: &[u8; 32]) -> Result<Generated, RemoteError> {
    verify_with(bytes, signature, key, pq_signing_key().as_deref())
}

fn verify_with(
    bytes: &[u8],
    signature: &str,
    key: &[u8; 32],
    pq_key: Option<&[u8]>,
) -> Result<Generated, RemoteError> {
    use ed25519_dalek::{Signature, Verifier, VerifyingKey};
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut parts = signature.split_whitespace();
    let (ed, pq) = (parts.next().unwrap_or(""), parts.next());
    if parts.next().is_some() {
        return Err(RemoteError::BadSignature);
    }
    let key = VerifyingKey::from_bytes(key).map_err(|_| RemoteError::NoKey)?;
    let sig: [u8; 64] = b64
        .decode(ed)
        .ok()
        .and_then(|s| s.try_into().ok())
        .ok_or(RemoteError::BadSignature)?;
    key.verify(bytes, &Signature::from_bytes(&sig))
        .map_err(|_| RemoteError::BadSignature)?;
    if let Some(pq_key) = pq_key {
        use aws_lc_rs::signature::{UnparsedPublicKey, ML_DSA_65};
        let sig = pq
            .and_then(|s| b64.decode(s).ok())
            .ok_or(RemoteError::BadSignature)?;
        UnparsedPublicKey::new(&ML_DSA_65, pq_key)
            .verify(bytes, &sig)
            .map_err(|_| RemoteError::BadSignature)?;
    }
    let raw: RemoteCatalog =
        serde_json::from_slice(bytes).map_err(|e| RemoteError::Invalid(e.to_string()))?;
    if raw.format != FORMAT {
        return Err(RemoteError::Invalid(format!(
            "format {} (this agent reads {FORMAT})",
            raw.format
        )));
    }
    let apps = raw
        .apps
        .into_iter()
        .filter(valid_app)
        .map(|a| {
            let app = CatalogApp {
                id: a.id,
                name: a.name,
                aliases: a.aliases,
                packages: a.packages,
                commands: vec![],
                alternatives: Default::default(),
                configs: vec![],
                bundles: a.bundles,
                // Only a web link is shown as one.
                homepage: a
                    .homepage
                    .filter(|h| h.starts_with("https://") || h.starts_with("http://")),
                confidence: a
                    .confidence
                    .into_iter()
                    .map(|(k, c)| (k, (c * 100.0).round() as u8))
                    .collect(),
                generated: true,
                sign_in: None,
            };
            (app.id.clone(), app)
        })
        .collect();
    Ok(Generated {
        generated_at: raw.generated_at,
        apps,
    })
}

/// The built-in catalog with the generated apps added. A generated app is left out when the
/// built-in catalog has its id or any of its packages: the hand-written entry wins.
pub fn merge(
    builtin: BTreeMap<String, CatalogApp>,
    generated: &Generated,
) -> BTreeMap<String, CatalogApp> {
    let taken: std::collections::BTreeSet<(&str, &str)> =
        builtin.values().flat_map(|a| a.package_list()).collect();
    let extra: Vec<CatalogApp> = generated
        .apps
        .values()
        .filter(|a| !builtin.contains_key(&a.id))
        .filter(|a| a.package_list().iter().all(|p| !taken.contains(p)))
        .cloned()
        .collect();
    let mut out = builtin;
    for app in extra {
        out.insert(app.id.clone(), app);
    }
    out
}

/// Where the verified copy is kept.
pub fn cache_path(data_dir: &Path) -> PathBuf {
    data_dir.join("catalog").join("apps.json")
}

fn sig_path(data_dir: &Path) -> PathBuf {
    data_dir.join("catalog").join("apps.json.sig")
}

/// The kept copy, checked again: the data folder is the person's to change, so the file is
/// only trusted for its signature.
pub fn load_cached(data_dir: &Path, key: &[u8; 32]) -> Option<Generated> {
    let bytes = std::fs::read(cache_path(data_dir)).ok()?;
    let sig = std::fs::read_to_string(sig_path(data_dir)).ok()?;
    verify(&bytes, &sig, key).ok()
}

/// Verify a downloaded catalog and keep it, unless it's older than the kept one (a stale
/// copy served from a cache must not undo a newer one).
pub fn accept(
    data_dir: &Path,
    bytes: &[u8],
    signature: &str,
    key: &[u8; 32],
) -> Result<Generated, RemoteError> {
    let new = verify(bytes, signature, key)?;
    if let Some(old) = load_cached(data_dir, key) {
        if new.generated_at < old.generated_at {
            return Err(RemoteError::Older);
        }
    }
    let dir = data_dir.join("catalog");
    std::fs::create_dir_all(&dir).map_err(|e| RemoteError::Invalid(e.to_string()))?;
    // Written beside and renamed, so a crash never leaves half a file.
    let write = |path: PathBuf, data: &[u8]| -> std::io::Result<()> {
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, data)?;
        std::fs::rename(tmp, path)
    };
    write(sig_path(data_dir), signature.trim().as_bytes())
        .and_then(|_| write(cache_path(data_dir), bytes))
        .map_err(|e| RemoteError::Invalid(e.to_string()))?;
    Ok(new)
}

static CURRENT: RwLock<Option<Arc<BTreeMap<String, CatalogApp>>>> = RwLock::new(None);

/// The catalog in use by this process.
pub fn current() -> BTreeMap<String, CatalogApp> {
    if let Some(c) = CURRENT.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return (**c).clone();
    }
    crate::builtin()
}

/// Use `generated` on top of the built-in catalog from now on.
pub fn install(generated: &Generated) {
    let merged = merge(crate::builtin(), generated);
    *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(merged));
}

/// At startup: use the kept copy if there's a good one. Returns when it was generated.
pub fn load(data_dir: &Path) -> Option<String> {
    let key = signing_key()?;
    let g = load_cached(data_dir, &key)?;
    install(&g);
    Some(g.generated_at)
}

fn confirmed_path(data_dir: &Path) -> PathBuf {
    data_dir.join("catalog").join("confirmed.json")
}

/// Matches the person checked on this computer, as `app/key/package` strings.
pub fn confirmed(data_dir: &Path) -> std::collections::BTreeSet<String> {
    std::fs::read(confirmed_path(data_dir))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Whether the person checked that `package` (under `key`) is the app `app_id`.
pub fn is_confirmed(data_dir: &Path, app_id: &str, key: &str, package: &str) -> bool {
    confirmed(data_dir).contains(&format!("{app_id}/{key}/{package}"))
}

/// Remember that the person checked a match. Only this computer remembers it: a match
/// that's right for one person's apps is still checked again elsewhere.
pub fn confirm(data_dir: &Path, app_id: &str, key: &str, package: &str) -> std::io::Result<()> {
    let mut all = confirmed(data_dir);
    all.insert(format!("{app_id}/{key}/{package}"));
    std::fs::create_dir_all(data_dir.join("catalog"))?;
    let tmp = confirmed_path(data_dir).with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&all)?)?;
    std::fs::rename(tmp, confirmed_path(data_dir))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn key() -> SigningKey {
        SigningKey::generate(&mut rand_core::OsRng)
    }

    fn signed(k: &SigningKey, json: &str) -> (Vec<u8>, String) {
        let sig = k.sign(json.as_bytes());
        (
            json.as_bytes().to_vec(),
            base64::engine::general_purpose::STANDARD.encode(sig.to_bytes()),
        )
    }

    const CATALOG: &str = r#"{"format":1,"generated_at":"2026-12-03T00:00:00.000Z","apps":[
      {"id":"zoom","name":"Zoom","packages":{"brew_cask":"zoom","winget":"Zoom.Zoom","flatpak":"us.zoom.Zoom"},
       "confidence":{"brew_cask":0.97,"winget":0.97,"flatpak":0.97},"reasons":{"winget":"homepage+name"},
       "homepage":"https://zoom.us/","bundles":["zoom.us.app"]},
      {"id":"lens","name":"Lens","packages":{"brew_cask":"lens","winget":"Mirantis.Lens"},
       "confidence":{"brew_cask":0.7,"winget":0.7}},
      {"id":"code-copy","name":"VS Code again","packages":{"winget":"Microsoft.VisualStudioCode","aur":"vsc"}},
      {"id":"vscode","name":"Shadow","packages":{"winget":"Some.Other"}},
      {"id":"evil","name":"Evil","packages":{"winget":"--source x"}},
      {"id":"Bad Id","name":"X","packages":{"winget":"A.B"}}
    ]}"#;

    #[test]
    fn verifies_signature_and_reads_apps() {
        let k = key();
        let (bytes, sig) = signed(&k, CATALOG);
        let g = verify(&bytes, &sig, &k.verifying_key().to_bytes()).unwrap();
        assert_eq!(g.generated_at, "2026-12-03T00:00:00.000Z");
        assert!(g.apps.contains_key("zoom"));
        // Apps with unsafe package ids or bad ids are dropped, not the whole catalog.
        assert!(!g.apps.contains_key("evil"));
        assert_eq!(g.apps.len(), 4);
        assert_eq!(g.apps["zoom"].bundles, vec!["zoom.us.app".to_string()]);
        assert!(g.apps["zoom"].generated);

        let mut tampered = bytes.clone();
        let at = tampered.iter().position(|b| *b == b'Z').unwrap();
        tampered[at] = b'X';
        assert_eq!(
            verify(&tampered, &sig, &k.verifying_key().to_bytes()),
            Err(RemoteError::BadSignature)
        );
        assert_eq!(
            verify(&bytes, &sig, &key().verifying_key().to_bytes()),
            Err(RemoteError::BadSignature)
        );
        assert_eq!(
            verify(&bytes, "not base64!", &k.verifying_key().to_bytes()),
            Err(RemoteError::BadSignature)
        );
    }

    #[test]
    fn refuses_other_formats() {
        let k = key();
        let (bytes, sig) = signed(&k, r#"{"format":2,"generated_at":"x","apps":[]}"#);
        assert!(matches!(
            verify(&bytes, &sig, &k.verifying_key().to_bytes()),
            Err(RemoteError::Invalid(_))
        ));
    }

    #[test]
    fn hand_written_apps_win() {
        let k = key();
        let (bytes, sig) = signed(&k, CATALOG);
        let g = verify(&bytes, &sig, &k.verifying_key().to_bytes()).unwrap();
        let merged = merge(crate::builtin(), &g);
        // Same id as a built-in app: the built-in one stays.
        assert_eq!(merged["vscode"].name, "Visual Studio Code");
        assert!(!merged["vscode"].generated);
        // Shares a package with a built-in app: left out.
        assert!(!merged.contains_key("code-copy"));
        assert!(merged["lens"].generated);
        assert!(!merged["lens"].confident("winget"));
        assert!(merged["vscode"].confident("winget"));
        // Zoom is hand-written in the repository catalog, so the generated one is dropped.
        assert!(!merged.get("zoom").is_some_and(|a| a.generated));
    }

    #[test]
    fn keeps_the_newest_verified_copy() {
        let k = key();
        let pk = k.verifying_key().to_bytes();
        let dir = std::env::temp_dir().join(format!("slipstra-remote-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (bytes, sig) = signed(&k, CATALOG);
        accept(&dir, &bytes, &sig, &pk).unwrap();
        assert!(load_cached(&dir, &pk).is_some());

        let older = CATALOG.replace("2026-12-03", "2026-11-01");
        let (b2, s2) = signed(&k, &older);
        assert_eq!(accept(&dir, &b2, &s2, &pk), Err(RemoteError::Older));
        assert_eq!(
            load_cached(&dir, &pk).unwrap().generated_at,
            "2026-12-03T00:00:00.000Z"
        );

        // A bad download leaves the kept copy alone.
        assert!(accept(&dir, b"{}", &sig, &pk).is_err());
        assert!(load_cached(&dir, &pk).is_some());

        // A kept copy someone edited is ignored.
        std::fs::write(cache_path(&dir), CATALOG.replace("Zoom", "Doom")).unwrap();
        assert!(load_cached(&dir, &pk).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A key and signature made by `@noble/post-quantum`, which signs catalogs in the API.
    fn noble_vector() -> (Vec<u8>, String, Vec<u8>) {
        let text = include_str!("../testdata/mldsa65-noble.txt");
        let mut lines = text.lines();
        let pk = decode_pq_key(lines.next().unwrap()).expect("a 1952-byte key");
        let sig = lines.next().unwrap().to_string();
        let msg = lines.next().unwrap().as_bytes().to_vec();
        (pk, sig, msg)
    }

    #[test]
    fn needs_both_signatures_once_built_with_an_ml_dsa_key() {
        let k = key();
        let ed = k.verifying_key().to_bytes();
        let (pq_key, pq_sig, msg) = noble_vector();
        let (_, ed_sig) = signed(&k, std::str::from_utf8(&msg).unwrap());
        let both = format!("{ed_sig} {pq_sig}");

        assert!(verify_with(&msg, &both, &ed, Some(&pq_key)).is_ok());
        // Only the Ed25519 half: refused.
        assert_eq!(
            verify_with(&msg, &ed_sig, &ed, Some(&pq_key)),
            Err(RemoteError::BadSignature)
        );
        // A changed ML-DSA signature or another key: refused.
        let mut bad = base64::engine::general_purpose::STANDARD
            .decode(&pq_sig)
            .unwrap();
        bad[100] ^= 1;
        let bad = base64::engine::general_purpose::STANDARD.encode(bad);
        assert_eq!(
            verify_with(&msg, &format!("{ed_sig} {bad}"), &ed, Some(&pq_key)),
            Err(RemoteError::BadSignature)
        );
        let mut other = pq_key.clone();
        other[0] ^= 1;
        assert_eq!(
            verify_with(&msg, &both, &ed, Some(&other)),
            Err(RemoteError::BadSignature)
        );
        // A good ML-DSA half doesn't excuse a bad Ed25519 one.
        let (_, other_ed) = signed(&key(), std::str::from_utf8(&msg).unwrap());
        assert_eq!(
            verify_with(&msg, &format!("{other_ed} {pq_sig}"), &ed, Some(&pq_key)),
            Err(RemoteError::BadSignature)
        );
        // A build without an ML-DSA key reads either.
        assert!(verify_with(&msg, &both, &ed, None).is_ok());
        assert!(verify_with(&msg, &ed_sig, &ed, None).is_ok());
        assert_eq!(
            verify_with(&msg, &format!("{both} extra"), &ed, None),
            Err(RemoteError::BadSignature)
        );
    }

    #[test]
    fn no_key_means_built_in_only() {
        assert_eq!(decode_pq_key("none"), None);
        assert_eq!(decode_key("none"), None);
        assert!(decode_key(&base64::engine::general_purpose::STANDARD.encode([7u8; 32])).is_some());
    }
}
