use super::*;
use PluginEdit::*;
use PluginId::*;
fn edit(c: &mut Client<SimHost>, op: PluginEdit) {
    assert_eq!(
        c.send(Command::Plugin(op)).unwrap().outcome,
        Outcome::ConfigurationSaved
    );
}
fn authorize(c: &mut Client<SimHost>, id: PluginId) {
    edit(c, Enable(id, true));
    edit(c, Grant(id, true));
}
fn pull(c: &mut Client<SimHost>) -> Vec<PluginSummary> {
    let mut rows = vec![];
    for part in 0..2 {
        let PagePayload::Plugins { items, more } = service_page(c, PageKind::Plugins, part) else {
            panic!()
        };
        assert_eq!(more, part == 0);
        rows.extend(items);
    }
    assert_eq!(rows.len(), 4);
    rows
}
#[test]
fn catalogue_requires_exact_bounded_continuations_and_authenticated_state() {
    let mut c = pair(0, false);
    let all = pull(&mut c);
    assert_eq!(all[3].digest, Digest::Mismatch);
    assert!(c.session.request_page(PageKind::Plugins, 2).is_err());
    for part in [1, 2, MAX_PARTS] {
        let invalid = PageRequest {
            lease: KEY,
            request_id: RequestId(3),
            page_generation: 1,
            base_revision: Revision(1),
            kind: PageKind::Plugins,
            part,
        };
        assert!(c
            .transport_mut()
            .dispatch(KEY, WakeSequence(1), Wire::PageRequest(invalid))
            .is_err())
    }
    for i in 0..7 {
        let mut c = pair(0, false);
        authorize(&mut c, Mint);
        let r = c.session.request_page(PageKind::Plugins, 0).unwrap();
        let Wire::PageData(mut data) = c
            .transport_mut()
            .dispatch(KEY, WakeSequence(1), Wire::PageRequest(r))
            .unwrap()
        else {
            panic!()
        };
        let PagePayload::Plugins { items, more } = &mut data.payload else {
            panic!()
        };
        match i {
            0 => items[0].name = "x".repeat(PAGE_BUDGET + 1),
            1 => items[0].capabilities = 0xff,
            2 => items.swap(0, 1),
            3 => items[0].lease.as_mut().unwrap().epoch += 1,
            4 => items[0].digest = Digest::Mismatch,
            5 => *more = false,
            _ => {
                items.pop();
            }
        }
        assert!(c.session.receive_page(KEY, data).is_err());
    }
}
#[test]
fn digest_and_capabilities_gate_both_layout_and_theme() {
    let mut c = pair(0, false);
    for op in [Enable(Unverified, true), Grant(Unverified, true)] {
        assert!(c.session.request(Command::Plugin(op)).is_err());
        let req = Request {
            command: Command::Plugin(op),
            request_id: RequestId(1),
            revision: Revision(1),
        };
        assert!(c.transport_mut().enqueue(KEY, req).is_err())
    }
    let order = TileOrder::default().add(Mint.tile()).unwrap();
    assert!(c.session.request(Command::Layout(order.clone())).is_err());
    edit(&mut c, Enable(Mint, true));
    assert!(c.session.request(Command::Layout(order)).is_err());
    assert!(TileOrder::default().add(Unverified.tile()).is_none());
    assert!(TileOrder::default()
        .add(TileId::Plugin {
            provider: Mint,
            local_id: 2
        })
        .is_none());
    authorize(&mut c, Notes);
    let token = pull(&mut c)[2].lease.unwrap();
    assert!(c
        .session
        .request(Command::Plugin(ApplyTheme(token)))
        .is_err());
    assert_eq!(c.session.snapshot().plugins.prefs.theme, None)
}
#[test]
fn queued_and_late_calls_die_on_revoke_disable_and_regrant() {
    for withdrawal in [Grant(Mint, false), Enable(Mint, false)] {
        let mut c = pair(0, false);
        authorize(&mut c, Mint);
        authorize(&mut c, Iris);
        let token = pull(&mut c)[0].lease.unwrap();
        let other = pull(&mut c)[1].lease.unwrap();
        edit(&mut c, ApplyTheme(token));
        let order = TileOrder::default()
            .add(Mint.tile())
            .unwrap()
            .add(Iris.tile())
            .unwrap();
        c.send(Command::Layout(order.clone())).unwrap();
        let host = c.transport_mut();
        let id = host.last_id().0 + 1;
        let req = |op, n, revision| Request {
            request_id: RequestId(n),
            revision,
            command: Command::Plugin(op),
        };
        let rev = host.current().revision;
        let revoke = host.enqueue(KEY, req(withdrawal, id, rev)).unwrap();
        let pending = host
            .enqueue(KEY, req(ApplyTheme(token), id + 1, rev))
            .unwrap();
        assert_eq!(
            host.execute(revoke).unwrap().outcome,
            Outcome::ConfigurationSaved
        );
        let base = host.current().clone();
        assert_eq!(base.plugins.prefs.theme, None);
        assert_eq!(base.tiles, order.remove(Mint.tile()).unwrap());
        assert!(matches!(
            host.execute(pending),
            Err(DomainError::Peer("plugin lease expired"))
        ));
        assert!(host
            .enqueue(KEY, req(ApplyTheme(token), id + 1, base.revision))
            .is_err());
        assert_eq!(host.current(), &base);
        assert_eq!(host.last_id().0, id);
        let enable = if withdrawal == Grant(Mint, false) {
            Grant(Mint, true)
        } else {
            Enable(Mint, true)
        };
        let q = host
            .enqueue(KEY, req(enable, id + 1, base.revision))
            .unwrap();
        host.execute(q).unwrap();
        let rev = host.current().revision;
        assert!(host
            .enqueue(KEY, req(ApplyTheme(token), id + 2, rev))
            .is_err());
        let q = host
            .enqueue(KEY, req(ApplyTheme(other), id + 2, rev))
            .unwrap();
        assert_eq!(
            host.execute(q).unwrap().outcome,
            Outcome::ConfigurationSaved
        );
        assert_eq!(host.current().plugins.prefs.theme, Some(Iris))
    }
}
#[test]
fn leaving_plugin_page_expires_only_visible_tokens() {
    let mut c = pair(0, false);
    authorize(&mut c, Mint);
    let old = pull(&mut c)[0].lease.unwrap();
    let r = c.session.begin_return(false, None).unwrap();
    let Wire::Released(a, p) = c
        .transport_mut()
        .dispatch(KEY, WakeSequence(1), Wire::ReleasePage(r))
        .unwrap()
    else {
        panic!()
    };
    c.session.returned(a).unwrap();
    c.session.reacquire(p).unwrap();
    assert!(c.session.request(Command::Plugin(ApplyTheme(old))).is_err());
    let host = c.transport_mut();
    let stale = Request {
        request_id: RequestId(host.last_id().0 + 1),
        revision: host.current().revision,
        command: Command::Plugin(ApplyTheme(old)),
    };
    assert!(host.enqueue(KEY, stale).is_err());
    let fresh = pull(&mut c)[0].lease.unwrap();
    assert_ne!(fresh.page, old.page);
    edit(&mut c, ApplyTheme(fresh));
    edit(&mut c, Builtin);
    assert_eq!(c.session.snapshot().plugins.prefs.theme, None)
}
#[test]
fn an_entered_theme_transaction_settles_once_during_stop() {
    struct Saving(admission::Admission);
    impl ConfigStore for Saving {
        fn save(&mut self, value: &Settings) -> Result<(), SaveError> {
            if value.plugins.theme.is_some() {
                self.0.stop();
                assert!(self.0.resume().is_err())
            }
            Ok(())
        }
    }
    let mut c = pair(0, false);
    let gate = c.transport_mut().admission();
    c.transport_mut()
        .install_store(Box::new(Saving(gate.clone())), None)
        .unwrap();
    authorize(&mut c, Mint);
    let token = pull(&mut c)[0].lease.unwrap();
    edit(&mut c, ApplyTheme(token));
    assert!(gate.reserve().is_err());
    assert_eq!(c.session.snapshot().plugins.prefs.theme, Some(Mint));
    gate.resume().unwrap();
}

