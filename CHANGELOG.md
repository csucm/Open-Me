# Open-Me 版本记录

[下载最新版本](https://github.com/csucm/Open-Me/releases/latest) · [使用指南](docs/README.md) · [0.7.5 界面预览](docs/previews/open-me-0.7.5/README.md)

## [0.7.4](https://github.com/csucm/Open-Me/releases/tag/native-v0.7.4)

改进更新检查和覆盖升级，优化大小面板切换及白光背光显示，改善部分机型的信息读取。该版本安装包保留原名 `Open-Revo-0.7.4-Setup-x64.exe`。

## [0.7.3](https://github.com/csucm/Open-Me/releases/tag/native-v0.7.3)

小面板可单独打开，减少打开完整面板的次数。托盘菜单新增性能档、限充与显卡模式等快捷操作。升级时会迁移用户数据。

## 0.7.2

新增设置内自动检查、滚动更新日志和国内签名更新通道，改进下载恢复与临时文件清理，修复部分开机辅助通信失败并优化面板状态同步。见 [0.7.2 更新日志](docs/releases/0.7.2.md)及 [GitHub 发布页](https://github.com/csucm/Open-Me/releases/tag/native-v0.7.2)。

## 0.7.1

分离限充读取异常与其他硬件接管能力，加入已确认限充目标的安全恢复，改善托盘唤起及性能档位刷新。见 [0.7.1 更新日志](docs/releases/0.7.1.md)和 [GitHub 发布页](https://github.com/csucm/Open-Me/releases/tag/native-v0.7.1)。

## 0.7.0 开机自启热修复 · 2026-11-12

修复登录时任务栏尚未就绪导致的自启弹窗和后台退出。登录自启延后 3 秒，手动打开仍即时启动。已安装 0.7.0 的用户可在软件内检查更新。 [发布页](https://github.com/csucm/Open-Me/releases/tag/native-v0.7.0.0)。

## 0.7.0 · 2026-11-12

重构常驻内核，降低藏盘后的内存占用。修复部分机型重启后性能档位丢失，改善亮度、键盘灯光和传感器读数。见 [0.7.0 更新日志](docs/releases/0.7.0.md)及 [GitHub 发布页](https://github.com/csucm/Open-Me/releases/tag/native-v0.7.0)。

## 仓库整理 · 2026-11-07

原 Tauri/Web 工程、网页插件示例及旧构建流程保存在 [旧工程快照](https://github.com/csucm/Open-Me/tree/f69b32709e5bdebed38c17c7f32ae12c39112733)，主分支聚焦 `native/`。补充 Native 构建和维护入口。当前 Native 文件、已发布 0.6.9 安装包及对应源码附件未变，不构成新软件版本。

## 0.6.9 · 2026-11-07

见[对比 0.6.8 的更新日志](docs/releases/0.6.9.md)及[发布页](https://github.com/csucm/Open-Me/releases/tag/native-v0.6.9)。

## 历史

- [0.6.8](https://github.com/csucm/Open-Me/releases/tag/native-v0.6.8)
- [0.6.7](https://github.com/csucm/Open-Me/releases/tag/native-v0.6.7)
- [0.6.6](https://github.com/csucm/Open-Me/releases/tag/native-v0.6.6)
- [原 Tauri 工程变更记录](https://github.com/csucm/Open-Me/blob/f69b32709e5bdebed38c17c7f32ae12c39112733/CHANGELOG.md)

内部测试代号独立于公开版本。历史仅改发布标识的包可能仍显示旧编号，详情以相应 Release 的说明为准。
