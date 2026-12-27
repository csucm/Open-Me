use super::*;
use crate::baseline::{GpuRange, LimitsSample, Observation};

/// Session evidence only. Never persisted with a v8 settings book.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Factory {
    office: LimitsSample,
    balance: LimitsSample,
    gpu: Option<GpuRange>,
}

impl Factory {
    pub(super) fn valid(self, turbo: Option<[u8; 3]>) -> bool {
        turbo.is_some_and(|v| LimitsSample::classify(v) == LimitsSample::Observed(v))
            && [self.office, self.balance].into_iter().all(|s| match s {
                LimitsSample::Observed(v) => LimitsSample::classify(v) == s,
                _ => true,
            })
            && self
                .gpu
                .is_none_or(|g| g.valid() && g.base.is_none() && g.boost.is_none())
    }
}

impl TuneBook {
    /// Resolve untouched built-ins against the same factory inputs as the editor.
    /// This temporary copy grants no editing or device permissions.
    pub fn observed_catalogue(
        &self,
        turbo: [u8; 3],
        office: LimitsSample,
        balance: LimitsSample,
        gpu: GpuRange,
    ) -> Option<Self> {
        let factory = Factory {
            office,
            balance,
            gpu: Some(gpu),
        };
        if !factory.valid(Some(turbo)) {
            return None;
        }
        let mut book = self.clone();
        book.project_turbo(Some(turbo), Some(self));
        book.factory = Some(factory);
        Some(book)
    }

    pub fn persistent(&self) -> Self {
        let mut book = self.clone();
        book.factory = None;
        book
    }
    pub fn has_factory_inputs(&self) -> bool {
        self.factory.is_some()
    }
    pub fn project_factory(&mut self, sample: Option<Observation>) {
        self.factory = sample
            .filter(|s| s.reference().is_some() && s.reference() == self.turbo)
            .map(|s| Factory {
                office: s.office,
                balance: s.balance,
                gpu: s.editor_gpu().map(|g| GpuRange {
                    base: None,
                    boost: None,
                    ..g
                }),
            });
        self.saved = self.project_saved(self.saved);
    }
    // Never migrate an edited row, a user preset, or an applied setting.
    pub fn project_saved(&self, stored: Tuning) -> Tuning {
        if self.factory.is_some() {
            if let Some(item) = self
                .selected()
                .filter(|p| p.builtin && p.factory() == Some(stored))
            {
                let mut t = self.default_for(item).unwrap_or(stored);
                if self.factory.is_some_and(|f| f.gpu.is_none()) {
                    t = TuningAccess {
                        discrete: false,
                        fans: FanTopology::Dual,
                    }
                    .merge(t, stored);
                }
                return t;
            }
        }
        stored
    }
    pub fn default_for(&self, item: &TuneItem) -> Option<Tuning> {
        let (_, _, i) = FACTORY.iter().find(|f| f.0 == item.id && item.builtin)?;
        self.factory_preset(*i)
    }
    pub(super) fn factory_preset(&self, i: usize) -> Option<Tuning> {
        let Some(f) = self.factory else {
            return Some(Tuning::preset(i));
        };
        let [p, q, r] = self.turbo?.map(i32::from);
        let observed = |sample| match sample {
            LimitsSample::Observed(v) => Some(v.map(i32::from)),
            _ => None,
        };
        let (pl, curve, ramp) = match i {
            0 => (observed(f.office)?, [10, 15, 25, 35, 45, 55, 65, 100], 300),
            1 => (observed(f.balance)?, [20, 30, 45, 55, 65, 75, 85, 100], 300),
            2 => ([p, q, r], [30, 45, 60, 75, 85, 95, 100, 100], 100),
            _ => {
                let b = observed(f.balance)?[0];
                let a = if p > b {
                    (p + b + 1) / 2
                } else {
                    (85 * p + 50) / 100
                };
                (
                    [a.max(15), p, ((5 * p + 2) / 4).clamp(p + 20, r)],
                    [15, 25, 35, 45, 58, 70, 80, 100],
                    500,
                )
            }
        };
        let mut t = Tuning::preset(i);
        t.values[..3].copy_from_slice(&pl);
        t.values[3] = if i == 0 { 85 } else { 95 };
        t.temp_limit = true;
        t.custom_fans = i != 1;
        t.fans = [curve; 2];
        t.values[8] = ramp;
        t.boost = i == 0;
        t.turbo = i != 0;
        if let Some(g) = f.gpu {
            let max = i32::from(g.base_max);
            let base = if i == 0 && g.configurable_base {
                ((3 * max + 2) / 4).clamp(i32::from(g.floor), max)
            } else {
                max
            };
            let boost = i32::from(g.boost_max);
            t.values[4] = base.clamp(35, 115);
            t.values[5] = if i == 0 { boost.min(10) } else { boost.min(25) };
        }
        // An unavailable GPU must never make the current edited row a
        // factory template. Access-specific merging belongs to the caller.
        t.values[6..8].fill(0);
        (t.valid() && self.fits(&t)).then_some(t)
    }
}

