// Included only from the two Store test modules. No common production decoder.
use openme_core_domain::Settings;
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug)]
pub enum Expected {
    Loaded { mode: usize, minimum: u64 },
    Future(u64),
    Quarantine,
    Oversize,
}

pub fn check(
    candidate: bool,
    hash: impl FnOnce(&[u8]) -> String,
    mut visit: impl FnMut(&str, &[u8], Expected),
) {
    use Expected::*;
    let mut joined = Vec::new();
    let mut count = 0;
    let mut add = |label: &str, bytes: Vec<u8>, expected| {
        joined.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        joined.extend_from_slice(&bytes);
        if let Expected::Loaded { minimum, .. } = expected {
            assert!(matches!(minimum, 1 | 2 | 4..=10));
        }
        count += 1;
        visit(label, &bytes, expected);
    };
    let defaults = Settings::default();
    let base = json!({"Settings": defaults, "Version": 1});
    let options = json!(defaults.options);
    let legacy = json!({"startup":true,"full":false,"automatic":false});
    let loaded = |minimum| Loaded { mode: 1, minimum };
    let bytes = |v: &Value| serde_json::to_vec(v).unwrap();
    let mut document = |label: &str, version: u64, fields: Value, expected| {
        let mut doc = base.clone();
        doc["Version"] = json!(version);
        doc["Settings"]
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        add(label, bytes(&doc), expected);
    };
    let old_mode = |minimum| Loaded {
        mode: if candidate { 1 } else { 3 },
        minimum,
    };
    document("v1", 1, json!({}), loaded(1));
    document("v1-old-mode", 1, json!({"Mode":3}), old_mode(1));
    document("v1-mini-saved", 1, json!({"MiniSaved":true}), Quarantine);
    document("v2", 2, json!({"MiniSaved":true}), loaded(2));
    document("v2-no-mini", 2, json!({}), Quarantine);
    document("v3", 3, json!({"Options":legacy}), loaded(5));
    document("v3-missing-options", 3, json!({}), Quarantine);
    let mut plugins = json!(defaults.plugins);
    plugins["access"][0]["enabled"] = json!(true);
    document("v4", 4, json!({"Plugins":plugins}), loaded(4));
    document("v4-old-options", 4, json!({"Options":legacy}), loaded(5));
    document("v4-new-options", 4, json!({"Options":options}), Quarantine);
    document("v5", 5, json!({"Options":options}), loaded(1));
    let mut startup = options.clone();
    startup["startup"] = json!(true);
    document(
        "v5-old-mode",
        5,
        json!({"Options":startup,"Mode":3}),
        old_mode(5),
    );
    document("v5-legacy", 5, json!({"Options":legacy}), Quarantine);
    document("v5-no-options", 5, json!({}), Quarantine);
    document(
        "v5-custom",
        5,
        json!({"Options":options,"Custom":defaults.custom}),
        Quarantine,
    );
    let custom = json!({"choice":"Missing","applied":null});
    document("v6", 6, json!({"Custom":custom}), loaded(6));
    document("v6-empty", 6, json!({"Custom":defaults.custom}), Quarantine);
    document(
        "v6-no-applied",
        6,
        json!({"Mode":3,"Custom":custom}),
        Quarantine,
    );
    document(
        "v6-applied",
        6,
        json!({"Mode":3,"Custom":{"choice":{"Selected":defaults.book.active},"applied":defaults.book.current()}}),
        Loaded {
            mode: 3,
            minimum: 6,
        },
    );
    let mut resident = options.clone();
    resident["resident"] = json!(defaults.options.resident);
    document(
        "v6-resident-present",
        6,
        json!({"Custom":custom,"Options":resident}),
        Quarantine,
    );
    resident["resident"]["live"] = json!(true);
    document("v7", 7, json!({"Options":resident}), loaded(7));
    document("v7-no-options", 7, json!({}), loaded(1));
    document("v7-no-applied", 7, json!({"Mode":3}), Quarantine);
    let mut panel = options.clone();
    panel["panel"] = json!(defaults.options.panel);
    document("v7-panel-present", 7, json!({"Options":panel}), Quarantine);
    document("v8-no-panel", 8, json!({"Options":options}), Quarantine);
    document("v8-default-panel", 8, json!({"Options":panel}), loaded(1));
    panel["panel"]["motion"] = json!(2);
    document("v8", 8, json!({"Options":panel}), loaded(8));
    document(
        "v8-no-applied",
        8,
        json!({"Mode":3,"Options":panel}),
        Quarantine,
    );
    document("v9-no-period", 9, json!({"Options":panel}), Quarantine);
    for ms in [500, 1000, 2000, 5000, 0, 501] {
        panel["panel"]["sample_ms"] = json!(ms);
        let valid = match ms {
            1000 => loaded(8),
            500 | 2000 | 5000 => loaded(9),
            _ => Quarantine,
        };
        document(&format!("v9-{ms}"), 9, json!({"Options":panel}), valid);
        document(
            &format!("v8-smuggled-{ms}"),
            8,
            json!({"Options":panel}),
            Quarantine,
        );
    }
    panel["panel"]["sample_ms"] = json!(500);
    document("v10-empty", 10, json!({"Options":panel}), Quarantine);
    panel["panel"]["remember_mini_position"] = json!(false);
    document("v9-smuggled-off", 9, json!({"Options":panel}), Quarantine);
    panel["panel"]["remember_mini_position"] = json!(true);
    document("v10-on", 10, json!({"Options":panel}), loaded(10));
    panel["panel"]
        .as_object_mut()
        .unwrap()
        .remove("remember_mini_position");
    panel["panel"]["mini_position"] = Value::Null;
    document("v9-smuggled-null", 9, json!({"Options":panel}), Quarantine);
    panel["panel"]["mini_position"] = json!({"device":r"\\.\DISPLAY2","x":0,"y":10000});
    document("v10-off-retained", 10, json!({"Options":panel}), loaded(10));
    panel["panel"]["remember_mini_position"] = json!(true);
    document("v10-saved", 10, json!({"Options":panel}), loaded(10));
    for (field, value) in [
        ("x", json!(10001)),
        ("device", json!("")),
        ("device", json!("a".repeat(33))),
        ("device", json!("a\nb")),
    ] {
        let mut bad = panel.clone();
        bad["panel"]["mini_position"][field] = value;
        document(
            "v10-invalid-position",
            10,
            json!({"Options":bad}),
            Quarantine,
        );
    }
    panel["panel"].as_object_mut().unwrap().remove("sample_ms");
    document(
        "v10-implicit-period",
        10,
        json!({"Options":panel}),
        if candidate { Quarantine } else { loaded(10) },
    );
    let future = br#"{"Version":11}"#;
    add("future", future.to_vec(), Future(11));
    add(
        "future-mini",
        br#"{"Version":1,"Settings":{"Mini":{"Version":2}}}"#.to_vec(),
        Future(2),
    );
    let bom = |data: &[u8]| [b"\xef\xbb\xbf".as_slice(), data].concat();
    add(
        "bom-valid",
        bom(&bytes(&base)),
        if candidate { loaded(1) } else { Quarantine },
    );
    add("bom-future", bom(future), Quarantine);
    add(
        "duplicate-version",
        br#"{"Version":1,"Version":1}"#.to_vec(),
        Quarantine,
    );
    let duplicate =
        String::from_utf8(bytes(&base))
            .unwrap()
            .replacen("\"Mode\":1", "\"Mode\":1,\"Mode\":1", 1);
    assert_eq!(duplicate.matches("\"Mode\"").count(), 2);
    add("duplicate-mode", duplicate.into_bytes(), Quarantine);
    // A future Mini distinguishes strict depth rejection from invalid Settings.
    for depth in [32, 33] {
        let mut extra = json!(0);
        for _ in 1..depth {
            extra = json!([extra]);
        }
        let raw = bytes(&json!({"Version":1,"Settings":{"Mini":{"Version":2}},"Extra":extra}));
        add(
            &format!("depth-{depth}"),
            raw,
            if candidate && depth > 32 {
                Quarantine
            } else {
                Future(2)
            },
        );
    }
    const LIMIT: usize = 1 << 20;
    for n in [LIMIT - 1, LIMIT, LIMIT + 1] {
        let mut raw = bytes(&base);
        raw.resize(n, b' ');
        add(
            &format!("size-{n}"),
            raw,
            if n > LIMIT { Oversize } else { loaded(1) },
        );
    }
    assert_eq!(count, 63);
    // Frame each raw document with its little-endian u64 length, in insertion order.
    assert_eq!(
        hash(&joined),
        "F68F745A0C628B3AF63DB25CEE429A6157E913B793DE86F0E1DAABAF06EE97EF"
    );
}
