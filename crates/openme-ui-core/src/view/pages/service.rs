use super::*;
use openme_model::service::{CommunityPhase as Phase, StartupAccess};
mod dialog;
mod update;
pub use dialog::DataDialog;
pub use update::{UpdateDialog, UpdateScroll};
mod tray;
use openme_model::service::{ConfigStatus, DataAction};
use openme_model::service::{PanelPrefs, Preference, Stage, ThemeChoice, WakeMode};
use Action::Service as A;
use ServiceAction::*;

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum ServiceAction {
    HardwareOwner,
    Pref(Preference),
    WakeTarget,
    ThemeMode,
    AutoHide,
    RememberMiniPosition,
    MotionSpeed,
    SampleInterval,
    Single,
    Example,
    Sponsor,
    ChatGroup,
    WeChat,
    Alipay,
    Releases,
    Notes,
    UpdateClose,
    UpdateUp,
    UpdateDown,
    UpdateSkip,
    Check,
    Download,
    Stop,
    Refresh,
    Report,
    Feedback,
    Scope,
    LogLevel,
    Module,
    StopLog,
    TestOsd,
    TrayOpen,
    TrayDefaults,
    TraySave,
    TrayCancel,
    TrayLive,
    TrayGroup(openme_model::service::Group),
    TrayMove(openme_model::service::Group, bool),
    OsdStyle,
    OsdSize,
    OsdPosition,
    OpenFolder(openme_model::service::OpenTarget),
    DialogClose,
    DialogAccept,
    StoragePath,
    ReloadStorage,
    Manage(DataAction),
    Request(Maintenance),
    Confirm(Maintenance),
    Cancel,
}
const NO_UPDATES: &str = "安装后可检查和下载更新。";
impl ServiceAction {
    pub fn dialog_control(self) -> bool {
        matches!(
            self,
            DialogClose | DialogAccept | OpenFolder(_) | WeChat | Alipay
        )
    }
    pub fn update_action(self) -> bool {
        matches!(
            self,
            Pref(Preference::Automatic)
                | Releases
                | Notes
                | Example
                | Check
                | Download
                | Stop
                | Refresh
        )
    }
    pub fn on(self, d: &Details) -> Option<bool> {
        Some(match self {
            WeChat => d.data_dialog.as_ref()?.picture? == dialog::CommunityImage::WeChat,
            Alipay => d.data_dialog.as_ref()?.picture? == dialog::CommunityImage::Alipay,
            HardwareOwner => d.hardware == openme_model::service::HardwareControl::Active,
            TrayLive => d.options.resident.live,
            TrayGroup(g) => d.tray_draft?.enabled[g as usize],
            Pref(Preference::RestoreMode) => d.options.restore_mode,
            Pref(Preference::BatteryPerformance) => d.options.battery_performance,
            Pref(Preference::RestoreFilter) => d.options.restore_filter,
            Pref(Preference::Startup) => d.options.startup,
            Pref(Preference::Automatic) => d.options.automatic,
            Single => d.power.plans.len() == 1,
            AutoHide => d.options.panel.auto_hide,
            RememberMiniPosition => d.options.panel.remember_mini_position,
            _ => return None,
        })
    }
    pub fn choices(self, s: &State) -> Option<(&'static [&'static str], usize)> {
        let d = &s.details;
        let p = &d.options.panel;
        Some(match self {
            ThemeMode => (&["跟随系统", "浅色", "深色"], p.theme as usize),
            WakeTarget => (
                &["记忆上次", "始终迷你", "始终完整"],
                WakeMode::ALL
                    .iter()
                    .position(|m| *m == d.options.wake)
                    .unwrap(),
            ),
            SampleInterval => (
                &["0.5 秒", "1 秒", "2 秒", "5 秒"],
                PanelPrefs::INTERVALS_MS
                    .iter()
                    .position(|ms| *ms == p.sample_ms)?,
            ),
            MotionSpeed => (&["极速", "标准", "柔和", "关闭动效"], p.motion),
            Scope => (&["标准诊断", "完整诊断"], p.scope),
            LogLevel => (&["关闭", "错误", "信息", "详细"], p.log_level),
            Module => (&["全部模块", "界面", "更新", "设备"], p.module),
            OsdStyle => (
                &["电影字幕", "向右羽化", "磨砂胶囊"],
                d.options.resident.style,
            ),
            OsdSize => (&["80%", "100%", "120%", "140%"], d.options.resident.size),
            OsdPosition => (
                &["左上", "下方中央", "屏幕正中"],
                d.options.resident.position,
            ),
            _ => return None,
        })
    }
    // Selection is an intent. Only a confirmed snapshot updates the controls.
    pub fn select(self, s: &State, i: usize) -> Option<Preference> {
        let (labels, current) = self.choices(s)?;
        if i >= labels.len() || current == i {
            return None;
        }
        Some(match self {
            WakeTarget => Preference::Wake(WakeMode::ALL[i]),
            ThemeMode => Preference::Theme(ThemeChoice::ALL[i]),
            SampleInterval => Preference::SampleInterval(PanelPrefs::INTERVALS_MS[i]),
            MotionSpeed => Preference::Motion(i),
            Scope => Preference::Scope(i),
            LogLevel => Preference::LogLevel(i),
            Module => Preference::Module(i),
            OsdStyle | OsdSize | OsdPosition => {
                let mut r = s.details.options.resident;
                match self {
                    OsdStyle => r.style = i,
                    OsdSize => r.size = i,
                    _ => r.position = i,
                }
                Preference::Resident(r)
            }
            _ => return None,
        })
    }
    pub fn press(self, d: &Details) -> Option<Preference> {
        match self {
            AutoHide => Some(Preference::AutoHide(!d.options.panel.auto_hide)),
            RememberMiniPosition => Some(Preference::RememberMiniPosition(
                !d.options.panel.remember_mini_position,
            )),
            StopLog => Some(Preference::LogLevel(0)),
            _ => None,
        }
    }
    pub fn label(self, s: &State) -> String {
        if s.candidate {
            match self {
                Request(_) | Confirm(_) => return "暂不支持数据迁移和重置".into(),
                Single => return "按系统实际方案显示".into(),
                Example => return NO_UPDATES.into(),
                _ => (),
            }
        }
        let title = match self {
            ThemeMode | Pref(Preference::Theme(_)) => "应用主题",
            AutoHide | Pref(Preference::AutoHide(_)) => "mini 点击外部收起",
            RememberMiniPosition | Pref(Preference::RememberMiniPosition(_)) => "记住小面板位置",
            Pref(Preference::SaveMiniPosition(_)) => "小面板位置",
            HardwareOwner => "硬件接管",
            SampleInterval | Pref(Preference::SampleInterval(_)) => "刷新间隔",
            MotionSpeed | Pref(Preference::Motion(_)) => "面板切换动效",
            Pref(Preference::RestoreMode) => "开机恢复性能档",
            Pref(Preference::BatteryPerformance) => "离电高性能",
            Pref(Preference::RestoreFilter) => "启动时自动恢复全局滤镜",
            Pref(Preference::Startup) => s.wording(
                "开机自动启动，仅记录隔离偏好",
                "开机自动启动，登录后驻留托盘",
            ),
            WakeTarget | Pref(Preference::Wake(_)) => "唤醒面板形态",
            Pref(Preference::PresentedMini(_)) => "已显示面板",
            Pref(Preference::Automatic) => "自动检查更新",
            Single => "单电源方案样例",
            Example => return format!("切换更新样例，当前为{}", s.details.scenario.name()),
            Sponsor => "赞助支持",
            ChatGroup => "交流群",
            WeChat => "微信赞助码",
            Alipay => "支付宝赞助码",
            Releases => "打开发布页",
            Notes => "查看说明",
            UpdateClose if s.community.phase == Phase::Downloading => {
                "后台下载，校验后自动退出并打开安装向导"
            }
            UpdateClose if s.community.busy() => "收起",
            UpdateClose => "稍后",
            UpdateSkip => "跳过此版本",
            UpdateUp => "更新说明上一页",
            UpdateDown => "更新说明下一页",
            Stop if s.community.phase == Phase::Preparing => "取消安装",
            Download if s.update_dialog.is_some() => "下载并安装",
            Download if s.candidate => "继续下载",
            Check => "检查更新",
            Download => "确认下载",
            Stop => "取消下载",
            Refresh => "刷新进度",
            Report => "选择位置并导出脱敏诊断报告",
            Feedback => "在 GitHub 提交 Bug，不上传报告",
            Scope | Pref(Preference::Scope(_)) => "导出范围",
            LogLevel | Pref(Preference::LogLevel(_)) => "日志等级",
            Module | Pref(Preference::Module(_)) => "模块过滤",
            StopLog => "关闭调试日志",
            TestOsd => "桌面试弹",
            TrayOpen => "托盘内容",
            TrayDefaults => "恢复默认",
            TraySave => "保存",
            TrayCancel => "取消",
            TrayLive => "托盘实时数据",
            TrayGroup(g) => return format!("托盘显示{}", g.title()),
            TrayMove(g, down) => {
                return format!("{}{}", if down { "下移" } else { "上移" }, g.title())
            }
            Pref(Preference::Resident(_)) => "托盘与屏幕提示",
            OsdStyle => "风格",
            OsdSize => "大小",
            OsdPosition => "位置",
            DialogClose
                if s.details
                    .data_dialog
                    .as_ref()
                    .is_some_and(|d| d.confirm.is_some()) =>
            {
                "取消"
            }
            DialogClose if s.details.data_dialog.as_ref().is_some_and(|d| d.exit) => "退出",
            DialogClose => "关闭",
            OpenFolder(target) => match target {
                openme_model::service::OpenTarget::DataRoot => "打开数据目录",
                openme_model::service::OpenTarget::ConfigDir => "打开配置目录",
                openme_model::service::OpenTarget::BackupDir => "打开备份目录",
                openme_model::service::OpenTarget::PluginsDir => "打开插件目录",
                openme_model::service::OpenTarget::GitHubIssues => "在 GitHub 提交 Bug",
            },
            DialogAccept => "确认",
            StoragePath => "查看路径",
            ReloadStorage => "刷新状态",
            Manage(DataAction::Backup) => "手动备份",
            Manage(DataAction::RestoreManual) => "恢复手动备份",
            Manage(DataAction::RestoreBefore) => "恢复上次操作前的配置",
            Manage(DataAction::Reset) => "重置本版配置",
            Request(Maintenance::Migrate) => "模拟数据迁移",
            Request(Maintenance::Reset) => "模拟数据重置",
            Confirm(Maintenance::Migrate) => "确认模拟迁移",
            Confirm(Maintenance::Reset) => "确认模拟重置",
            Cancel => "取消维护",
        };
        if let Some((items, i)) = self.choices(s) {
            format!("{title}，{}", items[i])
        } else {
            title.into()
        }
    }
}
impl Details {
    pub fn request_maintenance(&mut self, task: Maintenance) {
        self.confirm = Some(task);
    }
    pub fn confirm_maintenance(&mut self, task: Maintenance) -> bool {
        if self.confirm != Some(task) {
            return false;
        }
        self.confirm = None;
        true
    }
}

