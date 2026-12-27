use super::*;
use openme_protocol::{
    wire::{StorageOp, StorageState},
    DataAction, StorageInfo,
};

use view::DataDialog;

fn confirmation(info: &StorageInfo, action: DataAction) -> String {
    let verb = match action {
        DataAction::Backup => {
            return if info.manual {
                "用当前配置覆盖上次手动备份？自动备份不受影响。".into()
            } else {
                "将当前配置、布局和自定义方案备份到本机？".into()
            }
        }
        DataAction::Reset => "将设置偏好、面板布局和自定义方案恢复为默认值",
        DataAction::RestoreManual => "从手动备份恢复设置偏好、面板布局和自定义方案",
        DataAction::RestoreBefore => "恢复上次操作前的设置偏好、面板布局和自定义方案",
    };
    let backup = if info.active() {
        "当前配置将成为新的自动备份，替换原自动备份。"
    } else {
        "当前没有可备份的有效配置，已有备份将保留。"
    };
    format!("{verb}？\n\n{backup}日志、设备安全记录和 Windows 自启任务将保留。\n\n操作完成后 Open-Me 将正常退出。下次启动时生效。")
}

impl App {
    pub(crate) async unsafe fn load_storage(&mut self) {
        self.state.details.storage = match link::storage(&mut self.host, StorageOp::Inspect).await {
            Ok(StorageState::Info(info)) => Some(info),
            Ok(_) => None,
            Err(_) => {
                self.disconnected();
                None
            }
        };
    }

    pub(super) unsafe fn data_dialog(&mut self, dialog: DataDialog) -> Result<()> {
        self.state.menu = None;
        self.state.hover = None;
        self.state.notice = None;
        self.state.focus = Action::Service(DialogClose);
        self.state.details.data_dialog = Some(dialog);
        self.render(1)
    }

    pub(super) async unsafe fn storage_action(&mut self, op: ServiceAction) -> Result<()> {
        if !self.state.candidate {
            return Ok(());
        }
        if op == DialogClose {
            if let Some(dialog) = self.state.details.data_dialog.take() {
                if dialog.exit {
                    self.exit = Some("tray");
                    return Ok(());
                }
                self.state.hover = None;
                self.state.focus = Action::Service(dialog.return_to);
                return self.render(1);
            }
            return Ok(());
        }
        if self.state.page != Page::Storage {
            return Ok(());
        }
        if op == ReloadStorage {
            self.load_storage().await;
            return self.render(1);
        }
        let Some(info) = self.state.details.storage.clone() else {
            return Ok(());
        };
        let dir = format!("{}\\maintenance\\config-backups", info.root);
        if let OpenFolder(target) = op {
            use openme_protocol::{OpenResult, OpenTarget};
            if !self
                .state
                .details
                .data_dialog
                .as_ref()
                .is_some_and(|d| d.return_to == StoragePath && d.confirm.is_none() && !d.exit)
            {
                return Ok(());
            }
            let path = match target {
                OpenTarget::DataRoot => info.root,
                OpenTarget::ConfigDir => format!("{}\\data", info.root),
                OpenTarget::BackupDir => dir,
                OpenTarget::PluginsDir => format!("{}\\plugins", info.root),
                OpenTarget::GitHubIssues => return Ok(()),
            };
            let title = match link::open_target(&mut self.host, target).await {
                Ok(OpenResult::Accepted) => return Ok(()),
                Ok(OpenResult::Missing) => "备份目录尚未创建",
                Ok(OpenResult::Unconfirmed) => "未确认目录是否打开",
                Ok(OpenResult::Failed) => "未能打开目录",
                Err(_) => {
                    self.disconnected();
                    return Ok(());
                }
            };
            return self.data_dialog(DataDialog {
                title,
                rows: vec![("目录位置", path)],
                picture: None,
                return_to: ReloadStorage,
                confirm: None,
                exit: false,
            });
        }
        if op == StoragePath {
            return self.data_dialog(DataDialog {
                title: "本机存储位置",
                rows: vec![
                    ("数据目录", info.root.clone()),
                    (
                        "配置文件",
                        format!("{}\\data\\openme-config.json", info.root),
                    ),
                    ("备份目录", dir),
                ],
                picture: None,
                return_to: op,
                confirm: None,
                exit: false,
            });
        }
        if let Manage(action) = op {
            if !info.allows(action) {
                return Ok(());
            }
            let question = confirmation(&info, action);
            let labels = ["即将执行", "保留范围", "完成后"];
            let rows = labels
                .into_iter()
                .zip(question.split("\n\n").map(str::to_owned))
                .collect();
            return self.data_dialog(DataDialog {
                title: match action {
                    DataAction::Backup => "手动备份",
                    DataAction::RestoreManual => "恢复手动备份",
                    DataAction::RestoreBefore => "恢复自动备份",
                    DataAction::Reset => "重置本版配置",
                },
                rows,
                picture: None,
                return_to: op,
                confirm: Some((action, self.host.session.snapshot().revision.0, info.ticket)),
                exit: false,
            });
        }
        if op != DialogAccept {
            return Ok(());
        }
        let Some((action, revision, ticket)) = self
            .state
            .details
            .data_dialog
            .as_mut()
            .and_then(|d| d.confirm.take())
        else {
            return Ok(());
        };
        let request = StorageOp::Confirm {
            revision: openme_protocol::Revision(revision),
            ticket,
            action,
        };
        let mut exit = false;
        let (title, rows) = match link::storage(&mut self.host, request).await {
            Err(_) => {
                self.disconnected();
                return Ok(());
            }
            Ok(StorageState::ExitRequired {
                backed_up,
                verified,
            }) => {
                exit = true;
                self.presented = None;
                self.reads.clear();
                self.stop_update_timer();
                let (title, mut rows) = if !verified {
                    (
                        "配置核验未完成",
                        vec![("请保留备份目录中的全部文件并检查配置", dir)],
                    )
                } else if backed_up {
                    (
                        "配置已更新",
                        vec![("原配置已自动备份", format!("{dir}\\before-change.json"))],
                    )
                } else {
                    (
                        "配置已更新",
                        vec![("自动备份", "此前没有有效配置，未生成新的自动备份。".into())],
                    )
                };
                rows.push((
                    "退出 Open-Me",
                    "关闭此提示后程序将退出。下次启动时重新加载配置。".into(),
                ));
                (title, rows)
            }
            Ok(StorageState::Saved) => (
                "手动备份已保存",
                vec![("备份文件", format!("{dir}\\manual.json"))],
            ),
            Ok(StorageState::Busy) => (
                "暂时无法操作",
                vec![("其他操作正在进行", "请稍后刷新状态。".into())],
            ),
            Ok(StorageState::Stale) => (
                "配置或备份已变化",
                vec![("操作已取消", "请重新核对配置和备份。".into())],
            ),
            _ => (
                "未能完成操作",
                vec![(
                    "请检查存储位置",
                    "请检查目录权限、备份文件和可用空间。".into(),
                )],
            ),
        };
        if !exit {
            self.load_storage().await;
        }
        self.data_dialog(DataDialog {
            title,
            rows,
            picture: None,
            return_to: ReloadStorage,
            confirm: None,
            exit,
        })
    }
}
