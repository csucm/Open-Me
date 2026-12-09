//! Bounded offline verification for Core R11 final-v1 (Area A frame splitting +
//! update text bounding seam, Area C reserved-source recovery pure-state + real
//! CHANGED->updates->writer->local named-pipe wake seam, and key regressions).
use super::*;
use std::{
    fs::OpenOptions,
    io::Read,
    path::PathBuf,
    sync::atomic::AtomicUsize,
    time::Duration,
};
use windows::Win32::{
    System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE},
    UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, TranslateMessage,
        HWND_MESSAGE, MSG, WINDOW_EX_STYLE, WINDOW_STYLE,
    },
};

// ---------------------------------------------------------------------------
// Extracted verbatim seam from pinned updates.rs (d90e1702...).
// Clearly distinguished from private Shared::publish; verified verbatim against
// updates.rs on disk inside the test itself so drift is impossible.
// ---------------------------------------------------------------------------
mod extracted_updates_seam {
    use serde_json::Value;

    pub const RELEASE_NOTES_JSON_BYTES: usize = 8 * 1024;
    pub const UPDATE_MESSAGE_JSON_BYTES: usize = 2 * 1024;

    pub fn bound_update_text(value: &mut Value, json_budget: usize) {
        let Some(text) = value.as_str() else { return; };
        const ELLIPSIS: char = '…';
        let mut remaining = json_budget - 2;
        let mut prefix_end = 0;
        for (offset, ch) in text.char_indices() {
            let escaped_len = match ch {
                '"' | '\\' | '\u{0008}' | '\u{000c}' | '\n' | '\r' | '\t' => 2,
                '\u{0000}'..='\u{001f}' => 6,
                _ => ch.len_utf8(),
            };
            if escaped_len > remaining {
                let mut bounded = text[..prefix_end].to_owned();
                bounded.push(ELLIPSIS);
                *value = Value::String(bounded);
                return;
            }
            remaining -= escaped_len;
            if remaining >= ELLIPSIS.len_utf8() {
                prefix_end = offset + ch.len_utf8();
            }
        }
    }
}

fn fixture_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("open-revo-core-visual-tests")
    .join(name);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Builds a contract-valid PanelSnapshot JSON through the real production
/// wire::snapshot(&fixture_client(...)) projection, with optional ReleaseNotes
/// padding to hit exact serialized wire sizes.
fn valid_wire_snapshot(revision: u64, release_notes: Option<String>, message: Option<String>) -> Value {
    let client = crate::resident::runtime::fixture_client(
        fixture_dir("snapshot-client"),
        json!({
            "Revision": revision,
            "Initialized": true,
            "Active": true,
            "Mode": 2,
            "PanelPreferences": {
                "Theme": 1,
                "SampleSeconds": 2,
                "WakeMode": "remember",
                "MiniAutoHide": true,
                "BatteryOverride": false,
                "TrayTelemetry": false,
                "TrayContents": ""
            },
            "Osd": {
                "Enabled": true,
                "Theme": "cinema",
                "Scale": 100,
                "Position": "top-left",
                "Motion": "off"
            },
            "Display": {
                "Panel": {
                    "Width": 2560,
                    "Height": 1600,
                    "Hertz": 165,
                    "Rates": [60, 165],
                    "Device": "\\\\.\\DISPLAY1",
                    "Panel": "synthetic-panel"
                },
                "Brightness": 80
            }
        }),
    );
    client.set_fixture_update(json!({
        "CurrentVersion": "0.7.2",
        "CanInstall": false,
        "Phase": 0,
        "AvailableVersion": null,
        "Size": null,
        "Percent": null,
        "Message": message,
        "ReleaseNotes": release_notes
    }));
    wire::snapshot(&client)
}

fn standard_result_receipt(request_id: i64, message: &str) -> Value {
    json!({
        "Version": 15,
        "Kind": 4,
        "RequestId": request_id,
        "Outcome": 1,
        "Message": message,
        "ResultFacts": {
            "Settlement": 1,
            "Device": 3,
            "Persistence": { "State": 3, "Target": 1 },
            "ReadbackObserved": 80
        }
    })
}

fn desktop_result_receipt(request_id: i64, kb_name: &str) -> Value {
    json!({
        "Version": 15,
        "Kind": 4,
        "RequestId": request_id,
        "Outcome": 1,
        "Desktop": {
            "Lighting": {
                "Keyboard": {
                    "Kind": "rgb",
                    "Name": kb_name,
                    "CanSetRgb": true,
                    "CanUndoRgb": false,
                    "CommandOnly": false,
                    "ConfirmedRgb": null,
                    "MonochromeLevels": [],
                    "MonochromeReadback": null
                },
                "Zones": []
            }
        }
    })
}

fn maintenance_result_receipt(request_id: i64, report: &str) -> Value {
    json!({
        "Version": 15,
        "Kind": 4,
        "RequestId": request_id,
        "Outcome": 1,
        "Maintenance": {
            "Report": report
        }
    })
}

fn combined_byte_len(snapshot: &Value, receipt: &Value) -> usize {
    let mut frame = receipt.clone();
    frame
        .as_object_mut()
        .unwrap()
        .insert("Snapshot".into(), snapshot.clone());
    serde_json::to_vec(&frame).unwrap().len()
}

fn valid_tuning_editor_draft_json() -> Value {
    let curve: Vec<Value> = (0..8)
        .map(|i| json!({"Celsius": 35 + i * 8, "Percent": 20 + i * 10}))
        .collect();
    json!({
        "SelectedPreset": "custom_1",
        "Classic": [],
        "Declared": {
            "Pl1": 45,
            "Pl2": 65,
            "Temperature": 85,
            "CustomFans": false,
            "CpuCurve": curve,
            "GpuCurve": curve,
            "RestoreOnAc": false
        },
        "DeclaredModel": "GM7TG0M",
        "Open": true,
        "HasClassicSelection": false
    })
}

// ===========================================================================
// AREA A: Frame Splitting, Strict Codec Validation, Depth, Partial-Write
// ===========================================================================

