# P1 原型与 Gate 实验报告（Windows / Rust Genie 窗口动画）

> 阶段：P1（原型验证 / Gate 实验）
> 日期：2026-12-24
> 关联文档：[P0 技术预研](P0_TECHNICAL_RESEARCH.md) · [P0 架构提案](P0_ARCHITECTURE_PROPOSAL.md) · [P0 风险登记册](P0_RISK_REGISTER.md) · [P0 性能预算](P0_PERFORMANCE_BUDGET.md)
> 原则：本文所有数字均来自本机实测日志/CSV/BMP（原始文件在 `target/p1_evidence/`），未测得项明确写“未测”。测试环境不是干净基准机（桌面有常驻应用、曾运行全屏游戏、解析度缩放 125%），性能数字应视为该机的观测区间，而非产品承诺。

---

## 0. 结论摘要（先看这里）

**P1 判定：CONDITIONAL GO（有条件通过，可进入 P2 定向攻坚；P1 硬门槛尚未全部满足）。**

已验证可行的核心链路：

1. **Hook 可拦截并接管最小化 / 恢复**：目标进程内 `ShowWindow`、`DefWindowProcW(WM_SYSCOMMAND)` 路径 + 跨进程 `ShowWindowAsync` 实现，50 轮（100 次动画）零失败；真实任务栏鼠标点击也能触发动画（Win11 26300 上由目标窗口 `WM_SYSCOMMAND` 路径命中，且任务栏点击时 Hook 读取的鼠标位置正好在任务栏内，直接作为精准目标）。
2. **DWM 机制按预期工作**：`DWMWA_TRANSITIONS_FORCEDISABLED` 可跨进程设置；`DWMWA_CLOAK` 只能由窗口所属进程设置（跨进程 `E_ACCESSDENIED`），因此恢复无闪必须由目标进程 Hook 在收到 daemon 信号后解除 cloak —— 已用 `uncloak/uncloaked` 命名事件握手实现，50 轮后无残留 cloak。
3. **崩溃回滚成立**：动画进行中强杀 daemon，Hook 看门狗在 0.14–0.19s 内恢复窗口（cloak=0、窗口可用），目标应用存活。
4. **空闲资源达标**：daemon 空闲 Working Set 7.3MB、Private 1.26MB、CPU 0.00%、线程 5、句柄 94（无 WebView、无 GPU 设备）。
5. **PrintWindow 捕获与 UIA 定位基本可用**：4 个应用（自建 Win32 / 记事本 / 资源管理器 / 计算器 UWP 壳）PrintWindow 32/32 成功、无黑图；UIA 对 3/4 应用命中正确的任务栏按钮中心。

尚未通过的关键项（进入 P2 前需优先解决 / 决策）：

- **最小化首帧阻塞超标**：目标进程 Hook 内同步 `PrintWindow` + 首帧门控使窗口“最小化生效”耗时 **58.7–80.6ms**，超过 P0 硬上限 50ms（且远高于 20ms 目标）。
- **UIA 本地化匹配失败**：Win11 记事本任务栏名为“记事本”，标题/进程为英文 `Notepad`，打分 0 导致定位失败；Explorer 按钮也只有 50 分并存在并列风险；**首次动画**（UIA 异步未完成前）会退化为任务栏中点而非图标中心。
- **渲染仍是 CPU 软光栅基线（非 P0 的 R1 D2D，也不是 R2 D3D11+DComp）**：`render_p95` 15–59ms、每段动画丢 0–6 帧，60Hz 帧间隔 p95 超过 20.8ms 门槛；未使用 GPU。
- **UIA 一次初始化后常驻句柄 +90（94→184）**，超过 P0 空闲句柄 ≤120 目标（实测稳定，不随动画次数继续增长）；空闲 Working Set 在动画后 8s 仍为 16.16MB（较空闲 +8.8MB），未满足“10s 回到基线 +2MB”（Private 已回到 +1.1MB）。
- **未测 / 覆盖不足**：1000 次压力、Explorer 自动重启恢复（未实现 watcher/自动重注入）、WGC spike、多显示器/混合 DPI、管理员窗口、Electron/Chromium/Firefox/原生 UWP 的最小化恢复、120fps 逐帧无闪验证、8h/10000 次长稳。

---

## 1. 测试环境与约束

| 项 | 实测值 |
|---|---|
| OS | Windows 11，`RtlGetVersion` 10.0 build **26300** |
| 显示 | 单显示器，物理 1920×1080，刷新率 **144.01Hz**；系统缩放 **125%**（任务栏/桌面 dpi=120，物理任务栏 rect 0,1020–1920,1080 高 60px） |
| GPU | NVIDIA RTX 3060 Laptop（P1 未使用 GPU） |
| 工具链 | `rustc 1.100.1` / `cargo 1.100.1`（stable MSVC），VS BuildTools 2022，Windows SDK 10.0.26100.0 |
| 关键依赖 | `windows-sys 0.101.0`、`windows 0.101.0`（仅 UIA/COM）、`minhook 0.9.0`（Rust 绑定） |
| 权限 | 普通用户、同一完整性级别；**未测试** 管理员/高完整性/受保护进程 |
| 测试期间环境 | 交互式桌面；测试初期有全屏游戏（Overwatch）抢前台，之后已不在前台；桌面有若干常驻应用（Chrome、终端、QQ 等）影响 UIA 按钮列表与后台负载；Explorer 被手动重启过 3 次（用于卸载旧 Hook DLL 与验证恢复） |

> 注意：测试机的 125% 缩放暴露了 P0 未充分展开的坐标问题：未声明 DPI 感知的进程（如测试宿主 `lumen-test-app`）看到的是虚拟化坐标，而 daemon 以 PMv2 物理像素工作。P1 已在 Hook 内用 `SetThreadDpiAwarenessContext(PER_MONITOR_AWARE_V2)` 临时切换解决（见 §3.1）。多显示器/混合 DPI 仍未测试。

---

## 2. P1 实际交付范围（与 P0 计划的偏差）

### 2.1 已实现

