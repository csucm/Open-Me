//! In-memory backend shared by the standalone preview and the isolated resident.
use super::*;
pub struct SimBackend {
    // A scripted next readback is consumed only by a simulated hot transition.
    gpu_observation: Option<(Option<usize>, Option<usize>)>,
    updates: updates::Updates,
    pub(super) config: Option<settings::Binding>,
    power: power::PowerStore,
    pub(super) saved: std::collections::BTreeMap<String, Tuning>,
    last_rgb_level: i32,
}
impl Core<SimBackend> {
    pub fn visible(&mut self) {
        if self.snapshot.options.automatic {
            self.backend.updates.visible(Instant::now());
        }
    }
    pub fn connect(
        profile: usize,
        target: Target,
        namespace: &isolation::Namespace,
    ) -> Checked<Client<Self>> {
        let (mutex, pipe, root) = namespace.names();
        if !namespace.allows(mutex, pipe, root) {
            return Err("isolation failed");
        }
        let lease = OperationLease {
            generation: SessionGeneration(1),
            serial: 1,
        };
        let host = Self::isolated(profile, lease)?;
        let bytes = host.attached(target, WakeSequence(1))?;
        let session = Session::attach(&bytes, lease, SessionGeneration(0))?;
        Ok(Client::new(session, host))
    }
    pub fn isolated(profile: usize, lease: OperationLease) -> Checked<Self> {
        Self::with_layout(profile, lease, LayoutExample::Default)
    }
    // Initial RGB fixture only. A later mode selection still changes only
    // the requested target, and F8 still loads the next normal profile.
    pub fn sleeping_discrete(lease: OperationLease) -> Checked<Self> {
        let mut host = Self::isolated(0, lease)?;
        host.snapshot.prefs.running_gpu = 0;
        host.snapshot.gpu = 0;
        Ok(host)
    }
    #[cfg(test)]
    pub(super) fn observe_next_gpu(&mut self, running: Option<usize>, mode: Option<usize>) {
        self.backend.gpu_observation = Some((running, mode));
    }
    pub fn hot_switch(lease: OperationLease, all: bool) -> Checked<Self> {
        let mut host = Self::isolated(0, lease)?;
        host.snapshot.switching.paths = if all {
            GpuSwitch::ALL
        } else {
            GpuSwitch::HYBRID
        };
        Ok(host)
    }
    pub fn with_layout(
        profile: usize,
        lease: OperationLease,
        example: LayoutExample,
    ) -> Checked<Self> {
        if profile > 2 || lease.generation.0 == 0 || lease.serial == 0 {
            return Err("invalid isolated host");
        }
        let power = power::PowerStore::default();
        let snapshot = Snapshot {
            startup_access: Default::default(),
            startup_clock_warning: false,
            switching: GpuSwitch::simulated(profile),
            custom: Default::default(),
            hardware: Snapshot::initial_hardware(),
            declarative: false,
            panel_route: None,
            panel_read: Default::default(),
            windows_camera: Default::default(),
            panel_mux: Default::default(),
            native_modes: Snapshot::initial_hardware() == openme_protocol::HardwareControl::Active,
            custom_slot: Snapshot::initial_hardware() == openme_protocol::HardwareControl::Active,
            mode_pending: false,
            linked_fans_only: false,
            turbo_submode: Default::default(),
            custom_targets: Default::default(),
            power: power.read(profile),
            options: Default::default(),
            maintenance: None,
            mini: project_layout(example.bytes()),
            lighting: LightingCapabilities::simulated(profile),
            fans: FanTopology::Dual,
            book: TuneBook::for_profile(profile),
            icc_status: Default::default(),
            color_status: Default::default(),
            profile,
            revision: Revision(1),
            mode: 1,
            prefs: Preferences {
                running_gpu: if profile == 2 { 0 } else { 1 },
                ..Default::default()
            },
            gpu: if profile == 2 { 0 } else { 1 },
            brightness: 60,
            light: 3,
            rainbow: false,
            color: 0,
            percent: Some(80),
            charge: openme_protocol::ChargeState::for_route(
                openme_protocol::ChargeRoute::Confirmed,
            ),
            refresh: 165,
            rates: vec![60, 165],
            display: PANEL.into(),
            trial: None,
            last_trial: None,
            low: false,
            toggle_caps: [true; 9],
            toggles: [true, false, false, true, true, true, false, false, false],
            name: "日常办公".into(),
            named_mode: 3,
            tiles: TileOrder::default(),
            plugins: Default::default(),
            active_theme: None,
        };
        let backend = SimBackend {
            gpu_observation: None,
            config: None,
            updates: Default::default(),
            power,
            saved: snapshot
                .book
                .items
                .iter()
                .map(|p| (p.id.clone(), p.factory().unwrap()))
                .collect(),
            last_rgb_level: snapshot.light,
        };
        Self::new(lease, snapshot, backend)
    }
}
impl Backend for SimBackend {
    fn update_view(&mut self) -> Checked<Option<UpdateView>> {
        Ok(Some(self.updates.view(Instant::now())))
    }
    fn execute(&mut self, request: Request, snapshot: &mut Snapshot) -> Checked<Receipt> {
        if let Command::Power(op) = &request.command {
            let mut next = snapshot.clone();
            let mut store = self.power.clone();
            let admitted = request.revision == next.revision && op.allowed(&next.power);
            let accepted = admitted && store.execute(op, next.profile);
            next.power = store.read(next.profile);
            if admitted || snapshot.power != next.power {
                next.revision =
                    Revision(next.revision.0.checked_add(1).ok_or("revision exhausted")?);
            }
            if !next.valid() {
                return Err("invalid power result");
            }
            let reply = Receipt {
                tuning: None,
                icc_catalog: None,
                request_id: request.request_id,
                outcome: if accepted {
                    Outcome::ReadbackConfirmed
                } else {
                    Outcome::Rejected
                },
                trial: None,
                message: (!accepted).then(|| "电源操作未全部完成，已回读当前状态".into()),
                snapshot: Some(next.clone()),
                result_facts: None,
            };
            self.power = store;
            *snapshot = next;
            return Ok(reply);
        }
        if request.revision != snapshot.revision {
            return Err("stale request");
        }
        if matches!(request.command, Command::Mode(3))
            && (!snapshot.book.valid()
                || self.saved.get(&snapshot.book.active) != Some(&snapshot.book.saved))
        {
            return Err("missing saved tuning");
        }
        let mut next = request.command.apply(snapshot)?;
        let catalog = matches!(request.command, Command::ReadIcc).then(|| simulated_icc(&mut next));
        if let Command::Update(op) = &request.command {
            if !self.updates.apply(*op, Instant::now()) {
                return Ok(Receipt {
                    tuning: None,
                    icc_catalog: None,
                    request_id: request.request_id,
                    outcome: Outcome::Rejected,
                    trial: None,
                    message: Some("更新阶段已改变".into()),
                    snapshot: None,
                    result_facts: None,
                });
            }
        }
        if matches!(
            request.command,
            Command::Manage {
                edit: TuneEdit::Select(_) | TuneEdit::Delete,
                ..
            }
        ) && !next.book.items.is_empty()
        {
            next.book.saved = *self
                .saved
                .get(&next.book.active)
                .ok_or("unknown saved profile")?;
        }
        // Match MiniSession.LastKeyboardLevel without adding a device field to the wire.
        if snapshot.light == 0
            && matches!(
                request.command,
                Command::Color(_)
                    | Command::Swatch(_)
                    | Command::CustomRgb(_)
                    | Command::Lighting(Effect::Static | Effect::Rainbow)
            )
        {
            next.light = self.last_rgb_level;
        }
        let mut remembered = self.last_rgb_level;
        if matches!(
            request.command,
            Command::MockProfile(_) | Command::MockLighting(_)
        ) {
            if matches!(request.command, Command::MockLighting(_)) {
                remembered = next.light.max(1);
            }
            next.power = self.power.read(next.profile);
        }
        if !next.valid() {
            return Err("invalid simulation result");
        }
        let mut facts = simulated_facts(&request.command);
        if let Command::Gpu {
            running, target, ..
        } = request.command
        {
            let f = facts.as_mut().ok_or("missing GPU result")?;
            let mut failure = None;
            if snapshot.switching.hot(running, target) {
                let (observed, mode) = self
                    .gpu_observation
                    .take()
                    .unwrap_or((Some(target), Some(next.mode)));
                if observed != Some(target) {
                    failure = Some(GpuStatus::Unconfirmed);
                } else if next.switching.status == GpuStatus::Balanced && mode != Some(1) {
                    failure = Some(GpuStatus::BalanceFailed);
                } else {
                    f.gpu_readback = Some(2);
                }
            }
            if let Some(status) = failure {
                let failed = snapshot.failed_gpu(&request.command, status)?;
                f.device = 6;
                f.gpu_readback = (status == GpuStatus::BalanceFailed).then_some(2);
                f.error = Some("回读未确认，已停止采样".into());
                *snapshot = failed.clone();
                return Ok(Receipt {
                    tuning: None,
                    icc_catalog: None,
                    request_id: request.request_id,
                    outcome: Outcome::Unknown,
                    trial: None,
                    snapshot: Some(failed),
                    message: f.error.clone(),
                    result_facts: facts,
                });
            }
        }
        if let Some(binding) = &mut self.config {
            if let Some(candidate) = binding.stage(&request.command, &next, &self.saved) {
                let result = binding.commit(candidate);
                if matches!(request.command, Command::Gpu { .. }) {
                    let f = facts.as_mut().ok_or("missing GPU facts")?;
                    f.persistence = Persistence {
                        state: if result.is_ok() { 3 } else { 4 },
                        target: Some(2),
                        write_attempted: result.err().map(|e| e == SaveError::Write),
                    };
                    if result.is_err() {
                        binding.balance_after_failure();
                        f.warning = Some("已切换回均衡，配置保存失败".into());
                    }
                } else if let Command::Battery(_) = request.command {
                    // The simulator already confirmed the limit. Keep that independent
                    // fact even if its preference could not be saved.
                    let f = facts.as_mut().ok_or("missing battery result")?;
                    f.persistence = Persistence {
                        state: if result.is_ok() { 3 } else { 4 },
                        target: Some(1),
                        write_attempted: result.err().map(|e| e == SaveError::Write),
                    };
                    if result.is_err() {
                        f.warning = Some("模拟限充已回读，偏好保存失败".into());
                    }
                } else if result.is_err() {
                    // Withdrawal must take effect even when the disk is read-only.
                    let removed =
                        matches!(request.command,Command::Plugin(edit) if edit.withdraws());
                    if removed {
                        binding.withdraw(&next);
                        *snapshot = next.clone();
                    }
                    return Ok(Receipt {
                        tuning: None,
                        icc_catalog: None,
                        request_id: request.request_id,
                        outcome: Outcome::ConfigurationSaveFailed,
                        trial: None,
                        snapshot: removed.then_some(next),
                        result_facts: None,
                        message: Some(
                            if removed {
                                "已撤销运行权限，但保存失败，重启后须重新检查"
                            } else {
                                "配置保存失败，已保留原设置"
                            }
                            .into(),
                        ),
                    });
                }
            }
        }
        if !snapshot.options.automatic && next.options.automatic {
            self.updates
                .apply(UpdateOp::Check(Scenario::Gitee), Instant::now());
        }
        let reply = Receipt {
            tuning: matches!(
                request.command,
                Command::ReadTuning | Command::ReadTuningAuto
            )
            .then(|| {
                openme_protocol::TuningBaseline::simulated(request.request_id.0, next.book.turbo)
            }),
            icc_catalog: catalog,
            request_id: request.request_id,
            outcome: match &request.command {
                Command::Plugin(_)
                | Command::SetIgpuUnlock(_)
                | Command::Preference(_)
                | Command::Layout(_)
                | Command::SaveMini { .. }
                | Command::Manage { .. }
                | Command::Rename(_) => Outcome::ConfigurationSaved,
                Command::Toggle(_) => Outcome::Applied,
                _ => Outcome::ReadbackConfirmed,
            },
            trial: None,
            message: facts.as_ref().and_then(|v| v.message()).map(str::to_owned),
            snapshot: Some(next.clone()),
            result_facts: facts,
        };
        if let Command::Manage { active, edit } = &request.command {
            if matches!(edit, TuneEdit::Delete) {
                self.saved.remove(active);
            }
            if matches!(edit, TuneEdit::RestoreDefaults) {
                for item in &next.book.items {
                    if let Some(t) = next.book.default_for(item) {
                        self.saved.entry(item.id.clone()).or_insert(t);
                    }
                }
            }
        }
        if matches!(
            request.command,
            Command::Manage { .. } | Command::ApplyTuning(_)
        ) && !next.book.items.is_empty()
        {
            self.saved.insert(next.book.active.clone(), next.book.saved);
        }
        self.last_rgb_level = remembered;
        if next.lighting().rgb() && next.light > 0 {
            self.last_rgb_level = next.light;
        }
        *snapshot = next;
        Ok(reply)
    }
}
pub(super) fn simulated_facts(cmd: &Command) -> Option<ResultFacts> {
    if !cmd.representative() {
        return None;
    }
    // Confirmed by the simulated state only. No filesystem persistence claimed.
    Some(ResultFacts {
        settlement: 1,
        device: 4,
        persistence: Persistence {
            state: 1,
            target: None,
            write_attempted: None,
        },
        readback_observed: None,
        gpu_readback: matches!(cmd, Command::Gpu { .. } | Command::ReadGpu).then_some(1),
        error: None,
        warning: None,
        tuning: None,
    })
}
