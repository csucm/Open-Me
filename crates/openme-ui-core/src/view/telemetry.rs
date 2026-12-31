use super::mini::reading;
// UI-thread telemetry. Live slots point into the retained command stream, including
// its original clip stack and overlays. No layout or input state is touched here.
use super::*;
use crate::controls::Damage;
use std::cell::Cell;
thread_local! { static COUNTS:Cell<(u64,u64)>=const{Cell::new((0,0))}; }
pub fn layout_counts() -> (u64, u64) {
    COUNTS.with(Cell::get)
}
pub(super) fn count_layout() {
    COUNTS.with(|c| {
        let (a, b) = c.get();
        c.set((a + 1, b));
    })
}
pub(super) fn count_grid() {
    COUNTS.with(|c| {
        let (a, b) = c.get();
        c.set((a, b + 1));
    })
}

const N: usize = 60;
#[derive(Clone, PartialEq)]
struct Ring {
    points: [Option<u16>; N],
    // One bit per skipped time slot, never a sensor value.
    joins: u64,
    end: Option<u64>,
}
impl Default for Ring {
    fn default() -> Self {
        Self {
            points: [None; N],
            joins: 0,
            end: None,
        }
    }
}
impl Ring {
    fn push(&mut self, t: u64, value: Option<u16>) {
        if let Some(prev) = self.end {
            if t < prev {
                return;
            }
            if t - prev >= N as u64 {
                self.points.fill(None);
                self.joins = 0;
            } else {
                for n in prev + 1..t {
                    self.points[n as usize % N] = None;
                    self.joins &= !(1 << (n as usize % N));
                }
            }
        }
        self.joins &= !(1 << (t as usize % N));
        self.end = Some(t);
        self.points[t as usize % N] = value;
    }
}
#[derive(Clone, Copy)]
pub(super) enum Series {
    Cpu,
    Gpu,
    Vram,
    CpuFan,
    SecondFan,
}
impl Series {
    pub(super) const OVERVIEW: [Self; 3] = [Self::Cpu, Self::Gpu, Self::Vram];
    pub(super) const FANS: [Self; 2] = [Self::CpuFan, Self::SecondFan];

    pub(super) fn pen(self, s: &State) -> (u32, f32) {
        let c = s.palette();
        let cpu = matches!(self, Self::Cpu | Self::CpuFan);
        let ink = match (s.contrast, cpu, s.dark) {
            (true, true, _) => c.text,
            (true, false, _) | (false, true, _) => c.accent,
            (false, false, _) if s.integrated && matches!(self, Self::SecondFan) => {
                if s.dark {
                    0x4dd4b8
                } else {
                    0x0d8a72
                }
            }
            (false, false, true) => 0xc5a4ff,
            (false, false, false) => 0x8042c8,
        };
        (ink, if s.contrast { 2. } else { 1.5 })
    }
}
#[derive(Default, Clone, PartialEq)]
pub struct Trends([Ring; 5]);
impl Trends {
    /// Only the first confirmed sample after a custom transition may link
    /// across one missed timer slot. Leave the raw observation absent.
    pub fn join_custom_transition(&mut self) {
        for ring in &mut self.0 {
            let Some(end) = ring.end.filter(|t| *t >= 2) else {
                continue;
            };
            let slot = |ago: u64| ((end - ago) % N as u64) as usize;
            if ring.points[slot(0)].is_some()
                && ring.points[slot(1)].is_none()
                && ring.points[slot(2)].is_some()
            {
                ring.joins |= 1 << slot(1);
            }
        }
    }
    pub fn retain(&mut self, fields: Demand) {
        for (r, f) in self.0.iter_mut().zip([
            Demand::CPU_METRICS,
            Demand::GPU_METRICS,
            Demand::VRAM,
            Demand::CPU_FAN,
            Demand::SECOND_FAN,
        ]) {
            if !fields.has(f) {
                *r = Ring::default();
            }
        }
    }
    pub fn push(&mut self, t: u64, data: &Readings) {
        let data = data.displayed();
        for (i, (r, v)) in self
            .0
            .iter_mut()
            .zip(
                data.watts
                    .into_iter()
                    .chain([data.memory.percent()])
                    .chain(data.rpm),
            )
            .enumerate()
        {
            // A missing observation is a gap. Only loss of permission clears a ring.
            // Only the two visual series have a zero baseline while asleep.
            let sleeping = matches!(i, 1 | 2) && data.gpu_display == GpuDisplay::Sleeping;
            r.push(t, if sleeping { Some(0) } else { v });
        }
    }
}
// Treat the fan chart as one retained command and one damage rectangle.
#[derive(Clone, PartialEq)]
pub(super) struct Plot {
    primary: Trace,
    secondary: Option<Trace>,
}
pub(super) type Areas = [Option<ID2D1PathGeometry>; 2];
impl Plot {
    fn new(s: &State, kind: Chart, r: Box2, scale: f32) -> Self {
        let trace = |series| Trace::new(s, series, r, scale);
        match kind {
            Chart::Overview(series) => Self {
                primary: trace(series),
                secondary: None,
            },
            Chart::Fans => Self {
                primary: trace(Series::CpuFan),
                secondary: (s.rpm_count() == 2).then(|| trace(Series::SecondFan)),
            },
        }
    }
    pub(super) unsafe fn areas(&self, rt: &ID2D1RenderTarget, r: Box2) -> Result<Areas> {
        let first = self.primary.area(rt, r)?;
        let second = match &self.secondary {
            Some(trace) => trace.area(rt, r)?,
            None => None,
        };
        Ok([first, second])
    }
    pub(super) unsafe fn draw(
        &self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        r: Box2,
        areas: Option<&Areas>,
    ) {
        rt.PushAxisAlignedClip(&r.rect(), D2D1_ANTIALIAS_MODE_ALIASED);
        if let Some(paths) = areas {
            let traces = std::iter::once(&self.primary).chain(self.secondary.iter());
            for (trace, path) in traces.zip(paths) {
                if let Some(path) = path {
                    brush.SetColor(&color(
                        trace.ink,
                        if self.secondary.is_some() { 0.08 } else { 0.10 },
                    ));
                    rt.FillGeometry(path, brush, None);
                }
            }
        }
        self.primary.lines(rt, brush, r, self.secondary.as_ref(), 0);
        if let Some(gpu) = &self.secondary {
            gpu.lines(rt, brush, r, Some(&self.primary), 1);
        }
        rt.PopAxisAlignedClip();
    }
}