#[test]
fn area_a_standard_kind4_exact_32768_vs_32769_split_boundary() {
    // Snapshot alone ~20KiB so Snapshot <= 32768 and compact Result <= 32768.
    let snap = valid_wire_snapshot(11, Some("S".repeat(20_000)), None);
    let snap_only_len = serde_json::to_vec(&json!({"Version": 15, "Kind": 2, "Snapshot": &snap}))
        .unwrap()
        .len();
    assert!(snap_only_len < BUSINESS_FRAME_LIMIT);

    let base_receipt = standard_result_receipt(101, "");
    let base_combined = combined_byte_len(&snap, &base_receipt);
    assert!(base_combined < BUSINESS_FRAME_LIMIT);
    let pad_for_exact = BUSINESS_FRAME_LIMIT - base_combined;

    // 1) Exact 32768 bytes -> MUST remain single combined Kind=4 frame.
    let receipt_exact = standard_result_receipt(101, &"M".repeat(pad_for_exact));
    assert_eq!(combined_byte_len(&snap, &receipt_exact), BUSINESS_FRAME_LIMIT);
    let frames_exact = prepare_state_frames(Some(10), snap.clone(), Some(receipt_exact)).unwrap();
    assert_eq!(frames_exact.len(), 1);
    assert_eq!(frames_exact[0].bytes.len(), BUSINESS_FRAME_LIMIT);
    assert_eq!(frames_exact[0].snapshot_revision, Some(11));
    assert!(vc::decode_frame(&frames_exact[0].bytes).is_ok());
    let decoded_exact: Value = serde_json::from_slice(&frames_exact[0].bytes).unwrap();
    assert_eq!(decoded_exact["Kind"], 4);
    assert!(decoded_exact.get("Snapshot").is_some());

    // 2) Exact 32769 bytes -> MUST split strictly into [Kind=2 (Snapshot), Kind=4 (compact)].
    let receipt_over = standard_result_receipt(102, &"M".repeat(pad_for_exact + 1));
    assert_eq!(
        combined_byte_len(&snap, &receipt_over),
        BUSINESS_FRAME_LIMIT + 1
    );
    let frames_split = prepare_state_frames(Some(10), snap.clone(), Some(receipt_over)).unwrap();
    assert_eq!(frames_split.len(), 2);
    assert_eq!(frames_split[0].snapshot_revision, Some(11));
    assert_eq!(frames_split[1].snapshot_revision, None);
    assert!(frames_split[0].bytes.len() <= BUSINESS_FRAME_LIMIT);
    assert!(frames_split[1].bytes.len() <= BUSINESS_FRAME_LIMIT);
    assert!(vc::decode_frame(&frames_split[0].bytes).is_ok());
    assert!(vc::decode_frame(&frames_split[1].bytes).is_ok());

    let f0: Value = serde_json::from_slice(&frames_split[0].bytes).unwrap();
    let f1: Value = serde_json::from_slice(&frames_split[1].bytes).unwrap();
    assert_eq!(f0["Kind"], 2);
    assert_eq!(f0["Snapshot"]["Revision"], 11);
    assert_eq!(f1["Kind"], 4);
    assert_eq!(f1["RequestId"], 102);
    assert_eq!(f1["Outcome"], 1);
    assert!(f1.get("Snapshot").is_none());
    assert_eq!(f1["ResultFacts"]["Settlement"], 1);
    assert_eq!(f1["ResultFacts"]["ReadbackObserved"], 80);
    trace("area_a_standard_32768_vs_32769_split_exact");
}

#[test]
fn area_a_class_1mib_and_8mib_split_boundaries() {
    let snap = valid_wire_snapshot(21, Some("N".repeat(20_000)), None);

    // --- 1 MiB class (Kind=4 with Desktop) ---
    let limit_1m = 1024 * 1024;
    let base_desk = desktop_result_receipt(201, "");
    let base_len_1m = combined_byte_len(&snap, &base_desk);
    let pad_1m = limit_1m - base_len_1m;

    let desk_exact = desktop_result_receipt(201, &"D".repeat(pad_1m));
    assert_eq!(combined_byte_len(&snap, &desk_exact), limit_1m);
    let f_1m_exact = prepare_state_frames(Some(20), snap.clone(), Some(desk_exact)).unwrap();
    assert_eq!(f_1m_exact.len(), 1);
    assert_eq!(f_1m_exact[0].bytes.len(), limit_1m);
    assert!(vc::decode_frame(&f_1m_exact[0].bytes).is_ok());

    let desk_over = desktop_result_receipt(202, &"D".repeat(pad_1m + 1));
    assert_eq!(combined_byte_len(&snap, &desk_over), limit_1m + 1);
    let f_1m_split = prepare_state_frames(Some(20), snap.clone(), Some(desk_over)).unwrap();
    assert_eq!(f_1m_split.len(), 2);
    assert!(f_1m_split[0].bytes.len() <= BUSINESS_FRAME_LIMIT);
    assert!(f_1m_split[1].bytes.len() <= limit_1m);
    assert!(vc::decode_frame(&f_1m_split[0].bytes).is_ok());
    assert!(vc::decode_frame(&f_1m_split[1].bytes).is_ok());
    let f0: Value = serde_json::from_slice(&f_1m_split[0].bytes).unwrap();
    let f1: Value = serde_json::from_slice(&f_1m_split[1].bytes).unwrap();
    assert_eq!(f0["Kind"], 2);
    assert_eq!(f1["Kind"], 4);
    assert!(f1.get("Snapshot").is_none());
    assert!(f1.get("Desktop").is_some());

    // --- 8 MiB class (Kind=4 with non-empty Maintenance.Report) ---
    let limit_8m = 8 * 1024 * 1024;
    let base_maint = maintenance_result_receipt(301, "R");
    let base_len_8m = combined_byte_len(&snap, &base_maint);
    let pad_8m = limit_8m - base_len_8m + 1;

    let maint_exact = maintenance_result_receipt(301, &"R".repeat(pad_8m));
    assert_eq!(combined_byte_len(&snap, &maint_exact), limit_8m);
    let f_8m_exact = prepare_state_frames(Some(20), snap.clone(), Some(maint_exact)).unwrap();
    assert_eq!(f_8m_exact.len(), 1);
    assert_eq!(f_8m_exact[0].bytes.len(), limit_8m);
    assert!(vc::decode_frame(&f_8m_exact[0].bytes).is_ok());

    let maint_over = maintenance_result_receipt(302, &"R".repeat(pad_8m + 1));
    assert_eq!(combined_byte_len(&snap, &maint_over), limit_8m + 1);
    let f_8m_split = prepare_state_frames(Some(20), snap.clone(), Some(maint_over)).unwrap();
    assert_eq!(f_8m_split.len(), 2);
    assert!(f_8m_split[0].bytes.len() <= BUSINESS_FRAME_LIMIT);
    assert!(f_8m_split[1].bytes.len() <= limit_8m);
    assert!(vc::decode_frame(&f_8m_split[0].bytes).is_ok());
    assert!(vc::decode_frame(&f_8m_split[1].bytes).is_ok());
    let m0: Value = serde_json::from_slice(&f_8m_split[0].bytes).unwrap();
    let m1: Value = serde_json::from_slice(&f_8m_split[1].bytes).unwrap();
    assert_eq!(m0["Kind"], 2);
    assert_eq!(m1["Kind"], 4);
    assert!(m1.get("Snapshot").is_none());
    assert!(m1["Maintenance"]["Report"].as_str().is_some_and(|s| !s.is_empty()));
    trace("area_a_1mib_and_8mib_split_boundaries");
}

