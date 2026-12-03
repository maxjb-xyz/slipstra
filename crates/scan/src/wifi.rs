//! Saved Wi-Fi networks.
//!
//! The scan lists the networks this computer remembers, by name only. A password is read
//! when the person turns a network on in My Setup, never before ([`read_secret`]): on a Mac
//! that shows the system's keychain prompt, once per network. Item `wifi:<name>`, value
//! `{ "ssid", "security", "password" }`, everywhere, end-to-end encrypted like every item.
//!
//! Only home-style networks come along: open ones and WPA2/WPA3 Personal with a password.
//! Work networks that sign in with an account (802.1X) and old WEP networks are left out.

use slipstra_core::Os;

pub const PREFIX: &str = "wifi:";

/// A network this computer remembers.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WifiNetwork {
    /// The name the OS saves it under: the SSID on macOS and Windows, the connection name
    /// in NetworkManager (usually the SSID too).
    pub name: String,
}

/// What another computer needs to join a network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiSecret {
    pub ssid: String,
    /// `open`, `wpa-psk` (WPA/WPA2 Personal) or `sae` (WPA3 Personal).
    pub security: String,
    pub password: Option<String>,
}

/// Runs a command and returns its output when it succeeds.
pub trait Run: Fn(&str, &[String]) -> Option<String> {}
impl<T: Fn(&str, &[String]) -> Option<String>> Run for T {}

fn strings(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

/// The Wi-Fi device on a Mac (`en0` on most), from `networksetup -listallhardwareports`.
pub fn mac_device(run: &impl Run) -> Option<String> {
    let out = run("networksetup", &strings(&["-listallhardwareports"]))?;
    let mut wifi = false;
    for line in out.lines() {
        if let Some(port) = line.strip_prefix("Hardware Port:") {
            let port = port.trim();
            wifi = port == "Wi-Fi" || port == "AirPort";
        } else if let Some(dev) = line.strip_prefix("Device:") {
            if wifi {
                return Some(dev.trim().to_string());
            }
        }
    }
    None
}

/// Networks this computer remembers. Empty when it has no Wi-Fi.
pub fn scan(os: Os, run: impl Run) -> Vec<WifiNetwork> {
    let names = match os {
        Os::Macos => mac_device(&run)
            .and_then(|dev| {
                run(
                    "networksetup",
                    &strings(&["-listpreferredwirelessnetworks", &dev]),
                )
            })
            .map(|out| parse_mac_list(&out))
            .unwrap_or_default(),
        Os::Windows => run("netsh", &strings(&["wlan", "show", "profiles"]))
            .map(|out| parse_netsh_list(&out))
            .unwrap_or_default(),
        Os::Linux => run(
            "nmcli",
            &strings(&["-t", "-f", "NAME,TYPE", "connection", "show"]),
        )
        .map(|out| parse_nmcli_list(&out))
        .unwrap_or_default(),
    };
    let mut names: Vec<String> = names.into_iter().filter(|n| !n.is_empty()).collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    names.into_iter().map(|name| WifiNetwork { name }).collect()
}

/// `Preferred networks on en0:` then one tab-indented name per line.
fn parse_mac_list(out: &str) -> Vec<String> {
    out.lines()
        .filter(|l| l.starts_with('\t') || l.starts_with("    "))
        .map(|l| l.trim().to_string())
        .collect()
}

/// `netsh wlan show profiles`: each profile is an indented `<label> : <name>` line. The
/// labels are translated, so only the shape is read.
fn parse_netsh_list(out: &str) -> Vec<String> {
    out.lines()
        .filter(|l| l.starts_with("    "))
        .filter_map(|l| l.split_once(" : ").map(|(_, n)| n.trim().to_string()))
        .collect()
}

/// `nmcli -t -f NAME,TYPE connection show`: `name:type`, with `:` in names escaped as `\:`.
fn parse_nmcli_list(out: &str) -> Vec<String> {
    out.lines()
        .filter_map(|l| {
            let (name, kind) = split_terse(l)?;
            (kind == "802-11-wireless").then_some(name)
        })
        .collect()
}

/// Split an nmcli terse line at its last unescaped `:`, unescaping the name.
fn split_terse(line: &str) -> Option<(String, String)> {
    let mut name = String::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => name.push(chars.next()?),
            ':' => return Some((name, chars.collect())),
            c => name.push(c),
        }
    }
    None
}