#[test]
fn illicit_draft_or_unrelated_receipt_cannot_publish_plugin_state() {
    let mut c = pair(0, false);
    let extra = TileOrder::default().add(Mint.tile()).unwrap();
    assert!(c.session.begin_return(false, Some(extra)).is_err());
    let mut forged = c.session.snapshot().clone();
    forged
        .plugins
        .edit(Grant(Mint, true), &mut forged.tiles)
        .unwrap();
    forged.revision = Revision(2);
    assert!(c.session.adopt(&frame(forged)).is_err());
    assert!(receipt(Command::Brightness(20), |r| {
        let s = r.snapshot.as_mut().unwrap();
        s.plugins.edit(Enable(Mint, true), &mut s.tiles).unwrap()
    })
    .is_err());
    assert!(receipt(Command::Plugin(Grant(Mint, true)), |r| {
        let s = r.snapshot.as_mut().unwrap();
        s.plugins.edit(Enable(Mint, true), &mut s.tiles).unwrap()
    })
    .is_err());
}
#[test]
fn previous_session_or_disguised_provider_cannot_change_theme() {
    let mut c = pair(0, false);
    authorize(&mut c, Mint);
    let token = pull(&mut c)[0].lease.unwrap();
    for old in [
        PluginLease {
            session: token.session + 1,
            ..token
        },
        PluginLease { id: Iris, ..token },
        PluginLease {
            epoch: token.epoch - 1,
            ..token
        },
    ] {
        let cmd = Command::Plugin(ApplyTheme(old));
        assert!(c.session.request(cmd.clone()).is_err());
        let h = c.transport_mut();
        let req = Request {
            request_id: RequestId(h.last_id().0 + 1),
            revision: h.current().revision,
            command: cmd,
        };
        assert!(h.enqueue(KEY, req).is_err());
        assert_eq!(h.current().plugins.prefs.theme, None);
    }
    edit(&mut c, ApplyTheme(token));
}
