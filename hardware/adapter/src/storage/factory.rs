//! The legacy catalogue uses a digest. Native curves use their own pinned file. The diagnostic
//! cache has a separate schema, filename and consumer; it never supplies a target.
use super::*;
use openme_protocol::diagnostics::{CurveSource, FactoryReport};

pub(super) const EXIT: &str = "fan-exit-receipt.json";
pub(super) const DIAG: &str = "observed-factory-diag.json";

#[derive(serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Diagnostic {
    key: String,
    control: [u8; 4],
    limits: [u8; 9],
    curves: [Option<String>; 3],
}
// A software-restored table can survive a process restart. This marker only
// suppresses observations, never grants a capability or supplies table bytes.
pub(super) const WRITTEN: &str = "fan-table-origin.json";
#[derive(serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Origin {
    key: String,
    control: [u8; 4],
    digest: String,
}
impl Store {
    pub fn software_table(&self, key: &str, control: [u8; 4], digest: &str) -> bool {
        match bounded_file(&self.data.join(WRITTEN)) {
            Ok(None) => false,
            Ok(Some((_, raw))) => serde_json::from_slice::<Origin>(&raw).map_or(true, |r| {
                r.key == key && r.control == control && r.digest == digest
            }),
            Err(_) => true,
        }
    }
    /// Unlike the conservative exclusion above, require a positive receipt.
    pub fn confirmed_software_table(&self, key: &str, control: [u8; 4], digest: &str) -> bool {
        let Ok(Some((_, raw))) = bounded_file(&self.data.join(WRITTEN)) else {
            return false;
        };
        serde_json::from_slice::<Origin>(&raw)
            .is_ok_and(|r| r.key == key && r.control == control && r.digest == digest)
    }
    pub fn clear_changed_origin(&self, key: &str, control: [u8; 4], digest: &str) {
        // A different stable latched factory table proves the previous
        // software image has left RAM. Its bytes may occur naturally later.
        let Ok(Some((_, raw))) = bounded_file(&self.data.join(WRITTEN)) else {
            return;
        };
        let Ok(r) = serde_json::from_slice::<Origin>(&raw) else {
            return;
        };
        if r.key == key && r.control == control && r.digest != digest && r.digest != "0".repeat(64)
        {
            self.mark_table(key, control, &"0".repeat(64));
        }
    }
    pub(crate) fn mark_table(&self, key: &str, control: [u8; 4], digest: &str) -> bool {
        if !valid_key(key) || !valid_key(digest) || self.sealed {
            return false;
        }
        if let Ok(raw) = serde_json::to_vec(&Origin {
            key: key.into(),
            control,
            digest: digest.into(),
        }) {
            return self.replace_small(WRITTEN, "fan-table-origin.pending", &raw)
                == crate::driver::Save::Saved
                && matches!(bounded_file(&self.data.join(WRITTEN)),Ok(Some((_,check))) if check==raw);
        }
        false
    }

    pub(crate) fn fan_write_allowed(&self) -> bool {
        !self.sealed
            && matches!(
                self.state,
                Some(State::Loaded | State::Migrated | State::NoSource)
            )
    }
    pub fn factory_report(
        &self,
        key: &str,
        control: [u8; 4],
        limits: [u8; 9],
        live: Option<(usize, &[u8; 96])>,
        previous: Option<&FactoryReport>,
    ) -> Option<FactoryReport> {
        use CurveSource::*;
        if !valid_key(key) {
            return None;
        }
        let limits_valid_mask = FactoryReport::limits_mask(&limits);
        // Raw 9B is the cache key, never a partial match. With no valid triplet
        // we keep in-session readings only, not a cross-start identity.
        let known = limits_valid_mask != 0;
        let cached = bounded_file(&self.data.join(DIAG))
            .ok()
            .flatten()
            .filter(|(_, b)| b.first() == Some(&b'{'))
            .and_then(|(_, b)| serde_json::from_slice::<Diagnostic>(&b).ok())
            .filter(|v| {
                known
                    && v.key == key
                    && v.control == control
                    && v.limits == limits
                    && v.curves
                        .iter()
                        .flatten()
                        .all(|s| FactoryReport::valid_curve(s))
            });
        let mut diag = cached.unwrap_or_else(|| Diagnostic {
            key: key.into(),
            control,
            limits,
            curves: Default::default(),
        });
        if let Some(prev) = previous.filter(|p| p.limits == Some(limits) && p.valid()) {
            for (n, slot) in diag.curves.iter_mut().enumerate() {
                if slot.is_none() || prev.sources[n] == Live {
                    slot.clone_from(&prev.curves[n]);
                }
            }
        }
        let mut sources = std::array::from_fn(|n| {
            if diag.curves[n].is_some() {
                ObservedCache
            } else {
                Missing
            }
        });
        if let Some((n, bytes)) = live.filter(|(n, _)| *n < 3) {
            if let Some(raw) = FactoryReport::encode_curve(bytes) {
                sources[n] = Live;
                diag.curves[n] = Some(raw);
                if known
                    && !self.sealed
                    && !matches!(self.state, Some(State::Quarantined | State::ReadOnly(_)))
                {
                    let _ = self.replace_small(
                        DIAG,
                        "observed-factory-diag.pending",
                        &serde_json::to_vec(&diag).ok()?,
                    );
                }
            }
        }
        let observed_mask = sources
            .iter()
            .enumerate()
            .fold(0, |m, (n, s)| m | (u8::from(*s != Missing) << n));
        Some(FactoryReport {
            limits: Some(limits),
            limits_valid_mask,
            limits_ordered_mask: FactoryReport::ordered_mask(&limits),
            limits_source: Live,
            curves: diag.curves,
            sources,
            observed_mask,
            complete: observed_mask == 7,
        })
    }
}

