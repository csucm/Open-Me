//! Core-only MTA worker for one physical internal display. No queue or fallback.
use hardware_adapter::driver::Brightness;
use openme_protocol::Checked;
use openrevo_readonly::display_read::{monitor_instance, PanelRead};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{
        atomic::{AtomicU8, Ordering},
        mpsc::{self, Receiver, Sender, TryRecvError},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HANDLE,
    System::Threading::{CreateEventW, SetEvent},
};
use windows::{
    core::{w, BSTR, VARIANT},
    Win32::System::{
        Com::{
            CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoUninitialize,
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
        },
        Wmi::{
            IWbemClassObject, IWbemLocator, IWbemServices, WbemLocator, WBEM_FLAG_FORWARD_ONLY,
            WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_GENERIC_FLAG_TYPE,
        },
    },
};

const PREPARING: u8 = 0;
const ISSUED: u8 = 1;
// Cancellation survives method completion. The retry and cancellation
// compete on the same word immediately before ExecMethod.
const CANCELLED: u8 = 0x80;
const REISSUED: u8 = 0x40;
const METHOD_OK: u8 = 3;
const METHOD_FAILED: u8 = 4;
const READBACK: Duration = Duration::from_millis(1000);
const READ_ATTEMPTS: usize = 10;
const INITIAL: Duration = Duration::from_millis(200);
const WRITE: Duration = Duration::from_millis(1600);
#[derive(Default)]
struct ReadStats {
    attempts: AtomicU8,
    valid: AtomicU8,
    fault: AtomicU8,
}
struct Gate {
    reads: ReadStats,
    state: AtomicU8,
    deadline: Instant,
}
impl Gate {
    // Report only at settlement. A discarded worker may still return later.
    fn uncertain(&self, target: u8, observed: Option<u8>, cause: &'static str) {
        let state = self.state.load(Ordering::Acquire);
        let method = match state & !(CANCELLED | REISSUED) {
            METHOD_OK => "ok",
            METHOD_FAILED => "failed",
            ISSUED => "in_flight",
            _ => "not_issued",
        };
        let elapsed = Instant::now().saturating_duration_since(self.deadline - WRITE);
        let reissues = u8::from(state & REISSUED != 0);
        let attempts = self.reads.attempts.load(Ordering::Relaxed);
        let valid = self.reads.valid.load(Ordering::Relaxed);
        let healthy =
            attempts != 0 && valid == attempts && self.reads.fault.load(Ordering::Relaxed) == 0;
        let stop = if cause != "readback" {
            cause
        } else if state & CANCELLED != 0 {
            "cancelled"
        } else if state & !REISSUED != METHOD_OK {
            "method"
        } else if attempts as usize == READ_ATTEMPTS {
            "attempt_limit"
        } else {
            "read_deadline"
        };
        eprintln!("lcd.uncertain target={target} observed={observed:?} method={method} elapsed_ms={} reissues={reissues} cause={cause} attempts={attempts} valid={valid} healthy={healthy} stop={stop}", elapsed.as_millis());
    }
    fn cancel(&self) {
        self.state.fetch_or(CANCELLED, Ordering::AcqRel);
    }
    fn issue(&self) -> Result<(), String> {
        if Instant::now() >= self.deadline {
            self.cancel();
        }
        self.state
            .try_update(Ordering::AcqRel, Ordering::Acquire, |state| match state {
                PREPARING => Some(ISSUED),
                METHOD_OK => Some(ISSUED | REISSUED),
                _ => None,
            })
            .map(|_| ())
            .map_err(|_| "亮度请求已取消".into())
    }
    fn complete(&self, ok: bool) -> bool {
        self.state
            .try_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                let flags = state & (CANCELLED | REISSUED);
                (state & !flags == ISSUED)
                    .then_some(flags | if ok { METHOD_OK } else { METHOD_FAILED })
            })
            .is_ok()
    }
}
#[derive(Clone, PartialEq, Debug)]
struct PanelState {
    device: String,
    path: String,
    instance: String,
    source: (u32, i32),
    target: (u32, i32),
    size: (u32, u32),
    ac: bool,
}
impl PanelState {
    fn current() -> Result<Self, String> {
        let p = PanelRead::read_with_rates(false)?;
        Self::resolve(p, monitor_instance, super::online())
    }
    // The fast path omits PanelRead.instance along with the mode list.
    // Resolve the one verified internal path, never another WMI device.
    fn resolve(
        p: PanelRead,
        lookup: impl FnOnce(&str) -> Option<String>,
        ac: Option<bool>,
    ) -> Result<Self, String> {
        if p.monitor_path.is_empty() || p.device.is_empty() {
            return Err("无内屏路径".into());
        }
        let instance = lookup(&p.monitor_path)
            .filter(|id| super::rates::physical_panel(&p.monitor_path, id, &p.panel))
            .ok_or("无内屏标识")?;
        Ok(Self {
            device: p.device,
            path: p.monitor_path.to_ascii_lowercase(),
            instance: instance.to_ascii_lowercase(),
            source: (p.source_adapter.LowPart, p.source_adapter.HighPart),
            target: (p.target_adapter.LowPart, p.target_adapter.HighPart),
            size: (p.width, p.height),
            ac: ac.ok_or("供电未知")?,
        })
    }
    // The cached instance was resolved through SetupDi on discovery. A
    // different route, mode or supply can only start a fresh session.
    fn same_route(&self, p: &PanelRead, ac: Option<bool>) -> bool {
        ac == Some(self.ac)
            && self.device == p.device
            && !p.monitor_path.is_empty()
            && self.path.eq_ignore_ascii_case(&p.monitor_path)
            && self.source == (p.source_adapter.LowPart, p.source_adapter.HighPart)
            && self.target == (p.target_adapter.LowPart, p.target_adapter.HighPart)
            && self.size == (p.width, p.height)
    }
    fn check_fast(&self) -> Result<(), String> {
        if !self.same_route(&PanelRead::read_with_rates(false)?, super::online()) {
            return Err("内屏或供电已变化".into());
        }
        Ok(())
    }
}
fn matches_wmi_instance(name: &str, expected: &str) -> bool {
    name.eq_ignore_ascii_case(expected)
        || name.rsplit_once('_').is_some_and(|(instance, index)| {
            instance.eq_ignore_ascii_case(expected)
                && !index.is_empty()
                && index.bytes().all(|byte| byte.is_ascii_digit())
        })
}

