<p align="center"><img src="docs/previews/open-me-0.7.5/icon.png" width="76" alt="Open-Me"></p>

<h1 align="center">Open-Me</h1>

<p align="center">面向机械革命笔记本的开源轻量化 Windows 控制中心</p>

<p align="center">
  <a href="https://github.com/csucm/Open-Me/releases/latest"><strong>下载 Windows x64 版</strong></a> ·
  <a href="docs/README.md">使用指南</a> ·
  <a href="docs/previews/open-me-0.7.5/README.md">界面预览</a> ·
  <a href="CHANGELOG.md">更新日志</a> ·
  <a href="https://github.com/csucm/Open-Me/issues/new/choose">反馈问题</a> ·
  <a href="README_en.md">English</a>
</p>

**Open-Me** 是一款面向机械革命及兼容同方模具笔记本的免费开源第三方控制中心（由 Open-Revo 架构重构演进而来，适用于 Windows x64）。项目以低资源占用、界面克制、行为透明与硬件操作安全为设计目标。

**获取安装包**：请前往 [最新发布页](https://github.com/csucm/Open-Me/releases/latest)，在 **Assets** 中下载以 `Setup-x64.exe` 结尾的安装程序（例如 `Open-Me-0.7.7-Setup-x64.exe`）。下载与使用完全免费，无需下载源码压缩包。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/previews/open-me-0.7.5/night.png">
  <img src="docs/previews/open-me-0.7.5/overview.png" alt="Open-Me 状态总览，展示 CPU、GPU、显存与双风扇 60 秒趋势曲线、性能模式、电池限充、屏幕刷新率与快捷控制">
</picture>

*图示为界面预览（示例数据，基于 0.7.5 界面截图），随 GitHub 主题自动展示浅色与深色模式。实际可用功能因机型、固件及驱动版本而异。*

## 架构与设计特点

- **纯原生实现，低资源占用**
  主程序、常驻硬件核心与独立更新器均采用纯 Rust 编写，基于 Win32 及 Direct3D 11 / Direct2D / DirectComposition 原生渲染，不依赖 WebView2 或浏览器内核。安装包体积约 5 MB；关闭面板窗口后界面进程即时退出并释放图形资源，常驻后台服务仅维持托盘交互与基础策略，闲置内存占用在数 MB 级别。主界面优先使用集成显卡渲染，常规状态查看不主动唤醒处于休眠状态的独立显卡。
- **简约界面与双形态交互**
  界面遵循 Windows 原生设计语言，适配浅色、深色、跟随系统及高对比度主题，支持 Windows 11 Mica 材质与高分屏缩放，无广告及无关弹窗。软件提供 **Full 完整面板**与 **Mini 悬浮窗**两种形态：日常可通过托盘快速呼出 Mini 面板完成高频调节，支持点击外部自动收起与记忆拖动位置；需要深度监控与调校时可切换至 Full 面板。
- **细腻可控的过渡动效**
  Full 与 Mini 双窗切换基于统一时间线实现位移与淡入淡出衔接，支持过渡中途反向连续切换，并提供极速、标准、柔和及关闭动效四档调节。总览磁贴拖拽重排亦具备实时让位过渡效果。
- **高度可自定义**
  - **双面板布局定制**：Full 状态总览的监控磁贴支持自由增删、拖拽排序与一键恢复默认；Mini 面板顶部功能卡片与底部 6 个快捷开关槽均可按使用习惯自定义编排。
  - **外观与提示定制**：支持导入本地静态主题包实现原生换肤；屏幕状态提示（OSD）提供电影字幕、向右羽化、磨砂胶囊三种样式，并支持调节尺寸与屏幕位置。
  - **采样与托盘定制**：支持自定义托盘悬停显示的数据分组，以及状态监控刷新间隔（0.5 秒 / 1 秒 / 2 秒 / 5 秒）。

<table>
  <tr>
    <th align="left" width="27%">Mini 悬浮窗</th>
    <th align="left" width="73%">Mini 布局自定义</th>
  </tr>
  <tr>
    <td valign="top"><a href="docs/previews/open-me-0.7.5/mini.png"><img src="docs/previews/open-me-0.7.5/mini.png" alt="Open-Me Mini 悬浮窗，支持托盘快速呼出、模式切换、亮度与快捷开关"></a></td>
    <td valign="top"><a href="docs/previews/open-me-0.7.5/customize.png"><img src="docs/previews/open-me-0.7.5/customize.png" alt="Mini 布局编辑器，支持拖拽调整卡片与 6 个快捷按钮槽"></a></td>
  </tr>
  <tr>
    <td valign="top">从系统托盘快速呼出，完成性能切档、亮度、刷新率与常用开关操作，支持失焦收起并记忆拖动位置。</td>
    <td valign="top">在「设置与诊断 → 小面板自定义」中自由编排顶部卡片与底部 6 个快捷槽位，实时预览并保存。</td>
  </tr>
</table>

## 核心功能

所有硬件功能均依据实际探测到的底层能力按项开放，不支持或未确认的项目保持只读或明确提示，不执行未经验证的寄存器写入：

- **实时硬件监控**：提供 CPU（含真实物理核心与线程数）、GPU、显存占用及双风扇转速（含 0 RPM 停转）的 60 秒连续趋势曲线，各监控项独立采集互不屏蔽，面板形态切换与页面跳转期间保持记录连续。
- **性能模式、50 系狂暴子模式与显卡管理**：基于现代同方通用硬件能力适配（不再依赖逐机白名单），支持办公、均衡、狂暴模式切换及 50 系机型「高能狂暴 / 静音狂暴」原厂子模式，具备拔电自动保护、开机恢复性能档与关机阶段写入冻结保护；依机型硬件支持自动提供三模（混合 / 独显直连 / 纯核显）或双模（混合 / 独显直连）重启切换。自定义调校支持就地修改重应用，可配置 CPU 功耗墙（PL1 / PL2 / PL4）、温度墙、双扇曲线、平滑调速响应及 RTX 30 / 40 / 50 系 GPU 功耗与频偏（未满足可写条件时提供只读参数预览）。
- **显示与色彩管理**：支持内屏亮度调节与依据屏幕实际能力枚举的全部刷新率切换（提供 15 秒试用防黑屏机制与拔电自动降刷新率省电）；内置全局色彩增强滤镜（色温、饱和度、Gamma、RGB 增益，支持配置导入与导出），支持内屏 ICC 校色切换及 Windows 11 自动色彩管理（ACM）开关。
- **键盘灯光与快捷控制**：按机型能力支持四区 RGB、单区 RGB（内置自定义取色板）及多档白光背光调节；集成一键强冷、Fn 锁、Win 键锁、触控板、通用内置摄像头、麦克风、保持唤醒与息屏等常用快捷开关，机身实体模式键在打开面板时亦可正常响应。
- **电源与电池保护**：支持 60% / 80% / 100% 电池充电上限（带状态判据提示与插电自动同步恢复）、关机 USB 供电与来电自动开机（依对应模具协议支持），内置 Windows 电源计划切换、智能睡眠守护以及可同步优化并自动还原 Windows 电池电源策略的「离电高性能」开关。
- **原生内置更新、硬件接管与诊断维护**：内置原生可滚动更新弹窗，支持国内镜像加速与自动回退 GitHub、进度显示与跳过当前版本；支持通过系统托盘一键切换“硬件接管 / 释放”，便于按需与官方控制中心交替使用；提供本地配置备份、恢复及默认 `.json` 格式的脱敏诊断报告导出（支持直接作为 GitHub Issue 附件上传，亦可选 `.txt` / `.md` / `.jsonl`）。

## 界面一览

<table>
  <tr>
    <th align="left" width="50%">显卡与屏幕</th>
    <th align="left" width="50%">调色控制</th>
  </tr>
  <tr>
    <td valign="top"><a href="docs/previews/open-me-0.7.5/rates.png"><img src="docs/previews/open-me-0.7.5/rates.png" alt="显卡与屏幕页，展示显卡模式、内屏亮度、全刷新率下拉列表与拔电低刷"></a></td>
    <td valign="top"><a href="docs/previews/open-me-0.7.5/color.png"><img src="docs/previews/open-me-0.7.5/color.png" alt="调色控制页，展示全局色彩增强滤镜、基础调色与 RGB 独立增益"></a></td>
  </tr>
  <tr>
    <td valign="top">切换显卡输出模式、调整内屏亮度，并在实读列表中选择刷新率（15 秒内未确认自动还原，支持拔电低刷）。</td>
    <td valign="top">调整全局色温、饱和度、对比度、Gamma 与 RGB 独立增益，支持预设切换、配置导入导出与启动自动恢复。</td>
  </tr>
  <tr>
    <th align="left">键盘灯光与设备</th>
    <th align="left">电源与电池</th>
  </tr>
  <tr>
    <td valign="top"><a href="docs/previews/open-me-0.7.5/lighting.png"><img src="docs/previews/open-me-0.7.5/lighting.png" alt="灯光与设备页，展示键盘背光示意、灯效亮度与预设色调"></a></td>
    <td valign="top"><a href="docs/previews/open-me-0.7.5/power.png"><img src="docs/previews/open-me-0.7.5/power.png" alt="电源与电池页，展示 60%、80%、100% 电池充电上限与供电策略"></a></td>
  </tr>
  <tr>
    <td valign="top">直观查看键盘背光状态，按设备支持情况调节多档白光或 RGB 灯效、亮度与自定义颜色。</td>
    <td valign="top">配置 60% / 80% / 100% 电池充电上限、关机 USB 供电、来电自动开机、Windows 电源方案与智能睡眠守护。</td>
  </tr>
  <tr>
    <th align="left">设置与诊断</th>
    <th align="left">OSD 屏幕提示</th>
  </tr>
  <tr>
    <td valign="top"><a href="docs/previews/open-me-0.7.5/settings.png"><img src="docs/previews/open-me-0.7.5/settings.png" alt="设置与诊断页，展示主题、面板动效、硬件接管、刷新间隔与数据管理"></a></td>
    <td valign="top"><a href="docs/previews/open-me-0.7.5/osd.png"><img src="docs/previews/open-me-0.7.5/osd.png" alt="OSD 屏幕提示设置页，展示风格、尺寸、位置与实时预览"></a></td>
  </tr>
  <tr>
    <td valign="top">统一管理主题外观、面板动效、硬件接管、0.5–5 秒刷新间隔、托盘显示项以及本地配置备份与诊断导出。</td>
    <td valign="top">提供电影字幕、向右羽化、磨砂胶囊三种风格，可调大小与屏幕位置并支持桌面试弹预览。</td>
  </tr>
</table>

[查看全部 12 张 0.7.5 界面预览 →](docs/previews/open-me-0.7.5/README.md)

## 安装与使用

1. **安装与升级**：升级前建议先保存当前工作，并从旧版系统托盘菜单选择「退出」。运行下载的 `Setup-x64.exe`，按安装向导完成安装（0.7.4 旧版安装包原名为 `Open-Revo-0.7.4-Setup-x64.exe`）。
2. **首次使用**：从开始菜单打开面板后，先在「状态总览」核对供电状态与当前机型实际支持的选项。使用其他控制中心时，请避免两个工具同时接管同一项硬件设置；需要临时交还控制权时，可通过托盘菜单一键关闭「硬件接管」。
3. **后台与完全退出**：关闭面板窗口后，界面进程会立即退出并释放图形资源，常驻后台继续维持托盘菜单与已启用策略；如需完全结束程序，请右键点击任务栏托盘图标并选择「退出」。

## 常见问题与反馈

- **性能档位显示“未知”或无法切换**：请先检查供电状态与硬件接管状态。若刚从睡眠恢复，待系统稳定后再重新读取，避免反复强制切档。
- **部分选项未开放或读数显示“—”**：同系列机型的硬件模具、固件及驱动存在差异。“—”表示无有效确认读数，不等同于零。更多说明参见[使用指南与常见问题](docs/README.md#常见问题)。
- **问题反馈**：可在「设置与诊断 → 诊断与日志」导出脱敏诊断报告，确认不含个人敏感信息后，附带具体机型、软件版本与复现步骤前往 [Issues](https://github.com/csucm/Open-Me/issues/new/choose) 提交反馈。

## 关于项目

Open-Me 源自 [OpenRevo](https://github.com/faintonce/open-revo)，由社区独立维护，与机械革命、同方及其他硬件厂商没有隶属或背书关系。调整功耗、温控、风扇曲线、显卡模式或频偏前，请保存工作并记录原有设置；如遇系统异常，请停止调校并从托盘完全退出程序检查设备状态。

本项目按 [GPL-3.0-or-later](LICENSE) 许可协议开源。再分发时请保留版权与许可声明，并按许可证要求提供对应源码。软件在适用法律允许的范围内按“现状”提供，不作任何明示或默示担保。

[版本记录](CHANGELOG.md) · [构建指南](BUILDING.md) · [源码维护](MAINTENANCE.md) · [上游与致谢](README.upstream.md)
