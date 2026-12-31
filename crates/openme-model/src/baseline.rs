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
    NeedsTurbo,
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
    /// A factory PL4 may be below PL2. Keep the original bytes in the
    /// resident evidence and normalize only the editable custom limits.
    pub fn factory([a, b, c]: [u8; 3]) -> Self {
        match [a, b, c] {
            [0, 0, 0] => Self::Uninitialized,
            [15..=235, 15..=235, 35..=254] if a <= b => Self::Observed([a, b, c.max(b + 20)]),
            _ => Self::Invalid,
        }
    }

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
    /// Shared by draft editing and accessible controls. This is not a write grant.
    pub fn bounds(self, field: usize) -> Option<crate::Range> {
        if !self.valid() || !(35..=175).contains(&self.base_max) {
            return None;
        }
        match field {
            4 => Some(crate::Range(
                i32::from(self.floor.max(35)),
                self.base_max.into(),
                1,
            )),
            5 => Some(crate::Range(5, self.boost_max.into(), 1)),
            _ => None,
        }
    }
    pub fn plan(self, t: &crate::Tuning) -> Option<GpuPower> {
        self.bounds(4)?;
        let plan = GpuPower::Ranged {
            floor: self.floor,
            maximum: self.base_max,
            allowance: self.boost_max,
            base: t.values[4].try_into().ok()?,
            boost: if t.turbo {
                self.boost_max
            } else if t.boost {
                t.values[5].try_into().ok()?
            } else {
                0
            },
            super_perf: t.turbo,
        };
        plan.matches_tuning(t).then_some(plan)
    }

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
    /// A writable GPU appeared in custom mode without a resident preimage.
    /// Only a fresh factory observation may establish its first owner.
    pub gpu_needs_turbo: bool,
    pub supply: Supply,
    pub custom: LimitsSample,
    pub office: LimitsSample,
    pub balance: LimitsSample,
    pub turbo: LimitsSample,
    pub temperature: Temperature,
    pub tables: Tables,
    pub fan_shape_valid: bool,
    pub observed_mode: Option<usize>,
    pub custom_active: Option<bool>,
    pub forced: Option<bool>,
    pub isolated: Option<bool>,
    pub ramp_ms: Option<u16>,
    pub standard: bool,
    pub classic_turbo: bool,
    pub thermal_verified: bool,
    pub keep_safe: bool,
    pub table_ready: bool,
    pub gpu: GpuSample,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Access {
    Unavailable,
    ReadOnly,
}

