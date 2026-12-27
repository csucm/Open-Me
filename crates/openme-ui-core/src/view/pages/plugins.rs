use super::*;
use openme_model::plugins::{Digest, PluginId, THEME};
use Action::Plugin as A;
use PluginControl::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginControl {
    Enabled(PluginId),
    Grant(PluginId),
    Theme(PluginId),
    Refresh,
    Open,
    NativeEnabled(usize),
    NativeGrantConfirm,
    NativeGrantCancel,
    NativeOpenDismiss,
}
impl PluginControl {
    pub fn id(self) -> PluginId {
        match self {
            Enabled(id) | Grant(id) | Theme(id) => id,
            _ => PluginId::Unverified,
        }
    }
    pub fn label(self, d: &Details) -> String {
        let id = self.id();
        let op = match self {
            Refresh => return "刷新插件目录".into(),
            Open => return "打开插件目录".into(),
            NativeEnabled(i) => {
                return d
                    .native_catalogue
                    .get(i)
                    .map(|item| format!("静态主题 · {}", item.name))
                    .unwrap_or_else(|| "插件不可用".into())
            }
            NativeGrantConfirm => return "确认授权并启用主题".into(),
            NativeGrantCancel => return "取消原生主题包授权".into(),
            NativeOpenDismiss => return "关闭插件目录提示".into(),
            Enabled(_) => "启用",
            Grant(_) if d.plugins.prefs.access(id).granted => "撤销授权",
            Grant(_) => "授权声明的能力",
            Theme(_) if d.plugins.prefs.theme == Some(id) => "恢复内置主题",
            Theme(_) => "应用原生主题",
        };
        format!("{op} · {}", id.name())
    }
}
const NATIVE_STRIDE: f32 = 132.;
const STRIDE: f32 = 152.;
pub(super) fn height(d: &Details, candidate: bool) -> f32 {
    if !candidate {
        return d.catalogue.len().max(1) as f32 * STRIDE - 12.;
    }
    d.native_catalogue.len().max(1) as f32 * NATIVE_STRIDE
        + 32.
        + if d.native_scan_error.is_some() {
            80.
        } else {
            0.
        }
}
impl Ui<'_> {
    pub(super) fn plugins_page(&mut self, x: f32, y: f32, w: f32) {
        let d = &self.s.details;
        if self.s.candidate {
            self.native_plugins_page(x, y, w);
            return;
        }
        if d.catalogue.is_empty() {
            self.section(b(x, y, w, 104.), "plugins", "隔离目录暂不可用");
            return;
        }
        for (i, item) in d.catalogue.iter().enumerate() {
            let y = y + i as f32 * STRIDE;
            let id = item.id;
            let ok = item.digest == Digest::Verified;
            let theme = item.capabilities & THEME != 0;
            self.section(b(x, y, w, 140.), "plugins", &item.name);
            let right = x + w - 18.;
            let status = if ok {
                "包摘要已验证"
            } else {
                "摘要不符 · 禁止启用和授权"
            };
            let caps = if theme {
                "只读磁贴、原生主题"
            } else {
                "只读磁贴"
            };
            let lease = item.lease.map_or_else(
                || "无有效租约".to_owned(),
                |t| format!("租约第 {} 代", t.epoch),
            );
            let state = if item.access.granted {
                "已授权"
            } else {
                "未授权"
            };
            let text = format!("{status}    ·    {caps}");
            self.text(&text, b(x + 18., y + 51., w - 36., 24.), 1, self.c.muted, 0);
            self.text(
                format!("{state}    ·    {lease}"),
                b(x + 18., y + 87., w - 286., 34.),
                1,
                self.c.text,
                0,
            );
            self.l.descriptions.push((
                match id {
                    PluginId::Mint => "PluginInfo.Mint",
                    PluginId::Iris => "PluginInfo.Iris",
                    PluginId::Notes => "PluginInfo.Notes",
                    PluginId::Unverified => "PluginInfo.Unverified",
                },
                b(x + 18., y + 14., w - 178., 60.),
                format!("{}，{text}，{state}，{lease}", item.name),
            ));
            if !ok {
                continue;
            }
            self.text("启用", b(right - 92., y + 14., 42., 25.), 1, self.c.text, 0);
            self.toggle(A(Enabled(id)), right - 40., y + 14., item.access.enabled);
            self.pill(
                A(Grant(id)),
                b(right - 104., y + 87., 104., 34.),
                if item.access.granted {
                    "撤销授权"
                } else {
                    "授权"
                },
                false,
            );
            if item.lease.is_some() && theme {
                let applied = d.plugins.prefs.theme == Some(id);
                self.pill(
                    A(Theme(id)),
                    b(right - 234., y + 87., 120., 34.),
                    if applied {
                        "恢复内置主题"
                    } else {
                        "应用主题"
                    },
                    applied,
                );
            }
        }
    }

    fn native_plugins_page(&mut self, x: f32, y: f32, w: f32) {
        let d = &self.s.details;
        self.pill(A(Refresh), b(x, y, 112., 34.), "刷新", false);
        self.pill(A(Open), b(x + 120., y, 132., 34.), "打开插件目录", false);
        let mut y = y + 44.;
        if let Some(error) = &d.native_scan_error {
            let card = b(x, y, w, 68.);
            self.section(card, "plugins", error);
            self.l
                .descriptions
                .push(("PluginScan", card, error.clone()));
            y += 80.;
        } else if d.native_catalogue.is_empty() {
            self.section(
                b(x, y, w, 104.),
                "plugins",
                "目录为空。打开插件目录放入插件包，然后刷新。",
            );
        }
        for (i, item) in d.native_catalogue.iter().enumerate() {
            let y = y + i as f32 * NATIVE_STRIDE;
            let card = b(x, y, w, NATIVE_STRIDE - 12.);
            let c = self.c;
            self.panel(card, 17., c.card, Some(c.edge));
            self.icon("plugins", x + 17., y + 15., 24., false, true);
            self.text(&item.name, b(x + 50., y + 11., w - 128., 32.), 4, c.text, 0);
            let status = match item.class {
                openme_model::PluginPackageClass::StaticTheme if item.active => {
                    "已启用 · 主题已应用"
                }
                openme_model::PluginPackageClass::StaticTheme if item.granted => {
                    "已关闭 · 可随时重新启用"
                }
                openme_model::PluginPackageClass::StaticTheme => "静态主题 · 首次启用需授权",
                openme_model::PluginPackageClass::CodePackage => "待运行环境（第一步不执行）",
                openme_model::PluginPackageClass::Invalid => "校验失败",
            };
            let meta = format!(
                "{status}    ·    v{}    ·    SHA-256 {}",
                item.version,
                item.digest.chars().take(12).collect::<String>()
            );
            let detail = [item.author.as_deref(), item.description.as_deref()]
                .into_iter()
                .flatten()
                .filter(|v| !v.is_empty())
                .map(|v| {
                    if v.contains(['/', '\\', ':', '@']) {
                        "已隐藏个人信息".into()
                    } else {
                        v.chars().take(60).collect::<String>()
                    }
                })
                .collect::<Vec<_>>()
                .join(" · ");
            self.text(&meta, b(x + 18., y + 48., w - 36., 24.), 1, self.c.muted, 0);
            self.text(
                &detail,
                b(x + 18., y + 78., w - 36., 24.),
                1,
                self.c.text,
                0,
            );
            self.l.descriptions.push((
                "NativePluginInfo",
                b(x + 18., y + 14., w - 36., 88.),
                format!("{}，{meta}，{detail}", item.name),
            ));
            if item.class == openme_model::PluginPackageClass::StaticTheme {
                self.toggle(A(NativeEnabled(i)), x + w - 60., y + 16., item.active);
            }
        }
    }

    pub(crate) fn native_plugin_modal(&mut self, w: f32, h: f32) {
        self.l.actions.clear();
        self.l.descriptions.clear();
        self.l.footer = 0.;
        self.l.max_scroll = 0.;
        let c = self.s.palette_for(3);
        let x = (w - 430.) / 2.;
        let y = (h - 232.) / 2.;
        let card = b(x, y, 430., 232.);
        if !self.s.contrast {
            self.l
                .cmd
                .push(Cmd::Translucent(b(0., 0., w, h), 0., 0x101620, 0.36));
            self.ambient_shadow(card, 14., false);
        }
        self.panel(
            card,
            14.,
            c.card,
            Some(if self.s.contrast { c.text } else { c.edge }),
        );
        if let Some(item) = &self.s.native_grant_pending {
            self.text(
                "确认原生主题包授权",
                b(x + 18., y + 16., 394., 28.),
                2,
                c.text,
                1,
            );
            self.text(
                format!("{} · {}", item.name, item.version),
                b(x + 18., y + 50., 394., 24.),
                1,
                c.text,
                1,
            );
            for (i, line) in [
                item.digest.chars().take(32).collect::<String>(),
                item.digest.chars().skip(32).collect(),
            ]
            .iter()
            .enumerate()
            {
                self.text(
                    line,
                    b(x + 18., y + 75. + i as f32 * 20., 394., 20.),
                    0,
                    c.muted,
                    1,
                );
            }
            self.text(
                "以上为 SHA-256 摘要，仅授予 ui.theme",
                b(x + 18., y + 122., 394., 24.),
                1,
                c.text,
                1,
            );
            for (confirm, r) in [
                (true, b(x + 18., y + 164., 180., 40.)),
                (false, b(x + 232., y + 164., 180., 40.)),
            ] {
                let action = if confirm {
                    A(NativeGrantConfirm)
                } else {
                    A(NativeGrantCancel)
                };
                self.button(action, r, confirm);
                self.text(
                    if confirm { "授权并启用" } else { "取消" },
                    r,
                    2,
                    if confirm { c.accent } else { c.text },
                    1,
                );
                if self.s.keyboard && self.s.focus == action {
                    self.l.cmd.push(Cmd::Stroke(
                        r.inset(-2.),
                        10.,
                        if self.s.contrast { c.text } else { c.accent },
                        1.,
                        2.,
                    ));
                }
            }
        } else if let Some(path) = self.s.native_open_failure.as_deref() {
            self.text(
                "无法打开插件目录",
                b(x + 18., y + 18., 394., 28.),
                2,
                c.text,
                1,
            );
            self.text(
                "请手动打开以下路径",
                b(x + 18., y + 56., 394., 24.),
                1,
                c.muted,
                1,
            );
            self.text(path, b(x + 18., y + 88., 394., 48.), 0, c.text, 1);
            let action = A(NativeOpenDismiss);
            let r = b(x + 250., y + 164., 162., 40.);
            self.button(action, r, false);
            self.text("关闭", r, 2, c.text, 1);
            if self.s.keyboard && self.s.focus == action {
                self.l.cmd.push(Cmd::Stroke(
                    r.inset(-2.),
                    10.,
                    if self.s.contrast { c.text } else { c.accent },
                    1.,
                    2.,
                ));
            }
        }
    }
}