// Recalculate before each Next. A write's pre-read, method lookup and
// confirmation share one deadline, including the end-of-enumeration call.
fn next_timeout(deadline: Option<Instant>, now: Instant) -> Result<i32, String> {
    let Some(end) = deadline else { return Ok(1000) };
    let ms = end.saturating_duration_since(now).as_millis().min(1000);
    if ms == 0 {
        return Err("亮度通道读取超时".into());
    }
    Ok(ms as i32)
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}
// WMI exposes Level as CIM_UINT8[] (VT_ARRAY | VT_UI1). Read only a
// bounded, one-dimensional byte array. The VARIANT retains ownership.
#[link(name = "oleaut32")]
extern "system" {
    fn SafeArrayGetElement(
        array: *const std::ffi::c_void,
        index: *const i32,
        out: *mut std::ffi::c_void,
    ) -> i32;
}
fn levels(value: &VARIANT) -> Result<Vec<u8>, String> {
    if value.is_empty() {
        return Ok(Vec::new());
    }
    unsafe {
        let raw = value.as_raw().Anonymous.Anonymous;
        if raw.vt == 1 {
            return Ok(Vec::new());
        } // VT_NULL
        if raw.vt != 0x2011 {
            return Err("亮度档位类型异常".into());
        }
        let array = raw.Anonymous.parray.as_ref().ok_or("亮度档位为空")?;
        if array.cDims != 1 || array.cbElements != 1 {
            return Err("亮度档位维度异常".into());
        }
        let bound = array.rgsabound[0];
        if bound.cElements > 256 {
            return Err("亮度档位数量异常".into());
        }
        let mut steps = Vec::new();
        for n in 0..bound.cElements {
            let index = bound.lLbound.checked_add(n as i32).ok_or("亮度档位越界")?;
            let mut v = 0u8;
            if SafeArrayGetElement(
                raw.Anonymous.parray.cast(),
                &index,
                (&mut v as *mut u8).cast(),
            ) < 0
                || v > 100
            {
                return Err("亮度档位无效".into());
            }
            steps.push(v);
        }
        Ok(steps)
    }
}
fn supported_level(steps: &[u8], requested: u8) -> Option<u8> {
    if !(10..=100).contains(&requested) || steps.iter().any(|&v| v > 100) {
        return None;
    }
    if steps.is_empty() {
        return Some(requested);
    }
    steps
        .iter()
        .copied()
        .filter(|v| *v >= 10)
        .min_by_key(|&v| (v.abs_diff(requested), v))
}
// Never stack a tolerance on top of an already rounded hardware step.
fn adjacent_level(steps: &[u8], requested: u8, target: u8, value: u8) -> bool {
    requested == target && value >= 10 && value.abs_diff(target) == 1 && steps.contains(&value)
}
fn object_path(row: &IWbemClassObject) -> Result<BSTR, String> {
    let mut value = VARIANT::default();
    unsafe { row.Get(w!("__PATH"), 0, &mut value, None, None) }.map_err(|e| e.to_string())?;
    let path = BSTR::try_from(&value).map_err(|e| e.to_string())?;
    if path.is_empty() || path.as_wide().contains(&0) {
        return Err("亮度实例路径无效".into());
    }
    Ok(path)
}

#[derive(Default)]
struct Paths {
    method: Option<BSTR>,
    brightness: Option<BSTR>,
    fault: bool,
}
impl Paths {
    fn method(&mut self, lookup: impl FnOnce() -> Result<BSTR, String>) -> Result<&BSTR, String> {
        if self.method.is_none() {
            self.method = Some(lookup()?);
        }
        self.method
            .as_ref()
            .ok_or_else(|| "亮度写入路径缺失".into())
    }
    fn read<T>(
        &mut self,
        direct: impl FnOnce(&BSTR) -> Result<T, String>,
        query: impl FnOnce() -> Result<(T, Option<BSTR>), String>,
    ) -> Result<T, String> {
        if let Some(path) = &self.brightness {
            if let Ok(value) = direct(path) {
                return Ok(value);
            }
            // Never retry a write. Re-enumerate only the read endpoint, and
            // retire the whole session once this observation window ends.
            self.invalidate();
        }
        let (value, path) = query()?;
        if !self.fault {
            self.brightness = path;
        }
        Ok(value)
    }
    fn invalidate(&mut self) {
        self.method = None;
        self.brightness = None;
        self.fault = true;
    }
}

