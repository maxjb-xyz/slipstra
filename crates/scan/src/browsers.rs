//! Browser profiles and their extensions: Chrome, Edge, Brave, Chromium and Firefox.
//!
//! Only portable data is read: profile names, extension ids and names, and a bookmark count.
//! Passwords and cookies are encrypted with keys bound to this machine and are never touched.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Extension {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserProfile {
    pub browser: String,
    /// Folder name inside the browser's data directory, e.g. "Default" or "Profile 1".
    pub dir: String,
    pub name: String,
    pub extensions: Vec<Extension>,
    pub bookmarks: Option<u32>,
}

/// All browser profiles found on this machine.
pub fn scan() -> Vec<BrowserProfile> {
    let mut out = Vec::new();
    for (browser, dir) in chromium_dirs() {
        out.extend(scan_chromium(browser, &dir));
    }
    if let Some(dir) = firefox_dir() {
        out.extend(scan_firefox(&dir));
    }
    out
}

fn chromium_dirs() -> Vec<(&'static str, PathBuf)> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut out = Vec::new();
    if cfg!(windows) {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            out.push(("Chrome", local.join(r"Google\Chrome\User Data")));
            out.push(("Edge", local.join(r"Microsoft\Edge\User Data")));
            out.push((
                "Brave",
                local.join(r"BraveSoftware\Brave-Browser\User Data"),
            ));
        }
    } else if cfg!(target_os = "macos") {
        if let Some(h) = home {
            let base = h.join("Library/Application Support");
            out.push(("Chrome", base.join("Google/Chrome")));
            out.push(("Edge", base.join("Microsoft Edge")));
            out.push(("Brave", base.join("BraveSoftware/Brave-Browser")));
        }
    } else if let Some(h) = home {
        let base = h.join(".config");
        out.push(("Chrome", base.join("google-chrome")));
        out.push(("Chromium", base.join("chromium")));
        out.push(("Edge", base.join("microsoft-edge")));
        out.push(("Brave", base.join("BraveSoftware/Brave-Browser")));
    }
    out
}

/// The data folder of a Chromium-family browser ("Chrome", "Edge", "Brave", "Chromium").
pub fn chromium_dir(browser: &str) -> Option<PathBuf> {
    chromium_dirs()
        .into_iter()
        .find(|(b, _)| *b == browser)
        .map(|(_, d)| d)
}

fn firefox_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"Mozilla\Firefox"))
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join("Library/Application Support/Firefox"))
    } else {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".mozilla/firefox"))
    }
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// Profiles in a Chromium-family user data directory.
pub fn scan_chromium(browser: &str, data_dir: &Path) -> Vec<BrowserProfile> {
    let Some(local_state) = read_json(&data_dir.join("Local State")) else {
        return vec![];
    };
    let Some(cache) = local_state
        .pointer("/profile/info_cache")
        .and_then(|v| v.as_object())
    else {
        return vec![];
    };
    let mut out: Vec<BrowserProfile> = cache
        .iter()
        .map(|(dir, info)| {
            let profile_dir = data_dir.join(dir);
            BrowserProfile {
                browser: browser.to_string(),
                dir: dir.clone(),
                name: info
                    .get("name")
                    .and_then(|n| n.as_str())
                    .unwrap_or(dir)
                    .to_string(),
                extensions: chromium_extensions(&profile_dir),
                bookmarks: read_json(&profile_dir.join("Bookmarks")).map(|b| count_urls(&b)),
            }
        })
        .collect();
    out.sort_by(|a, b| a.dir.cmp(&b.dir));
    out
}

