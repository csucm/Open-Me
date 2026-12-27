//! A page is pulled, never subscribed. Each part has its own request ID.
//! The lease in the key must match the authenticated outer frame as well.
use super::*;
pub const PAGE_BUDGET: usize = 256 * 1024;
pub const MAX_PARTS: u32 = 256;
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum PageKind {
    Tuning,
    Plugins,
    Diagnostics,
    Update,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct PageRequest {
    pub lease: OperationLease,
    pub request_id: RequestId,
    pub page_generation: u64,
    pub base_revision: Revision,
    pub kind: PageKind,
    pub part: u32,
}
impl PageRequest {
    pub(crate) fn validate(&self, lease: OperationLease) -> DomainResult<()> {
        if self.lease != lease
            || lease.serial == 0
            || lease.generation.0 == 0
            || self.request_id.0 == 0
            || self.base_revision.0 == 0
            || self.page_generation == 0
            || self.part >= MAX_PARTS
            || (self.part != 0 && !matches!(self.kind, PageKind::Plugins | PageKind::Diagnostics))
        {
            return Err(DomainError::Peer("invalid page key"));
        }
        Ok(())
    }
    pub fn check(
        &self,
        lease: OperationLease,
        last: RequestId,
        returns: u64,
        revision: Revision,
    ) -> DomainResult<()> {
        self.validate(lease)?;
        let next = returns.checked_add(1).ok_or("page exhausted")?;
        if self.request_id <= last || next != self.page_generation || self.base_revision != revision
        {
            return Err(DomainError::Peer("obsolete page"));
        }
        Ok(())
    }
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all_fields = "PascalCase", deny_unknown_fields)]
pub enum PagePayload {
    Tuning(TuneBook),
    Plugins {
        items: Vec<PluginSummary>,
        more: bool,
    },
    Diagnostics {
        text: String,
        more: bool,
    },
    Update(UpdateView),
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct PageData {
    pub request: PageRequest,
    pub payload: PagePayload,
}
impl PageData {
    pub fn check(&self, lease: OperationLease, expected: &PageRequest) -> Checked<()> {
        self.request.validate(lease).map_err(DomainError::reason)?;
        if self.request != *expected {
            return Err("unmatched page reply");
        }
        let more = match (&self.payload, expected.kind) {
            (PagePayload::Tuning(b), PageKind::Tuning) if b.valid() => false,
            (PagePayload::Plugins { items, more }, PageKind::Plugins) => {
                let ids = PluginSummary::chunk(expected.part).ok_or("unknown plugin part")?;
                if items.len() != ids.len()
                    || *more != PluginSummary::chunk(expected.part + 1).is_some()
                    || !items.iter().zip(ids).all(|(item, &id)| {
                        item.valid(id, lease.generation.0, expected.page_generation)
                    })
                {
                    return Err("invalid plugin page");
                }
                *more
            }
            (PagePayload::Diagnostics { text, more }, PageKind::Diagnostics)
                if text.len() <= PAGE_BUDGET && !text.is_empty() && !text.contains('\0') =>
            {
                *more
            }
            (PagePayload::Update(view), PageKind::Update) if view.valid() => false,
            _ => return Err("wrong page shape"),
        };
        if more && expected.part + 1 >= MAX_PARTS {
            return Err("too many parts");
        }
        Ok(())
    }
}
pub(crate) mod selection {
    use super::*;
    pub fn serialize<S: serde::Serializer>(book: &TuneBook, s: S) -> Result<S::Ok, S::Error> {
        book.selection().serialize(s)
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<TuneBook, D::Error> {
        let b = TuneBook::deserialize(d)?;
        if b.items.len() > 1 || !b.valid_projection() {
            return Err(serde::de::Error::custom("invalid selected preset"));
        }
        Ok(b.selection())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wire::*;
    const KEY: OperationLease = OperationLease {
        generation: SessionGeneration(8),
        serial: 7,
    };
    fn key() -> PageRequest {
        PageRequest {
            lease: KEY,
            request_id: RequestId(2),
            base_revision: Revision(4),
            page_generation: 2,
            kind: PageKind::Diagnostics,
            part: 0,
        }
    }
    #[test]
    fn v15_strict_version_and_page_keys() {
        assert_eq!(FRONTEND_CONTRACT, 59);
        for old in 0..FRONTEND_CONTRACT {
            let mut f = Frame::new(KEY, Wire::Hello);
            f.frontend_contract = old;
            assert!(Wire::parse(&f.encode().unwrap(), KEY, REQUEST_LIMIT).is_err());
            assert!(Activation::decode(format!("{PROFILE}/{old}:Full").as_bytes()).is_err());
        }
        let r = key();
        let bytes = Wire::PageRequest(r).bytes(KEY).unwrap();
        assert!(Wire::parse(&bytes, KEY, REQUEST_LIMIT).is_ok());
        for insert in ["\"Foo\":2,", "\"Part\":0,"] {
            let src = std::str::from_utf8(&bytes)
                .unwrap()
                .replace("\"Part\":0", &format!("{insert}\"Part\":0"));
            assert!(Wire::parse(src.as_bytes(), KEY, REQUEST_LIMIT).is_err());
        }
        for n in 0..5 {
            let mut bad = r;
            match n {
                0 => bad.lease.serial += 1,
                1 => bad.base_revision.0 += 1,
                2 => bad.page_generation += 1,
                3 => bad.request_id.0 -= 1,
                _ => bad.part = MAX_PARTS,
            }
            assert!(bad.check(KEY, RequestId(1), 1, Revision(4)).is_err());
        }
    }
    #[test]
    fn page_key_rejection_is_distinct_from_generation_overflow() {
        let r = key();
        assert_eq!(
            r.check(KEY, RequestId(2), 1, Revision(4)),
            Err(DomainError::Peer("obsolete page"))
        );
        assert_eq!(
            PageRequest {
                part: MAX_PARTS,
                ..r
            }
            .validate(KEY),
            Err(DomainError::Peer("invalid page key"))
        );
        assert_eq!(
            r.check(KEY, RequestId(1), u64::MAX, Revision(4)),
            Err(DomainError::Fatal("page exhausted"))
        );
    }
    #[test]
    fn budget_includes_json_escaping_and_envelope() {
        let data = |text: String, part| PageData {
            request: PageRequest { part, ..key() },
            payload: PagePayload::Diagnostics { text, more: true },
        };
        let bytes = Wire::PageData(data("abc".into(), 0)).bytes(KEY).unwrap();
        assert!(Wire::parse(&bytes, KEY, REPLY_LIMIT).is_ok());
        assert!(data("x".into(), MAX_PARTS - 1)
            .check(
                KEY,
                &PageRequest {
                    part: MAX_PARTS - 1,
                    ..key()
                }
            )
            .is_err());
        let msg = Wire::PageData(data("\n".repeat(PAGE_BUDGET / 2), 0));
        let raw = Frame::new(KEY, &msg).encode().unwrap();
        assert!(Wire::parse(&raw, KEY, REPLY_LIMIT).is_err());
        assert!(msg.bytes(KEY).is_err());
    }
}