| 模块 | 文件 | 说明 |
|---|---|---|
| 协议 | `crates/protocol/src/lib.rs` | 共享内存快照头 `SnapshotHeader`、`HookEvent`、命名对象规则（`Local\LumenDock.Snap.{pid}.{seq}` 等 5 个事件） |
| 几何 | `crates/geometry/src/lib.rs` | clean-room Rust 实现：`lamp_vertex_macos` / `lamp_vertex` / `warp_grid`，5 个单元测试通过（`cargo test -p lumen-geometry`） |
| 测试宿主 | `crates/test-app/src/main.rs` | Win32 标准窗口 `LumenTestWindowClass`，支持 `WM_APP+1/+2`、键盘 M/R、系统菜单/标题栏、任务栏点击；`SW_SHOWNOACTIVATE` 启动避免抢前台 |
| Hook DLL | `crates/hook/src/lib.rs` → `target/release/lumen_hook.dll` | MinHook 拦截 `ShowWindow`、`ShowWindowAsync`、`SetWindowPlacement`、`DefWindowProcW`、`CloseWindow`；资格过滤、DWM transitions/cloak、共享内存快照、首帧门控（80ms）、完成等待（5s）、daemon 进程死亡看门狗、`uncloak/uncloaked` 握手、线程 DPI 感知、daemon 重连循环 |
| Daemon | `crates/daemon/src/*` → `target/release/lumendockd.exe` | 隐藏消息窗口 `LumenDockDaemonWnd`、接收 `LumenDockHookEvent`、快照映射、restore 重捕获、目标定位（光标快速路径 + UIA 异步缓存 + 中点回退）、渲染调度、指标 CSV、CLI（`probe` / `capture-test` / `uia-test` / `uia-invoke` / `inject` / `daemon`） |
| 捕获 | `crates/daemon/src/capture.rs`、`hook/src/lib.rs::capture_to_bgra` | `PrintWindow(PW_RENDERFULLCONTENT)` + DIB；alpha 多数为 0 时强制不透明 |
| 渲染 | `crates/daemon/src/render.rs` | **CPU 软件光栅器**（每 quad 2 三角形、最近邻采样）+ `WS_EX_LAYERED` 幽灵窗口 + 整块 `UpdateLayeredWindow`；帧率封顶 60Hz；高精度 waitable timer + `DwmFlush` 首帧；结束时先握手 uncloak、销毁幽灵、恢复 transitions |
| 定位 | `crates/daemon/src/uia.rs` | `CUIAutomation8`→`CUIAutomation`，Button/ListItem 条件 + `FindAll`，标题/进程名/别名打分（行为参考 MIT mod 的思路，clean-room 重写）；`invoke_taskbar_button` 诊断命令 |
| 测试脚本 | `scripts/*.py` | `e2e_test.py`（appmsg / syscommand）、`crash_test.py`、`explorer_test.py`、`capture_real.py`、`resource_test.py`、`hold_test.py`、`screenshot_anim.py`、`analyze_frames.py`、`cloak_test.py`、`summarize_metrics.py` |

### 2.2 与 P0 计划的偏差（必须知道）

| P0 计划 | P1 实际 | 影响 |
|---|---|---|
| R1：D2D `DCRenderTarget` + DIB + `UpdateLayeredWindow` | 更低的 **CPU 软光栅 + GDI DIB + `UpdateLayeredWindow`**（可称 R0）；`windows` crate 的 Direct2D/DXGI feature 已声明但未使用 | 没有验证 D2D 硬件加速/WARP 性能；渲染数据只代表“最差 CPU 基线” |
| R2：D3D11 + DirectComposition + D2D spike | **未实现** | 无 GPU 合成数据，无法给出 R1/R2 决策 |
| WGC（`Direct3D11CaptureFramePool`）对比 | **未实现** | 捕获结论仅覆盖 `PrintWindow` |
| 命名管道 / 版本握手 IPC | 改为 **共享内存 + `PostMessage(注册消息)` + 5 个命名事件** | 原型可行，但无认证/版本协商/访问隔离；正式版需换管道或加校验 |
| Explorer 注入 + 自动重注入 watcher | 已提供 `--inject-explorer` 手动注入；**未实现** Explorer 重启自动重注入/监听；Hook 内增加了 daemon 重连循环 | Explorer 重启后需 daemon/外部重新注入（且已加载的 DLL 不会被二次 `DllMain` 初始化，因此重连循环是必要的） |
| 托盘 / 自启动 / 设置（Tauri 2） | 未实现 | P1 不涉及 |
| 全应用/按需注入策略 | 仅对指定 PID / Explorer 手动注入 | 未测 AV/EDR、跨位数、UIPI、受保护进程 |
| Hook 集合包含 `SetWindowPos` | 未 hook `SetWindowPos`（P0 列为“最小集合按需补”） | 某些自定义标题栏/框架的最小化路径可能漏拦，未测 |
| R1 验收 `render_p95 ≤ 8ms`、R2 `≤ 4ms` | 软光栅实测 p95 15–59ms | 未达标 |

---

## 3. 实验结论（E1–E5）

### 3.1 E1：DWM cloak / transitions / 无闪时序

**已验证事实（源码 + 实测）**

1. **跨进程权限边界**（`scripts/cloak_test.py`）：
   - 从非 owner 进程调用 `DwmSetWindowAttribute(hwnd, DWMWA_CLOAK=13, 1)` → `hr=0x80070005`（`E_ACCESSDENIED`），cloak 不生效；置 0 同样失败。
   - `DWMWA_TRANSITIONS_FORCEDISABLED=3`（值 1/0）跨进程均返回 `0x00000000`（S_OK）。
   - 结论与 P0 预判一致：**cloak 必须由窗口所属进程设置/清除**，因此 `cleanup_thread` 在目标进程内执行 `DWMWA_CLOAK=0`，daemon 仅通过 `uncloak_event` 请求并等待 `uncloaked_event`（150ms 超时）。事件句柄必须以 `EVENT_MODIFY_STATE | SYNCHRONIZE` 打开，否则 `WaitForSingleObject` 直接失败（P1 中实际踩过并修复）。
2. **50 轮稳定性**（`scripts/e2e_test.py --cycles 50 --dwell 0.65 --tiles 24 --duration-ms 300 --out target/p1_evidence/stress`）：
   - `e2_results.json`：50/50 轮全部满足 `iconic_min=true`、`iconic_rest=false`、`vis_rest=true`、`cloak_min=0`、`cloak_rest=0`、`app_alive=true`、`daemon_alive=true`。
   - `e2_metrics.csv`：100 条动画记录，`ok=100`（50 minimize + 50 restore）；`daemon.log` 无 timeout / error / `UIA_EMPTY` 记录。
   - 其中 `uncloak ack timeout` 在日志中 0 次。
3. **daemon 崩溃回滚**（`scripts/crash_test.py`）：
   - 最小化动画中（触发后 0.141s）强杀 daemon：`recovered_at_s=0.141`，窗口 cloak=0、iconic=true、存活；随后无 daemon 状态下 `WM_APP_RESTORE` 正常恢复（cloak=0、not iconic、visible）。`crash_minimize.json`。
   - 恢复动画中（触发后 0.135s）强杀 daemon：`recovered_at_s=0.185`，窗口在 0.185s 内解除 cloak 并恢复为 not iconic；随后无 daemon 的最小化/恢复均正常。`crash_restore.json`。
   - 机制：`cleanup_thread` 用 `WaitForMultipleObjects([event, daemon_process_handle])` 监听 daemon 进程退出，退出即执行 `DWMWA_CLOAK=0` + `TRANSITIONS_FORCEDISABLED=0`。
