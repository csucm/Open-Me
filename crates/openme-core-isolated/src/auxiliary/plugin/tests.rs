use super::*;
use serde_json::{json, Value};
const READ: &str = "state.summary.read";
const ARGS: [&str; 6] = [
    "--pipe-handle",
    "42",
    "--entry",
    r"D:\sandbox\plugin\entry.dll",
    "--type",
    "Demo.Entry",
];
fn manifest(id: &str) -> Value {
    json!({"apiMajor":1,"minimumApiMinor":2,"id":id,"name":"Test","version":"1.0","entryAssembly":"entry.dll","entryType":"Demo.Entry","permissions":[READ],"background":false})
}
fn files(raw: &[u8]) -> [(&str, &[u8]); 2] {
    [("plugin.json", raw), ("entry.dll", b"sample")]
}
fn launch() -> Launch<'static> {
    Launch {
        base: r"D:\sandbox",
        args: &ARGS,
        app_container: Some(1),
        job: JOB,
        inherited_pipe: Some(42),
        hello:
            br#"{"apiMajor":1,"kind":"Event","requestId":0,"method":"worker.ready","payload":{}}"#,
    }
}
fn approval(f: Files<'_>) -> Approval {
    Package::read(f).unwrap().approve(&[READ.into()]).unwrap()
}
#[test]
fn package_limits_and_digest() {
    let raw = manifest("demo").to_string();
    let mut f = files(raw.as_bytes());
    let p = Package::read(&f).unwrap();
    f.reverse();
    assert_eq!(Package::read(&f).unwrap().digest(), p.digest());
    assert!(p.approve(&["config.own".into()]).is_err());
    for name in ["entry.DLL", "x.txt", "../a.dll", "nul.dll", "sub/a.dll"] {
        let mut bad = f.to_vec();
        bad.push((name, b"x"));
        assert!(Package::read(&bad).is_err())
    }
    let names: Vec<_> = (0..63).map(|i| format!("a{i}.dll")).collect();
    let mut many = f.to_vec();
    for name in &names {
        many.push((name, b"x"))
    }
    assert!(Package::read(&many).is_err());
    many.pop();
    assert!(Package::read(&many).is_ok());
    let huge = vec![0; 16 << 20];
    assert!(Package::read(&[f[1], ("entry.dll", &huge)]).is_err());
    let mut padded = raw.into_bytes();
    padded.resize(16384, b' ');
    assert!(Package::read(&files(&padded)).is_ok());
    padded.push(b' ');
    assert!(Package::read(&files(&padded)).is_err());
}
#[test]
fn manifest_schema_and_background() {
    let read = |v: &Value| Package::read(&files(v.to_string().as_bytes()));
    for (key, value) in [
        ("apiMajor", json!(2)),
        ("minimumApiMinor", json!(3)),
        ("minimumApiMinor", json!(-1)),
        ("permissions", json!([READ, READ])),
        ("permissions", json!(["unknown"])),
        ("background", json!(true)),
        ("entryAssembly", json!("other.dll")),
        ("unknown", json!(true)),
    ] {
        let mut v = manifest("demo");
        v[key] = value;
        assert!(read(&v).is_err())
    }
    let mut v = manifest("demo");
    v["background"] = json!(true);
    v["permissions"] = json!([models::BACKGROUND]);
    let p = read(&v).unwrap();
    assert!(p.approve(&[]).is_err());
    assert!(p.approve(&[models::BACKGROUND.into()]).is_ok());
    v["platform"] = json!({"runtime":"static","schemaVersion":1,"requiredCapabilities":[],"optionalCapabilities":[],"contributions":{"pages":[],"motions":[],"theme":[],"keys":[],"policies":[]}});
    v["entryAssembly"] = json!("");
    v["entryType"] = json!("");
    assert!(read(&v).is_err());
    v["background"] = json!(false);
    assert!(read(&v).is_ok());
    v["entryType"] = json!("Bad");
    assert!(read(&v).is_err())
}
#[test]
fn sandbox_and_handshake() {
    let raw = manifest("demo").to_string();
    let f = files(raw.as_bytes());
    let a = approval(&f);
    let reject =
        |l: Launch<'_>, code| assert_eq!(Workers::default().admit(&a, &f, l).err(), Some(code));
    reject(
        Launch {
            app_container: None,
            ..launch()
        },
        10,
    );
    reject(
        Launch {
            app_container: Some(0),
            ..launch()
        },
        2,
    );
    reject(
        Launch {
            job: Job {
                active_processes: 2,
                ..JOB
            },
            ..launch()
        },
        2,
    );
    reject(
        Launch {
            args: &ARGS[..5],
            ..launch()
        },
        2,
    );
    reject(
        Launch {
            inherited_pipe: Some(30),
            ..launch()
        },
        11,
    );
    reject(
        Launch {
            hello: b"{}",
            ..launch()
        },
        12,
    );
    let mut args = ARGS;
    for path in [
        r"D:\sandbox\plugin\..\entry.dll",
        r"D:\sandbox\plugin\other.dll",
        r"D:\plugin\entry.dll",
    ] {
        args[3] = path;
        reject(
            Launch {
                args: &args,
                ..launch()
            },
            2,
        )
    }
    let mut tampered = f;
    tampered[1].1 = b"changed";
    assert_eq!(
        Workers::default().admit(&a, &tampered, launch()).err(),
        Some(2)
    )
}
#[test]
fn two_boundary_revocation_and_queue() {
    let raw = manifest("demo").to_string();
    let f = files(raw.as_bytes());
    let a = approval(&f);
    let mut pool = Workers::default();
    let lease = pool.admit(&a, &f, launch()).unwrap();
    assert!(pool.enqueue(&lease, READ, false).is_none());
    assert!(pool.enqueue(&lease, "config.own", true).is_none());
    assert!(!pool.execute(pool.enqueue(&lease, READ, true).unwrap(), false));
    let old = pool.enqueue(&lease, READ, true).unwrap();
    pool.revoke("demo");
    let fresh = pool.admit(&a, &f, launch()).unwrap();
    assert!(!pool.execute(old, true));
    assert!(pool.execute(pool.enqueue(&fresh, READ, true).unwrap(), true));
    let queued = pool.enqueue(&fresh, READ, true).unwrap();
    for _ in 0..16 {
        pool.outbound(&fresh).unwrap()
    }
    pool.delivered(&fresh);
    pool.outbound(&fresh).unwrap();
    assert_eq!(pool.outbound(&fresh), Err("outbound_queue_full"));
    assert!(!pool.execute(queued, true));
    let last = pool.admit(&a, &f, launch()).unwrap();
    let mut changed = f;
    changed[1].1 = b"new";
    pool.refresh("demo", &changed);
    assert!(pool.enqueue(&last, READ, true).is_none());
}
#[test]
fn four_worker_limit_and_exit() {
    let mut pool = Workers::default();
    let mut leases = Vec::new();
    for id in ["a", "b", "c", "d", "e"] {
        let raw = manifest(id).to_string();
        let f = files(raw.as_bytes());
        let result = pool.admit(&approval(&f), &f, launch());
        if id == "e" {
            assert!(result.is_err())
        } else {
            leases.push(result.unwrap())
        }
    }
    assert_eq!(pool.finish(&leases[0], true), 0);
    assert_eq!(pool.finish(&leases[1], false), 1)
}
