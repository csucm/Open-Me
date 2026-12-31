# Open-Me 源码维护与历史归档

[返回首页](README.md) · [使用指南](docs/README.md) · [构建指南](BUILDING.md) · [版本记录](CHANGELOG.md)

## 当前 0.7.7 架构与源码入口

Open-Me 0.7.7 采用统一纯 Rust 原生双窗前端、单一常驻硬件核心与独立纯 Rust 更新器：

| 目录 / 文件 | 职责 |
| --- | --- |
| `crates/openme-model/` | 共享数据模型、参数边界与原生静态主题包校验 |
| `crates/openme-protocol/` | 前后端命名管道线协议（`V15UnifiedNative1`）与严格 JSON 校验 |
| `crates/openme-ipc/` | Windows 命名管道、句柄钉住与本地文件原子写入原语 |
| `crates/openme-core-domain/` | 纯业务领域状态机、配置迁移与常驻策略（无直接硬件依赖） |
| `crates/openme-core-isolated/` | 无硬件隔离测试宿主、模拟状态与 OSD/托盘共享实现 |
| `crates/openme-ui-core/` | Win32 窗口管理、D3D11 / D2D1 / DComp 渲染、Taffy 布局、原生 `EDIT` 与 UIA 语义 |
| `crates/openme-ui/` | 统一单进程 UI 入口（同时承载 Full 与 Mini 视图）、会话同步与采样调度 |
| `hardware/` | 生产硬件适配层（`adapter`）、常驻宿主（`host`）、受限只读传感（`readonly`）及生产 UI 构建入口（`candidate`） |
| `upstream/` | 本地维护的 `OpenRevo.Upstream`（`openrevo-core` 与声明式机型清单）及 `OpenRevo.Readonly` |
| `installer/` | 安装器脚本（Inno Setup）、轻量启动与升级助手（C#）、独立纯 Rust 更新器（`updater/`）及目录筛选源码（C++） |
| `docs/` | 用户使用指南、版本记录与界面预览 |

## 架构设计原则

- **单一硬件所有者**：所有 EC / WMI / 限充 / 调校 / 背光写操作均由常驻 Core 串行准入、写前核值与写后回读，UI 进程不直接链接完整硬件写模块。
- **按需渲染与零多余唤醒**：UI 默认优先使用集成显卡渲染，关闭窗口后界面进程退出释放图形资源；常规状态查看不主动唤醒休眠中的独立显卡。
- **能力透明与保守降级**：不支持或未确认的硬件能力保持只读或明确标记，不采用猜测方式盲写底层寄存器。

## 历史工程归档

不改写 Git 历史，所有历史架构均保留在对应标签与提交中，便于追溯与对照：

| 历史阶段 | 查阅位置 | 说明 |
| --- | --- | --- |
| WinUI 3 + Rust CoreBridge（0.7.0–0.7.4） | [f66b7e9](https://github.com/csucm/Open-Me/tree/f66b7e99d78ab9fcd7e612c5a9df94fb41b83d9d) / `native-v0.7.4` 等标签 | 旧版 `native/` C# WinUI 3 前端与 Rust 桥接工程 |
| 原 Tauri / React 工程 | [f69b327](https://github.com/csucm/Open-Me/tree/f69b32709e5bdebed38c17c7f32ae12c39112733) | 早期网页前端、Tauri 后端、插件样例与旧发布流程 |

查阅历史版本时请在独立目录检出对应标签或提交，切勿直接覆盖当前 `upstream/` 中的已适配代码。
