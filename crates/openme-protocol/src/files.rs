//! Only typed, whitelisted data crosses the file boundary. No file paths on the wire.
use super::*;
pub const COLOR_PRESET_LIMIT: usize = 64 * 1024;
#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ColorFile {
    version: u8,
    pub preset: ColorId,
    pub values: [i32; 7],
}
impl ColorFile {
    pub fn export(c: &openme_model::DisplayColor) -> Checked<Vec<u8>> {
        if !c.valid() {
            return Err("调色预设无效");
        }
        serde_json::to_vec_pretty(&Self {
            version: 1,
            preset: c.selected,
            values: *c.active(),
        })
        .map_err(|_| "调色导出失败")
    }
    pub fn import(bytes: &[u8]) -> Checked<Self> {
        if bytes.len() > COLOR_PRESET_LIMIT
            || bytes.iter().find(|c| !c.is_ascii_whitespace()) != Some(&b'{')
        {
            return Err("调色文件大小或格式无效");
        }
        let f: Self = serde_json::from_slice(bytes).map_err(|_| "调色文件格式无效")?;
        if f.version != 1
            || !openme_model::DisplayColor::default().import_preset(f.preset, f.values)
        {
            return Err("调色版本或参数无效");
        }
        Ok(f)
    }
}
#[test]
fn color_file_is_strict() {
    let c = openme_model::DisplayColor::default();
    let raw = ColorFile::export(&c).unwrap();
    assert_eq!(ColorFile::import(&raw).unwrap().values, *c.active());
    let raw = String::from_utf8(raw).unwrap();
    for bad in [
        "1.0",
        "1e0",
        "9001",
        "NaN",
        "-1",
        "null",
        "6500.00000000001",
    ] {
        assert!(ColorFile::import(raw.replace("6500", bad).as_bytes()).is_err());
    }
    for bad in ["version", "unknown"] {
        assert!(
            ColorFile::import(raw.replacen('{', &format!("{{\"{bad}\":1,"), 1).as_bytes()).is_err()
        );
    }
    assert!(ColorFile::import(&[b' '; COLOR_PRESET_LIMIT + 1]).is_err());
}
pub const TUNE_LIMIT: usize = 64 * 1024;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresetFile {
    version: u8,
    pub name: String,
    pub tuning: Tuning,
}
impl PresetFile {
    pub fn export(book: &TuneBook, tuning: Tuning) -> Checked<Vec<u8>> {
        if book.items.is_empty() || !book.valid() || !book.fits(&tuning) {
            return Err("invalid draft");
        }
        serde_json::to_vec_pretty(&Self {
            version: 1,
            name: book.current().name.clone(),
            tuning,
        })
        .map_err(|_| "encoding")
    }
    pub fn import(bytes: &[u8], book: &TuneBook) -> Checked<Self> {
        if bytes.len() > TUNE_LIMIT {
            return Err("oversized preset");
        }
        let t: Self = serde_json::from_slice(bytes).map_err(|_| "preset json")?;
        if t.version != 1 || !book.valid() || !tuning_name(&t.name) || !book.fits(&t.tuning) {
            return Err("preset validation");
        }
        Ok(t)
    }
}
// No strings from an audit file, system environment or user data.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub enum DiagnosticLine {
    Contract { version: u16, isolated: bool },
    Layout { cards: u8, shortcuts: u8 },
    Power { plans: u8 },
}
impl DiagnosticLine {
    pub fn part(snapshot: &Snapshot, index: u32) -> DomainResult<PagePayload> {
        let v = &snapshot.mini.effective;
        let line = match index {
            0 => Self::Contract {
                version: FRONTEND_CONTRACT,
                isolated: true,
            },
            1 => Self::Layout {
                cards: v.top.len() as u8,
                shortcuts: v.quick.iter().flatten().count() as u8,
            },
            2 => Self::Power {
                plans: snapshot.power.plans.len() as u8,
            },
            _ => return Err(DomainError::Peer("report part")),
        };
        let mut text = serde_json::to_string(&line).map_err(|_| "report encoding")?;
        text.push('\n');
        Ok(PagePayload::Diagnostics {
            text,
            more: index < 2,
        })
    }
}
#[derive(Default)]
pub struct Report {
    bytes: Vec<u8>,
    next: u32,
}
impl Report {
    pub fn push(&mut self, part: u32, payload: PagePayload) -> Checked<bool> {
        let PagePayload::Diagnostics { text, more } = payload else {
            return Err("wrong report");
        };
        if part != self.next
            || more != (part < 2)
            || text.len() > 1024
            || text.contains('\0')
            || !text.ends_with('\n')
            || text[..text.len() - 1].contains(['\r', '\n'])
        {
            return Err("report boundary");
        }
        let line: DiagnosticLine = serde_json::from_str(&text).map_err(|_| "report fields")?;
        if !matches!(
            (part, &line),
            (
                0,
                DiagnosticLine::Contract {
                    version: FRONTEND_CONTRACT,
                    isolated: true
                }
            ) | (
                1,
                DiagnosticLine::Layout {
                    cards: 0..=6,
                    shortcuts: 0..=6
                }
            ) | (2, DiagnosticLine::Power { plans: 1..=5 })
        ) {
            return Err("unexpected report line");
        }
        serde_json::to_writer(&mut self.bytes, &line).map_err(|_| "report encoding")?;
        self.bytes.push(b'\n');
        self.next += 1;
        Ok(more)
    }
    pub fn finish(self) -> Checked<Vec<u8>> {
        if self.next == 3 {
            Ok(self.bytes)
        } else {
            Err("incomplete report")
        }
    }
}

#[test]
fn preset_round_trip_rejects_foreign_fields_names_and_power_violations() {
    let book = TuneBook::for_profile(0);
    let bytes = PresetFile::export(&book, book.saved).unwrap();
    let file = PresetFile::import(&bytes, &book).unwrap();
    assert_eq!(file.name, book.current().name);
    assert_eq!(file.tuning, book.saved);
    for (key, value) in [
        ("version", serde_json::json!(2)),
        ("name", serde_json::json!("")),
        ("unknown", serde_json::json!(true)),
    ] {
        let mut bad: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        bad[key] = value;
        assert!(PresetFile::import(&serde_json::to_vec(&bad).unwrap(), &book).is_err())
    }
    for (idx, number) in [(0, 999), (1, 0), (2, book.saved.values[1])] {
        let mut bad: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        bad["tuning"]["values"][idx] = number.into();
        assert!(PresetFile::import(&serde_json::to_vec(&bad).unwrap(), &book).is_err())
    }
    assert!(PresetFile::import(&vec![0; TUNE_LIMIT + 1], &book).is_err());
}
