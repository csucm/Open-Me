#![windows_subsystem = "windows"]
mod child;
mod desktop;
mod osd;
mod tray;

use child::Child;
use openme_core_domain::SimHost;
use openme_ipc::{random, singleton, wait, Image, Pipe, Result, CORE, UI};
use openme_protocol::{isolation::Namespace, wire::*, *};
use serde_json::json;
use std::{
    fs::{File, OpenOptions},
    io::Write,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    time::Instant,
};
use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::*, System::Threading::INFINITE};

struct Audit(Option<File>);
impl Audit {
    fn open(ns: &Namespace) -> Result<File> {
        let (m, p, d) = ns.names();
        if !ns.allows(m, p, d) {
            return Err("invalid audit root".into());
        }
        let f = OpenOptions::new()
            .append(true)
            .create(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(d.join("core-audit.jsonl"))?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe {
            GetFileInformationByHandle(HANDLE(f.as_raw_handle()), &mut info)?;
        }
        if info.dwFileAttributes & 0x400 != 0 || info.nNumberOfLinks != 1 {
            return Err("invalid audit object".into());
        }
        Ok(f)
    }
    fn returned(&mut self, event: &str, lease: OperationLease, ack: &ReturnAck) {
        let r = &ack.returned;
        let a = &r.release;
        self.log(json!({"event":event,"generation":lease.generation,"sampling_matched":true,
            "sequence":r.sequence,"return_id":r.id,"sampling":a.stopped_sampling,"trial":a.return_trial,
            "plugin":a.revoke_plugin,"draft_count":a.draft.as_ref().map(|v|v.len()),
            "settled_through":r.last,"revision":ack.revision,"hz":ack.restored_hz,"last_trial":ack.last_trial}));
    }
    fn log(&mut self, mut data: serde_json::Value) {
        if let Some(file) = &mut self.0 {
            data["core_pid"] = json!(std::process::id());
            data["time_ms"] = json!(std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis());
            let _ = writeln!(file, "{data}");
        }
    }
}
fn args() -> Result<(Namespace, Activation, usize, LayoutExample, bool)> {
    let mut caps = false;
    let mut example = None;
    let mut case = None;
    let (mut tag, mut action, mut profile) = (None, None, None);
    for a in std::env::args().skip(1) {
        match a.split_once('=').unwrap_or((&a, "")) {
            ("--tag", v) if tag.is_none() => tag = Some(v.to_owned()),
            ("--start", v) if action.is_none() => {
                action = Some(match v {
                    "mini" => Activation::Mini,
                    "full" => Activation::Full,
                    _ => return Err("invalid target".into()),
                })
            }
            ("--caps-hook", "") if !caps => caps = true,
            ("--simulate", "caps") if action.is_none() => action = Some(Activation::Caps),
            ("--simulate", "mode") if action.is_none() => action = Some(Activation::ModeKey),
            ("--stop", "") if action.is_none() => action = Some(Activation::Stop),
            ("--boundary-case", v) if case.is_none() => {
                case = Some(match v {
                    "battery" => BATTERY_TAG,
                    "shared" => SHARED_TAG,
                    "resources" => RESOURCES_TAG,
                    _ => return Err("invalid boundary case".into()),
                });
            }
            ("--gpu-case", v) if case.is_none() => {
                case = Some(match v {
                    "hybrid" => HOT_TAG,
                    "all" => ALL_HOT_TAG,
                    _ => return Err("invalid GPU fixture".into()),
                });
            }
            ("--telemetry-case", v) if case.is_none() => {
                case = Some(match v {
                    "late" => LATE_TAG,
                    "disconnect" => DISCONNECT_TAG,
                    "sleep" => SLEEP_TAG,
                    _ => return Err("invalid telemetry case".into()),
                });
            }
            ("--mini-layout", v) if example.is_none() => {
                example = Some(match v {
                    "default" => LayoutExample::Default,
                    "compact" => LayoutExample::Compact,
                    "empty" => LayoutExample::Empty,
                    "invalid" => LayoutExample::Invalid,
                    _ => return Err("invalid layout example".into()),
                })
            }
            ("--profile", v) if profile.is_none() => {
                profile = Some(match v {
                    "rgb" => 0,
                    "white" => 1,
                    "integrated" => 2,
                    _ => return Err("invalid profile".into()),
                })
            }
            _ => return Err("invalid arguments".into()),
        }
    }
    if caps
        && matches!(
            action,
            Some(Activation::Caps | Activation::ModeKey | Activation::Stop)
        )
    {
        return Err("caps option requires new resident".into());
    }
    let example = example.unwrap_or(LayoutExample::Default);
    if matches!(
        case,
        Some(HOT_TAG | ALL_HOT_TAG | SLEEP_TAG | BATTERY_TAG | SHARED_TAG | RESOURCES_TAG)
    ) && profile.is_some()
        || case.is_some() && (tag.is_some() || !matches!(example, LayoutExample::Default))
        || tag.as_deref().is_some_and(isolation::reserved)
    {
        return Err("reserved telemetry namespace or conflicting layout".into());
    }
    Ok((
        Namespace::paired(case.or(tag.as_deref()).unwrap_or(example.tag()))?,
        action.unwrap_or(Activation::Preferred),
        if case == Some(SHARED_TAG) {
            2
        } else {
            profile.unwrap_or(0)
        },
        example,
        caps,
    ))
}
fn activate(ns: &Namespace, image: &Image, action: Activation) -> Result<()> {
    let mut p = Pipe::connect(ns, true)?;
    image.authenticate(p.peer()?, None)?;
    p.write(&action.encode())?;
    let reply = p.read()?;
    p.write(b"received")?;
    if reply != b"ok" {
        return Err("activation refused".into());
    }
    Ok(())
}
struct Resident {
    desktop: desktop::DesktopState,
    control: Pipe,
    image: Image,
    audit: Audit,
    seq: WakeSequence,
    queued: Option<Target>,
    stop: bool,
}
impl Resident {
    fn accept_activation(&mut self, snapshot: &Snapshot) -> Result<()> {
        let p = &mut self.control;
        p.accept()?;
        let pid = p.peer()?;
        self.image.authenticate(pid, None)?;
        let action = Activation::decode(&p.read()?)?;
        let busy = self.activate_local(action, snapshot).is_err();
        let p = &mut self.control;
        self.audit.log(
            json!({"event":"activation","pid":pid,"action":action,"busy":busy,"sequence":self.seq}),
        );
        p.write(if busy { b"busy" } else { b"ok" })?;
        if p.read()? != b"received" {
            return Err("missing receipt".into());
        }
        Ok(())
    }
    fn service(&mut self, host: &mut SimHost) -> Result<()> {
        if let Err(e) = self.accept_activation(host.current()) {
            self.audit
                .log(json!({"event":"control_error","reason":e.to_string()}))
        }
        self.control.rearm()
    }
    fn session(
        &mut self,
        ns: &Namespace,
        ui: &Image,
        host: &mut SimHost,
        lease: OperationLease,
        target: Target,
    ) -> Result<()> {
        let mut pipe = Pipe::listen(ns, false)?;
        let child = Child::launch(ns, ui, lease, target, host.current().profile)?;
        self.audit.log(
            json!({"event":"spawn","pid":child.id.0,"generation":lease.generation,"target":target}),
        );
        pipe.accept()?;
        ui.authenticate(pipe.peer()?, Some(child.id))?;
        if !matches!(
            Wire::parse(&pipe.read()?, lease, REQUEST_LIMIT)?,
            Wire::Hello
        ) {
            return Err("Hello expected".into());
        }
        let attached =
            Frame::<Attached>::decode(&host.attached(target, self.seq)?, lease, REPLY_LIMIT)?
                .payload;
        pipe.write(&Wire::Attached(attached).bytes(lease)?)?;
        self.route(host, Some((&mut pipe, lease)), false)?;
        self.audit.log(json!({"event":"authenticated","pid":child.id.0,"sequence":self.seq,"revision":host.current().revision}));
        loop {
            let old = host.current().clone();
            if host.expire_at(Instant::now())? {
                self.desktop.changed(&old, host.current(), false);
                self.audit.log(json!({"event":"trial_timeout","revision":host.current().revision,"hz":host.current().refresh}));
            }
            let Some(index) = openme_ipc::wait_until(
                &[
                    self.control.signal(),
                    pipe.arm()?,
                    child.handle(),
                    self.desktop.tray.signal(),
                ],
                host.wait_ms().unwrap_or(INFINITE),
            )?
            else {
                continue;
            };
            match index {
                0 | 3 => {
                    if index == 0 {
                        self.service(host)?;
                    }
                    self.route(host, Some((&mut pipe, lease)), index == 3)?;
                    continue;
                }
                1 => (),
                _ => return Err("UI exited without acknowledgment".into()),
            }
            let frame = Wire::parse(&pipe.read()?, lease, REQUEST_LIMIT)?;
            if let Wire::TrayDone(ok) = frame {
                if !self.desktop.busy {
                    return Err("unsolicited tray receipt".into());
                }
                self.desktop.finish(host.current(), ok);
                pipe.write(&Wire::TrayDone(ok).bytes(lease)?)?;
                self.route(host, Some((&mut pipe, lease)), false)?;
                continue;
            }
            let test = matches!(&frame,Wire::Request(r) if matches!(r.command,Command::TestOsd));
            let old = host.current().clone();
            let plan = match &frame {
                Wire::SamplingPlan(p) => Some(*p),
                _ => None,
            };
            let reply = host
                .dispatch(lease, self.seq, frame)
                .map_err(openme_protocol::DomainError::reason)?;
            self.desktop.changed(
                &old,
                host.current(),
                test && matches!(&reply,Wire::Receipt(r) if r.outcome.accepted()),
            );
            match &reply {
                Wire::PlanAck(ack)=>{
                    let p=plan.ok_or("unexpected plan ack")?;
                    let event = match (ack.fields.0, p.previous) {
                        (0, _) => "sampling_stop",
                        (_, Some(_)) => "sampling_change",
                        _ => "sampling_start",
                    };
                    self.audit.log(json!({
                        "event": event, "generation": lease.generation, "plan": p.id,
                        "previous": p.previous, "target": p.target, "profile": p.profile,
                        "running_gpu": host.current().prefs.running_gpu,
                        "gpu_epoch":host.current().switching.epoch,
                        "fields": p.fields, "granted": ack.fields,
                        "allow_gpu": ack.allow_gpu, "sample_gpu": ack.sample_gpu
                    }));
                }
                Wire::Receipt(receipt)=>{
                    self.audit.log(json!({
                        "event":"receipt","request":receipt.request_id,
                        "mode":host.current().mode,"gpu":host.current().gpu,
                        "running_gpu":host.current().prefs.running_gpu,
                        "switching":host.current().switching,"revision":host.current().revision,
                        "accepted":receipt.outcome.accepted(),"outcome":receipt.outcome,
                        "trial":receipt.trial,"facts":receipt.result_facts
                    }));
                }
                Wire::PageData(data)=>self.audit.log(json!({"event":"page","request":data.request.request_id,"kind":data.request.kind,"revision":data.request.base_revision})),
                Wire::Released(ack,_)=>self.audit.returned("release_page",lease,ack),
                Wire::Draining(ack)=>self.audit.returned("drain",lease,ack),
                Wire::Resume(seq,_)=>self.audit.log(json!({"event":"resume","generation":lease.generation,"sequence":seq})),
                Wire::ExitAck(seq,Outcome::Detached)=>{
                    pipe.write(&Wire::ExitAck(*seq, Outcome::Detached).bytes(lease)?)?;
                    self.audit.log(
                        json!({"event":"revoked","generation":lease.generation,"sequence":seq}),
                    );
                    // Never reissue a lease until the old process is gone. Coalesce wake targets.
                    let start = Instant::now();
                    loop {
                        let remaining = 10000u32.saturating_sub(start.elapsed().as_millis() as u32);
                        if remaining == 0 {
                            return Err("UI shutdown timeout".into());
                        }
                        if wait(&[child.handle(), self.control.signal()], remaining)? == 0 {
                            return Ok(());
                        }
                        self.service(host)?;
                    }
                }
                _ => return Err("invalid session transition".into()),
            };
            pipe.write(&reply.bytes(lease)?)?;
        }
    }
}
fn run() -> Result<()> {
    let (ns, action, profile, example, caps) = args()?;
    let (_mutex, first) = singleton(&ns)?;
    let image = Image::sibling(CORE)?;
    let ui = Image::sibling(UI)?;
    image.verify_manifest(&ui)?;
    if !first {
        if caps {
            return Err("caps option only accepted on first start".into());
        }
        return activate(&ns, &image, action);
    }
    if action == Activation::Stop {
        return Ok(());
    }
    if matches!(action, Activation::Caps | Activation::ModeKey) {
        return Err("start an isolated resident first".into());
    }
    let mut audit = Audit(Audit::open(&ns).ok());
    audit.log(json!({"event":"startup","namespace":ns.names(),"control":ns.control(),"caps_opt_in":caps,"disabled":["hardware","sensors","system-settings","startup","global-hotkeys","network","plugins"]}));
    if Some(ui.hash.as_str()) != option_env!("OPENME_UI_SHA256") {
        audit.log(json!({"event":"pair_rejected"}));
        return Err("unpaired UI".into());
    }
    let mut lease = OperationLease {
        generation: SessionGeneration((random()? >> 1).max(1)),
        serial: random()?,
    };
    let mut host = if ns.tag() == SLEEP_TAG {
        SimHost::sleeping_discrete(lease)?
    } else if matches!(ns.tag(), HOT_TAG | ALL_HOT_TAG) {
        SimHost::hot_switch(lease, ns.tag() == ALL_HOT_TAG)?
    } else {
        SimHost::with_layout(profile, lease, example)?
    };
    let status = openme_core_isolated::attach(&ns, &mut host)?;
    let mut core = Resident {
        desktop: desktop::DesktopState::start(&ns, host.current(), caps)?,
        control: Pipe::listen(&ns, true)?,
        image,
        audit,
        seq: WakeSequence(1),
        stop: false,
        queued: None,
    };
    core.audit
        .log(json!({"event":"configuration","status":status}));
    core.queued = action.target(host.current().options);
    host.boundary(ns.tag());
    core.audit
        .log(json!({"event":"mini_layout","source":host.current().mini.source}));
    while !core.stop {
        if let Some(target) = core.queued.take() {
            host.visible();
            if let Err(e) = core.session(&ns, &ui, &mut host, lease, target) {
                core.audit.log(json!({"event":"disconnected","revoked_sampling":host.sampling(),"released":host.revoke()?,"generation":lease.generation,"reason":e.to_string(),"last":host.last_id(),"replay":false}));
            }
            lease.generation.0 = lease
                .generation
                .0
                .checked_add(1)
                .ok_or("generation overflow")?;
            lease.serial = random()?;
            host.rotate(lease)?;
            core.desktop.detached(host.current());
            core.route(&mut host, None, false)?;
        } else {
            let index = wait(
                &[core.control.signal(), core.desktop.tray.signal()],
                INFINITE,
            )?;
            if index == 0 {
                core.service(&mut host)?;
            }
            core.route(&mut host, None, index == 1)?;
        }
    }
    core.audit.log(json!({"event":"stopped"}));
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1)
    }
}
