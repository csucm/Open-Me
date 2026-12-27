use openme_ui_core::now;
use openme_ui_core::{graphics::Graphics, view::State};
use serde_json::json;
use std::{
    env,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::PathBuf,
};
use windows::Win32::System::Performance::QueryPerformanceFrequency;

#[derive(Default)]
pub struct Probe {
    pub tag: Option<String>,
    pub unknown: Option<u64>,
    pub full: bool,
    pub out: Option<PathBuf>,
    pub cycles: u32,
    pub idle: Option<u32>,
    pub exit_ready: bool,
    pub hz: i64,
    pub main: i64,
    pub ready: i64,
    pub first: i64,
    pub flush: Option<i64>,
    pub interactive: i64,
    pub completed: u32,
    pub reversals: u32,
    pub duplicate: u32,
    pub dpi_seen: Vec<u32>,
    pub rename_commits: u32,
    pub rename_cancels: u32,
    pub resize_count: u64,
    pub sync_resize_draws: u64,
    pub paint_draws: u64,
    pub profile: u8,
    pub idle_start: Option<(i64, u64, u64)>,
    pub idle_result: Option<(i64, u64, u64)>,
}

impl Probe {
    pub fn parse(main: i64) -> Result<Self, String> {
        let mut p = Self {
            main,
            ..Default::default()
        };
        unsafe { QueryPerformanceFrequency(&mut p.hz).map_err(|e| e.to_string())? };
        for arg in env::args().skip(1) {
            match arg.split_once('=').unwrap_or((&arg, "")) {
                ("--profile", "rgb") => p.profile = 0,
                ("--profile", "white") => p.profile = 1,
                ("--profile", "integrated") => p.profile = 2,
                ("--start", "full") => p.full = true,
                ("--start", "mini") => p.full = false,
                ("--auto-exit-after-ready", "") => p.exit_ready = true,
                ("--telemetry-out", path) if !path.is_empty() => p.out = Some(PathBuf::from(path)),
                ("--auto-cycle", n) => {
                    p.cycles = n
                        .parse()
                        .ok()
                        .filter(|v| (1..=10000).contains(v))
                        .ok_or("循环次数须为 1–10000")?
                }
                ("--idle-ms", n) => {
                    p.idle = Some(
                        n.parse()
                            .ok()
                            .filter(|v| (1..=3600000).contains(v))
                            .ok_or("静置时长须为 1–3600000 ms")?,
                    )
                }
                ("--pipe" | "--tag" | "--gen" | "--lease" | "--parent" | "--birth", _) => (),
                _ => return Err(format!("无效参数 {arg}")),
            }
        }
        if p.exit_ready && (p.cycles > 0 || p.idle.is_some()) {
            return Err("自动就绪退出与循环/静置参数互斥".into());
        }
        if let Some(path) = &p.out {
            if path.exists() {
                return Err("观测文件已存在，请选择新文件名".into());
            }
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(std::path::Path::new("."));
            let root = openme_protocol::isolation::root().map_err(|e| e.to_string())?;
            if !parent.canonicalize().is_ok_and(|dir| dir == root)
                || path.extension().is_none_or(|s| s != "json")
            {
                return Err("观测输出须为 OpenMe/build-out中的新 .json 文件".into());
            }
        }
        Ok(p)
    }

    pub fn manual(&self) -> bool {
        self.out.is_none() && !self.exit_ready && self.cycles == 0 && self.idle.is_none()
    }

