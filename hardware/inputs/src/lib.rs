//! Pure input checks. File IO is confined to the two build scripts.
#![forbid(unsafe_code)]
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

const INDEX: &[u8] = include_bytes!("../manifest.json");
const PIN: &str = "ade9aa0d4a1a2482a61686040aee04cfaeba2727db624cedea02629b1985d59c";

#[derive(Deserialize)]
struct Index {
    source: String,
    assets: Vec<Entry>,
    sources: Vec<Entry>,
}
#[derive(Deserialize)]
struct Entry {
    path: String,
    bytes: usize,
    sha256: String,
    kind: Option<String>,
    license: Option<String>,
}

fn hash(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn registry(v: &Value) -> bool {
    [
        ("keys", 4, 32),
        ("ec", 97, 16),
        ("mask", 38, 8),
        ("driver", 6, 32),
        ("cooler", 6, 8),
        ("ite", 9, 16),
    ]
    .into_iter()
    .all(|(name, count, bits)| {
        v[name].as_object().is_some_and(|fields| {
            fields.len() == count
                && fields.iter().all(|(k, n)| {
                    let width = match k.as_str() {
                        "driver_obf_key" | "key_u8" => 8,
                        "key_u16" => 16,
                        _ if k.starts_with("PORT_") => 16,
                        _ => bits,
                    };
                    n.as_u64()
                        .is_some_and(|n| n < (1u64 << width) && (name == "mask" || n != 0))
                })
        })
    }) && ["key_u16", "key_u8", "key_u32", "driver_obf_key"]
        .iter()
        .all(|k| v["keys"][*k].is_u64())
        && ["ADDR_PROJECT_ID", "ADDR_SUPPORT_BYTE6", "ADDR_POWER_STATUS"]
            .iter()
            .all(|k| v["ec"][*k].is_u64())
        && ["IOCTL_ECREAD", "IOCTL_ECWRITE"]
            .iter()
            .all(|k| v["driver"][*k].is_u64())
}

fn models(v: &Value) -> bool {
    let mut ids = BTreeSet::new();
    v.as_array().is_some_and(|rows| {
        rows.len() == 30
            && rows.iter().all(|row| {
                row["model_id"]
                    .as_str()
                    .is_some_and(|id| !id.trim().is_empty() && ids.insert(id))
                    && row["display_name"]
                        .as_str()
                        .is_some_and(|s| !s.trim().is_empty())
                    && [
                        "project_id",
                        "temp_levels",
                        "max_fan_duty",
                        "pl1_default",
                        "pl2_default",
                        "pl4_default",
                        "base_tgp",
                        "max_db",
                    ]
                    .iter()
                    .all(|k| matches!(row[*k].as_u64(), Some(1..=255)))
            })
    })
}

fn shape(kind: &str, data: &[u8]) -> bool {
    match kind {
        "registry" | "models" | "declarative" => {
            let Ok(v) = serde_json::from_slice::<Value>(data) else {
                return false;
            };
            match kind {
                "registry" => registry(&v),
                "models" => models(&v),
                _ => {
                    v["id"].as_str().is_some_and(|s| !s.is_empty())
                        && [
                            "identity",
                            "capabilities",
                            "channels",
                            "actions",
                            "guardrails",
                        ]
                        .iter()
                        .all(|k| v[*k].as_object().is_some_and(|o| !o.is_empty()))
                }
            }
        }
        "sys" | "dll" => data.starts_with(b"MZ"),
        "icm" => data.get(36..40) == Some(b"acsp"),
        "ppkg" => data.starts_with(b"MSWIM"),
        "cat" => data.starts_with(&[0x30, 0x82]),
        "inf" => data
            .windows(9)
            .any(|b| b.eq_ignore_ascii_case(b"[version]")),
        _ => false,
    }
}

impl Entry {
    fn check(&self, data: Option<&[u8]>) -> bool {
        data.is_some_and(|d| {
            !d.is_empty()
                && d.len() == self.bytes
                && hash(d) == self.sha256
                && self.kind.as_deref().is_none_or(|k| shape(k, d))
        })
    }
}

fn parse(bytes: &[u8]) -> Result<Index, String> {
    if hash(bytes) != PIN {
        return Err("changed input manifest".into());
    }
    let index: Index = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if index.assets.len() != 18
        || index.sources.len() != 109
        || index
            .assets
            .iter()
            .any(|e| e.kind.is_none() || e.license.as_deref().is_none_or(str::is_empty))
    {
        return Err("incomplete input manifest".into());
    }
    Ok(index)
}

pub fn verify(mut load: impl FnMut(&str) -> Option<Vec<u8>>) -> Result<(), String> {
    let index = parse(INDEX)?;
    for item in index.assets.iter().chain(&index.sources) {
        let path = format!("{}/{}", index.source, item.path);
        if !item.check(load(&path).as_deref()) {
            return Err(format!("missing or altered input {path}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const REGISTRY: &[u8] =
        include_bytes!("../../../upstream/OpenRevo.Upstream/config/ec_registry.json");
    const MODELS: &[u8] =
        include_bytes!("../../../upstream/OpenRevo.Upstream/resources/builtin_models.json");
    #[test]
    fn missing_or_forged_manifest_fails_closed() {
        assert!(verify(|_| None).is_err());
        assert!(parse(b"{}").is_err());
        let mut altered = INDEX.to_vec();
        altered.push(b' ');
        assert!(parse(&altered).is_err());
        for entry in parse(INDEX).unwrap().assets {
            for empty in [None, Some(&b""[..]), Some(&b"{}"[..])] {
                assert!(!entry.check(empty));
            }
        }
    }
    #[test]
    fn reject_placeholder_truncation_and_numeric_overflow() {
        let index = parse(INDEX).unwrap();
        let item = index
            .assets
            .iter()
            .find(|e| e.kind.as_deref() == Some("registry"))
            .unwrap();
        assert!(item.check(Some(REGISTRY)));
        let mut v: Value = serde_json::from_slice(REGISTRY).unwrap();
        v["ec"]["ADDR_PROJECT_ID"] = 65536.into();
        assert!(!registry(&v));
        v["ec"]["ADDR_PROJECT_ID"] = 1.into();
        assert!(registry(&v));
        assert!(!item.check(Some(v.to_string().as_bytes())));
        v["keys"].as_object_mut().unwrap().remove("key_u16");
        assert!(!registry(&v));
        for data in [b"{}".as_slice(), b"null", b"[]", &REGISTRY[..100]] {
            assert!(!shape("registry", data));
        }
    }
    #[test]
    fn reject_partial_or_duplicate_models() {
        assert!(shape("models", MODELS));
        let mut v: Value = serde_json::from_slice(MODELS).unwrap();
        v[0]["model_id"] = v[1]["model_id"].clone();
        assert!(!models(&v));
        v.as_array_mut().unwrap().pop();
        assert!(!models(&v));
        assert!(!shape("models", b"[{}]"));
    }
}