4. **离散帧视觉证据**（`scripts/screenshot_anim.py`，duration 1600ms、tiles 32、在 0.75s 截全屏；帧存于 `target/p1_evidence/frames/`）：
   - `screen_idle.bmp` / `screen_min_mid.bmp` / `screen_min_done.bmp` / `screen_rest_mid.bmp` / `screen_rest_done.bmp`（另转 `.png`）。
   - `scripts/analyze_frames.py`（窗口物理 rect 125,125–1350,975）：
     - `rest_done` 对 `idle`：窗口区 changed_ratio **0.51%**、mean_abs_diff **0.49** → 恢复完成后画面与初始一致；
     - `rest_mid` 对 `rest_done`：窗口区 changed_ratio **98.1%**、mean_abs_diff **304.3** → 恢复中途确实在渲染“幽灵”中间帧；
     - `min_mid` 对 `idle`：91.28% 变化（mean 252.1）；`min_mid` 对 `min_done`：33.1% 变化（mean 104.4）→ 最小化中帧既不同于原窗口也不同于最终桌面；
     - 任务栏按钮区域（620–680,1020–1080）在 `min_done`/`min_mid` 有 50.5% 变化，在 `rest_mid`/`rest_done` 为 0% —— 与按钮最小化/恢复状态一致。
   - 对 `min_mid` 相对 `min_done` 的差异做 20px 块 ASCII 掩码，可见从 y≈240（x≈160–1040）向下收窄到 y≈840（x≈920–1000）的**梯形/灯神尾巴形状**（首帧目标回退为任务栏中点 x=960，故收窄到 960 附近）。
5. **DPI**：显示缩放 125% 时，`lumen-test-app`（未声明 DPI 感知）返回的逻辑 rect 为 100,100–1080,780，而物理窗口为 125,125–1350,975、DWM 扩展边框 134,125–1341,966。Hook 每个入口用 `DpiAwareGuard`（`SetThreadDpiAwarenessContext(PER_MONITOR_AWARE_V2)`，Drop 时还原）后再做资格判断 / 取 rect / 光标 / DPI / PrintWindow 捕获，确保快照与 daemon 物理画布一致。目标图标尺寸按任务栏 DPI 缩放：96 DPI 为 22×33，120 DPI 实测 28×41。

**未验证 / 局限**

- **没有 120fps 逐帧录屏或高速相机检查**，无法量化“恢复无感知闪帧”；目前只有 5 张离散帧 + 时序日志 + 结束态像素一致性。
- 只在测试宿主窗口上完整跑过最小化/恢复动画；真实应用（记事本/资源管理器/计算器）只测了捕获与 UIA，未对其做 cloak/动画/无闪。
- 未验证应用自身已 cloak（`DWM_CLOAKED_APP`）时的区分逻辑在真实应用上的表现（Hook 有 `already_cloaked` 分支，但未构造场景测试）。
- 未测多显示器、混合 DPI、任务栏停靠左/上/右、自动隐藏、RDP、混合显卡。

### 3.2 E2：Hook 覆盖、Explorer 路径与稳定性

| 路径 | 触发方式 | 结果 | 证据 |
|---|---|---|---|
| 目标进程 `ShowWindow(SW_MINIMIZE/SW_RESTORE)` | `WM_APP+1/+2` | 50 轮 100 次动画全部成功，状态/ cloaking 全部正确 | `target/p1_evidence/stress/` |
| 目标进程 `DefWindowProcW(WM_SYSCOMMAND, SC_MINIMIZE/SC_RESTORE)` | 外部 `PostMessage(WM_SYSCOMMAND, SC_MINIMIZE/SC_RESTORE)` | 3 轮（6 次动画）全部成功 | `target/p1_evidence/quick_syscmd/` |
| 真实任务栏按钮点击（Win11 26300） | 注入 test-app + Explorer；UIA 解析按钮中心后用 `mouse_event` 在该点点击（点击前确认 `WindowFromPoint` 根窗口为 `Shell_TrayWnd`） | 3 轮（min/rest 各 3 次）：窗口实际 iconic→restore，cloak=0，6 条 ANIM，Explorer/test-app/daemon 全部存活 | `target/p1_evidence/explorer/explorer_results.json`、`daemon.log` |
| Explorer 侧 Hook | 以 `--inject-explorer` 注入当前用户 Explorer（pid 33676），运行 `uia-invoke` / 鼠标点击 | 注入成功、Explorer 未崩溃；但任务栏点击产生的 ANIM 日志中 `pid`（事件源）均为 **测试应用 pid**，不是 Explorer pid | 同上；`daemon.log` 中 `ANIM ... pid=16236`（应用 pid），Explorer 为 33676 |
| `ShowWindowAsync` | 已实现 minimize + restore 拦截，但未找到独立触发用例（任务栏点击命中的是目标进程路径） | **未独立验证** | — |
| `SetWindowPlacement` / `CloseWindow` | 已安装 Hook | **未验证** | — |
| Explorer 重启 | 3 次 `Stop-Process explorer` + 重启 | 每次任务栏恢复、新 Explorer pid、无崩溃；重启后旧 DLL 被卸载（`tasklist /m` 查 `lumen_hook` 命中 0） | 手动步骤记录；未做自动 watcher 测试 |
| daemon 重启后 Hook 重连 | 同一个已加载 DLL 的 Explorer / 目标进程先后连接多个 daemon 实例 | 重连循环每 300ms 查找 `LumenDockDaemon` 窗口，新 daemon 起来后重新绑定；连续 3 个不同 daemon PID 的 explorer/mouse 测试成功 | `explorer_results.json` 各次运行 |
| daemon 强杀回滚 | 见 E1 | 2/2 成功（0.141s / 0.185s） | `target/p1_evidence/crash/` |

**关于任务栏点击路径的实际观测（重要）**

- 在 Win11 build 26300 上，真实点击任务栏按钮后，触发动画的 Hook 位于**目标窗口所属进程**（日志 `pid` = 应用 pid），走的是目标窗口的 `DefWindowProcW(WM_SYSCOMMAND)` 分支。这意味着：**只要目标应用有 Hook，任务栏点击的最小化/恢复大概率不需要 Explorer 侧参与**；Explorer Hook 在这套测试中未产生动画事件。
- 但这不是跨版本定论：`ShowWindowAsync`（Explorer 常见调用之一）在 Explorer 里也被 Hook 了，却没有被这次点击触发；可能有其它任务栏行为（Aero Peek、Show Desktop、JumpList、缩略图关闭等）走别的 API。P2 需在 22H2/23H2/24H2 多版本复核调用链。
- **UIA InvokePattern 在本机不可用**：`IUIAutomationElement::GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)` 返回 `Err` 但 HRESULT 为 0；回退 `IUIAutomationLegacyIAccessiblePattern::DoDefaultAction()` 返回 `S_OK` 却不改变窗口状态。因此 Explorer 测试改用真实鼠标点击（会移动光标并在 50ms 后还原）。这也解释了为何不能只靠 UIA Invoke 做自动化测试。

