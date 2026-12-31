use super::Readings;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChargeStatus {
    Unknown,
    NoLimit,
    Message(&'static str),
    Set { percent: u16, confirmed: bool },
}

// Only distinct Core plans contain new battery samples. A repaint or a
// sensor tick under the same plan must not count as a second observation.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct ChargeTrend {
    sample: Option<(u64, Instant, u16, u16)>,
    since: Option<Instant>,
    rising: bool,
    held: bool,
}

impl ChargeTrend {
    pub fn observe(
        &mut self,
        status: ChargeStatus,
        plan: u64,
        now: Instant,
        battery: Option<u16>,
        plugged: Option<bool>,
    ) {
        let (
            ChargeStatus::Set {
                percent: limit @ (60 | 80),
                ..
            },
            Some(level @ 0..=100),
            Some(true),
        ) = (status, battery, plugged)
        else {
            *self = Self::default();
            return;
        };
        if level <= limit {
            *self = Self::default();
            return;
        }
        // Match the ordinary board refresh and expiration windows.
        let previous = self.sample.filter(|&(_, at, target, _)| {
            target == limit
                && now
                    .checked_duration_since(at)
                    .is_some_and(|age| age < Duration::from_secs(14))
        });
        if let Some((id, _, _, old)) = previous {
            if plan == id {
                return;
            }
            if level > old {
                self.since = Some(now);
                self.rising = true;
                self.held = false;
            } else if self
                .since
                .is_some_and(|at| now.duration_since(at) >= Duration::from_secs(6))
            {
                self.held = true;
                self.rising = false;
            }
        } else {
            *self = Self {
                since: Some(now),
                ..Default::default()
            };
        }
        self.sample = Some((plan, now, limit, level));
    }
}

impl ChargeStatus {
    pub fn text(self, readings: &Readings) -> String {
        match self {
            Self::Unknown => "未能识别充电上限".into(),
            Self::NoLimit => "不限充".into(),
            Self::Message(reason) => format!("充电上限：{reason}"),
            Self::Set { percent, confirmed } => {
                let trend = readings.charge_trend;
                let current = trend.sample.is_some_and(|(_, _, target, level)| {
                    target == percent
                        && readings.battery == Some(level)
                        && readings.plugged == Some(true)
                });
                let result = if current && trend.rising {
                    "电量仍在上升"
                } else if confirmed || (current && trend.held) {
                    "已生效"
                } else {
                    "已设置"
                };
                format!("充电上限 {percent}%：{result}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn charge_trend_tracks_distinct_plugged_samples_only() {
        let mut d = Readings::default();
        let start = Instant::now();
        let mut sample = |percent, id, seconds, level, ac| {
            let status = ChargeStatus::Set {
                percent,
                confirmed: false,
            };
            d.battery = level;
            d.plugged = ac;
            d.charge_trend
                .observe(status, id, start + Duration::from_secs(seconds), level, ac);
            status.text(&d)
        };
        let ac = Some(true);
        let set = "充电上限 80%：已设置";
        let on = "充电上限 80%：已生效";
        assert_eq!(sample(80, 1, 0, Some(100), ac), set);
        assert_eq!(sample(80, 1, 6, Some(100), ac), set);
        assert_eq!(sample(80, 2, 7, Some(100), ac), on);
        assert_eq!(sample(80, 3, 14, Some(96), ac), on);
        assert_eq!(
            sample(80, 4, 21, Some(97), ac),
            "充电上限 80%：电量仍在上升"
        );
        assert_eq!(
            sample(80, 5, 22, Some(97), ac),
            "充电上限 80%：电量仍在上升"
        );
        assert_eq!(sample(80, 6, 28, Some(97), Some(false)), set);
        assert_eq!(sample(80, 7, 35, Some(97), ac), set);
        assert_eq!(sample(80, 8, 42, None, ac), set);
        assert_eq!(sample(80, 9, 49, Some(97), ac), set);
        assert_eq!(sample(80, 10, 70, Some(97), ac), set);
        assert_eq!(sample(80, 11, 77, Some(80), ac), set);
        assert_eq!(sample(80, 12, 84, Some(79), ac), set);
        assert_eq!(sample(60, 13, 91, Some(79), ac), "充电上限 60%：已设置");
        assert_eq!(sample(60, 14, 98, Some(79), ac), "充电上限 60%：已生效");
        assert_eq!(sample(100, 15, 105, Some(100), ac), "充电上限 100%：已设置");
        assert_eq!(sample(100, 16, 112, Some(100), ac), "充电上限 100%：已设置");
    }
}
