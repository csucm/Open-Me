//! On-demand evidence only. No write grant, EC image or hardware identifier on the wire.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum ReadFailure {
    Unsupported,
    Incomplete,
    Changed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Tables {
    NoProfile,
    MissingFactory,
    ProfileOnly,
    MatchesFactory,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Supply {
    Unknown,
    Battery,
    AdapterUnconfirmed,
    AcWithAdapterBit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum LimitsSample {
    Uninitialized,
    Invalid,
    Observed([u8; 3]),
}

impl LimitsSample {
    pub fn classify(v: [u8; 3]) -> Self {
        match v {
            [0, 0, 0] => Self::Uninitialized,
            [a, b, c] if a >= 15 && a <= b && c.saturating_sub(b) >= 20 => Self::Observed(v),
            _ => Self::Invalid,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Temperature {
    Unverified,
    Disabled,
    Target(u8),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GpuRange {
    pub floor: u8,
    pub base_max: u8,
    pub boost_max: u8,
    pub configurable_base: bool,
    pub base: Option<u8>,
    pub boost: Option<u8>,
}
impl GpuRange {
    pub fn valid(self) -> bool {
        self.floor > 0
            && self.floor <= self.base_max
            && self.configurable_base == (self.floor < self.base_max)
            && (5..=35).contains(&self.boost_max)
            && self.base_max.checked_add(self.boost_max).is_some()
            && self
                .base
                .is_none_or(|v| (self.floor..=self.base_max).contains(&v))
            && self
                .boost
                .is_none_or(|v| v == 0 || (5..=self.boost_max).contains(&v))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum GpuSample {
    Sleeping,
    Unavailable,
    Awake(GpuRange),
    /// Range only. Does not report an active adapter or authorize a write.
    Cached(GpuRange),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    /// The resident has bound an eligible device and an understood EC image.
    pub gpu_power_ready: bool,
    pub supply: Supply,
    pub custom: LimitsSample,
    pub office: LimitsSample,
    pub balance: LimitsSample,
    pub turbo: LimitsSample,
    pub temperature: Temperature,
    pub tables: Tables,
    pub fan_shape_valid: bool,
    pub custom_active: Option<bool>,
    pub forced: Option<bool>,
    pub isolated: Option<bool>,
    pub ramp_ms: Option<u16>,
    pub standard: bool,
    pub classic_turbo: bool,
    pub intel_offset: bool,
    pub keep_safe: bool,
    pub table_ready: bool,
    pub gpu: GpuSample,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Access {
    Unavailable,
    ReadOnly,
}

/// Only fixed-base power is admitted. No clock domains or raw EC bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum GpuPower {
    Keep,
    Base,
    Dynamic(u8),
    Super,
}
impl GpuPower {
    /// Keep means there is no verified GPU grant. The other modes bind both
    /// domains. Only Super may request a nonzero offset.
    pub fn clock_target(self, t: &crate::Tuning) -> Option<[i32; 2]> {
        match self {
            Self::Keep => None,
            Self::Super => Some(t.offsets().unwrap_or([0, 0])),
            Self::Dynamic(_) | Self::Base => Some([0, 0]),
        }
    }
    pub const FIXED_BASE: u8 = 115;
    pub const MAX_BOOST: u8 = 25;
    pub fn from_tuning(t: &crate::Tuning) -> Option<Self> {
        if t.values[4] != i32::from(Self::FIXED_BASE) || (t.turbo && t.boost) {
            return None;
        }
        match (t.turbo, t.boost, t.values[5]) {
            (true, false, _) => Some(Self::Super),
            (false, false, _) => Some(Self::Base),
            (false, true, w @ 5..=25) => Some(Self::Dynamic(w as u8)),
            _ => None,
        }
    }
}
impl Observation {
    pub fn cached_gpu(self) -> bool {
        matches!(self.gpu, GpuSample::Cached(_))
    }
    // A fresh foreground read may promote an editing range to a write
    // baseline. Never accept a downgrade or a different capability range.
    pub fn gpu_rebind_ok(self, fresh: Self) -> bool {
        let limits = |obs: Self| {
            obs.editor_gpu()
                .map(|g| (g.floor, g.base_max, g.boost_max, g.configurable_base))
        };
        limits(self) == limits(fresh)
            && (self.gpu_power_ready == fresh.gpu_power_ready
                || (self.cached_gpu() && fresh.gpu_power_ready && fresh.fixed_gpu()))
    }
    pub fn fixed_gpu(self) -> bool {
        matches!(
            self.gpu,
            GpuSample::Awake(GpuRange {
                floor: 115,
                base_max: 115,
                boost_max: 25,
                configurable_base: false,
                ..
            })
        )
    }
    pub fn gpu_request(self, t: &crate::Tuning) -> Option<GpuPower> {
        if !self.gpu_power_ready {
            return Some(GpuPower::Keep);
        }
        if !self.fixed_gpu() {
            return None;
        }
        GpuPower::from_tuning(t)
    }

    /// A reason for the requested scope only. A readable RAM table alone never grants writes.
    pub fn write_block(self, thermal: bool, curve: bool) -> Option<&'static str> {
        self.check_scope(thermal, curve, false, false)
    }

    pub fn before_turbo_block(self, curve: bool, battery: bool) -> Option<&'static str> {
        self.check_scope(self.temperature_writable(), curve, true, battery)
    }

    pub fn missing_factory_tables(self) -> bool {
        matches!(self.tables, Tables::NoProfile | Tables::MissingFactory)
    }

    pub fn check_scope(
        self,
        thermal: bool,
        curve: bool,
        preparing: bool,
        battery: bool,
    ) -> Option<&'static str> {
        if self.supply != Supply::AcWithAdapterBit && !(battery && self.supply == Supply::Battery) {
            return Some("请确认供电或开启离电高性能后重新读取");
        }
        if !self.standard
            || self.reference().is_none()
            || self.custom_active.is_none()
            || self.isolated.is_none()
        {
            return Some("设备或控制状态未确认，请重新读取");
        }
        match self.custom {
            LimitsSample::Invalid => return Some("CPU 功耗原值无效"),
            LimitsSample::Uninitialized if !self.intel_offset => {
                return Some("温控编码未确认，无法初始化 CPU 功耗")
            }
            LimitsSample::Uninitialized
                if !preparing
                    && (!self.classic_turbo
                        || self.custom_active != Some(false)
                        || self.isolated != Some(false)) =>
            {
                return Some("请先切换到原厂狂暴档，再重新读取")
            }
            _ => (),
        }
        if thermal && (!self.intel_offset || self.temperature == Temperature::Unverified) {
            return Some("温控未确认，请保持原值");
        }
        if !thermal && !self.keep_safe {
            return Some("无法确认原温控安全，已禁止写入");
        }
        if curve || self.isolated == Some(true) {
            if curve && self.forced == Some(true) {
                return Some("强冷优先，请关闭强冷后再应用曲线");
            }
            if self.missing_factory_tables() {
                return Some("未入库或原厂三表不完整，暂禁自定义风扇曲线");
            }
            if !self.table_ready {
                return Some("风扇表状态未确认，请重新读取");
            }
        }
        None
    }
    pub fn temperature_writable(self) -> bool {
        self.intel_offset && self.temperature != Temperature::Unverified
    }

    pub fn reference(self) -> Option<[u8; 3]> {
        match self.turbo {
            LimitsSample::Observed(t) => Some(t),
            _ => None,
        }
    }
    pub fn editor_gpu(self) -> Option<GpuRange> {
        match self.gpu {
            GpuSample::Awake(g) | GpuSample::Cached(g)
                if g.valid() && g.floor <= 115 && g.base_max >= 35 =>
            {
                Some(g)
            }
            _ => None,
        }
    }
    pub fn permits_draft(self, next: &crate::Tuning, old: &crate::Tuning) -> bool {
        let Some(g) = self.editor_gpu() else {
            return next.values[4..8] == old.values[4..8]
                && next.boost == old.boost
                && next.turbo == old.turbo;
        };
        let [base, db] = [next.values[4], next.values[5]];
        (i32::from(g.floor)..=i32::from(g.base_max)).contains(&base)
            && (db == 0 && !next.boost || (5..=i32::from(g.boost_max)).contains(&db))
            && !(next.boost && next.turbo)
    }
    pub fn access(self) -> [Access; 4] {
        use Access::*;
        let read = |yes| if yes { ReadOnly } else { Unavailable };
        [
            read(matches!(self.custom, LimitsSample::Observed(_))),
            read(self.temperature != Temperature::Unverified),
            read(self.fan_shape_valid),
            read(matches!(self.gpu, GpuSample::Awake(_))),
        ]
    }
    // Never infer an over-spec allowance from a factory triplet.
    pub fn power_envelope(self) -> Option<[(u8, u8); 3]> {
        let LimitsSample::Observed([a, b, c]) = self.turbo else {
            return None;
        };
        Some([(15, a), (15, b), (35, c)])
    }
    pub fn temperature_range(self) -> Option<(u8, u8)> {
        (self.temperature != Temperature::Unverified).then_some((80, 100))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TuningBaseline {
    /// P0 driver readback in NVAPI kHz. Never filled from the editable profile.
    pub clock_khz: Option<[i32; 2]>,
    pub clock_managed: bool,
    pub id: u64,
    pub sample: Result<Observation, ReadFailure>,
}
impl TuningBaseline {
    pub fn valid(&self) -> bool {
        if self.id == 0 || (self.clock_managed && self.clock_khz.is_none_or(|v| v == [0, 0])) {
            return false;
        }
        let Ok(s) = self.sample else {
            return self.clock_khz.is_none();
        };
        if self.clock_khz.is_some() && !s.gpu_power_ready {
            return false;
        }
        [s.custom, s.office, s.balance, s.turbo]
            .into_iter()
            .all(|v| match v {
                LimitsSample::Observed(p) => LimitsSample::classify(p) == v,
                _ => true,
            })
            && !matches!(s.temperature,Temperature::Target(t) if !(80..=100).contains(&t))
            && !matches!(s.gpu,GpuSample::Awake(g) if !g.valid())
            && !matches!(s.gpu,GpuSample::Cached(g) if !g.valid() || g.base.is_some() || g.boost.is_some() || s.gpu_power_ready)
            && s.ramp_ms
                .is_none_or(|n| (100..=12700).contains(&n) && n % 100 == 0)
            && (!s.gpu_power_ready || s.standard && s.fixed_gpu())
            && (s.tables != Tables::MatchesFactory || s.fan_shape_valid)
    }
    pub fn simulated(id: u64, turbo: Option<[u8; 3]>) -> Self {
        Self {
            id,
            clock_khz: None,
            clock_managed: false,
            sample: turbo.ok_or(ReadFailure::Unsupported).map(|p| Observation {
                gpu_power_ready: false,
                supply: Supply::Unknown,
                custom: LimitsSample::Invalid,
                office: LimitsSample::Uninitialized,
                balance: LimitsSample::Uninitialized,
                turbo: LimitsSample::classify(p),
                temperature: Temperature::Unverified,
                tables: Tables::MissingFactory,
                fan_shape_valid: false,
                custom_active: None,
                forced: None,
                isolated: None,
                ramp_ms: None,
                standard: false,
                classic_turbo: false,
                intel_offset: false,
                keep_safe: false,
                table_ready: false,
                gpu: GpuSample::Unavailable,
            }),
        }
    }
}
