use super::*;
use openme_model::power::{Policy, PolicyKey};

const GAP: f32 = 16.;
const TWO_COLUMNS: f32 = 2. * 320. + GAP;
const HEALTH_HEIGHT: f32 = 268.;
const SUPPLY_HEIGHT: f32 = 314.;
const GROUP_HEIGHT: f32 = 248.;
fn columns(x: f32, y: f32, w: f32, h: f32) -> [Box2; 2] {
    let wide = w >= TWO_COLUMNS;
    let r = b(x, y, if wide { (w - GAP) / 2. } else { w }, h);
    [
        r,
        if wide {
            r.shift(r.w + GAP, 0.)
        } else {
            r.shift(0., h + GAP)
        },
    ]
}
pub(super) fn height(page: Page, w: f32) -> f32 {
    let r = if page == Page::Power {
        columns(0., HEALTH_HEIGHT + GAP, w, SUPPLY_HEIGHT)[1]
    } else {
        columns(0., 116., w, GROUP_HEIGHT)[1]
    };
    r.y + r.h
}
impl Ui<'_> {
    fn battery_health(&mut self, x: f32, y: f32, w: f32) {
        let c = self.c;
        let s = self.s;
        self.section(
            b(x, y, w, HEALTH_HEIGHT),
            "battery",
            self.s.wording("电池健康", "电池健康 · 充电上限"),
        );
        let col = ((w - 36. - GAP) * 0.5).max(0.);
        let top = y + 54.;
        let height = HEALTH_HEIGHT - 54. - 18.;
        self.panel(b(x + w * 0.5 - 0.5, top, 1., height), 0., c.edge, None);

        let row = (height - 16.) / 3.;
        for (i, (title, note, percent)) in [
            ("长效模式", "经常使用电池", 100),
            ("平衡模式", "兼顾便携与桌面", 80),
            ("工作站模式", "长期连接适配器", 60),
        ]
        .into_iter()
        .enumerate()
        {
            let r = b(x + 18., top + (row + 8.) * i as f32, col, row);
            let selected = s.limit == Some(2 - i);
            self.button(Action::Limit(2 - i), r, selected);
            let label = b(r.x + 12., r.y + 7., (r.w - 84.).max(0.), 22.);
            self.text(
                title,
                label,
                2,
                if s.can_charge() { c.text } else { c.muted },
                0,
            );
            self.text(note, label.shift(0., 23.), 0, c.muted, 0);
            self.text(
                format!("{percent}%"),
                b(r.x + col - 64., r.y, 52., row),
                4,
                if selected { c.accent } else { c.text },
                2,
            );
        }
        self.battery_status(b(x + 18. + col + GAP, top, col, height));
    }

    fn battery_status(&mut self, area: Box2) {
        let c = self.c;
        let s = self.s;
        // Reserve the text stack and its gap before fitting the 160 x 50 picture.
        const COPY: f32 = 104.;
        const SPACE: f32 = 12.;
        let scale = ((area.w - 32.).min(220.) / 160.)
            .min((area.h - COPY - SPACE) / 50.)
            .max(0.);
        let px = area.x + (area.w - 160. * scale) * 0.5;
        let py = area.y + (area.h - 50. * scale - SPACE - COPY) * 0.5;
        let picture = |x: f32, y: f32, w: f32, h: f32| {
            b(px + x * scale, py + y * scale, w * scale, h * scale)
        };
        // Nested fills give the shell a scaled 2-unit stroke without changing other panels.
        let shell = picture(1., 1., 150., 48.);
        self.panel(shell, 6. * scale, c.muted, None);
        self.panel(shell.inset(2. * scale), 4. * scale, c.card, None);
        self.panel(picture(154., 17., 5., 16.), 2. * scale, c.muted, None);

        let bar = picture(6., 6., 140., 38.);
        let copy_y = py + 50. * scale + SPACE;
        let line = |dy, h| b(area.x, copy_y + dy, area.w, h);
        let value = line(22., 34.);
        let source = line(60., 20.);
        if [bar, value, source]
            .into_iter()
            .any(|slot| self.l.visible(slot))
        {
            self.l.demand = Demand(Demand::BATTERY);
        }
        self.l.live.push((self.l.cmd.len(), Field::Charge));
        self.l.cmd.push(Cmd::Charge(
            bar,
            ChargeStyle::Detail { scale },
            s.readings.battery,
        ));
        self.text("剩余电量", line(0., 20.), 0, c.muted, 1);
        self.live_text(Field::Battery, value, 3, c.text, 1);
        self.live_text(Field::Plugged, source, 0, c.muted, 1);
        self.text(
            format!("限充回读 {}  {}", s.limit_label(), s.charge_status),
            line(84., 20.),
            0,
            c.muted,
            1,
        );
    }

    pub(super) fn power(&mut self, x: f32, y: f32, w: f32) {
        let s = self.s;
        self.battery_health(x, y, w);
        let [left, right] = columns(x, y + HEALTH_HEIGHT + GAP, w, SUPPLY_HEIGHT);
        self.section(left, "power", "供电与性能");
        for (i, p) in s.details.power.supply.into_iter().enumerate() {
            let (label, note, reason) = [
                (
                    "关机 USB 供电",
                    "关机或休眠时为外部设备供电。",
                    self.s
                        .wording("此模拟机型未开放 USB 供电控制。", "暂不支持 USB 供电控制。"),
                ),
                (
                    "来电自动开机",
                    "接入电源后自动启动。",
                    self.s
                        .wording("此模拟机型没有来电启动回读。", "暂不支持来电启动回读。"),
                ),
                (
                    "高性能电源模式",
                    if s.candidate {
                        "随性能档位联动 Windows 电源模式。"
                    } else {
                        "随性能档位联动的模拟偏好。"
                    },
                    "当前不可用。",
                ),
                (
                    "睡眠时进入办公模式",
                    self.s.wording(
                        "唤醒后恢复此前档位的模拟偏好。",
                        "睡眠或休眠前临时切换，唤醒后按供电恢复。",
                    ),
                    self.s
                        .wording("此模拟机型未开放睡眠档位控制。", "暂不支持睡眠档位控制。"),
                ),
            ][i];
            self.policy_row(
                b(left.x, left.y + 53. + 62. * i as f32, left.w, 60.),
                p,
                label,
                note,
                reason,
            );
        }
        self.section(right, "awake", "睡眠与系统策略");
        let row = |n: f32| b(right.x, right.y + 53. + 62. * n, right.w, 60.);
        let power = &s.details.power;
        self.row(
            row(0.),
            "智能睡眠守护",
            &if s.details.power_unconfirmed {
                "状态未确认，请刷新电源方案".into()
            } else {
                summary(power)
            },
            Action::Go(Page::Sleep),
            None,
            "",
        );
        let multi = s.candidate || power.plans.len() > 1;
        if multi {
            self.row(
                row(1.),
                "Windows 基础电源方案",
                &format!("当前方案 · {}", power.active_name()),
                Action::Go(Page::Settings),
                None,
                "",
            );
        }
        self.row(
            row(if multi { 2. } else { 1. }),
            "防休眠",
            self.s.wording(
                "仅保存模拟状态，不改变系统休眠行为。",
                "保持系统和屏幕唤醒，退出后恢复。",
            ),
            Action::Toggle(7),
            Some(s.toggles[7]),
            "",
        );
        self.row(
            row(if multi { 3. } else { 2. }),
            "关闭屏幕",
            self.s
                .wording("仅模拟操作，不改变屏幕状态。", "仅关闭屏幕，输入后恢复。"),
            Action::Toggle(8),
            None,
            "息屏",
        );
    }
    fn policy_row(&mut self, r: Box2, p: Policy, title: &'static str, note: &str, reason: &str) {
        let c = self.c;
        let action = Action::Power(p.key);
        let stale = self.s.details.power_unconfirmed
            && (p.supported || p.key == PolicyKey::Master || PolicyKey::SLEEP.contains(&p.key));
        let unsupported = self.s.windows_panel() && p.key == PolicyKey::Link;
        if stale || !p.supported || unsupported {
            let status = if stale { "未确认" } else { "不支持" };
            let reason = if stale {
                "请在设置页刷新电源方案。"
            } else {
                reason
            };
            self.l
                .descriptions
                .push((title, r, format!("{title}，{status}，{reason}")));
            self.text(
                title,
                b(r.x + 18., r.y + 6., r.w - 108., 22.),
                1,
                c.muted,
                0,
            );
            self.text(
                status,
                b(r.x + r.w - 88., r.y + 6., 70., 22.),
                5,
                c.muted,
                2,
            );
            self.text(
                reason,
                b(r.x + 18., r.y + 29., r.w - 36., 20.),
                0,
                c.muted,
                0,
            );
        } else if let Some(on) = p.enabled {
            self.row(r, title, note, action, Some(on), "");
        } else {
            self.row(r, title, "接电与电池设置不一致。", action, None, "统一开启");
        }
    }
    pub(super) fn sleep(&mut self, x: f32, y: f32, w: f32) {
        let p = &self.s.details.power;
        self.section(b(x, y, w, 100.), "awake", "背包防烫模式");
        let plan = if self.s.details.power_unconfirmed {
            "当前方案未确认".into()
        } else {
            format!("当前 Windows 电源计划 · {}", p.active_name())
        };
        let area = b(x + 200., y + 12., w - 218., 30.);
        self.text(&plan, area, 1, self.c.text, 2);
        self.l.descriptions.push(("SleepPlan", area, plan));
        self.policy_row(
            b(x, y + 43., w, 54.),
            p.master(),
            "智能睡眠守护",
            &if self.s.candidate {
                format!(
                    "{} · 仅作用于支持项，关闭写默认关闭值，不恢复自定义值",
                    summary(p)
                )
            } else {
                summary(p)
            },
            "当前方案未提供可切换的睡眠策略。",
        );
        for (col, r) in columns(x, y + 116., w, GROUP_HEIGHT)
            .into_iter()
            .enumerate()
        {
            let (icon, title) = if col == 0 {
                ("awake", "网络与应用")
            } else {
                ("power", "休眠与唤醒")
            };
            self.section(r, icon, title);
            for j in 0..3 {
                let k = col * 3 + j;
                let (title, note) = [
                    ("待机断开网络连接", "减少待机联网唤醒。"),
                    ("阻止离开模式", "避免应用在待机时持续运行。"),
                    ("忽略阻止待机请求", "管理应用的系统待机请求。"),
                    ("禁用 RTC 唤醒", "限制定时任务自动唤醒。"),
                    ("ACPI 深度睡眠", "仅确认当前电源方案的设置值。"),
                    ("30 分钟转休眠", "仅将电池侧休眠时间设为 30 分钟。"),
                ][k];
                self.policy_row(
                    b(r.x, r.y + 51. + 62. * j as f32, r.w, 60.),
                    p.sleep[k],
                    title,
                    note,
                    if p.sleep[k].key == PolicyKey::Hibernate30m {
                        "当前方案未提供电池休眠时间。"
                    } else {
                        "当前方案未提供完整的接电与电池策略。"
                    },
                );
            }
        }
    }
}
fn summary(p: &openme_model::power::PowerSnapshot) -> String {
    let (on, total) = p.counts();
    if total == 0 {
        "当前方案未提供可切换的睡眠策略。".into()
    } else {
        format!("已开启 {on} 项 / 支持 {total} 项")
    }
}