#[test]
fn area_a_non_splittable_oversize_depth_and_draft_boundaries_reject_zero_writes() {
    // 1) Standalone Kind=2 > 32768 MUST fail (no split, zero writes).
    let oversized_snap = valid_wire_snapshot(31, Some("X".repeat(33_000)), None);
    assert!(prepare_state_frames(Some(30), oversized_snap.clone(), None).is_err());

    // 2) Kind=4 with already-current snapshot (current == true) > 32768 MUST fail.
    let small_snap = valid_wire_snapshot(32, None, None);
    let huge_receipt = standard_result_receipt(401, &"M".repeat(33_000));
    assert!(prepare_state_frames(Some(32), small_snap.clone(), Some(huge_receipt.clone())).is_err());

    // 3) Combined Kind=4 > 32768 where Snapshot ALONE > 32768 -> split rejects before any write.
    let ok_receipt = standard_result_receipt(402, "ok");
    assert!(prepare_state_frames(Some(30), oversized_snap, Some(ok_receipt)).is_err());

    // 4) Combined Kind=4 > 32768 where compact Result ALONE > 32768 -> split rejects before any write.
    assert!(prepare_state_frames(Some(30), small_snap.clone(), Some(huge_receipt)).is_err());

    // 5) Current snapshot & no receipt -> returns empty Vec (0 frames to write).
    let noop = prepare_state_frames(Some(32), small_snap.clone(), None).unwrap();
    assert!(noop.is_empty());

    // 6) Excess JSON nesting depth (> 12) rejected by serialize_frame / prepare_frame.
    let mut deep = json!("leaf");
    for _ in 0..14 {
        deep = json!({"n": deep});
    }
    assert!(serialize_frame(&deep).is_err());
    assert!(prepare_frame(&deep).is_err());

    // 7) Kind=1 (VisualAttached) & Kind=8 (PresentationContext) Draft size boundaries:
    //    32KiB without valid Tuning vs 1MiB with valid Tuning.
    let attached_no_tuning = json!({
        "Version": 15, "Kind": 1, "Snapshot": &small_snap,
        "Draft": {"Compact": false},
        "Wake": 1, "WakeTarget": 2,
        "Presentation": {"Contract": 2, "Role": 2, "Phase": 2, "Epoch": 1, "Lease": 1, "Target": 2},
        "Profile": "V15VisualBoundary1", "VisualContract": 1,
        "ConnectionGeneration": 1, "ProcessCreationFileTime": 1,
        "ContextSeq": 1, "QpcFrequency": 10_000_000,
        "Visual": {"Mode": 3, "RenderSequence": 1, "Endpoint": 0, "Reason": 1}
    });
    assert!(prepare_frame(&attached_no_tuning).is_ok());

    let big_snap_33k = valid_wire_snapshot(33, Some("P".repeat(33_000)), None);
    let attached_over_32k_no_tuning = json!({
        "Version": 15, "Kind": 1, "Snapshot": &big_snap_33k,
        "Draft": {"Compact": false},
        "Wake": 1, "WakeTarget": 2,
        "Presentation": {"Contract": 2, "Role": 2, "Phase": 2, "Epoch": 1, "Lease": 1, "Target": 2},
        "Profile": "V15VisualBoundary1", "VisualContract": 1,
        "ConnectionGeneration": 1, "ProcessCreationFileTime": 1,
        "ContextSeq": 1, "QpcFrequency": 10_000_000,
        "Visual": {"Mode": 3, "RenderSequence": 1, "Endpoint": 0, "Reason": 1}
    });
    assert!(prepare_frame(&attached_over_32k_no_tuning).is_err());

    let attached_over_32k_with_tuning = json!({
        "Version": 15, "Kind": 1, "Snapshot": &big_snap_33k,
        "Draft": {"Compact": false, "Tuning": valid_tuning_editor_draft_json()},
        "Wake": 1, "WakeTarget": 2,
        "Presentation": {"Contract": 2, "Role": 2, "Phase": 2, "Epoch": 1, "Lease": 1, "Target": 2},
        "Profile": "V15VisualBoundary1", "VisualContract": 1,
        "ConnectionGeneration": 1, "ProcessCreationFileTime": 1,
        "ContextSeq": 1, "QpcFrequency": 10_000_000,
        "Visual": {"Mode": 3, "RenderSequence": 1, "Endpoint": 0, "Reason": 1}
    });
    assert!(prepare_frame(&attached_over_32k_with_tuning).is_ok());

    let ctx_over_32k_no_tuning = json!({
        "Version": 15, "Kind": 8, "ConnectionGeneration": 1, "Epoch": 1, "ContextSeq": 2,
        "Snapshot": &big_snap_33k, "Draft": {"Compact": false}
    });
    assert!(prepare_frame(&ctx_over_32k_no_tuning).is_err());

    let ctx_over_32k_with_tuning = json!({
        "Version": 15, "Kind": 8, "ConnectionGeneration": 1, "Epoch": 1, "ContextSeq": 2,
        "Snapshot": &big_snap_33k,
        "Draft": {"Compact": false, "Tuning": valid_tuning_editor_draft_json()}
    });
    assert!(prepare_frame(&ctx_over_32k_with_tuning).is_ok());
    trace("area_a_non_splittable_depth_and_draft_boundaries");
}

#[test]
fn area_a_write_prepared_frames_partial_failure_semantics() {
    let snap = valid_wire_snapshot(45, Some("S".repeat(20_000)), None);
    let base = standard_result_receipt(501, "");
    let pad = (BUSINESS_FRAME_LIMIT - combined_byte_len(&snap, &base)) + 5;
    let receipt = standard_result_receipt(501, &"M".repeat(pad));
    let frames = prepare_state_frames(Some(44), snap, Some(receipt)).unwrap();
    assert_eq!(frames.len(), 2);

    // Fail on 1st frame (Kind=2) -> last_snapshot MUST stay Some(44), 2nd frame never attempted.
    let mut water_first = Some(44);
    let mut attempts_first = 0usize;
    let err1 = write_prepared_frames(&frames, &mut water_first, |_| {
        attempts_first += 1;
        Err("injected-fail-frame-0".into())
    });
    assert!(err1.is_err());
    assert_eq!(attempts_first, 1);
    assert_eq!(water_first, Some(44));

    // Fail on 2nd frame (Kind=4) -> last_snapshot MUST advance to Some(45) because frame 0 succeeded,
    // no replay, error propagates so Transport::send_state signals stop.
    let mut water_second = Some(44);
    let mut attempts_second = 0usize;
    let mut written_kinds = Vec::new();
    let err2 = write_prepared_frames(&frames, &mut water_second, |bytes| {
        attempts_second += 1;
        let v: Value = serde_json::from_slice(bytes).unwrap();
        if attempts_second == 1 {
            written_kinds.push(v["Kind"].as_i64().unwrap());
            Ok(())
        } else {
            Err("injected-fail-frame-1".into())
        }
    });
    assert!(err2.is_err());
    assert_eq!(attempts_second, 2);
    assert_eq!(written_kinds, vec![2]);
    assert_eq!(water_second, Some(45));

    // Success on both frames -> water advances to Some(45) and writes [Kind=2, Kind=4] in strict order.
    let mut water_ok = Some(44);
    let mut ok_kinds = Vec::new();
    write_prepared_frames(&frames, &mut water_ok, |bytes| {
        let v: Value = serde_json::from_slice(bytes).unwrap();
        ok_kinds.push(v["Kind"].as_i64().unwrap());
        Ok(())
    })
    .unwrap();
    assert_eq!(ok_kinds, vec![2, 4]);
    assert_eq!(water_ok, Some(45));
    trace("area_a_write_prepared_frames_partial_failure");
}

