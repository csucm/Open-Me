use super::{
    commands, reject, Cpu, Engine, Gpu, HardwarePowerMode, Save, Settlement, TuningFailure,
};
use openme_protocol::*;
use openrevo_core::system::config::CustomProfileConfig;

impl Engine {
    pub(super) fn manage_local(&mut self, r: &Request, s: &Snapshot) -> Checked<Receipt> {
        let Command::Manage { edit, .. } = &r.command else {
            return Err("expected local edit");
        };
        // A released session may edit the local catalogue within the
        // already established ranges. Never retain or recreate a write grant.
        let baseline = if s.released() {
            None
        } else {
            let Some((revision, baseline)) = self.editor else {
                return reject(r, "请先读取设备能力");
            };
            if revision != s.revision || baseline.reference() != s.book.turbo {
                return reject(r, "设备状态已变化，请重新读取");
            }
            Some(baseline)
        };
        let Ok(mut next) = r.command.apply(s) else {
            return reject(r, "方案或上限无效");
        };
        match edit {
            TuneEdit::Save(t) | TuneEdit::Create(_, t) => {
                let seed = openme_model::TuningAccess::creation_seed(s.prefs.tuning);
                let old = if matches!(edit, TuneEdit::Save(_)) {
                    &s.book.saved
                } else {
                    &seed
                };
                let permitted = match baseline {
                    Some(b) => b.permits_draft(t, old),
                    None => {
                        let mut local = s.tuning_access();
                        local.discrete = false;
                        local.merge(*t, *old) == *t
                    }
                };
                if *t != next.book.saved || !permitted || !s.book.fits(t) {
                    return reject(r, "方案参数与本机范围不符");
                }
            }
            TuneEdit::Select(_) | TuneEdit::Delete if !next.book.items.is_empty() => {
                let Some(disk) = self.io.stored_tuning() else {
                    return reject(r, "无法读取本地方案");
                };
                let Some((_, t)) = disk
                    .book
                    .items
                    .iter()
                    .zip(&disk.presets)
                    .find(|(item, _)| item.id == next.book.active)
                else {
                    return reject(r, "方案目录已变化");
                };
                next.book.saved = next.book.project_saved(*t);
            }
            _ => (),
        }
        if !next.valid()
            || next.mode != s.mode
            || next.prefs != s.prefs
            || next.custom.applied != s.custom.applied
        {
            return reject(r, "无法保存调校方案");
        }
        match self.io.save(&r.command, &next) {
            Save::Saved => {
                self.editor = baseline.map(|b| (next.revision, b));
                self.write_baseline = None;
                Settlement::new(Outcome::ConfigurationSaved).finish(r, Some(next))
            }
            Save::Failed => Settlement::new(Outcome::ConfigurationSaveFailed).finish(r, None),
            Save::Blocked => reject(r, "配置已变化，未保存"),
        }
    }
    pub(super) fn cpu_fans(&mut self, r: &Request, s: &Snapshot) -> Checked<Receipt> {
        let Command::ApplyCpuFans {
            baseline_id,
            pl1,
            pl2,
            pl4,
            thermal,
            fans,
            gpu_power,
            offsets,
            ramp_smooth,
            ramp_ms,
            ..
        } = &r.command
        else {
            return Err("wrong command");
        };
        let proof = self.editor.take();
        let grant = self.write_baseline.take();
        let prepare = || -> Checked<_> {
            let (revision, obs) = proof.ok_or("调校基线已失效，请重新读取")?;
            let grant = grant.ok_or("调校基线已失效，请重新读取")?;
            if grant.id != *baseline_id
                || grant.book != s.book
                || grant.switching != s.switching
                || grant.running != s.prefs.running_gpu
                || revision != s.revision
                || obs.reference() != s.book.turbo
                || !r.command.candidate_for(s)
            {
                return Err("调校基线已失效，请重新读取");
            }
            if let Some(reason) = obs.check_scope(
                *thermal != CpuThermal::Keep,
                matches!(fans, CpuFans::Curve(_)),
                false,
                s.options.battery_performance,
            ) {
                return Err(reason);
            }
            if s.mode != 2 || !obs.classic_turbo || obs.isolated != Some(false) {
                return Err("请先切换到原厂狂暴档，再重新读取");
            }
            if obs.gpu_request(&s.book.saved) != Some(*gpu_power) {
                return Err("显卡功耗基线已变化，请重新读取");
            }
            let next = r.command.apply(s)?;
            let t = &next.prefs.tuning;
            let saved = &s.book.saved;
            if !next.valid()
                || saved.values[..3] != t.values[..3]
                || saved.smooth != t.smooth
                || saved.values[8] != t.values[8]
                || (*thermal != CpuThermal::Keep
                    && (saved.temp_limit != t.temp_limit
                        || t.temp_limit && saved.values[3] != t.values[3]))
                || (saved.custom_fans != t.custom_fans
                    && !(saved.custom_fans
                        && obs.missing_factory_tables()
                        && matches!(fans, CpuFans::KeepFactory)))
                || (t.custom_fans && saved.fans != t.fans)
            {
                return Err("方案已变化，请保存后重新读取");
            }
            let table = if let CpuFans::Curve(points) = fans {
                if s.tuning_access().fans != FanTopology::Dual {
                    return Err("双通道风扇未确认");
                }
                let mut table = [0; 96];
                for (p, row) in points.iter().zip(table.chunks_exact_mut(48)) {
                    curve(&commands::curve(*p), row)?;
                }
                Some(table)
            } else {
                None
            };
            Ok((next, table))
        };
        let (mut next, table) = match prepare() {
            Ok(v) => v,
            Err(reason) => {
                self.io.discard_tuning();
                return reject(r, reason);
            }
        };
        // A fresh foreground read can make the previous owner accessible
        // again. Consume the grant even on refusal, but keep local editing.
        if self.io.owns_clocks() && self.io.restore_clocks(false).is_err() {
            self.io.discard_tuning();
            self.editor = proof;
            return reject(r, "频偏恢复未确认");
        }
        let cpu = Cpu {
            pl: [*pl1, *pl2, *pl4].map(u16::from),
            temperature: if let CpuThermal::Target(n) = thermal {
                Some(*n)
            } else {
                None
            },
            smooth: *ramp_smooth,
            step_ms: *ramp_ms,
        };
        let mut facts = CpuFansFacts::requested(&r.command).ok_or("wrong command")?;
        let mut done = Settlement::new(Outcome::ReadbackConfirmed);
        match self.io.apply_cpu_fans(
            cpu,
            table.as_ref(),
            s.tuning_access().fans == FanTopology::Dual,
            thermal.clone(),
            *gpu_power,
            *offsets,
        ) {
            Err(TuningFailure::Rejected(why)) => return reject(r, why),
            Err(TuningFailure::ClockBlocked(why)) => {
                self.editor = proof;
                return reject(r, why);
            }
            Err(TuningFailure::Unknown {
                cooling_confirmed,
                stage,
            }) => {
                facts.failed_stage = Some(stage);
                facts.recovery = if cooling_confirmed { 1 } else { 2 };
                done.outcome = Outcome::Unknown;
                done.message = Some(if cooling_confirmed {
                    "写入状态未知，强冷已确认"
                } else {
                    "写入状态未知，强冷未确认，请立即检查散热"
                });
            }
            Ok(clocks) => {
                clocks.project(&mut next);
                facts.clocks = clocks;
                self.last_custom = if clocks.incomplete() {
                    None
                } else {
                    crate::storage::CustomRestore::confirmed(&r.command, &next, None)
                };
                if !clocks.incomplete() && self.io.save(&r.command, &next) != Save::Saved {
                    done.message = Some("已应用，但开机恢复记录未保存");
                }
            }
        }
        facts.attempted = true;
        done.tuning = Some(facts);
        let confirmed = done.outcome == Outcome::ReadbackConfirmed;
        done.finish(r, confirmed.then_some(next))
    }

