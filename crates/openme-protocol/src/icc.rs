use super::*;
pub const ICC_LIMIT: usize = 4 * 1024 * 1024;

// Inspect only display profile metadata, without opening a color-management engine.
pub fn validate_icc(bytes: &[u8]) -> Checked<u8> {
    let bad = "无效或不支持的显示器 ICC 文件";
    if !(132..=ICC_LIMIT).contains(&bytes.len()) {
        return Err(bad);
    }
    let word = |i: usize| u32::from_be_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
    if word(0) != bytes.len()
        || !matches!(bytes[8], 2 | 4)
        || &bytes[36..40] != b"acsp"
        || &bytes[12..20] != b"mntrRGB "
        || !matches!(&bytes[20..24], b"XYZ " | b"Lab ")
    {
        return Err(bad);
    }
    let tags = word(128);
    if tags == 0 || tags > (bytes.len() - 132) / 12 {
        return Err(bad);
    }
    let end = 132 + 12 * tags;
    for i in (132..end).step_by(12) {
        let (pos, len) = (word(i + 4), word(i + 8));
        if pos < end || pos % 4 != 0 || len < 8 || len > bytes.len().saturating_sub(pos) {
            return Err(bad);
        }
    }
    Ok(bytes[8])
}
// Compact JSON string keeps the largest profile below the frame ceiling.
pub(super) mod payload {
    use super::*;
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    pub fn serialize<S: serde::Serializer>(data: &[u8], s: S) -> Result<S::Ok, S::Error> {
        if data.len() > ICC_LIMIT {
            return Err(serde::ser::Error::custom("ICC size"));
        }
        let mut out = String::with_capacity((data.len() * 8).div_ceil(6));
        let (mut n, mut bits) = (0u32, 0);
        for &b in data {
            n = n << 8 | b as u32;
            bits += 8;
            while bits >= 6 {
                bits -= 6;
                out.push(DIGITS[((n >> bits) & 63) as usize] as char);
            }
        }
        if bits > 0 {
            out.push(DIGITS[((n << (6 - bits)) & 63) as usize] as char);
        }
        s.serialize_str(&out)
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(d)?;
        let bad = || serde::de::Error::custom("ICC encoding");
        if text.len() > (ICC_LIMIT * 8).div_ceil(6) {
            return Err(bad());
        }
        let mut table = [255u8; 256];
        for (i, &c) in DIGITS.iter().enumerate() {
            table[c as usize] = i as u8;
        }
        let mut out = Vec::with_capacity(text.len() * 6 / 8);
        let (mut n, mut bits) = (0u32, 0);
        for b in text.bytes() {
            let c = table[b as usize];
            if c == 255 {
                return Err(bad());
            }
            n = n << 6 | c as u32;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((n >> bits) as u8);
            }
        }
        if bits >= 6 || n & ((1 << bits) - 1) != 0 {
            return Err(bad());
        }
        Ok(out)
    }
}
impl Command {
    pub fn icc_write(&self) -> bool {
        matches!(
            self,
            Self::SelectIcc(_) | Self::ImportIcc { .. } | Self::RestoreIcc | Self::SetAcm(_)
        )
    }
    pub fn icc(&self) -> bool {
        self.icc_write() || matches!(self, Self::ReadIcc)
    }
    pub fn request_limit(&self) -> usize {
        if matches!(self, Self::ImportIcc { .. }) {
            wire::REQUEST_LIMIT
        } else {
            1 << 20
        }
    }
    pub fn valid_icc_input(&self) -> bool {
        match self {
            Self::SelectIcc(id) => id.0 != 0,
            Self::ImportIcc {
                display_name,
                bytes,
                ..
            } => display_name == "Imported" && validate_icc(bytes).is_ok(),
            Self::RestoreIcc | Self::SetAcm(_) => true,
            _ => false,
        }
    }
    pub fn allowed_icc(&self, cat: Option<&IccCatalog>) -> bool {
        self.valid_icc_input()
            && cat.is_some_and(|c| match self {
                Self::SelectIcc(id) => c.has(*id),
                _ => true,
            })
    }
}
pub fn simulated_icc(s: &mut Snapshot) -> IccCatalog {
    let active = s
        .icc_status
        .active_id
        .unwrap_or(IccId(if s.prefs.icc == IccProfile::Factory {
            1
        } else {
            2
        }));
    if !s.icc_status.ready() {
        s.icc_status = IccStatus {
            scope: IccScope::Simulated,
            acm: AcmStatus {
                supported: true,
                setter: true,
                mode: ColorMode::Sdr,
                ..Default::default()
            },
            stage: IccStage::Available,
            panel_epoch: 1,
            active_id: Some(active),
            default_id: Some(active),
            ..Default::default()
        };
    }
    let mut entries = vec![];
    for (i, (kind, label)) in [
        (IccKind::Factory, IccLabel::Original),
        (IccKind::Builtin, IccLabel::Srgb),
        (IccKind::Imported, IccLabel::Imported(1)),
    ]
    .into_iter()
    .enumerate()
    {
        let id = IccId(i as u64 + 1);
        if i != 2 || active == id {
            entries.push(IccEntry {
                id,
                kind,
                label,
                sha256: None,
                installed: true,
                associated: true,
                active: id == active,
            });
        }
    }
    IccCatalog {
        entries,
        active_id: Some(active),
        default_id: s.icc_status.default_id,
        scope: IccScope::Simulated,
        panel_key: [1; 32],
        revision: s.revision.0,
    }
}
pub(super) fn simulate_icc_write(cmd: &Command, s: &mut Snapshot, forced: bool) -> Checked<()> {
    let cat = simulated_icc(s);
    if let Command::SetAcm(enabled) = cmd {
        s.icc_status.acm.enabled = *enabled;
        s.icc_status.acm.mode = if *enabled {
            ColorMode::Wcg
        } else {
            ColorMode::Sdr
        };
        s.icc_status.filter_forced_off = forced;
        return Ok(());
    }
    let id = match cmd {
        Command::SelectIcc(id) if cat.has(*id) => *id,
        Command::RestoreIcc => cat.default_id.ok_or("no default")?,
        Command::ImportIcc { .. } => IccId(3),
        _ => return Err("unknown ICC"),
    };
    if id.0 != 3 {
        s.prefs.icc = if id.0 == 1 {
            IccProfile::Factory
        } else {
            IccProfile::Srgb
        };
    }
    s.icc_status.active_id = Some(id);
    s.icc_status.stage = if matches!(cmd, Command::RestoreIcc) {
        IccStage::Available
    } else {
        IccStage::Applied
    };
    s.icc_status.filter_forced_off = forced;
    Ok(())
}
pub(super) fn verify_icc(cmd: &Command, base: &Snapshot, r: &Receipt) -> Checked<()> {
    if !cmd.icc() {
        if r.icc_catalog.is_some()
            || r.snapshot
                .as_ref()
                .is_some_and(|s| s.icc_status != base.icc_status)
        {
            return Err("unsolicited ICC");
        }
        return Ok(());
    }
    if !r.outcome.accepted() {
        return if r.snapshot.is_none() && r.icc_catalog.is_none() {
            Ok(())
        } else {
            Err("failed ICC payload")
        };
    }
    let actual = r.snapshot.as_ref().ok_or("missing ICC")?;
    let mut expected = cmd.apply(base)?;
    let status = actual.icc_status;
    if r.outcome != Outcome::ReadbackConfirmed
        || !status.valid()
        || (status.ready() && (status.scope == IccScope::Simulated) == cfg!(feature = "candidate"))
    {
        return Err("ICC status");
    }
    if matches!(cmd, Command::ReadIcc) {
        if !cfg!(feature = "candidate") {
            simulated_icc(&mut expected);
        }
        if status.ready() != r.icc_catalog.is_some()
            || status.stage == IccStage::Off
            || r.icc_catalog.as_ref().is_some_and(|c| !c.valid(status))
        {
            return Err("ICC directory");
        }
    } else if let Command::SetAcm(enabled) = cmd {
        let mut allowed = base.icc_status;
        allowed.filter_forced_off = base.prefs.filter;
        allowed.acm.enabled = *enabled;
        allowed.acm.mode = status.acm.mode;
        if status != allowed || r.icc_catalog.is_some() || !status.acm.writable() {
            return Err("ACM confirmation");
        }
    } else {
        let old = base.icc_status;
        let restore = matches!(cmd, Command::RestoreIcc);
        if !status.ready()
            || !old.ready()
            || status.scope != old.scope
            || status.acm != old.acm
            || status.panel_epoch != old.panel_epoch
            || status.default_id != old.default_id
            || status.filter_forced_off != base.prefs.filter
            || r.icc_catalog.is_some()
            || (restore
                && (status.active_id != old.default_id || status.stage != IccStage::Available))
            || (!restore && status.stage != IccStage::Applied)
            || matches!(cmd,Command::SelectIcc(id) if Some(*id)!=status.active_id)
        {
            return Err("ICC confirmation");
        }
    }
    if cfg!(feature = "candidate") {
        if matches!(cmd, Command::ReadIcc) && status.filter_forced_off && base.prefs.filter {
            expected.prefs.filter = false;
            expected.color_status = Default::default();
        }
        expected.icc_status = status;
    }
    if expected != *actual {
        return Err("ICC delta");
    }
    Ok(())
}

