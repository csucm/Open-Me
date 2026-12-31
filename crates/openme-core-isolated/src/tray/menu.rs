use super::*;
const GPU_NAMES: [&str; 3] = ["核显", "混合", "独显直连"];
fn gpu_items(caps: openme_protocol::GpuSwitch) -> impl Iterator<Item = (usize, &'static str)> {
    caps.visible_targets().map(|i| (i, GPU_NAMES[i]))
}
#[test]
fn r31_gpu_tray_preserves_target_indices() {
    use openme_protocol::{GpuSwitch, IgpuLock};
    let hard = GpuSwitch {
        writable: 6,
        igpu_lock: IgpuLock::Hard,
        ..Default::default()
    };
    assert!(gpu_items(hard).eq([(1, "混合"), (2, "独显直连")]));
    for caps in [
        GpuSwitch::soft(false, true),
        GpuSwitch::soft(true, true),
        GpuSwitch::default(),
    ] {
        assert!(gpu_items(caps).eq(GPU_NAMES.into_iter().enumerate()));
    }
}
struct Menu(HMENU);
impl Drop for Menu {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}
impl Menu {
    unsafe fn new() -> Result<Self> {
        Ok(Self(CreatePopupMenu()?))
    }
    unsafe fn row(&self, id: usize, title: &str, checked: bool, enabled: bool) -> Result<()> {
        let mut flags = MF_STRING;
        if checked {
            flags |= MF_CHECKED
        }
        if !enabled {
            flags |= MF_GRAYED
        }
        AppendMenuW(self.0, flags, id, PCWSTR(wide(title).as_ptr()))?;
        Ok(())
    }
    unsafe fn child(&self, title: &str, m: Self) -> Result<()> {
        AppendMenuW(
            self.0,
            MF_POPUP,
            m.0 .0 as usize,
            PCWSTR(wide(title).as_ptr()),
        )?;
        std::mem::forget(m);
        Ok(())
    }
}
pub(super) unsafe fn show(
    hwnd: HWND,
    s: &Snapshot,
    busy: bool,
    error: bool,
    tag: &str,
    mut point: POINT,
) -> Result<Option<Event>> {
    let m = Menu::new()?;
    let pending = if s.trial.is_some() {
        " · 请先确认刷新率"
    } else if busy {
        " · 正在处理"
    } else if error {
        " · 操作未确认，请重读"
    } else {
        ""
    };
    let title = if cfg!(feature = "candidate") {
        format!("Open-Me{pending}")
    } else {
        format!("OpenMe（隔离） · {tag}{pending}")
    };
    m.row(0, &title, false, false)?;
    let mut actions = Vec::new();
    let mut item = |menu: &Menu, title: &str, checked: bool, event: Event| -> Result<()> {
        let allowed = match event {
            #[cfg(feature = "candidate")]
            Event::Run(q) => !busy && q.command(s).is_ok_and(|c| c.candidate_for(s)),
            #[cfg(not(feature = "candidate"))]
            Event::Run(q) => !busy && q.command(s).is_ok(),
            _ => true,
        };
        actions.push(event);
        menu.row(actions.len(), title, checked, allowed)
    };
    let p = s.options.resident;
    for group in p.order {
        if !p.enabled[group as usize]
            || (s.declarative
                && group != Group::Panel
                && !(group == Group::Mode && s.panel_route.is_some_and(|r| r.wmi()))
                && !(group == Group::Awake && s.toggle_caps[7]))
        {
            continue;
        }
        let title = group.title();
        match group {
            Group::Cooling | Group::Awake => {
                let i = if group == Group::Cooling { 6 } else { 7 };
                item(
                    &m,
                    title,
                    s.toggles[i],
                    Event::Run(Quick::Toggle(i, s.toggles[i])),
                )?;
            }
            Group::Gpu if s.profile == 2 => continue,
            _ => {
                let sub = Menu::new()?;
                match group {
                    Group::Mode => {
                        for (i, name) in MODES[..3].iter().enumerate() {
                            item(
                                &sub,
                                name,
                                !s.mode_pending && s.mode == i,
                                Event::Run(Quick::Mode(i)),
                            )?;
                        }
                    }
                    Group::Gpu => {
                        let names = GPU_NAMES;
                        let running = s.prefs.running_gpu;
                        let label = if !s.switching.status.confirmed() {
                            "状态待确认".to_string()
                        } else if running != s.gpu {
                            format!("当前{} · {}待重启", names[running], names[s.gpu])
                        } else {
                            format!("当前{}", names[running])
                        };
                        sub.row(0, &label, false, false)?;
                        for (target, name) in gpu_items(s.switching) {
                            item(
                                &sub,
                                name,
                                s.switching.status.confirmed() && s.gpu == target,
                                Event::Run(Quick::Gpu {
                                    target,
                                    expected: s.gpu,
                                    running,
                                    epoch: s.switching.epoch,
                                }),
                            )?;
                        }
                        item(&sub, "读取显卡状态", false, Event::Run(Quick::ReadGpu))?;
                    }
                    Group::Charge => {
                        for n in [60, 80, 100] {
                            item(
                                &sub,
                                &format!("{n}%"),
                                s.percent == Some(n),
                                Event::Run(Quick::Charge(n)),
                            )?;
                        }
                    }
                    Group::Panel => {
                        item(&sub, "小面板", false, Event::Open(Activation::Mini))?;
                        item(&sub, "完整面板", false, Event::Open(Activation::Full))?;
                    }
                    _ => unreachable!(),
                }
                m.child(title, sub)?;
            }
        }
    }
    #[cfg(feature = "candidate")]
    if s.hardware != openme_protocol::HardwareControl::Unavailable {
        let active = !s.released();
        let sub = Menu::new()?;
        let request = |active| {
            Event::Run(Quick::Hardware {
                active,
                expected: s.revision,
            })
        };
        item(&sub, "重新读取并接管", false, request(true))?;
        if active {
            item(&sub, "释放接管", false, request(false))?;
        }
        m.child(
            if active {
                "硬件：已接管"
            } else {
                "硬件：未接管"
            },
            sub,
        )?;
    }
    AppendMenuW(m.0, MF_SEPARATOR, 0, PCWSTR::null())?;
    item(&m, "设置", false, Event::Settings)?;
    item(
        &m,
        if cfg!(feature = "candidate") {
            "退出 Open-Me"
        } else {
            "退出 OpenMe（隔离）"
        },
        false,
        Event::Open(Activation::Stop),
    )?;
    if point.x == -1 && point.y == -1 {
        GetCursorPos(&mut point)?;
    }
    let _ = SetForegroundWindow(hwnd);
    let n = TrackPopupMenu(
        m.0,
        TPM_RETURNCMD | TPM_RIGHTBUTTON,
        point.x,
        point.y,
        0,
        hwnd,
        None,
    )
    .0;
    let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
    Ok(actions.get((n as usize).wrapping_sub(1)).copied())
}
