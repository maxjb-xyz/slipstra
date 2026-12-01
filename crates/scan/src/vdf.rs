//! Minimal parser for Valve's text KeyValues format (`.vdf`, `.acf`), enough for Steam's
//! library folders and app manifests.

use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Str(String),
    Obj(Obj),
}

pub type Obj = BTreeMap<String, Value>;

impl Value {
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Obj(o) => o.get(key),
            Value::Str(_) => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            Value::Obj(_) => None,
        }
    }

    pub fn as_obj(&self) -> Option<&Obj> {
        match self {
            Value::Obj(o) => Some(o),
            Value::Str(_) => None,
        }
    }
}

/// Parse a document into its top-level object. Returns `None` on malformed input.
pub fn parse(text: &str) -> Option<Obj> {
    let tokens = tokenize(text)?;
    let mut pos = 0;
    let obj = parse_obj(&tokens, &mut pos)?;
    (pos == tokens.len()).then_some(obj)
}

#[derive(Debug, PartialEq)]
enum Tok {
    Str(String),
    Open,
    Close,
}

fn tokenize(text: &str) -> Option<Vec<Tok>> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' => out.push(Tok::Open),
            '}' => out.push(Tok::Close),
            '"' => {
                let mut s = String::new();
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => match chars.next()? {
                            'n' => s.push('\n'),
                            't' => s.push('\t'),
                            other => s.push(other),
                        },
                        other => s.push(other),
                    }
                }
                out.push(Tok::Str(s));
            }
            '/' if chars.peek() == Some(&'/') => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            c if c.is_whitespace() => {}
            _ => {
                // Unquoted token.
                let mut s = String::from(c);
                while let Some(&n) = chars.peek() {
                    if n.is_whitespace() || n == '{' || n == '}' || n == '"' {
                        break;
                    }
                    s.push(n);
                    chars.next();
                }
                out.push(Tok::Str(s));
            }
        }
    }
    Some(out)
}

fn parse_obj(tokens: &[Tok], pos: &mut usize) -> Option<Obj> {
    let mut obj = Obj::new();
    while let Some(tok) = tokens.get(*pos) {
        let key = match tok {
            Tok::Close => return Some(obj),
            Tok::Str(k) => k.clone(),
            Tok::Open => return None,
        };
        *pos += 1;
        let value = match tokens.get(*pos)? {
            Tok::Str(v) => {
                *pos += 1;
                Value::Str(v.clone())
            }
            Tok::Open => {
                *pos += 1;
                let inner = parse_obj(tokens, pos)?;
                if tokens.get(*pos)? != &Tok::Close {
                    return None;
                }
                *pos += 1;
                Value::Obj(inner)
            }
            Tok::Close => return None,
        };
        obj.insert(key, value);
    }
    Some(obj)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_and_escapes() {
        let doc = r#"
        // comment
        "libraryfolders"
        {
            "0" { "path" "C:\\Program Files (x86)\\Steam" "apps" { "570" "123" } }
        }"#;
        let obj = parse(doc).unwrap();
        let lib = obj.get("libraryfolders").unwrap().get("0").unwrap();
        assert_eq!(
            lib.get("path").unwrap().as_str(),
            Some(r"C:\Program Files (x86)\Steam")
        );
        assert_eq!(
            lib.get("apps").unwrap().get("570").unwrap().as_str(),
            Some("123")
        );
    }

    #[test]
    fn rejects_unbalanced() {
        assert!(parse(r#""a" { "b" "c" "#).is_none());
        assert!(parse(r#""a" "#).is_none());
    }
}
