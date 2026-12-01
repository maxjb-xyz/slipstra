//! Recovery codes: the profile key plus a 2-byte checksum in Crockford base32, grouped in
//! fives. Typing is forgiving: case, dashes and spaces don't matter, and O/I/L read as 0/1/1.

use sha2::{Digest, Sha256};

use crate::{ProfileKey, Result, VaultError};

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

fn checksum(key: &[u8; 32]) -> [u8; 2] {
    let d = Sha256::digest([b"slipstra/v1/recovery".as_slice(), key].concat());
    [d[0], d[1]]
}

pub fn recovery_code(key: &ProfileKey) -> String {
    let mut bytes = key.as_bytes().to_vec();
    bytes.extend_from_slice(&checksum(key.as_bytes()));
    let mut chars = String::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for b in bytes {
        acc = (acc << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            chars.push(ALPHABET[((acc >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        chars.push(ALPHABET[((acc << (5 - bits)) & 31) as usize] as char);
    }
    chars
        .as_bytes()
        .chunks(5)
        .map(|c| std::str::from_utf8(c).expect("ascii"))
        .collect::<Vec<_>>()
        .join("-")
}

pub fn parse_recovery_code(code: &str) -> Result<ProfileKey> {
    let bad = |m: &str| VaultError::RecoveryCode(m.into());
    let (mut acc, mut bits) = (0u32, 0u32);
    let mut bytes = Vec::with_capacity(34);
    for c in code.chars().filter(|c| !matches!(c, '-' | ' ')) {
        let c = match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        };
        let v = ALPHABET
            .iter()
            .position(|&a| a as char == c)
            .ok_or_else(|| bad(&format!("'{c}' isn't used in recovery codes")))?;
        acc = (acc << 5) | v as u32;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            bytes.push((acc >> bits) as u8);
        }
    }
    if bytes.len() != 34 {
        return Err(bad("it's the wrong length"));
    }
    let key: [u8; 32] = bytes[..32].try_into().expect("length checked");
    if checksum(&key) != bytes[32..] {
        return Err(bad("a character is mistyped"));
    }
    Ok(ProfileKey::from_bytes(key))
}