**未验证 / 局限**

- 压力只有 50 轮（100 次动画），不是 Gate 要求的 1000 次；未做 10 分钟以上连续压力/内存增长曲线。
- 只在自建 Win32 窗口上做完整动画；未在 Electron / Chromium / Firefox / WinUI3 / 原生 UWP / 最大化窗口 / 视频窗口上验证。
- 未测试高完整性（管理员）窗口、以管理员运行 daemon 时的 UIPI、受保护进程、64/32 位混合；未测 AV/EDR 对 `CreateRemoteThread(LoadLibraryW)` 注入的拦截。
- 未实现 Explorer 重启自动重注入（daemon 只做一次性注入；Hook 重连只在 DLL 仍被加载时有效）。
- 未测多窗口同时最小化/恢复、`SetWindowPos(SWP_SHOWWINDOW/HIDEWINDOW)`、标题栏“最小化到任务栏”以外的关闭/隐藏路径。
- Hook 的资格过滤名单（`blocked_class`：Shell_*、Progman、ApplicationFrameWindow、Xaml 等）可能过度排除 WinUI/UWP 窗口（`ApplicationFrameWindow` 就是计算器壳窗口类），这属于有意的安全回退，但意味着 UWP 当前**不会**有动画。

### 3.3 E3：窗口截图（PrintWindow）

**实测**（`scripts/capture_real.py --iters 8`，结果 `target/p1_evidence/real_apps/real_apps.json`，原始日志 `capture_*.log`）：

| 应用 | 窗口类 | 捕获尺寸(ext) | 成功/次数 | avg ms | p50 ms | p95 ms | non-zero alpha | luma mean/std | 判定 |
|---|---|---|---|---|---|---|---|---|---|
| test-app 基线 | `LumenTestWindowClass` | 1207×841 | 8/8 | 51.28 | 59.84 | 65.53 | 0.6505 | 118.37 / 43.94 | 非黑图 |
| 记事本（Win11 新版） | `Notepad` | 684×929 | 8/8 | 32.06 | 33.18 | 38.75 | 1.0 | 52.89 / 47.32 | 非黑图 |
| 资源管理器文件夹 | `CabinetWClass` | 1313×812 | 8/8 | 50.91 | 50.36 | 56.06 | 1.0 | 30.24 / 21.91 | 非黑图 |
| 计算器（UWP 壳） | `ApplicationFrameWindow` | 402×667 | 8/8 | 20.82 | 21.25 | 25.22 | 1.0 | 49.35 / 30.60 | 非黑图 |

- 合计 32/32 成功，日志中无 `forced_opaque=true`、无 `ok=false`；BMP 采样分析均非纯黑（`looks_black=false`）。文件：`capture_{testapp,notepad,explorer,calc}.bmp`。
- 另一次早期捕获（虚拟化坐标下 966×673）20/20 成功 avg 31.45ms（`target/p1_evidence/testapp_capture.bmp`），说明耗时随像素面积变化明显。
- **延迟不达标**：P0 预算为最小化典型 ≤15ms、上限 50ms；实测大窗口 p50 已到 33–60ms，p95 最高 65.5ms。它还会同步阻塞目标窗口线程（见 E5 的 T_hold 实测 58.7–80.6ms）。
- **恢复捕获** 由 daemon 线程在恢复后执行：50 轮 stress 中 `capture_ms` p50 **36.86ms**、p95 **43.83ms**、max 45.4ms（resource_fixed 一轮曾达 88.7ms）；P0 目标 ≤30ms（缓存命中 ≤5ms），当前**无缓存**，未达标。
- 未实现 WGC spike，无法评估黄框 / 最小化瞬间出帧 / 启动延迟；未测 D3D/视频/Electron/透明窗口的 PrintWindow 表现；未测最小化/已 cloak 窗口的捕获行为。

### 3.4 E4：任务栏图标定位（UIA + 光标快速路径）

**实测**（`scripts/capture_real.py` 中 `uia-test`，日志 `uia_*.log`；任务栏 1920×1080，按钮宽 55px、高 60px）：

| 应用 | 窗口标题 | UIA 匹配按钮名 | 匹配 rect | target_x | 中心正确? | cold ms | warm ms |
|---|---|---|---|---|---|---|---|
| test-app | Lumen RealApp Baseline | `lumen-test-app.exe - 1 个运行窗口`（score 450） | 674–729 | 701 | ✓ (中心 701.5) | 246.06 | 272.38 |
| 记事本 | 使用说明.txt - Notepad | **未匹配**（任务栏名为 `记事本 - 1 个运行窗口`，score 0） | — | **None** | ✗ | 142.80 | 89.51 |
| 资源管理器 | lumen_capture_… - 文件资源管理器 | `文件资源管理器 - 1 个运行窗口 已固定`（score 50） | 179–234 | 206 | ✓ (中心 206.5) | 139.04 | 124.04 |
| 计算器 | 计算器 | `计算器 - 1 个运行窗口`（score 550） | 784–839 | 811 | ✓ (中心 811.5) | 134.45 | 103.71 |

- **准确率**：3/4 应用在单窗口、按钮未合并场景下命中中心；**本地化失败**（记事本中文按钮名 vs 英文标题/进程名）是明确缺陷；资源管理器得分仅 50，且与 test-app 同分（50）——当前依赖候选枚举顺序打破平局，若顺序变化可能选错按钮。
- **延迟**：UIA 查询 83–272ms（冷/热波动大，热查询不一定更快），**必须在后台线程**，不能阻塞动画首帧。
- **光标快速路径**：`target_for()` 在光标位于任务栏 rect 内时直接使用 `cursor_x` 并写入缓存。真实任务栏鼠标点击测试（E2）中，3 轮最小化与恢复的 `target_x` 均为 646（= 点击坐标，按钮 rect 619–674 中心 646），且**首次事件就精准**，无需等待 UIA。这是鼠标点击场景的主路径。
- **首次动画回退**：非任务栏触发（键盘/标题栏最小化）且无 UIA 缓存时，daemon 先用任务栏中心（960），同时异步 UIA 查询；实测首轮 minimize `target_x=960`，事件后 `UIA_RESOLVED ... target_x=701 elapsed_ms=231.93`，从第 2 次动画起正确。**代价是第一次动画的收拢位置错误**。
- **未测**：多显示器、任务栏左/上/右停靠、自动隐藏、合并按钮、同进程多窗口/分组、其它系统语言、键盘/快捷键恢复路径的缓存命中率、UWP 打包应用任务栏按钮（计算器虽命中了，但其动画被 `ApplicationFrameWindow` 过滤跳过）。

