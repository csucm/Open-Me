use super::*;
use openme_model::mini::{Demand, MiniCard};

/// Stable card identities determine size, actions and visible demand together.
pub(super) struct MiniGeometry<'a>(pub &'a State);
impl State {
    pub(super) fn mini_second_fan(&self) -> bool {
        self.candidate
            && !self.declarative
            && !self.integrated
            && !self.released()
            && self.details.fans == openme_model::FanTopology::Dual
    }
    pub(super) fn mini_gpu_live(&self) -> bool {
        let running = self.details.prefs.running_gpu;
        self.switching.status == openme_model::GpuStatus::PanelOnly
            || self.switching.status.confirmed()
                && self.tuning_access().discrete
                && ((self.candidate && !self.declarative && !self.released())
                    || (self.switching.status != openme_model::GpuStatus::RunningOnly
                        && self.gpu == running))
    }
}
impl<'a> MiniGeometry<'a> {
    pub fn card(&self, card: MiniCard) -> (MiniCard, &'static str, f32) {
        use MiniCard::*;
        let s = self.0;

        let (icon, height) = match card {
            Performance => ("performance", 100.),
            Gpu => ("gpu", if s.integrated { 74. } else { 100. }),
            Refresh => ("display", 74.),
            Brightness => ("brightness", 68.),
            Keyboard => ("keyboard", if s.lighting.rgb() { 111. } else { 72. }),
            Battery => ("battery", 74.),
        };
        (card, icon, height)
    }
    pub fn rows(&self) -> impl Iterator<Item = (MiniCard, &'static str, f32)> + 'a {
        let s = self.0;
        s.mini
            .effective
            .top
            .iter()
            .copied()
            .map(move |card| MiniGeometry(s).card(card))
    }
    pub fn quick_span(&self) -> f32 {
        if self.0.mini.effective.quick.iter().any(Option::is_some) {
            68.
        } else {
            12.
        }
    }
    pub fn height(&self) -> f32 {
        36. + self.rows().map(|(_, _, h)| h + 6.).sum::<f32>() + self.quick_span() + 22. + 6.
    }
}
impl Layout {
    pub(super) fn visible(&self, r: Box2) -> bool {
        r.w > 0.
            && r.h > 0.
            && r.x < self.width
            && r.x + r.w > self.body_x
            && r.y < self.height - self.footer
            && r.y + r.h > 32.
    }
    pub(super) fn mini_card(&mut self, s: &State, card: MiniCard, r: Box2) {
        if self.visible(r) {
            self.demand.0 |= match card {
                MiniCard::Performance if s.panel_rpm => Demand::CPU_MINI,
                MiniCard::Performance => Demand(Demand::CPU_MINI).for_fans(s.details.fans).0,
                MiniCard::Gpu if s.mini_gpu_live() => Demand::mini_gpu(s.details.fans),
                MiniCard::Gpu if s.mini_second_fan() => Demand::SECOND_FAN,
                _ => 0,
            };
        }
    }
    pub(super) fn overview_card(&mut self, id: TileId, s: &State) {
        if self.visible(self.drawn[&id]) {
            let fields = tile_spec(id).fields;
            self.demand.0 |= if s.panel_rpm {
                fields
            } else {
                Demand(fields).for_fans(s.details.fans).0
            };
        }
    }
}

#[derive(Default, Clone, PartialEq, Eq)]
pub enum GpuDisplay {
    #[default]
    Live,
    Sleeping,
    Hold {
        temp: Option<u16>,
        usage: Option<u16>,
        watts: Option<u16>,
        mhz: [Option<u16>; 2],
        memory: GpuMemory,
    },
}
#[derive(Default, Clone, PartialEq, Eq)]
pub struct Readings {
    pub gpu_display: GpuDisplay,
    pub models: [Option<std::sync::Arc<str>>; 2],
    pub cpu_temp_thermal_zone: bool,
    pub cpu_topology: Option<(u16, u16)>,
    pub temp: [Option<u16>; 2],
    pub rpm: [Option<u16>; 2],
    pub mhz: [Option<u16>; 3],
    pub usage: [Option<u16>; 2],
    pub watts: [Option<u16>; 2],
    pub memory: GpuMemory,
    pub battery: Option<u16>,
    pub charge_trend: ChargeTrend,
    pub plugged: Option<bool>,
    pub factory: FactoryTargets,
}
pub(super) fn reading(v: Option<u16>, unit: &str) -> String {
    v.map_or_else(|| "—".into(), |v| format!("{v}{unit}"))
}
impl Readings {
    pub fn hold_values(&self) -> Option<GpuDisplay> {
        let [_, core, mem] = self.mhz;
        let (temp, usage, watts) = (self.temp[1], self.usage[1], self.watts[1]);
        ([temp, usage, watts, core, mem].iter().any(Option::is_some)
            || matches!(self.memory, GpuMemory::Measured { .. }))
        .then_some(GpuDisplay::Hold {
            temp,
            usage,
            watts,
            mhz: [core, mem],
            memory: self.memory,
        })
    }
    // This projection is private to drawing and accessibility. Raw samples stay untouched.
    pub(super) fn displayed(&self) -> std::borrow::Cow<'_, Self> {
        if let GpuDisplay::Hold {
            temp,
            usage,
            watts,
            mhz,
            memory,
        } = self.gpu_display
        {
            let mut shown = self.clone();
            shown.temp[1] = temp;
            shown.usage[1] = usage;
            shown.watts[1] = watts;
            shown.mhz[1..].copy_from_slice(&mhz);
            shown.memory = memory;
            std::borrow::Cow::Owned(shown)
        } else {
            std::borrow::Cow::Borrowed(self)
        }
    }
    pub fn clear_gpu(&mut self) {
        self.gpu_display = GpuDisplay::Live;
        self.models[1] = None;
        self.temp[1] = None;
        self.mhz[1..].fill(None);
        self.usage[1] = None;
        self.watts[1] = None;
        self.memory = Default::default();
        self.factory.tgp = None;
    }
    pub(super) fn thermal(&self, i: usize) -> String {
        format!(
            "{} {} · fans {}",
            ["CPU", "GPU"][i],
            reading(self.temp[i], "°C"),
            reading(self.rpm[i], " RPM")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r30_panel_only_mini_reads_without_a_switch_target() {
        let mut s = State::default();
        s.candidate = true;
        s.core_connected = true;
        s.details.hardware = openme_model::service::HardwareControl::Active;
        s.switching = openme_model::GpuSwitch {
            status: openme_model::GpuStatus::PanelOnly,
            epoch: 1,
            ..Default::default()
        };
        s.gpu = 0;
        s.details.prefs.running_gpu = 0;
        assert!(s.mini_gpu_live() && !s.tuning_access().discrete);
        for i in 0..3 {
            assert!(!s.interactive(Action::Gpu(i)));
        }
        s.native_modes = true;
        s.mode = openme_model::MODE_UNKNOWN;
        s.mode_pending = true;
        for i in 0..3 {
            assert!(!s.interactive(Action::Mode(i)));
        }
        assert!(s.tuning_read_only());
    }
    #[test]
    fn v71_native_modes_do_not_grant_custom_slot() {
        let mut s = State::default();
        s.candidate = true;
        s.core_connected = true;
        s.details.hardware = openme_model::service::HardwareControl::Active;
        s.native_modes = true;
        for n in 0..3 {
            s.mode = n;
            assert_eq!(s.performance_name(), MODES[n]);
            assert!(s.interactive(Action::Mode(n)));
            assert!(!s.interactive(Action::Mode(3)));
            assert!(!s.can_apply_tuning());
        }
        s.mode = openme_model::MODE_UNKNOWN;
        assert_eq!(s.performance_name(), "档位未知");
    }
    #[test]
    fn q54_unconfirmed_mini_cannot_select_a_route_or_issue_mode_changes() {
        let mut s = State::default();
        s.candidate = true;
        s.switching.status = openme_model::GpuStatus::Unconfirmed;
        s.switching.revoke();
        assert!(!s.mini_gpu_live());
        for i in 0..3 {
            assert!(!s.interactive(Action::Mode(i)) && !s.interactive(Action::Gpu(i)));
        }
        s.switching.status = openme_model::GpuStatus::Ready;
        s.details.fans = openme_model::FanTopology::Unknown;
        assert!(!s.interactive(Action::Mode(1)));
        s.details.fans = openme_model::FanTopology::Dual;
        assert!(!s.interactive(Action::Mode(1)));
        s.native_modes = true;
        assert!(s.interactive(Action::Mode(1)));
    }
    #[test]
    fn r30_secondary_fan_is_independent_of_discrete_temperature() {
        let mut s = State::default();
        s.candidate = true;
        s.details.hardware = openme_model::service::HardwareControl::Active;
        s.switching.status = openme_model::GpuStatus::Unconfirmed;
        s.details.fans = openme_model::FanTopology::Dual;
        s.mini.effective.top = vec![openme_model::mini::MiniCard::Gpu];
        s.readings.rpm[1] = Some(0);
        s.readings.factory = FactoryTargets {
            pl1: Some(35),
            tgp: Some(80),
        };
        s.readings.clear_gpu();
        assert_eq!(
            (s.readings.factory.pl1, s.readings.factory.tgp),
            (Some(35), None)
        );
        let l = Layout::new(false, 360., 760., &s);
        assert!(l.demand.has(Demand::SECOND_FAN));
        assert!(!l.demand.has(Demand::GPU_FIELDS));
        assert!(l
            .spoken()
            .any(|(_, f)| f.name(&s.readings, s.factory_discrete()).contains("0 RPM")));
        s.details.fans = openme_model::FanTopology::Single;
        assert!(!Layout::new(false, 360., 760., &s)
            .demand
            .has(Demand::SECOND_FAN));
    }

    #[test]
    fn r30_mini_uses_the_running_adapter_while_a_target_is_staged() {
        let mut s = State::default();
        s.candidate = true;
        s.details.hardware = openme_model::service::HardwareControl::Active;
        s.details.prefs.running_gpu = 1;
        s.mini.effective.top = vec![MiniCard::Gpu];
        for (status, selected) in [
            (openme_model::GpuStatus::Ready, 2),
            (openme_model::GpuStatus::RunningOnly, 1),
        ] {
            s.switching.status = status;
            s.gpu = selected;
            assert!(Layout::new(false, 360., 760., &s)
                .demand
                .has(Demand::GPU_TEMP));
        }
    }

    #[test]
    fn q54_unknown_fans_show_temperatures_without_rpm() {
        let mut s = State::default();
        s.details.fans = openme_model::FanTopology::Unknown;
        s.readings.temp[0] = Some(45);
        let l = Layout::at_dpi(false, MINI.0, MINI.1, &s, 144);
        assert!(l.demand.has(Demand::CPU_TEMP));
        assert!(!l.demand.has(Demand::CPU_FAN | Demand::SECOND_FAN));
        assert!(l
            .spoken()
            .any(|(_, field)| field.name(&s.readings, s.factory_discrete()) == "CPU 温度 45°C"));
        let full = Layout::new(true, 920., 950., &s);
        assert!(!full.demand.has(Demand::CPU_FAN | Demand::SECOND_FAN));
    }

    #[test]
    fn single_fan_mini_keeps_gpu_temperature_without_a_phantom_tachometer() {
        let mut s = State::default();
        s.details.fans = openme_model::FanTopology::Single;
        s.readings.temp[1] = Some(55);
        let l = Layout::at_dpi(false, MINI.0, MINI.1, &s, 144);
        assert!(l.demand.has(Demand::GPU_TEMP));
        assert!(!l.demand.has(Demand::SECOND_FAN));
        let (_, slot) = l
            .spoken()
            .find(|(_, field)| field.key() == "live/mini/1")
            .unwrap();
        assert_eq!(
            slot.name(&s.readings, s.factory_discrete()),
            "GPU 温度 55°C"
        );
        s.details.prefs.running_gpu = 0;
        let l = Layout::at_dpi(false, MINI.0, MINI.1, &s, 144);
        assert!(!l.demand.has(Demand::GPU_FIELDS | Demand::SECOND_FAN));
    }

    #[test]
    fn q60_unknown_mini_has_no_selection_or_mode_actions() {
        let mut s = State::default();
        s.candidate = true;
        s.mode = openme_model::MODE_UNKNOWN;
        s.mode_pending = true;
        s.switching = openme_model::GpuSwitch {
            writable: 7,
            paths: openme_model::GpuSwitch::HYBRID,
            ..Default::default()
        };
        for i in 0..=3 {
            assert!(!s.interactive(Action::Mode(i)));
            assert_eq!(s.interactive(Action::Gpu(i)), i < 3);
        }
        assert!(!s.can_apply_tuning() && !s.interactive(Action::Apply));
        let l = Layout::at_dpi(false, MINI.0, MINI.1, &s, 144);
        assert!(l.cmd.iter().any(
            |cmd| matches!(cmd,Cmd::Text(_,text,MINI_PRESET,_,0) if text=="性能模式：档位未知")
        ));
    }
    #[test]
    fn q49_pending_mini_has_no_custom_name() {
        let mut s = State::default();
        s.mode = 3;
        s.candidate = true;
        s.mode_pending = true;
        let l = Layout::at_dpi(false, MINI.0, MINI.1, &s, 144);
        assert!(l.cmd.iter().any(
            |cmd| matches!(cmd,Cmd::Text(_,text,MINI_PRESET,_,0) if text=="性能模式：档位待确认")
        ));
    }
    #[test]
    fn performance_name_stays_clear_of_live_cpu_updates() {
        let mut s = State::default();
        let name = "自定义长名称验证方案甲乙";
        assert!(s.details.book.create(name, openme_model::Tuning::preset(0)));
        s.selection.applied = Some(s.details.book.current().clone());
        for (mode, available, expected) in [
            (0, true, "性能模式：办公"),
            (1, true, "性能模式：均衡"),
            (2, true, "性能模式：狂暴"),
            (3, true, "自定义模式：自定义长名称验证方案甲乙"),
            (3, false, "性能模式：自定义"),
        ] {
            s.mode = mode;
            s.custom = available;
            s.readings = Readings::default();
            let mut l = Layout::at_dpi(false, MINI.0, MINI.1, &s, 144);
            let title = |layout: &Layout| {
                layout
                    .cmd
                    .iter()
                    .find_map(|cmd| match cmd {
                        Cmd::Text(r, text, MINI_PRESET, _, 0) if text == expected => Some(*r),
                        _ => None,
                    })
                    .unwrap()
            };
            let left = title(&l);
            let &(slot, _) = l
                .live
                .iter()
                .find(|(_, field)| matches!(field, Field::Mini(0)))
                .unwrap();
            let before = layout_counts();
            s.readings.temp[0] = Some(100);
            s.readings.rpm[0] = Some(5500);
            let damage = l.refresh_live(&s);
            let Cmd::Text(right, text, 0, _, 2) = &l.cmd[slot] else {
                panic!("missing CPU slot")
            };
            assert_eq!(text, "CPU 100°C · fans 5500 RPM");
            assert!(left.x + left.w + 6. <= right.x && right.w >= 168.);
            assert_eq!(damage.0.len(), 1);
            assert!(damage.0[0].left as f32 >= (left.x + left.w) * 1.5);
            assert_eq!(title(&l).w, left.w);
            assert!(l.refresh_live(&s).0.is_empty());
            assert_eq!(layout_counts(), before);
        }
    }
}
