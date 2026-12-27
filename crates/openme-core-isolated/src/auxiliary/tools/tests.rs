use super::*;
fn evidence() -> Evidence<'static> {
    Evidence {
        actual_parent: 42,
        session: 1,
        parent_session: 1,
        administrator: true,
        stdin_pipe: true,
        stdout_pipe: true,
        base: r"D:\host",
        parent_image: r"D:\host\RevoCore.exe",
        installed: true,
        candidate_tree_checked: true,
        current_version: [0, 7, 4],
        cached: None,
        handoff: None,
    }
}
const ARGS: [&str; 2] = ["--native-tools", "42"];
fn req(op: &str, p: Value) -> Vec<u8> {
    encode(&json!({"Operation":op,"Payload":p}), false).unwrap()
}
fn run(op: &str, p: Value) -> Result<Decision, Failure> {
    admit(&ARGS, &evidence(), &req(op, p), Token::Ready, 0)
}
#[test]
fn identity_and_redacted_failure() {
    let f = req("context", json!({}));
    assert_eq!(
        admit(&[], &evidence(), &f, Token::Ready, 0).unwrap_err(),
        Failure {
            exit: 2,
            reply: None
        }
    );
    for e in [
        Evidence {
            actual_parent: 43,
            ..evidence()
        },
        Evidence {
            stdin_pipe: false,
            ..evidence()
        },
        Evidence {
            stdout_pipe: false,
            ..evidence()
        },
        Evidence {
            administrator: false,
            ..evidence()
        },
        Evidence {
            session: 0,
            parent_session: 0,
            ..evidence()
        },
        Evidence {
            parent_session: 2,
            ..evidence()
        },
        Evidence {
            parent_image: r"C:\host\RevoCore.exe",
            ..evidence()
        },
        Evidence {
            installed: false,
            ..evidence()
        },
    ] {
        let failure = admit(&ARGS, &e, &f, Token::Ready, 0).unwrap_err();
        assert_eq!(failure.exit, 1);
        let v: Value = decode(&failure.reply.unwrap(), 7 * MIB).unwrap();
        assert_eq!(v["Done"], true);
        assert_eq!(v["Outcome"], 4);
        let msg = v["Error"].as_str().unwrap();
        assert!(msg.len() <= 1024 && !msg.contains("host"));
    }
}
#[test]
fn strict_frames() {
    for limit in [MIB, 7 * MIB] {
        for size in [1, 2, limit, limit + 1] {
            let mut f = (size as u32).to_le_bytes().to_vec();
            f.extend(b"{}");
            f.resize(4 + size, b' ');
            assert_eq!(
                decode::<Value>(&f, limit).is_some(),
                (2..=limit).contains(&size)
            );
            f.push(0);
            assert!(decode::<Value>(&f, limit).is_none())
        }
    }
    let raw = br#"{"a":{"b":1,"b":2}}"#;
    let mut f = (raw.len() as u32).to_le_bytes().to_vec();
    f.extend(raw);
    assert!(decode::<Value>(&f, MIB).is_none());
    assert!(decode::<Value>(&[2, 0, 0], MIB).is_none())
}
#[test]
fn token_retry_scope() {
    assert_eq!(Token::observe(0, true), Token::Ready);
    assert_eq!(Token::observe(0, false), Token::Failed);
    assert_eq!(Token::observe(0x80070057, false), Token::InvalidArg);
    assert_eq!(Token::observe(0x80004005, false), Token::Failed);
    let call = |op, p, ms| {
        admit(
            &ARGS,
            &evidence(),
            &req(op, p),
            Token::observe(0x80070015, false),
            ms,
        )
    };
    assert_eq!(
        call("context", json!({}), 9999),
        Ok(Decision::RetryAfterMs(100))
    );
    assert!(call("context", json!({}), 10000).is_err());
    assert!(call("update-check", Value::Null, 1).is_err());
    assert_eq!(Context.timeout_seconds(), None);
    assert_eq!(Maintenance(6).timeout_seconds(), None)
}
#[test]
fn maintenance_matrix() {
    for action in 1..=9 {
        let mut r = json!({"Action":action,"Confirmed":action==6});
        if action == 8 {
            r["LogLevel"] = json!(2);
            r["LogFilter"] = json!("ui")
        }
        let mut body = json!({"Request":r,"Snapshot":{}});
        assert_eq!(
            run("maintenance", body.clone()).is_ok(),
            matches!(action, 1 | 2 | 3 | 6 | 7 | 8)
        );
        for path in [
            r"D:\host\resident-data",
            r"D:\host\resident-storage\tag",
            r"D:\host\resident-storage\..\bad",
            r"D:\host\resident-storage2\x",
            r"D:\other\resident-data",
        ] {
            body["CandidateDataDirectory"] = json!(path);
            assert_eq!(
                run("candidate-maintenance", body.clone()).is_ok(),
                matches!(action, 1 | 3 | 7 | 8)
                    && matches!(
                        path,
                        r"D:\host\resident-data" | r"D:\host\resident-storage\tag"
                    )
            );
        }
    }
    assert!(run("startup", json!({"Action":6,"Enabled":false})).is_ok());
    assert!(run("startup", json!({"Action":6})).is_err());
    assert!(run("update-preferences", json!({"Action":10,"ReleaseTag":"v1"})).is_ok());
    assert!(run("update-preferences", json!({"Action":6,"Enabled":true})).is_err());
}
#[test]
fn report_budget_and_attestation() {
    for (n, clean, ok) in [
        (6 * MIB, true, true),
        (6 * MIB + 1, true, false),
        (8, false, false),
    ] {
        let f = encode(
            &json!({"Done":true,"Maintenance":{"Report":"x".repeat(n)}}),
            true,
        )
        .unwrap();
        let mut r = Replies::new(Candidate(7));
        assert_eq!(r.push(&f, clean).is_ok(), ok);
        assert_eq!(r.finish(Some(0)), ok)
    }
}
#[test]
fn terminal_requires_clean_exit() {
    let progress = encode(&json!({"Update":{"Phase":4,"Percent":50}}), true).unwrap();
    let done = encode(
        &json!({"Done":true,"Release":null,"Update":{"Phase":2}}),
        true,
    )
    .unwrap();
    let downloaded = encode(
        &json!({"Done":true,"Download":{"Path":r"D:\cache\file.exe","Release":{"Tag":"v1"}},"Update":{"Phase":5}}),
        true,
    )
    .unwrap();
    assert!(Replies::download(json!({"Tag":"other"}))
        .push(&downloaded, false)
        .is_err());
    for op in [Check, Download] {
        for status in [None, Some(1), Some(0)] {
            let mut r = if op == Download {
                Replies::download(json!({"Tag":"v1"}))
            } else {
                Replies::new(op)
            };
            if op == Download {
                r.push(&progress, false).unwrap()
            }
            r.push(if op == Download { &downloaded } else { &done }, false)
                .unwrap();
            assert_eq!(r.finish(status), status == Some(0));
        }
    }
    let mut r = Replies::new(Download);
    r.push(&progress, false).unwrap();
    assert!(!r.finish(Some(0)));
    let mut r = Replies::new(Check);
    r.push(&done, false).unwrap();
    assert!(r.push(&done, false).is_err());
    assert!(!r.finish(Some(0)))
}
#[test]
fn handoff_and_cleanup() {
    let mut h = Handoff::default();
    h.on_exit(Exit::Panel);
    assert_eq!(h, Handoff::Background);
    h.on_exit(Exit::Core);
    assert_eq!(h.settle(true, true), Some(Install));
    let path = r"D:\cache\update.exe";
    let e = Evidence {
        cached: Some((path, b"abc")),
        handoff: Some(&h),
        ..evidence()
    };
    let release = json!({"Tag":"v0.7.5","Version":"0.7.5","Installer":"https://example.invalid/update","Size":3,"Sha256":crate::auxiliary::hash(b"abc").unwrap()});
    let f = req("update-install", json!({"Path":path,"Release":release}));
    assert!(admit(&ARGS, &Evidence { handoff: None, ..e }, &f, Token::Ready, 0).is_err());
    assert_eq!(
        admit(&ARGS, &e, &f, Token::Ready, 0),
        Ok(Decision::Admitted(Install))
    );
    assert!(admit(
        &ARGS,
        &Evidence {
            cached: Some((path, b"xyz")),
            handoff: Some(&h),
            ..evidence()
        },
        &f,
        Token::Ready,
        0
    )
    .is_err());
    assert!(!Install.kill_on_job_close() && Download.kill_on_job_close());
    assert_eq!(h.finish(true), None);
    assert_eq!(h, Handoff::Complete);
    for (drained, allowed) in [(false, true), (true, false), (true, true)] {
        let mut h = Handoff::default();
        assert_eq!(h.settle(true, true), None);
        h.stop_accepting();
        assert_eq!(
            h.settle(drained, allowed),
            Some(if drained && allowed { Install } else { Cleanup })
        );
        if drained && allowed {
            assert_eq!(h.finish(false), Some(Cleanup))
        }
        assert_eq!(h, Handoff::CleanupRequired);
        assert_eq!(h.finish(true), None)
    }
}