/// Extensions the person installed from a store. Settings live in `Preferences` and, in
/// newer versions, `Secure Preferences`; both are merged.
fn chromium_extensions(profile_dir: &Path) -> Vec<Extension> {
    let mut found = std::collections::BTreeMap::new();
    for file in ["Preferences", "Secure Preferences"] {
        let Some(prefs) = read_json(&profile_dir.join(file)) else {
            continue;
        };
        let Some(settings) = prefs
            .pointer("/extensions/settings")
            .and_then(|v| v.as_object())
        else {
            continue;
        };
        for (id, s) in settings {
            // location 1 = installed from the store by the user. Component and policy
            // extensions are part of the browser or managed by IT.
            if s.get("location").and_then(|l| l.as_i64()) != Some(1) {
                continue;
            }
            let manifest_name = s
                .pointer("/manifest/name")
                .and_then(|n| n.as_str())
                .filter(|n| !n.starts_with("__MSG_"))
                .map(str::to_string);
            let name = manifest_name
                .or_else(|| name_from_disk(&profile_dir.join("Extensions").join(id)))
                .unwrap_or_else(|| id.clone());
            found.insert(id.clone(), name);
        }
    }
    found
        .into_iter()
        .map(|(id, name)| Extension { id, name })
        .collect()
}

/// Read an extension's name from its unpacked manifest, resolving `__MSG_name__` through the
/// English or default locale.
fn name_from_disk(ext_dir: &Path) -> Option<String> {
    let version_dir = std::fs::read_dir(ext_dir).ok()?.flatten().next()?.path();
    let manifest = read_json(&version_dir.join("manifest.json"))?;
    let raw = manifest.get("name")?.as_str()?;
    let Some(key) = raw
        .strip_prefix("__MSG_")
        .and_then(|k| k.strip_suffix("__"))
    else {
        return Some(raw.to_string());
    };
    let default_locale = manifest
        .get("default_locale")
        .and_then(|l| l.as_str())
        .unwrap_or("en");
    for locale in ["en", "en_US", default_locale] {
        let messages = read_json(
            &version_dir
                .join("_locales")
                .join(locale)
                .join("messages.json"),
        );
        if let Some(m) = messages.as_ref().and_then(|m| {
            m.as_object()?
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .and_then(|(_, v)| v.get("message")?.as_str())
        }) {
            return Some(m.to_string());
        }
    }
    None
}

fn count_urls(node: &Value) -> u32 {
    match node {
        Value::Object(o) => {
            let here = u32::from(o.get("type").and_then(|t| t.as_str()) == Some("url"));
            here + o.values().map(count_urls).sum::<u32>()
        }
        Value::Array(a) => a.iter().map(count_urls).sum(),
        _ => 0,
    }
}

/// Firefox profiles from `profiles.ini`, with extensions from each profile's `extensions.json`.
pub fn scan_firefox(base: &Path) -> Vec<BrowserProfile> {
    let Ok(ini) = std::fs::read_to_string(base.join("profiles.ini")) else {
        return vec![];
    };
    parse_profiles_ini(&ini)
        .into_iter()
        .map(|(name, path, relative)| {
            let dir = if relative {
                base.join(&path)
            } else {
                PathBuf::from(&path)
            };
            BrowserProfile {
                browser: "Firefox".into(),
                dir: path,
                name,
                extensions: read_json(&dir.join("extensions.json"))
                    .map(|j| firefox_extensions(&j))
                    .unwrap_or_default(),
                bookmarks: None,
            }
        })
        .collect()
}

/// (name, path, is_relative) for each `[ProfileN]` section.
fn parse_profiles_ini(text: &str) -> Vec<(String, String, bool)> {
    let mut out = Vec::new();
    let mut cur: Option<(Option<String>, Option<String>, bool)> = None;
    let flush = |cur: &mut Option<(Option<String>, Option<String>, bool)>,
                 out: &mut Vec<(String, String, bool)>| {
        if let Some((Some(n), Some(p), r)) = cur.take() {
            out.push((n, p, r));
        }
    };
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            flush(&mut cur, &mut out);
            cur = line.starts_with("[Profile").then_some((None, None, true));
        } else if let (Some(c), Some((k, v))) = (cur.as_mut(), line.split_once('=')) {
            match k.trim() {
                "Name" => c.0 = Some(v.trim().to_string()),
                "Path" => c.1 = Some(v.trim().to_string()),
                "IsRelative" => c.2 = v.trim() == "1",
                _ => {}
            }
        }
    }
    flush(&mut cur, &mut out);
    out
}

