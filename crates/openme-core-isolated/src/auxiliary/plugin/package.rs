//! In-memory adaptation of resident/plugins/package.rs (23070FDA).
use super::models::*;
use crate::auxiliary::{hash, json};
use std::collections::{BTreeMap, HashSet};

pub struct Package {
    pub(super) manifest: Manifest,
    pub(super) digest: String,
}
pub type Files<'a> = &'a [(&'a str, &'a [u8])];
impl Package {
    pub fn digest(&self) -> &str {
        &self.digest
    }
    pub fn read(input: Files<'_>) -> Result<Self, String> {
        if input.len() > 64 {
            return Err("file count".into());
        }
        let mut remaining = 16 * 1024 * 1024usize;
        let mut files = BTreeMap::new();
        let mut seen = HashSet::new();
        let mut raw = None;
        for &(name, data) in input {
            remaining = remaining.checked_sub(data.len()).ok_or("package size")?;
            if !filename(name)
                || !crate::auxiliary::leaf(name)
                || !seen.insert(name.to_ascii_lowercase())
            {
                return Err("invalid name".into());
            }
            if name == "plugin.json" {
                raw = Some(data)
            } else if !name.to_ascii_lowercase().ends_with(".dll") {
                return Err("invalid type".into());
            }
            files.insert(name.to_owned(), hash(data)?);
        }
        let manifest: Manifest = json::parse(raw.ok_or("missing plugin.json")?, 16384, 16)?;
        manifest.validate(
            files
                .keys()
                .any(|name| name.eq_ignore_ascii_case(&manifest.entry_assembly)),
        )?;
        let digest = hash(digest_lines(&files).as_bytes())?;
        Ok(Self { manifest, digest })
    }
    pub fn approve(&self, grants: &[String]) -> Result<Approval, String> {
        let mut permissions = grants.to_vec();
        permissions.sort();
        permissions.dedup();
        if permissions
            .iter()
            .any(|p| !KNOWN.contains(&p.as_str()) || !self.manifest.permissions.contains(p))
            || self.manifest.background && !permissions.iter().any(|p| p == BACKGROUND)
        {
            return Err("只可授予已请求的已知权限；后台执行必须显式授权".into());
        }
        Ok(Approval {
            version: 1,
            plugin_id: self.manifest.id.clone(),
            package_digest: self.digest.clone(),
            permissions,
        })
    }
}