#[test]
fn largest_profile_fits_only_import_envelope() {
    let mut bytes = vec![0; ICC_LIMIT];
    bytes[..4].copy_from_slice(&(ICC_LIMIT as u32).to_be_bytes());
    bytes[8] = 4;
    bytes[12..24].copy_from_slice(b"mntrRGB XYZ ");
    bytes[36..40].copy_from_slice(b"acsp");
    bytes[131] = 1;
    bytes[139] = 144;
    bytes[143] = 8;
    let cmd = Command::ImportIcc {
        display_name: "Imported".into(),
        sha256: [1; 32],
        bytes,
    };
    assert!(cmd.valid_icc_input());
    let lease = OperationLease {
        generation: SessionGeneration(1),
        serial: 1,
    };
    let raw = wire::Wire::Request(Request {
        request_id: RequestId(1),
        revision: Revision(1),
        command: cmd.clone(),
    })
    .bytes(lease)
    .unwrap();
    assert!(raw.len() > 1 << 20);
    let wire::Wire::Request(r) = wire::Wire::parse(&raw, lease, wire::REQUEST_LIMIT).unwrap()
    else {
        panic!()
    };
    assert_eq!(r.command, cmd);
    let mut oversized = wire::Wire::Hello.bytes(lease).unwrap();
    oversized.resize((1 << 20) + 1, b' ');
    assert!(wire::Wire::parse(&oversized, lease, wire::REQUEST_LIMIT).is_err());
}