#[test]
fn area_a_updates_bound_text_extracted_seam_utf8_and_json_escape_budgets() {
    // 1) Prove the extracted seam matches pinned updates.rs verbatim (zero drift).
    let updates_src = std::fs::read_to_string(
        concat!(env!("CARGO_MANIFEST_DIR"), "/src/resident/updates.rs"),
    )
    .expect("read updates.rs");
    assert!(updates_src.contains("const RELEASE_NOTES_JSON_BYTES: usize = 8 * 1024;"));
    assert!(updates_src.contains("const UPDATE_MESSAGE_JSON_BYTES: usize = 2 * 1024;"));
    assert!(updates_src.contains("fn bound_update_text(value: &mut Value, json_budget: usize) {"));
    assert!(updates_src.contains("bound_update_text(notes, RELEASE_NOTES_JSON_BYTES);"));
    assert!(updates_src.contains("bound_update_text(message, UPDATE_MESSAGE_JSON_BYTES);"));

    for budget in [
        extracted_updates_seam::RELEASE_NOTES_JSON_BYTES,
        extracted_updates_seam::UPDATE_MESSAGE_JSON_BYTES,
    ] {
        // Exact budget ASCII: json quotes (2) + (budget - 2) ASCII bytes == budget -> untouched.
        let mut exact = Value::String("a".repeat(budget - 2));
        extracted_updates_seam::bound_update_text(&mut exact, budget);
        assert_eq!(serde_json::to_vec(&exact).unwrap().len(), budget);
        assert!(!exact.as_str().unwrap().ends_with('…'));

        // Over by 1 byte ASCII -> truncated with '…', serialized JSON bytes <= budget.
        let mut over1 = Value::String("a".repeat(budget - 1));
        extracted_updates_seam::bound_update_text(&mut over1, budget);
        let over1_bytes = serde_json::to_vec(&over1).unwrap().len();
        assert!(over1_bytes <= budget, "over1_bytes={over1_bytes} budget={budget}");
        assert!(over1.as_str().unwrap().ends_with('…'));

        // Multi-byte UTF-8: 3-byte CJK ('中') and 4-byte emoji ('🚀').
        for ch in ['中', '🚀'] {
            let mut mb = Value::String(std::iter::repeat(ch).take(budget).collect());
            extracted_updates_seam::bound_update_text(&mut mb, budget);
            let serialized = serde_json::to_vec(&mb).unwrap();
            assert!(serialized.len() <= budget);
            assert!(mb.as_str().unwrap().ends_with('…'));
        }

        // JSON 2-byte escapes: '"', '\\', '\n', '\r', '\t', '\u{0008}', '\u{000c}'.
        for ch in ['"', '\\', '\n', '\r', '\t', '\u{0008}', '\u{000c}'] {
            let mut esc = Value::String(std::iter::repeat(ch).take(budget).collect());
            extracted_updates_seam::bound_update_text(&mut esc, budget);
            let serialized = serde_json::to_vec(&esc).unwrap();
            assert!(serialized.len() <= budget, "escape {ch:?} len={} budget={budget}", serialized.len());
            assert!(esc.as_str().unwrap().ends_with('…'));
        }

        // JSON 6-byte control escapes: '\u{0001}', '\u{001f}'.
        for ch in ['\u{0001}', '\u{001f}'] {
            let mut ctrl = Value::String(std::iter::repeat(ch).take(budget).collect());
            extracted_updates_seam::bound_update_text(&mut ctrl, budget);
            let serialized = serde_json::to_vec(&ctrl).unwrap();
            assert!(serialized.len() <= budget, "ctrl {ch:?} len={} budget={budget}", serialized.len());
            assert!(ctrl.as_str().unwrap().ends_with('…'));
        }

        // Non-string values remain untouched.
        let mut null_v = Value::Null;
        extracted_updates_seam::bound_update_text(&mut null_v, budget);
        assert!(null_v.is_null());
    }

    // End-to-end budget check: max-bounded ReleaseNotes (8KiB) + Message (2KiB) inside
    // a real projected PanelSnapshot easily fits within Kind=2 32KiB strict codec limit.
    let mut notes = Value::String("中\"\\\u{0001}".repeat(4000));
    let mut msg = Value::String("🚀\n\u{001f}".repeat(2000));
    extracted_updates_seam::bound_update_text(&mut notes, extracted_updates_seam::RELEASE_NOTES_JSON_BYTES);
    extracted_updates_seam::bound_update_text(&mut msg, extracted_updates_seam::UPDATE_MESSAGE_JSON_BYTES);
    assert!(serde_json::to_vec(&notes).unwrap().len() <= extracted_updates_seam::RELEASE_NOTES_JSON_BYTES);
    assert!(serde_json::to_vec(&msg).unwrap().len() <= extracted_updates_seam::UPDATE_MESSAGE_JSON_BYTES);
    let snap = valid_wire_snapshot(
        50,
        Some(notes.as_str().unwrap().to_owned()),
        Some(msg.as_str().unwrap().to_owned()),
    );
    let kind2 = prepare_frame(&json!({"Version": 15, "Kind": 2, "Snapshot": snap})).unwrap();
    assert!(kind2.bytes.len() <= BUSINESS_FRAME_LIMIT);
    trace("area_a_updates_bound_text_extracted_seam_note_distinct_from_private_shared_publish");
}

// ===========================================================================
// AREA C: Pure-State Reserved-Source Recovery Matrix & Regression Guards
// ===========================================================================

fn pop_atomic_frames(p: &mut Presentation, pid: u32) -> Vec<Value> {
    let mut frames = Vec::new();
    while let Some(outbound) = p.pop(pid) {
        if let Outbound::Atomic(frame) = outbound {
            frames.push((*frame).clone());
        }
    }
    frames
}

fn verify_atomic_wire_valid(frame: &Value) {
    let bytes = serde_json::to_vec(frame).expect("serialize Kind=7");
    let decoded = vc::decode_frame(&bytes).expect("Kind=7 must pass strict C1 decode_frame");
    assert!(matches!(decoded, vc::WireFrame::Atomic(_)));
}

/// Sets up Active Full (pid=10) + Preparing Mini (pid=20) that has sent
/// RegisterWindow + ContentPrepared, transitioning source pid=10 to Phase::Yielding.
/// Drains both outboxes so subsequent recovery frames are isolated cleanly.
fn setup_yielding_full_to_mini(
    src_pid: u32,
    dest_pid: u32,
    target: u32,
    request_now: u64,
) -> (Presentation, i64, i64, i64) {
    let (mut p, src_gen, _) = data::setup_active_full_peer(src_pid);
    let snap = data::synthetic_snapshot(1);
    p.request(dest_pid, Role::Mini, target, request_now)
        .expect("request Mini");
    p.attach(dest_pid, snap.clone(), data::synthetic_draft(true))
        .expect("attach Mini");
    let dest_gen = p.generation(dest_pid).expect("dest gen");
    let epoch = p.view(dest_pid).expect("dest view").epoch;

    let (reg_c, reg_r) = data::make_register_control(dest_gen, 1, epoch);
    p.control(dest_pid, reg_c, reg_r, true, request_now + 10)
        .expect("register dest");
    let dest_reg_id = pop_atomic_frames(&mut p, dest_pid)
        .into_iter()
        .filter_map(|f| f["RegistrationId"].as_i64())
        .find(|&id| id > 0)
        .expect("dest registration id");

    let (prep_c, prep_r) = data::make_prepared_control(dest_gen, 2, epoch, dest_reg_id, 1, 1);
    p.control(dest_pid, prep_c, prep_r, true, request_now + 20)
        .expect("content prepared");

    assert_eq!(p.view(src_pid).unwrap().phase, Phase::Yielding);
    assert_eq!(p.view(src_pid).unwrap().epoch, epoch);
    assert_eq!(p.view(src_pid).unwrap().lease, 1);

    // Drain setup frames so recovery assertions observe only recovery output.
    while p.pop(src_pid).is_some() {}
    while p.pop(dest_pid).is_some() {}
    (p, src_gen, dest_gen, epoch)
}

