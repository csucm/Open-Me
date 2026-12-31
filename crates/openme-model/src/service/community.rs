use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum CommunityOp {
    Wake,
    Check,
    Poll,
    Download(String),
    Cancel,
    Skip(String),
    Repository,
    Releases,
}
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum CommunityPhase {
    #[default]
    Idle,
    Checking,
    Latest,
    Available,
    Downloading,
    Cancelling,
    Cancelled,
    Failed,
    Retry,
    Preparing,
    Saving,
    Verified,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum UpdateError {
    Network,
    Catalog,
    Changed,
    Integrity,
    Storage,
    Identity,
    Protocol,
    Timeout,
    Exit,
    Launch,
    Busy,
}
impl UpdateError {
    pub fn message(self) -> &'static str {
        use UpdateError::*;
        match self {
            Network => "连接更新源失败，请检查网络后重试。",
            Catalog => "发布信息不完整，请稍后再检查。",
            Changed => "发布版本已变化，请重新检查更新。",
            Integrity => "安装包校验失败，未启动安装。请重新下载。",
            Storage => "无法安全读写更新文件，请检查存储空间和权限。",
            Identity => "安装位置或账户验证失败，请从发布页手动更新。",
            Protocol => "更新器连接已断开，请重试。",
            Timeout => "更新等待超时，请重试。",
            Exit => "主程序未正常退出，已停止安装。",
            Launch => "上次未能打开安装向导，请重新检查更新或打开发布页。",
            Busy => "正在等待设备操作或刷新率试用结束，可取消本次安装。",
        }
    }
}
#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Community {
    pub phase: CommunityPhase,
    pub key: String,
    pub notes: String,
    pub percent: u8,
    pub size: u64,
    pub downloaded: u64,
    pub error: Option<UpdateError>,
    pub notes_truncated: bool,
    pub skipped: bool,
    pub manual: bool,
    pub silent: bool,
    pub sequence: u64,
}
impl Community {
    pub fn busy(&self) -> bool {
        use CommunityPhase::*;
        matches!(
            self.phase,
            Checking | Downloading | Cancelling | Preparing | Saving | Verified
        )
    }
    pub fn version(&self) -> &str {
        self.key.split_once('-').map_or("", |p| p.0)
    }
    pub fn message(&self) -> String {
        use CommunityPhase::*;
        if self.phase == Retry && self.error == Some(UpdateError::Busy) {
            return "系统正在恢复，已暂停安装。请稍后重试。".into();
        }
        if let Some(e) = self.error {
            return e.message().into();
        }
        match self.phase {
            Idle => "尚未检查更新。".into(),
            Checking => "正在检查更新…".into(),
            Latest => "已是最新版本。".into(),
            Available => format!("发现新版本 {}。", self.version()),
            Downloading => format!("正在下载 {}  ·  {}%", self.version(), self.percent),
            Cancelling => "正在取消下载…".into(),
            Cancelled => "下载已取消。".into(),
            Failed => "检查失败，请稍后重试或打开发布页。".into(),
            Retry => "下载或校验失败，请重试或查看发布页。".into(),
            Saving => "正在保存跳过偏好…".into(),
            Preparing => "校验通过，正在准备安装…".into(),
            Verified => "已通过校验，正在退出并打开安装向导…".into(),
        }
    }
}