/// The network's password and kind, to send to other computers. On a Mac the system asks
/// the person to allow reading it from the keychain.
pub fn read_secret(os: Os, name: &str, run: impl Run) -> Result<WifiSecret, String> {
    match os {
        Os::Macos => {
            let pw = run(
                "security",
                &strings(&[
                    "find-generic-password",
                    "-D",
                    "AirPort network password",
                    "-a",
                    name,
                    "-w",
                ]),
            )
            .map(|s| s.trim_end_matches(['\r', '\n']).to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                format!("couldn't read the password for {name} from the keychain (it's kept here only for networks with a password)")
            })?;
            Ok(WifiSecret {
                ssid: name.to_string(),
                // The keychain doesn't say; WPA2 Personal is what Macs join as by default and
                // WPA3 networks almost always accept it too.
                security: "wpa-psk".into(),
                password: Some(pw),
            })
        }
        Os::Windows => {
            let dir = std::env::temp_dir().join(format!("slipstra-wifi-{}", std::process::id()));
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let result = run(
                "netsh",
                &[
                    "wlan".into(),
                    "export".into(),
                    "profile".into(),
                    format!("name={name}"),
                    "key=clear".into(),
                    format!("folder={}", dir.display()),
                ],
            )
            .ok_or_else(|| format!("Windows couldn't export {name}"))
            .and_then(|_| {
                let file = std::fs::read_dir(&dir)
                    .map_err(|e| e.to_string())?
                    .flatten()
                    .map(|e| e.path())
                    .find(|p| p.extension().is_some_and(|x| x == "xml"))
                    .ok_or_else(|| format!("Windows didn't export {name}"))?;
                let xml = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
                parse_windows_profile(&xml)
            });
            let _ = std::fs::remove_dir_all(&dir);
            result
        }
        Os::Linux => {
            let get = |field: &str, secret: bool| {
                let mut args = vec!["-g".to_string(), field.to_string()];
                if secret {
                    args.insert(0, "-s".into());
                }
                args.extend(strings(&["connection", "show", "id", name]));
                run("nmcli", &args).map(|s| s.trim_end_matches(['\r', '\n']).to_string())
            };
            let ssid = get("802-11-wireless.ssid", false)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| name.to_string());
            let key_mgmt = get("802-11-wireless-security.key-mgmt", false).unwrap_or_default();
            let security = normalize(&key_mgmt)
                .ok_or_else(|| unsupported(name, &key_mgmt))?
                .to_string();
            let password = if security == "open" {
                None
            } else {
                Some(
                    get("802-11-wireless-security.psk", true)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            format!("NetworkManager didn't share the password for {name}")
                        })?,
                )
            };
            Ok(WifiSecret {
                ssid,
                security,
                password,
            })
        }
    }
}

fn unsupported(name: &str, kind: &str) -> String {
    format!("{name} signs in with an account or uses old security ({kind}); only home networks with a password come along")
}

/// NetworkManager's `key-mgmt` as the kinds Slipstra carries; `None` for the rest.
fn normalize(key_mgmt: &str) -> Option<&'static str> {
    match key_mgmt.trim() {
        "" => Some("open"),
        "wpa-psk" => Some("wpa-psk"),
        "sae" => Some("sae"),
        _ => None,
    }
}

/// The text of the first `<tag>` element in `xml`.
fn tag<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&format!("</{tag}>"))? + start;
    Some(&xml[start..end])
}

