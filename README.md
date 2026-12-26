<p align="center"><img src="docs/previews/open-me-0.7.5/icon.png" width="76" alt="Open-Me"></p>

<h1 align="center">Open-Me</h1>

<p align="center">机械革命与同方笔记本的开源 Windows 控制中心</p>

<p align="center">
  <a href="https://github.com/csucm/Open-Me/releases/latest"><strong>下载 Windows x64 版</strong></a> ·
  <a href="docs/README.md">使用指南</a> ·
  <a href="docs/previews/open-me-0.7.5/README.md">浏览界面</a> ·
  <a href="https://github.com/csucm/Open-Me/issues/new/choose">反馈问题</a> ·
  <a href="README_en.md">English</a>
</p>

打游戏前想切换性能档，带电脑出门想省电，或是长期插电想限制充电上限？打开 Open-Me，在总览里就能看到温度、风扇转速和供电状态。只想调一个开关时，从任务栏托盘打开 Mini 小面板就够了。

**第一次安装**，请到[最新发布页](https://github.com/csucm/Open-Me/releases/latest)，在 **Assets** 中选择以 `Setup-x64.exe` 结尾的文件。项目已更名为 Open-Me，0.7.4 安装包仍叫 `Open-Revo-0.7.4-Setup-x64.exe`。下载和使用免费，无需下载源码压缩包。

## 一眼看清电脑在做什么

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/previews/open-me-0.7.5/night.png">
  <img src="docs/previews/open-me-0.7.5/overview.png" alt="Open-Me 状态总览，展示 CPU、GPU、显存和风扇趋势，以及性能模式、限充和屏幕设置">
</picture>

*本页为 0.7.5 界面预览，使用示例数据。已发布版本见[发布页](https://github.com/csucm/Open-Me/releases)。不同机型、固件和驱动提供的选项会有差异。*

点击右上角的「编辑磁贴」，把最常看的数据放在前面。想让曲线更新得更快，可以在新版「设置与诊断」里调整刷新间隔。默认每秒更新一次，间隔越短，占用越高。

## 常用操作

<table>
<tr><th align="left">调亮度、换刷新率</th><th align="left">给电池设一个充电上限</th></tr>
<tr><td width="50%"><a href="docs/previews/open-me-0.7.5/rates.png"><img src="docs/previews/open-me-0.7.5/rates.png" alt="显卡与屏幕页展开刷新率列表"></a></td><td><a href="docs/previews/open-me-0.7.5/power.png"><img src="docs/previews/open-me-0.7.5/power.png" alt="电源与电池页选择 80% 充电上限"></a></td></tr>
<tr><td valign="top">在「显卡与屏幕」里点当前 Hz 值，选择内屏支持的刷新率。画面正常再确认，15 秒不确认会尝试恢复原档。</td><td valign="top">在「电源与电池」里选择上限。经常插电可以选 80%，出门前想充满再改回 100%。设置上限不会让电量立即下降。</td></tr>
<tr><th align="left">调整键盘背光</th><th align="left">摆放 Mini 小面板的按钮</th></tr>
<tr><td><a href="docs/previews/open-me-0.7.5/lighting.png"><img src="docs/previews/open-me-0.7.5/lighting.png" alt="灯光与设备页的键盘预览、亮度与颜色选择"></a></td><td><a href="docs/previews/open-me-0.7.5/customize.png"><img src="docs/previews/open-me-0.7.5/customize.png" alt="Mini 布局编辑器，左侧预览、右侧控件库"></a></td></tr>
<tr><td valign="top">在「灯光与设备」调亮度。白光键盘按支持的档位调整，支持 RGB 的键盘还可以选颜色。</td><td valign="top">打开「设置与诊断 → 小面板自定义」，把常用磁贴和快捷按钮拖到顺手的位置，再保存布局。</td></tr>
</table>

[查看 Mini、屏幕调色、OSD 提示和更多功能页 →](docs/previews/open-me-0.7.5/README.md)

## 安装与第一次使用

1. 升级前先保存工作，从旧版托盘菜单选择「退出」。运行下载的安装包，按提示完成安装。旧版若提示缺少微软运行库，按安装向导补齐。
2. 从开始菜单打开面板。先查看「状态总览」，确认供电状态和可用档位。使用其他控制中心时，请避免两个工具同时管理同一项硬件设置。
3. 关闭窗口后，后台仍可处理托盘和已启用的策略。需要完全关闭时，右键单击任务栏托盘图标，选择「退出」。

## 遇到问题

- **性能档位是“未知”或不能切换**　先检查供电和硬件接管状态。若刚从睡眠恢复，等系统稳定后再读一次。仍然异常时，记录出现时间和当时的操作，避免反复强制切档。
- **缺少限充、独显或风扇选项**　同系列机型的硬件也可能不同。“—”表示没有可确认的读数，不能当作零。参见[常见问题](docs/README.md#常见问题)。
- **需要帮助**　在「设置与诊断 → 诊断与日志」导出报告，检查并移除个人信息后，附上机型、版本和复现步骤[提交反馈](https://github.com/csucm/Open-Me/issues/new/choose)。[查看反馈示例](native/DIAGNOSTICS.md)

## 关于项目

Open-Me 源自 [OpenRevo](https://github.com/faintonce/open-revo)，由社区独立维护，与机械革命、同方及其他硬件厂商没有隶属或背书关系。调整功耗、风扇曲线和显卡模式前，请保存工作并记下原设置。出现异常时停止调校，完全退出程序并检查设备状态。

项目按 [GPL-3.0-or-later](LICENSE) 提供。再分发时请保留版权与许可声明，并按许可证提供对应源码。软件在法律允许的范围内按现状提供，不作担保。

[版本记录](CHANGELOG.md) · [对应源码与构建](https://github.com/csucm/Open-Me/blob/dev/BUILDING.md) · [插件开发](https://github.com/csucm/Open-Me/blob/dev/native/plugin-dev/README.md) · [上游与致谢](README.upstream.md)
