# Open-Me 版本记录

[下载最新版本](https://github.com/csucm/Open-Me/releases/latest) · [使用指南](docs/README.md) · [界面预览](docs/previews/open-me-0.7.5/README.md)

## [0.7.7](https://github.com/csucm/Open-Me/releases/tag/v0.7.7) · 2026-12-31

Open-Me 0.7.7 重写了纯 Rust 独立更新器与可滚动更新窗口（安装包进一步缩小至约 4.99 MiB），重构了现代同方原厂模式、自定义调校、电池限充与关机保护，并修复了多机型显卡切换、实体按键、开机自启与界面排版问题。

- 重写独立更新器与原生可滚动更新弹窗，支持镜像加速回退、下载进度条与「跳过此版本」。
- 重构现代同方原厂三档切换与自定义调校全链路：修复自定义应用反复被拒，支持自定义态就地修改重应用，扩展双风扇自定义曲线与 RTX 30 / 40 / 50 系显卡功耗和频偏调节。
- 修复电池限充切换 60% / 80% 触发均衡与办公灯色互换、切回 100% 报错滞留 60% 以及关机断电前性能灯变绿的问题；优化充电上限状态显示，并增强「离电高性能」对 Windows 电池电源策略的同步优化与还原。
- 优化三模/双模显卡切换适配与 50 系狂暴子模式识别，修复打开面板时实体模式键无响应、冷开机自启超时或托盘图标缺失、总览 TGP 刷新不及时与监控项互相屏蔽的问题。
- 修复底部提示条居中偏移与小面板显卡待重启长文案裁切，升级脱敏诊断报告默认导出 `.json` 格式。

详细内容见 [0.7.7 更新日志](docs/releases/0.7.7.md) 和 [GitHub 发布页](https://github.com/csucm/Open-Me/releases/tag/v0.7.7)。

## [0.7.6](https://github.com/csucm/Open-Me/releases/tag/v0.7.6) · 2026-12-29

Open-Me 0.7.6 重点推进多机型通用能力适配与硬件解耦，告别按机型名逐台加白名单，新增 50 系狂暴子模式、通用内置摄像头控制与全量脱敏诊断导出，并大幅精简安装包体积至约 6.33 MiB。

详细内容见 [0.7.6 更新日志](docs/releases/0.7.6.md) 和 [GitHub 发布页](https://github.com/csucm/Open-Me/releases/tag/v0.7.6)。

## [0.7.5](https://github.com/csucm/Open-Me/releases/tag/v0.7.5) · 2026-12-27

Open-Me 0.7.5 重点提升了运行效率和操作响应，也对首页、自定义模式和键盘灯光相关界面进行了重新整理。

- 优化了后台运行、状态刷新和 GPU 信息读取，减少等待和重复刷新，常用操作响应更快。
- 优化了 Mini、小面板和完整面板之间的切换，降低后台资源占用。
- 新增首页性能曲线图，让 CPU、GPU、温度和风扇状态变化更直观。
- 新增键盘灯光页，灯光模式和颜色设置更集中，当前模式的灯光状态更容易确认。
- 优化了自定义模式界面，调节项目更清晰，GPU 功耗、风扇和其他参数的状态显示更直观。
- 优化了独显直连和混合模式下的 GPU 状态判断与功耗调节流程。
- 优化了自定义模式下的键盘灯光反馈，使用自定义模式时实体键盘灯显示白色。
- 新增记住 Mini 小面板位置，拖动后可以在退出和重启后恢复。
- 新增真实的核心连接和硬件接管状态显示，底栏会根据当前状态变化。
- 新增 0.5、1、2、5 秒刷新间隔选择，并统一刷新率右侧箭头样式。
- 新增群聊二维码、赞助支持和诊断报告导出入口。
- 修复了独显直连下自定义模式 GPU 写入失败的问题。
- 修复了自定义模式下键盘灯仍保留狂暴模式颜色的问题。
- 修复了连接状态固定不变、Mini 位置恢复异常和部分状态刷新不及时的问题。

详细内容见[0.7.5 更新日志](docs/releases/0.7.5.md)和[GitHub 发布页](https://github.com/csucm/Open-Me/releases/tag/v0.7.5)。

## [0.7.4](https://github.com/csucm/Open-Me/releases/tag/native-v0.7.4)

改进更新检查和覆盖升级，优化大小面板切换及白光背光显示，改善部分机型的信息读取。该版本安装包保留原名 Open-Revo-0.7.4-Setup-x64.exe。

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

原 Tauri/Web 工程、网页插件示例及旧构建流程保存在 [旧工程快照](https://github.com/csucm/Open-Me/tree/f69b32709e5bdebed38c17c7f32ae12c39112733)，主分支聚焦 native/。补充 Native 构建和维护入口。当前 Native 文件、已发布 0.6.9 安装包及对应源码附件未变，不构成新软件版本。

## 0.6.9 · 2026-11-07

见[对比 0.6.8 的更新日志](docs/releases/0.6.9.md)及[发布页](https://github.com/csucm/Open-Me/releases/tag/native-v0.6.9)。

## 历史

- [0.6.8](https://github.com/csucm/Open-Me/releases/tag/native-v0.6.8)
- [0.6.7](https://github.com/csucm/Open-Me/releases/tag/native-v0.6.7)
- [0.6.6](https://github.com/csucm/Open-Me/releases/tag/native-v0.6.6)
- [原 Tauri 工程变更记录](https://github.com/csucm/Open-Me/blob/f69b32709e5bdebed38c17c7f32ae12c39112733/CHANGELOG.md)

内部测试代号独立于公开版本。历史仅改发布标识的包可能仍显示旧编号，详情以相应 Release 的说明为准。