// Only the common, non-variant firmware bank is accepted. A supported,
// uncertain or changed turbo submode cannot consume this receipt.
pub(super) const LOCAL_TABLES: &str = "factory-fan-tables.json";
#[derive(serde::Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct LocalTables {
    key: String,
    control: [u8; 4],
    limits: [u8; 9],
    variant: u8,
    curves: [Option<String>; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    entry: Option<u8>,
}
impl LocalTables {
    fn decode(v: &str) -> Option<[u8; 96]> {
        if !FactoryReport::valid_curve(v) {
            return None;
        }
        let mut table = [0; 96];
        for (i, byte) in table.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&v[2 * i..2 * i + 2], 16).ok()?;
        }
        crate::board::factory_shape(&table).then_some(table)
    }
    fn matches(&self, key: &str, control: [u8; 4], limits: [u8; 9]) -> bool {
        ((self.variant == 0
            && self
                .entry
                .is_none_or(|n| n == 2 && self.curves[2].is_some()))
            || (self.variant == 1
                && self.entry.is_none()
                && self.curves.iter().all(Option::is_none)))
            && self.key == key
            && valid_key(key)
            && self.control == control
            && self.limits == limits
            && FactoryReport::limits_mask(&limits) == 7
            && self
                .curves
                .iter()
                .flatten()
                .all(|v| Self::decode(v).is_some())
    }
}
impl Store {
    fn local_tables(
        &self,
        key: &str,
        control: [u8; 4],
        limits: [u8; 9],
    ) -> Option<(File, LocalTables)> {
        let (pin, raw) = bounded_file(&self.data.join(LOCAL_TABLES)).ok()??;
        if raw.first() != Some(&b'{') {
            return None;
        }
        let value: LocalTables = serde_json::from_slice(&raw).ok()?;
        value.matches(key, control, limits).then_some((pin, value))
    }
    pub(crate) fn pin_native_table(
        &self,
        key: &str,
        control: [u8; 4],
        limits: [u8; 9],
        index: usize,
    ) -> Option<(File, [u8; 96])> {
        let (pin, tables) = self.local_tables(key, control, limits)?;
        let raw = tables
            .curves
            .get(index)?
            .as_deref()
            .or_else(|| tables.curves.get(tables.entry? as usize)?.as_deref())?;
        let target = LocalTables::decode(raw)?;
        Some((pin, target))
    }
    pub fn save_native_table(
        &self,
        key: &str,
        control: [u8; 4],
        image: &crate::board::FactoryImage,
    ) -> Option<File> {
        let index = image.mode.table_index()?;
        let limits = image.limits;
        if !self.fan_write_allowed()
            || !valid_key(key)
            || image.mode.0[1] & 64 != 0
            || image.mode.0[7] & 128 != 0
            || image.mode.0[8] != 4
            || !crate::board::factory_shape(&image.table)
            || !matches!(
                openme_model::baseline::LimitsSample::factory([limits[6], limits[7], limits[8]]),
                openme_model::baseline::LimitsSample::Observed(_)
            )
        {
            return None;
        }
        let encoded = FactoryReport::encode_curve(&image.table)?;
        let mut row = if let Some((pin, prior)) = self.local_tables(key, control, limits) {
            // A fresh, shaped factory image supersedes inactive zero-table
            // metadata. Never carry a curve across the variant boundary.
            let mut prior = prior;
            prior.variant = 0;
            if prior.entry.is_none() && prior.curves[index].as_ref() == Some(&encoded) {
                return Some(pin);
            }
            prior
        } else {
            // An unreadable, corrupt or differently bound record is not empty.
            if bounded_file(&self.data.join(LOCAL_TABLES)).ok()?.is_some() {
                return None;
            }
            LocalTables {
                key: key.into(),
                control,
                limits,
                variant: 0,
                entry: None,
                curves: Default::default(),
            }
        };
        // A new factory observation ends the previous custom session.
        row.entry = None;
        row.curves[index] = Some(encoded);
        self.commit_tables(&row)
    }
}