fn firefox_extensions(json: &Value) -> Vec<Extension> {
    let mut out: Vec<Extension> = json
        .get("addons")
        .and_then(|a| a.as_array())
        .into_iter()
        .flatten()
        .filter(|a| a.get("type").and_then(|t| t.as_str()) == Some("extension"))
        .filter(|a| a.get("location").and_then(|l| l.as_str()) == Some("app-profile"))
        .filter_map(|a| {
            Some(Extension {
                id: a.get("id")?.as_str()?.to_string(),
                name: a
                    .pointer("/defaultLocale/name")
                    .and_then(|n| n.as_str())
                    .unwrap_or(a.get("id")?.as_str()?)
                    .to_string(),
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn write(path: &Path, v: &Value) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, v.to_string()).unwrap();
    }

    #[test]
    fn reads_chromium_profiles_extensions_and_bookmarks() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        write(
            &data.join("Local State"),
            &json!({"profile": {"info_cache": {
                "Default": {"name": "Personal"},
                "Profile 1": {"name": "Work"}
            }}}),
        );
        write(
            &data.join("Default/Preferences"),
            &json!({"extensions": {"settings": {
                "aaaa": {"location": 1, "manifest": {"name": "uBlock Origin"}},
                "bbbb": {"location": 5, "manifest": {"name": "Component thing"}},
                "cccc": {"location": 1, "manifest": {"name": "__MSG_appName__"}}
            }}}),
        );
        write(
            &data.join("Default/Secure Preferences"),
            &json!({"extensions": {"settings": {
                "dddd": {"location": 1, "manifest": {"name": "1Password"}}
            }}}),
        );
        write(
            &data.join("Default/Extensions/cccc/1.0/manifest.json"),
            &json!({"name": "__MSG_appName__", "default_locale": "en"}),
        );
        write(
            &data.join("Default/Extensions/cccc/1.0/_locales/en/messages.json"),
            &json!({"appName": {"message": "Dark Reader"}}),
        );
        write(
            &data.join("Default/Bookmarks"),
            &json!({"roots": {"bookmark_bar": {"type": "folder", "children": [
                {"type": "url", "url": "https://a"},
                {"type": "folder", "children": [{"type": "url", "url": "https://b"}]}
            ]}}}),
        );

        let profiles = scan_chromium("Chrome", data);
        assert_eq!(profiles.len(), 2);
        let p = &profiles[0];
        assert_eq!(p.name, "Personal");
        let names: Vec<_> = p.extensions.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["uBlock Origin", "Dark Reader", "1Password"]);
        assert_eq!(p.bookmarks, Some(2));
        assert_eq!(profiles[1].name, "Work");
        assert_eq!(profiles[1].bookmarks, None);
    }

    #[test]
    fn reads_firefox_profiles() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("profiles.ini"),
            "[General]\nStartWithLastProfile=1\n\n[Profile0]\nName=default-release\nIsRelative=1\nPath=abcd.default-release\n\n[Install123]\nDefault=x\n",
        )
        .unwrap();
        write(
            &dir.path().join("abcd.default-release/extensions.json"),
            &json!({"addons": [
                {"id": "ublock@raymondhill.net", "type": "extension", "location": "app-profile", "defaultLocale": {"name": "uBlock Origin"}},
                {"id": "default-theme@mozilla.org", "type": "theme", "location": "app-builtin"},
                {"id": "screenshots@mozilla.org", "type": "extension", "location": "app-system-defaults"}
            ]}),
        );
        let profiles = scan_firefox(dir.path());
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].name, "default-release");
        assert_eq!(profiles[0].extensions.len(), 1);
        assert_eq!(profiles[0].extensions[0].name, "uBlock Origin");
    }
}