/// Legacy fixed plans retain their wire form. Other plans bind the validated envelope.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum GpuPower {
    Keep,
    Base,
    Dynamic(u8),
    Super,
    Ranged {
        floor: u8,
        maximum: u8,
        allowance: u8,
        base: u8,
        boost: u8,
        super_perf: bool,
    },
}
impl GpuPower {
    /// Keep means there is no verified GPU grant. The other modes bind both
    /// domains. Only Super may request a nonzero offset.
    pub fn clock_target(self, t: &crate::Tuning) -> Option<[i32; 2]> {
        match self {
            Self::Keep => None,
            Self::Ranged { super_perf, .. } => {
                if super_perf {
                    t.offsets()
                } else {
                    None
                }
            }
            Self::Super => Some(t.offsets().unwrap_or([0, 0])),
            Self::Dynamic(_) | Self::Base => Some([0, 0]),
        }
    }
    /// Normalize historical fixed records for comparison with fresh capabilities.
    pub fn as_ranged(self) -> Self {
        match (self.envelope(), self.target()) {
            (Some([floor, maximum, allowance]), Some((base, boost))) => Self::Ranged {
                floor,
                maximum,
                allowance,
                base,
                boost,
                super_perf: self.is_super(),
            },
            _ => self,
        }
    }
    pub fn is_super(self) -> bool {
        matches!(
            self,
            Self::Super
                | Self::Ranged {
                    super_perf: true,
                    ..
                }
        )
    }
    pub fn envelope(self) -> Option<[u8; 3]> {
        match self {
            Self::Keep => None,
            Self::Ranged {
                floor,
                maximum,
                allowance,
                ..
            } => Some([floor, maximum, allowance]),
            _ => Some([115, 115, 25]),
        }
    }
    pub fn target(self) -> Option<(u8, u8)> {
        match self {
            Self::Keep => None,
            Self::Base => Some((115, 0)),
            Self::Super => Some((115, 25)),
            Self::Dynamic(v @ 5..=25) => Some((115, v)),
            Self::Ranged {
                floor,
                maximum,
                allowance,
                base,
                boost,
                super_perf,
            } if floor > 0
                && (35..=175).contains(&maximum)
                && (floor.max(35)..=maximum).contains(&base)
                && (5..=35).contains(&allowance)
                && (boost == 0 || (5..=allowance).contains(&boost))
                && (!super_perf || boost == allowance) =>
            {
                Some((base, boost))
            }
            _ => None,
        }
    }
    pub fn matches_tuning(self, t: &crate::Tuning) -> bool {
        let Some((base, boost)) = self.target() else {
            return false;
        };
        i32::from(base) == t.values[4]
            && self.is_super() == t.turbo
            && !(t.boost && t.turbo)
            && (t.turbo
                || (t.boost == (boost != 0) && (!t.boost || i32::from(boost) == t.values[5])))
    }
    /// Upper bound for the legacy fixed-envelope decoder only.
    pub const MAX_BOOST: u8 = 25;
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
                || (self.cached_gpu() && fresh.gpu_power_ready && fresh.writable_gpu()))
    }
    pub fn writable_gpu(self) -> bool {
        matches!(self.gpu,GpuSample::Awake(g) if g.valid() && (35..=175).contains(&g.base_max))
    }
    pub fn gpu_request(self, t: &crate::Tuning) -> Option<GpuPower> {
        if !self.gpu_power_ready {
            return Some(GpuPower::Keep);
        }
        if !self.writable_gpu() {
            return None;
        }
        self.editor_gpu()?.plan(t)
    }

    /// A reason for the requested scope only. A readable RAM table alone never grants writes.
    pub fn write_block(self, thermal: bool, curve: bool) -> Option<&'static str> {
        self.check_scope(thermal, curve, false, false)
    }

    pub fn bind_gpu_owner(&mut self, retained: bool) {
        self.gpu_needs_turbo = self.observed_mode == Some(3) && self.gpu_power_ready && !retained;
    }
    pub fn needs_turbo(self, curve: bool) -> bool {
        self.gpu_needs_turbo
            || self.custom == LimitsSample::Uninitialized
            || curve && self.tables == Tables::NeedsTurbo
    }
    pub fn direct_custom(self, mode: usize, curve: bool) -> bool {
        if self.gpu_needs_turbo
            || self.observed_mode.is_some_and(|actual| actual != mode)
            || (mode < 2 && self.observed_mode.is_none())
        {
            return false;
        }
        if mode == 2 && self.classic_turbo && self.isolated == Some(false) {
            return true;
        }
        matches!(self.custom, LimitsSample::Observed(_))
            && self.custom_active == Some(mode == 3)
            && !self.classic_turbo
            && matches!(mode, 0 | 1 | 3)
            && (mode == 3 || self.isolated == Some(false))
            && (!curve || self.tables != Tables::NeedsTurbo)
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
        if thermal && (!self.thermal_verified || self.temperature == Temperature::Unverified) {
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
                return Some("尚未确认本机原厂恢复表，暂禁自定义风扇曲线");
            }
            if !self.table_ready {
                return Some("风扇表状态未确认，请重新读取");
            }
        }
        None
    }
    pub fn temperature_writable(self) -> bool {
        self.thermal_verified && self.temperature != Temperature::Unverified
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
                if g.valid() && g.floor <= 175 && (35..=175).contains(&g.base_max) =>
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
        g.bounds(4).is_some_and(|r| r.valid(base))
            && (db == 0 && !next.boost || g.bounds(5).is_some_and(|r| r.valid(db)))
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
    /// Unmodified PL1/PL2/PL4 from matching factory reads. Never use these
    /// display values as an editable envelope (PL4 can be below PL2).
    pub factory_raw: [Option<[u8; 3]>; 3],
}
impl TuningBaseline {
    pub fn valid(&self) -> bool {
        if self.id == 0 || (self.clock_managed && self.clock_khz.is_none_or(|v| v == [0, 0])) {
            return false;
        }
        let Ok(s) = self.sample else {
            return self.clock_khz.is_none()
                && (self.sample != Err(ReadFailure::Unsupported) || self.factory_raw == [None; 3])
                && self
                    .factory_raw
                    .into_iter()
                    .flatten()
                    .all(|v| matches!(LimitsSample::factory(v), LimitsSample::Observed(_)));
        };
        for (raw, observed) in self
            .factory_raw
            .into_iter()
            .zip([s.office, s.balance, s.turbo])
        {
            if raw.is_some_and(|v| {
                !matches!(observed, LimitsSample::Observed(_))
                    || LimitsSample::factory(v) != observed
            }) {
                return false;
            }
        }
        if s.observed_mode.is_some_and(|m| {
            m > 3
                || s.custom_active != Some(m == 3)
                || s.classic_turbo != (m == 2 && s.isolated == Some(false))
        }) {
            return false;
        }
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
            && (!s.gpu_power_ready || s.standard && s.writable_gpu())
            && (!s.gpu_needs_turbo || (s.gpu_power_ready && s.observed_mode == Some(3)))
            && (s.tables != Tables::MatchesFactory || s.fan_shape_valid)
    }
    pub fn simulated(id: u64, turbo: Option<[u8; 3]>) -> Self {
        Self {
            id,
            clock_khz: None,
            clock_managed: false,
            factory_raw: [None; 3],
            sample: turbo.ok_or(ReadFailure::Unsupported).map(|p| Observation {
                gpu_power_ready: false,
                gpu_needs_turbo: false,
                supply: Supply::Unknown,
                custom: LimitsSample::Invalid,
                office: LimitsSample::Uninitialized,
                balance: LimitsSample::Uninitialized,
                turbo: LimitsSample::classify(p),
                temperature: Temperature::Unverified,
                tables: Tables::MissingFactory,
                fan_shape_valid: false,
                observed_mode: None,
                custom_active: None,
                forced: None,
                isolated: None,
                ramp_ms: None,
                standard: false,
                classic_turbo: false,
                thermal_verified: false,
                keep_safe: false,
                table_ready: false,
                gpu: GpuSample::Unavailable,
            }),
        }
    }
}

