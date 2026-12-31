//! No external network, production paths, setup images, or hardware.
use super::*;
use http::{Response, Transport};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    fs,
    io::{Cursor, Write},
    os::windows::process::CommandExt,
    path::PathBuf,
    time::SystemTime,
};
const DATA: &[u8] = b"harmless test bytes";
fn release() -> Release {
    Release {
        v: "0.7.8".into(),
        size: DATA.len() as u64,
        hash: format!("{:X}", Sha256::digest(DATA)),
        notes: String::new(),
        truncated: false,
    }
}
fn entry() -> Value {
    let r = release();
    json!({"draft":false,"tag_name":"v0.7.8","prerelease":true,"body":"说明",
        "assets":[{"name":"Open-Me-0.7.8-Setup-x64.exe","size":r.size,"digest":format!("sha256:{}",r.hash.to_lowercase()),"browser_download_url":r.url(false)}]})
}
fn parse(v: Value) -> Result<Option<Release>> {
    catalog::parse(v.to_string().as_bytes())
}
#[test]
fn canonical_public_prerelease_and_stamp() {
    let r = parse(json!([entry()])).unwrap().unwrap();
    assert_eq!(r.key(), release().key());
    let now = SystemTime::now();
    assert!(!cache::due(now, now + Duration::from_secs(86399)));
    assert!(cache::due(now, now + Duration::from_secs(86400)));
    assert!(cache::due(now + Duration::from_secs(1), now));
}
#[test]
fn ignore_noncanonical_draft_and_downgrade() {
    assert_eq!(catalog::CURRENT, "0.7.7");
    let mut entries = Vec::new();
    for tag in [
        "V0.7.9",
        "v0.7.8-beta",
        "v0.7.7",
        "v0.7.6",
        "v0.07.8",
        "v0.7.8.0",
        "v1.2",
        "0.7.9",
    ] {
        let mut a = entry();
        a["tag_name"] = json!(tag);
        entries.push(a)
    }
    let mut draft = entry();
    draft["draft"] = json!(true);
    entries.push(draft);
    assert!(parse(json!(entries)).unwrap().is_none());
    entries.push(entry());
    assert_eq!(parse(json!(entries)).unwrap().unwrap().v, "0.7.8");
    let mut newer = entry();
    newer["tag_name"] = json!("v0.7.9");
    assert!(parse(json!([entry(), newer])).is_err());
}
#[test]
fn unique_named_asset_and_mandatory_digest() {
    for (k, v) in [
        ("name", json!("x.exe")),
        ("digest", json!("sha256:0")),
        ("digest", Value::Null),
        ("size", json!(0)),
        ("size", json!(wire::MAX_SIZE + 1)),
        ("browser_download_url", json!(release().url(true))),
    ] {
        let mut a = entry();
        a["assets"][0][k] = v;
        assert!(parse(json!([a])).is_err());
    }
    let mut a = entry();
    let duplicate = a["assets"][0].clone();
    a["assets"].as_array_mut().unwrap().push(duplicate);
    assert!(parse(json!([a])).is_err());
    assert!(parse(json!([entry(), entry()])).is_err());
    assert!(catalog::parse(&vec![b' '; catalog::LIMIT + 1]).is_err());
}
#[test]
fn utf8_notes_full_bounded_sanitized() {
    let mut a = entry();
    a["body"] = json!(format!("a\r\nb\0\t{}", "✨中😄\n".repeat(3000)));
    let r = parse(json!([a])).unwrap().unwrap();
    assert!(
        r.notes.starts_with("a\nb ")
            && r.notes.len() <= wire::NOTES
            && r.notes.len() > 16380
            && r.truncated
    );
    assert!(r.notes.lines().count() > 1000);
}
struct Fake {
    responses: RefCell<VecDeque<Result<Response>>>,
    calls: RefCell<Vec<(String, u64)>>,
}
impl Fake {
    fn new(res: Vec<Result<Response>>) -> Self {
        Self {
            responses: RefCell::new(res.into()),
            calls: Default::default(),
        }
    }
}
impl Transport for Fake {
    fn get(&self, url: &str, offset: u64) -> Result<Response> {
        self.calls.borrow_mut().push((url.into(), offset));
        self.responses
            .borrow_mut()
            .pop_front()
            .unwrap_or(Err(Network))
    }
}
fn response(code: u16, data: &[u8]) -> Response {
    Response {
        code,
        length: Some(data.len() as u64),
        range: None,
        location: None,
        body: Box::new(Cursor::new(data.to_vec())),
    }
}
fn redirect(s: &str) -> Result<Response> {
    Ok(Response {
        location: Some(s.into()),
        ..response(302, &[])
    })
}
fn full() -> Result<Response> {
    Ok(response(200, DATA))
}
fn active() -> Result<()> {
    Ok(())
}
fn ignore(_: u64) -> Result<()> {
    Ok(())
}
#[test]
fn fixed_catalog_never_redirects() {
    let t = Fake::new(vec![redirect(&release().url(false))]);
    assert!(http::check(&t, &active).is_err());
    assert_eq!(*t.calls.borrow(), [(catalog::CATALOG.to_string(), 0)]);
    let t = Fake::new(vec![
        Err(Network),
        Ok(response(200, json!([entry()]).to_string().as_bytes())),
    ]);
    assert_eq!(
        http::check(&t, &active).unwrap().unwrap().hash,
        release().hash
    );
}
#[test]
fn reject_foreign_credentials_non_https_fragments_and_sixth_hop() {
    for url in [
        "http://github.com/x",
        "https://user@objects.githubusercontent.com/x",
        "https://github.com.evil.invalid/x",
        "https://github.com/x",
        "https://objects.githubusercontent.com:444/x",
        "https://objects.githubusercontent.com/x#x",
        "https://gitee.com/ysrx2004/Open-Me/other",
        "https://objects.githubusercontent.com/x\\a",
    ] {
        let t = Fake::new(vec![redirect(url), full()]);
        assert!(http::asset(&t, &release(), false, 0, &active).is_err());
        assert_eq!(t.calls.borrow().len(), 1)
    }
    let t = Fake::new(
        (0..6)
            .map(|_| redirect("https://objects.githubusercontent.com/x"))
            .collect(),
    );
    assert!(http::asset(&t, &release(), false, 0, &active).is_err());
    assert_eq!(t.calls.borrow().len(), 6);
    assert!(http::validate_type(Some("Text/HTML; charset=utf-8"), None).is_err());
    assert!(http::validate_type(None, Some("gzip")).is_err());
}
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!("upd-{:016x}", nonce().unwrap()));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn cache(&self) -> cache::Cache {
        cache::Cache::acquire(&self.0, &release()).unwrap()
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap()
    }
}
#[test]
fn exclusive_resume_206_recheck_and_cache_reuse() {
    let tmp = Temp::new();
    let c = tmp.cache();
    assert!(cache::Cache::acquire(&tmp.0, &release()).is_err());
    fs::write(c.image.with_file_name("installer.partial"), &DATA[..4]).unwrap();
    let t = Fake::new(vec![
        Err(Network),
        redirect("https://release-assets.githubusercontent.com/x?query=one"),
        Ok(Response {
            range: Some(format!("bytes 4-{}/{}", DATA.len() - 1, DATA.len())),
            ..response(206, &DATA[4..])
        }),
    ]);
    c.download(&t, &release(), &active, ignore).unwrap();
    assert!(t.calls.borrow().iter().all(|v| v.1 == 4));
    let pin = c.verified(&release()).unwrap();
    assert!(fs::write(&c.image, b"replace").is_err());
    drop(pin);
    c.download(&t, &release(), &active, ignore).unwrap();
    assert_eq!(t.calls.borrow().len(), 3);
    fs::write(&c.image, b"corrupt").unwrap();
    assert!(c.verified(&release()).is_err());
    assert!(c.download(&t, &release(), &active, ignore).is_err());
    assert!(!c.image.exists());
}
#[test]
fn mirror_corruption_discarded_before_github() {
    let tmp = Temp::new();
    let c = tmp.cache();
    let t = Fake::new(vec![Ok(response(200, &vec![7; DATA.len()])), full()]);
    c.download(&t, &release(), &active, ignore).unwrap();
    assert_eq!(
        *t.calls.borrow(),
        [(release().url(true), 0), (release().url(false), 0)]
    );
    assert_eq!(fs::read(&c.image).unwrap(), DATA);
}
#[test]
fn refuse_range_hash_size_overflow_and_truncation() {
    for i in 0..5 {
        let tmp = Temp::new();
        let c = tmp.cache();
        let bad = || {
            Ok(match i {
                0 => Response {
                    range: Some("bytes 0-1/3".into()),
                    ..response(206, DATA)
                },
                1 => response(200, &vec![1; DATA.len()]),
                2 => Response {
                    length: Some(100),
                    ..response(200, DATA)
                },
                3 => Response {
                    length: None,
                    ..response(200, &[0; 64])
                },
                _ => Response {
                    length: Some(DATA.len() as u64),
                    ..response(200, &DATA[..2])
                },
            })
        };
        let t = Fake::new((0..4).map(|_| bad()).collect());
        assert!(c.download(&t, &release(), &active, ignore).is_err());
        assert!(!c.image.exists());
    }
}
#[test]
fn pre_cancel_and_mid_transfer_never_promote() {
    let tmp = Temp::new();
    let c = tmp.cache();
    let t = Fake::new(vec![full()]);
    assert_eq!(
        c.download(&t, &release(), &|| Err(Cancelled), ignore),
        Err(Cancelled)
    );
    assert!(t.calls.borrow().is_empty());
    assert_eq!(
        c.download(&t, &release(), &active, |_| Err(Cancelled)),
        Err(Cancelled)
    );
    assert!(!c.image.exists() && !c.image.with_file_name("installer.partial").exists())
}
#[test]
fn transient_truncation_then_200_restarts_instead_of_appending() {
    let tmp = Temp::new();
    let c = tmp.cache();
    let t = Fake::new(vec![
        Ok(Response {
            length: None,
            ..response(200, &DATA[..3])
        }),
        Err(Network),
        full(),
    ]);
    c.download(&t, &release(), &active, ignore).unwrap();
    assert_eq!(t.calls.borrow()[2].1, 3);
    assert_eq!(fs::read(c.image.clone()).unwrap(), DATA)
}
#[test]
fn preference_and_stage_are_atomic_and_reject_hardlinks() {
    let tmp = Temp::new();
    let p = tmp.0.join(cache::PREFS);
    cache::atomic(&p, "\"0.7.7\"").unwrap();
    cache::atomic(&p, "\"0.7.8\"").unwrap();
    assert_eq!(cache::small(&p).unwrap().unwrap(), "\"0.7.8\"");
    fs::hard_link(&p, tmp.0.join("alias")).unwrap();
    assert!(cache::atomic(&p, "bad").is_err());
}
#[test]
fn reject_reparse_directory_and_preference_file() {
    use std::os::windows::fs::{symlink_dir, symlink_file};
    let tmp = Temp::new();
    let target = tmp.0.join("target");
    fs::create_dir(&target).unwrap();
    let link = tmp.0.join("updates");
    symlink_dir(&target, &link).unwrap();
    assert!(cache::directory(&link).is_err());
    let source = target.join("original");
    fs::write(&source, b"original").unwrap();
    let p = tmp.0.join(cache::PREFS);
    symlink_file(&source, &p).unwrap();
    assert!(cache::atomic(&p, "changed").is_err());
    assert_eq!(fs::read(&source).unwrap(), b"original");
}
#[test]
fn handshake_rejects_early_replayed_wrong_or_missing_commit() {
    for case in 0..7 {
        let (tx, rx) = mpsc::sync_channel(6);
        if case == 1 {
            tx.send(Ok(Some(Control::Commit(1)))).unwrap()
        }
        let committed = Cell::new(false);
        let result = exchange(
            &rx,
            |e| {
                match e {
                    Event::Verified(n) => {
                        tx.send(Ok(Some(Control::Prepare(n + u64::from(case == 2)))))
                            .unwrap();
                        if case == 3 {
                            tx.send(Ok(Some(Control::Commit(n)))).unwrap()
                        }
                    }
                    Event::Ready(n) => {
                        if case != 4 {
                            tx.send(Ok(Some(Control::Commit(n + u64::from(case == 5)))))
                                .unwrap()
                        }
                        if case == 6 {
                            tx.send(Ok(Some(Control::Commit(n)))).unwrap()
                        }
                        tx.send(Ok(None)).unwrap();
                    }
                    _ => panic!(),
                }
                Ok(())
            },
            |s| {
                committed.set(s == "commit");
                Ok(())
            },
        );
        assert_eq!(result.is_ok(), case == 0);
        assert_eq!(committed.get(), case == 0)
    }
    let (_tx, rx) = mpsc::sync_channel(1);
    assert_eq!(
        expect(&rx, Instant::now() - Duration::from_secs(1), None),
        Err(Timeout)
    );
}
#[test]
fn same_process_handle_proves_exit_zero_vs_seven() {
    let cmd = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
        .join("System32")
        .join("cmd.exe");
    for code in [0, 7] {
        let mut child = Command::new(&cmd)
            .args(["/d", "/q", "/c", &format!("set /p ready= & exit /b {code}")])
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        assert!(Resident::attach(child.id(), &cmd.with_file_name("wrong.exe")).is_err());
        let core = Resident::attach(child.id(), &cmd).unwrap();
        assert_eq!(core.wait(0), Err(Timeout));
        child.stdin.take().unwrap().write_all(b"go\r\n").unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(code));
        drop(child);
        assert_eq!(core.wait(5000), Ok(code as u32));
    }
}