#[test]
fn area_c_pure_state_timeout_recovery_draft_and_late_yield_rejection() {
    let req_now = 2_000;
    let (mut p, _src_gen, _dest_gen, epoch) = setup_yielding_full_to_mini(10, 20, 1, req_now);
    let deadline = req_now + 15_000;

    // Also verify staged draft restoration if source yielded before timeout (before result_written).
    let mut staged_draft = (*data::synthetic_draft(true)).clone();
    staged_draft.brightness = Some(77);
    p.yielded(10, epoch, 55, Arc::new(staged_draft), data::synthetic_snapshot(1))
        .expect("yielded stages draft");
    while p.pop(10).is_some() {}
    while p.pop(20).is_some() {}

    // Before deadline: expire returns false, source still Yielding.
    assert!(!p.expire(deadline - 1));
    assert_eq!(p.view(10).unwrap().phase, Phase::Yielding);

    // At deadline: expire returns true, restores source to Active + publishes Kind=7 Reason=5.
    assert!(p.expire(deadline));
    let src_view = p.view(10).unwrap();
    assert_eq!(src_view.phase, Phase::Active);
    assert_eq!(src_view.role, Role::Full);
    assert_eq!(src_view.epoch, epoch);
    assert_eq!(src_view.lease, 1);
    assert_eq!(p.active(), Some(10));
    assert!(p.accepts(10, 1));

    let src_frames = pop_atomic_frames(&mut p, 10);
    assert_eq!(src_frames.len(), 1);
    verify_atomic_wire_valid(&src_frames[0]);
    assert_eq!(src_frames[0]["Presentation"]["Phase"], 2);
    assert_eq!(src_frames[0]["Presentation"]["Lease"], 1);
    assert_eq!(src_frames[0]["Presentation"]["Epoch"], epoch);
    assert_eq!(src_frames[0]["Visual"]["Mode"], 3);
    assert_eq!(src_frames[0]["Visual"]["Reason"], 5);

    let dest_view = p.view(20).unwrap();
    assert_eq!(dest_view.phase, Phase::Retiring);
    assert_eq!(dest_view.lease, 0);
    let dest_frames = pop_atomic_frames(&mut p, 20);
    assert_eq!(dest_frames.len(), 1);
    verify_atomic_wire_valid(&dest_frames[0]);
    assert_eq!(dest_frames[0]["Presentation"]["Phase"], 5);
    assert_eq!(dest_frames[0]["Visual"]["Reason"], 5);

    // Restored draft preserves staged edits and flips compact to source's Role::Full (false).
    let restored_draft = p.take_restored_draft().expect("restored draft present");
    assert!(!restored_draft.compact);
    assert_eq!(restored_draft.brightness, Some(77));
    assert!(p.take_restored_draft().is_none());

    // Late yielded / result_committed after cancel: yielded rejected, result_committed safe no-op.
    assert!(p
        .yielded(10, epoch, 56, data::synthetic_draft(true), data::synthetic_snapshot(1))
        .is_err());
    p.result_committed(10, 55);
    assert_eq!(p.view(10).unwrap().phase, Phase::Active);
    trace("area_c_pure_timeout_recovery_draft_late_yield");
}

#[test]
fn area_c_pure_state_eof_and_remove_both_orders_plus_source_lost_and_admitting_guards() {
    // Order 1: dest eof() BEFORE remove()
    let (mut p1, _sg1, dg1, epoch1) = setup_yielding_full_to_mini(10, 20, 1, 3_000);
    p1.eof(20, dg1).expect("dest eof");
    assert_eq!(p1.view(10).unwrap().phase, Phase::Yielding);
    assert!(!p1.remove(20, 3_100));
    assert_eq!(p1.view(10).unwrap().phase, Phase::Active);
    let f1 = pop_atomic_frames(&mut p1, 10);
    assert_eq!(f1.len(), 1);
    verify_atomic_wire_valid(&f1[0]);
    assert_eq!(f1[0]["Presentation"]["Phase"], 2);
    assert_eq!(f1[0]["Visual"]["Reason"], 5);
    assert_eq!(f1[0]["Presentation"]["Epoch"], epoch1);

    // Order 2: dest remove() BEFORE eof()
    let (mut p2, _sg2, dg2, _epoch2) = setup_yielding_full_to_mini(10, 20, 1, 3_000);
    assert!(!p2.remove(20, 3_100));
    assert_eq!(p2.view(10).unwrap().phase, Phase::Active);
    let f2 = pop_atomic_frames(&mut p2, 10);
    assert_eq!(f2.len(), 1);
    verify_atomic_wire_valid(&f2[0]);
    assert_eq!(f2[0]["Presentation"]["Phase"], 2);
    assert_eq!(f2[0]["Visual"]["Reason"], 5);
    assert!(p2.eof(20, dg2).is_err());
    assert_eq!(p2.view(10).unwrap().phase, Phase::Active);

    // Source early failure (source eof -> source_lost=true, closing=true):
    // cancel MUST NOT restore dead source, while dest still retires cleanly.
    let (mut p3, sg3, _dg3, _epoch3) = setup_yielding_full_to_mini(10, 20, 1, 3_000);
    p3.eof(10, sg3).expect("source eof");
    while p3.pop(10).is_some() {}
    while p3.pop(20).is_some() {}
    assert!(!p3.expire(3_000 + 15_000));
    assert!(p3.closing(10));
    assert_eq!(pop_atomic_frames(&mut p3, 10).len(), 0);
    assert_eq!(p3.view(20).unwrap().phase, Phase::Retiring);

    // Irreversible Admitting guard: once reserve_admission enters Stage::Admitting,
    // remove(dest) and expire(deadline) MUST NOT run reserved cancel or restore source.
    let (mut p4, _sg4, _dg4, epoch4) = setup_yielding_full_to_mini(10, 20, 1, 3_000);
    p4.yielded(10, epoch4, 70, data::synthetic_draft(true), data::synthetic_snapshot(1))
        .expect("yielded");
    p4.result_committed(10, 70);
    let (_key, _arg, _rel) = p4
        .reserve_admission(data::synthetic_snapshot(1))
        .expect("reserve ok")
        .expect("admitting key");
    assert!(p4.is_admitting());
    while p4.pop(10).is_some() {}
    assert!(!p4.expire(3_000 + 15_000));
    assert_eq!(p4.view(10).unwrap().phase, Phase::Yielding);
    assert_eq!(pop_atomic_frames(&mut p4, 10).len(), 0);
    trace("area_c_eof_remove_both_orders_source_lost_admitting_guards");
}