// Quantize Y to physical pixels before comparison. X is fixed by the slot.
#[derive(Clone, PartialEq)]
struct Trace {
    y: [Option<i32>; N],
    joins: u64,
    scale: f32,
    stroke: f32,
    ink: u32,
    fill: bool,
}
impl Trace {
    fn new(s: &State, series: Series, r: Box2, scale: f32) -> Self {
        let ring = &s.trends.0[series as usize];
        let (ink, stroke) = series.pen(s);
        let limit = match series {
            Series::Cpu | Series::Gpu => ring
                .points
                .iter()
                .flatten()
                .copied()
                .max()
                .unwrap_or(0)
                .max(30),
            Series::Vram => 100,
            Series::CpuFan | Series::SecondFan => 5500,
        };
        let y = std::array::from_fn(|n| {
            let index = ring.end?.checked_sub((N - 1 - n) as u64)?;
            let value = ring.points[index as usize % N]?;
            let distance = limit.saturating_sub(value) as f32 / limit as f32;
            Some(((r.h - stroke) * distance * scale).round() as i32)
        });
        let mut joins = 0;
        if ring.joins != 0 {
            for i in 1..N - 1 {
                if y[i].is_none()
                    && y[i - 1].is_some()
                    && y[i + 1].is_some()
                    && ring
                        .end
                        .and_then(|t| t.checked_sub((N - 1 - i) as u64))
                        .is_some_and(|t| ring.joins & (1 << (t as usize % N)) != 0)
                {
                    joins |= 1 << i;
                }
            }
        }
        Self {
            y,
            joins,
            scale,
            stroke,
            ink,
            fill: !s.contrast,
        }
    }
    fn gap(&self, i: usize) -> bool {
        self.y[i].is_none() && self.joins & (1 << i) == 0
    }
    fn point(&self, r: Box2, i: usize, y: i32) -> D2D_POINT_2F {
        D2D_POINT_2F {
            x: r.x + self.stroke / 2. + (r.w - self.stroke) * i as f32 / (N - 1) as f32,
            y: r.y + self.stroke / 2. + (y as f32 / self.scale).min(r.h - self.stroke),
        }
    }
    // Build before BeginDraw so a resource error cannot leave a clip open.
    unsafe fn area(&self, rt: &ID2D1RenderTarget, r: Box2) -> Result<Option<ID2D1PathGeometry>> {
        if !self.fill
            || self.joins == 0 && !self.y.windows(2).any(|p| p[0].is_some() && p[1].is_some())
        {
            return Ok(None);
        }
        let path = rt.GetFactory()?.CreatePathGeometry()?;
        let sink = path.Open()?;
        for (i, value) in self.y.iter().enumerate() {
            let Some(y) = value else { continue };
            let p = self.point(r, i, *y);
            let baseline = D2D_POINT_2F {
                x: p.x,
                y: r.y + r.h,
            };
            if i == 0 || self.gap(i - 1) {
                sink.BeginFigure(baseline, D2D1_FIGURE_BEGIN_FILLED);
            }
            sink.AddLine(p);
            if i == N - 1 || self.gap(i + 1) {
                sink.AddLine(baseline);
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            }
        }
        sink.Close()?;
        Ok(Some(path))
    }
    unsafe fn lines(
        &self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        r: Box2,
        other: Option<&Trace>,
        parity: usize,
    ) {
        brush.SetColor(&color(self.ink, 1.));
        let mut prev = None;
        for (i, value) in self.y.iter().enumerate() {
            let Some(y) = value else {
                if self.gap(i) {
                    prev = None;
                }
                continue;
            };
            let p = self.point(r, i, *y);
            if let Some(a) = prev {
                // A coincident segment has exactly one owner. Crossings and
                // missing neighbors never suppress a valid line.
                let shared = other.is_some_and(|t| {
                    let start = if self.y[i - 1].is_none() {
                        i - 2
                    } else {
                        i - 1
                    };
                    !t.gap(i - 1) && t.y[start..=i] == self.y[start..=i]
                });
                if !shared || i % 2 == parity {
                    rt.DrawLine(a, p, brush, self.stroke, None);
                }
            } else if i + 1 == N || self.gap(i + 1) {
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: p,
                        radiusX: self.stroke / 2.,
                        radiusY: self.stroke / 2.,
                    },
                    brush,
                );
            }
            prev = Some(p);
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Chart {
    Overview(Series),
    Fans,
}
// Dedicated memory retains the original 8 GB fixture. Shared capacity and
// its dedicated reservation are independent byte counts, never additive.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum GpuMemory {
    #[default]
    Unavailable,
    Capacity {
        limit: u64,
    },
    Measured {
        used: u64,
        limit: u64,
    },
    Dedicated {
        tenths: u16,
    },
    Shared {
        used: Option<u64>,
        limit: Option<u64>,
        reserved: Option<u64>,
    },
}
impl GpuMemory {
    fn shared_usage(self) -> Option<(u64, u64)> {
        match self {
            Self::Measured { used, limit } if limit > 0 && used <= limit => Some((used, limit)),
            Self::Shared {
                used: Some(used),
                limit: Some(limit),
                ..
            } if limit > 0 && used <= limit => Some((used, limit)),
            _ => None,
        }
    }
    fn percent(self) -> Option<u16> {
        if let Self::Dedicated { tenths } = self {
            return Some((tenths * 100 + 40) / 80);
        }
        let (used, limit) = self.shared_usage()?;
        let limit = u128::from(limit);
        Some(((u128::from(used) * 100 + limit / 2) / limit) as u16)
    }
    // Keep the product's GB label but use GiB for both capacity and usage.
    pub(super) fn gib_tenths(bytes: u64) -> u128 {
        (u128::from(bytes) * 10 + (1u128 << 29)) / (1u128 << 30)
    }
    fn gb(bytes: u64) -> String {
        let n = Self::gib_tenths(bytes);
        format!("{}.{}", n / 10, n % 10)
    }
    fn value(self) -> String {
        match self {
            Self::Dedicated { tenths: n } => format!("{}.{}", n / 10, n % 10),
            _ => self
                .shared_usage()
                .map_or_else(|| "—".into(), |(n, _)| Self::gb(n)),
        }
    }
    fn unit(self) -> String {
        match self {
            Self::Capacity { limit } | Self::Measured { limit, .. } => {
                format!("/ {} GB", Self::gb(limit))
            }
            Self::Dedicated { .. } => "/ 8 GB".into(),
            Self::Shared { limit: Some(n), .. } if n > 0 => format!("/ {} GB", Self::gb(n)),
            _ => String::new(),
        }
    }
    fn note(self) -> String {
        match self {
            Self::Measured { .. } | Self::Dedicated { .. } => "专用显存".into(),
            Self::Shared {
                reserved: Some(n), ..
            } if n > 0 => format!("专用预留 {} GB", Self::gb(n)),
            _ => String::new(),
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct FactoryTargets {
    pub pl1: Option<u16>,
    pub tgp: Option<u16>,
}
impl FactoryTargets {
    fn label(self, discrete: bool, compact: bool) -> String {
        let pl1 = reading(self.pl1, "");
        if !discrete {
            return format!("原厂目标 PL1: {pl1} W");
        }
        let prefix = if compact { "" } else { "原厂目标 " };
        let tgp = reading(self.tgp, "");
        format!("{prefix}PL1: {pl1} W | TGP: {tgp} W")
    }
}

#[derive(Clone, Copy)]
pub(super) enum Field {
    Factory { compact: bool },
    Mini(usize),
    Mhz(usize),
    CpuTopology,
    Model(usize, &'static str),
    Value(usize),
    Unit(usize),
    SharedRow(Box2),
    Usage(usize),
    Power(usize),
    Rpm(usize, &'static str),
    MiniTemp(usize),
    Battery,
    ChargeLimit(ChargeStatus),
    Plugged,
    Charge,
    Trend(Chart),
}
impl State {
    pub(crate) fn factory_discrete(&self) -> bool {
        self.switching.status.confirmed() && self.tuning_access().discrete
    }
}
impl Field {
    fn visual(self, s: &State) -> String {
        match self {
            Self::Factory { compact } => s.readings.factory.label(s.factory_discrete(), compact),
            // The staged GPU title shares its row with the live values. Keep the
            // full spoken label, but omit redundant labels in this narrow slot.
            Self::Mini(1)
                if s.switching.status.confirmed() && s.gpu != s.details.prefs.running_gpu =>
            {
                let d = s.readings.displayed();
                format!(
                    "{} · {}",
                    reading(d.temp[1], "°C"),
                    reading(d.rpm[1], " RPM")
                )
            }
            _ => self.text(&s.readings),
        }
    }

    fn text(self, d: &Readings) -> String {
        let d = d.displayed();
        if d.gpu_display == GpuDisplay::Sleeping {
            match self {
                Self::Usage(1) => return "占用  0%".into(),
                Self::Power(1) => return "0 W".into(),
                _ => (),
            }
        }
        match self {
            Self::Mini(i) => d.thermal(i),
            Self::Model(i, fallback) => d.models[i].as_deref().unwrap_or(fallback).into(),
            Self::Mhz(i) => reading(d.mhz[i], " MHz"),
            Self::CpuTopology => d.cpu_topology.map_or_else(String::new, |(cores, threads)| {
                format!("{cores} 核 {threads} 线程")
            }),
            Self::Value(2) => d.memory.value(),
            Self::Value(i) => reading(d.temp[i], ""),
            Self::Unit(2) => d.memory.unit(),
            Self::Unit(i) => if d.temp[i].is_some() { "°C" } else { "" }.into(),
            Self::Usage(2) => format!("占用  {}", reading(d.memory.percent(), "%")),
            Self::Usage(i) => format!("占用  {}", reading(d.usage[i], "%")),
            Self::Power(2) => d.memory.note(),
            Self::Power(i) => reading(d.watts[i], " W"),
            Self::Rpm(i, _) => reading(d.rpm[i], " RPM"),
            Self::MiniTemp(i) => format!("{} {}", ["CPU", "GPU"][i], reading(d.temp[i], "°C")),
            Self::Battery => reading(d.battery, "%"),
            Self::ChargeLimit(status) => status.text(&d),
            Self::Plugged => match d.plugged {
                Some(true) => "已接通电源",
                Some(false) => "电池供电",
                None => "—",
            }
            .into(),
            _ => unreachable!("non-text slot"),
        }
    }
}
impl Ui<'_> {
    pub(super) fn factory_slot(&mut self, r: Box2) {
        // Visibility of the text itself matters when scrolling through a tall card.
        if self.s.mode < 3 && self.l.visible(r) {
            self.l.demand.0 |= if self.s.candidate && !self.s.switching.status.confirmed() {
                Demand::CPU_PL1
            } else {
                Demand::FACTORY
            };
        }
        self.live_text(
            Field::Factory {
                compact: r.w < 200.,
            },
            r,
            0,
            self.c.muted,
            2,
        );
    }

    pub(super) fn shared_memory_row(&mut self, row: Box2) {
        let widths = self.l.shared_width;
        let value = self.s.readings.memory.value();
        let (left, right) = widths.split(row, &value, self.l.pixel_scale);
        let font = if row.w - widths.max_value < widths.unit {
            SMALL_TEXT
        } else {
            1
        };
        // Both text commands belong to one fixed damage region.
        self.l.live.push((self.l.cmd.len(), Field::SharedRow(row)));
        self.text(value, left, 9, self.c.text, 0);
        self.text(self.s.readings.memory.unit(), right, font, self.c.text, 0);
    }
    pub(super) fn live_text(&mut self, k: Field, r: Box2, font: usize, col: u32, align: i8) {
        self.l.live.push((self.l.cmd.len(), k));
        self.text(k.visual(self.s), r, font, col, align);
    }
    pub(super) fn trend(&mut self, series: Series, r: Box2) {
        self.chart(Chart::Overview(series), r);
    }
    pub(super) fn fan_trend(&mut self, r: Box2) {
        self.chart(Chart::Fans, r);
    }
    fn chart(&mut self, i: Chart, r: Box2) {
        self.l.live.push((self.l.cmd.len(), Field::Trend(i)));
        self.l.cmd.push(Cmd::Trend(
            r,
            Box::new(Plot::new(self.s, i, r, self.l.pixel_scale)),
        ));
    }
}
// A live node keeps its slot identity, not a frozen rendering of the first sample.
#[derive(Clone, Copy)]
pub(crate) struct Spoken(Field);
impl Spoken {
    pub(crate) fn key(self) -> String {
        let (group, i) = match self.0 {
            Field::Factory { .. } => ("factory", 0),
            Field::SharedRow(_) => ("shared", 2),
            Field::Value(i) => ("value", i),
            Field::Mini(i) => ("mini", i),
            Field::Model(i, _) => ("model", i),
            Field::Mhz(i) => ("mhz", i),
            Field::CpuTopology => ("topology", 0),
            Field::Usage(i) => ("usage", i),
            Field::Power(i) => ("power", i),
            Field::Rpm(i, _) => ("rpm", i),
            Field::MiniTemp(i) => ("mini", i),
            Field::Battery => ("battery", 0),
            Field::ChargeLimit(_) => ("charge-limit", 0),
            Field::Plugged => ("supply", 0),
            _ => unreachable!(),
        };
        format!("live/{group}/{i}")
    }
    pub(crate) fn name(self, d: &Readings, factory_discrete: bool) -> String {
        let (label, index) = match self.0 {
            Field::Factory { .. } => return d.factory.label(factory_discrete, false),
            Field::SharedRow(_) => {
                return format!("共享显存 {} {}", d.memory.value(), d.memory.unit())
            }
            Field::Value(i) => {
                let topic = ["CPU 温度", "GPU 温度", "显存"][i];
                let name = format!("{topic} {} {}", self.0.text(d), Field::Unit(i).text(d));
                return name;
            }
            Field::Mini(i) => ("状态", i),
            Field::Model(i, _) => ("型号", i),
            Field::Mhz(i) => ("频率", i),
            Field::CpuTopology => ("核心与线程", 0),
            Field::Usage(i) => ("使用率", i),
            Field::Power(i) => (if i == 2 { "容量" } else { "功耗" }, i),
            Field::Rpm(_, label) => return format!("{label} {}", self.0.text(d)),
            Field::MiniTemp(i) => {
                return format!(
                    "{} 温度 {}",
                    ["CPU", "GPU"][i],
                    reading(d.displayed().temp[i], "°C")
                )
            }
            Field::Battery => ("剩余电量", 3),
            Field::ChargeLimit(status) => return status.text(d),
            Field::Plugged => ("供电状态", 3),
            _ => unreachable!(),
        };
        let subject = ["CPU", "GPU", "显存", ""][index];
        format!("{subject} {label} {}", self.0.text(d))
    }
}
impl Layout {
    pub(crate) fn spoken(&self) -> impl Iterator<Item = (Box2, Spoken)> + '_ {
        self.live.iter().filter_map(|&(idx, field)| {
            let rect = match field {
                Field::SharedRow(row) => row,
                Field::Unit(_) | Field::Trend(_) | Field::Charge => return None,
                _ => match &self.cmd[idx] {
                    Cmd::Text(rect, ..) => *rect,
                    _ => return None,
                },
            };
            Some((rect, Spoken(field)))
        })
    }

    pub fn has_live(&self) -> bool {
        !self.live.is_empty()
    }
    pub fn refresh_live(&mut self, s: &State) -> Damage {
        let mut damage = Damage::default();
        for &(idx, k) in &self.live {
            if let Field::SharedRow(row) = k {
                let [Cmd::Text(left, value, ..), Cmd::Text(right, unit, ..)] =
                    &mut self.cmd[idx..idx + 2]
                else {
                    unreachable!("shared memory text pair")
                };
                let next = s.readings.memory.value();
                let suffix = s.readings.memory.unit();
                if *value != next || *unit != suffix {
                    (*left, *right) = self.shared_width.split(row, &next, self.pixel_scale);
                    *value = next;
                    *unit = suffix;
                    damage.include(row, self, self.pixel_scale);
                }
                continue;
            }
            let bounds = match &mut self.cmd[idx] {
                Cmd::Text(r, t, ..) => {
                    let next = k.visual(s);
                    if *t == next {
                        continue;
                    }
                    *t = next;
                    *r
                }
                Cmd::Charge(r, _, v) => {
                    if *v == s.readings.battery {
                        continue;
                    }
                    *v = s.readings.battery;
                    *r
                }
                Cmd::Trend(r, plot) => {
                    let Field::Trend(i) = k else { unreachable!() };
                    let next = Plot::new(s, i, *r, self.pixel_scale);
                    if **plot == next {
                        continue;
                    }
                    **plot = next;
                    *r
                }
                _ => unreachable!("invalid slot"),
            };
            // Each text/charge/plot slot clips its old and new pixels to one fixed box.
            damage.include(bounds, self, self.pixel_scale);
        }
        if !damage.0.is_empty() {
            self.hover_region = None;
        }
        damage
    }
}

#[cfg(test)]
mod fan_tests {
    use super::*;
    use openme_model::FanTopology::*;
    #[test]
    fn prompt_preserves_both_traces_and_paints_above_live_slots() {
        let mut s = State::default();
        s.tiles = vec![TileId::Fan].try_into().unwrap();
        s.readings.rpm = [Some(2000), Some(2100)];
        s.trends.push(0, &s.readings);
        let base = Layout::new(true, 1180., 850., &s);
        s.keyboard = true;
        s.open_prompt(openme_model::CustomPrompt::First);
        let mut l = Layout::new(true, 1180., 850., &s);
        assert_eq!(l.demand, base.demand);
        assert_eq!(l.live.len(), base.live.len());
        s.trends.retain(l.demand);
        s.readings.rpm = [Some(2300), Some(2200)];
        s.trends.push(1, &s.readings);
        let before = layout_counts();
        assert!(!l.refresh_live(&s).0.is_empty());
        assert!(l.refresh_live(&s).0.is_empty());
        assert_eq!(before, layout_counts());
        let mask = l
            .cmd
            .iter()
            .position(|c| matches!(c, Cmd::Translucent(_, _, 0x101620, _)))
            .unwrap();
        assert!(l.live.iter().all(|(i, _)| *i < mask));
        assert!(l.cmd[..mask].iter().any(|c| matches!(c, Cmd::Trend(..))));
        let overlay = &l.cmd[mask + 1..];
        let card = overlay
            .iter()
            .position(|c| matches!(c, Cmd::Panel(r,..) if r.w == 344.))
            .unwrap();
        let title = overlay
            .iter()
            .position(|c| matches!(c, Cmd::Text(_,t,..) if t == s.prompt_text().0))
            .unwrap();
        let cancel = overlay
            .iter()
            .position(|c| matches!(c, Cmd::Text(_,t,..) if t == s.prompt_label(false)))
            .unwrap();
        assert!(card < title && title < cancel);
        assert!(matches!(overlay.last(), Some(Cmd::Stroke(..))));
        s.prompt = None;
        let closed = Layout::new(true, 1180., 850., &s);
        s.trends.retain(closed.demand);
        assert_eq!(&s.trends.0[3].points[..2], &[Some(2000), Some(2300)]);
        assert_eq!(&s.trends.0[4].points[..2], &[Some(2100), Some(2200)]);
        assert_eq!(s.readings.rpm, [Some(2300), Some(2200)]);
    }

    #[test]
    fn topology_controls_fan_slots_colors_damage_and_no_relayout() {
        for (integrated, fans, first, second) in [
            (false, Dual, "CPU 风扇", "GPU 风扇"),
            (true, Dual, "风扇 1", "风扇 2"),
            (true, Single, "系统风扇", ""),
            (false, Single, "系统风扇", ""),
        ] {
            for (dark, contrast) in [(false, false), (true, false), (true, true)] {
                let mut s = State::default();
                s.tiles = vec![TileId::Fan].try_into().unwrap();
                s.integrated = integrated;
                s.details.prefs.running_gpu = 0;
                s.details.fans = fans;
                s.dark = dark;
                s.contrast = contrast;
                let mut l = Layout::new(true, 1180., 850., &s);
                let dual = fans == Dual;
                assert_eq!(l.demand.0, if dual { 96 } else { 32 });
                let before = layout_counts();
                s.readings.rpm = [Some(2000), dual.then_some(2000)];
                s.trends.push(0, &s.readings);
                s.trends.push(1, &s.readings);
                assert!(!l.refresh_live(&s).0.is_empty());
                assert!(l.refresh_live(&s).0.is_empty());
                assert_eq!(before, layout_counts());
                let rows: Vec<_> = l
                    .spoken()
                    .map(|(_, k)| (k.key(), k.name(&s.readings, s.factory_discrete())))
                    .collect();
                assert_eq!(rows.len(), fans.count());
                assert_eq!(rows[0], ("live/rpm/0".into(), format!("{first} 2000 RPM")));
                if dual {
                    assert_eq!(rows[1], ("live/rpm/1".into(), format!("{second} 2000 RPM")));
                }
                let plot = l
                    .cmd
                    .iter()
                    .find_map(|c| {
                        if let Cmd::Trend(_, p) = c {
                            Some(p)
                        } else {
                            None
                        }
                    })
                    .unwrap();
                assert_eq!(plot.secondary.is_some(), dual);
                if let Some(line) = &plot.secondary {
                    assert_eq!(line.y, plot.primary.y);
                    assert_eq!(line.fill, !contrast);
                    assert_eq!(line.stroke, if contrast { 2. } else { 1.5 });
                    let ink = match (integrated, dark, contrast) {
                        (_, _, true) => s.palette().accent,
                        (true, false, _) => 0x0d8a72,
                        (true, true, _) => 0x4dd4b8,
                        (false, false, _) => 0x8042c8,
                        (false, true, _) => 0xc5a4ff,
                    };
                    assert_eq!(line.ink, ink);
                    assert!(l.cmd.iter().any(
                        |cmd| matches!(cmd,Cmd::Panel(r,_,color,_) if *color==ink && r.w==10.)
                    ));
                }
            }
        }
    }
}

#[test]
fn binary_capacity_rounds_once_including_digit_carry() {
    let gib = 1u64 << 30;
    for (bytes, expected) in [
        (0, "0.0"),
        (8 * gib, "8.0"),
        (2 * gib, "2.0"),
        (gib / 4 - 1, "0.2"),
        (gib / 4, "0.3"),
        (10 * gib - 1, "10.0"),
        (u64::MAX, "17179869184.0"),
    ] {
        assert_eq!(GpuMemory::gb(bytes), expected);
    }
    let m = GpuMemory::Measured {
        used: 2 * gib,
        limit: 8 * gib,
    };
    assert_eq!(
        (m.value(), m.unit(), m.percent()),
        ("2.0".into(), "/ 8.0 GB".into(), Some(25))
    );
}

#[test]
fn overview_watts_scale_to_visible_peaks_and_expire() {
    let mut s = State::default();
    s.readings.usage = [Some(99), Some(99)];
    s.readings.memory = GpuMemory::Measured { used: 1, limit: 4 };
    let rect = b(0., 0., 140., 31.);
    for (i, w) in [0, 5, 26, 140].into_iter().enumerate() {
        s.readings.watts = [Some(w), Some(w + 1)];
        s.trends.push(i as u64, &s.readings);
        assert_eq!(s.trends.0[2].points[i], Some(25));
        for (idx, series) in [Series::Cpu, Series::Gpu].into_iter().enumerate() {
            assert_eq!(s.trends.0[idx].points[i], s.readings.watts[idx]);
            for scale in [1., 1.25, 1.5, 2.] {
                let line = Trace::new(&s, series, rect, scale);
                let y = |j: usize| line.point(rect, j, line.y[j].unwrap()).y;
                assert!((0.0..=rect.h).contains(&y(N - 1)));
                if i >= 2 {
                    assert!(y(N - 2) - y(N - 1) > 17.);
                }
            }
        }
    }
    s.readings.watts = [Some(5), None];
    s.trends.push(3 + N as u64, &s.readings);
    let low = Trace::new(&s, Series::Cpu, rect, 1.);
    assert!(low.y[N - 1].unwrap() < 26);
    assert!(s.trends.0[1].points.iter().all(Option::is_none));
}

#[test]
fn overview_chart_keys_fit_without_live_relayout() {
    for dpi in [96, 120, 144, 192] {
        for (dark, contrast) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut s = State::default();
            s.dark = dark;
            s.contrast = contrast;
            s.tiles = vec![TileId::Cpu, TileId::Gpu, TileId::Vram]
                .try_into()
                .unwrap();
            let mut layout = Layout::at_dpi(true, 1180., 850., &s, dpi);
            let mut count = 0;
            for &(idx, field) in &layout.live {
                let Field::Trend(Chart::Overview(series)) = field else {
                    continue;
                };
                let Cmd::Trend(r, _) = &layout.cmd[idx] else {
                    panic!()
                };
                let Cmd::Text(key, label, style, ink, _) = &layout.cmd[idx - 1] else {
                    panic!()
                };
                assert_eq!(
                    label,
                    if matches!(series, Series::Vram) {
                        "占用"
                    } else {
                        "功耗"
                    }
                );
                assert_eq!((*style, *ink), (SMALL_TEXT, s.palette().muted));
                assert!(
                    key.x == r.x
                        && key.w >= 24.
                        && key.w <= r.w
                        && key.h >= 14.
                        && key.y + key.h <= r.y
                );
                for &(other, k) in &layout.live {
                    if matches!(k,Field::Usage(n)|Field::Power(n) if n==series as usize) {
                        let Cmd::Text(text, ..) = &layout.cmd[other] else {
                            panic!()
                        };
                        assert!(text.y + text.h <= key.y);
                    }
                }
                count += 1;
            }
            assert_eq!(count, 3);
            let before = layout_counts();
            s.readings.usage = [Some(42), Some(15)];
            s.readings.watts = [Some(26), Some(140)];
            s.trends.push(0, &s.readings);
            assert!(!layout.refresh_live(&s).0.is_empty());
            assert_eq!(Field::Power(1).text(&s.readings), "140 W");
            assert!(Field::Usage(0).text(&s.readings).ends_with("42%"));
            s.readings.watts = [Some(5), Some(12)];
            s.trends.push(1, &s.readings);
            assert!(!layout.refresh_live(&s).0.is_empty());
            assert!(layout.refresh_live(&s).0.is_empty());
            assert_eq!(before, layout_counts());
        }
    }
}

#[test]
fn measured_vram_uses_reported_capacity() {
    let v = GpuMemory::Measured {
        used: 3_000_000_000,
        limit: 12_000_000_000,
    };
    assert_eq!(v.value(), "2.8");
    assert_eq!(v.unit(), "/ 11.2 GB");
    assert_eq!(v.percent(), Some(25));
}

#[test]
fn r31_overview_vram_note_uses_the_model_row_once() {
    let mut s = State::default();
    s.candidate = true;
    s.tiles = vec![TileId::Cpu, TileId::Gpu, TileId::Vram]
        .try_into()
        .unwrap();
    for dpi in [96, 120, 144, 192] {
        let mut l = Layout::at_dpi(true, 1180., 850., &s, dpi);
        for (memory, note) in [
            (GpuMemory::Measured { used: 2, limit: 8 }, "专用显存"),
            (GpuMemory::Unavailable, ""),
            (GpuMemory::Dedicated { tenths: 24 }, "专用显存"),
        ] {
            s.readings.memory = memory;
            l.refresh_live(&s);
            let mut slots = [None; 3];
            for &(j, k) in &l.live {
                let i = match k {
                    Field::Model(i, _) => i,
                    Field::Power(2) => 2,
                    _ => continue,
                };
                let Cmd::Text(rect, text, MODEL_TEXT, color, 0) = &l.cmd[j] else {
                    panic!("expected model row");
                };
                assert_eq!(*color, s.palette().muted);
                if i == 2 {
                    assert_eq!(text, note);
                }
                assert!(slots[i].replace((rect.y, rect.h)).is_none());
            }
            assert!(slots[0].is_some() && slots[0] == slots[1] && slots[1] == slots[2]);
        }
    }
}

#[test]
fn overview_models_refresh_spoken_text_without_layout() {
    for integrated in [false, true] {
        let mut s = State::default();
        s.candidate = true;
        s.integrated = integrated;
        s.tiles = vec![TileId::Cpu, TileId::Gpu].try_into().unwrap();
        let mut l = Layout::new(true, 1180., 850., &s);
        let slots = |l: &Layout| {
            l.live
                .iter()
                .filter_map(|&(j, k)| match k {
                    Field::Model(i, _) => Some((i, j)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let indices = slots(&l);
        assert_eq!(indices.len(), 2);
        let before = layout_counts();
        for models in [
            [
                Some("Intel Core i7-14650HX".into()),
                Some("显".repeat(96).into()),
            ],
            [None, None],
        ] {
            s.readings.models = models;
            assert!(!l.refresh_live(&s).0.is_empty());
            for &(i, j) in &indices {
                let fallback = if i == 0 {
                    "处理器"
                } else if integrated {
                    "集成显卡"
                } else {
                    "独立显卡"
                };
                let name = s.readings.models[i].as_deref().unwrap_or(fallback);
                let Cmd::Text(rect, text, MODEL_TEXT, ..) = &l.cmd[j] else {
                    panic!("expected single-line trimmed model font")
                };
                assert_eq!(text, name);
                let row = l
                    .live
                    .iter()
                    .find_map(|&(j, k)| match (&l.cmd[j], k) {
                        (Cmd::Text(r, ..), Field::Value(n)) if n == i => Some(r),
                        _ => None,
                    })
                    .unwrap();
                assert!(rect.y + rect.h <= row.y);
                let (_, field) = l
                    .spoken()
                    .find(|(_, k)| k.key() == format!("live/model/{i}"))
                    .unwrap();
                assert!(field
                    .name(&s.readings, s.factory_discrete())
                    .ends_with(name));
            }
            assert!(l.refresh_live(&s).0.is_empty());
            assert_eq!(before, layout_counts());
        }
        s.candidate = false;
        let simulated = Layout::new(true, 1180., 850., &s);
        assert!(slots(&simulated).is_empty());
        for name in [
            "模拟处理器",
            if integrated {
                "模拟集成显卡"
            } else {
                "模拟独立显卡"
            },
        ] {
            assert!(simulated
                .cmd
                .iter()
                .any(|c| matches!(c,Cmd::Text(_,v,..) if v==name)));
        }
    }
}

#[test]
fn held_fields_match_live_text_accessibility_and_both_traces() {
    let mut r = Readings::default();
    r.temp[1] = Some(45);
    r.usage[1] = Some(40);
    r.mhz[1..].fill(Some(1600));
    r.watts[1] = Some(28);
    r.memory = GpuMemory::Measured { used: 1, limit: 4 };
    let held = Readings {
        gpu_display: r.hold_values().unwrap(),
        ..Default::default()
    };
    for field in [
        Field::Mini(1),
        Field::MiniTemp(1),
        Field::Mhz(1),
        Field::Mhz(2),
        Field::Usage(1),
        Field::Power(1),
        Field::Value(1),
        Field::Value(2),
        Field::Usage(2),
    ] {
        assert_eq!(field.text(&held), field.text(&r));
        assert_eq!(
            Spoken(field).name(&held, false),
            Spoken(field).name(&r, false)
        );
    }
    let mut t = Trends::default();
    t.push(0, &r);
    t.push(1, &held);
    assert_eq!(&t.0[1].points[..2], &[Some(28); 2]);
    assert_eq!(&t.0[2].points[..2], &[Some(25); 2]);
    assert!(held.hold_values().is_none());
}
#[test]
fn q47_short_custom_transition_links_only_measured_endpoints() {
    let mut state = State::default();
    let mut r = Readings::default();
    r.watts = [Some(3), Some(20)];
    r.rpm = [Some(1800), Some(1900)];
    r.memory = GpuMemory::Measured { used: 1, limit: 4 };
    let trace = |s: &State, kind| Trace::new(s, kind, b(0., 0., 140., 31.), 1.);
    state.trends.push(59, &r);
    r.watts = [Some(30), Some(12)];
    state.trends.push(61, &r);
    assert!(trace(&state, Series::Cpu).gap(N - 2));
    state.trends.join_custom_transition();
    for kind in Series::OVERVIEW.into_iter().chain(Series::FANS) {
        let path = trace(&state, kind);
        assert!(path.y[N - 2].is_none() && !path.gap(N - 2));
        assert!(state.trends.0[kind as usize].points[0].is_none());
    }
    state.trends.push(62, &Readings::default());
    state.trends.push(64, &r);
    state.trends.join_custom_transition();
    assert!(trace(&state, Series::Cpu).gap(N - 2));
    state.trends.push(67, &r);
    state.trends.join_custom_transition();
    assert!(trace(&state, Series::Cpu).gap(N - 2));
    for t in 68..=120 {
        state.trends.push(t, &r);
    }
    assert!(state.trends.0.iter().all(|ring| ring.joins == 0));
    state.trends.push(122, &r);
    state.trends.join_custom_transition();
    state.trends.retain(Demand::default());
    assert!(state.trends == Trends::default());
}

#[test]
fn sleep_is_display_only_and_missing_samples_leave_gaps() {
    let mut r = Readings::default();
    let mut t = Trends::default();
    r.watts = [Some(3), Some(20)];
    r.rpm = [Some(1250); 2];
    r.memory = GpuMemory::Measured { used: 1, limit: 4 };
    t.push(0, &r);
    let mut s = Readings::default();
    s.gpu_display = GpuDisplay::Sleeping;
    s.memory = GpuMemory::Capacity { limit: 1 << 33 };
    assert_eq!(s.memory.unit(), "/ 8.0 GB");
    assert_eq!(s.memory.value(), "—");
    assert_eq!(s.memory.percent(), None);
    assert_eq!(Field::Power(1).text(&s), "0 W");
    assert_eq!(
        Spoken(Field::Usage(1)).name(&s, false),
        "GPU 使用率 占用  0%"
    );
    assert_eq!(Spoken(Field::Power(1)).name(&s, false), "GPU 功耗 0 W");
    assert_eq!(Field::MiniTemp(1).text(&s), "GPU —");
    assert_eq!(Field::Mhz(1).text(&s), "—");
    assert_eq!(s.watts[1], None);
    assert_eq!(s.usage[1], None);
    assert_eq!(Field::Value(1).text(&s), "—");
    t.push(1, &s);
    t.push(2, &r);
    assert_eq!(&t.0[1].points[..3], &[Some(20), Some(0), Some(20)]);
    assert_eq!(&t.0[2].points[..3], &[Some(25), Some(0), Some(25)]);
    let unknown = Readings::default();
    assert_eq!(Field::Power(1).text(&unknown), "—");
    assert_eq!(Field::Usage(1).text(&unknown), "占用  —");
    t.push(3, &unknown);
    for i in [1, 2] {
        assert!(t.0[i].points[2].is_some() && t.0[i].points[3].is_none());
    }
    for i in [0, 3, 4] {
        assert!(t.0[i].points[0].is_some() && t.0[i].points[1].is_none());
        assert!(t.0[i].points[2].is_some() && t.0[i].points[3].is_none());
    }
    t.retain(Demand(0));
    assert!(t == Trends::default());
}

#[test]
fn r30_cpu_topology_is_observed_or_omitted() {
    let mut d = Readings::default();
    assert!(Field::CpuTopology.text(&d).is_empty());
    d.cpu_topology = Some((20, 20));
    assert_eq!(Field::CpuTopology.text(&d), "20 核 20 线程");
    assert!(Spoken(Field::CpuTopology)
        .name(&d, false)
        .contains("20 核 20 线程"));
}