#[test]
fn skipped_version_survives_reopen_but_newer_version_resumes() {
    let tmp = Temp::new();
    assert!(!skipped_version(&tmp.0, "0.7.8").unwrap());
    cache::atomic(&tmp.0.join(cache::PREFS), r#""0.7.8""#).unwrap();
    assert!(skipped_version(&tmp.0, "0.7.8").unwrap());
    assert!(!skipped_version(&tmp.0, "0.7.9").unwrap());
}
#[test]
fn launch_retry_rechecks_pinned_cache_without_downloading() {
    let tmp = Temp::new();
    let c = tmp.cache();
    let t = Fake::new(vec![full()]);
    c.download(&t, &release(), &active, ignore).unwrap();
    let mut attempts = 0;
    let mut prompts = vec![];
    install_with_retry(
        || {
            let _pin = c.verified(&release())?;
            attempts += 1;
            if attempts == 1 {
                Err(Launch)
            } else {
                Ok(())
            }
        },
        |e| {
            prompts.push(e);
            true
        },
    )
    .unwrap();
    assert_eq!(
        (attempts, prompts, t.calls.borrow().len()),
        (2, vec![Launch], 1)
    );
    assert_eq!(install_with_retry(|| Err(Exit), |_| false), Err(Exit));
}
#[test]
fn framed_child_requires_commit_and_actual_pipe_eof() {
    // The child is this test harness alone. stderr carries frames so the harness
    // cannot interleave its own progress text. No installation paths are opened.
    const KEY: &str = "OPENME_TEST_HANDOFF_PIPE";
    if std::env::var_os(KEY).is_some() {
        let rx = input().unwrap();
        let result = exchange(
            &rx,
            |e| wire::send(&mut io::stderr().lock(), &e).map_err(|_| Protocol),
            |_| Ok(()),
        );
        std::process::exit(if result.is_ok() { 0 } else { 7 })
    }
    for commit in [true, false] {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "tests::framed_child_requires_commit_and_actual_pipe_eof",
                "--test-threads=1",
            ])
            .env(KEY, "1")
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut rx = child.stderr.take().unwrap();
        let mut tx = child.stdin.take().unwrap();
        let Some(Event::Verified(first)) = wire::receive(&mut rx).unwrap() else {
            panic!()
        };
        wire::send(&mut tx, &Control::Prepare(first)).unwrap();
        let Some(Event::Ready(second)) = wire::receive(&mut rx).unwrap() else {
            panic!()
        };
        if commit {
            wire::send(&mut tx, &Control::Commit(second)).unwrap()
        }
        drop(tx);
        assert_eq!(
            child.wait().unwrap().code(),
            Some(if commit { 0 } else { 7 })
        );
    }
}