### 3.5 E5：渲染性能与资源

**空闲资源**（`scripts/resource_test.py`，采样 20Hz；`target/p1_evidence/resources/resources.json` 与 `resources_fixed/`）：

| 指标 | 实测（启动后约 1–2s 开始，未做 10 分钟 soak） | P0 空闲目标 | 判定 |
|---|---|---|---|
| Working Set | avg/max **7.33MB**（5s 轮 7.33；8s 轮 7.33） | 5–15MB | ✓ |
| Private Bytes | **1.26MB**（5s 轮 1.25） | ≤20MB | ✓ |
| CPU（空闲窗口内） | **0.0ms / 7.97s 与 5.0s**（0.00%） | ≤0.1% 单核 | ✓ |
| 线程 / 句柄（独立 2s 空闲进程） | 线程 **5** / 句柄 **94** | 线程 ≤6 / 句柄 ≤120 | ✓ |
| GPU | 未创建 D3D 设备（0%） | 0% | ✓（因为根本没用 GPU） |
| WebView 子进程 | 无 | 无 | ✓ |
| 句柄（UIA 查询后稳态） | **184**（+90，一次性的 UIAutomation 初始化相关，8 次与 12 次动画后均 184） | ≤120 | ✗ 超出 |

**动画期间与结束**（`resources/resources.json`，12 次动画 / 9s；`resources_fixed/resources.json`，8 次 / 6s）：

| 指标 | 实测 | P0 预算 | 判定 |
|---|---|---|---|
| 动画期间 WS 峰值 | **30.25–30.27MB**（avg 23.1–23.3） | — | 记录 |
| 动画期间 Private 峰值 | **11.59–11.61MB**（avg 7.1–7.5） | 1080p ≤40MB | ✓ |
| 动画期间句柄峰值 | **201** | — | 记录（>120） |
| 活跃窗口 CPU | **2593.8ms / 8.98s = 28.9% 单核**（第二组 28.3%） | R1 ≤40%、R2 ≤25% | 软光栅基线勉强符合 R1 放宽值 |
| 动画结束 8s 后 | WS **16.16MB**、Private **2.39MB**、句柄 184、CPU 0.0ms/7.92s | WS/Private 回基线 +2MB；10s 内释放 | Private +1.13MB ✓；**WS +8.83MB ✗**；句柄仍 184 ✗ |
| 资源释放 | 幽灵窗口、DIB、事件句柄均在 `render_genie` 结束时销毁/关闭；daemon 工作线程阻塞等待事件（0 CPU） | ≤1s | 代码路径成立；WS 未回落是分配器保留页，未做 `EmptyWorkingSet`/trim |

**渲染与帧时序**（`target/p1_evidence/stress/e2_metrics.csv`，50 次 minimize + 50 次 restore；`summary.json`；采集于 `run_test` 期间，144Hz 屏幕、代码把帧率封顶 60Hz）：

| 指标 | minimize（n=50） | restore（n=50） |
|---|---|---|
| setup_ms p50 / p95 | 6.27 / 10.24 | 8.17 / 13.27 |
| daemon 侧 first_frame_ms p50 / p95 / max | 6.27 / 10.24 / 11.95 | 25.07 / 30.64 / 32.58 |
| 恢复捕获 capture_ms p50 / p95 / max | —（快照在 Hook 内捕获） | 36.86 / 43.83 / 45.40 |
| 单帧渲染 render_p50（avg） | 7.46ms | 12.02ms |
| 单帧渲染 render_p95（avg） | 25.40ms | 22.29ms |
| 单段动画 dropped 帧 avg / p95 / max | 0.52 / 2 / 2 | 1.60 / 4 / 6 |
| 帧间隔 interval_p50 avg | 16.63ms | 19.09ms |
| 帧间隔 interval_p95 avg | 22.56ms | 24.35ms |
| 动画总时长 total_ms avg | 309.13（目标 300） | 334.15（目标 300） |
| 画布 canvas | 1391×936（首个未命中缓存帧 1443×936） | 1391×936 |

- **Hook 阻塞时间**（`scripts/hold_test.py`，6 轮，测量 PostMessage → 窗口实际 `IsIconic` / 不再 iconic）：
  - 最小化 **58.66 – 80.55ms**（含 Hook 线程同步 PrintWindow ~50ms + 等待 daemon 映射 + 首帧门控 ≤80ms + 原始 ShowWindow）。超过 P0 硬上限 50ms、远超 20ms 目标。
  - 恢复 **1.88 – 2.16ms**（恢复不在 Hook 内截图，也不等首帧；capture 在 daemon 侧做）。满足 Explorer ≤5ms 目标（本机实际在目标进程内执行）。
- **画布优化**：原 `compute_canvas` 用 `pad_x = max(w.width/2, sway)` 会把 1207×841 窗口的画布撑到 **1920×928**；改为按灯神公式的水平摆动上界 `sway = max(|dx|)/7 + 2px` 后降到 **1391×936**（面积约 −30%），50 轮 render p50 由约 9–12ms 降到 7–12ms，但 p95 仍高、且整块 `UpdateLayeredWindow`（约 5.2MB/帧）是主要开销。
- **帧节奏**：代码 `refresh_hz.min(60.0)`，未跟随 144Hz；在 60Hz 目标下 interval p95 22.6–24.4ms 已超过 20.8ms 门槛，dropped 有 0–6 帧/动画。
- **波动**：`resources_fixed` 那一轮因环境争用出现 render_p95 49–59ms、dropped 3–6、恢复 capture 88.7ms、first_frame 46.8ms；同一代码在其它轮次明显更好。本机不是隔离基准环境，不能把单轮最优当初值。
- **未测**：R1 D2D / R2 D3D11+DComp 对比；GPU 内存/引擎利用率；4K/多窗口；10 分钟空闲采样；1000/10000 次动画内存/句柄增长曲线；8h soak。

---

## 4. P1 过程中发现并修复 / 需登记的问题

