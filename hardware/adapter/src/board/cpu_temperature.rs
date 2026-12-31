//! Two diagnostic observations per ownership period, on existing full grants only.
use openme_protocol::{
    diagnostics::{EcCpuSample, EcCpuTrace, NativeReport},
    Demand, HardwareControl, Snapshot,
};
use std::{
    cell::RefCell,
    time::{Duration, Instant},
};

const CPU_FAN_SENSOR: u16 = 0x043e;
const GAP: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(super) enum Probe {
    #[default]
    First,
    Waiting(Instant),
    Done,
}
impl Probe {
    pub(super) fn reset(&mut self, trace: &mut NativeReport) {
        *self = Self::First;
        trace.ec_cpu_043e = None;
    }

    pub(super) fn sample(
        &mut self,
        s: &Snapshot,
        fields: Demand,
        modern: bool,
        trace: &RefCell<NativeReport>,
        now: impl FnOnce() -> Instant,
        read: impl FnOnce(u16) -> Option<u8>,
    ) {
        // Full grants span both views. Tray hover asks for CPU_TEMP alone.
        if matches!(self, Self::Done)
            || !modern
            || s.hardware != HardwareControl::Active
            || s.declarative
            || s.panel_route.is_some()
            || !fields.has(Demand::CPU_TEMP)
            || !fields.has(Demand::CPU_METRICS)
        {
            return;
        }
        let Ok(mut trace) = trace.try_borrow_mut() else {
            return;
        };
        match self {
            Self::First => {
                let first = EcCpuSample::classify(read(CPU_FAN_SENSOR));
                trace.ec_cpu_043e = Some(EcCpuTrace {
                    first,
                    second: None,
                });
                *self = Self::Waiting(now());
            }
            Self::Waiting(at) if now().saturating_duration_since(*at) >= GAP => {
                *self = Self::Done;
                if let Some(t) = &mut trace.ec_cpu_043e {
                    t.second = Some(EcCpuSample::classify(read(CPU_FAN_SENSOR)));
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openme_core_domain::SimHost;
    use openme_protocol::{OperationLease, SessionGeneration};

    fn active() -> Snapshot {
        let lease = OperationLease {
            generation: SessionGeneration(1),
            serial: 1,
        };
        let mut s = SimHost::isolated(0, lease).unwrap().current().clone();
        s.hardware = HardwareControl::Active;
        s
    }

    #[test]
    fn r33_cpu_probe_never_reads_outside_modern_native_full_panel() {
        let mut s = active();
        let mut probe = Probe::default();
        let trace = RefCell::default();
        let mut denied = |s: &Snapshot, fields, modern| {
            probe.sample(s, Demand(fields), modern, &trace, Instant::now, |_| {
                panic!("EC read")
            });
        };
        denied(&s, Demand::ALL, false);
        for mask in [
            0,
            Demand::CPU_MINI,
            Demand::CPU_METRICS,
            Demand::CPU_TEMP,
            Demand::FACTORY,
        ] {
            denied(&s, mask, true);
        }
        s.panel_route = Some(openme_protocol::PanelRoute::T140);
        denied(&s, Demand::ALL, true);
        s.panel_route = None;
        s.declarative = true;
        denied(&s, Demand::ALL, true);
        s.declarative = false;
        for control in [HardwareControl::Released, HardwareControl::Unavailable] {
            s.hardware = control;
            denied(&s, Demand::ALL, true);
        }
        assert!(trace.borrow().ec_cpu_043e.is_none());
        assert!(!super::super::bank_writable(CPU_FAN_SENSOR));
    }

    #[test]
    fn r33_cpu_probe_restarts_without_evidence_from_previous_owner() {
        let s = active();
        let trace = RefCell::default();
        let mut probe = Probe::default();
        let fields = Demand(Demand::CPU_METRICS | Demand::CPU_TEMP);
        probe.sample(&s, fields, true, &trace, Instant::now, |_| Some(67));
        probe.reset(&mut trace.borrow_mut());
        assert!(trace.borrow().ec_cpu_043e.is_none());
        probe.sample(&s, fields, true, &trace, Instant::now, |_| None);
        assert_eq!(
            trace.borrow().ec_cpu_043e,
            Some(EcCpuTrace {
                first: EcCpuSample::ReadFailed,
                second: None,
            })
        );
    }

    #[test]
    fn r33_cpu_probe_spaces_and_bounds_even_failed_or_constant_samples() {
        use EcCpuSample::*;
        let s = active();
        let start = Instant::now();
        for (a, b, first, second) in [
            (None, Some(0), ReadFailed, Invalid(0)),
            (Some(125), None, Invalid(125), ReadFailed),
            (Some(254), Some(255), Invalid(254), Invalid(255)),
            (Some(1), Some(124), Celsius(1), Celsius(124)),
            (Some(45), Some(45), Celsius(45), Celsius(45)),
        ] {
            let mut probe = Probe::default();
            let trace = RefCell::default();
            let mut reads = [a, b].into_iter();
            let mut tick = |elapsed| {
                probe.sample(
                    &s,
                    Demand(Demand::ALL),
                    true,
                    &trace,
                    || start + elapsed,
                    |addr| {
                        assert_eq!(addr, 0x043e);
                        reads.next().expect("third EC read")
                    },
                );
            };
            tick(Duration::ZERO);
            tick(GAP - Duration::from_millis(1));
            assert_eq!(
                trace.borrow().ec_cpu_043e,
                Some(EcCpuTrace {
                    first,
                    second: None
                })
            );
            tick(GAP);
            tick(GAP * 10);
            assert_eq!(
                trace.borrow().ec_cpu_043e,
                Some(EcCpuTrace {
                    first,
                    second: Some(second)
                })
            );
        }
    }
}