    pub fn save(
        &self,
        g: &Graphics,
        s: &State,
        mica: bool,
        reason: &str,
        session: &openme_protocol::Session,
    ) -> io::Result<()> {
        if self.out.is_none() && !self.manual() {
            return Ok(());
        }
        let ms =
            |tick: i64| ((tick - self.main) as f64 * 1_000_000. / self.hz as f64).round() / 1000.;
        let mut data = json!({
            "schema":1, "pid":std::process::id(), "start":if self.full {"full"} else {"mini"},
            "qpc_frequency":self.hz,"T2_main":self.main,"T3_gfx_ready":self.ready,
            "T4_first_commit":(g.commits>0).then_some(self.first),
            "T4_first_draw_end":self.first,"T4b_post_dwm_flush":self.flush,
            "T5_first_interactive":self.interactive, "T4_visible":null,"T5_input_confirmed":null,
            "adapter_luid":g.info.luid,"device_luid":g.info.actual,"adapter_desc":g.info.name,
            "vendor_id":g.info.luid.as_ref().map(|_|g.info.vendor),
            "device_id":g.info.luid.as_ref().map(|_|g.info.device),"backend":g.backend(),
            "fallback_reason":g.info.fallback, "present_count":g.presents, "commit_count":g.commits,
            "cpu_frames":g.cpu_frames, "reversal_count":self.reversals,
            "duplicate_active_events":self.duplicate, "cycles_requested":self.cycles,
            "cycles_completed":self.completed, "final_slider_value":s.value,"final_toggle":s.toggles[7],
            "idle_elapsed_qpc":self.idle_result.map(|x|x.0), "idle_present_delta":self.idle_result.map(|x|x.1),
            "idle_commit_delta":self.idle_result.map(|x|x.2), "exit_reason":reason,"T_exit_requested":now()
        });
        data["t3_gfx_ready_ms"] = json!(ms(self.ready));
        data["t4_first_draw_ms"] = json!(ms(self.first));
        data["t4b_dwm_flush_ms"] = json!(self.flush.map(ms));
        data["t5_interactive_ms"] = json!(ms(self.interactive));
        data["mica_enabled"] = json!(mica);
        data["dpi_seen"] = json!(self.dpi_seen);
        data["rename_commits"] = json!(self.rename_commits);
        data["rename_cancels"] = json!(self.rename_cancels);
        data["adapter_topology"] = json!(if g.is_gpu() {
            g.info.topology.unwrap_or("unknown")
        } else {
            "cpu_fallback"
        });
        data["dark_mode"] = json!(s.dark);
        data["resize_count"] = json!(self.resize_count);
        data["sync_resize_draws"] = json!(self.sync_resize_draws);
        data["paint_draws"] = json!(self.paint_draws);
        data["mock_profile"] = json!(s.capability());
        data["schema"] = json!(2);
        data["device_rebuild_attempts"] = json!(g.rebuilds);
        data["device_rebuild_successes"] = json!(g.recovered);
        data["last_device_loss"] = json!(g.last_loss);
        data["profile"] = json!(openme_protocol::PROFILE);
        data["transport"] = json!(if self.tag.is_some() {
            "isolated-named-pipe"
        } else {
            "isolated-memory"
        });
        data["session_generation"] = json!(session.lease().generation);
        data["wake_sequence"] = json!(session.sequence());
        data["unknown_request_id"] = json!(self.unknown);
        data["tag"] = json!(self.tag);
        data["last_request_id"] = json!(session.last().0);
        data["revision"] = json!(session.snapshot().revision.0);
        data["session_phase"] = json!(format!("{:?}", session.phase()));
        let live = &g.live;
        let (layouts, grids) = openme_ui_core::view::layout_counts();
        data["telemetry"] = json!({
            "layout_calls":layouts,"grid_calls":grids,
            "sample_layouts":live.layouts,"sample_grids":live.grids,
            "dynamic_frames":live.frames,
            "unchanged_frames":live.unchanged_frames,"duplicate_drops":live.duplicate_drops,
            "gap_slots":live.gap_slots,
            "modal_timers":live.modal_timers,"modal_due_checks":live.modal_due_checks,
            "modal_accepted":live.modal_accepted,"modal_conflicts":live.modal_conflicts,
            "modal_gap_slots":live.modal_gap_slots,"modal_paint_deferred":live.modal_paint_deferred,
            "unchanged_or_duplicate":live.unchanged_frames.saturating_add(live.duplicate_drops),
            "stale_drops":live.stale,"merged_with_motion":live.coalesced,
            "damage_rects":live.rects,"damage_pixels":live.pixels,
            "cached_full_draws":live.full,"cpu_full":live.cpu_full,"baseline_or_extent_full":live.baseline_full,
            "partial_failed":live.error_full,"last_fallback":live.last_fallback,
            "simulated_case":live.injected,"injected_late_rejected":live.rejected_injection
        });
        data["tiles"] = json!(s.tiles);
        data["final_name"] = json!(s.name);
        if let Some(path) = &self.out {
            let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
            file.write_all(&serde_json::to_vec_pretty(&data)?)?;
            return file.sync_all();
        }
        // A manual summary is best-effort. Never truncate the previous good run.
        if !cfg!(feature = "candidate") {
            let _ = save_manual(&data, self.tag.as_deref());
        }
        Ok(())
    }
}

fn save_manual(data: &serde_json::Value, tag: Option<&str>) -> io::Result<()> {
    let dir = match tag {
        Some(tag) => openme_protocol::isolation::Namespace::paired(tag)?
            .names()
            .2
            .to_owned(),
        None => openme_protocol::isolation::root()?,
    };
    if dir.canonicalize()? != dir {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let temp = dir.join(format!(".manual-{}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let written = serde_json::to_writer(&mut file, data)
        .map_err(io::Error::from)
        .and_then(|_| file.sync_all());
    drop(file);
    let result = written.and_then(|_| fs::rename(&temp, dir.join("last-manual-run.json")));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}