/// A profile from `netsh wlan export profile ... key=clear`.
pub fn parse_windows_profile(xml: &str) -> Result<WifiSecret, String> {
    let ssid = tag(xml, "SSID")
        .and_then(|s| tag(s, "name"))
        .or_else(|| tag(xml, "name"))
        .ok_or("the Wi-Fi profile has no name")?;
    let ssid = unescape(ssid);
    let auth = tag(xml, "authentication").unwrap_or("open");
    let security = match auth {
        "open" => "open",
        "WPAPSK" | "WPA2PSK" => "wpa-psk",
        "WPA3SAE" => "sae",
        other => return Err(unsupported(&ssid, other)),
    };
    let password = if security == "open" {
        None
    } else {
        let protected = tag(xml, "protected").is_some_and(|p| p.trim() == "true");
        match tag(xml, "keyMaterial") {
            Some(k) if !protected => Some(unescape(k)),
            _ => {
                return Err(format!(
                    "Windows didn't share the password for {ssid}; it only shows it to an administrator account"
                ))
            }
        }
    };
    Ok(WifiSecret {
        ssid,
        security: security.into(),
        password,
    })
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// A Windows WLAN profile that joins `secret` automatically, for `netsh wlan add profile`.
pub fn windows_profile(secret: &WifiSecret) -> String {
    let name = escape(&secret.ssid);
    let (auth, encryption) = match secret.security.as_str() {
        "sae" => ("WPA3SAE", "AES"),
        "wpa-psk" => ("WPA2PSK", "AES"),
        _ => ("open", "none"),
    };
    let key = match &secret.password {
        Some(pw) if secret.security != "open" => format!(
            "\n\t\t\t<sharedKey>\n\t\t\t\t<keyType>passPhrase</keyType>\n\t\t\t\t<protected>false</protected>\n\t\t\t\t<keyMaterial>{}</keyMaterial>\n\t\t\t</sharedKey>",
            escape(pw)
        ),
        _ => String::new(),
    };
    format!(
        r#"<?xml version="1.0"?>
<WLANProfile xmlns="http://www.microsoft.com/networking/WLAN/profile/v1">
	<name>{name}</name>
	<SSIDConfig>
		<SSID>
			<name>{name}</name>
		</SSID>
	</SSIDConfig>
	<connectionType>ESS</connectionType>
	<connectionMode>auto</connectionMode>
	<MSM>
		<security>
			<authEncryption>
				<authentication>{auth}</authentication>
				<encryption>{encryption}</encryption>
				<useOneX>false</useOneX>
			</authEncryption>{key}
		</security>
	</MSM>
</WLANProfile>
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_networks_on_each_os() {
        let mac = |cmd: &str, args: &[String]| {
            match (cmd, args[0].as_str()) {
            ("networksetup", "-listallhardwareports") => Some(
                "\nHardware Port: Thunderbolt Bridge\nDevice: bridge0\n\nHardware Port: Wi-Fi\nDevice: en1\nEthernet Address: x\n".into(),
            ),
            ("networksetup", "-listpreferredwirelessnetworks") if args[1] == "en1" => {
                Some("Preferred networks on en1:\n\tHome 5G\n\tcafé\n".into())
            }
            _ => None,
        }
        };
        let names: Vec<String> = scan(Os::Macos, mac).into_iter().map(|n| n.name).collect();
        assert_eq!(names, ["café", "Home 5G"]);

        let netsh = "\r\nProfiles on interface Wi-Fi:\r\n\r\nGroup policy profiles (read only)\r\n---------------------------------\r\n    <None>\r\n\r\nUser profiles\r\n-------------\r\n    All User Profile     : Home\r\n    All User Profile     : Office : 2\r\n";
        let names: Vec<String> = scan(Os::Windows, |_: &str, _: &[String]| Some(netsh.into()))
            .into_iter()
            .map(|n| n.name)
            .collect();
        assert_eq!(names, ["Home", "Office : 2"]);

        let nm = "Wired connection 1:802-3-ethernet\nHome\\:5G:802-11-wireless\nlo:loopback\n";
        let names: Vec<String> = scan(Os::Linux, |_: &str, _: &[String]| Some(nm.into()))
            .into_iter()
            .map(|n| n.name)
            .collect();
        assert_eq!(names, ["Home:5G"]);
        // No Wi-Fi at all.
        assert!(scan(Os::Macos, |_: &str, _: &[String]| None).is_empty());
    }

    #[test]
    fn reads_secrets() {
        let mac = |cmd: &str, args: &[String]| {
            (cmd == "security" && args.contains(&"Home".to_string())).then(|| "hunter2\n".into())
        };
        let s = read_secret(Os::Macos, "Home", mac).unwrap();
        assert_eq!(s.password.as_deref(), Some("hunter2"));
        assert!(read_secret(Os::Macos, "Other", mac).is_err());

        let nm = |_: &str, args: &[String]| {
            let field = args.iter().find(|a| a.contains('.'))?;
            match field.as_str() {
                "802-11-wireless.ssid" => Some("Home".into()),
                "802-11-wireless-security.key-mgmt" => Some("sae\n".into()),
                "802-11-wireless-security.psk" if args[0] == "-s" => Some("pw".into()),
                _ => None,
            }
        };
        let s = read_secret(Os::Linux, "Home conn", nm).unwrap();
        assert_eq!(
            s,
            WifiSecret {
                ssid: "Home".into(),
                security: "sae".into(),
                password: Some("pw".into())
            }
        );
        let eap = |_: &str, args: &[String]| {
            args.iter()
                .any(|a| a == "802-11-wireless-security.key-mgmt")
                .then(|| "wpa-eap".into())
        };
        assert!(read_secret(Os::Linux, "Work", eap).is_err());
    }

    #[test]
    fn windows_profiles_round_trip() {
        let secret = WifiSecret {
            ssid: "Tom & Jo's".into(),
            security: "wpa-psk".into(),
            password: Some("p<w>".into()),
        };
        let xml = windows_profile(&secret);
        assert!(xml.contains("<name>Tom &amp; Jo&apos;s</name>"));
        assert_eq!(parse_windows_profile(&xml).unwrap(), secret);

        let open = WifiSecret {
            ssid: "Cafe".into(),
            security: "open".into(),
            password: None,
        };
        assert_eq!(
            parse_windows_profile(&windows_profile(&open)).unwrap(),
            open
        );

        let hidden = xml.replace(
            "<protected>false</protected>",
            "<protected>true</protected>",
        );
        assert!(parse_windows_profile(&hidden).is_err());
        let work = xml.replace("WPA2PSK", "WPA2");
        assert!(parse_windows_profile(&work).is_err());
    }
}