#[test]
fn area_c_pure_state_replacement_targets_parked_full_dedup_and_outbox_full_isolation() {
    // 1) Same-destination replacement: state_seq dedup prevents double-publishing Active on source.
    let (mut p1, _sg1, _dg1, _e1) = setup_yielding_full_to_mini(10, 20, 1, 4_000);
    p1.request(20, Role::Mini, 1, 4_100)
        .expect("same-dest replacement");
    assert_eq!(p1.view(10).unwrap().phase, Phase::Active);
    assert_eq!(p1.view(20).unwrap().phase, Phase::Preparing);
    let src_f1 = pop_atomic_frames(&mut p1, 10);
    assert_eq!(src_f1.len(), 1, "state_seq dedup must emit exactly one Kind=7 for source");
    verify_atomic_wire_valid(&src_f1[0]);
    assert_eq!(src_f1[0]["Presentation"]["Phase"], 2);

    // 2) Replacement targeting source directly with Settings (target=3) and Updates (target=4):
    for target in [3u32, 4u32] {
        let (mut p, _sg, _dg, _e) = setup_yielding_full_to_mini(10, 20, 1, 4_000);
        p.request(10, Role::Full, target, 4_100)
            .expect("request active source");
        let v = p.view(10).unwrap();
        assert_eq!(v.phase, Phase::Active);
        assert_eq!(v.target, target);
        assert_eq!(p.view(20).unwrap().phase, Phase::Retiring);
        let sf = pop_atomic_frames(&mut p, 10);
        assert_eq!(sf.len(), 1, "no double publish when request targets restored source");
        verify_atomic_wire_valid(&sf[0]);
        assert_eq!(sf[0]["Presentation"]["Target"], target);
    }

    // 3) Parked Full keep-alive preserved when Mini -> Parked Full (target=3) transfer cancels.
    let (mut pm, _sgm, _dgm, em) = setup_yielding_full_to_mini(10, 20, 1, 4_000);
    pm.yielded(10, em, 80, data::synthetic_draft(true), data::synthetic_snapshot(1))
        .expect("yielded full->mini");
    pm.result_committed(10, 80);
    let (key, _, _) = pm
        .reserve_admission(data::synthetic_snapshot(1))
        .unwrap()
        .unwrap();
    pm.finish_admission(key, true, data::synthetic_snapshot(1), 4_200)
        .unwrap()
        .unwrap();
    assert_eq!(pm.active(), Some(20));
    assert_eq!(pm.view(10).unwrap().phase, Phase::Parked);
    // Request parked Full (10) with Settings (target=3) and bring Mini (20) to Yielding.
    pm.request(10, Role::Full, 3, 4_300).expect("request parked full");
    let full_gen = pm.generation(10).unwrap();
    let e_back = pm.view(10).unwrap().epoch;
    pm.context_for_epoch(10, data::synthetic_snapshot(1), data::synthetic_draft(false))
        .expect("context for epoch");
    let ctx_seq = pm.context(10).unwrap().seq;
    let (pc, pr) = data::make_prepared_control(full_gen, 3, e_back, 1, 1, ctx_seq);
    pm.control(10, pc, pr, true, 4_320).expect("full prepared");
    assert_eq!(pm.view(20).unwrap().phase, Phase::Yielding);
    while pm.pop(10).is_some() {}
    while pm.pop(20).is_some() {}
    // Cancel via request back to Mini while now < Full's keep_alive (4_200 + 15_000 = 19_200):
    pm.request(20, Role::Mini, 1, 5_000).expect("cancel back to mini");
    assert_eq!(pm.view(20).unwrap().phase, Phase::Active);
    assert_eq!(pm.view(10).unwrap().phase, Phase::Parked);

    // 4) Source outbox full (8 items): dest cleanup STILL succeeds, ONLY source marked closing=true.
    let (mut p_sf, _sgf, _dgf, _ef) = setup_yielding_full_to_mini(10, 20, 1, 5_000);
    for i in 0..8 {
        p_sf.push(10, Outbound::Other(Arc::new(json!({"pad": i}))))
            .expect("fill source outbox");
    }
    assert_eq!(p_sf.outbox_len(10), 8);
    assert!(p_sf.expire(5_000 + 15_000));
    assert!(p_sf.closing(10), "source outbox full must mark source closing");
    assert!(!p_sf.closing(20), "dest cleanup must not be blocked by source outbox");
    assert_eq!(p_sf.view(20).unwrap().phase, Phase::Retiring);
    assert_eq!(pop_atomic_frames(&mut p_sf, 20).len(), 1);

    // 5) Dest outbox full (8 items) on replacement to pid=30:
    //    cancel_reserved_replacing returns Err for dest, marks dest closing,
    //    AND publish_restored_source STILL publishes Kind=7 Active to source!
    let (mut p_df, _sgd, _dgd, _ed) = setup_yielding_full_to_mini(10, 20, 1, 5_000);
    for i in 0..8 {
        p_df.push(20, Outbound::Other(Arc::new(json!({"pad": i}))))
            .expect("fill dest outbox");
    }
    assert_eq!(p_df.outbox_len(20), 8);
    assert!(p_df.request(30, Role::Mini, 1, 5_100).is_err());
    assert!(p_df.closing(20));
    assert_eq!(p_df.view(10).unwrap().phase, Phase::Active);
    assert!(!p_df.closing(10));
    let src_df = pop_atomic_frames(&mut p_df, 10);
    assert_eq!(src_df.len(), 1, "source must still be published even when dest outbox fails");
    verify_atomic_wire_valid(&src_df[0]);
    assert_eq!(src_df[0]["Presentation"]["Phase"], 2);
    assert_eq!(src_df[0]["Visual"]["Reason"], 5);
    trace("area_c_replacement_targets_parked_full_dedup_outbox_full_isolation");
}

#[test]
fn area_c_regression_remove_before_eof_during_active_motion_keeps_surviving_peer_alive() {
    // Regression guard for the fixed preview race in panel_visual.rs (b103a0ac...):
    // Mini (20) removed before its EOF while motion between Full (10) and Mini (20) is live.
    let mut p = Presentation::default();
    let snap = Arc::new(valid_wire_snapshot(1, None, None));
    let mut motion_snap = (*snap).clone();
    motion_snap["Osd"]["Appearance"]["Motion"] = json!("normal");
    let motion_snap = Arc::new(motion_snap);

    p.stamp(data::TEST_QPC, data::TEST_FREQ).unwrap();
    p.request(10, Role::Full, 2, 1_000).unwrap();
    p.attach(10, motion_snap.clone(), data::synthetic_draft(false))
        .unwrap();
    let g10 = p.generation(10).unwrap();
    let e1 = p.view(10).unwrap().epoch;
    let (rc10, rr10) = data::make_register_control(g10, 1, e1);
    p.control(10, rc10, rr10, true, 1_010).unwrap();
    let (pc10, pr10) = data::make_prepared_control(g10, 2, e1, 1, 1, 1);
    p.control(10, pc10, pr10, true, 1_020).unwrap();
    let (k1, _, _) = p.reserve_admission(motion_snap.clone()).unwrap().unwrap();
    p.finish_admission(k1, true, motion_snap.clone(), 1_030)
        .unwrap()
        .unwrap();

    // Transfer Full(10) -> Mini(20) with Motion="normal" so BeginEdge motion starts.
    p.request(20, Role::Mini, 1, 1_100).unwrap();
    p.attach(20, motion_snap.clone(), data::synthetic_draft(true))
        .unwrap();
    let g20 = p.generation(20).unwrap();
    let e2 = p.view(20).unwrap().epoch;
    let (rc20, rr20) = data::make_register_control(g20, 1, e2);
    p.control(20, rc20, rr20, true, 1_110).unwrap();
    let reg20 = pop_atomic_frames(&mut p, 20)
        .into_iter()
        .filter_map(|f| f["RegistrationId"].as_i64())
        .find(|&id| id > 0)
        .unwrap();
    let (pc20, pr20) = data::make_prepared_control(g20, 2, e2, reg20, 1, 1);
    p.control(20, pc20, pr20, true, 1_120).unwrap();
    p.yielded(10, e2, 99, data::synthetic_draft(true), motion_snap.clone())
        .unwrap();
    p.result_committed(10, 99);
    let (k2, _, _) = p.reserve_admission(motion_snap.clone()).unwrap().unwrap();
    p.finish_admission(k2, true, motion_snap.clone(), 1_130)
        .unwrap()
        .unwrap();
    while p.pop(10).is_some() {}
    while p.pop(20).is_some() {}

    // Remove Mini (20) BEFORE eof(20) while motion is active -> must abort_motion cleanly for surviving Full (10).
    assert!(p.remove(20, 1_200));
    let full_frames = pop_atomic_frames(&mut p, 10);
    assert_eq!(full_frames.len(), 1);
    verify_atomic_wire_valid(&full_frames[0]);
    assert_eq!(full_frames[0]["Visual"]["Reason"], 8);
    assert!(!p.closing(10));
    // Subsequent eof(20) returns Err("连接不存在") without crashing or poisoning peer 10.
    assert!(p.eof(20, g20).is_err());
    assert!(!p.closing(10));
    trace("area_c_regression_remove_before_eof_active_motion");
}