| # | 现象 | 根因 | 处理 | 状态 |
|---|---|---|---|---|
| 1 | 恢复动画结束后窗口持续 `cloak=1`；`uncloak ack timeout` | `DWMWA_CLOAK` 跨进程设置返回 `E_ACCESSDENIED`，只能在窗口所属进程清除；且 `OpenEventW` 未申请 `SYNCHRONIZE` 导致无法等待 ack | 引入 `uncloak_event`/`uncloaked_event` 握手：daemon 末帧发信号→Hook `cleanup_thread` 在 owner 进程置 `DWMWA_CLOAK=0` 并回 ack→daemon 再销毁幽灵；事件打开加 `0x00100000` | 已修复并验证（stress 50 轮 cloak_rest=0、无 timeout） |
| 2 | `ShowWindowAsync(SW_RESTORE)` 路径下 daemon 立即捕获到旧尺寸/仍 iconic | `ShowWindowAsync` 只是投递到目标线程，恢复尚未完成 | restore 分支先等待 `!IsIconic` 最多 300ms，再刷新 ext/raw rect 后捕获 | 已缓解；等待会增加恢复延迟，P2 需从 Hook 传回完成事件或改用其它时序 |
| 3 | 画布异常大（1920×928）与 dropped 帧偏高 | `compute_canvas` 把水平 padding 设为 `max(w.width/2, sway)`，把画布撑到整屏宽 | 按灯神公式摆动上界 `sway = max(|dx|)/7 + 2px`；画布降到 1391×936 | 已修复（render p50 改善，p95 仍不达标） |
| 4 | 125% 缩放下 Hook 与 daemon 坐标不一致（未声明 DPI 感知的目标进程返回虚拟化 rect） | 目标进程 DPI 上下文与 daemon（PMv2）不同 | Hook 入口 `DpiAwareGuard` 临时切 PMv2 并在 Drop 还原；目标图标尺寸按任务栏 DPI（120）计算为 28×41 | 已修复；`quick_dpi` 2 轮、explorer 3 轮、hold 6 轮、resource 4 轮复测通过；**未重跑 50 轮压力**；未做快照像素级偏移验证 |
| 5 | UIA 查询后 daemon 句柄 94→184 并保持；未随着动画次数继续增长 | 首次 `CUIAutomation8` 初始化带入常驻句柄/工作线程；已在查询后 `CoUninitialize` 仍存在 | 记录为 P2 问题（建议 UIA 放入短生命周期 helper 进程，或接受并调整空闲句柄预算）；不是每次动画泄漏 | 未解决/待决策 |
| 6 | 记事本 UIA 定位失败 | Win11 记事本任务栏按钮名为本地化“记事本”，窗口标题/进程名为英文；打分只看标题/进程/别名表（仅浏览器别名） | 记录；P2 需本地化别名表 / 读取任务栏按钮关联的 AppUserModelID / 用图标或窗口关联信息 | 未解决 |
| 7 | 首次非任务栏触发动画收拢到任务栏中点 | UIA 异步查询未完成时的回退是任务栏中心；UIA 冷查询 100–250ms | 记录；P2 可在窗口创建/前台切换时预热，或使用光标快速路径/先播后校正 | 未解决 |
| 8 | 动画结束后 WS 仍 +8.8MB（16.16 vs 7.33MB），Private 仅 +1.1MB | 分配器保留已释放页，未调用 working set trim；快照/画布 Vec 已释放 | 记录；P2 评估 `SetProcessWorkingSetSize`/`EmptyWorkingSet` 或池化复用；以 10 分钟采样复核 | 未解决 |
| 9 | Explorer / 目标进程卸载 Hook 只能重启进程 | Hook 无卸载/停用接口；重复 `LoadLibraryW` 不会触发 `DllMain`，旧 DLL 绑定失效 daemon | 加入 `init_thread` 常驻重连循环（300ms 轮询 daemon 窗口，daemon 消失时清空 `DAEMON_HWND` 快速退化；新 daemon 出现时重置 SEQ 并重绑）；测试结束用重启 Explorer 清理注入 | 重连已验证；受控卸载/升级机制仍缺（P2 设计） |
| 10 | `ShowWindowAsync`/`SetWindowPlacement`/`CloseWindow` 最小化分支虽已实现但未被独立测试覆盖 | 任务栏点击命中目标进程 `WM_SYSCOMMAND` 路径 | 在 Gate 表中标为未验证，不假设其正确 | 待测 |
| 11 | UIA InvokePattern 不可用（`GetCurrentPatternAs` 返回 HRESULT 0 错误；Legacy `DoDefaultAction` 返回 S_OK 但无效果） | 本机任务栏按钮 UIA 提供者行为；非本项目代码问题 | 测试改用 `mouse_event` 点击任务栏（并保存/还原光标） | 仅影响自动化测试手段 |

**原型代码安全告诫（P1 仅为实验原型，不可直接用于生产）**

- Hook 资格过滤会跳过 `ApplicationFrameWindow` / `Shell_*` / XAML 类窗口；这是安全退化，但也意味着当前不支持 UWP/WinUI 动画。
- 共享内存名、事件名可预测（`Local\...`），无访问控制；仅适合本机受控测试。
- Hook 线程内同步 `PrintWindow` 直接阻塞目标 UI 线程（最小化实测 59–81ms），若目标进程是 Explorer 且触发其侧 Hook，会明显卡任务栏（P0 预算 ≤5ms）；当前 Explorer 路径未实际走到 Hook 内截图（任务栏点击走目标进程），但设计上必须消除这种可能。
- 旧 `DAEMON_PROC` 句柄在 daemon 重启时不关闭（避免与仍在等待的 cleanup 线程竞争），会按重启次数累积少量句柄；原型可接受，生产需引用计数管理。
- 每次动画创建 1 个 cleanup 线程 + 多次事件/节映射；50 轮下稳定，但 1000/10000 轮与线程创建成本未验证。
- `capture_to_bgra` 在 >50% 像素 alpha=0 时将全图强制不透明（可能改变带圆角/透明区域窗口的观感），未做视觉验证。

---

## 5. P0 §13.2 Gate 对照

> 状态：PASS = 有实测证据满足；PARTIAL = 部分满足或有条件；FAIL = 实测不满足；NOT TESTED = 未做。