struct BrightnessWmi {
    paths: Paths,
    signature: Option<IWbemClassObject>,
    discovered: bool,
    steps: Vec<u8>,
    panel: PanelState,
    services: IWbemServices,
    _apartment: Apartment,
}
impl BrightnessWmi {
    fn open(panel: PanelState) -> Result<Self, String> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .map_err(|e| e.to_string())?;
            let apartment = Apartment;
            let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| e.to_string())?;
            let services = locator
                .ConnectServer(
                    &BSTR::from(r"root\WMI"),
                    &BSTR::new(),
                    &BSTR::new(),
                    &BSTR::new(),
                    0,
                    &BSTR::new(),
                    None,
                )
                .map_err(|e| e.to_string())?;
            CoSetProxyBlanket(
                &services,
                10,
                0,
                None,
                RPC_C_AUTHN_LEVEL_CALL,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                None,
                EOAC_NONE,
            )
            .map_err(|e| e.to_string())?;
            Ok(Self {
                paths: Paths::default(),
                signature: None,
                discovered: false,
                steps: Vec::new(),
                panel,
                services,
                _apartment: apartment,
            })
        }
    }
    fn candidate(
        services: &IWbemServices,
        class: &str,
        instance: &str,
        deadline: Option<Instant>,
    ) -> Result<IWbemClassObject, String> {
        unsafe {
            next_timeout(deadline, Instant::now())?;
            let query = format!("SELECT * FROM {class} WHERE Active=TRUE");
            let rows = services
                .ExecQuery(
                    &BSTR::from("WQL"),
                    &BSTR::from(query),
                    WBEM_GENERIC_FLAG_TYPE(
                        (WBEM_FLAG_FORWARD_ONLY.0 | WBEM_FLAG_RETURN_IMMEDIATELY.0) as i32,
                    ),
                    None,
                )
                .map_err(|e| e.to_string())?;
            let mut matches = Vec::new();
            let mut ended = false;
            for _ in 0..256 {
                let mut items = [None];
                let mut count = 0;
                let timeout = next_timeout(deadline, Instant::now())?;
                let status = rows.Next(timeout, &mut items, &mut count);
                status.ok().map_err(|e| e.to_string())?;
                if count == 0 {
                    if status.0 == 1 {
                        ended = true;
                        break;
                    }
                    return Err("亮度通道读取超时".into());
                }
                let item = items[0].take().ok_or("亮度通道为空")?;
                let mut value = VARIANT::default();
                item.Get(w!("InstanceName"), 0, &mut value, None, None)
                    .map_err(|e| e.to_string())?;
                if matches_wmi_instance(&value.to_string(), instance) {
                    matches.push(item);
                }
            }
            if !ended || matches.len() != 1 {
                return Err(format!(
                    "活动内屏亮度通道数量为{}，未使用其他屏幕替代",
                    matches.len()
                ));
            }
            Ok(matches.remove(0))
        }
    }
    fn current_value(row: &IWbemClassObject) -> Result<u8, String> {
        let mut value = VARIANT::default();
        unsafe { row.Get(w!("CurrentBrightness"), 0, &mut value, None, None) }
            .map_err(|e| e.to_string())?;
        value
            .to_string()
            .parse::<u8>()
            .ok()
            .filter(|v| *v <= 100)
            .ok_or("亮度回读无效".into())
    }
    fn direct(services: &IWbemServices, instance: &str, path: &BSTR) -> Result<u8, String> {
        unsafe {
            let mut row = None;
            services
                .GetObject(path, WBEM_GENERIC_FLAG_TYPE(0), None, Some(&mut row), None)
                .map_err(|e| e.to_string())?;
            let row = row.ok_or("亮度实例缺失")?;
            let mut active = VARIANT::default();
            let mut name = VARIANT::default();
            row.Get(w!("Active"), 0, &mut active, None, None)
                .map_err(|e| e.to_string())?;
            row.Get(w!("InstanceName"), 0, &mut name, None, None)
                .map_err(|e| e.to_string())?;
            if !Self::active_match(
                bool::try_from(&active).unwrap_or(false),
                &name.to_string(),
                instance,
            ) || !object_path(&row)?
                .to_string()
                .eq_ignore_ascii_case(&path.to_string())
            {
                return Err("亮度实例已变化".into());
            }
            Self::current_value(&row)
        }
    }
    fn active_match(active: bool, name: &str, instance: &str) -> bool {
        active && matches_wmi_instance(name, instance)
    }
    fn read(&mut self, deadline: Option<Instant>, discover: bool) -> Result<u8, String> {
        if discover {
            let row = Self::candidate(
                &self.services,
                "WmiMonitorBrightness",
                &self.panel.instance,
                deadline,
            )?;
            let mut list = VARIANT::default();
            match unsafe { row.Get(w!("Level"), 0, &mut list, None, None) } {
                Ok(()) => self.steps = levels(&list)?,
                Err(e) if e.code().0 as u32 == 0x80041002 => self.steps.clear(),
                Err(e) => return Err(e.to_string()),
            }
            self.paths.brightness = object_path(&row).ok();
            return Self::current_value(&row);
        }
        let result = self.paths.read(
            |path| Self::direct(&self.services, &self.panel.instance, path),
            || {
                let row = Self::candidate(
                    &self.services,
                    "WmiMonitorBrightness",
                    &self.panel.instance,
                    deadline,
                )?;
                Ok((Self::current_value(&row)?, object_path(&row).ok()))
            },
        );
        if result.is_err() {
            self.paths.invalidate();
        }
        result
    }
    fn write(&mut self, level: u8, gate: &Gate) -> Result<(), String> {
        unsafe {
            let path = self.paths.method(|| {
                let row = Self::candidate(
                    &self.services,
                    "WmiMonitorBrightnessMethods",
                    &self.panel.instance,
                    Some(gate.deadline),
                )?;
                object_path(&row)
            })?;
            if self.signature.is_none() {
                let mut definition = None;
                self.services
                    .GetObject(
                        &BSTR::from("WmiMonitorBrightnessMethods"),
                        WBEM_GENERIC_FLAG_TYPE(0),
                        None,
                        Some(&mut definition),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                let definition = definition.ok_or("亮度方法定义缺失")?;
                let mut signature = None;
                definition
                    .GetMethod(
                        w!("WmiSetBrightness"),
                        0,
                        &mut signature,
                        std::ptr::null_mut(),
                    )
                    .map_err(|e| e.to_string())?;
                self.signature = signature;
            }
            let parameters = self
                .signature
                .as_ref()
                .ok_or("亮度方法签名缺失")?
                .SpawnInstance(0)
                .map_err(|e| e.to_string())?;
            // WMI transports CIM_UINT32 method parameters in a VT_I4 variant.
            parameters
                .Put(w!("Timeout"), 0, &VARIANT::from(0i32), 0)
                .map_err(|e| format!("设置 WMI Timeout 失败 ({e})"))?;
            parameters
                .Put(w!("Brightness"), 0, &VARIANT::from(level), 0)
                .map_err(|e| format!("设置 WMI Brightness 失败 ({e})"))?;
            self.panel.check_fast()?;
            gate.issue()?;
            let mut result = None;
            self.services
                .ExecMethod(
                    path,
                    &BSTR::from("WmiSetBrightness"),
                    WBEM_GENERIC_FLAG_TYPE(0),
                    None,
                    &parameters,
                    Some(&mut result),
                    None,
                )
                .map_err(|e| format!("执行 WmiSetBrightness 失败 ({e})"))?;
            let Some(result) = result else {
                // Some providers apply the method without an output object.
                // The caller still needs matching brightness readback.
                return Ok(());
            };
            let mut value = VARIANT::default();
            match result.Get(w!("ReturnValue"), 0, &mut value, None, None) {
                Err(error) if error.code().0 as u32 == 0x80041002 => return Ok(()),
                Err(error) => return Err(format!("读取 WmiSetBrightness 返回值失败 ({error})")),
                Ok(()) if value.is_empty() => return Ok(()),
                Ok(()) => {}
            }
            let status = u32::try_from(&value).map_err(|e| e.to_string())?;
            if status != 0 {
                return Err(format!("亮度驱动返回错误 ({status})"));
            }
            Ok(())
        }
    }
}
type Report = (Option<PanelState>, Brightness);
fn observe(
    cache: &mut Option<BrightnessWmi>,
    set: Option<u8>,
    expected: Option<PanelState>,
    gate: Arc<Gate>,
) -> Report {
    let unavailable = (None, Brightness::Unavailable);
    let current = match cache.as_ref() {
        Some(wmi) if set.is_some() && wmi.discovered => {
            wmi.panel.check_fast().map(|()| wmi.panel.clone())
        }
        _ => PanelState::current(),
    };
    let Ok(panel) = current.inspect_err(|e| eprintln!("亮度内屏识别失败：{e}")) else {
        *cache = None;
        return unavailable;
    };
    if set.is_some() && expected.as_ref() != Some(&panel) {
        *cache = None;
        return unavailable;
    }
    // Take ownership for this transaction. Early returns discard the session.
    let mut wmi = match cache.take().filter(|w| w.panel == panel) {
        Some(w) => w,
        None => match BrightnessWmi::open(panel.clone()) {
            Ok(w) => w,
            Err(e) => {
                eprintln!("亮度 WMI 初始化失败：{e}");
                return unavailable;
            }
        },
    };
    // Discovery runs once per session. A provider fault may require fresh
    // discovery even if the previous transaction eventually verified.
    let before = if set.is_none() || !wmi.discovered {
        let Ok(value) = wmi
            .read(set.map(|_| gate.deadline), true)
            .inspect_err(|e| eprintln!("亮度读取失败：{e}"))
        else {
            return unavailable;
        };
        if panel.check_fast().is_err() {
            return unavailable;
        }
        wmi.discovered = true;
        if set.is_none() {
            *cache = Some(wmi);
            return (Some(panel), Brightness::Verified(value));
        }
        Some(value)
    } else {
        // A previous receipt is not a pre-write observation (hotkeys, power changes).
        wmi.read(Some(gate.deadline), false).ok()
    };
    let Some(requested) = set else {
        return unavailable;
    };
    // A write is only admitted following a successful discovery on this slot.
    let Some(level) = supported_level(&wmi.steps, requested) else {
        return (None, Brightness::Rejected);
    };
    let method = wmi.write(level, &gate);
    if !gate.complete(method.is_ok()) {
        if let Err(reason) = method {
            eprintln!("WmiSetBrightness: {reason}");
        }
        return unavailable;
    }
    let outcome = confirm_write(
        &gate,
        level,
        before,
        |end| {
            let value = wmi.read(Some(end), false).ok();
            let adjacent = value.is_some_and(|v| adjacent_level(&wmi.steps, requested, level, v));
            (value, adjacent, !wmi.paths.fault)
        },
        thread::sleep,
        Instant::now,
    );
    if panel.check_fast().is_err() {
        return (None, Brightness::Uncertain(None));
    }
    if matches!(outcome, Brightness::Verified(_)) && !wmi.paths.fault {
        *cache = Some(wmi);
    }
    (Some(panel), outcome)
}