// ===========================================================================
// AREA C REAL SEAM: Actual panel_visual_io::writer() + HWND_MESSAGE CHANGED
//                   + real local named pipe Transport -> wire decode_frame
// ===========================================================================

fn make_real_pipe_pair() -> (Arc<Transport>, std::fs::File, Arc<OwnedHandle>) {
    let guid = unsafe { CoCreateGuid() }.expect("CoCreateGuid");
    let pipe_name = format!("OpenRevo.Resident.Panel.{guid:?}").replace(['{', '}', '-'], "");
    let server_pipe = resident_pipe::create_local_server(&pipe_name, None)
        .expect("resident_pipe::create_local_server in standard sandbox");
    let stop = Arc::new(event(true).expect("stop event"));
    let transport = Arc::new(Transport {
        pipe: server_pipe,
        stop: stop.clone(),
        write: Mutex::new(Some(1)),
    });

    let pipe_path = format!(r"\\.\pipe\{pipe_name}");
    let t_conn = transport.clone();
    let connect_thread = thread::spawn(move || {
        let deadline = timer(5_000).expect("connect timer");
        t_conn.io(&deadline).connect().expect("pipe server connect");
    });

    let client_file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&pipe_path)
        .expect("open local named pipe client");
    connect_thread.join().expect("join server connect");
    (transport, client_file, stop)
}

fn spawn_pipe_frame_reader(mut client: std::fs::File) -> (mpsc::Receiver<Vec<u8>>, thread::JoinHandle<()>) {
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        loop {
            let mut prefix = [0u8; 4];
            if client.read_exact(&mut prefix).is_err() {
                break;
            }
            let len = u32::from_le_bytes(prefix) as usize;
            let mut body = vec![0u8; len];
            if client.read_exact(&mut body).is_err() {
                break;
            }
            if tx.send(body).is_err() {
                break;
            }
        }
    });
    (rx, handle)
}

fn self_process_handle() -> Arc<OwnedHandle> {
    let h = unsafe {
        OwnedHandle::from_raw_handle(
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                false,
                GetCurrentProcessId(),
            )
            .expect("OpenProcess self")
            .0,
        )
    };
    Arc::new(h)
}

fn make_test_launch_identity(process: &OwnedHandle, pid: u32) -> (Arc<LaunchIdentity>, bool) {
    match LaunchDesktop::capture() {
        Ok(desktop) => (
            Arc::new(LaunchIdentity::bind(desktop, process, pid).expect("LaunchIdentity::bind")),
            true,
        ),
        Err(_) => (
            Arc::new(LaunchIdentity {
                desktop: LaunchDesktop {
                    desktop: 0,
                    station_name: vec![b'T' as u16, 0],
                },
                pid,
                creation: 1,
                registered_thread: Mutex::new(None),
                registered_body: Mutex::new(None),
            }),
            false,
        ),
    }
}

fn make_real_seam_resources(
    presentation: Arc<Mutex<Presentation>>,
    client: Client,
    pid: u32,
    generation: i64,
    launch: Arc<LaunchIdentity>,
) -> Arc<PanelResources> {
    Arc::new(PanelResources {
        client,
        released: Mutex::new(false),
        presentation,
        id: pid,
        business_wake: Arc::new(event(false).expect("business_wake")),
        release_request: Mutex::new(None),
        launch,
        generation,
        cancellation: Arc::new(Cancellation::default()),
    })
}

fn make_seam_client(tag: &str) -> Client {
    crate::resident::runtime::fixture_client(
        fixture_dir(tag),
        json!({
            "Revision": 1,
            "Initialized": true,
            "Active": true,
            "Mode": 2,
            "PanelPreferences": {
                "Theme": 1,
                "SampleSeconds": 2,
                "WakeMode": "remember",
                "MiniAutoHide": true,
                "BatteryOverride": false,
                "TrayTelemetry": false,
                "TrayContents": ""
            },
            "Osd": {
                "Enabled": true,
                "Theme": "cinema",
                "Scale": 100,
                "Position": "top-left",
                "Motion": "off"
            }
        }),
    )
}

