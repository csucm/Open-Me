//! A single private MTA, with the lifetime of the resident's native lease.
//! Never expose a generic command, instance path or COM object to the adapter.
use hardware_adapter::board::turbo::{Bus, Fault, Request, StorageResult, StoredLimit};
use openme_protocol::diagnostics::{MailboxStep, ProbeDetail};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::Instant,
};
use windows::{
    core::{w, BSTR, VARIANT},
    Win32::System::{
        Com::{
            CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoUninitialize,
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_PKT_PRIVACY,
            RPC_C_IMP_LEVEL_IMPERSONATE,
        },
        Wmi::*,
    },
};

fn word(request: Request) -> u64 {
    use openme_model::TurboSubmode::*;
    (5u64 << 40)
        | match request {
            Request::Probe => 8,
            Request::Select(Silent) => 9,
            Request::Select(High) => 10,
        }
}
fn parse(raw: &str) -> Option<u64> {
    let s = raw.trim();
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        if h.is_empty() || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        u64::from_str_radix(h, 16).ok()
    } else if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
        s.parse().ok()
    } else {
        None
    }
}
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
#[derive(Clone, Copy)]
enum Operation {
    Turbo(Request),
    Battery { project: u8, limit: StoredLimit },
}
enum Receipt {
    Turbo(u64),
    Battery(StorageResult),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Method {
    Turbo(Request),
    Project,
    Store(StoredLimit),
    ReadLimit,
}
fn encode(method: Method) -> u64 {
    match method {
        Method::Turbo(request) => word(request),
        Method::Project => (1u64 << 40) | 0x0740,
        Method::Store(StoredLimit::Sixty) => (60u64 << 16) | 0x087f,
        Method::Store(StoredLimit::Eighty) => (80u64 << 16) | 0x087f,
        Method::Store(StoredLimit::Clear) => 0x087f,
        Method::ReadLimit => (1u64 << 40) | 0x087f,
    }
}
fn mailbox_value(v: u64) -> bool {
    v <= u32::MAX as u64 && !matches!(v, 0xfefefefe | 0xffffffff)
}
fn battery_transaction(
    project: u8,
    limit: StoredLimit,
    mut send: impl FnMut(Method) -> Result<u64, Fault>,
) -> StorageResult {
    use StorageResult::*;
    let id = match send(Method::Project) {
        Ok(v) if mailbox_value(v) => v as u8,
        Err(Fault::Invalid | Fault::Unavailable) => return Unavailable,
        _ => return Uncertain,
    };
    if id != project || matches!(project, 0 | 255) {
        return IdentityConflict;
    }
    if !send(Method::Store(limit)).is_ok_and(mailbox_value) {
        return Uncertain;
    }
    let expected = match limit {
        StoredLimit::Sixty => 60,
        StoredLimit::Eighty => 80,
        StoredLimit::Clear => 0,
    };
    match send(Method::ReadLimit) {
        Ok(v) if mailbox_value(v) && v & 0x7f == expected => Verified,
        Ok(v) if mailbox_value(v) && v as u8 != 255 => Mismatch,
        _ => Uncertain,
    }
}
fn return_kind(_request: Operation, data: i32, output: i32) -> Result<i32, Fault> {
    if data != CIM_UINT64.0 || ![CIM_UINT32.0, CIM_UINT64.0].contains(&output) {
        return Err(Fault::Invalid);
    }
    Ok(output)
}
fn decode_return(
    declared: i32,
    actual: i32,
    ret: &VARIANT,
    end: Instant,
    stage: &std::cell::Cell<ProbeDetail>,
) -> Result<u64, Fault> {
    stage.set(ProbeDetail::ReturnType);
    if actual != declared || Instant::now() >= end {
        return Err(Fault::Uncertain);
    }
    stage.set(ProbeDetail::ReturnValue);
    // Read only the union member identified by the exact VARTYPE. WMI can
    // carry CIM_UINT32 in VT_I4; preserve its bits before widening to u64.
    let raw = unsafe { &ret.as_raw().Anonymous.Anonymous };
    match raw.vt {
        3 if declared == CIM_UINT32.0 => Ok(u64::from(unsafe { raw.Anonymous.lVal } as u32)),
        19 if declared == CIM_UINT32.0 => Ok(u64::from(unsafe { raw.Anonymous.ulVal })),
        8 if declared == CIM_UINT64.0 => {
            let text = BSTR::try_from(ret).map_err(|_| Fault::Uncertain)?;
            parse(&text.to_string()).ok_or(Fault::Uncertain)
        }
        21 if declared == CIM_UINT64.0 => Ok(unsafe { raw.Anonymous.ullVal }),
        _ => Err(Fault::Uncertain),
    }
}
// Keep the provider identity inside the private MTA. Never return paths in
// diagnostics. An exact instance key is required, not a substring match.
fn select_path(_request: Operation, paths: &[String]) -> Result<&str, Fault> {
    if paths.is_empty() || paths.len() > 16 {
        return Err(Fault::Invalid);
    }
    for (i, path) in paths.iter().enumerate() {
        if path.is_empty()
            || path.len() > 1024
            || path.chars().any(char::is_control)
            || !path.to_ascii_uppercase().starts_with("ACPITEST_MULONG.")
            || paths[..i].iter().any(|p| p.eq_ignore_ascii_case(path))
        {
            return Err(Fault::Invalid);
        }
    }
    if paths.len() == 1 {
        return Ok(&paths[0]);
    }
    for path in paths {
        let upper = path.to_ascii_uppercase();
        let Some(instance) = upper
            .strip_prefix(r#"ACPITEST_MULONG.INSTANCENAME=""#)
            .and_then(|s| s.strip_suffix('"'))
        else {
            return Err(Fault::Invalid);
        };
        if instance.is_empty()
            || instance.contains('"')
            || !instance.is_ascii()
            || instance.replace(r"\\", "").contains('\\')
        {
            return Err(Fault::Invalid);
        }
    }
    paths
        .iter()
        .find(|p| p.eq_ignore_ascii_case(r#"AcpiTest_MULong.InstanceName="ACPI\\PNP0C14\\1_1""#))
        .map(String::as_str)
        .ok_or(Fault::Invalid)
}
fn consistent_selection(request: Operation, first: &[String], second: &[String]) -> bool {
    first.len() == second.len()
        && first.iter().all(|p| second.contains(p))
        && select_path(request, first)
            .is_ok_and(|selected| select_path(request, second) == Ok(selected))
}
fn same_binding(bound: &Option<String>, path: &str) -> bool {
    bound
        .as_ref()
        .is_some_and(|old| old.eq_ignore_ascii_case(path))
}
unsafe fn invoke(
    bound: &mut Option<String>,
    step: &Progress,
    request: Operation,
    end: Instant,
    stage: &std::cell::Cell<ProbeDetail>,
) -> Result<Receipt, Fault> {
    // Only an absent class is evidence of an unsupported provider. Access,
    // transport and schema errors must leave the factory variant untrusted.
    let unavailable = |_: windows::core::Error| Fault::Invalid;
    let class_error = |e: windows::core::Error| {
        if matches!(e.code().0, n if n == WBEM_E_NOT_FOUND.0 || n == WBEM_E_INVALID_CLASS.0) {
            Fault::Unavailable
        } else {
            Fault::Invalid
        }
    };
    stage.set(ProbeDetail::Connect);
    CoInitializeEx(None, COINIT_MULTITHREADED)
        .ok()
        .map_err(unavailable)?;
    let _apt = Apartment;
    let locator: IWbemLocator =
        CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).map_err(unavailable)?;
    let empty = BSTR::new();
    let svc = locator
        .ConnectServer(
            &BSTR::from(r"root\WMI"),
            &empty,
            &empty,
            &empty,
            128,
            &empty,
            None,
        )
        .map_err(unavailable)?;
    CoSetProxyBlanket(
        &svc,
        10,
        0,
        None,
        RPC_C_AUTHN_LEVEL_PKT_PRIVACY,
        RPC_C_IMP_LEVEL_IMPERSONATE,
        None,
        EOAC_NONE,
    )
    .map_err(unavailable)?;
    let mut call = None;
    stage.set(ProbeDetail::Class);
    svc.GetObject(
        &BSTR::from("AcpiTest_MULong"),
        WBEM_FLAG_RETURN_IMMEDIATELY,
        None,
        None,
        Some(&mut call),
    )
    .map_err(class_error)?;
    let class = call
        .ok_or(Fault::Invalid)?
        .GetResultObject(250)
        .map_err(class_error)?;
    let (mut input, mut output) = (None, None);
    stage.set(ProbeDetail::Method);
    class
        .GetMethod(w!("GetSetULong"), 0, &mut input, &mut output)
        .map_err(unavailable)?;
    stage.set(ProbeDetail::Signature);
    let input = input.ok_or(Fault::Invalid)?;
    let output = output.ok_or(Fault::Invalid)?;
    let kind_of = |sig: &IWbemClassObject, name| {
        let mut kind = 0;
        sig.Get(name, 0, &mut VARIANT::default(), Some(&mut kind), None)
            .map_err(unavailable)?;
        Ok::<_, Fault>(kind)
    };
    let declared_return = return_kind(
        request,
        kind_of(&input, w!("Data"))?,
        kind_of(&output, w!("Return"))?,
    )?;
    let enumerate = || -> Result<Vec<String>, Fault> {
        stage.set(ProbeDetail::Query);
        let rows = svc
            .ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from("SELECT __RELPATH FROM AcpiTest_MULong"),
                WBEM_GENERIC_FLAG_TYPE(WBEM_FLAG_FORWARD_ONLY.0 | WBEM_FLAG_RETURN_IMMEDIATELY.0),
                None,
            )
            .map_err(unavailable)?;
        let mut paths = Vec::new();
        loop {
            if Instant::now() >= end {
                return Err(Fault::Timeout);
            }
            stage.set(ProbeDetail::Instance);
            let mut one = [None];
            let mut count = 0;
            let status = rows.Next(200, &mut one, &mut count).0;
            if status == 1 && count == 0 {
                if paths.is_empty() {
                    return Err(Fault::Unavailable);
                }
                return Ok(paths);
            }
            if status != 0 || count != 1 {
                return Err(Fault::Invalid);
            }
            if paths.len() == 16 {
                stage.set(ProbeDetail::MultipleInstances);
                return Err(Fault::Invalid);
            }
            stage.set(ProbeDetail::InstancePath);
            let mut raw = VARIANT::default();
            one[0]
                .take()
                .ok_or(Fault::Invalid)?
                .Get(w!("__RELPATH"), 0, &mut raw, None, None)
                .map_err(unavailable)?;
            let path = BSTR::try_from(&raw).map_err(unavailable)?;
            paths.push(String::from_utf16(path.as_wide()).map_err(|_| Fault::Invalid)?);
        }
    };
    let paths = enumerate()?;
    let multi = paths.len() > 1;
    stage.set(if multi {
        ProbeDetail::MultipleInstances
    } else {
        ProbeDetail::InstancePath
    });
    let selected = select_path(request, &paths)?;
    if multi {
        let again = enumerate()?;
        stage.set(ProbeDetail::MultipleInstances);
        if !consistent_selection(request, &paths, &again) {
            return Err(Fault::Invalid);
        }
    }
    if matches!(request, Operation::Turbo(Request::Select(_))) && !same_binding(bound, selected) {
        stage.set(ProbeDetail::InstancePath);
        return Err(Fault::Invalid);
    }
    if matches!(request, Operation::Battery { .. }) {
        stage.set(ProbeDetail::InstancePath);
        if bound.is_some() && !same_binding(bound, selected) {
            return Err(Fault::Uncertain);
        }
        *bound = Some(selected.to_owned());
    }
    let path = BSTR::from(selected);
    let send = |method: Method| -> Result<u64, Fault> {
        stage.set(ProbeDetail::Input);
        let args = input.SpawnInstance(0).map_err(unavailable)?;
        args.Put(
            w!("Data"),
            0,
            &VARIANT::from(BSTR::from(encode(method).to_string())),
            0,
        )
        .map_err(unavailable)?;
        if Instant::now() >= end {
            return Err(Fault::Timeout);
        }
        // A synchronous invocation is deliberate: the busy flag remains set until
        // the provider actually finishes, even if the local receiver expires.
        let mut result = None;
        stage.set(ProbeDetail::Execute);
        svc.ExecMethod(
            &path,
            &BSTR::from("GetSetULong"),
            WBEM_GENERIC_FLAG_TYPE(0),
            None,
            &args,
            Some(&mut result),
            None,
        )
        .map_err(|_| Fault::Uncertain)?;
        stage.set(ProbeDetail::Output);
        let mut ret = VARIANT::default();
        let mut kind = 0;
        result
            .ok_or(Fault::Uncertain)?
            .Get(w!("Return"), 0, &mut ret, Some(&mut kind), None)
            .map_err(|_| Fault::Uncertain)?;
        decode_return(declared_return, kind, &ret, end, stage)
    };
    match request {
        Operation::Turbo(request) => {
            let result = send(Method::Turbo(request))?;
            if request == Request::Probe {
                *bound = (result as u8 == 0x55).then(|| selected.to_owned());
            }
            if multi {
                stage.set(ProbeDetail::UniqueInstance);
            }
            Ok(Receipt::Turbo(result))
        }
        Operation::Battery { project, limit } => Ok(Receipt::Battery(battery_transaction(
            project,
            limit,
            |method| {
                step.set(match method {
                    Method::Project => MailboxStep::Project,
                    Method::Store(_) => MailboxStep::Store,
                    Method::ReadLimit => MailboxStep::ReadLimit,
                    Method::Turbo(_) => unreachable!(),
                });
                send(method)
            },
        ))),
    }
}

// Per-job progress survives a local deadline without waiting on COM or
// allowing late completion to replace the following request's diagnostic.
#[derive(Default, Clone)]
struct Progress(Arc<std::sync::atomic::AtomicU8>);
impl Progress {
    fn set(&self, step: MailboxStep) {
        self.0.store(step as u8, Ordering::Release);
    }
    fn get(&self) -> MailboxStep {
        match self.0.load(Ordering::Acquire) {
            n if n == MailboxStep::Project as u8 => MailboxStep::Project,
            n if n == MailboxStep::Store as u8 => MailboxStep::Store,
            n if n == MailboxStep::ReadLimit as u8 => MailboxStep::ReadLimit,
            _ => MailboxStep::Provider,
        }
    }
}
type Job = (
    Operation,
    Instant,
    Progress,
    mpsc::SyncSender<(Result<Receipt, Fault>, ProbeDetail)>,
);
#[derive(Default)]
pub(super) struct Worker {
    detail: Option<ProbeDetail>,
    step: Option<MailboxStep>,
    proof: Option<super::gpu::PanelProof>,
    tx: Option<mpsc::SyncSender<Job>>,
    join: Option<std::thread::JoinHandle<()>>,
    busy: Arc<AtomicBool>,
}
impl Worker {
    fn start(&mut self) -> Result<(), Fault> {
        let (tx, rx) = mpsc::sync_channel::<Job>(1);
        let busy = self.busy.clone();
        self.join = Some(
            std::thread::Builder::new()
                .name("turbo-wmi".into())
                .spawn(move || {
                    let mut bound = None;
                    let mut battery_bound = None;
                    while let Ok((request, end, step, reply)) = rx.recv() {
                        if matches!(request, Operation::Turbo(Request::Probe)) {
                            bound = None;
                        }
                        // A late job can never overwrite the next request's diagnostic.
                        let result = if Instant::now() >= end {
                            (Err(Fault::Timeout), ProbeDetail::Deadline)
                        } else {
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                let stage = std::cell::Cell::new(ProbeDetail::Worker);
                                let binding = match request {
                                    Operation::Battery { .. } => &mut battery_bound,
                                    Operation::Turbo(_) => &mut bound,
                                };
                                let receipt =
                                    unsafe { invoke(binding, &step, request, end, &stage) };
                                (receipt, stage.get())
                            }))
                            .unwrap_or((Err(Fault::Uncertain), ProbeDetail::Worker))
                        };
                        busy.store(false, Ordering::Release);
                        let _ = reply.send(result);
                    }
                })
                .map_err(|_| Fault::Unavailable)?,
        );
        self.tx = Some(tx);
        Ok(())
    }
}
impl Bus for Worker {
    fn mailbox_step(&self) -> Option<MailboxStep> {
        self.step
    }
    fn probe_detail(&self) -> Option<ProbeDetail> {
        self.detail
    }
    fn refresh_topology(&mut self) -> bool {
        let (kind, proof) = super::gpu::panel_proof();
        self.proof = proof.filter(|_| kind == openme_protocol::DisplayTopology::Nvidia);
        self.current()
    }
    fn current(&self) -> bool {
        self.proof.as_ref().is_some_and(|p| p.current())
    }
    fn busy(&self) -> bool {
        self.busy.load(Ordering::Acquire)
    }
    fn call(&mut self, request: Request, end: Instant) -> Result<u64, Fault> {
        match self.dispatch(Operation::Turbo(request), end)? {
            Receipt::Turbo(v) => Ok(v),
            _ => Err(Fault::Invalid),
        }
    }
    fn store_limit(&mut self, project: u8, limit: StoredLimit, end: Instant) -> StorageResult {
        match self.dispatch(Operation::Battery { project, limit }, end) {
            Ok(Receipt::Battery(result)) => result,
            Err(Fault::Unavailable | Fault::Invalid) => StorageResult::Unavailable,
            _ => StorageResult::Uncertain,
        }
    }
}
impl Worker {
    fn dispatch(&mut self, request: Operation, end: Instant) -> Result<Receipt, Fault> {
        let battery = matches!(request, Operation::Battery { .. });
        self.step = battery.then_some(MailboxStep::Provider);
        let progress = Progress::default();
        self.detail = Some(ProbeDetail::Worker);
        if self.tx.is_none() {
            self.start()?;
        }
        if self.busy.swap(true, Ordering::AcqRel) {
            return Err(Fault::Timeout);
        }
        let (tx, rx) = mpsc::sync_channel(1);
        if self
            .tx
            .as_ref()
            .unwrap()
            .try_send((request, end, progress.clone(), tx))
            .is_err()
        {
            self.busy.store(false, Ordering::Release);
            return Err(Fault::Unavailable);
        }
        let (result, stage) = rx
            .recv_timeout(end.saturating_duration_since(Instant::now()))
            .map_err(|_| {
                self.detail = Some(ProbeDetail::Deadline);
                self.step = battery.then(|| progress.get());
                Fault::Timeout
            })?;
        self.step = battery.then(|| progress.get());
        self.detail =
            (battery || result.is_err() || stage == ProbeDetail::UniqueInstance).then_some(stage);
        if Instant::now() >= end {
            self.detail = Some(ProbeDetail::Deadline);
            Err(Fault::Timeout)
        } else {
            result
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[test]
fn turbo_accepts_mulong_uint64_input_uint32_output() {
    for request in [
        Request::Probe,
        Request::Select(openme_model::TurboSubmode::High),
        Request::Select(openme_model::TurboSubmode::Silent),
    ] {
        assert_eq!(
            return_kind(Operation::Turbo(request), CIM_UINT64.0, CIM_UINT32.0),
            Ok(CIM_UINT32.0)
        );
    }
}
#[test]
fn r34_mulong_signature_keeps_command_width_and_battery_scope() {
    let turbo = Operation::Turbo(Request::Probe);
    let battery = Operation::Battery {
        project: 26,
        limit: StoredLimit::Sixty,
    };
    let (u32_kind, u64_kind) = (CIM_UINT32.0, CIM_UINT64.0);
    assert_eq!(return_kind(battery, u64_kind, u32_kind), Ok(u32_kind));
    for op in [turbo, battery] {
        assert_eq!(return_kind(op, u64_kind, u64_kind), Ok(u64_kind));
        for bad in [
            CIM_SINT32.0,
            CIM_STRING.0,
            CIM_FLAG_ARRAY.0 | u32_kind,
            CIM_FLAG_ARRAY.0 | u64_kind,
        ] {
            assert_eq!(return_kind(op, u64_kind, bad), Err(Fault::Invalid));
            assert_eq!(return_kind(op, bad, u64_kind), Err(Fault::Invalid));
        }
        for output in [u32_kind, u64_kind] {
            assert_eq!(return_kind(op, u32_kind, output), Err(Fault::Invalid));
        }
    }
}

#[test]
fn mulong_return_preserves_unsigned_bits_and_strict_legacy_values() {
    let stage = std::cell::Cell::new(ProbeDetail::Output);
    let decode = |kind, value: VARIANT| {
        let end = Instant::now() + std::time::Duration::from_secs(1);
        decode_return(kind, kind, &value, end, &stage)
    };
    for n in [0x55u32, 0xaa, u32::MAX, 0x8000_0000, 0x8000_0055] {
        for value in [VARIANT::from(n as i32), VARIANT::from(n)] {
            assert_eq!(decode(CIM_UINT32.0, value), Ok(u64::from(n)));
        }
    }
    for value in [
        VARIANT::from("85"),
        VARIANT::from(" 0X55 "),
        VARIANT::from(85u64),
    ] {
        assert_eq!(decode(CIM_UINT64.0, value), Ok(85));
    }
    assert_eq!(decode(CIM_UINT64.0, VARIANT::from(u64::MAX)), Ok(u64::MAX));
}

#[test]
fn mulong_post_dispatch_mismatches_are_uncertain() {
    use ProbeDetail::{Output, ReturnType, ReturnValue};
    let stage = std::cell::Cell::new(Output);
    let (narrow, wide) = (CIM_UINT32.0, CIM_UINT64.0);
    let end = Instant::now() + std::time::Duration::from_secs(5);
    let reject = |declared, actual, value: VARIANT, deadline, detail| {
        stage.set(Output);
        assert_eq!(
            decode_return(declared, actual, &value, deadline, &stage),
            Err(Fault::Uncertain)
        );
        assert_eq!(stage.get(), detail);
    };
    reject(narrow, wide, 85u64.into(), end, ReturnType);
    reject(wide, narrow, 85u32.into(), end, ReturnType);
    reject(narrow, narrow, 85u32.into(), Instant::now(), ReturnType);
    for value in [VARIANT::from("85"), VARIANT::from(85u64)] {
        reject(narrow, narrow, value, end, ReturnValue);
    }
    for value in [
        VARIANT::from(85i32),
        VARIANT::from(85u32),
        VARIANT::from("0x+55"),
    ] {
        reject(wide, wide, value, end, ReturnValue);
    }
    for kind in [narrow, wide] {
        reject(kind, kind, VARIANT::default(), end, ReturnValue);
        reject(kind, kind, 85i64.into(), end, ReturnValue);
        for tag in [1, 0x2000 | 19] {
            // Empty VT_NULL and null VT_ARRAY | VT_UI4 own no payload.
            let mut raw = *VARIANT::default().as_raw();
            raw.Anonymous.Anonymous.vt = tag;
            reject(
                kind,
                kind,
                unsafe { VARIANT::from_raw(raw) },
                end,
                ReturnValue,
            );
        }
    }
}

#[test]
fn battery_mailbox_is_closed_and_checks_identity_before_writing() {
    use StorageResult::*;
    use StoredLimit::*;
    for (limit, expected) in [(Sixty, 60u64), (Eighty, 80), (Clear, 0)] {
        let mut words = vec![];
        let result = battery_transaction(26, limit, |cmd| {
            words.push(encode(cmd));
            Ok(match cmd {
                Method::Project => 0x1234001a,
                Method::Store(_) => 0,
                Method::ReadLimit => expected | 128,
                _ => panic!(),
            })
        });
        assert_eq!(result, Verified);
        assert_eq!(
            words,
            [0x10000000740, (expected << 16) | 0x087f, 0x1000000087f]
        );
        for (id, status) in [
            (0xfefefefe, Uncertain),
            (u64::MAX, Uncertain),
            (0xffffffff, Uncertain),
            (0x10000001a, Uncertain),
            (16, IdentityConflict),
            (0, IdentityConflict),
        ] {
            assert_eq!(
                battery_transaction(26, limit, |m| {
                    assert_eq!(m, Method::Project);
                    Ok(id)
                }),
                status
            );
        }
        for (reply, status) in [
            (Ok(0xfefefefe), Uncertain),
            (Ok(0xffffffff), Uncertain),
            (Ok(0x100000000 | expected), Uncertain),
            (Ok(1), Mismatch),
            (Ok(255), Uncertain),
            (Err(Fault::Invalid), Uncertain),
            (Err(Fault::Timeout), Uncertain),
        ] {
            assert_eq!(
                battery_transaction(26, limit, |m| match m {
                    Method::Project => Ok(26),
                    Method::Store(_) => Ok(0),
                    Method::ReadLimit => reply,
                    _ => panic!(),
                }),
                status
            );
        }
        assert_eq!(
            battery_transaction(26, limit, |m| match m {
                Method::Project => Ok(26),
                Method::Store(_) => Err(Fault::Uncertain),
                _ => panic!(),
            }),
            Uncertain
        );
    }
}
#[test]
fn closed_commands_and_strict_uint64() {
    use openme_model::TurboSubmode::*;
    assert_eq!(word(Request::Probe), 0x50000000008);
    assert_eq!(word(Request::Select(Silent)), 0x50000000009);
    assert_eq!(word(Request::Select(High)), 0x5000000000A);
    for text in [
        "",
        "-1",
        "+85",
        "0x",
        "0x+55",
        "85.0",
        "18446744073709551616",
        "0x10000000000000000",
    ] {
        assert_eq!(parse(text), None);
    }
    for text in ["85", "0x55", " 0X55 "] {
        assert_eq!(parse(text), Some(85));
    }
}

#[test]
fn r34_multiple_instances_require_exact_reproducible_binding() {
    let primary = r#"AcpiTest_MULong.InstanceName="ACPI\\PNP0C14\\1_1""#.to_owned();
    let other = primary.replace("1_1", "11_1");
    let turbo = Operation::Turbo(Request::Probe);
    let battery = Operation::Battery {
        project: 26,
        limit: StoredLimit::Sixty,
    };
    for pair in [
        [other.clone(), primary.clone()],
        [primary.clone(), other.clone()],
    ] {
        assert_eq!(select_path(turbo, &pair), Ok(primary.as_str()));
        assert_eq!(select_path(battery, &pair), Ok(primary.as_str()));
        assert!(consistent_selection(
            battery,
            &pair,
            &[primary.clone(), other.clone()]
        ));
        assert!(!consistent_selection(
            battery,
            &pair,
            &[primary.clone(), primary.clone()]
        ));
        assert!(!consistent_selection(
            battery,
            &pair,
            &[primary.clone(), other.replace("11_1", "2_1")]
        ));
        assert!(!consistent_selection(
            battery,
            &pair,
            std::slice::from_ref(&primary)
        ));
    }
    for bad in [
        primary.clone(),
        primary.to_lowercase(),
        "AcpiTest_MULong.Garbage".into(),
        "other".into(),
        String::new(),
    ] {
        assert!(select_path(battery, &[primary.clone(), bad.clone()]).is_err());
        assert!(select_path(turbo, &[primary.clone(), bad]).is_err());
    }
    assert!(select_path(turbo, &[other.clone(), primary.replace("1_1", "1_10")]).is_err());
    assert!(!same_binding(&None, &primary));
    assert!(!same_binding(&Some(other.clone()), &primary));
    assert!(same_binding(&Some(primary.clone()), &primary));
    assert_eq!(
        select_path(battery, std::slice::from_ref(&other)),
        Ok(other.as_str())
    );
}

#[test]
fn r34_invalid_project_or_store_receipt_stops_without_retry() {
    for bad in [Err(Fault::Uncertain), Ok(0xffff_ffff), Ok(0xfefe_fefe)] {
        for at in [1, 2] {
            let mut calls = 0;
            assert_eq!(
                battery_transaction(26, StoredLimit::Sixty, |_| {
                    calls += 1;
                    if calls == at {
                        bad
                    } else {
                        Ok(26)
                    }
                }),
                StorageResult::Uncertain
            );
            assert_eq!(calls, at);
        }
    }
}