// v21 carries no end-of-gesture bit. Never issue a second method here.
// Only expose a numeric failure to the UI when the whole window proves
// the old value persisted. Other failures trigger the slot's passive refresh.
fn confirm_write(
    gate: &Gate,
    level: u8,
    before: Option<u8>,
    mut read: impl FnMut(Instant) -> (Option<u8>, bool, bool),
    wait: impl FnMut(Duration),
    now: impl Fn() -> Instant,
) -> Brightness {
    let start = now();
    let end = readback_end(start, gate.deadline);
    let ok = || gate.state.load(Ordering::Acquire) == METHOD_OK;
    let mut previous = None;
    let mut stable = false;
    let mut unchanged = before.is_some();
    let mut adjacent = false;
    let result = readback_at(
        ok(),
        level,
        end,
        || {
            gate.reads.attempts.fetch_add(1, Ordering::Relaxed);
            let (value, eligible, healthy) = read(end);
            if value.is_some() {
                gate.reads.valid.fetch_add(1, Ordering::Relaxed);
            }
            if !healthy {
                gate.reads.fault.store(1, Ordering::Relaxed);
            }
            stable = healthy && value.is_some() && previous == value;
            previous = value.filter(|_| healthy);
            unchanged &= healthy && value == before;
            adjacent = eligible;
            value
        },
        wait,
        || {
            if gate.state.load(Ordering::Acquire) & CANCELLED != 0 {
                end
            } else {
                now()
            }
        },
    );
    if !ok() {
        return Brightness::Uncertain(None);
    }
    if let Brightness::Verified(_) = result {
        return result;
    }
    // Do not treat a truncated window, a transient ramp or missing levels
    // as evidence for rounding. Exact matches above still return immediately.
    if let (Some(old), Some(value)) = (before, previous) {
        if stable
            && gate.reads.attempts.load(Ordering::Relaxed) as usize == READ_ATTEMPTS
            && end == start + READBACK
            && now() <= end
        {
            if adjacent && value != old {
                return Brightness::Verified(value);
            }
            if unchanged {
                return Brightness::Uncertain(Some(old));
            }
        }
    }
    Brightness::Uncertain(None)
}
fn readback_end(now: Instant, deadline: Instant) -> Instant {
    (now + READBACK).min(deadline)
}
#[cfg(test)]
fn readback(
    ok: bool,
    level: u8,
    end: Instant,
    read: impl FnMut() -> Option<u8>,
    wait: impl FnMut(Duration),
) -> Brightness {
    readback_at(ok, level, end, read, wait, Instant::now)
}
fn readback_at(
    ok: bool,
    level: u8,
    end: Instant,
    mut read: impl FnMut() -> Option<u8>,
    mut wait: impl FnMut(Duration),
    now: impl Fn() -> Instant,
) -> Brightness {
    let mut last = None;
    let mut due = now();
    for n in 0..READ_ATTEMPTS {
        if n != 0 {
            let current = now();
            if current >= end {
                break;
            }
            if current < due {
                wait(due.min(end) - current);
            }
        }
        let started = now();
        if started >= end {
            break;
        }
        // Space read starts. Charging provider time again as sleep can push
        // the tenth observation outside the window. Never catch up in bursts.
        due = started + Duration::from_millis(if n == 0 { 50 } else { 110 });
        if let Some(value) = read() {
            last = Some(value);
        }
        if !ok {
            break;
        }
        // The observation deadline gates new reads. Keep a completed
        // same-panel match even if the clock ticked during that read.
        if last == Some(level) {
            return Brightness::Verified(level);
        }
    }
    Brightness::Uncertain(last)
}

