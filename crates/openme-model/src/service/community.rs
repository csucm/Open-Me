use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum CommunityOp {
    Wake,
    Check,
    Poll,
    Download(String),
    Cancel,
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
    Verified,
}
#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Community {
    pub phase: CommunityPhase,
    pub key: String,
    pub notes: String,
    pub percent: u8,
}
impl Community {
    pub fn busy(&self) -> bool {
        use CommunityPhase::*;
        matches!(self.phase, Checking | Downloading | Cancelling | Verified)
    }
    pub fn version(&self) -> &str {
        self.key.split_once('-').map_or("", |p| p.0)
    }
    pub fn message(&self) -> String {
        use CommunityPhase::*;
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
            Verified => "已通过校验，正在退出并打开安装向导…".into(),
        }
    }
}
