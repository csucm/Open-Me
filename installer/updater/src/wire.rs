//! Private stdin/stdout frames. The limit is per record, never per job.
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::io::{self, Read, Write};

pub const MAX_SIZE: u64 = 512 * 1024 * 1024;
pub const NOTES: usize = 16 * 1024;
const LIMIT: usize = 40 * 1024;
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq)]
pub enum Failure {
    Network,
    Catalog,
    Changed,
    Integrity,
    Storage,
    Identity,
    Protocol,
    Timeout,
    Cancelled,
    Exit,
    Launch,
}
#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub enum Event {
    Skipped,
    Latest,
    Available {
        key: String,
        size: u64,
        notes: String,
        truncated: bool,
        skipped: bool,
    },
    Progress(u64),
    Verified(u64),
    Ready(u64),
    Failed(Failure),
    Saved,
}
#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub enum Control {
    Prepare(u64),
    Commit(u64),
}
pub fn send(w: &mut impl Write, msg: &impl Serialize) -> io::Result<()> {
    let buf = serde_json::to_vec(msg)?;
    if buf.len() > LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    w.write_all(&(buf.len() as u32).to_le_bytes())?;
    w.write_all(&buf)?;
    w.flush()
}
pub fn receive<T: DeserializeOwned>(r: &mut impl Read) -> io::Result<Option<T>> {
    let mut h = [0; 4];
    if r.read(&mut h[..1])? == 0 {
        return Ok(None);
    }
    r.read_exact(&mut h[1..])?;
    let n = u32::from_le_bytes(h) as usize;
    if !(1..=LIMIT).contains(&n) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut b = vec![0; n];
    r.read_exact(&mut b)?;
    Ok(Some(serde_json::from_slice(&b)?))
}
pub fn version(s: &str) -> Option<[u32; 3]> {
    let mut v = [0; 3];
    let mut it = s.split('.');
    for n in &mut v {
        let p = it.next()?;
        *n = p.parse().ok()?;
        if p != n.to_string() {
            return None;
        }
    }
    it.next().is_none().then_some(v)
}
#[test]
fn bounded_frames_preserve_terminal_after_long_progress() {
    let mut b = Vec::new();
    for i in 0..6000 {
        send(&mut b, &Event::Progress(i)).unwrap()
    }
    send(&mut b, &Event::Verified(9)).unwrap();
    assert!(b.len() > 65536);
    let mut r = &b[..];
    for i in 0..6000 {
        assert_eq!(receive(&mut r).unwrap(), Some(Event::Progress(i)))
    }
    assert_eq!(receive(&mut r).unwrap(), Some(Event::Verified(9)));
    for bad in [&[1u8, 0][..], &[1, 0, 0, 0], &[255; 4]] {
        assert!(receive::<Event>(&mut &bad[..]).is_err())
    }
}