| # | P0 硬门槛 | P1 结果 | 状态 |
|---|---|---|---|
| G1 | 无 Explorer 崩溃/挂起；**1000 次**最小化恢复循环存活、UI 可操作、无残留 cloaked/transitions | Explorer 注入后运行鼠标点击 3 轮 + UIA 测试无崩溃；重启 3 次正常；但压力只有 **50 轮**（目标进程路径），未做 1000 轮、未做 Explorer 侧高频循环 | **PARTIAL / 未达数量** |
| G2 | 标准 Win32 1080p 窗口恢复无可感知闪帧（120fps 录制/高速相机检查）；首帧空隙 ≤1 帧或 G1 ≤16–33ms | 离散 5 帧像素证据（结束态与初始一致 0.51%，中帧明显不同）证明渲染发生；但**无 120fps 逐帧/高速相机验证**；最小化 Hook 阻塞 58.7–80.6ms（>50ms 硬上限），“首帧门控”超过 1–2 帧预算 | **FAIL / 未验证** |
| G3 | 任务栏定位准确率 ≥95%（单窗口/未合并）；UIA 不阻塞 UI 线程 >20ms | 4 个真实应用中 3 个正确（记事本本地化失败）；UIA 异步执行不阻塞渲染线程；但首次动画未命中缓存时回退错误、Explorer 评分低有并列风险；多窗口/多屏/多语言未测 | **PARTIAL** |
| G4 | 空闲（10 分钟后 60s 平均）CPU ≤0.1%、GPU 0%、Private/WS ≤15MB（目标 5–10MB）、无线程/句柄超标、无 WebView | 启动后 1–2s 采样：WS 7.33MB、Private 1.26MB、CPU 0.00%、线程 5、句柄 94、无 WebView、无 GPU。**未做 10 分钟 soak**；UIA 初始化后句柄 184 >120 | **PARTIAL（含句柄 FAIL）** |
| G5 | 动画结束 1s 内释放临时资源；10s 内内存回基线 +2MB；1000 次后无单调增长 >5MB、句柄/GDI/USER 稳定 | 幽灵/DIB/事件在结束时销毁；Private 回 +1.1MB ✓；**WS 仍 +8.8MB ✗**；句柄稳定在 184（不随动画次数增长，但高于空闲 94）；未做 1000 次增长曲线 | **PARTIAL / FAIL(WS, 句柄预算)** |
| G6 | 截图/设备失败/daemon 被杀时 100% 回退原生，不留下隐藏/被禁用过渡的窗口 | daemon 强杀 2/2：0.14–0.19s 内 cloak 清零、窗口可正常恢复；捕获失败分支代码存在但未实测；DWM 属性残留无法通过 API 读回直接验证（`DWMWA_TRANSITIONS_FORCEDISABLED` Get 返回失败） | **PARTIAL（回滚 PASS，失败注入分支未测）** |
| G7 | 帧率/帧时间：60Hz p95 帧间隔 ≤20.8ms、最大 ≤2×、连续丢帧 ≤3；首帧/恢复捕获时间达标 | minimize interval_p95 avg 22.56ms（178 个 interval 的 p95 per-animation 平均）；restore 24.35ms；dropped p95 restore 4；render_p95 15–59ms；restore capture p50 36.9ms（>30ms）；Hook hold 59–81ms（>50ms）| **FAIL（软光栅基线）** |
| G8 | 许可证：无 GPL 代码复制、第三方声明完整 | geometry/Hook/daemon 为 clean-room Rust；仅行为参考 MIT 的 mod 公式；未复制 Windhawk/TranslucentTB（GPL-3.0）代码；`Cargo.toml` 依赖均为 MIT/Apache 类（minhook crate 需在正式版复核其许可证与上游 MinHook BSD-2-Clause 声明） | **PASS（以源码审查为准，发布前需生成 NOTICE）** |

**对照 P0 §13.3 早停条件**：未触发“Explorer/跨进程 DWM 全面不可用”这类致命项；但“首帧/帧率在 CPU 基线不可接受”已在实测中出现——这意味着 **P2 必须先验证 GPU/硬件渲染路径**，否则产品体验不达标。综合判定为 **CONDITIONAL GO**（核心机制成立，性能/覆盖/本地化/句柄预算需在 P2 关闭）。

---

## 6. 风险与未决问题（P1 收尾清单）

1. **Hook 侧同步捕获阻塞**：PrintWindow 50–80ms 在目标 UI 线程内发生。若走 Explorer Hook（某些 Win11 版本/操作可能）会直接冻结任务栏。需要：G2 模式（捕获即放行，接受 ≤1 帧空隙）、独立捕获线程/进程、或 WGC + 预捕获。
2. **渲染路径未达性能门槛**：软光栅 + 整块 `UpdateLayeredWindow` 无法在 60Hz 下稳定 p95 ≤20.8ms；144Hz 完全未利用。必须做 R1（D2D）与 R2（D3D11 + DirectComposition + D2D）spike，并测冷启动 vs 空闲预算取舍。
3. **真实应用覆盖未知**：只有自建 Win32 窗口跑过完整动画；Chromium/Electron/Firefox/WinUI3/UWP 的 cloak 行为、PrintWindow 内容、`ApplicationFrameWindow` 过滤、最大化/多窗口分组均未验证。
4. **任务栏调用链版本差异**：当前 build 26300 是目标进程 `WM_SYSCOMMAND` 路径；22H2/23H2/24H2 是否一致？`ShowWindowAsync` 等 Explorer 侧调用是否会在某些操作出现？需要多版本矩阵或可配置降级。
5. **UIA 本地化与准确性**：记事本失败、Explorer 低分并列、首次动画回退错位、UIA 83–272ms 延迟与 +90 常驻句柄。建议：本地化别名表 + AppUserModelID + 按钮 rect 与窗口关联校验；UIA 放独立 helper；增加“任务栏按钮位置合理性”约束（只在按钮行内选最高分、平局时结合前台窗口/光标/上次位置）。
6. **注入与分发可行性**：`CreateRemoteThread(LoadLibraryW)` 需要同权限；高完整性窗口无法注入 → 必须优雅跳过（当前未测）；AV/EDR 误报、签名/用户授权成本未评估；按需注入覆盖“窗口刚出现即被最小化”有竞态；UWP 打包进程注入与 Hook 可行性未知。
7. **生命周期与升级**：Hook DLL 无卸载/更新接口，只能重启进程；Explorer 重启需自动重注入 watcher（当前无）；daemon 重启依赖 Hook 重连循环（已实现，但需更正式握手/版本校验）。
8. **内存与句柄预算**：动画后 WS 不回落（+8.8MB）；UIA 常驻句柄 +90；多窗口并发/长时间运行未知；共享内存/事件命名无隔离。
9. **多显示器/DPI/高刷**：只测了单屏 125% 缩放；混合 DPI、竖屏、任务栏停靠方向、自动隐藏、144Hz 输出（当前强制 60Hz）均未测。
10. **无闪的严格证明缺失**：未做高帧率录屏；cloak/uncloak 与首帧的顺序只在代码与日志层面验证；实际 DWM 呈现是否出现 1 帧透明/背景需要设备级验证。
11. **测试环境污染**：性能数据受后台应用、UIA 扫描、系统波动影响较大（同一代码 render_p95 15→59ms），P2 需要固定环境/重复轮次与分位数定义。

---

## 7. 建议的 P2 首批实验与验收标准（若接受 CONDITIONAL GO）

按优先级（每项都有明确的“继续/放弃”判据）：