impl Store {
    fn commit_tables(&self, row: &LocalTables) -> Option<File> {
        if !self.fan_write_allowed() || !row.matches(&row.key, row.control, row.limits) {
            return None;
        }
        let bytes = serde_json::to_vec(row).ok()?;
        if bytes.len() > 1024
            || self.replace_small(LOCAL_TABLES, "factory-fan-tables.pending", &bytes)
                != crate::driver::Save::Saved
        {
            return None;
        }
        let (pin, check) = self.local_tables(&row.key, row.control, row.limits)?;
        (check == *row).then_some(pin)
    }
    pub(crate) fn clear_entry(&self, key: &str, control: [u8; 4], limits: [u8; 9]) -> bool {
        let Some((pin, mut row)) = self.local_tables(key, control, limits) else {
            return false;
        };
        if row.entry.is_none() {
            return true;
        }
        drop(pin);
        row.entry = None;
        self.commit_tables(&row).is_some()
    }
    pub(crate) fn pin_entry(
        &self,
        key: &str,
        control: [u8; 4],
        image: &crate::board::FactoryImage,
    ) -> Option<File> {
        let (pin, mut row) = self.local_tables(key, control, image.limits)?;
        if !image.mode.classic_turbo()
            || row.variant != 0
            || LocalTables::decode(row.curves[2].as_deref()?)? != image.table
        {
            return None;
        }
        if row.entry == Some(2) {
            return Some(pin);
        }
        drop(pin);
        row.entry = Some(2);
        self.commit_tables(&row)
    }
    // An in-place edit must retain the first entry, even if its current
    // RAM image is a software curve. Only use the already pinned turbo row.
    pub(crate) fn pin_existing_entry(
        &self,
        key: &str,
        control: [u8; 4],
        limits: [u8; 9],
        isolated: bool,
    ) -> Option<(File, [u8; 96])> {
        let (pin, mut row) = self.local_tables(key, control, limits)?;
        if row.variant != 0 {
            return None;
        }
        let table = LocalTables::decode(row.curves[2].as_deref()?)?;
        if row.entry == Some(2) {
            return Some((pin, table));
        }
        if isolated {
            return None;
        }
        drop(pin);
        row.entry = Some(2);
        Some((self.commit_tables(&row)?, table))
    }
    pub fn pin_firmware(&self, key: &str, control: [u8; 4], limits: [u8; 9]) -> Option<File> {
        let (pin, row) = self.local_tables(key, control, limits)?;
        (row.variant == 1).then_some(pin)
    }
    pub(crate) fn save_firmware(
        &self,
        key: &str,
        control: [u8; 4],
        image: &crate::board::FactoryImage,
    ) -> Option<File> {
        if !crate::board::firmware_zero(image)
            || !image.mode.custom_slot()
            || FactoryReport::limits_mask(&image.limits) != 7
        {
            return None;
        }
        if let Some((pin, row)) = self.local_tables(key, control, image.limits) {
            if row.variant == 1 {
                return Some(pin);
            }
            if row.entry.is_some() {
                return None;
            }
            drop(pin);
        } else if bounded_file(&self.data.join(LOCAL_TABLES)).ok()?.is_some() {
            return None;
        }
        self.commit_tables(&LocalTables {
            key: key.into(),
            control,
            limits: image.limits,
            variant: 1,
            curves: Default::default(),
            entry: None,
        })
    }
}