    pub(super) fn tune(
        &mut self,
        p: &CustomProfileConfig,
        access: TuningAccess,
        link: bool,
    ) -> Checked<Option<&'static str>> {
        let cpu = Cpu {
            pl: [p.cpu_pl1_watts, p.cpu_pl2_watts, p.cpu_pl4_watts],
            temperature: p.cpu_temp_target_enabled.then_some(p.cpu_temp_target),
            smooth: p.fan_ramp_rate,
            step_ms: p.fan_ramp_speed_ms,
        };
        let bounds = self.limits.ceilings.ok_or("power bounds unavailable")?;
        if self.limits.turbo.is_none()
            || cpu
                .pl
                .iter()
                .zip(bounds)
                .any(|(v, max)| i32::from(*v) > max)
        {
            return Err("power out of bounds");
        }
        let gpu = if access.discrete {
            let (max, boost) = self.limits.tgp.ok_or("TGP unavailable")?;
            if u16::from(p.gpu_ctgp_watts) > max
                || (p.gpu_db_enabled && u16::from(p.gpu_db_watts) > boost)
            {
                return Err("TGP out of bounds");
            }
            Some(Gpu {
                base: p.gpu_ctgp_watts,
                boost: p.gpu_db_enabled.then_some(p.gpu_db_watts),
                turbo: p.gpu_super_perf,
                core: p.gpu_core_offset_mhz,
                memory: p.gpu_mem_offset_mhz,
            })
        } else {
            None
        };
        let dual = access.fans == FanTopology::Dual;
        let mut table = self.io.factory_table().ok_or("factory table unavailable")?;
        if p.fan_curve_enabled {
            curve(&p.cpu_fan_curve, &mut table[..48])?;
            if dual {
                curve(&p.gpu_fan_curve, &mut table[48..])?;
            }
        }
        if self.candidate {
            return self.io.control(
                3,
                Some(crate::control::Tune {
                    cpu,
                    gpu,
                    fans: &table,
                    dual,
                }),
                link,
            );
        }
        self.io.prepare(cpu, gpu, &table, dual)?;
        if self.io.cpu(cpu)? != cpu {
            return Err("partial tuning: CPU mismatch");
        }
        if let Some(g) = gpu {
            if self.io.gpu(g)? != g {
                return Err("partial tuning: GPU mismatch");
            }
        }
        if self.io.fans(&table, dual)? != table {
            return Err("partial tuning: fan table mismatch");
        }
        if !self.io.mode(HardwarePowerMode::Custom)
            || self.io.read_mode() != Some(HardwarePowerMode::Custom)
        {
            return Err("partial tuning: mode unconfirmed");
        }
        self.io.verify(cpu, gpu, &table)?;
        Ok(None)
    }
}

// Matches resident/tuning.rs tuning_fans. Each channel comprises sixteen
// rising temperatures, sixteen falling temperatures and sixteen half-% duties.
pub(crate) fn curve(
    points: &[openrevo_core::system::config::FanCurvePoint],
    out: &mut [u8],
) -> Checked<()> {
    if points.len() != 8
        || out.len() != 48
        || points
            .windows(2)
            .any(|p| p[0].temp >= p[1].temp || p[0].duty > p[1].duty)
        || points[7].duty != 100
    {
        return Err("invalid fan curve");
    }
    out.fill(0);
    for i in 1..16 {
        let t = 25 + 5 * i as u8;
        out[i] = t;
        out[i + 16] = t - if t <= 55 { 8 } else { 5 };
        let n = points.partition_point(|v| v.temp < t);
        out[i + 32] = if n == 0 {
            2 * points[0].duty
        } else if n == 8 {
            2 * points[7].duty
        } else {
            let (a, b) = (&points[n - 1], &points[n]);
            (2.0 * (f64::from(a.duty)
                + f64::from(b.duty - a.duty) * f64::from(t - a.temp) / f64::from(b.temp - a.temp)))
            .round() as u8
        };
    }
    Ok(())
}
