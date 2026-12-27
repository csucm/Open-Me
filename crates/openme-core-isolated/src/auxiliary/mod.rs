//! Offline contracts only. No process, token, plugin or installation is opened.
pub mod entry;
use openme_protocol::strict_json as json;
#[cfg(not(feature = "candidate"))]
pub mod payload;
pub mod plugin;
#[cfg(not(feature = "candidate"))]
pub mod recovery;
#[cfg(test)]
mod tests;
pub mod tools;

fn hash(data: &[u8]) -> Result<String, String> {
    use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
    let mut digest = [0u8; 32];
    unsafe {
        BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut digest)
            .ok()
            .map_err(|_| "SHA-256 unavailable")?;
    }
    Ok(digest.iter().map(|b| format!("{b:02X}")).collect())
}

// Fixed local drive paths only. Never resolve caller-provided paths.
fn absolute(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && matches!(b[2], b'/' | b'\\')
        && (b.len() == 3
            || s[3..]
                .trim_end_matches(['\\', '/'])
                .split(['\\', '/'])
                .all(leaf))
}
fn leaf(s: &str) -> bool {
    let stem = s.split('.').next().unwrap().trim_end().to_ascii_uppercase();
    !s.is_empty()
        && !s.ends_with([' ', '.'])
        && !s
            .chars()
            .any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c))
        && !matches!(
            stem.as_str(),
            "CON" | "NUL" | "AUX" | "PRN" | "CONIN$" | "CONOUT$"
        )
        && !stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|n| n.chars().count() == 1 && "123456789¹²³".contains(n))
}
