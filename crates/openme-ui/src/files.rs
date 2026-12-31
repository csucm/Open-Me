//! The continuation is never constructed until the user commits a file choice.
use openme_protocol::Checked;
use std::{
    future::Future,
    path::{Path, PathBuf},
};
#[derive(Clone, Copy)]
pub enum Kind {
    Report,
    Import,
    Export,
    Icc,
}
pub trait Picker {
    fn pick(&mut self, kind: Kind) -> Checked<Option<PathBuf>>;
}
fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}
pub async fn selected<T, F: Future<Output = Checked<T>>>(
    picker: &mut impl Picker,
    kind: Kind,
    work: impl FnOnce(PathBuf) -> F,
) -> Checked<Option<T>> {
    let Some(path) = picker.pick(kind)? else {
        return Ok(None);
    };
    if !matches!(
        (kind, extension(&path).as_str()),
        (Kind::Report, "json" | "txt" | "md" | "jsonl")
            | (Kind::Import | Kind::Export, "json")
            | (Kind::Icc, "icc" | "icm")
    ) {
        return Err("文件扩展名不匹配");
    }
    work(path).await.map(Some)
}
// Both report encoders emit one validated, compact JSON record per LF.
// Frame those records without reinterpreting numbers, strings or field order.
fn format_report(ext: &str, rows: Vec<u8>) -> Checked<Vec<u8>> {
    use openme_protocol::diagnostics::REPORT_LIMIT;
    let (prefix, suffix): (&[u8], &[u8]) = match ext {
        "txt" | "jsonl" => return Ok(rows),
        "json" => (b"[\n", b"\n]\n"),
        "md" => (b"```json\n[\n", b"\n]\n```\n"),
        _ => return Err("文件扩展名不匹配"),
    };
    let records = rows.strip_suffix(b"\n").ok_or("诊断报告不完整")?;
    let mut out = Vec::with_capacity(rows.len() + prefix.len() + suffix.len());
    out.extend_from_slice(prefix);
    for (index, row) in records.split(|&b| b == b'\n').enumerate() {
        if row.is_empty() {
            return Err("诊断报告不完整");
        }
        if index != 0 {
            out.extend_from_slice(b",\n");
        }
        out.extend_from_slice(row);
    }
    out.extend_from_slice(suffix);
    if out.len() > REPORT_LIMIT {
        return Err("报告超过大小限制，请缩小导出范围或选择纯文本");
    }
    Ok(out)
}
pub async fn export_report<W: FnOnce(&[u8]) -> Checked<()>>(
    picker: &mut impl Picker,
    live_scope: Option<bool>,
    mut pull: impl AsyncFnMut(u32) -> Checked<openme_protocol::PagePayload>,
    prepare: impl FnOnce(PathBuf) -> Checked<W>,
) -> Checked<Option<()>> {
    selected(picker, Kind::Report, |path| async move {
        let ext = extension(&path);
        let save = prepare(path)?;
        let rows = if let Some(full) = live_scope {
            openme_protocol::diagnostics::SupportReport::jsonl(pull(0).await?, full)
                .map_err(|_| "报告内容或范围不符，未保存")?
        } else {
            let mut report = openme_protocol::Report::default();
            for part in 0..3 {
                if !report.push(part, pull(part).await?)? {
                    break;
                }
            }
            report.finish()?
        };
        save(&format_report(&ext, rows)?)
    })
    .await
}
pub use openme_protocol::{validate_icc as profile, ColorFile, COLOR_PRESET_LIMIT, ICC_LIMIT};
#[cfg(test)]
mod tests {
    use super::*;
    use std::task::{Context, Poll, Waker};
    struct Dialog(Option<&'static str>);
    impl Picker for Dialog {
        fn pick(&mut self, _: Kind) -> Checked<Option<PathBuf>> {
            Ok(self.0.map(PathBuf::from))
        }
    }
    fn ready<F: Future>(f: F) -> F::Output {
        let Poll::Ready(v) = std::pin::pin!(f)
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        else {
            panic!()
        };
        v
    }
    #[test]
    fn cancellation_never_enters_report_or_file_work() {
        let mut counts = [0; 3];
        for kind in [Kind::Report, Kind::Import, Kind::Export, Kind::Icc] {
            let v = ready(selected(&mut Dialog(None), kind, |_| async {
                counts[0] += 1;
                counts[1] += 1;
                counts[2] += 1;
                Ok(())
            }))
            .unwrap();
            assert!(v.is_none());
        }
        assert_eq!(counts, [0; 3]);
        assert!(ready(selected(
            &mut Dialog(Some("x.json.exe")),
            Kind::Report,
            |_| async { Ok(()) }
        ))
        .is_err());
        assert_eq!(
            ready(selected(
                &mut Dialog(Some("x.JSONL")),
                Kind::Report,
                |p| async move { Ok(p) }
            ))
            .unwrap(),
            Some("x.JSONL".into())
        );
    }
    #[test]
    fn q65_live_cancel_and_invalid_response_leave_destination_untouched() {
        for choice in [
            None,
            Some("feedback.json"),
            Some("feedback.txt"),
            Some("feedback.md"),
            Some("feedback.jsonl"),
        ] {
            let mut reads = 0;
            let mut prepared = 0;
            let mut writes = 0;
            let result = ready(export_report(
                &mut Dialog(choice),
                Some(true),
                async |part| {
                    assert_eq!(part, 0);
                    reads += 1;
                    Ok(openme_protocol::PagePayload::Diagnostics {
                        text: "{\"path\":\"private\"}".into(),
                        more: false,
                    })
                },
                |_| {
                    prepared += 1;
                    Ok(|_: &[u8]| {
                        writes += 1;
                        Ok(())
                    })
                },
            ));
            if choice.is_none() {
                assert_eq!(result, Ok(None));
                assert_eq!((prepared, reads, writes), (0, 0, 0));
            } else {
                assert!(result.is_err());
                assert_eq!((prepared, reads, writes), (1, 1, 0));
            }
        }
    }
    #[test]
    fn report_formats_preserve_validated_live_records_in_order() {
        use openme_protocol::{
            diagnostics::{Summary, SupportReport},
            OperationLease, SessionGeneration,
        };
        let host = openme_core_domain::SimHost::isolated(
            0,
            OperationLease {
                generation: SessionGeneration(1),
                serial: 1,
            },
        )
        .unwrap();
        for full in [false, true] {
            let mut summary = Summary::capture("0123456789abcdef0123456789abcdef", host.current());
            summary.full = full;
            let report = SupportReport {
                summary,
                machine: Default::default(),
                audit: vec![],
                debug: vec![],
                dropped: if full { u64::MAX } else { 0 },
            };
            let rows = SupportReport::jsonl(report.page().unwrap(), full).unwrap();
            let expected: Vec<serde_json::Value> = std::str::from_utf8(&rows)
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            for name in ["OpenMe-report.json", "x.TXT", "x.Md", "x.JSONL"] {
                let mut saved = Vec::new();
                let result = ready(export_report(
                    &mut Dialog(Some(name)),
                    Some(full),
                    async |part| {
                        assert_eq!(part, 0);
                        report.page()
                    },
                    |path| {
                        assert_eq!(path, Path::new(name));
                        Ok(|bytes: &[u8]| {
                            saved.extend_from_slice(bytes);
                            Ok(())
                        })
                    },
                ));
                assert_eq!(result, Ok(Some(())));
                let json = match name {
                    "x.TXT" | "x.JSONL" => {
                        assert_eq!(saved, rows);
                        continue;
                    }
                    "x.Md" => saved
                        .strip_prefix(b"```json\n")
                        .unwrap()
                        .strip_suffix(b"```\n")
                        .unwrap(),
                    _ => saved.as_slice(),
                };
                assert_eq!(
                    serde_json::from_slice::<Vec<serde_json::Value>>(json).unwrap(),
                    expected
                );
            }
        }
    }
    #[test]
    fn report_wrappers_respect_size_limit_and_other_pickers_keep_their_types() {
        use openme_protocol::diagnostics::REPORT_LIMIT;
        let rows = format!("{{\"s\":\"{}\"}}\n", "x".repeat(REPORT_LIMIT - 9)).into_bytes();
        assert_eq!(rows.len(), REPORT_LIMIT);
        for ext in ["json", "md"] {
            assert!(format_report(ext, rows.clone()).is_err());
        }
        for kind in [Kind::Import, Kind::Export, Kind::Icc] {
            for path in ["x.md", "x.txt", "x.jsonl"] {
                assert!(ready(selected::<(), _>(&mut Dialog(Some(path)), kind, |_| async {
                    panic!("unexpected file access");
                }))
                .is_err());
            }
        }
    }
    #[test]
    fn actual_export_gate_never_pulls_or_writes_on_cancel() {
        use openme_protocol::{PagePayload, FRONTEND_CONTRACT};
        for choice in [None, Some("report.jsonl")] {
            let mut requests = vec![];
            let mut reads = 0;
            let mut writes = 0;
            let result=ready(export_report(&mut Dialog(choice),None,async |part|{
     requests.push(part);reads+=1;
     let text=match part{0=>format!("{{\"Contract\":{{\"version\":{FRONTEND_CONTRACT},\"isolated\":true}}}}\n"),
     1=>"{\"Layout\":{\"cards\":2,\"shortcuts\":4}}\n".into(),
     _=>"{\"Power\":{\"plans\":1}}\n".into()};
     Ok(PagePayload::Diagnostics{text,more:part<2})
    },|p|{assert_eq!(p,std::path::Path::new("report.jsonl"));Ok(|b:&[u8]|{writes+=1;assert_eq!(b.iter().filter(|&&v|v==10).count(),3);Ok(())})})).unwrap();
            if choice.is_none() {
                assert!(result.is_none());
                assert!(requests.is_empty());
                assert_eq!((reads, writes), (0, 0))
            } else {
                assert_eq!(requests, [0, 1, 2]);
                assert_eq!((reads, writes), (3, 1))
            }
        }
    }
    #[test]
    fn icc_bounded_display_header_and_table() {
        let mut v = [0; 152];
        v[3] = 152;
        v[8] = 4;
        v[12..24].copy_from_slice(b"mntrRGB XYZ ");
        v[36..40].copy_from_slice(b"acsp");
        v[131] = 1;
        v[139] = 144;
        v[143] = 8;
        assert_eq!(profile(&v), Ok(4));
        for i in [3, 8, 12, 20, 36, 131, 139, 143] {
            let mut b = v;
            b[i] ^= 1;
            assert!(profile(&b).is_err())
        }
        assert!(profile(&v[..128]).is_err());
        assert!(profile(&vec![0; ICC_LIMIT + 1]).is_err());
    }
}
