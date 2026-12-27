//! Two one-shot deadlines per hover. No panel lease, timer thread or persistent GPU reader.
use super::*;
use crate::platform::{cpu_times, online};
use openrevo_readonly::native_metrics::{GpuFields, GpuReader, GpuSample};
use std::time::{Duration, Instant};
const WINDOW: Duration = Duration::from_millis(350);
const TTL: Duration = Duration::from_secs(5);
type Scope = (usize, usize, u64);
#[derive(Default)]
pub(super) struct Hover {
    pending: Option<(Instant, Scope, Option<[u64; 3]>)>,
    detail: Option<(Instant, Scope, String)>,
    board: Option<(Instant, BoardFrame)>,
}
impl Hover {
    pub(super) fn remember(&mut self, frame: BoardFrame) {
        self.board = Some((Instant::now(), frame));
    }
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.pending
            .map(|p| p.0 + WINDOW)
            .or_else(|| self.detail.as_ref().map(|p| p.0 + TTL))
    }
    fn cached(&self, now: Instant, key: Scope, fans: bool) -> Option<BoardValues> {
        let (at, b) = self.board?;
        (now.checked_duration_since(at)? < Duration::from_secs(1)
            && (b.mode, b.running, b.epoch) == key
            && b.ack.fields.has(Demand::CPU_TEMP)
            && (!fans || b.ack.fields.has(Demand::SECOND_FAN)))
        .then_some(b.values)
    }
}
fn usage(a: [u64; 3], b: [u64; 3]) -> Option<u32> {
    let idle = b[0].checked_sub(a[0])?;
    let total = b[1]
        .checked_sub(a[1])?
        .checked_add(b[2].checked_sub(a[2])?)?;
    let busy = total.checked_sub(idle)?;
    (total > 0)
        .then(|| ((u128::from(busy) * 100 + u128::from(total) / 2) / u128::from(total)) as u32)
}
fn gpu_sample(
    allowed: bool,
    mut device: impl FnMut() -> Option<(u64, bool)>,
    read: impl FnOnce() -> GpuSample,
) -> Option<GpuSample> {
    if !allowed {
        return None;
    }
    let before = device().filter(|(_, active)| *active)?;
    let sample = read();
    (device() == Some(before)).then_some(sample)
}
fn render(temp: Option<u16>, load: Option<u32>, gpu: Option<GpuSample>, discrete: bool) -> String {
    let field =
        |v: Option<u32>, unit: &str| v.map_or_else(|| "—".to_owned(), |n| format!("{n}{unit}"));
    let line = |t: Option<u32>, u: Option<u32>| {
        format!(
            "{} · 占用 {}",
            field(t.filter(|n| (1..=124).contains(n)), "°C"),
            field(u.filter(|n| *n <= 100), "%")
        )
    };
    let mut text = format!("\nCPU {}", line(temp.map(u32::from), load));
    if let Some(g) = gpu {
        text.push_str(&format!("\nGPU {}", line(g.temperature, g.usage)))
    } else if discrete {
        text.push_str("\nGPU —（未读取）")
    }
    text
}
impl<B: Backend, S: System> Runtime<B, S> {
    fn hover_scope(&self) -> Option<Scope> {
        let s = self.current().ok()?;
        (s.options.resident.live
            && (s.switching.status.confirmed() || s.panel_route.is_some_and(|r| r.wmi()))
            && self.can_refresh()
            && matches!(self.phase, Phase::Idle | Phase::Panel)
            && self.display.as_ref().is_none_or(|d| !d.borrow().busy()))
        .then_some((s.mode, s.prefs.running_gpu, s.switching.epoch))
    }
    pub(crate) fn begin_hover(&mut self) {
        let now = Instant::now();
        if self.telemetry.pending.is_some()
            || self
                .telemetry
                .detail
                .as_ref()
                .is_some_and(|p| now < p.0 + TTL)
        {
            return;
        }
        if let Some(key) = self.hover_scope() {
            self.telemetry.detail = None;
            self.telemetry.pending = Some((now, key, cpu_times()));
        }
    }
    pub(crate) fn hover_detail(&mut self) -> Option<String> {
        if self.telemetry.deadline().is_none() {
            return None;
        }
        let Some(key) = self.hover_scope() else {
            self.telemetry = Hover::default();
            return None;
        };
        let now = Instant::now();
        if let Some((at, k, a)) = self.telemetry.pending {
            if k != key || now >= at + TTL {
                self.telemetry = Hover::default();
                return None;
            }
            if now < at + WINDOW {
                return None;
            }
            self.telemetry.pending = None;
            let load = a.and_then(|a| usage(a, cpu_times()?));
            let s = self.current().ok()?;
            let discrete = !s.declarative && s.tuning_access().discrete;
            let fans = discrete
                && s.gpu == s.prefs.running_gpu
                && s.fans == FanTopology::Dual
                && online() == Some(true);
            let board = self
                .telemetry
                .cached(now, key, fans)
                .or_else(|| self.core().ok()?.tray_board(fans).ok())
                .unwrap_or_default();
            let gpu = gpu_sample(
                fans && matches!(board.rpm[1], Some(1..=65534)) && online() == Some(true),
                openme_ipc::discrete_state,
                || GpuReader::with_presence_probe(openme_ipc::discrete_awake).read(GpuFields::TRAY),
            );
            let text = render(board.cpu_temp, load, gpu, discrete);
            self.telemetry.detail = Some((at, k, text));
        }
        let (at, k, text) = self.telemetry.detail.as_ref()?;
        if *k == key && Instant::now() < *at + TTL {
            return Some(text.clone());
        }
        self.telemetry.detail = None;
        None
    }
}
#[test]
fn q44_cpu_deltas_and_unknowns() {
    assert_eq!(usage([0; 3], [6, 7, 3]), Some(40));
    assert_eq!(usage([0; 3], [5, 5, 0]), Some(0));
    for times in [[0; 3], [12, 7, 3]] {
        assert_eq!(usage([0; 3], times), None)
    }
    assert_eq!(usage([4, 5, 6], [3, 7, 8]), None);
    assert_eq!(render(Some(125), Some(0), None, false), "\nCPU — · 占用 0%");
    let sample = GpuSample {
        temperature: Some(55),
        usage: Some(101),
        ..Default::default()
    };
    assert_eq!(
        render(Some(42), None, Some(sample), true),
        "\nCPU 42°C · 占用 —\nGPU 55°C · 占用 —"
    );
}
#[test]
fn q44_no_gpu_probe_without_authority_or_d0() {
    assert!(gpu_sample(false, || panic!(), || panic!()).is_none());
    for d in [None, Some((9, false))] {
        assert!(gpu_sample(true, || d, || panic!()).is_none());
    }
    let mut d = [Some((1, true)), Some((2, true))].into_iter();
    assert!(gpu_sample(true, || d.next().unwrap(), GpuSample::default).is_none());
    assert!(gpu_sample(true, || Some((1, true)), GpuSample::default).is_some());
}