#[test]
fn r33_unowned_gpu_preparation_is_limited_to_live_custom_power() {
    let mut b = TuningBaseline::simulated(41, Some([90, 110, 150]));
    let mut o = b.sample.unwrap();
    o.standard = true;
    o.custom = LimitsSample::Observed([70, 85, 120]);
    o.observed_mode = Some(3);
    o.custom_active = Some(true);
    o.isolated = Some(false);
    let range = GpuRange {
        floor: 50,
        base_max: 100,
        boost_max: 15,
        configurable_base: true,
        base: None,
        boost: None,
    };
    for gpu in [
        GpuSample::Sleeping,
        GpuSample::Cached(range),
        GpuSample::Awake(range),
    ] {
        o.gpu = gpu;
        o.gpu_power_ready = o.writable_gpu();
        for retained in [false, true] {
            o.bind_gpu_owner(retained);
            let prepare = o.gpu_power_ready && !retained;
            assert_eq!(o.needs_turbo(false), prepare);
            assert_eq!(o.direct_custom(3, false), !prepare);
            b.sample = Ok(o);
            assert!(b.valid());
            if !o.gpu_power_ready {
                assert_eq!(o.gpu_request(&Default::default()), Some(GpuPower::Keep));
                b.sample.as_mut().unwrap().gpu_needs_turbo = true;
                assert!(!b.valid());
            }
        }
    }
    o.observed_mode = Some(2);
    o.custom_active = Some(false);
    o.classic_turbo = true;
    o.gpu_needs_turbo = true;
    b.sample = Ok(o);
    assert!(!b.valid());
    o.bind_gpu_owner(false);
    assert!(o.direct_custom(2, false) && !o.needs_turbo(false));
}
