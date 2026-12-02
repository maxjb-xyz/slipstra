//! Home folder paths in synced text files. `/Users/ada/projects` on one computer is
//! `C:\Users\ada\projects` or `/home/ada/projects` on another, so a shared file keeps
//! `{{home}}` in their place and each computer writes its own home folder back.
//!
//! A file carries `"template": true` when it was made this way, so a file that happens to
//! contain `{{home}}` is left alone.

pub const HOME: &str = "{{home}}";

/// The forms a home folder is written in: as is, and with forward slashes on Windows.
fn forms(home: &str) -> Vec<String> {
    let home = home.trim_end_matches(['/', '\\']);
    let mut out = vec![home.to_string()];
    if home.contains('\\') {
        out.push(home.replace('\\', "/"));
        out.push(home.replace('\\', "\\\\"));
    }
    out.retain(|f| f.len() > 1);
    // Longest first, so the escaped form isn't half-replaced.
    out.sort_by_key(|f| std::cmp::Reverse(f.len()));
    out
}

/// `text` with this computer's home folder replaced by `{{home}}`, if it contains it.
pub fn make(text: &str, home: &str) -> Option<String> {
    let mut out = text.to_string();
    let mut found = false;
    for form in forms(home) {
        // Only whole path parts: `/home/ada` but not `/home/adam`.
        let mut rebuilt = String::with_capacity(out.len());
        let mut rest = out.as_str();
        while let Some(i) = rest.find(&form) {
            let after = &rest[i + form.len()..];
            let boundary = !matches!(
                after.chars().next(),
                Some(c) if c.is_alphanumeric() || c == '_' || c == '-' || c == '.'
            );
            rebuilt.push_str(&rest[..i]);
            if boundary {
                rebuilt.push_str(HOME);
                found = true;
            } else {
                rebuilt.push_str(&form);
            }
            rest = after;
        }
        rebuilt.push_str(rest);
        out = rebuilt;
    }
    found.then_some(out)
}

/// `text` with `{{home}}` replaced by this computer's home folder. On Windows the folder is
/// written with forward slashes, which every tool that reads these files accepts.
pub fn render(text: &str, home: &str) -> String {
    let home = home.trim_end_matches(['/', '\\']).replace('\\', "/");
    text.replace(HOME, &home)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swaps_home_folders_between_computers() {
        let mac = "[include]\n  path = /Users/ada/.gitconfig.local\n[core]\n  excludesfile = /Users/adam/x\n";
        let t = make(mac, "/Users/ada").unwrap();
        assert_eq!(
            t,
            "[include]\n  path = {{home}}/.gitconfig.local\n[core]\n  excludesfile = /Users/adam/x\n"
        );
        assert_eq!(
            render(&t, r"C:\Users\ada"),
            "[include]\n  path = C:/Users/ada/.gitconfig.local\n[core]\n  excludesfile = /Users/adam/x\n"
        );
        let json = r#"{"path": "C:\\Users\\ada\\code", "other": "C:/Users/ada/x"}"#;
        assert_eq!(
            make(json, r"C:\Users\ada").unwrap(),
            r#"{"path": "{{home}}\\code", "other": "{{home}}/x"}"#
        );
        assert_eq!(make("nothing here", "/home/ada"), None);
    }
}
