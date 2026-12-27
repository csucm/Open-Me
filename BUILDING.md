# Open-Me 构建指南 · 0.7.5 源码

只想使用软件？请直接前往 [最新发布页](https://github.com/csucm/Open-Me/releases/latest) 下载 `Setup-x64.exe` 安装包。

Open-Me 0.7.5 采用纯 Rust + Windows 原生图形栈（Win32 / Direct3D 11 / Direct2D / DirectComposition / Taffy）实现主程序与常驻硬件核心，并配合少量 C# 辅助程序（启动器、更新器）与 Inno Setup 打包。

## 仓库目录结构

- `Cargo.toml`、`crates/`：根隔离工作区（数据模型、线协议 `V15UnifiedNative1`、命名管道 IPC、纯业务领域核、无硬件隔离宿主、原生 UI 引擎与入口）。
- `hardware/`：生产硬件常驻核工作区（`openme-core-hardware`，打包后为 `OpenMe.Core.exe`）与受限只读传感库（`restricted-readonly`）。
- `hardware/candidate/`：生产候选 UI 工作区（`openme-ui`，打包后为 `OpenMe.UI.exe`，编译期禁止链接完整硬件或领域写模块）。
- `upstream/`：本地维护的 `OpenRevo.Upstream`（硬件底层库 `openrevo-core` 与声明式机型清单）与 `OpenRevo.Readonly`（受限只读传感实现）。
- `installer/`：Windows 启动助手（`Launcher.cs`、`InstallLocation.cs`、`Upgrade.cs`）、独立 GitHub 更新器（`updater/`）、安装器目录筛选源码（`folder-filter/`）与 Inno Setup 脚本（`OpenMe.iss`）。

## 构建环境要求

- **操作系统**：Windows 10 2004（19041）或 Windows 11 x64
- **Rust 工具链**：MSVC x64（`x86_64-pc-windows-msvc`）与 Cargo
- **Visual Studio C++ Build Tools**：包含 x64 / x86 MSVC 工具集与 Windows 10/11 SDK
- **可选（仅打包安装程序时需要）**：
  - .NET Framework 4.x `csc.exe`（编译轻量启动器 `OpenMe.exe`）
  - .NET 10 SDK（Native AOT 编译更新器 `installer/updater/OpenMe.Update.csproj`）
  - Inno Setup 6/7（`ISCC.exe`）

## 构建命令

在开发者命令提示符或已加载 MSVC 环境的 PowerShell 中，于仓库根目录执行：

### 1. 构建并测试根隔离工作区（无真实硬件访问）

```powershell
cargo build --workspace --release --target x86_64-pc-windows-msvc
cargo test --workspace --release --target x86_64-pc-windows-msvc
```

### 2. 构建生产常驻核心（`OpenMe.Core.exe`）

```powershell
cargo build --manifest-path hardware/Cargo.toml --workspace --release --target x86_64-pc-windows-msvc
cargo test --manifest-path hardware/Cargo.toml --workspace --release --target x86_64-pc-windows-msvc
```

输出二进制：`hardware/target/x86_64-pc-windows-msvc/release/openme-core-hardware.exe`

### 3. 构建生产前端界面（`OpenMe.UI.exe`）

```powershell
cargo build --manifest-path hardware/candidate/Cargo.toml --workspace --release --target x86_64-pc-windows-msvc
cargo test --manifest-path hardware/candidate/Cargo.toml --workspace --release --target x86_64-pc-windows-msvc
```

输出二进制：`hardware/candidate/target/x86_64-pc-windows-msvc/release/openme-ui.exe`

### 4. 构建独立更新器与安装程序（可选）

1. 编译安装目录筛选辅助 DLL（需 x86 MSVC 环境）：
   ```powershell
   & .\installer\folder-filter\build-filter.ps1
   ```
2. 发布独立更新器（Native AOT）：
   ```powershell
   dotnet publish installer/updater/OpenMe.Update.csproj -r win-x64 -c Release
   ```
3. 使用配对脚本整理 `Runtime/`（含 `OpenMe.Core.exe`、`OpenMe.UI.exe`、`pair.sha256`、`manifest.json`）后，通过 Inno Setup 编译 `installer/OpenMe.iss` 生成 `Open-Me-0.7.5-Setup-x64.exe`。

## 安全边界说明

- 编译和常规单测不会自动启动界面或执行真实硬件写入。
- 若使用 `cargo test` 验证逻辑，请确保当前没有运行中的 `OpenMe` 或 `RevoCore` 进程。
- 历史 0.7.4 / 0.7.2 WinUI 3 工程及更早的 Tauri 归档版本请查阅 [MAINTENANCE.md](MAINTENANCE.md) 与对应历史标签。
