<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo/genie-logo-white.svg">
    <img src="assets/logo/genie-lockup.png" alt="Genie — Lumen Dock" height="72">
  </picture>
</p>

<h1 align="center">Lumen Dock</h1>

> Windows 桌面窗口最小化 / 恢复 Genie 动画引擎 —— 纯 Rust 原生实现，不依赖 WebView2、不常驻 GPU 设备，按需捕获、按需渲染、动画结束后立即释放临时资源。

[![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-0078D6?logo=windows&logoColor=white)](#环境要求)
[![Rust](https://img.shields.io/badge/Rust-2021%20edition-orange?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![License](https://img.shields.io/badge/license-MIT-green)](LICENSE)
[![Status](https://img.shields.io/badge/status-P2--C%20CONDITIONAL%20PASS-yellow)](#项目状态)

**仓库：** [SorenLorn/Genie](https://github.com/SorenLorn/Genie)

---

## 目录

- [项目简介](#项目简介)
- [核心特性](#核心特性)
- [系统架构](#系统架构)
- [仓库结构](#仓库结构)
- [环境要求](#环境要求)
- [构建](#构建)
- [使用](#使用)
- [测试与验证](#测试与验证)
- [性能与资源](#性能与资源)
- [文档](#文档)
- [项目状态](#项目状态)
- [品牌与 Logo](#品牌与-logo)
- [贡献](#贡献)
- [许可证](#许可证)

---

## 项目简介

**Lumen Dock** 为 Windows 桌面带来类似 macOS 的「Genie」最小化 / 恢复动画：

- 通过注入目标进程的 Hook DLL，在窗口最小化/恢复时捕获窗口画面并同步交接给守护进程；
- 守护进程以 CPU 光栅器将窗口画面按 Genie 网格变形绘制到分层幽灵窗口（`UpdateLayeredWindow`），并驱动 60Hz 动画；
- 任务栏图标位置由独立的短生命周期 **UIA Helper** 进程解析（AppId 优先的唯一性匹配），守护进程本身**不直接依赖 UIA / COM Runtime**。

设计目标：严格的行为安全边界、可预测的资源生命周期，以及稳定的空闲资源占用。

## 核心特性

- **最小化 / 恢复 Genie 动画**：Hook 在应用最小化时直接写入共享内存快照，恢复时由守护进程 `PrintWindow` 重捕获，默认动画时长 350ms。
- **纯 CPU 渲染（R0 路线）**：无 D3D11 / DirectComposition 常驻设备，无 WebView2；稳态动画期间 CPU 光栅占主导，提交通过 `UpdateLayeredWindow` 完成。
- **字节级一致的渲染器**：CPU-1 光栅优化（边方程精确预计算、对齐 `u32` 像素搬运、bbox 局部清屏）与原参考实现逐字节一致。
- **隔离的 UIA 任务栏定位**：`lumen-uia-helper.exe` 一次性进程 + 裸管道 LDUH v1 帧协议，AppId → 标题 → 进程 stem 三层唯一性匹配，失败安全（`Ambiguous` / `Unresolved` 不产生 `target_x`）。
- **资源预算控制**：空闲稳态句柄、线程、Private Bytes、Private Working Set、CPU 均满足 P0 预算（见[性能与资源](#性能与资源)）。
- **安全与回收**：每请求独立 Job Object（`KILL_ON_JOB_CLOSE` + `ActiveProcessLimit=1`）、2s 硬超时、PID + 创建时间身份校验、失败回滚与 cloak 恢复。
- **系统托盘图标**：以嵌入的 `genie.ico` 显示系统托盘图标，右键菜单按系统 UI 语言显示「退出 Lumen Dock」/「Exit Lumen Dock」；Explorer 重启（`TaskbarCreated`）后自动恢复。安装器、快捷方式与开机自启通过无控制台的 `lumen-launch.exe` 在后台启动（`daemon --inject-explorer --auto-inject`），不弹出命令行窗口。
- **自动注入应用**：`--auto-inject` 通过前台窗口事件（`SetWinEventHook`）自动将 `lumen_hook.dll` 注入到前台应用进程并预热 UIA 目标缓存，普通窗口最小化/恢复也能自动播放 Genie 动画。

## 系统架构

```mermaid
flowchart LR
    App[目标应用窗口] -- "ShowWindow / SetWindowPlacement / CloseWindow<br/>Hook (lumen_hook.dll)" --> Hook
    Hook -- "共享内存快照 + 事件" --> Daemon[lumendockd.exe]
    Daemon -- "capture / 重捕获" --> App
    Daemon -- "UIA 查询请求 (LDUH v1)" --> Scheduler[uia_scheduler]
    Scheduler -- "Job Object + 管道 IPC" --> Helper[lumen-uia-helper.exe]
    Helper -- "AppId 优先唯一性解析" --> Taskbar[Shell_TrayWnd]
    Helper -- "target_x / button_rect" --> Scheduler
    Daemon -- "CPU 光栅 + UpdateLayeredWindow" --> Ghost[分层幽灵窗口]
    Daemon -- "uncloak / 恢复 transitions / done" --> Hook
```

**进程与职责：**

| 进程 / 模块 | 说明 |
| :--- | :--- |
| `lumendockd.exe` | 守护进程：消息循环、快照管理、CPU 光栅渲染、任务栏目标缓存与调度、回滚与退出清理。 |
| `lumen_hook.dll` | 注入目标进程的 Hook DLL：挂钩窗口显示/位置/关闭/消息函数，cloak/uncloak 握手与共享内存快照写入。 |
| `lumen-uia-helper.exe` | 独立一次性 UIA Helper：短生命周期 COM/UIA 查询，只读定位任务栏按钮，不调用 InvokePattern，不执行点击/窗口操作。 |
| `lumen-launch.exe` | GUI 子系统隐藏启动器：以 `CREATE_NO_WINDOW` 在后台启动同目录 `lumendockd.exe daemon --inject-explorer --auto-inject`（stdio 重定向到 NUL），供快捷方式与开机自启使用。 |
| `lumen-test-app.exe` | 测试用标准 Win32 窗口，用于 E2E 与资源验证。 |

## 仓库结构

```text
.
├── Cargo.toml                     # Rust workspace
├── assets/
│   └── logo/                      # 定稿 Logo、图标与品牌资产
├── crates/
│   ├── daemon/                    # lumendockd：守护进程 + 渲染器 + 快照调度
│   ├── hook/                      # lumen-hook：注入 DLL
│   ├── protocol/                  # lumen-protocol：快照头 / IPC 基础类型
│   ├── geometry/                  # lumen-geometry：Genie 网格几何
│   ├── uia-helper/                # lumen-uia-helper：隔离的 UIA 查询进程
│   ├── uia-helper-protocol/       # LDUH v1 帧协议与校验
│   ├── launcher/                  # lumen-launch：无控制台隐藏启动器
│   └── test-app/                  # lumen-test-app：测试窗口
├── docs/                          # 各阶段设计、预算、实验与验收报告
├── experiments/                   # 历史 Spike 实验（DComp、UIA Helper 等）
├── scripts/                       # E2E、资源、捕获、崩溃等自动化脚本
└── README.md
```

## 环境要求

- **操作系统**：Windows 10 / 11 x64（当前验收环境为 Windows 11，单屏 1920×1080 @ 96 DPI）
- **Rust 工具链**：稳定版 Rust，edition 2021，Windows MSVC 目标
- **脚本运行**：Python 3.10+（仅用于 `scripts/` 下的自动化测试与采样）
- 无需 WebView2、无需 GPU 设备

## 构建

```powershell
# 构建全部 Release 产物
cargo build --release --workspace
```

> 构建需 Windows SDK 的 `rc.exe` 以将 `assets/logo/genie.ico` 嵌入 `lumendockd.exe`（`crates/daemon/build.rs` 自动定位，无需额外 Cargo 依赖）。

产物位于 `target/release/`：

| 产物 | 对应 crate |
| :--- | :--- |
| `lumendockd.exe` | `crates/daemon` |
| `lumen_hook.dll` | `crates/hook` |
| `lumen-uia-helper.exe` | `crates/uia-helper` |
| `lumen-launch.exe` | `crates/launcher` |
| `lumen-test-app.exe` | `crates/test-app` |

### 制作安装程序

仓库提供 [installer/LumenDock.iss](installer/LumenDock.iss)（Inno Setup 6）。先完成上面的 Release 构建，再执行：

```powershell
# 需要安装 Inno Setup 6（https://jrsoftware.org/isdl.php）
ISCC.exe installer\LumenDock.iss
# 输出：target\installer\output\LumenDock-Setup-0.1.0-x64.exe
```

安装程序默认按当前用户安装（无需管理员），可选所有用户、桌面快捷方式与开机自启；快捷方式、安装后启动与开机自启均通过 `lumen-launch.exe` 在后台启动守护进程（不弹出控制台窗口，仅显示托盘图标），并包含 `Lumen Test App` 快捷方式与卸载程序。安装向导支持简体中文 / English，自动识别系统 UI 语言（中文系统默认简体中文，其他默认 English）。

## 使用

`lumendockd.exe` 提供以下子命令（`--help` 查看完整用法）：

```text
probe
capture-test --hwnd 0x... | --title <title> | --class <class> [--iters N] [--out file.bmp]
uia-test     --hwnd 0x... | --title <title> | --class <class>
inject       --pid <pid> | --explorer | --foreground --dll <path>
daemon       [--inject-explorer] [--inject-pid <pid>]... [--auto-inject] [--hook-dll <path>]
             [--duration-ms N] [--tiles N] [--metrics <csv>] [--g2]
```

**示例：**

```powershell
# 查看当前环境诊断信息
.\target\release\lumendockd.exe probe

# 直接测试真实任务栏目标定位（经独立 UIA Helper）
.\target\release\lumendockd.exe uia-test --class Shell_TrayWnd

# 启动守护进程并注入指定测试窗口
.\target\release\lumendockd.exe daemon --inject-pid <PID> --hook-dll .\target\release\lumen_hook.dll

# 注入 Explorer 以跟踪任务栏窗口
.\target\release\lumendockd.exe daemon --inject-explorer --hook-dll .\target\release\lumen_hook.dll

# 推荐用法：注入 Explorer，并自动注入前台应用（普通应用最小化/恢复即可动画）
.\target\release\lumendockd.exe daemon --inject-explorer --auto-inject --hook-dll .\target\release\lumen_hook.dll
```

`lumen-uia-helper.exe` 通常由守护进程通过管道调度：无参数时进入协议模式，读取一个 56 字节请求、输出一个 136 字节响应后退出；也提供 `uia-test` 手动诊断子命令。

守护进程启动后会在系统托盘显示 Genie 图标（悬停提示 `Lumen Dock`）；右键可选择「退出 Lumen Dock」，`WM_CLOSE` 或进程退出时会移除托盘图标。

动画 Hook 必须注入到**目标窗口所在的进程**（标题栏/任务栏的最小化、恢复调用发生在应用进程内）。`--auto-inject` 会在前台窗口切换时自动注入该窗口所属进程并预热 UIA 目标缓存，因此普通应用（Edge、记事本等）在窗口激活后最小化/恢复即可播放动画；首次激活后约 150–300ms 内完成 UIA 解析与缓存预热。不带 `--auto-inject` 时仅注入显式指定的 `--inject-pid` / Explorer（测试脚本使用）。

如需在后台隐藏启动（不弹出控制台窗口），可运行同目录的 `lumen-launch.exe`（无参数即 `daemon --inject-explorer --auto-inject`，也可转发参数，如 `lumen-launch.exe probe`）；直接运行 `lumendockd.exe` 仍适合在终端中查看 CLI 输出与测试。

## 测试与验证

**静态检查与单元测试：**

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
```

**真实 Windows E2E 与采样（需在交互式桌面会话运行）：**

```powershell
# 动画 E2E 与性能指标（输出 e2_metrics.csv / e2_results.json）
python -X utf8 .\scripts\e2e_test.py --cycles 10 --dwell 0.8 --tiles 24 --duration-ms 350 --out .\target\p2c_final_delivery_evidence\perf_e2e

# 真实任务栏 UIA 定位
.\target\release\lumendockd.exe uia-test --class Shell_TrayWnd

# Helper 布局与协议边界检查
python .\scripts\check_uia_helper_layout.py
```

## 性能与资源

P2-C 终局验收（2026-12-26）在最终 Release 二进制上的资源采样（600s 空闲等待 + 60s×1s 正式采样）：

| 指标（正式 60s×1s 稳态） | 实测 | P0 预算 |
| :--- | :---: | :---: |
| 句柄（Handles） | 109 | ≤ 120 |
| 线程（Threads） | 4 | ≤ 6 |
| Private Bytes | 1.402 MB | ≤ 20 MB |
| Private Working Set（PDH） | 0.449 MB | ≤ 15 MB |
| 单核 CPU 平均 | 0.0% | ≤ 0.1% |
| GDI / USER 对象 | 0 / 4 | 稳定 |
| WebView2 子进程 | 无 | 无 |

- 动画期间稳态光栅（`steady_raster`）p50 约 6.0–6.4ms；`steady_frame` p50 约 7.1ms；帧间隔 p50 约 17.0ms（≈59fps）。
- 完整数据与判定见 [P2-C 终局验收与交付报告](docs/P2_C_FINAL_ACCEPTANCE_AND_DELIVERY_REPORT.md)。

## 文档

完整文档见 [docs/README.md](docs/README.md)（按 P0 / P1 / P2 阶段整理）。

重点文档：

- [P2-C 全项目终局验收与一次性交付报告](docs/P2_C_FINAL_ACCEPTANCE_AND_DELIVERY_REPORT.md)
- [P0 性能预算与测量方案](docs/P0_PERFORMANCE_BUDGET.md)
- [P2-C CPU 终局性能与验收报告](docs/P2_C_CPU_FINAL_PERFORMANCE_AND_ACCEPTANCE_REPORT.md)
- [P2-B 任务栏定位报告](docs/P2_B_TASKBAR_TARGETING_REPORT.md)
- [P2-A 最小化延迟报告](docs/P2_A_MINIMIZE_LATENCY_REPORT.md)
- [P1-E4.1 UIA 生命周期架构 ADR](docs/P1_E4_1_UIA_LIFECYCLE_ARCHITECTURE_ADR.md)

## 项目状态

- **当前阶段**：P2-C 全项目终局验收 —— **CONDITIONAL PASS**（核心功能、安全边界、构建与真实 E2E 全部通过；空闲资源预算达标）。
- **已终止路线**：GPU（D3D11 + DirectComposition）集成正式 **NO-GO**；Minimize 零拷贝正式 **NO-GO**。保留当前纯 CPU 渲染路线与现有所有权模型。
- **已披露限制**：CPU R0 稳态单帧 p95 未达 P0 写作的 R1/R2 目标（需产品口径决策）；10,000 次动画 / 8 小时空闲 / Explorer 重启等长稳与环境矩阵项为 **NOT VERIFIED**。详见 [终局验收报告](docs/P2_C_FINAL_ACCEPTANCE_AND_DELIVERY_REPORT.md)。

## 贡献

欢迎通过 Issues / Pull Requests 参与改进。提交前请确保：

1. `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --all-features -- -D warnings`、`cargo test --workspace` 全部通过；
2. 不破坏协议、`SnapshotHeader`、Hook cloak 握手、渲染器逐字节一致等受保护边界；
3. 不重新引入常驻 GPU 设备或 WebView2 依赖。

## 品牌与 Logo

定稿 Logo 资产位于 [`assets/logo/`](assets/logo/)。主色 `#111113`（G 为负形），品牌色 `#4F46E5`，白色版用于深色背景。

| 类型 | 文件 |
| :--- | :--- |
| 矢量 SVG | `genie-logo.svg`（主色）、`genie-logo-white.svg`（白色）、`genie-logo-brand.svg`（品牌色 `#4F46E5`） |
| PNG | `genie-logo-16/32/64/128/256/512.png`、`genie-logo-white-512.png`、`genie-logo-brand-512.png` |
| Windows 图标 | `genie.ico`（16/24/32/48/64/128/256 px；已嵌入 `lumendockd.exe`，用于 exe 图标、守护进程窗口图标与系统托盘图标） |
| 横排字标 | `genie-lockup.png` |

品牌说明见 [`assets/logo/README.txt`](assets/logo/README.txt)。

## 许可证

本项目采用 [MIT License](LICENSE)。
