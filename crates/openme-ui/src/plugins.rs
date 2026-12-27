use super::*;
#[cfg(feature = "candidate")]
use openme_protocol::wire::{NativePluginOp as Op, NativePluginState};
#[cfg(not(feature = "candidate"))]
use openme_protocol::{Digest, PageKind, PagePayload, PluginEdit, MAX_PARTS, THEME};
use view::PluginControl::{self, *};
impl App {
    #[cfg(feature = "candidate")]
    pub(super) async unsafe fn load_plugins(&mut self) -> bool {
        let revision = self.host.session.snapshot().revision;
        if self.native_request(Op::Inspect { revision }).await.is_err() {
            self.disconnected();
            return false;
        }
        true
    }

    #[cfg(not(feature = "candidate"))]
    pub(super) async unsafe fn load_plugins(&mut self) -> bool {
        let mut list = vec![];
        for part in 0..MAX_PARTS {
            let Ok(PagePayload::Plugins { items, more }) =
                link::page(&mut self.host, PageKind::Plugins, part).await
            else {
                break;
            };
            list.extend(items);
            if !more {
                self.state.details.catalogue = list;
                return true;
            }
        }
        self.state.details.catalogue.clear();
        self.disconnected();
        false
    }
    pub(super) async unsafe fn plugin_action(&mut self, op: PluginControl) -> Result<()> {
        if self.active != 1 || self.state.page != Page::Plugins {
            return Ok(());
        }
        #[cfg(feature = "candidate")]
        return self.native_action(op).await;
        #[cfg(not(feature = "candidate"))]
        return self.isolated_action(op).await;
    }

    #[cfg(not(feature = "candidate"))]
    async unsafe fn isolated_action(&mut self, op: PluginControl) -> Result<()> {
        let id = op.id();
        let d = &self.state.details;
        let Some(row) = d
            .catalogue
            .iter()
            .find(|r| r.id == id && r.digest == Digest::Verified)
        else {
            return Ok(());
        };
        let edit = match op {
            Enabled(_) => PluginEdit::Enable(id, !row.access.enabled),
            Grant(_) => PluginEdit::Grant(id, !row.access.granted),
            Theme(_) if row.capabilities & THEME != 0 => {
                let Some(lease) = row.lease else {
                    return Ok(());
                };
                if d.plugins.prefs.theme == Some(id) {
                    PluginEdit::Builtin
                } else {
                    PluginEdit::ApplyTheme(lease)
                }
            }
            _ => return Ok(()),
        };
        submit(&mut self.host, &mut self.state, Command::Plugin(edit)).await;
        if !self.load_plugins().await {
            return Ok(());
        }
        self.render(1)
    }

    #[cfg(feature = "candidate")]
    async unsafe fn native_request(&mut self, op: Op) -> openme_protocol::Checked<()> {
        let response = link::native_plugins(&mut self.host, op).await?;
        self.project_current();
        let d = &mut self.state.details;
        if let NativePluginState::Info {
            revision,
            items,
            active_theme,
            rejected,
            duplicates,
        } = response
        {
            d.native_revision = revision.0;
            d.native_catalogue = items;
            d.active_theme = active_theme;
            d.native_scan_error = if rejected + duplicates > 0 {
                Some(format!(
                    "未收录 {} 个包 · 校验失败 {} · 标识重复 {}",
                    rejected + duplicates,
                    rejected,
                    duplicates
                ))
            } else {
                None
            };
        } else {
            d.native_catalogue.clear();
            d.native_scan_error = Some(
                match response {
                    NativePluginState::Busy => "当前有操作进行中，请稍后刷新",
                    NativePluginState::Stale => "插件或面板状态已变化，请刷新",
                    _ => "无法读取或保存插件状态，请检查目录后刷新",
                }
                .into(),
            );
        }
        self.update_settings();
        Ok(())
    }
    #[cfg(feature = "candidate")]
    async unsafe fn native_action(&mut self, op: PluginControl) -> Result<()> {
        let revision = self.host.session.snapshot().revision;
        let request = match op {
            Refresh => Op::Refresh { revision },
            NativeGrantCancel | NativeOpenDismiss => {
                let pending = self.state.native_grant_pending.take();
                let index = self
                    .state
                    .details
                    .native_catalogue
                    .iter()
                    .position(|item| Some(item) == pending.as_ref());
                self.state.native_open_failure = None;
                self.state.focus = Action::Plugin(if op == NativeOpenDismiss {
                    Open
                } else if let Some(i) = index {
                    NativeEnabled(i)
                } else {
                    Refresh
                });
                return self.render(1);
            }
            NativeGrantConfirm => {
                let Some(item) = self.state.native_grant_pending.take() else {
                    return Ok(());
                };
                self.state.focus = Action::Plugin(Refresh);
                let position = self
                    .state
                    .details
                    .native_catalogue
                    .iter()
                    .position(|v| v == &item);
                let Some(index) =
                    position.filter(|_| revision.0 == self.state.details.native_revision)
                else {
                    self.state.details.native_scan_error =
                        Some("插件或面板状态已变化，请刷新后重新授权".into());
                    return self.render(1);
                };
                self.state.focus = Action::Plugin(NativeEnabled(index));
                Op::GrantAndApply {
                    revision,
                    plugin_id: item.plugin_id,
                    digest: item.digest,
                }
            }
            Open => {
                if self.state.details.storage.is_none() {
                    if let Ok(openme_protocol::wire::StorageState::Info(info)) =
                        link::storage(&mut self.host, openme_protocol::wire::StorageOp::Inspect)
                            .await
                    {
                        self.state.details.storage = Some(info);
                    }
                }
                match link::open_target(&mut self.host, openme_protocol::OpenTarget::PluginsDir)
                    .await
                {
                    Ok(openme_protocol::OpenResult::Accepted) => {}
                    Ok(_) | Err(_) => {
                        let path = self
                            .state
                            .details
                            .storage
                            .as_ref()
                            .map(|storage| format!("{}\\plugins", storage.root))
                            .unwrap_or_else(|| "数据根目录\\plugins".to_owned());
                        self.state.native_open_failure = Some(path);
                        self.state.focus = Action::Plugin(NativeOpenDismiss);
                    }
                }
                return self.render(1);
            }

            NativeEnabled(index) => {
                let Some(item) = self.state.details.native_catalogue.get(index).cloned() else {
                    return Ok(());
                };
                if item.class != openme_protocol::PluginPackageClass::StaticTheme {
                    return Ok(());
                }
                if !item.granted {
                    self.state.native_grant_pending = Some(item);
                    self.state.keyboard = true;
                    self.state.focus = Action::Plugin(NativeGrantCancel);
                    return self.render(1);
                }
                Op::SetEnabled {
                    revision,
                    plugin_id: item.plugin_id,
                    digest: item.digest,
                    enabled: !item.active,
                }
            }
            _ => return Ok(()),
        };
        if self.native_request(request).await.is_err() {
            self.disconnected();
            return Ok(());
        }
        self.render(1)
    }
}