impl TuneBook {
    pub fn selected(&self) -> Option<&TuneItem> {
        self.items.iter().find(|p| p.id == self.active)
    }
    pub fn remove_selected(&mut self) -> bool {
        let Some(i) = self.items.iter().position(|p| p.id == self.active) else {
            return false;
        };
        self.items.remove(i);
        self.active = self.items.first().map(|p| p.id.clone()).unwrap_or_default();
        if self.items.is_empty() {
            self.saved = Tuning::default();
        }
        true
    }
    pub fn restore_defaults(&mut self) -> bool {
        if self.factory.is_some()
            && FACTORY.iter().any(|(id, _, i)| {
                !self.items.iter().any(|item| item.id == *id) && self.factory_preset(*i).is_none()
            })
        {
            return false;
        }
        let mut changed = false;
        for (id, base, index) in FACTORY {
            if self.items.iter().any(|p| p.id == id) {
                continue;
            }
            let mut name = base.to_owned();
            for n in 2..=13 {
                if self.items.iter().all(|p| p.name != name) {
                    break;
                }
                name = format!("{base} {n}");
            }
            if self.items.is_empty() {
                self.active = id.into();
                let Some(t) = self.factory_preset(index) else {
                    return false;
                };
                self.saved = t;
            }
            self.items.push(TuneItem {
                id: id.into(),
                name,
                builtin: true,
            });
            changed = true;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::baseline::{GpuSample, Temperature, TuningBaseline};
    #[test]
    fn extreme_creation_uses_factory_not_selection_and_preserves_inaccessible_fields() {
        let mut book = TuneBook::default();
        assert_eq!(book.extreme_default(), Some(Tuning::preset(2)));
        book.active = "preset_quiet".into();
        book.project_turbo(Some([140, 165, 250]), None);
        let mut s = TuningBaseline::simulated(1, book.turbo).sample.unwrap();
        s.gpu = GpuSample::Awake(GpuRange {
            floor: 105,
            base_max: 105,
            boost_max: 20,
            configurable_base: false,
            base: None,
            boost: None,
        });
        book.project_factory(Some(s));
        let t = book.extreme_default().unwrap();
        assert_eq!(t.values[..6], [140, 165, 250, 95, 105, 20]);
        assert!(t.temp_limit && t.turbo && !t.boost && t.custom_fans);
        assert_eq!(t.values[8], 100);
        assert_eq!(t.fans, [[30, 45, 60, 75, 85, 95, 100, 100]; 2]);
        let saved = Tuning::preset(0);
        let merged = TuningAccess {
            discrete: false,
            fans: FanTopology::Single,
        }
        .merge(t, saved);
        assert_eq!(merged.values[4..8], saved.values[4..8]);
        assert_eq!(
            (merged.turbo, merged.boost, merged.fans[1]),
            (saved.turbo, saved.boost, saved.fans[1])
        );
        assert_eq!(merged.fans[0], t.fans[0]);
        assert!(book.create("测试", merged));
        assert_eq!(book.saved, merged);
        book.project_turbo(None, None);
        assert!(book.extreme_default().is_none());
    }
    #[test]
    fn verified_presets_follow_ec_and_preserve_local_edits() {
        let mut b = TuneBook::default();
        let mut read = TuningBaseline::simulated(1, b.turbo);
        let mut s = read.sample.unwrap();
        s.office = LimitsSample::Observed([25, 40, 75]);
        s.balance = LimitsSample::Observed([45, 65, 100]);
        s.gpu = GpuSample::Awake(GpuRange {
            floor: 35,
            base_max: 115,
            boost_max: 25,
            configurable_base: true,
            base: None,
            boost: None,
        });
        b.project_factory(Some(s));
        assert!(b.has_factory_inputs() && !b.persistent().has_factory_inputs());
        for (id, pl) in [
            ("preset_silent_beast", [58, 70, 90]),
            ("preset_balance", [45, 65, 100]),
            ("preset_quiet", [25, 40, 75]),
            ("preset_extreme", [70, 95, 135]),
        ] {
            b.active = id.into();
            assert!(b.restore());
            let t = b.saved;
            assert!(t.valid() && s.permits_draft(&t, &Tuning::default()));
            assert_eq!(t.values[..3], pl);
            let quiet = id == "preset_quiet";
            assert_eq!((t.turbo, t.boost), (!quiet, quiet));
            assert_eq!(&t.values[4..6], if quiet { &[86, 10] } else { &[115, 25] });
            let mut edited = t;
            edited.values[3] = 100;
            assert_eq!(b.project_saved(edited), edited);
        }
        if let GpuSample::Awake(ref mut g) = s.gpu {
            g.floor = 115;
            g.configurable_base = false;
        }
        b.project_factory(Some(s));
        b.active = "preset_quiet".into();
        assert!(b.restore());
        assert_eq!(b.saved.values[4], 115);
        for target in [79, 80, 95, 96, 100, 101] {
            s.temperature = Temperature::Target(target);
            read.sample = Ok(s);
            b.saved.values[3] = target.into();
            assert_eq!(s.temperature_range(), Some((80, 100)));
            assert_eq!(read.valid(), (80..=100).contains(&target));
            assert_eq!(read.valid(), b.saved.valid());
        }
    }
}