#[test]
fn area_c_real_seam_writer_expire_posts_changed_wakes_other_writer_over_local_pipe() {
    // Initialize now_ms() clock early and schedule transfer at now = 0 so
    // transfer deadline == PREPARE_TIMEOUT_MS (15_000 ms).
    let _ = now_ms();
    let (qpc, freq) = stamp().expect("real QPC stamp");

    let mut pres = Presentation::default();
    let snap = Arc::new(valid_wire_snapshot(1, None, None));
    pres.stamp(qpc, freq).expect("stamp presentation");
    pres.request(10, Role::Full, 2, 0).expect("request full");
    pres.attach(10, snap.clone(), data::synthetic_draft(false))
        .expect("attach full");
    let src_gen = pres.generation(10).unwrap();
    let e1 = pres.view(10).unwrap().epoch;

    let make_real_reg = |conn_gen: i64, seq: i64, ep: i64| {
        let ctrl = vc::VisualControl::RegisterWindowControl(vc::RegisterWindowControl {
            visual_contract: 1,
            connection_generation: conn_gen,
            control_seq: seq,
            epoch: ep,
            action: vc::VisualAction(1),
            observed_qpc: qpc,
            body: vc::RegisterWindowBody {
                window_bits: 0x1001,
                thread_id: 2001,
                process_creation_file_time: 123_456_789,
                adapter_generation: 1,
                qpc_frequency: freq,
                geometry: data::synthetic_geometry(1, 900, 600),
                motion_enabled: true,
            },
        });
        let raw: Arc<[u8]> = serde_json::to_vec(&ctrl).unwrap().into();
        (ctrl, raw)
    };
    let make_real_prep = |conn_gen: i64, seq: i64, ep: i64, reg: i64| {
        let ctrl = vc::VisualControl::ContentPreparedControl(vc::ContentPreparedControl {
            visual_contract: 1,
            connection_generation: conn_gen,
            control_seq: seq,
            epoch: ep,
            action: vc::VisualAction(3),
            observed_qpc: qpc,
            body: vc::ContentPreparedBody {
                registration_id: reg,
                geometry_seq: 1,
                context_seq: 1,
                motion_enabled: true,
            },
        });
        let raw: Arc<[u8]> = serde_json::to_vec(&ctrl).unwrap().into();
        (ctrl, raw)
    };

    let (rc10, rr10) = make_real_reg(src_gen, 1, e1);
    pres.control(10, rc10, rr10, true, 1).unwrap();
    let (pc10, pr10) = make_real_prep(src_gen, 2, e1, 1);
    pres.control(10, pc10, pr10, true, 2).unwrap();
    let (k1, _, _) = pres.reserve_admission(snap.clone()).unwrap().unwrap();
    pres.finish_admission(k1, true, snap.clone(), 3).unwrap().unwrap();

    // Start reserved transfer Full(10) -> Mini(20) with request now = 0 -> deadline = 15_000 ms.
    pres.request(20, Role::Mini, 1, 0).expect("request mini");
    pres.attach(20, snap.clone(), data::synthetic_draft(true))
        .expect("attach mini");
    let dest_gen = pres.generation(20).unwrap();
    let e2 = pres.view(20).unwrap().epoch;
    let (rc20, rr20) = make_real_reg(dest_gen, 1, e2);
    pres.control(20, rc20, rr20, true, 5).unwrap();
    let reg20 = pop_atomic_frames(&mut pres, 20)
        .into_iter()
        .filter_map(|f| f["RegistrationId"].as_i64())
        .find(|&id| id > 0)
        .unwrap();
    let (pc20, pr20) = make_real_prep(dest_gen, 2, e2, reg20);
    pres.control(20, pc20, pr20, true, 10).unwrap();
    assert_eq!(pres.view(10).unwrap().phase, Phase::Yielding);
    while pres.pop(10).is_some() {}
    while pres.pop(20).is_some() {}

    let presentation = Arc::new(Mutex::new(pres));

    // Real local named pipes for source (10) and destination (20) writers.
    let (src_transport, src_client_pipe, src_stop) = make_real_pipe_pair();
    let (dest_transport, dest_client_pipe, dest_stop) = make_real_pipe_pair();
    let (src_rx, src_reader_thread) = spawn_pipe_frame_reader(src_client_pipe);
    let (dest_rx, dest_reader_thread) = spawn_pipe_frame_reader(dest_client_pipe);

    let src_updates = Arc::new(event(false).expect("src_updates"));
    let dest_updates = Arc::new(event(false).expect("dest_updates"));

    // Real Win32 HWND_MESSAGE window receiving PostMessageW(window, CHANGED, 0, 0)
    // from panel_visual_io::writer() line 893 and waking src_updates (mirroring
    // window.rs:327 -> Controller::changed -> signal_snapshot).
    const PUMP_STOP: u32 = 0x8099;
    let changed_received = Arc::new(AtomicUsize::new(0));
    let (hwnd_tx, hwnd_rx) = mpsc::channel::<isize>();
    let changed_counter = changed_received.clone();
    let src_updates_from_changed = src_updates.clone();
    let pump_thread = thread::spawn(move || {
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                windows::core::w!("STATIC"),
                windows::core::w!(""),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                None,
                None,
                None,
            )
        }
        .expect("create real HWND_MESSAGE");
        hwnd_tx.send(hwnd.0 as isize).unwrap();
        let mut msg = MSG::default();
        while unsafe { GetMessageW(&mut msg, hwnd, 0, 0) }.0 > 0 {
            if msg.message == CHANGED {
                changed_counter.fetch_add(1, Ordering::AcqRel);
                signal(&src_updates_from_changed);
            } else if msg.message == PUMP_STOP {
                break;
            } else {
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    });
    let window = hwnd_rx.recv_timeout(Duration::from_secs(5)).expect("hwnd ready");

    let proc_h = self_process_handle();
    let (src_launch, desktop_captured) = make_test_launch_identity(&proc_h, 10);
    let (dest_launch, _) = make_test_launch_identity(&proc_h, 20);
    let src_res = make_real_seam_resources(
        presentation.clone(),
        make_seam_client("seam-src"),
        10,
        src_gen,
        src_launch,
    );
    let dest_res = make_real_seam_resources(
        presentation.clone(),
        make_seam_client("seam-dest"),
        20,
        dest_gen,
        dest_launch,
    );

    let src_wake = Arc::new(PanelWake::new(2).ok().expect("PanelWake::new(2)"));
    src_wake
        .mark_delivered(src_wake.snapshot().sequence)
        .ok()
        .expect("src_wake.mark_delivered");
    let dest_wake = Arc::new(PanelWake::new(1).ok().expect("PanelWake::new(1)"));
    dest_wake
        .mark_delivered(dest_wake.snapshot().sequence)
        .ok()
        .expect("dest_wake.mark_delivered");

    // Start BOTH real panel_visual_io::writer() threads. Neither has updates signaled yet.
    let t_src_args = (
        src_transport.clone(),
        src_res.clone(),
        Arc::new(Mutex::new(None)),
        src_updates.clone(),
        src_wake,
        Arc::new(Mutex::new(Vec::new())),
        proc_h.clone(),
        Arc::new(BusinessAdmission::default()),
    );
    let src_writer_thread = thread::spawn(move || {
        writer(
            t_src_args.0,
            t_src_args.1,
            t_src_args.2,
            t_src_args.3,
            t_src_args.4,
            t_src_args.5,
            t_src_args.6,
            t_src_args.7,
            src_gen,
            window,
        );
    });

    let t_dest_args = (
        dest_transport.clone(),
        dest_res.clone(),
        Arc::new(Mutex::new(None)),
        dest_updates.clone(),
        dest_wake,
        Arc::new(Mutex::new(Vec::new())),
        proc_h,
        Arc::new(BusinessAdmission::default()),
    );
    let dest_writer_thread = thread::spawn(move || {
        writer(
            t_dest_args.0,
            t_dest_args.1,
            t_dest_args.2,
            t_dest_args.3,
            t_dest_args.4,
            t_dest_args.5,
            t_dest_args.6,
            t_dest_args.7,
            dest_gen,
            window,
        );
    });

    // Wait until now_ms() passes the 15_000 ms PREPARE_TIMEOUT_MS deadline.
    // Confirm src_writer has NOT prematurely written anything while parked.
    while now_ms() < 15_050 {
        assert!(src_rx.try_recv().is_err(), "src_writer must remain parked before CHANGED");
        thread::sleep(Duration::from_millis(25));
    }

    // Wake ONLY dest_writer via dest_updates (NEVER manually signal src_updates!).
    signal(&dest_updates);

    // 1) dest_writer expires transfer, writes Kind=7 Retiring to dest pipe, posts CHANGED, and exits.
    let dest_wire = dest_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("dest_writer must write Kind=7 Retiring onto dest local pipe");
    assert!(matches!(vc::decode_frame(&dest_wire), Ok(vc::WireFrame::Atomic(_))));
    let dest_json: Value = serde_json::from_slice(&dest_wire).unwrap();
    assert_eq!(dest_json["Kind"], 7);
    assert_eq!(dest_json["Presentation"]["Phase"], 5);
    assert_eq!(dest_json["Visual"]["Reason"], 5);

    // 2) CHANGED posted to real HWND_MESSAGE woke src_writer -> wrote Kind=7 Active to src pipe!
    let src_wire = src_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("src_writer must wake via CHANGED->updates and write Kind=7 Active onto src pipe");
    assert!(changed_received.load(Ordering::Acquire) >= 1);
    assert!(matches!(vc::decode_frame(&src_wire), Ok(vc::WireFrame::Atomic(_))));
    let src_json: Value = serde_json::from_slice(&src_wire).unwrap();
    assert_eq!(src_json["Kind"], 7);
    assert_eq!(src_json["Presentation"]["Role"], 2);
    assert_eq!(src_json["Presentation"]["Phase"], 2);
    assert_eq!(src_json["Presentation"]["Lease"], 1);
    assert_eq!(src_json["Presentation"]["Epoch"], e2);
    assert_eq!(src_json["Visual"]["Mode"], 3);
    assert_eq!(src_json["Visual"]["Reason"], 5);

    // Clean bounded teardown of all threads & handles.
    signal(&src_stop);
    signal(&dest_stop);
    notify(window, PUMP_STOP, 0);
    dest_writer_thread.join().expect("join dest_writer");
    src_writer_thread.join().expect("join src_writer");
    drop(src_transport);
    drop(dest_transport);
    src_reader_thread.join().expect("join src pipe reader");
    dest_reader_thread.join().expect("join dest pipe reader");
    pump_thread.join().expect("join HWND_MESSAGE pump");
    println!(
        "TRACE:{{\"oracle\":\"area_c_real_seam_writer_expire_changed_pipe\",\"passed\":true,\"changedMessages\":{},\"launchDesktopCaptured\":{}}}",
        changed_received.load(Ordering::Acquire),
        desktop_captured
    );
}
