use crate::{
    wire::{version, Failure::*, MAX_SIZE, NOTES},
    Result,
};
use serde::Deserialize;
pub const CATALOG: &str = "https://api.github.com/repos/csucm/Open-Me/releases?per_page=100";
pub const PROJECT: &str = "https://github.com/csucm/Open-Me";
pub const MIRROR: &str = "https://gitee.com/ysrx2004/Open-Me";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
pub const LIMIT: usize = 4 * 1024 * 1024;
#[derive(Deserialize)]
struct Entry {
    draft: bool,
    tag_name: String,
    body: Option<String>,
    #[serde(default)]
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    digest: Option<String>,
}
#[derive(Debug)]
pub struct Release {
    pub v: String,
    pub size: u64,
    pub hash: String,
    pub notes: String,
    pub truncated: bool,
}
impl Release {
    pub fn key(&self) -> String {
        format!("{}-{}", self.v, self.hash)
    }
    pub fn url(&self, mirror: bool) -> String {
        format!(
            "{}/releases/download/v{1}/Open-Me-{1}-Setup-x64.exe",
            if mirror { MIRROR } else { PROJECT },
            self.v
        )
    }
}
pub fn parse(b: &[u8]) -> Result<Option<Release>> {
    if b.len() > LIMIT {
        return Err(Catalog);
    }
    let entries: Vec<Entry> = serde_json::from_slice(b).map_err(|_| Catalog)?;
    let current = version(CURRENT).ok_or(Catalog)?;
    let mut releases: Vec<_> = entries
        .into_iter()
        .filter(|a| !a.draft)
        .filter_map(|a| {
            let n = version(a.tag_name.strip_prefix('v')?)?;
            (n > current).then_some((n, a))
        })
        .collect();
    releases.sort_by_key(|p| p.0);
    let Some((n, e)) = releases.pop() else {
        return Ok(None);
    };
    if releases.last().is_some_and(|x| x.0 == n) {
        return Err(Catalog);
    }
    let v = e.tag_name[1..].to_owned();
    let name = format!("Open-Me-{v}-Setup-x64.exe");
    let mut matching = e.assets.into_iter().filter(|a| a.name == name);
    let a = matching.next().ok_or(Catalog)?;
    let hash = a
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .ok_or(Catalog)?;
    if matching.next().is_some()
        || !(1..=MAX_SIZE).contains(&a.size)
        || hash.len() != 64
        || !hash.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return Err(Catalog);
    }
    let mut r = Release {
        v,
        size: a.size,
        hash: hash.to_ascii_uppercase(),
        notes: String::new(),
        truncated: false,
    };
    if a.browser_download_url != r.url(false) {
        return Err(Catalog);
    }
    for c in e.body.unwrap_or_default().chars() {
        let c = match c {
            '\t' => ' ',
            '\n' => '\n',
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => continue,
            c if c.is_control() => continue,
            c => c,
        };
        if r.notes.len() + c.len_utf8() > NOTES {
            r.truncated = true;
            break;
        }
        r.notes.push(c)
    }
    Ok(Some(r))
}
