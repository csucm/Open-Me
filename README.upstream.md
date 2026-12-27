# Open-Me 上游与致谢

Open-Me 源自社区开源项目 [OpenRevo](https://github.com/faintonce/open-revo)，在此向原作者及所有参与硬件协议探索、机型测试与代码贡献的社区开发者致谢。

## 历史工程快照

- **WinUI 3 + Rust CoreBridge 工程（0.7.x 早期）**：保存在 [f66b7e9](https://github.com/csucm/Open-Me/tree/f66b7e99d78ab9fcd7e612c5a9df94fb41b83d9d) 及 `native-v0.7.4` 等历史标签。
- **原版 Tauri / React 工程**：保存在 [f69b327](https://github.com/csucm/Open-Me/tree/f69b32709e5bdebed38c17c7f32ae12c39112733)（含原版介绍、网页插件样例与 `src-tauri/` 源码）。

## 当前 0.7.5 代码结构

当前版本构建与维护请从 [BUILDING.md](BUILDING.md) 与 [MAINTENANCE.md](MAINTENANCE.md) 开始。适配后的上游底层库保留于 `upstream/OpenRevo.Upstream/` 与 `upstream/OpenRevo.Readonly/`，包含针对 Open-Me 的本地补丁，切勿直接覆盖。

原作者及贡献者版权、GPL-3.0-or-later 许可及各第三方依赖许可（含 Lucide 图标许可等）均完整保留。