#[test]
fn mirror_redirects_are_confined_to_project_attachments_and_exact_cdn() {
    for url in [
        "/ysrx2004/Open-Me/attach_files/42/download?sig=a%2Fb",
        "https://gitee.com:443/ysrx2004/Open-Me/attach_files/123/setup.exe",
    ] {
        let t = Fake::new(vec![
            redirect(url),
            redirect("https://foruda.gitee.com/download/image?key=1"),
            full(),
        ]);
        let tmp = Temp::new();
        let c = tmp.cache();
        c.download(&t, &release(), &active, ignore).unwrap();
        let calls = t.calls.borrow();
        assert_eq!(calls.len(), 3);
        assert_eq!(
            calls[1].0,
            if url.starts_with('/') {
                format!("https://gitee.com{url}")
            } else {
                url.into()
            }
        );
        assert_eq!(calls[2].0, "https://foruda.gitee.com/download/image?key=1");
        c.verified(&release()).unwrap();
    }
    for url in [
        "/ysrx2004/Open-Me/other",
        "/wrong/Open-Me/attach_files/42",
        "/ysrx2004/Open-Me/attach_files/../other",
        "/ysrx2004/Open-Me/attach_files/%2e%2e/x",
        "/ysrx2004/Open-Me/attach_files/a%2fb",
        "//foruda.gitee.com/x",
        "https://gitee.com/other/Open-Me/attach_files/1",
        "https://foruda.gitee.com.evil.invalid/x",
        "http://foruda.gitee.com/x",
        "https://user@foruda.gitee.com/x",
        "https://foruda.gitee.com:444/x",
        "https://foruda.gitee.com/x#fragment",
        "https://foruda.gitee.com/x\\y",
        "https://github.com/x",
    ] {
        let t = Fake::new(vec![redirect(url), full()]);
        assert!(
            http::asset(&t, &release(), true, 0, &active).is_err(),
            "{url}"
        );
        assert_eq!(t.calls.borrow().len(), 1);
    }
    let t = Fake::new(vec![redirect("https://foruda.gitee.com/x"), full()]);
    assert!(http::asset(&t, &release(), false, 0, &active).is_err());
}
#[test]
fn mirror_preflight_failure_preserves_github_range_and_prefix() {
    for rejected in [
        Ok(response(404, &[])),
        Ok(response(403, &[])),
        http::validate_type(Some("text/html"), None).map(|_| response(200, DATA)),
        redirect("https://foreign.invalid/x"),
        Ok(response(200, b"wrong size")),
        Ok(Response {
            length: None,
            ..response(200, &[0; 64])
        }),
        Ok(Response {
            length: None,
            ..response(200, &[])
        }),
    ] {
        let tmp = Temp::new();
        let c = tmp.cache();
        fs::write(c.image.with_file_name("installer.partial"), &DATA[..4]).unwrap();
        let t = Fake::new(vec![
            rejected,
            Ok(Response {
                range: Some(format!("bytes 4-{}/{}", DATA.len() - 1, DATA.len())),
                ..response(206, &DATA[4..])
            }),
        ]);
        c.download(&t, &release(), &active, ignore).unwrap();
        assert_eq!(
            *t.calls.borrow(),
            [(release().url(true), 4), (release().url(false), 4)]
        );
        assert_eq!(fs::read(&c.image).unwrap(), DATA);
    }
}
#[test]
fn only_invalid_range_or_contamination_discards_saved_prefix() {
    for bad in [
        Ok(Response {
            range: Some("bytes 3-4/5".into()),
            ..response(206, &DATA[4..])
        }),
        Ok(Response {
            range: Some(format!("bytes 4-{}/{}", DATA.len() - 1, DATA.len())),
            ..response(206, &vec![0; DATA.len() - 4])
        }),
    ] {
        let tmp = Temp::new();
        let c = tmp.cache();
        fs::write(c.image.with_file_name("installer.partial"), &DATA[..4]).unwrap();
        let t = Fake::new(vec![bad, full()]);
        c.download(&t, &release(), &active, ignore).unwrap();
        assert_eq!(t.calls.borrow()[1], (release().url(false), 0));
    }
    let tmp = Temp::new();
    let c = tmp.cache();
    let part = c.image.with_file_name("installer.partial");
    fs::write(&part, &DATA[..4]).unwrap();
    let t = Fake::new((0..4).map(|_| Ok(response(403, &[]))).collect());
    assert_eq!(c.download(&t, &release(), &active, ignore), Err(Integrity));
    assert_eq!(fs::read(part).unwrap(), &DATA[..4]);
}
