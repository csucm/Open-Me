//! Synthetic snapshots, drafts, visual controls, and active-peer fixture setup
//! for Core B4 Stage 1 pure delta verification.
//! Uses real production Presentation and contract structs only; no replacement
//! Runtime/Client/Command/Receipt/window types.

use crate::{
    resident::panel_presentation::{Phase, Presentation, Role},
    transport_contract as contract,
    visual_contract as vc,
};
use serde_json::{json, Value};
use std::sync::Arc;

pub const TEST_QPC: i64 = 1_000_000;
pub const TEST_FREQ: i64 = 10_000_000;
pub const TEST_NOW_MS: u64 = 1_000;

pub fn synthetic_snapshot(revision: u64) -> Arc<Value> {
    Arc::new(json!({
        "Revision": revision,
        "Theme": "dark",
        "Preferences": { "Theme": "dark" },
        "Layouts": { "Mini": "default" },
        "Ready": true,
        "Active": true,
        "Display": {
            "Active": true,
            "Width": 2560,
            "Height": 1600,
            "Device": "\\\\.\\DISPLAY1",
            "Panel": "synthetic-panel"
        },
        "Osd": {
            "Appearance": {
                "Motion": "off",
                "Theme": "dark",
                "Scale": 100,
                "Position": "bottom"
            }
        }
    }))
}

pub fn synthetic_draft(compact: bool) -> Arc<contract::PanelDraft> {
    Arc::new(contract::PanelDraft {
        compact,
        battery_limit: None,
        keyboard: None,
        zones: None,
        color: None,
        brightness: None,
        refresh: None,
        monochrome: None,
        icc: None,
        power_plan: None,
        overview_draft: None,
        mini_draft: None,
        replace_mini_layout: false,
        tuning: None,
        view: None,
    })
}

pub fn synthetic_geometry(geometry_seq: i64, width: i32, height: i32) -> vc::Geometry {
    let rect = vc::Rect {
        x: 0,
        y: 0,
        width,
        height,
    };
    vc::Geometry {
        geometry_seq,
        outer: rect.clone(),
        content: rect,
        dpi: 96,
        zoom: false,
        iconic: false,
        visible: true,
    }
}

pub fn make_register_control(generation: i64, control_seq: i64, epoch: i64) -> (vc::VisualControl, Arc<[u8]>) {
    let ctrl = vc::VisualControl::RegisterWindowControl(vc::RegisterWindowControl {
        visual_contract: 1,
        connection_generation: generation,
        control_seq,
        epoch,
        action: vc::VisualAction(1),
        observed_qpc: TEST_QPC,
        body: vc::RegisterWindowBody {
            window_bits: 0x1001,
            thread_id: 2001,
            process_creation_file_time: 123_456_789,
            adapter_generation: 1,
            qpc_frequency: TEST_FREQ,
            geometry: synthetic_geometry(1, 900, 600),
            motion_enabled: true,
        },
    });
    let raw: Arc<[u8]> = serde_json::to_vec(&ctrl).expect("serialize RegisterWindowControl").into();
    (ctrl, raw)
}

pub fn make_geometry_control(
    generation: i64,
    control_seq: i64,
    epoch: i64,
    registration_id: i64,
    geometry_seq: i64,
    width: i32,
) -> (vc::VisualControl, Arc<[u8]>) {
    let ctrl = vc::VisualControl::GeometryControl(vc::GeometryControl {
        visual_contract: 1,
        connection_generation: generation,
        control_seq,
        epoch,
        action: vc::VisualAction(2),
        observed_qpc: TEST_QPC,
        body: vc::GeometryBody {
            registration_id,
            geometry: synthetic_geometry(geometry_seq, width, 600),
            motion_enabled: true,
        },
    });
    let raw: Arc<[u8]> = serde_json::to_vec(&ctrl).expect("serialize GeometryControl").into();
    (ctrl, raw)
}

pub fn make_prepared_control(
    generation: i64,
    control_seq: i64,
    epoch: i64,
    registration_id: i64,
    geometry_seq: i64,
    context_seq: i64,
) -> (vc::VisualControl, Arc<[u8]>) {
    let ctrl = vc::VisualControl::ContentPreparedControl(vc::ContentPreparedControl {
        visual_contract: 1,
        connection_generation: generation,
        control_seq,
        epoch,
        action: vc::VisualAction(3),
        observed_qpc: TEST_QPC,
        body: vc::ContentPreparedBody {
            registration_id,
            geometry_seq,
            context_seq,
            motion_enabled: true,
        },
    });
    let raw: Arc<[u8]> = serde_json::to_vec(&ctrl).expect("serialize ContentPreparedControl").into();
    (ctrl, raw)
}

/// Brings one synthetic Full peer (pid, generation=1, epoch=1, registration_id=1)
/// into Phase::Active with no in-flight transfer and a drained outbox.
pub fn setup_active_full_peer(pid: u32) -> (Presentation, i64, i64) {
    let mut p = Presentation::default();
    let snap = synthetic_snapshot(1);
    let draft = synthetic_draft(false);

    p.stamp(TEST_QPC, TEST_FREQ).expect("stamp valid QPC");
    p.request(pid, Role::Full, 2, TEST_NOW_MS).expect("initial request");
    p.attach(pid, snap.clone(), draft).expect("attach peer");

    let generation = p.generation(pid).expect("peer generation");
    let epoch = p.view(pid).expect("peer view").epoch;

    let (reg_ctrl, reg_raw) = make_register_control(generation, 1, epoch);
    p.control(pid, reg_ctrl, reg_raw, true, TEST_NOW_MS + 10)
        .expect("register window");

    let (prep_ctrl, prep_raw) = make_prepared_control(generation, 2, epoch, 1, 1, 1);
    p.control(pid, prep_ctrl, prep_raw, true, TEST_NOW_MS + 20)
        .expect("content prepared");

    let (key, _arg, _needs_release) = p
        .reserve_admission(snap.clone())
        .expect("reserve admission ok")
        .expect("admission key present");
    p.finish_admission(key, true, snap, TEST_NOW_MS + 30)
        .expect("finish admission ok")
        .expect("admitted draft");

    let view = p.view(pid).expect("active view");
    assert_eq!(p.active(), Some(pid));
    assert_eq!(view.phase, Phase::Active);
    assert!(view.lease > 0);
    assert!(!p.is_admitting());

    while p.pop(pid).is_some() {}
    assert_eq!(p.outbox_len(pid), 0);

    (p, generation, epoch)
}
