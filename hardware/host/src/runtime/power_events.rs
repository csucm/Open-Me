use super::*;

impl<B: Backend, S: System> Runtime<B, S> {
    pub(crate) fn topology_changed(&mut self) -> PanelResult {
        if self.sleeping {
            return Ok(());
        }
        self.display_power(None)
    }
    pub(super) fn protect_unplug(&mut self) {
        if self.released() {
            return;
        }
        // A supply transition invalidates the one-shot tuning editor. The
        // backend owns the single hardware queue and enters its DC-safe
        // restoring path directly. No panel RequestId or Receipt is forged.
        if !self.current().is_ok_and(|s| matches!(s.mode, 2 | 3))
            && !self.core.as_ref().is_some_and(|c| c.tuning_uncertain())
        {
            if let Some(core) = self.core.as_mut() {
                core.invalidate_tuning();
            }
            return;
        }
        let result = self.core().and_then(|core| core.unplug_protect());
        self.record(
            Op::Mode,
            if matches!(result, Ok(true)) {
                Status::Ok
            } else {
                Status::Unknown
            },
        );
        if matches!(result, Ok(true)) {
            if let Ok(s) = self.current().cloned() {
                self.sys.event(Event::Tray(s.revision));
                if self.phase == Phase::Panel && self.emit(Wire::Snapshot(s)).is_err() {
                    eprintln!("拔电退均衡快照发送失败");
                    self.record(Op::Mode, Status::Unknown);
                }
            }
        } else {
            eprintln!("拔电退均衡未确认");
        }
    }
    pub(crate) fn display_power(&mut self, event: Option<PowerEvent>) -> PanelResult {
        self.display_power_at(event, None)
    }
    pub(crate) fn display_power_at(
        &mut self,
        event: Option<PowerEvent>,
        posted: Option<u32>,
    ) -> PanelResult {
        // The pump synchronizes the generation before dispatch. Do not adopt
        // a newer, cancelled generation halfway through handling an old edge.
        if self.writes_frozen() {
            if matches!(event, Some(PowerEvent::Unplug))
                && !self.released()
                && !self.stopping
                && (!self.current()?.options.battery_performance || self.core()?.tuning_uncertain())
            {
                self.protect_unplug();
                self.restore_clocks(false);
            }
            self.record(Op::power(event), Status::Skipped);
            return Ok(());
        }
        if self.released() {
            self.clear_control_queue();
            match event {
                Some(PowerEvent::Sleep) => self.sleeping = true,
                Some(PowerEvent::Resume) => self.sleeping = false,
                _ => (),
            }
            self.record(Op::power(event), Status::ReadOnly);
            return Ok(());
        }
        if self.current()?.declarative && self.current()?.panel_route.is_none() {
            self.begin_power(event)?;
            if !self.sleeping
                && matches!(event, Some(PowerEvent::Unplug))
                && !self.current()?.options.battery_performance
            {
                self.protect_unplug();
            }
            self.record(Op::power(event), Status::Ok);
            return Ok(());
        }
        // Suspend and hibernate share the same Windows power broadcasts.
        // Capture before releasing offsets. An unpaired or second resume has
        // no authority to write or invalidate a completed restore.
        let native = !self.current()?.declarative;
        let resumed = self.sleeping && matches!(event, Some(PowerEvent::Resume));
        let first_sleep = native && matches!(event, Some(PowerEvent::Sleep)) && !self.sleeping;
        if first_sleep {
            self.last_office = Some((false, false));
            self.wake_due = None;
            let s = self.current()?;
            self.sleep_mode = (s.switching.status.confirmed()
                && s.fans != FanTopology::Unknown
                && !s.mode_pending
                && self
                    .core
                    .as_ref()
                    .is_some_and(|core| !core.tuning_uncertain()))
            .then_some((s.mode, s.custom.applied.as_ref() == Some(s.book.current())));
        } else if matches!(event, Some(PowerEvent::Resume))
            && self.sleeping
            && self.sleep_mode.is_some()
        {
            self.wake_due = Some(std::time::Instant::now() + std::time::Duration::from_secs(1));
        }
        let restricted = matches!(event, Some(PowerEvent::Unplug))
            && (!self.current()?.options.battery_performance || self.core()?.tuning_uncertain());
        if restricted {
            self.protect_unplug();
            // A successful immediate DC protection supersedes high mode.
            // Still recheck Balanced after a later firmware reset.
            if self.sleep_mode.is_some() && self.current()?.mode == 1 {
                self.sleep_mode = Some((1, false));
            }
        } else if matches!(
            event,
            Some(PowerEvent::Plug | PowerEvent::Unplug | PowerEvent::Sleep | PowerEvent::Resume)
        ) {
            if let Some(core) = self.core.as_mut() {
                core.invalidate_tuning();
            }
        }
        if native && (restricted || matches!(event, Some(PowerEvent::Sleep))) {
            let released = self.restore_clocks(false);
            if first_sleep
                && self.current()?.mode != 0
                && self.current()?.power.supply[3].enabled == Some(true)
            {
                // Never enqueue a late switch. A suspend message can still
                // be in the tray queue when the computer has already resumed.
                let ready = !self.mode_changes_blocked()
                    && released
                    && self.sleep_mode.is_some()
                    && self.rates_ready()
                    && posted
                        .is_none_or(|t| crate::platform::gpu::tick_ms().wrapping_sub(t) < 1000);
                let attempted =
                    ready && (!self.idle() || self.prepare_idle().is_ok()) && !self.writes_frozen();
                let confirmed = attempted && self.core()?.sleep_office().is_ok();
                self.last_office = Some((attempted, confirmed));
                self.record(
                    Op::SleepOffice,
                    if confirmed {
                        Status::Confirmed
                    } else {
                        Status::Unknown
                    },
                );
            }
        }
        // The temporary office transition uses the awake admission checks.
        // Commit the power edge afterwards, independently of the UI lease.
        self.begin_power(event)?;
        // Settle the interrupted LCD/GPU request on its reserved revision.
        // A failed delivery stops further sends, never resident invalidation.
        let mut result = self.handle_power(event);
        if native
            && !self.writes_frozen()
            && (first_sleep || (resumed && self.wake_due.is_none()))
            && self.core()?.refresh_turbo(resumed)?
            && result.is_ok()
            && self.phase == Phase::Panel
        {
            result = self.emit(Wire::Snapshot(self.current()?.clone()));
        }
        if native
            && (restricted || matches!(event, Some(PowerEvent::Sleep)))
            && self.core()?.forget_clocks()?
            && result.is_ok()
            && self.phase == Phase::Panel
        {
            result = self.emit(Wire::Snapshot(self.current()?.clone()));
        }
        if matches!(event, None | Some(PowerEvent::Sleep | PowerEvent::Resume))
            && self.core()?.invalidate_color()?
        {
            self.record(Op::Color, Status::Unknown);
            if result.is_ok() && self.phase == Phase::Panel {
                result = self.emit(Wire::Snapshot(self.current()?.clone()));
            }
        }
        let status = match &result {
            Ok(()) => Status::Ok,
            Err(PanelError::Peer(_)) => Status::PeerDisconnect,
            Err(PanelError::Fatal(_)) => Status::Fatal,
        };
        self.record(Op::power(event), status);
        result
    }
    fn begin_power(&mut self, event: Option<PowerEvent>) -> Checked<()> {
        self.telemetry = Default::default();
        match event {
            Some(PowerEvent::Unplug) => self.charge_plug_seen = false,
            Some(PowerEvent::Plug) if !self.sleeping && !self.charge_plug_seen => {
                // Windows can repeat a power-status notification without a
                // supply transition. Consume at most one deferred sync per plug.
                self.charge_plug_seen = true;
                let s = self.current()?;
                if self.display.is_some()
                    && matches!(s.percent, Some(60 | 80))
                    && s.charge.writable()
                    && s.charge.override_owned == openme_protocol::Signal::Off
                    && s.charge.gate_active == openme_protocol::Signal::Off
                    && matches!(
                        s.charge.phase,
                        ChargePhase::Unknown | ChargePhase::RolledBack
                    )
                    && self.core()?.charge_deadline().is_none()
                {
                    self.schedule_charge_sync();
                }
            }
            Some(PowerEvent::Sleep) => {
                self.charge_plug_seen = false;
                self.sleeping = true;
                self.power_stable_at = None;
                self.core()?.cancel_charge_effect();
            }
            Some(PowerEvent::Resume) => {
                self.sleeping = false;
                self.core()?.cancel_charge_effect();
                if self.display.is_some() {
                    self.schedule_charge_sync();
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn handle_power(&mut self, event: Option<PowerEvent>) -> PanelResult {
        // Resume always rechecks the current supply and topology.
        if self.sleeping && !matches!(event, Some(PowerEvent::Sleep)) {
            return Ok(());
        }
        if let Some(slot) = self.display.clone() {
            self.schedule_policy(
                std::time::Instant::now(),
                matches!(event, Some(PowerEvent::Plug | PowerEvent::Unplug)),
            );
            self.reread_level = true;
            // finish_display consumes pending_gpu, even on cancellation.
            let active_gpu =
                self.pending_gpu || self.gpu.as_ref().is_some_and(|g| g.borrow().staging());
            let changed = matches!(event, None | Some(PowerEvent::Sleep | PowerEvent::Resume));
            // Invalidate before settling unrelated LCD work, even if its reply fails.
            if changed && !active_gpu {
                if let Some(gpu) = &self.gpu {
                    gpu.borrow_mut().mark_stale();
                }
            }
            if self.pending_gpu {
                self.gpu
                    .as_ref()
                    .ok_or("missing GPU slot")?
                    .borrow_mut()
                    .cancel();
                slot.borrow_mut().invalidate();
            } else if self.pending_write.is_some() {
                slot.borrow_mut().interrupt();
            } else {
                slot.borrow_mut().invalidate();
            }
            if self.sleeping && self.core()?.interrupt_trial(std::time::Instant::now())? {
                self.after_rate();
            }
            if self.pending_write.is_some() {
                self.finish_display()?;
            }
            if changed && active_gpu {
                self.withdraw_gpu()?;
            } else if changed {
                let panel =
                    self.current()?.switching.status == openme_protocol::GpuStatus::PanelOnly;
                if panel && self.core()?.revoke_gpu_grant()? {
                    self.sys.event(Event::Tray(self.current()?.revision));
                    if self.phase == Phase::Panel {
                        self.emit(Wire::Snapshot(self.current()?.clone()))?;
                    }
                }
                if let Some(gpu) = &self.gpu {
                    gpu.borrow_mut()
                        .defer_panel(self.current()?.switching.epoch);
                }
            }
            return self.poll_display();
        }
        if self.sleeping && self.core()?.interrupt_trial(std::time::Instant::now())? {
            self.after_rate();
        }
        self.refresh_display()
    }
}