| 优先级 | 实验 | 最小实现 | 验收标准 |
|---|---|---|---|
| P2-1 | **R2：D3D11 + DirectComposition + D2D**（并补 R1 D2D DCRenderTarget 基线） | 复用现有 `lumen-geometry` 网格与幽灵窗口生命周期；动画期间创建/销毁，动画外不保留设备；测冷启动/复用/释放 | 60Hz：render p95 ≤4ms（R2）/≤8ms（R1）、dropped=0、帧间隔 p95 ≤16.7ms；动画结束 1s 内 GPU 资源释放、10s 内 WS 回基线 +2MB；稳态空闲 WS ≤15MB、GPU 0% |
| P2-2 | **捕获路径重构**：G2（捕获即放行）与 WGC spike | Hook 内不阻塞等待首帧；比较 PrintWindow（目标进程线程 vs daemon 线程）与 WGC（黄框、`IsBorderRequiredSupported`、最小化/ cloaked 行为）；失败回退 | T_hold minimize ≤20ms 目标 / 硬上限 50ms；首帧 T_first_present ≤33ms（G1）或空隙 ≤1 帧（G2）；4 类应用捕获成功率 ≥95%、p95 延迟 ≤30ms |
| P2-3 | **UIA 定位与首帧目标** | 本地化别名/AppUserModelID 匹配；UIA helper 进程或常驻但受控；首次动画预热/缓存；任务栏按钮 rect 合理性校验 | 20 个窗口/5 类应用、中/英系统：准确率 ≥95%；UIA 延迟 p95 ≤150ms 且不影响动画线程；首次键盘恢复也能命中（缓存/预热）；helper 使 daemon 稳态句柄 ≤120 |
| P2-4 | **稳定性 Gate 复核** | Open/close 自动重注入 watcher；受控清理/卸载；1000 次循环（目标进程 + Explorer 注入场景）、20 次 Explorer 重启、daemon 强杀；10 分钟空闲 + 8h soak | 1000 次 0 崩溃、0 残留 cloak/transitions、句柄/GDI/线程无增长、内存漂移 <5MB；Explorer 重启后自动恢复动画能力；空闲 WS ≤15MB、句柄 ≤120、CPU ≤0.1% |
| P2-5 | **应用矩阵与多屏/DPI** | 在 Electron / Chromium / Firefox / WinUI3 / UWP / 管理员窗口中各选 1–2 个测最小化/恢复、cloak、无闪、跳过策略；多显示器/混合 DPI/竖屏/停靠方向 | 普通 Win32 类达标；不支持类型明确跳过且不产生副作用；多屏按窗口所在 monitor 选任务栏与 DPI；高完整性窗口零注入尝试并原样回退 |
| P2-6 | **无闪客观证据** | 120fps/240fps 屏幕录制或捕获卡，统计 cloak/uncloak 与首帧区间的黑帧/背景帧数 | 恢复过程无可见背景/黑帧（或 ≤1 帧且不可感知）；最小化首帧无窗口空洞 |

**P1 阶段到此停止，不进入 P2 编码，等待审核。**

---

## 8. 证据索引与复现

### 8.1 代码位置

- 协议：`crates/protocol/src/lib.rs`
- 几何：`crates/geometry/src/lib.rs`（`lamp_vertex_macos` L39、`lamp_vertex` L75、`warp_grid` L88、`canvas_bounds` L139）；测试 `cargo test -p lumen-geometry` → 5 passed
- Hook：`crates/hook/src/lib.rs`（`DpiAwareGuard` L99、`cleanup_thread` L406+、`begin_animation` L469+、`show_window_hook` L654+、`init_thread` 重连循环 L855+）
- Daemon：`crates/daemon/src/daemon.rs`（`handle_event`、`target_for`、`spawn_uia_lookup`、`cmd_uia_test`、`cmd_uia_invoke`、`cmd_capture_test`）；`render.rs`（`compute_canvas`、`raster_tri`、`render_genie`）；`capture.rs`；`uia.rs`；`win.rs`
- 测试宿主：`crates/test-app/src/main.rs`

### 8.2 原始证据（`target/p1_evidence/`）

| 目录/文件 | 内容 |
|---|---|
| `stress/e2_results.json`、`e2_metrics.csv`、`daemon.log`、`summary.json` | 50 轮 appmsg 压力：100 次动画全部成功、cloak 0、指标统计 |
| `quick_dpi/`、`quick_syscmd/` | DPI 修复后 2 轮回归；`WM_SYSCOMMAND`（DefWindowProcW）3 轮 |
| `crash/crash_minimize.json`、`crash_restore.json`、`daemon_*.log` | daemon 强杀回滚（0.141s / 0.185s） |
| `explorer/explorer_results.json`、`daemon.log`、`metrics.csv` | 任务栏真实点击（合成鼠标）3 轮；源 pid 为目标应用 |
| `real_apps/real_apps.json`、`capture_*.log/.bmp`、`uia_*.log`、`uia_*.log` | 4 个应用的 PrintWindow 捕获统计、BMP、UIA 候选与延迟 |
| `resources/resources.json`、`resources_fixed/resources.json`、`samples.csv`、`daemon.log` | 空闲/动画/结束后资源采样（两份：含 COM guard 前后，句柄均为 94→201→184） |
| `frames/screen_{idle,min_mid,min_done,rest_mid,rest_done}.bmp/.png` | 慢速动画（1600ms）离散全屏帧；`scripts/analyze_frames.py` 输出像素差异 |
| `hold/hold_results.json` | Hook 阻塞时间（minimize 58.66–80.55ms；restore 1.88–2.16ms） |
| `testapp_capture.bmp`、`analyze_genie_tmp.py`（早期/临时文件） | 早期捕获与 ASCII 形状掩码脚本 |

### 8.3 复现命令（在 `G:\Github-Warehouse\Lumen Dock`）

```powershell
# 构建
cargo build --release -p lumendockd -p lumen-hook -p lumen-test-app
cargo test -p lumen-geometry

# 快速 2 轮回归
python scripts\e2e_test.py --cycles 2 --dwell 0.7 --tiles 24 --duration-ms 350 --out target\p1_evidence\quick_dpi
# 50 轮压力（约 70s）
python scripts\e2e_test.py --cycles 50 --dwell 0.65 --tiles 24 --duration-ms 300 --out target\p1_evidence\stress
# 系统菜单路径
python scripts\e2e_test.py --cycles 3 --trigger syscommand --out target\p1_evidence\quick_syscmd
# daemon 崩溃回滚
python scripts\crash_test.py --mode minimize
python scripts\crash_test.py --mode restore
# Hook 阻塞 / 资源 / 捕获+UIA / 帧截图
python scripts\hold_test.py
python scripts\resource_test.py --idle-s 5 --post-s 5 --cycles 4 --out target\p1_evidence\resources_fixed
python scripts\capture_real.py --iters 8
python scripts\screenshot_anim.py
python scripts\analyze_frames.py
# 任务栏真实点击（会注入 Explorer 并用合成鼠标点击任务栏按钮；测试后应重启 Explorer 卸载 DLL）
python scripts\explorer_test.py --cycles 3 --dwell 1.0 --trigger mouse
```

> 注意：`explorer_test.py` 的 UIA 自动 `Invoke` 在本机无效，需用 `--trigger mouse`；点击会短暂移动光标并在点击后还原。测试完成后建议重启一次 `explorer.exe`，确认 `tasklist /m /fi "imagename eq explorer.exe"` 中不再加载 `lumen_hook.dll`（本次收尾已执行，未加载）。