// Only the worker touches COM. The slot never admits a second job before
// receiving the first report, including after a write timeout.
type Work = Box<dyn FnOnce(&mut Option<BrightnessWmi>) -> Report + Send>;
// One auto-reset event per job. On unwind Rust drops fields in declaration
// order: disconnect the last sender *before* waking the resident. On success
// the report has likewise already been enqueued when the guard signals.
struct Reply {
    tx: Sender<Report>,
    wake: Wake,
}
struct Wake(Arc<OwnedHandle>);
impl Drop for Wake {
    fn drop(&mut self) {
        // Both sides own the event until they have finished using it.
        unsafe {
            let _ = SetEvent(HANDLE(self.0.as_raw_handle()));
        }
    }
}
impl Reply {
    fn channel() -> Option<(Self, Receiver<Report>, Arc<OwnedHandle>)> {
        // CreateEventW returns a new, unnamed handle. Transfer ownership once.
        let raw = unsafe { CreateEventW(None, false, false, None) }.ok()?;
        let event = Arc::new(unsafe { OwnedHandle::from_raw_handle(raw.0) });
        let (tx, rx) = mpsc::channel();
        Some((
            Self {
                tx,
                wake: Wake(event.clone()),
            },
            rx,
            event,
        ))
    }
    fn send(self, report: Report) -> bool {
        let sent = self.tx.send(report).is_ok();
        drop(self.tx);
        drop(self.wake);
        sent
    }
}
enum Task {
    Run(Work, Reply),
    Reset,
}
struct Worker {
    tx: Sender<Task>,
    thread: thread::JoinHandle<()>,
    reset: bool,
}
impl Worker {
    fn start() -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("panel-brightness".into())
            .spawn(move || {
                let mut cache = None;
                loop {
                    // Drop the COM session once after a burst. When idle, park
                    // without a periodic wakeup until another request or drain.
                    let task = if cache.is_some() {
                        match rx.recv_timeout(Duration::from_secs(5)) {
                            Ok(task) => task,
                            Err(mpsc::RecvTimeoutError::Timeout) => Task::Reset,
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        }
                    } else {
                        let Ok(task) = rx.recv() else { break };
                        task
                    };
                    match task {
                        Task::Run(work, reply) => {
                            let result = work(&mut cache);
                            if !matches!(result.1, Brightness::Verified(_)) {
                                cache = None;
                            }
                            if !reply.send(result) {
                                break;
                            }
                        }
                        Task::Reset => cache = None,
                    }
                }
            })?;
        Ok(Self {
            tx,
            thread,
            reset: false,
        })
    }
    fn invalidate(&mut self) {
        if !self.reset {
            self.reset = true;
            let _ = self.tx.send(Task::Reset);
        }
    }
}
struct Job {
    gate: Arc<Gate>,
    reply: Receiver<Report>,
    event: Arc<OwnedHandle>,
    write: Option<u8>,
    discard: bool,
}
#[derive(Default)]
pub(crate) struct Slot {
    #[cfg(test)]
    test_io: Option<Sender<Box<dyn FnOnce()>>>,
    worker: Option<Worker>,
    panel: Option<PanelState>,
    job: Option<Job>,
    result: Option<(Option<u8>, Brightness)>,
    reread: bool,
    retry_initial: bool,
    offline: bool,
}
pub(crate) type Shared = Rc<RefCell<Slot>>;
impl Slot {
    pub(crate) fn signal(&self) -> Option<HANDLE> {
        self.job.as_ref().map(|j| HANDLE(j.event.as_raw_handle()))
    }
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.job
            .as_ref()
            .filter(|j| !j.discard && j.write.is_some())
            .map(|j| j.gate.deadline)
    }
    pub(crate) fn initial(&mut self) -> Checked<i32> {
        self.start(None);
        if let Some(signal) = self.signal() {
            if openme_ipc::wait_until(&[signal], INITIAL.as_millis() as u32).is_err() {
                // This job only reads. Retire its wait slot and retain worker
                // ownership until drain, even if the driver is still blocked.
                self.retire_job();
                return Ok(self.take(None).observed());
            }
            self.poll()?;
        }
        if self.busy() {
            self.retry_initial = true;
            return Ok(-1);
        }
        let result = self.take(None).observed();
        if result < 0 && !self.offline {
            self.reread = true;
        }
        Ok(result)
    }
    pub(crate) fn busy(&self) -> bool {
        self.job.is_some()
    }
    pub(crate) fn active(&self) -> bool {
        self.busy() || self.reread || self.result.is_some()
    }
    pub(crate) fn start(&mut self, level: Option<u8>) -> bool {
        if self.offline {
            return false;
        }
        #[cfg(test)]
        if let Some(io) = &self.test_io {
            assert!(!self.busy() && self.result.is_none());
            let (tx, reply, event) = Reply::channel().unwrap();
            let gate = Arc::new(Gate {
                reads: ReadStats::default(),
                state: AtomicU8::new(PREPARING),
                deadline: Instant::now() + WRITE,
            });
            self.job = Some(Job {
                gate,
                reply,
                event,
                write: level,
                discard: false,
            });
            io.send(Box::new(move || {
                assert!(tx.send((None, Brightness::Verified(level.unwrap_or(77)))));
            }))
            .unwrap();
            return true;
        }
        self.submit(level, observe)
    }
    #[cfg(test)]
    pub(crate) fn simulate_io(&mut self) -> Receiver<Box<dyn FnOnce()>> {
        let (tx, rx) = mpsc::channel();
        self.test_io = Some(tx);
        rx
    }
    #[cfg(test)]
    fn spawn(
        &mut self,
        level: Option<u8>,
        work: impl FnOnce(Option<u8>, Option<PanelState>, Arc<Gate>) -> Report + Send + 'static,
    ) -> bool {
        self.submit(level, move |_, level, panel, gate| work(level, panel, gate))
    }
    fn submit(
        &mut self,
        level: Option<u8>,
        work: impl FnOnce(&mut Option<BrightnessWmi>, Option<u8>, Option<PanelState>, Arc<Gate>) -> Report
            + Send
            + 'static,
    ) -> bool {
        if self.busy()
            || self.result.is_some()
            || level.is_some_and(|v| !(10..=100).contains(&v) || self.panel.is_none())
        {
            return false;
        }
        let gate = Arc::new(Gate {
            reads: ReadStats::default(),
            state: AtomicU8::new(PREPARING),
            deadline: Instant::now() + WRITE,
        });
        let panel = self.panel.clone();
        let g = gate.clone();
        if self.worker.is_none() {
            self.worker = Worker::start().ok();
        }
        let Some(worker) = self.worker.as_mut() else {
            return false;
        };
        let Some((tx, reply, event)) = Reply::channel() else {
            return false;
        };
        let task = Task::Run(Box::new(move |cache| work(cache, level, panel, g)), tx);
        // A failed send drops Reply too. poll reports a disconnected channel.
        let _ = worker.tx.send(task);
        worker.reset = false;
        self.job = Some(Job {
            reply,
            event,
            gate,
            write: level,
            discard: false,
        });
        true
    }
    pub(crate) fn interrupt(&mut self) {
        let level = self.job.as_ref().and_then(|j| j.write);
        if let Some(j) = self.job.as_ref().filter(|j| !j.discard) {
            if let Some(target) = j.write {
                j.gate.uncertain(target, None, "interrupted");
            }
        }
        self.invalidate();
        if level.is_some() {
            self.result = Some((level, Brightness::Uncertain(None)));
        }
    }
    pub(crate) fn invalidate(&mut self) {
        self.panel = None;
        self.retry_initial = false;
        self.reread = true;
        self.result = None;
        if let Some(j) = &mut self.job {
            j.gate.cancel();
            j.discard = true;
        }
        if let Some(w) = &mut self.worker {
            w.invalidate();
        }
    }
    pub(crate) fn needs_refresh(&self) -> bool {
        self.reread && !self.busy() && self.result.is_none()
    }
    pub(crate) fn refresh(&mut self) {
        if self.needs_refresh() {
            self.reread = false;
            if !self.start(None) {
                self.result = Some((None, Brightness::Unavailable));
            }
        }
    }
    pub(crate) fn take(&mut self, level: Option<u8>) -> Brightness {
        if self.result.as_ref().is_some_and(|(v, _)| *v == level) {
            return self.result.take().unwrap().1;
        }
        if level.is_some() {
            Brightness::Rejected
        } else {
            Brightness::Unavailable
        }
    }
    pub(crate) fn read_ready(&self) -> bool {
        matches!(self.result, Some((None, _)))
    }
    pub(crate) fn write_ready(&self) -> bool {
        matches!(self.result, Some((Some(_), _)))
    }
    pub(crate) fn poll(&mut self) -> Checked<()> {
        self.poll_at(Instant::now())
    }
    fn retire_job(&mut self) {
        self.panel = None;
        self.retry_initial = false;
        self.reread = false;
        self.offline = true;
        if let Some(j) = self.job.take().filter(|j| !j.discard) {
            j.gate.cancel();
            let outcome = if let Some(target) = j.write {
                j.gate.uncertain(target, None, "worker");
                Brightness::Uncertain(None)
            } else {
                Brightness::Unavailable
            };
            self.result = Some((j.write, outcome));
        }
    }
    fn poll_at(&mut self, now: Instant) -> Checked<()> {
        let Some(j) = &mut self.job else {
            return Ok(());
        };
        let result = match j.reply.try_recv() {
            Ok(report) => report,
            Err(TryRecvError::Disconnected) => {
                self.retire_job();
                return Ok(());
            }
            Err(TryRecvError::Empty) => {
                if !j.discard && j.write.is_some() && now >= j.gate.deadline {
                    j.gate.cancel();
                    if let Some(target) = j.write {
                        j.gate.uncertain(target, None, "deadline");
                    }
                    j.discard = true;
                    self.reread = true;
                    self.panel = None;
                    self.result = Some((j.write, Brightness::Uncertain(None)));
                    if let Some(w) = &mut self.worker {
                        w.invalidate();
                    }
                }
                return Ok(());
            }
        };
        let j = self.job.take().unwrap();
        if !j.discard {
            if let (Some(target), Brightness::Uncertain(value)) = (j.write, result.1) {
                j.gate.uncertain(
                    target,
                    value,
                    if result.0.is_some() {
                        "readback"
                    } else {
                        "identity"
                    },
                );
            }
            self.panel = result.0;
            // A real same-panel observation can settle the slider even when
            // the write failed. Do not occupy the slot with a redundant read.
            let observed = self.panel.is_some()
                && matches!(
                    result.1,
                    Brightness::Verified(0..=100) | Brightness::Uncertain(Some(0..=100))
                );
            if (j.write.is_some() || self.retry_initial) && !observed {
                self.reread = true;
            }
            self.retry_initial = false;
            self.result = Some((j.write, result.1));
        }
        Ok(())
    }
    pub(crate) fn drain(&mut self) {
        self.invalidate();
        if let Some(w) = self.worker.take() {
            drop(w.tx);
            let _ = w.thread.join();
        }
        self.job = None;
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        self.drain();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    #[test]
    fn fast_panel_resolves_only_the_verified_monitor_path() {
        let panel = || PanelRead {
            width: 1920,
            height: 1080,
            hertz: 165,
            rates: vec![165],
            device: "LCD".into(),
            panel: "BOE0A1F".into(),
            monitor_path: r"\\?\DISPLAY#BOE0A1F#Internal".into(),
            instance: None,
            source_adapter: Default::default(),
            target_adapter: Default::default(),
        };
        let p = PanelState::resolve(
            panel(),
            |path| {
                assert_eq!(path, r"\\?\DISPLAY#BOE0A1F#Internal");
                Some(r"DISPLAY\BOE0A1F\Internal".into())
            },
            Some(true),
        )
        .unwrap();
        assert!(matches_wmi_instance(
            r"DISPLAY\BOE0A1F\INTERNAL_0",
            &p.instance
        ));
        assert_eq!(p.path, r"\\?\display#boe0a1f#internal");
        assert!(p.same_route(&panel(), Some(true)));
        assert!(!p.same_route(&panel(), Some(false)));
        assert!(!p.same_route(&panel(), None));
        for i in 0..6 {
            let mut changed = panel();
            match i {
                0 => changed.device.push('2'),
                1 => changed.monitor_path.push('2'),
                2 => changed.source_adapter.HighPart += 1,
                3 => changed.target_adapter.LowPart += 1,
                4 => changed.width += 1,
                _ => changed.height += 1,
            }
            assert!(!p.same_route(&changed, Some(true)));
        }
        assert!(
            PanelState::resolve(panel(), |_| Some(r"SWD\BOE0A1F\1".into()), Some(true)).is_err()
        );
        let mut stale = panel();
        stale.instance = Some("external".into());
        assert!(PanelState::resolve(stale, |_| None, Some(true)).is_err());
        assert!(PanelState::resolve(panel(), |_| Some(String::new()), Some(true)).is_err());
        let mut missing = panel();
        missing.monitor_path.clear();
        assert!(PanelState::resolve(missing, |_| panic!("empty path"), Some(true)).is_err());
    }
    #[test]
    fn bounded_confirmation_requires_real_stable_steps_and_a_known_baseline() {
        use std::cell::Cell;
        for (case, old, observed, expected) in [
            ("exact", None, 42, Brightness::Verified(42)),
            ("up", Some(50), 43, Brightness::Verified(43)),
            ("down", Some(20), 41, Brightness::Verified(41)),
            ("unchanged", Some(41), 41, Brightness::Uncertain(Some(41))),
            ("swallowed", Some(66), 66, Brightness::Uncertain(Some(66))),
            ("no-before", None, 41, Brightness::Uncertain(None)),
            ("undeclared", Some(50), 41, Brightness::Uncertain(None)),
            ("wide", Some(50), 44, Brightness::Uncertain(None)),
            ("transient", Some(50), 41, Brightness::Uncertain(None)),
            ("interrupted", Some(50), 50, Brightness::Uncertain(None)),
            ("fault", Some(50), 41, Brightness::Uncertain(None)),
            ("cancel", Some(50), 41, Brightness::Uncertain(None)),
            ("method failed", Some(50), 50, Brightness::Uncertain(None)),
            ("no read", Some(50), 41, Brightness::Uncertain(None)),
        ] {
            let start = Instant::now();
            let time = Cell::new(start);
            let gate = Gate {
                reads: ReadStats::default(),
                state: AtomicU8::new(PREPARING),
                deadline: start + WRITE,
            };
            gate.issue().unwrap();
            assert!(gate.complete(case != "method failed"));
            let mut reads = 0;
            let actual = confirm_write(
                &gate,
                42,
                old,
                |end| {
                    assert_eq!(end, start + Duration::from_millis(1000));
                    reads += 1;
                    if case == "cancel" {
                        gate.cancel();
                    }
                    let sample = match case {
                        "no read" => None,
                        "transient" if reads == READ_ATTEMPTS - 1 => Some(48),
                        "interrupted" if reads == 2 => None,
                        _ => Some(observed),
                    };
                    let steps: &[u8] = if case == "undeclared" {
                        &[]
                    } else {
                        &[41, 42, 43, 44]
                    };
                    (
                        sample,
                        sample.is_some_and(|v| adjacent_level(steps, 42, 42, v)),
                        case != "fault",
                    )
                },
                |delay| time.set(time.get() + delay),
                || time.get(),
            );
            assert_eq!(actual, expected, "{case}");
            if matches!(case, "exact" | "method failed" | "cancel") {
                assert_eq!((reads, time.get()), (1, start));
            } else {
                assert_eq!(reads, READ_ATTEMPTS);
                assert!(time.get() <= start + READBACK);
            }
            assert_eq!(gate.state.load(Ordering::Acquire) & REISSUED, 0);
        }
    }
    #[test]
    fn cancellation_before_or_after_method_completion_blocks_reissue() {
        for during in [true, false] {
            let gate = Gate {
                reads: ReadStats::default(),
                state: AtomicU8::new(PREPARING),
                deadline: Instant::now() + WRITE,
            };
            gate.issue().unwrap();
            if during {
                gate.cancel();
            }
            assert!(gate.complete(true));
            if !during {
                gate.cancel();
            }
            assert!(gate.issue().is_err());
            assert_eq!(gate.state.load(Ordering::Acquire), METHOD_OK | CANCELLED);
        }
    }
    #[test]
    fn verified_paths_reuse_and_fail_over_only_for_reads() {
        let mut paths = Paths::default();
        assert_eq!(
            paths
                .method(|| Ok(BSTR::from("method")))
                .unwrap()
                .to_string(),
            "method"
        );
        assert_eq!(
            paths
                .method(|| panic!("repeat methods query"))
                .unwrap()
                .to_string(),
            "method"
        );
        assert_eq!(
            paths.read(|_| panic!(), || Ok((12, Some(BSTR::from("screen"))))),
            Ok(12)
        );
        assert_eq!(
            paths.read(
                |path| {
                    assert_eq!(path.to_string(), "screen");
                    Ok(47)
                },
                || panic!("unnecessary WQL")
            ),
            Ok(47)
        );
        assert!(BrightnessWmi::active_match(true, "INTERNAL_0", "internal"));
        assert!(!BrightnessWmi::active_match(
            false,
            "internal_0",
            "internal"
        ));
        assert!(!BrightnessWmi::active_match(true, "other_0", "internal"));
        assert_eq!(
            paths.read(
                |_| Err("inactive".into()),
                || Ok((62, Some(BSTR::from("other"))))
            ),
            Ok(62)
        );
        assert!(paths.fault && paths.brightness.is_none() && paths.method.is_none());
        assert!(paths
            .read::<u8>(|_| panic!("stale path"), || Err("missing".into()))
            .is_err());
    }
    #[test]
    fn wmi_enumeration_charges_every_row_to_the_same_write_window() {
        let start = Instant::now();
        let deadline = Some(start + WRITE);
        assert_eq!(next_timeout(None, start), Ok(1000));
        assert_eq!(next_timeout(deadline, start), Ok(1000));
        assert_eq!(
            next_timeout(deadline, start + Duration::from_millis(1001)),
            Ok(599)
        );
        assert!(next_timeout(deadline, start + WRITE - Duration::from_micros(500)).is_err());
        assert!(next_timeout(deadline, start + WRITE).is_err());
    }
    #[test]
    fn completed_read_at_deadline_counts_but_no_new_read_may_start() {
        use std::cell::Cell;
        let start = Instant::now();
        let end = start + Duration::from_secs(1);
        for (ok, level, outcome) in [
            (true, 42, Brightness::Verified(42)),
            (false, 42, Brightness::Uncertain(Some(42))),
            (true, 41, Brightness::Uncertain(Some(41))),
        ] {
            let now = Cell::new(start);
            let actual = readback_at(
                ok,
                42,
                end,
                || {
                    assert!(now.get() < end);
                    now.set(end);
                    Some(level)
                },
                |_| panic!("expired retry"),
                || now.get(),
            );
            assert_eq!(actual, outcome);
        }
        assert_eq!(
            readback_at(true, 42, end, || panic!("late read"), |_| panic!(), || end),
            Brightness::Uncertain(None)
        );
        let now = Cell::new(start);
        let mut intervals = vec![];
        let mut reads = 0;
        let result = readback_at(
            true,
            42,
            start + Duration::from_millis(190),
            || {
                reads += 1;
                Some(20)
            },
            |d| {
                intervals.push(d.as_millis());
                now.set(now.get() + d)
            },
            || now.get(),
        );
        assert_eq!(intervals, [50, 110, 30]);
        assert_eq!(reads, 3);
        assert_eq!(result, Brightness::Uncertain(Some(20)));
    }
    fn panel() -> PanelState {
        PanelState {
            device: "LCD".into(),
            path: "path".into(),
            instance: "internal".into(),
            source: (1, 2),
            target: (3, 4),
            size: (1920, 1080),
            ac: true,
        }
    }
    fn finish(slot: &mut Slot) {
        let event = slot.signal().unwrap();
        assert_eq!(openme_ipc::wait_until(&[event], 5000).unwrap(), Some(0));
        assert_eq!(openme_ipc::wait_until(&[event], 0).unwrap(), None);
        slot.poll().unwrap();
        assert!(!slot.busy() && slot.signal().is_none());
    }
    #[test]
    fn worker_unwind_disconnects_before_wake() {
        let mut s = Slot::default();
        assert!(s.spawn(None, |_, _, _| panic!("injected LCD failure")));
        let signal = s.signal().unwrap();
        assert_eq!(openme_ipc::wait_until(&[signal], 5000).unwrap(), Some(0));
        assert_eq!(s.poll(), Ok(()));
        assert!(matches!(s.take(None), Brightness::Unavailable));
        assert!(!s.active() && !s.start(None));
        assert!(s.signal().is_none());
    }
    #[test]
    fn q61_brightness_worker_loss_never_confirms_or_replays_a_write() {
        let mut s = Slot::default();
        s.panel = Some(panel());
        assert!(s.spawn(Some(50), |_, _, _| panic!("injected write loss")));
        assert_eq!(
            openme_ipc::wait_until(&[s.signal().unwrap()], 5000).unwrap(),
            Some(0)
        );
        s.poll().unwrap();
        assert!(matches!(s.take(Some(50)), Brightness::Uncertain(None)));
        assert!(!s.active() && !s.start(Some(50)) && s.panel.is_none());
    }
    #[test]
    fn timed_out_write_keeps_completion_and_immediately_releases_reread() {
        let mut s = Slot::default();
        s.panel = Some(panel());
        let (tx, rx) = mpsc::channel();
        assert!(s.spawn(Some(50), move |_, _, gate| {
            let _ = rx.recv();
            assert!(gate.issue().is_err());
            (None, Brightness::Verified(50))
        }));
        let end = s.deadline().unwrap();
        s.poll_at(end).unwrap();
        assert_eq!(s.take(Some(50)), Brightness::Uncertain(None));
        assert!(s.deadline().is_none());
        assert_eq!(
            openme_ipc::wait_until(&[s.signal().unwrap()], 0).unwrap(),
            None
        );
        s.poll_at(end).unwrap();
        assert!(!s.write_ready());
        tx.send(()).unwrap();
        finish(&mut s);
        let io = s.simulate_io();
        s.refresh();
        assert!(s.deadline().is_none());
        io.try_recv().unwrap()();
        finish(&mut s);
        assert_eq!(s.take(None), Brightness::Verified(77));
    }
    #[test]
    fn unique_internal_instance_and_identity() {
        for name in ["Internal", "internal_0", "INTERNAL_132"] {
            assert!(matches_wmi_instance(name, "internal"));
        }
        for name in [
            "other_0",
            "internal_a",
            "internal_",
            "internal_0_1",
            "internal1",
        ] {
            assert!(!matches_wmi_instance(name, "internal"));
        }
        let mut changed = panel();
        changed.ac = false;
        assert_ne!(changed, panel());
        changed = panel();
        changed.target.0 += 1;
        assert_ne!(changed, panel());
        let mut slot = Slot::default();
        assert!(!slot.spawn(Some(50), |_, _, _| panic!("unobserved panel")));
    }
    #[test]
    fn same_thread_serializes_rapid_writes_and_invalidates_before_reuse() {
        let mut slot = Slot::default();
        slot.panel = Some(panel());
        let (tx, rx) = mpsc::channel();
        for level in [11, 93, 21, 88, 98, 100] {
            let tx = tx.clone();
            assert!(slot.spawn(Some(level), move |v, p, gate| {
                assert_eq!(v, Some(level));
                gate.issue().unwrap();
                tx.send(thread::current().id()).unwrap();
                (p, Brightness::Verified(level))
            }));
            finish(&mut slot);
            assert_eq!(slot.take(Some(level)), Brightness::Verified(level));
        }
        let id = rx.recv().unwrap();
        assert!(rx.try_iter().all(|v| v == id));
        slot.invalidate();
        assert!(slot.worker.as_ref().unwrap().reset);
        assert!(!slot.spawn(Some(52), |_, _, _| panic!("stale panel")));
        assert!(slot.spawn(None, |_, p, _| {
            assert!(p.is_none());
            (Some(panel()), Brightness::Verified(50))
        }));
        finish(&mut slot);
        assert_eq!(slot.take(None), Brightness::Verified(50));
        assert!(!slot.worker.as_ref().unwrap().reset);
        slot.drain();
        assert!(slot.worker.is_none());
    }
    #[test]
    fn observed_mismatch_stays_uncertain_and_leaves_slot_free() {
        let mut slot = Slot::default();
        slot.panel = Some(panel());
        assert!(slot.spawn(Some(99), |_, p, gate| {
            gate.issue().unwrap();
            (p, Brightness::Uncertain(Some(93)))
        }));
        finish(&mut slot);
        assert_eq!(slot.take(Some(99)), Brightness::Uncertain(Some(93)));
        assert!(!slot.active());
    }
    #[test]
    fn steps_are_bounded_and_never_select_black() {
        assert!(!adjacent_level(&[9, 10], 10, 10, 9));
        assert!(!adjacent_level(&[50, 51], 30, 50, 51));
        assert!(!adjacent_level(&[40, 42], 42, 42, 41));
        let full = (0..=100).collect::<Vec<u8>>();
        for v in 10..=100 {
            assert_eq!(supported_level(&full, v), Some(v));
            assert_eq!(supported_level(&[], v), Some(v));
        }
        assert_eq!(supported_level(&[0, 9, 20, 50, 60, 100], 10), Some(20));
        assert_eq!(supported_level(&[60, 50], 55), Some(50));
        assert_eq!(supported_level(&[0, 100, 90], 93), Some(90));
        assert_eq!(supported_level(&[0, 8], 10), None);
        assert_eq!(supported_level(&[20, 255], 20), None);
        assert_eq!(supported_level(&full, 9), None);
    }
    #[test]
    fn q56_provider_latency_does_not_displace_the_last_read() {
        use std::cell::Cell;
        let start = Instant::now();
        for (last, expected) in [
            (42, Brightness::Verified(42)),
            (40, Brightness::Uncertain(Some(40))),
            (41, Brightness::Uncertain(None)),
        ] {
            let gate = Gate {
                state: AtomicU8::new(METHOD_OK),
                deadline: start + WRITE,
                reads: ReadStats::default(),
            };
            let clock = Cell::new(start);
            let mut stamps = vec![];
            let result = confirm_write(
                &gate,
                42,
                Some(40),
                |end| {
                    assert!(clock.get() < end);
                    stamps.push((clock.get() - start).as_millis());
                    clock.set(clock.get() + Duration::from_millis(12));
                    let level = if stamps.len() == 10 { last } else { 40 };
                    (Some(level), level == 41, true)
                },
                |d| clock.set(clock.get() + d),
                || clock.get(),
            );
            assert_eq!(result, expected);
            assert_eq!(stamps, [0, 50, 160, 270, 380, 490, 600, 710, 820, 930]);
            assert_eq!(gate.state.load(Ordering::Acquire), METHOD_OK);
        }
    }
    #[test]
    fn q56_incomplete_window_cannot_authorize_retry_or_rounding() {
        use std::cell::Cell;
        for value in [40, 41] {
            let start = Instant::now();
            let clock = Cell::new(start);
            let gate = Gate {
                state: AtomicU8::new(METHOD_OK),
                deadline: start + WRITE,
                reads: ReadStats::default(),
            };
            let result = confirm_write(
                &gate,
                42,
                Some(40),
                |end| {
                    assert!(clock.get() < end);
                    clock.set(clock.get() + Duration::from_millis(500));
                    (Some(value), value == 41, true)
                },
                |d| clock.set(clock.get() + d),
                || clock.get(),
            );
            assert_eq!(gate.reads.attempts.load(Ordering::Relaxed), 2);
            assert_eq!(result, Brightness::Uncertain(None));
        }
    }
    #[test]
    fn delayed_level_confirms_immediately_on_each_late_sample() {
        use std::cell::Cell;
        for hit in 6..=10 {
            let start = Instant::now();
            let now = Cell::new(start);
            let gate = Gate {
                state: AtomicU8::new(METHOD_OK),
                deadline: start + WRITE,
                reads: ReadStats::default(),
            };
            let mut attempts = 0;
            let result = confirm_write(
                &gate,
                42,
                Some(30),
                |_| {
                    attempts += 1;
                    (Some(if attempts == hit { 42 } else { 30 }), false, true)
                },
                |d| now.set(now.get() + d),
                || now.get(),
            );
            assert_eq!(result, Brightness::Verified(42));
            assert_eq!(attempts, hit);
            assert_eq!(
                now.get() - start,
                Duration::from_millis(50 + (hit - 2) * 110)
            );
            assert_eq!(gate.reads.valid.load(Ordering::Relaxed), hit as u8);
        }
    }
    #[test]
    fn slow_fade_has_a_bounded_tail_and_never_confirms_an_approximation() {
        use std::cell::Cell;
        let start = Instant::now();
        let deadline = start + WRITE;
        for (delay, final_read, count, expected) in [
            (0, 42, 10, Brightness::Verified(42)),
            (0, 41, 10, Brightness::Uncertain(Some(41))),
            (1500, 42, 2, Brightness::Uncertain(Some(40))),
            (1600, 42, 0, Brightness::Uncertain(None)),
        ] {
            let time = Cell::new(start + Duration::from_millis(delay));
            let end = readback_end(time.get(), deadline);
            assert!(end <= deadline);
            let mut reads = 0;
            let actual = readback_at(
                true,
                42,
                end,
                || {
                    assert!(time.get() < end);
                    reads += 1;
                    Some(if reads == READ_ATTEMPTS {
                        final_read
                    } else {
                        40
                    })
                },
                |step| time.set(time.get() + step),
                || time.get(),
            );
            assert_eq!(reads, count);
            assert_eq!(actual, expected);
            assert!(time.get() <= deadline);
            if delay == 0 {
                assert_eq!(time.get() - start, Duration::from_millis(930));
            }
        }
    }
    #[test]
    fn transient_wmi_loss_and_fade_retry_reads_only() {
        let start = Instant::now();
        let mut seq = [None, Some(93), None, Some(91), Some(90)].into_iter();
        assert_eq!(
            readback_at(
                true,
                90,
                start + Duration::from_secs(1),
                || seq.next().unwrap(),
                |_| {},
                || start
            ),
            Brightness::Verified(90)
        );
        let mut stale = Some(93);
        assert_eq!(
            readback_at(
                true,
                90,
                start + Duration::from_secs(1),
                || stale.take(),
                |_| {},
                || start
            ),
            Brightness::Uncertain(Some(93))
        );
        assert_eq!(
            readback_at(
                false,
                90,
                start + Duration::from_secs(1),
                || Some(90),
                |_| panic!(),
                || start
            ),
            Brightness::Uncertain(Some(90))
        );
    }
    #[test]
    fn only_one_worker_and_no_late_issue_or_replay() {
        let mut slot = Slot::default();
        let (tx, rx) = mpsc::channel();
        assert!(slot.spawn(None, move |_, _, _| {
            rx.recv().unwrap();
            (Some(panel()), Brightness::Verified(0))
        }));
        assert!(!slot.spawn(None, |_, _, _| panic!("overlap")));
        tx.send(()).unwrap();
        finish(&mut slot);
        assert_eq!(slot.take(None), Brightness::Verified(0));
        assert!(!slot.spawn(Some(9), |_, _, _| panic!("unsafe level")));
        let (tx, rx) = mpsc::channel();
        assert!(slot.spawn(Some(50), move |_, _, g| {
            rx.recv().unwrap();
            assert!(g.issue().is_err());
            (None, Brightness::Verified(50))
        }));
        slot.interrupt();
        assert_eq!(slot.take(Some(50)), Brightness::Uncertain(None));
        assert!(!slot.spawn(None, |_, _, _| panic!("overlap")));
        tx.send(()).unwrap();
        finish(&mut slot);
        assert_eq!(slot.take(Some(50)), Brightness::Rejected);
        assert!(slot.reread);
        let gate = Gate {
            reads: ReadStats::default(),
            state: AtomicU8::new(PREPARING),
            deadline: Instant::now(),
        };
        assert!(gate.issue().is_err());
    }
    #[test]
    fn issued_job_stays_owned_through_drain() {
        let mut slot = Slot::default();
        slot.panel = Some(panel());
        let (tx, rx) = mpsc::channel();
        let (done, wait) = mpsc::channel();
        assert!(slot.spawn(Some(20), move |_, p, g| {
            g.issue().unwrap();
            tx.send(()).unwrap();
            wait.recv().unwrap();
            assert_eq!(g.state.load(Ordering::Acquire), ISSUED | CANCELLED);
            assert!(g.issue().is_err());
            (p, Brightness::Verified(20))
        }));
        rx.recv().unwrap();
        slot.interrupt();
        assert!(slot.busy());
        done.send(()).unwrap();
        slot.drain();
        assert!(!slot.busy());
        assert!(!slot.write_ready());
    }
    #[test]
    fn failed_method_never_confirmed_and_only_reads_repeat() {
        let end = Instant::now() + Duration::from_secs(1);
        assert_eq!(
            readback(false, 42, end, || Some(42), |_| panic!()),
            Brightness::Uncertain(Some(42))
        );
        let mut calls = 0;
        assert_eq!(
            readback(
                true,
                42,
                end,
                || {
                    calls += 1;
                    Some(30)
                },
                |_| {}
            ),
            Brightness::Uncertain(Some(30))
        );
        assert_eq!(calls, READ_ATTEMPTS);
        assert_eq!(
            readback(true, 42, end, || Some(42), |_| panic!()),
            Brightness::Verified(42)
        );
        assert_eq!(
            readback(true, 42, end, || None, |_| {}),
            Brightness::Uncertain(None)
        );
    }
}