const GAP: f32 = 16.;
const ROW: f32 = 64.;
const LINK_W: f32 = 72.;
const CONTROL_W: f32 = 112.;
const WIDE_CONTROL_W: f32 = 182.;
const PAIR_GAP: f32 = 8.;
const PAIR_W: f32 = 2. * CONTROL_W + PAIR_GAP;
const SWITCH_W: f32 = 40.;
const fn rows(n: usize) -> f32 {
    64. + ROW * n as f32
}
pub(super) struct Grid {
    cards: [Box2; 5],
    pub(super) height: f32,
}
pub(super) fn grid(page: Page, viewport: f32, x: f32, y: f32, w: f32, s: &State) -> Grid {
    let mut cards = [Box2::default(); 5];
    let mut top = y;
    let mut index = 0;
    let mut band = |left: f32, right: f32| {
        if viewport > 960. && right > 0. {
            let width = (w - GAP) / 2.;
            let h = left.max(right);
            cards[index] = b(x, top, width, h);
            cards[index + 1] = b(x + width + GAP, top, width, h);
            index += 2;
            top += h + GAP;
        } else {
            for h in [left, right] {
                if h > 0. {
                    cards[index] = b(x, top, w, h);
                    index += 1;
                    top += h + GAP;
                }
            }
        }
    };
    match page {
        Page::Settings => {
            band(rows(8), rows(6));
            band(rows(3), rows(2));
            let about = if !s.candidate {
                rows(6) + 52.
            } else if s.startup_access == StartupAccess::NotInstalled {
                rows(5)
            } else {
                rows(
                    5 + usize::from(!s.community.key.is_empty())
                        + usize::from(matches!(
                            s.community.phase,
                            Phase::Downloading | Phase::Retry | Phase::Cancelling
                        )),
                ) + 44.
            };
            band(about, 0.)
        }
        Page::Storage => {
            band(rows(2), 0.);
            band(rows(if s.candidate { 4 } else { 2 }), 0.)
        }
        Page::Diagnostics => {
            band(rows(3), 0.);
            if s.candidate {
                band(rows(1), 0.);
                band(rows(3), 0.);
            } else {
                band(rows(2), 0.);
                band(rows(3), rows(2));
            }
        }
        Page::OsdSettings => band(rows(4), rows(4)),
        _ => unreachable!(),
    }
    Grid {
        cards,
        height: top - y - GAP,
    }
}
impl Layout {
    pub fn update_visible(&self) -> bool {
        self.full
            && self
                .descriptions
                .iter()
                .any(|(k, r, _)| matches!(*k, "UpdateMessage" | "UpdateLog") && self.visible(*r))
    }
}
impl Ui<'_> {
    pub(super) fn service_page(&mut self, x: f32, y: f32, w: f32) {
        let page = self.s.page;
        let [a, b, c, d, e] = grid(page, self.l.width, x, y, w, self.s).cards;
        match page {
            Page::Settings => {
                self.appearance(a);
                self.runtime_settings(b);
                self.plans(c);
                self.data_settings(d);
                self.about(e)
            }
            Page::Storage => self.storage(a, b),
            Page::Diagnostics => self.diagnostics(a, b, c, d),
            Page::OsdSettings => self.osd(a, b),
            _ => unreachable!(),
        }
    }
    fn setting(&mut self, card: Box2, i: usize, title: &str, note: &str, width: f32) -> Box2 {
        let x = card.x + 18.;
        let y = card.y + 52. + i as f32 * ROW;
        let w = card.w - 36.;
        if i > 0 {
            self.rule(x, y, w)
        }
        let top = if note.is_empty() { y + 16. } else { y + 5. };
        self.text(title, b(x, top, w - width - 6., 32.), 1, self.c.text, 0);
        if !note.is_empty() {
            self.text(note, b(x, y + 37., w, 21.), 0, self.c.muted, 0)
        }
        // On a narrow card the description uses the full second line.
        let long_note = note.chars().count() as f32 * 12. > w - width - 8.;
        b(
            x + w - width,
            if long_note { top } else { y + 16. },
            width,
            32.,
        )
    }
    fn rule(&mut self, x: f32, y: f32, w: f32) {
        let scale = self.l.pixel_scale;
        self.panel(
            b(x, (y * scale).round() / scale, w, 1. / scale),
            0.,
            self.c.edge,
            None,
        );
    }
    fn setting_menu(&mut self, card: Box2, i: usize, title: &str, note: &str, op: ServiceAction) {
        let (labels, idx) = op.choices(self.s).unwrap();
        let r = self.setting(card, i, title, note, CONTROL_W);
        self.setting_choice(A(op), r, labels[idx]);
    }
    fn setting_choice(&mut self, a: Action, r: Box2, text: &str) {
        self.button(a, r, false);
        // Keep short selections centered in the space before the chevron.
        // User-defined power plan names keep their leading edge and ellipsis.
        if a == Action::PowerPlans && text.chars().count() > 5 {
            self.text(
                text,
                b(r.x + 12., r.y, r.w - 42., r.h),
                OVERVIEW_PRESET,
                self.c.text,
                0,
            );
        } else {
            self.text(text, b(r.x + 8., r.y, r.w - 38., r.h), 1, self.c.text, 1);
        }
        self.chevron(r)
    }
    fn setting_switch(&mut self, card: Box2, i: usize, title: &str, note: &str, op: ServiceAction) {
        if self.s.released() && matches!(op, Pref(Preference::BatteryPerformance)) {
            self.unavailable(
                card,
                i,
                "BatteryPerformanceOwner",
                title,
                "重新接管硬件后，才能调整 Windows 电池电源策略。",
                "未接管",
            );
            return;
        }
        if self.s.t140 && matches!(op, Pref(Preference::RestoreMode)) {
            if !self.s.details.options.restore_mode
                && (self.s.mode_pending
                    || self.s.details.hardware != openme_model::service::HardwareControl::Active)
            {
                self.unavailable(
                    card,
                    i,
                    "PanelPolicy",
                    title,
                    "请先重新读取并接管，确认当前性能档位。",
                    "暂不可用",
                );
                return;
            }
        } else if self.s.declarative
            && !(self.s.panel_wmi && matches!(op, Pref(Preference::BatteryPerformance)))
            && matches!(
                op,
                Pref(
                    Preference::RestoreMode
                        | Preference::BatteryPerformance
                        | Preference::RestoreFilter
                )
            )
        {
            self.unavailable(
                card,
                i,
                "PanelPolicy",
                title,
                "保留原设置，基础面板不会应用此策略。",
                "暂不可用",
            );
            return;
        }
        let r = self.setting(card, i, title, note, SWITCH_W);
        self.toggle(A(op), r.x, r.y + 4., op.on(&self.s.details).unwrap());
    }
    fn jump(&mut self, card: Box2, i: usize, title: &str, note: &str, page: Page) {
        let r = self.setting(card, i, title, note, LINK_W);
        self.view_link(Action::Go(page), r);
    }
    fn unavailable(
        &mut self,
        card: Box2,
        i: usize,
        key: &'static str,
        title: &str,
        note: &str,
        status: &str,
    ) {
        let r = self.setting(card, i, title, note, CONTROL_W);
        match key {
            "HardwareOwner" | "TrayLive" => {
                self.text(
                    status,
                    b(r.x, r.y, r.w - SWITCH_W - 8., r.h),
                    0,
                    self.c.muted,
                    2,
                );
                let x = r.x + r.w - SWITCH_W;
                self.panel(
                    b(x, r.y + 4., SWITCH_W, 23.),
                    12.,
                    self.c.subtle,
                    Some(self.c.edge),
                );
                self.panel(b(x + 4., r.y + 7.5, 16., 16.), 8., self.c.edge, None);
            }
            _ => {
                self.panel(r, 8., self.c.card, Some(self.c.edge));
                self.text(status, r, 0, self.c.muted, 1);
            }
        }
        self.l
            .descriptions
            .push((key, r, format!("{title}，{status}。{note}")));
    }
    fn appearance(&mut self, r: Box2) {
        self.section(r, "settings", "外观与面板");
        self.setting_menu(r, 0, "应用主题", "高对比度模式优先。", ThemeMode);
        self.setting_menu(r, 1, "唤醒面板形态", "", WakeTarget);
        self.setting_switch(r, 2, "mini 点击外部收起", "", AutoHide);
        self.setting_switch(
            r,
            3,
            "记住小面板位置",
            "拖动小面板后，重新打开时回到上次位置。",
            RememberMiniPosition,
        );
        self.setting_menu(
            r,
            4,
            "面板切换动效",
            "总览磁贴跟随 Windows 动画设置。",
            MotionSpeed,
        );
        self.jump(
            r,
            5,
            "OSD 屏幕提示",
            "风格、大小、位置与预览",
            Page::OsdSettings,
        );
        let link = self.setting(r, 6, "托盘内容", "显示、隐藏和排列快捷操作", LINK_W);
        self.view_link(A(TrayOpen), link);
        self.jump(
            r,
            7,
            "小面板自定义",
            "排列磁贴与六个快捷位置",
            Page::MiniLayout,
        );
    }
    fn runtime_settings(&mut self, r: Box2) {
        self.section(r, "power", "运行与设备");
        use openme_model::service::StartupAccess;
        match (self.s.candidate, self.s.startup_access) {
            (true, StartupAccess::NotInstalled) => self.unavailable(
                r,
                0,
                "Startup",
                "开机自动启动",
                "安装后可设置登录自启。",
                "未安装",
            ),
            (true, StartupAccess::Unconfirmed) => self.unavailable(
                r,
                0,
                "Startup",
                "开机自动启动",
                "无法核实登录任务。",
                "状态未知",
            ),
            _ => self.setting_switch(
                r,
                0,
                "开机自动启动",
                self.s.wording(
                    "登录后最小化至托盘。仅记录隔离偏好。",
                    "登录后驻留托盘，不打开面板。",
                ),
                Pref(Preference::Startup),
            ),
        }
        self.setting_switch(
            r,
            1,
            "开机恢复性能档",
            if self.s.t140 {
                "恢复上次确认的原厂档位。离电受限时，狂暴回到均衡。"
            } else {
                "恢复上次使用的档位，包括自定义。离电受限时保留办公，其余回均衡。"
            },
            Pref(Preference::RestoreMode),
        );
        if self.s.candidate
            && self.s.details.hardware != openme_model::service::HardwareControl::Unavailable
        {
            self.setting_switch(
                r,
                2,
                "硬件接管",
                if self.s.released() {
                    "当前仅监控。开启后重新读取设备状态并接管。"
                } else {
                    "仅本次运行有效。释放时关闭滤镜、还原屏幕色彩并丢弃未保存的调校。"
                },
                HardwareOwner,
            );
        } else {
            self.unavailable(
                r,
                2,
                "HardwareOwner",
                "硬件接管",
                if self.s.declarative && (self.s.lighting.white() || self.s.toggle_caps[2]) {
                    "仅开放已确认的键盘功能，未接管性能与散热。"
                } else if self.s.declarative {
                    "当前设备仅启用基础面板，未接管硬件。"
                } else {
                    "由后台服务统一管理设备。"
                },
                if self.s.declarative && (self.s.lighting.white() || self.s.toggle_caps[2]) {
                    "部分可用"
                } else if self.s.declarative {
                    "未接管"
                } else {
                    self.s.wording("隔离不可用", "自动管理")
                },
            );
        }
        self.setting_menu(
            r,
            3,
            "刷新间隔",
            "隐藏面板后暂停界面采样。刷新越快性能占用越高。",
            SampleInterval,
        );
        self.setting_switch(
            r,
            4,
            "离电高性能",
            self.s.wording(
                "允许电池供电时使用狂暴和自定义，包括显卡超频，会增加耗电。",
                "Windows 电池切至最佳性能，关闭复原。与拔电自动降刷独立，更耗电。",
            ),
            Pref(Preference::BatteryPerformance),
        );
        self.setting_switch(
            r,
            5,
            "托盘实时数据",
            self.s.wording(
                "悬停时显示模拟温度和占用率。",
                "悬停时按需显示温度和占用率。",
            ),
            TrayLive,
        );
    }
    fn plans(&mut self, r: Box2) {
        let p = &self.s.details.power;
        self.section(r, "power", "Windows 基础电源方案");
        if self.s.declarative && !self.s.windows_panel() {
            for (i, key, title) in [
                (0, "PanelPlan", "当前方案"),
                (1, "PanelRefresh", "刷新列表"),
                (2, "PanelRepair", "修复 / 重置计划"),
            ] {
                self.unavailable(r, i, key, title, "基础面板未接入电源计划管理。", "暂不可用");
            }
            return;
        }
        if self.s.repairing_plans || self.s.details.power_unconfirmed || p.plans.is_empty() {
            let (note, status) = if self.s.repairing_plans {
                ("修复完成后将重新读取电源方案。", "修复中")
            } else {
                ("请刷新列表以确认当前电源方案。", "未确认")
            };
            self.unavailable(r, 0, "PlanUnavailable", "当前方案", note, status);
        } else {
            let note = match p.plans.len() {
                1 => "系统当前仅提供一个电源方案。",
                2..=10 => "选择其他方案即可切换。",
                _ => "滚轮翻页，方向键选择。",
            };
            let a = self.setting(r, 0, "当前方案", note, CONTROL_W);
            self.setting_choice(Action::PowerPlans, a, p.active_name());
        }
        let refresh = self.setting(
            r,
            1,
            "刷新列表",
            self.s
                .wording("重新读取隔离电源方案。", "重新读取系统电源方案。"),
            CONTROL_W,
        );
        self.pill(Action::RefreshPlans, refresh, "刷新列表", false);
        if self.s.windows_panel() {
            self.unavailable(
                r,
                2,
                "PanelRepair",
                "修复 / 重置计划",
                "当前设备支持读取与切换系统方案。",
                "不可用",
            );
            return;
        }
        if self.s.candidate {
            let ready = !self.s.repairing_plans
                && !self.s.details.power_unconfirmed
                && !p.active_plan.is_empty();
            if ready {
                let a = self.setting(
                    r,
                    2,
                    "修复 / 重置计划",
                    "备份所有计划，重建内置计划并尝试恢复厂商调度。",
                    CONTROL_W,
                );
                self.pill(Action::RepairPlans, a, "修复计划", false);
            } else {
                let (note, label) = if self.s.repairing_plans {
                    ("请保持程序运行，完成后将重新读取电源计划。", "修复中")
                } else {
                    ("请先刷新并确认当前电源计划。", "未确认")
                };
                self.unavailable(r, 2, "PlanRepairStatus", "修复 / 重置计划", note, label);
            }
            return;
        }
        self.unavailable(
            r,
            2,
            "DisabledRepair",
            "修复 / 重置计划",
            "高级维护已禁用，隔离模式不写入系统方案。",
            "不可用",
        );
    }
    fn data_settings(&mut self, r: Box2) {
        self.section(r, "settings", "数据与诊断");
        self.jump(
            r,
            0,
            "数据存储管理",
            self.s
                .wording("安装目录内保存、打开与清除", "查看本地配置和数据管理选项"),
            Page::Storage,
        );
        self.jump(
            r,
            1,
            "诊断与日志",
            self.s.wording(
                "诊断导出、更新安装记录与调试日志",
                "诊断导出、更新失败记录与调试日志",
            ),
            Page::Diagnostics,
        );
    }
    fn log_line(&mut self, key: &'static str, r: Box2, text: String) {
        self.text(&text, r, 1, self.c.text, 0);
        self.l.descriptions.push((key, r, text));
    }
    fn sources(&mut self, r: Box2) {
        let [a, b] = self.s.details.update.sources;
        self.log_line(
            "UpdateSources",
            r,
            format!("Gitee · {}      GitHub · {}", a.name(), b.name()),
        );
    }
    fn about(&mut self, r: Box2) {
        self.section(r, "OpenRevo", "关于");
        if self.s.candidate {
            let installed = self.s.startup_access != StartupAccess::NotInstalled;
            let buttons = self.setting(r, 0, "版本与社区", "Open-Me 0.7.7", PAIR_W);
            for (i, op) in [Sponsor, ChatGroup].into_iter().enumerate() {
                let rect = b(
                    buttons.x + (CONTROL_W + PAIR_GAP) * i as f32,
                    buttons.y,
                    CONTROL_W,
                    buttons.h,
                );
                self.pill(A(op), rect, &op.label(self.s), false);
            }
            if !installed {
                self.unavailable(
                    r,
                    1,
                    "AutomaticUpdate",
                    "自动检查更新",
                    NO_UPDATES,
                    "未安装",
                );
                self.unavailable(r, 2, "CandidateUpdate", "软件更新", NO_UPDATES, "未安装");
                self.unavailable(
                    r,
                    3,
                    "ReleaseInfo",
                    "版本发布",
                    "安装后可查看版本和安装包。",
                    "未安装",
                );
                self.license(r, 4);
                return;
            }
            self.setting_switch(
                r,
                1,
                "自动检查更新",
                "打开或唤醒面板时，每 24 小时检查一次。",
                Pref(Preference::Automatic),
            );
            let view = &self.s.community;
            let check = self.setting(
                r,
                2,
                "软件更新",
                "从 GitHub 检查更新，下载并校验安装包。",
                CONTROL_W,
            );
            if !view.busy() {
                self.pill(A(Check), check, "检查更新", false)
            } else {
                self.text(
                    if view.phase == Phase::Checking {
                        "检查中…"
                    } else {
                        "更新中…"
                    },
                    check,
                    1,
                    self.c.muted,
                    1,
                )
            }
            let x = r.x + 18.;
            let w = r.w - 36.;
            let y = r.y + 52. + 3. * ROW;
            self.log_line("UpdateMessage", b(x, y, w, 28.), view.message());
            if view.busy() {
                self.panel(b(x, y + 32., w, 4.), 2., self.c.edge, None);
                let progress = view.percent as f32 / 100.;
                if progress > 0. {
                    self.panel(b(x, y + 32., w * progress, 4.), 2., self.c.accent, None)
                }
            }
            let lower = b(r.x, r.y + 44., r.w, r.h - 44.);
            let mut row = 3;
            if !view.key.is_empty() {
                let info = self.setting(
                    lower,
                    row,
                    "版本更新说明",
                    "查看新版本的改动和安装提示。",
                    CONTROL_W,
                );
                self.pill(A(Notes), info, "查看说明", false);
                row += 1;
            }
            if matches!(
                view.phase,
                Phase::Downloading | Phase::Retry | Phase::Cancelling
            ) {
                let manage = self.setting(
                    lower,
                    row,
                    "下载管理",
                    "中断后可继续，取消后清理本次下载。",
                    CONTROL_W,
                );
                match view.phase {
                    Phase::Retry => self.pill(A(Download), manage, "继续下载", false),
                    Phase::Downloading => self.pill(A(Stop), manage, "取消下载", false),
                    _ => self.text("取消中…", manage, 1, self.c.muted, 1),
                }
                row += 1;
            }
            let releases = self.setting(
                lower,
                row,
                "版本发布",
                "查看已发布版本、安装包和完整更新说明。",
                CONTROL_W,
            );
            self.pill(A(Releases), releases, "打开发布页", false);
            self.license(lower, row + 1);
            return;
        }
        self.unavailable(
            r,
            0,
            "Repository",
            "项目仓库与版本",
            "Open-Revo · OpenMe P3-2 隔离预览    /    faintonce/open-revo",
            "不访问网络",
        );
        self.setting_switch(
            r,
            1,
            "自动检查更新",
            "仅模拟检查，优先 Gitee，必要时回退至 GitHub。",
            Pref(Preference::Automatic),
        );
        let d = &self.s.details;
        let v = d.update;
        let busy = matches!(v.stage, Stage::Downloading | Stage::WaitingExit);
        let changed = !busy && d.scenario != v.scenario;
        let available = !changed
            && matches!(
                v.stage,
                Stage::Available | Stage::Cancelled | Stage::VerificationFailed
            );
        let x = r.x + 18.;
        let w = r.w - 36.;
        let y = r.y + 52. + 2. * ROW;
        self.rule(x, y, w);
        self.text(
            "软件更新",
            b(x, y + 8., w - PAIR_W - 14., 28.),
            1,
            self.c.text,
            0,
        );
        self.text(
            "双源镜像 · 隔离模拟",
            b(x, y + 36., w - PAIR_W - 14., 20.),
            0,
            self.c.muted,
            0,
        );
        let primary = if busy { Refresh } else { Check };
        self.pill(
            A(primary),
            b(x + w - CONTROL_W, y + 16., CONTROL_W, 32.),
            primary.label(self.s).as_str(),
            true,
        );
        if available || v.stage == Stage::Downloading {
            let op = if available { Download } else { Stop };
            self.pill(
                A(op),
                b(x + w - PAIR_W, y + 16., CONTROL_W, 32.),
                op.label(self.s).as_str(),
                false,
            );
        }
        let message = if changed {
            "样例已切换，请重新检查。".into()
        } else if busy {
            format!("{}  {}%", v.message(), v.percent)
        } else {
            v.message().into()
        };
        self.log_line("UpdateMessage", b(x, y + 60., w, 28.), message);
        if busy {
            self.panel(b(x, y + 92., w, 4.), 2., self.c.edge, None);
            if v.percent > 0 {
                self.panel(
                    b(x, y + 92., w * v.percent as f32 / 100., 4.),
                    2.,
                    self.c.accent,
                    None,
                )
            }
        }
        let y = y + 104.;
        self.rule(x, y, w);
        self.text("版本更新说明", b(x, y + 6., 135., 30.), 1, self.c.text, 0);
        self.sources(b(x + 138., y + 6., w - 138., 30.));
        let notes = match v.stage {
            Stage::Idle => "检查更新后显示版本说明。",
            Stage::Latest | Stage::Unavailable => "暂无可用的版本说明。",
            _ => "模拟新版 · 优化面板布局与设备状态展示。未读取远程发布内容。",
        };
        self.text(notes, b(x, y + 38., w, 24.), 0, self.c.muted, 0);
        let lower = b(r.x, r.y + 52., r.w, r.h - 52.);
        self.unavailable(
            lower,
            4,
            "ReleaseInfo",
            "版本发布",
            "隔离模式不打开浏览器或运行安装程序。",
            "不可用",
        );
        self.license(lower, 5);
    }
    fn license(&mut self, card: Box2, row: usize) {
        self.setting(
            card,
            row,
            "开源许可",
            "基于 faintonce/open-revo / openrevo-core · GPL-3.0-or-later",
            0.,
        );
    }
    fn local_storage(&mut self, a: Box2, z: Box2) {
        use DataAction::*;
        let info = self.s.details.storage.as_ref();
        let (status, note) = match info {
            None => ("暂时无法读取", "请等待其他操作完成，再刷新状态。"),
            Some(i) => {
                let name = match i.status {
                    ConfigStatus::Loaded => "已加载本机配置",
                    ConfigStatus::Migrated => "已迁移 0.7.4 配置",
                    ConfigStatus::ReadOnly(_) => "版本较高，仅供读取",
                    ConfigStatus::Quarantined => "已保留损坏的配置文件",
                    ConfigStatus::NoSource => "尚未生成配置",
                };
                let note = if matches!(i.status, ConfigStatus::ReadOnly(_)) {
                    "请使用支持该配置版本的程序。"
                } else if i.ticket == 0 {
                    "目录或文件校验未通过，已停用配置操作。"
                } else if i.active() {
                    "恢复或重置前自动备份当前配置，完成后退出。"
                } else {
                    "没有可备份的有效配置。恢复或重置后退出。"
                };
                (name, note)
            }
        };
        let r = self.setting(a, 0, status, note, CONTROL_W);
        self.pill(A(ReloadStorage), r, "刷新状态", false);
        if let Some(i) = info {
            let path = if i.root.chars().count() > 38 {
                format!(
                    "…{}",
                    i.root
                        .chars()
                        .skip(i.root.chars().count() - 37)
                        .collect::<String>()
                )
            } else {
                i.root.clone()
            };
            let r = self.setting(a, 1, "数据目录", &path, CONTROL_W);
            self.pill(A(StoragePath), r, "查看路径", false);
        } else {
            self.unavailable(
                a,
                1,
                "RunDirectory",
                "数据目录",
                "由常驻核心提供。",
                "未读取",
            );
        }
        self.section(z, "settings", "备份与恢复");
        for (row, action, key, title, note, label) in [
            (
                0,
                Backup,
                "Backup",
                "手动备份",
                "只保留一份手动备份，不影响自动备份。",
                "立即备份",
            ),
            (
                1,
                RestoreManual,
                "Manual",
                "手动备份恢复",
                "使用上次手动保存的配置。",
                "恢复手动备份",
            ),
            (
                2,
                RestoreBefore,
                "Before",
                "自动备份恢复",
                "回到上一次重置或恢复前的配置。",
                "恢复自动备份",
            ),
            (
                3,
                Reset,
                "Reset",
                "重置本版配置",
                "重置偏好、布局和自定义方案，保留日志。",
                "恢复默认",
            ),
        ] {
            if info.is_some_and(|i| i.allows(action)) {
                let r = self.setting(z, row, title, note, CONTROL_W);
                self.pill(A(Manage(action)), r, label, false);
            } else {
                let reason = if info.is_some_and(|i| i.ticket != 0)
                    && matches!(action, RestoreManual | RestoreBefore)
                {
                    "暂无备份"
                } else {
                    "不可用"
                };
                self.unavailable(z, row, key, title, note, reason);
            }
        }
    }
    fn storage(&mut self, a: Box2, z: Box2) {
        let d = &self.s.details;
        self.section(a, "settings", "当前存储");
        if self.s.candidate {
            self.local_storage(a, z);
            return;
        }
        let dir = d.run_tag.as_ref().map_or_else(
            || "内存模拟 · 未使用数据目录".into(),
            |tag| format!("隔离目录 · build-out/runs/{tag}"),
        );
        self.log_line("RunDirectory", b(a.x + 18., a.y + 52., a.w - 36., ROW), dir);
        self.section(z, "settings", "重置本版数据");
        self.setting(
            z,
            0,
            "保留范围",
            "模拟重置保留所有配置与文件，不影响其他版本或隔离目录。",
            0.,
        );
        for (card, task, title, label) in [
            (a, Maintenance::Migrate, "数据迁移", "模拟迁移"),
            (z, Maintenance::Reset, "清除数据", "模拟重置"),
        ] {
            if d.confirm == Some(task) {
                let r = self.setting(
                    card,
                    1,
                    title,
                    "请再次确认，仅演示流程，不移动或删除文件。",
                    PAIR_W,
                );
                self.pill(
                    A(Confirm(task)),
                    b(r.x, r.y, CONTROL_W, r.h),
                    "确认操作",
                    true,
                );
                self.pill(
                    A(Cancel),
                    b(r.x + CONTROL_W + PAIR_GAP, r.y, CONTROL_W, r.h),
                    "取消",
                    false,
                );
            } else {
                let note = if d.maintenance == Some(task) {
                    "上次模拟已完成，文件未改动。"
                } else {
                    "仅模拟，不移动或清除文件。"
                };
                let r = self.setting(card, 1, title, note, CONTROL_W);
                self.pill(A(Request(task)), r, label, false);
            }
        }
    }
    fn diagnostics(&mut self, r: Box2, log: Box2, extra: Box2, samples: Box2) {
        let d = &self.s.details;
        self.section(r, "settings", "诊断报告");
        let scope = if !self.s.candidate {
            "隔离模式仅导出三行脱敏样例。"
        } else if d.options.panel.scope == 1 {
            "含标准摘要、本次运行的近期审计和调试记录。"
        } else {
            "含版本、机型和功能状态，不含事件日志。"
        };
        self.setting_menu(r, 0, "导出范围", scope, Scope);
        let status = d.export_status.unwrap_or("选择保存位置后才读取报告。");
        let a = self.setting(r, 1, "导出诊断报告", status, WIDE_CONTROL_W);
        self.pill(A(Report), a, "选择位置并导出", !self.s.candidate);
        self.l.descriptions.push((
            "ExportStatus",
            b(r.x + 18., r.y + 52. + ROW + 37., r.w - 36., 21.),
            status.into(),
        ));
        if self.s.candidate {
            let feedback = self.setting(
                r,
                2,
                "反馈问题",
                "请说明复现步骤。报告由你检查后手动附上。",
                WIDE_CONTROL_W,
            );
            self.pill(A(Feedback), feedback, "在 GitHub 提交 Bug", false);
        } else {
            self.unavailable(
                r,
                2,
                "BugReport",
                "提交 Bug",
                "隔离模式不外发报告或打开浏览器。",
                "不可用",
            );
        }
        self.section(log, "settings", "更新与安装日志");
        if self.s.candidate {
            let installed = self.s.startup_access != StartupAccess::NotInstalled;
            // Keep the visible installed row subscribed so a transfer can turn into a failure.
            self.log_line(
                if installed {
                    "UpdateLog"
                } else {
                    "CandidateUpdate"
                },
                b(log.x + 18., log.y + 52., log.w - 36., ROW),
                if installed && matches!(self.s.community.phase, Phase::Failed | Phase::Retry) {
                    self.s.community.message()
                } else {
                    "暂无更新失败记录。".into()
                },
            );
        } else {
            self.sources(b(log.x + 18., log.y + 52., log.w - 36., ROW));
            self.rule(log.x + 18., log.y + 52. + ROW, log.w - 36.);
            let v = d.update;
            let info = if matches!(
                v.stage,
                Stage::Downloading
                    | Stage::Cancelled
                    | Stage::WaitingExit
                    | Stage::VerificationFailed
            ) {
                format!("{}  {}%", v.message(), v.percent)
            } else {
                v.message().into()
            };
            self.log_line(
                "UpdateLog",
                b(log.x + 18., log.y + 52. + ROW, log.w - 36., ROW),
                format!("模拟记录 · {info}"),
            );
        }
        self.section(extra, "settings", "额外调试日志");
        self.setting_menu(
            extra,
            0,
            "日志等级",
            if !self.s.candidate {
                "隔离模式仅保存偏好，不采集或写入真实日志。"
            } else if d.options.panel.log_level == 0 {
                "已关闭。开启后仅在内存中保留近期调试事件。"
            } else {
                "内存记录中，关闭即清空。仅随完整诊断导出。"
            },
            LogLevel,
        );
        self.setting_menu(extra, 1, "模块过滤", "", Module);
        let off = self.setting(extra, 2, "调试日志", "", CONTROL_W);
        self.pill(A(StopLog), off, "关闭调试日志", false);
        if self.s.candidate {
            return;
        }
        self.section(samples, "settings", "隔离样例调试");
        self.setting_switch(
            samples,
            0,
            "单电源方案样例",
            "模拟设备仅提供一个 Windows 电源方案。",
            Single,
        );
        if matches!(d.update.stage, Stage::Downloading | Stage::WaitingExit) {
            self.unavailable(
                samples,
                1,
                "BusyScenario",
                "更新场景样例",
                d.update.scenario.name(),
                "任务进行中",
            );
        } else {
            let a = self.setting(samples, 1, "更新场景样例", d.scenario.name(), CONTROL_W);
            self.pill(A(Example), a, "切换样例", false);
        }
    }
    fn osd(&mut self, left: Box2, right: Box2) {
        self.section(left, "osd", "显示选项");
        let enabled = self.s.toggles[5];
        let t = self.setting(
            left,
            0,
            "OSD 屏幕悬浮提示",
            "关闭面板后，托盘操作仍会显示提示。",
            SWITCH_W,
        );
        self.toggle(Action::Toggle(5), t.x, t.y + 4., enabled);
        for (i, (name, op)) in [("风格", OsdStyle), ("大小", OsdSize), ("位置", OsdPosition)]
            .into_iter()
            .enumerate()
        {
            self.setting_menu(left, i + 1, name, "", op);
        }
        self.section(right, "osd", "效果预览");
        if enabled {
            self.pill(
                A(TestOsd),
                b(
                    right.x + right.w - 18. - CONTROL_W,
                    right.y + 10.,
                    CONTROL_W,
                    32.,
                ),
                "桌面试弹",
                !self.s.candidate,
            );
        }
        let p = &self.s.details.options.resident;
        let canvas = b(right.x + 18., right.y + 54., right.w - 36., right.h - 106.);
        let c = self.c;
        let hc = self.s.contrast;
        let white = if hc { c.text } else { 0xffffff };
        if hc {
            self.panel(canvas, 12., c.bg, Some(c.edge));
        } else {
            self.l.cmd.push(Cmd::Gradient(
                canvas,
                picker::Gradient::Desktop(self.s.dark),
            ));
            self.l.cmd.push(Cmd::Stroke(
                canvas,
                12.,
                c.edge,
                1.,
                1. / self.l.pixel_scale,
            ));
        }
        self.text(
            "屏幕示意",
            b(canvas.x + 12., canvas.y + canvas.h - 30., 66., 20.),
            0,
            if hc { white } else { 0xb8ffffff },
            0,
        );
        let caption = b(canvas.x, canvas.y + canvas.h + 6., canvas.w, 30.);
        if !enabled {
            self.text("OSD 已关闭", canvas, 1, white, 1);
            let note = "OSD 已关闭；重新开启后显示效果。";
            self.text(note, caption, 0, c.muted, 1);
            self.l
                .descriptions
                .push(("OsdPreview", canvas, note.into()));
            return;
        }
        let scale = [0.8, 1., 1.2, 1.4][p.size];
        let (pad, width, height) = match p.style {
            0 => (0., 126., 40.),
            1 => (15., 173., 44.),
            _ => (10., 154., 44.),
        };
        let w = width * scale;
        let h = height * scale;
        let x = canvas.x
            + if p.position == 0 {
                16.
            } else {
                (canvas.w - w) / 2.
            };
        let y = canvas.y
            + match p.position {
                0 => 16.,
                1 => canvas.h - h - 16.,
                _ => (canvas.h - h) / 2.,
            };
        let badge = b(x, y, w, h);
        // The badge uses one local DIP transform for text, vector glyph and material.
        self.l
            .cmd
            .push(Cmd::Preview(Some(PreviewTransform { x, y, scale })));
        let r = b(0., 0., width, height);
        if !hc {
            match p.style {
                0 => (),
                1 => {
                    self.l.cmd.push(Cmd::Gradient(r, picker::Gradient::Feather));
                    self.panel(
                        b(0., 0., 3., height),
                        1.5,
                        if self.s.dark { 0xf43f5e } else { 0xe11d48 },
                        None,
                    );
                }
                _ => {
                    self.l
                        .cmd
                        .push(Cmd::Translucent(r, height / 2., 0x243145, 156. / 255.));
                    self.l.cmd.push(Cmd::Stroke(
                        r,
                        height / 2.,
                        0xffffff,
                        77. / 255.,
                        1. / (self.l.pixel_scale * scale),
                    ));
                }
            }
        }
        let label = b(pad + 38., 0., 88., height);
        let icon = b(pad, (height - 28.) / 2., 28., 28.);
        if p.style == 0 && !hc {
            self.l
                .cmd
                .push(Cmd::Translucent(icon.shift(0., 1.5), 9., 0x0f172a, 0.22));
            for (dx, dy) in [(0., 1.), (0., 2.), (-1., 1.), (1., 1.)] {
                self.text("Caps 已锁定", label.shift(dx, dy), 1, 0x380f172a, 0)
            }
        }
        let k = icon.w / 34.;
        let ink = if hc { c.text } else { 0xefa6c5 };
        self.panel(icon, 11. * k, if hc { c.card } else { 0x3f3b49 }, None);
        let glyph = icon.inset(7.5 * k);
        self.l.cmd.push(Cmd::Caps(glyph, ink));
        let unit = glyph.w / 24.;
        self.panel(
            b(
                glyph.x + 8.1 * unit,
                glyph.y + 19.1 * unit,
                7.8 * unit,
                1.8 * unit,
            ),
            0.9 * unit,
            ink,
            None,
        );
        self.text("Caps 已锁定", label, 1, white, 0);
        self.l.cmd.push(Cmd::Preview(None));
        let option = |op: ServiceAction| {
            let (labels, i) = op.choices(self.s).unwrap();
            labels[i]
        };
        let summary = format!(
            "{} · {} · {}",
            option(OsdStyle),
            option(OsdSize),
            option(OsdPosition)
        );
        self.text(&summary, caption, 0, c.muted, 1);
        self.l
            .descriptions
            .push(("OsdPreview", badge, format!("Caps 已锁定，{summary}")));
    }
}

#[cfg(test)]
mod tests;
