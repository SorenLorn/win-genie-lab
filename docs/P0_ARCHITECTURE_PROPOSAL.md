# P0 架构建议提案：Rust macOS Genie 窗口动画（Windows）

> 配套文档：[技术预研](P0_TECHNICAL_RESEARCH.md) · [风险登记册](P0_RISK_REGISTER.md) · [性能预算](P0_PERFORMANCE_BUDGET.md)  
> **说明**：本文件是架构建议，不是已实现代码；P0 阶段未创建任何项目源码。图中/伪代码为设计说明。

## 0. 目标、范围与非目标

### 0.1 目标（v1 / P1 验证范围）

- Windows 11 后台常驻程序，开机自启，单实例；
- 标准权限（medium integrity）下，对普通桌面应用窗口实现：
  - 最小化：窗口像 Genie 一样扭曲收缩到任务栏对应应用图标位置；
  - 恢复：从任务栏图标位置反向展开到窗口原位置；
- 空闲时 CPU 接近 0%，空闲私有工作集目标 5–15 MB；
- 动画期间按需使用 GPU/CPU，动画结束立即释放临时渲染资源；
- 不依赖 Windhawk，不修改系统文件，不替换 Explorer，不安装内核驱动/服务；
- 配置界面后续可用 Tauri 2，但按需独立启动，不常驻 WebView；
- 后续可扩展为 macOS 风格 Dock（本阶段不实现）。

### 0.2 非目标 / 明确不做（v1）

- **不做**启动动画与关闭动画（windhawk mod 中为 experimental；关闭动画需吞 `WM_CLOSE`、长时间阻塞 UI 线程，风险远大于收益）；
- **不做**全局所有进程注入（除非 P1 Gate 证明定向注入覆盖不可接受且用户明确接受风险）；
- **不绕过** UIPI/受保护进程/反作弊/安全桌面；
- **不修改**任务栏视觉树（不采用 TranslucentTB 的 TAP/XAML Diagnostics/SWCA 方案）；
- **不替换** Explorer，不修改注册表系统设置（仅用户级配置与 HKCU Run 自启动）；
- **不**常驻 WebView2 / GPU 渲染设备（除非 E5 证明必要且仍在预算内）。

---

## 1. 架构原则

1. **Fail-open（失败回退原生）**：任何 Hook/截图/设备/超时失败，必须恢复到“未接管”状态，让系统原生最小化/恢复完成；绝不把窗口留在 cloaked/隐藏/transition 被禁用状态。
2. **最小注入、最小 Hook 面**：Hook DLL 只包含“同步时序 + 最小状态通知”，不做渲染、不做 UIA、不做复杂 COM、不常驻大内存；优先定向注入 Explorer + 目标/前台进程。
3. **绝不阻塞 Explorer UI 线程**：跨进程调用带超时；不在 Explorer 线程做 `PrintWindow` 长阻塞或 UIA 全树遍历；复杂工作交给 daemon 工作线程。
4. **快照与渲染在正确进程/线程**：注意 `PrintWindow` 需要目标 UI 线程响应，避免“Hook 阻塞目标线程 + daemon 调 PrintWindow → 死锁”；最小化快照优先在目标 Hook 线程自调用捕获或改用不依赖目标线程的 WGC；恢复在 cloak 后目标线程空闲，可由 daemon 捕获。
5. **事件驱动、无轮询**：主消息循环阻塞等待，WinEvent/窗口消息/进程等待句柄驱动；空闲无周期定时器。
6. **有界资源、懒加载、即用即还**：图形 DLL/设备/纹理/大 DIB 仅在动画期间持有；快照缓存必须有总量上限或改为恢复时重捕获；禁止无限 `unordered_map<HWND, full DIB>`。
7. **版本化、可诊断、可关闭**：IPC 协议带版本号与能力协商；Hook DLL 与 daemon 版本不匹配时拒绝加载/自动回退；提供 `--safe-mode`/`--disable-hooks` 开关与日志。
8. **不信任跨进程输入**：IPC 校验客户端 PID/会话/用户 ACL；共享内存头校验 magic/version/size；长度与坐标范围校验。

---

## 2. 总体架构图

```mermaid
flowchart TB
    subgraph Session["用户会话 (medium integrity)"]
        D["lumendockd.exe<br/>Rust daemon (single instance)"]
        T["托盘图标 / 原生菜单<br/>Shell_NotifyIcon"]
        W["lumendockd 主线程<br/>Win32 消息循环 + WinEvent"]
        I["IPC Server<br/>Named Pipe + Shared Memory"]
        L["TaskbarLocator<br/>UIA / 光标快速路径 / 缓存"]
        C["Capturer<br/>PrintWindow / WGC"]
        R["Renderer 线程<br/>R1 D2D+ULW / R2 D3D11+DComp"]
        CW["ExplorerWatcher<br/>TaskbarCreated / PID / 显示器"]
        U["lumen-settings.exe<br/>Tauri 2 (按需, 非常驻)"]
        H1["lumen-hook-x64.dll<br/>注入 explorer.exe"]
        H2["lumen-hook-x64.dll<br/>注入目标/前台应用"]
        G["幽灵覆盖窗口<br/>topmost, no-activate"]
    end
    T --> D
    W --> D
    W --> L
    W --> C
    W --> R
    I --> D
    CW --> D
    U -->|"Named Pipe (配置/状态)"| I
    H1 -->|"Pipe: 事件 + 共享内存句柄"| I
    H2 -->|"Pipe: 事件 + 共享内存句柄"| I
    D -->|"Inject (DLL 路径)"| H1
    D -->|"Inject (按需)"| H2
    R --> G
    H1 -.->|"DWM cloak/transitions"| H2
```

**核心数据流**：Hook DLL 捕获同步前置事件 → 做最小 DWM 设置/快照 → 把带版本的事件与共享内存交接给 daemon → daemon 负责 UIA 定位、渲染、时序结束与恢复；Hook DLL 保留看门狗负责异常时还原窗口状态。

---

## 3. 进程与模块划分

### 3.1 进程清单

| 进程/模块 | 形态 | 权限 | 是否常驻 | 职责 | 预期空闲资源（设计目标，待实测） |
|---|---|---|---|---|---|
| `lumendockd.exe` | Rust 原生 Win32 可执行 | `asInvoker`（medium） | 是 | 主循环、托盘、配置、IPC、Explorer 监控、任务栏定位、截图、渲染、Hook 注入管理 | 私有工作集目标 5–15 MB；CPU≈0；GPU≈0 |
| `lumen-hook-x64.dll` / `lumen-hook-x86.dll` | Rust `cdylib`（极小） | 与宿主相同 | 随宿主（Explorer/应用）进程 | 内联 Hook 生命周期 API；同步禁用 transitions/cloak；最小快照；与 daemon 通信；看门狗回滚 | 每个注入进程增加尽量 <1–2 MB 工作集（目标，待测） |
| `lumen-settings.exe` | Tauri 2（独立可执行） | medium | **否**，按需启动、关闭即退出 | 设置界面、读取/保存配置、预览开关；通过命名管道与 daemon 通信 | 仅打开期间有 WebView2 内存；退出后释放 |
| （可选 P2）渲染/截图辅助进程 | Rust | medium | 否/短时 | 仅在需要 GPU 崩溃隔离时使用，P1 不做 | 不纳入 P1 预算 |

> **为什么 daemon 不做 Windows 服务**：服务运行在 Session 0，无法直接操作用户桌面窗口/Hook/托盘（Session 0 隔离）；开机自启用用户登录时运行的 HKCU Run 或任务计划“登录时”即可。

### 3.2 Daemon 模块划分（建议 crate 结构，P1 再创建代码）

```text
lumen-dock/
  crates/
    protocol/      # IPC 消息、共享内存头、配置结构、版本/能力常量（纯 Rust，无 Win32）
    geometry/      # Genie lamp 曲线、网格/四边映射、坐标裁剪、DPI 缩放（纯数学，可单元测试）
    hook/          # cdylib: DllMain/初始化导出、内联 Hook、共享内存快照、看门狗（windows-sys + MinHook/retour）
    daemon/        # bin: 主循环、托盘、配置、ExplorerWatcher、注入器、IPC server
      render/      # Renderer trait + R1 D2D/ULW + R2 D3D11/DComp/D2D
      capture/     # Capturer trait + PrintWindow + WGC + BitBlt fallback
      taskbar/     # UIA 定位器（专用线程）、任务栏/显示器/DPI 枚举、缓存
      win/         # Win32 消息窗口、WinEvent、DWM、进程/权限辅助
    settings-ui/   # Tauri 2 独立设置程序（按需启动）
```

各模块职责：

1. **主进程/Controller（`daemon`）**
   - 单实例命名互斥量；第二实例通过注册消息唤醒已有实例（参考 TranslucentTB 模式）。
   - 主消息窗口：`RegisterWindowMessage("TaskbarCreated")`、自定义 IPC/控制消息、托盘回调；消息循环阻塞等待，无空闲定时器。
   - 每个 HWND 的动画状态机（`Idle → Capturing → Starting → Animating → Teardown/Fallback`）；全局并发上限（如同时最多 1–2 个动画，避免拖垮 GPU/CPU；多窗口同时最小化排队或直接回退）。
   - 超时 watchdog（仅动画期间启用，结束即取消；不常驻周期定时器）。
   - 日志（滚动/限大小，空闲不写盘；错误时写盘）、崩溃转储/重启恢复策略（daemon 崩溃后由 Hook DLL 看门狗还原窗口）。
2. **ExplorerWatcher / ProcessWatcher**
   - 启动时等待 `Shell_TrayWnd` 出现（Explorer 可能晚于 daemon 启动）；
   - 监听 `TaskbarCreated` 广播 + WinEvent `EVENT_OBJECT_CREATE/DESTROY` + `OpenProcess(SYNCHRONIZE)` 等待 Explorer 进程句柄；
   - Explorer 重启：取消所有 in-flight 动画、关闭幽灵窗口、清理与旧任务栏相关的 HWND/缓存、对旧 Explorer 的 Hook 不主动卸载（进程退出自然释放）；等待新 `Shell_TrayWnd` 后重新注入 Hook DLL；记录 30 秒内重启次数防崩溃循环（超过阈值进入安全模式，不注入并提示）。
   - 监听 `WM_DISPLAYCHANGE`/`WM_DPICHANGED`/`WM_SETTINGCHANGE`，刷新显示器/任务栏/DPI 缓存，必要时中止当前动画。
3. **Injector / HookManager**
   - 保存 Hook DLL 路径（安装目录；**不复制到 `%TEMP%`**，除非安装目录对 Explorer 不可读——独立安装到 `Program Files` 或用户可读目录通常可读）；
   - 注入方式（P1 评估）：`CreateRemoteThread(LoadLibraryW)` / `NtCreateThreadEx` / 队列 APC（`NtQueueApcThread`）或 `SetWindowsHookEx` 触发加载；对 Explorer 启动后注入一次；对前台窗口所属进程按需注入（`EVENT_SYSTEM_FOREGROUND` 或窗口创建事件触发，记录已注入 PID，避免重复）。
   - 注入前检查：同会话、同用户、目标完整性级别 ≤ 自身（`GetTokenInformation(TokenIntegrityLevel)`）、非系统关键进程/非游戏/非保护进程/非安全桌面、非本程序进程；失败则跳过并回退原生。
   - 版本握手：Hook DLL 导出 `LumenHookInit(version, pipeName, daemonPid, ...)`；daemon 校验版本；不匹配则不启用 Hook。
   - **卸载策略**：不调用 `FreeLibrary` 强制卸载；通过 IPC/共享原子标志“逻辑禁用”或让 Explorer 重启自然释放。更新程序时要求重启 Explorer（提示用户）或在下次登录生效。
4. **TaskbarLocator（`taskbar`）**
   - 专用 UIA 线程（`CoInitializeEx(COINIT_MULTITHREADED)` 或 STA 专用线程，避免阻塞主消息循环）；按请求异步/带超时查询；
   - 定位 `Shell_TrayWnd`/`Shell_SecondaryTrayWnd`、任务栏 rect、停靠边（`SHAppBarMessage(ABM_GETTASKBARPOS)`/GetWindowRect）、`TaskbarAl`、每监视器 DPI；
   - 目标优先级：
     1. **光标点击快速路径**（Hook 传递事件时刻 `GetCursorPos`；若光标在任务栏 rect 内，目标 X = 光标 X；用于点击任务栏按钮）；
     2. UIA 查询（按窗口标题/进程名/别名打分，类似 mod `GetTaskbarButtonX` 但改进：考虑 `IsOffscreen`、`BoundingRectangle`、按钮 `AutomationId`/`ClassName`、分组子项、任务栏方向/对齐、多窗口时优先当前窗口所属组；缓存带 TTL 与任务栏布局版本号）；
     3. 回退：任务栏应用区域中心/屏幕中心，或跳过动画（设置 `allow_fallback_target=false` 时）；
   - 缓存有界（LRU，例如最多 128 个 HWND / 进程项），Explorer 重启/任务栏变化/DPI 变化时清空。
   - 关键约束：UIA 查询不得在 Hook 线程/Explorer 线程同步执行；动画首帧（`t=0` 恒等变换）不依赖目标，目标可在第 1–2 帧前异步更新，避免等待 UIA 导致首帧延迟。
5. **Capturer（`capture`）**
   - 后端抽象：`PrintWindow(PW_RENDERFULLCONTENT)` / `WGC (GraphicsCaptureSession)` / `BitBlt`（仅特殊回退，不用于普通窗口避免遮挡内容）；
   - 输入：HWND、`DWMWA_EXTENDED_FRAME_BOUNDS` 几何、是否 cloaked/是否最小化；
   - 输出：预乘 BGRA8 32 位 DIB/GPU 纹理 + 宽高 + stride + 来源元数据；
   - 最小化路径的快照在 **目标窗口 Hook 线程内** 做（`PrintWindow` 自调用）并写入共享内存；或评估 WGC 在 daemon 端抓取（需 E3 验证最小化瞬间是否还能出帧）。
   - 恢复路径：优先使用最小化缓存的快照（如保留且尺寸匹配）；否则在目标恢复后 cloaked 状态由 daemon 线程 `PrintWindow`（目标 UI 线程空闲）或 WGC 抓取；带总耗时上限与失败回退。
   - 快照缓存策略（P1 实测后定）：默认**不保留全尺寸缓存**（满足 5–15MB 空闲预算），恢复时重捕获；若实测恢复捕获首帧延迟超标，则引入总量上限（如 ≤8MB）的压缩快照（JPEG/WebP/PNG）或低分辨率首帧 + 高分辨率延迟加载，但需计入空闲预算。
6. **Renderer（`render`）**
   - 单独线程（可常驻等待事件，空闲阻塞；或按需创建后退出，P1 对比）；渲染后端通过 trait 抽象：
     - **R1（基线，低风险）**：`ID2D1DCRenderTarget` + DIB + `UpdateLayeredWindow` 的 `WS_EX_LAYERED` 幽灵窗口（等价 mod Modern 路径，但优化：复用/预分配几何、减少每帧对象分配、按需 tile 数、VSync 节奏）。
     - **R2（长期高性能）**：D3D11 + DXGI SwapChain（预乘 alpha + flip model）+ DirectComposition `IDCompositionTarget`/`IDCompositionVisual` + D2D `ID2D1DeviceContext`；窗口 `WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`；`Present(1,0)` 同步 vsync。
   - 资源生命周期：每次动画结束后释放 swapchain/RTV/SRV/纹理/D2D bitmap/幽灵窗口/DIB；是否短时保活 D3D11 设备由 E5 实测决定（保活会增加空闲工作集/显存，破坏 5–15MB 预算；冷启动可能增加首帧延迟）。
   - 网格优化：Genie 网格顶点在 CPU 计算（35×35 约 1.3k 顶点，成本极低）；R2 下用实例化/动态顶点缓冲或 Direct2D 批量三角形；避免每 tile 创建 PathGeometry（可预生成单位四边形/四边形索引或使用三角网格 + 纹理坐标，彻底消除 1225 个 COM 对象/帧的分配）。
   - 自检测：启动/首次使用检测 `GraphicsCaptureSession.IsSupported()`、DComp/D3D11 可用性、WARP 回退；不支持则 R1；R1 不可用则回退原生。
7. **IPC Server + Protocol（`protocol`）**
   - 命名管道 `\\.\pipe\LumenDock-<sid>`（当前用户 ACL + 校验客户端 PID/用户 SID，禁止远程/其他会话/高权限意外的客户端）；
   - 消息帧：`magic/version/type/seq/pid/hwnd/payload_len`；使用长度前缀 + 固定上限（防恶意/损坏输入）；
   - 共享内存：`Local\LumenDock.Snap.<pid>.<seq>`，`CreateFileMapping` + `MapViewOfFile`；头结构含 `magic`、`version`、`width/height/stride/format/rect/dpi`、校验和；Hook DLL 创建/写入，将 section 名或句柄（`DuplicateHandle`）通过管道传给 daemon；daemon 映射读取后发 ack；长度上限（如 ≤64 MPixels，超限回退）；双方在动画后关闭映射；
   - 超时：所有请求带 deadline；daemon 不在/管道断开/回复超时 → Hook 立即回退（恢复 transitions/cloak、放行原调用）。
8. **Settings UI（`settings-ui`）**
   - 独立 Tauri 2 可执行文件；托盘“设置…”启动它；单窗口；关闭即 `exit(0)`，不驻留托盘；
   - 通过命名管道 `GetConfig/SetConfig/GetStatus/SetEnabled` 与 daemon 通信；daemon 监听配置变更（文件/管道）并热加载；
   - 不链接到 daemon 进程；不自动启动；不常驻 WebView2。
9. **Hook DLL（`hook`）**
   - 入口：`DllMain` 仅保存 HINSTANCE；`LUMENHOOK_INIT` 导出由 daemon 在注入后调用（或通过 `CreateRemoteThread` 直接调导出）；`DisableThreadLibraryCalls`；
   - 线程：安装 Hook 的初始化线程 + 一个 watchdog 线程（等待 daemon 进程句柄/停止事件，daemon 退出时清理所有 tracked window）；禁止在 `DllMain` 做重活；
   - Hook 表（v1）：`ShowWindow`, `ShowWindowAsync`, `SetWindowPlacement`, `SetWindowPos`, `CloseWindow`, `DefWindowProcW`（仅 SC_MINIMIZE/SC_RESTORE/WM_SHOWWINDOW/WM_CLOSE? v1 不需要 close）。与 mod 相同的 7 个但排除关闭动画相关逻辑；只处理最小化/恢复。
   - 对每个被 Hook 的 HWND 维护小型状态表（`in_flight`、`we_cloaked`、`transitions_disabled`、`snapshot_section`、`deadline`），加锁最小化；避免无限增长（窗口销毁/动画结束清理）。

---

## 4. 进程关系、权限边界与启动

### 4.1 权限/兼容性矩阵

| 目标 | 预期行为 | 依据 |
|---|---|---|
| 普通 Win32 应用（Notepad/Explorer/Office 等，medium） | 支持自定义 Genie（P1 验证） | 可注入同/低完整性进程；UAPI Hook 覆盖主路径 |
| Electron / Chromium / Firefox（medium） | 尽力支持（多入口 Hook 路径 + 验证） | mod 源码含 ShowWindow/Async/SetWindowPlacement/SetWindowPos/Destroy/DefWindowProc 多 Hook；需实测 |
| WinUI 3 / UWP（ApplicationFrameHost/CoreWindow） | 尽力支持或跳过；捕获/恢复失败则回退原生 | `PrintWindow`/cloak/DirectComposition 兼容性未知（E1/E3）；`ApplicationFrameWindow` 有特殊 shell 行为 |
| 高完整性（管理员）窗口 | **跳过**，原生动画 | UIPI 阻止 medium 进程注入 Hook；`OpenProcessToken` 检测完整性级别后过滤 |
| 受保护进程 / 反作弊 / 游戏 | **跳过** | 注入会被阻止/触发反作弊；检测路径与全屏状态（`SHQueryUserNotificationState` 可辅助） |
| 安全桌面（UAC/锁屏） | 无动画 | 独立桌面，常规 Hook 不适用 |
| Explorer 自身/桌面/壁纸 | 跳过 | mod `IsDockOrWallpaperSurface` 类似过滤；避免递归 |
| 系统关键进程（csrss/winlogon 等） | 永不注入 | 参考 Windhawk critical list；白名单化更安全：只注入 Explorer + 明确 GUI 应用 |

### 4.2 启动与自启动设计

- **安装/首次运行**：用户勾选“开机启动” → 写 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 值（指向 `lumendockd.exe --autostart`，命令 <260 字符）。无需管理员；不修改 HKLM、不注册服务、不做 UWP 打包。
- **登录时序**：daemon 可能在 Explorer/任务栏就绪前启动 → 先启动消息循环/托盘（`Shell_NotifyIcon` 可重试等待任务栏），等待 `FindWindow("Shell_TrayWnd")` 或 `TaskbarCreated` 后再注入 Hook/加载任务栏缓存；不要在启动阶段阻塞登录。
- **单实例**：命名互斥量 `Local\LumenDock.SingleInstance`；已存在实例则通过 `FindWindow` + 注册消息（带命令行参数）唤醒/打开设置；不使用 `AllowSetForegroundWindow` 抢焦点除非用户启动设置。
- **退出/禁用**：托盘菜单“暂停动画/退出”；退出时先向所有注入的 Hook 发“下线/恢复所有窗口”事件，等待确认（带超时），再删除托盘图标退出；Hook watchdog 也会在 daemon 进程句柄触发时回滚所有 cloak/transitions；退出后不留下被 cloaked 的窗口。

---

## 5. Hook 与渲染方案

### 5.1 注入范围方案比较

| 方案 | 覆盖 | 风险/资源 | 建议 |
|---|---|---|---|
| **A. 定向注入（Explorer + 前台/目标进程）** | 任务栏点击（Explorer）+ 应用标题栏/快捷键（目标进程）；后台应用自行最小化可能漏掉（可接受/回退） | 注入进程少、内存/AV 面小；需按前台切换注入，存在注入时机/失败率问题 | **推荐 P1 默认** |
| B. 全局 Hook（`WH_CBT` 或 Windhawk 式全进程） | 覆盖最好（所有 GUI 进程） | 非常大：每进程加载 DLL、Explorer/第三方进程崩溃风险、AV/EDR/反作弊高误报、性能开销 | 仅作对照实验，不作为默认 |
| C. 无注入（仅 WinEvent + 原生过渡关闭） | 只能事后动画/任务栏路径；恢复会有闪现/窗口先出现 | 无注入风险，但体验达不到目标 | 降级模式/安全模式 |

### 5.2 Hook 点与最小实现

- Hook 线程/进程内只做：
  1. 快速资格判断（`IsWindowVisible`/`IsIconic`/`WS_CHILD`/最小尺寸/排除列表/`g_AnimActive` 去重）——尽量只读，避免 `OpenProcess` 每次做重查询（可按 PID 缓存）；
  2. `DwmSetWindowAttribute(DWMWA_TRANSITIONS_FORCEDISABLED, TRUE)`（低开销）；
  3. 最小化路径：`PrintWindow` 快照到共享内存（或先通知 daemon，让 daemon 用 WGC/其它后端抓取；见 5.3）；
  4. 发 IPC 事件给 daemon（非阻塞或短超时）；
  5. 调用原始 API（可选择等待 daemon 首帧 ack 一小段时间，见 5.4）；
  6. 恢复路径：`DwmSetWindowAttribute(DWMWA_CLOAK, TRUE)` → 调原始恢复 → 通知 daemon；不等待截图/渲染（目标已 cloaked，不见窗口；daemon 尽快启动幽灵）。
- 不在 Hook DLL 中做：D2D/D3D 渲染、UIA 树查询、复杂字符串/日志 IO、`LoadLibrary`（除初始化）、COM 公寓初始化、动态内存大分配（快照使用共享内存已分配/映射）。

### 5.3 关键死锁分析：谁做截图？

| 场景 | 目标 UI 线程状态 | 若由 daemon 调 `PrintWindow` | 可行方案 |
|---|---|---|---|
| 应用在标题栏/快捷键中调用 `ShowWindow(SW_MINIMIZE)` | Hook 运行在目标 UI 线程；若 Hook 阻塞等待 daemon，目标线程无法处理 `WM_PRINT` | **死锁/超时** | Hook 线程内自调用 `PrintWindow`（同一线程重入 `WM_PRINT` 通常可行，mod 验证）；或 Hook 不阻塞，由 WGC 等不依赖 `WM_PRINT` 的后端抓取 |
| 任务栏点击恢复 | Explorer Hook 线程；目标应用 UI 线程空闲（恢复事件尚未/刚发出；目标处于 cloaked） | 目标可处理 `WM_PRINT`（但需目标消息循环运行；挂起应用会阻塞） | daemon 带超时 `PrintWindow`；或使用最小化缓存；失败回退 WGC/原生 |
| 应用自身调用 `ShowWindow(SW_RESTORE)` | Hook 运行在目标 UI 线程；若 Hook 立即返回并调用原始恢复，目标线程空闲 | 可在 daemon 中 `PrintWindow`（cloaked 窗口） | Hook 设置 cloak + 调原始恢复后立刻返回；daemon 异步捕获+动画 |
| 任务栏点击最小化 | Explorer Hook 线程；目标窗口尚未最小化；目标 UI 线程空闲 | 可 `PrintWindow`，但会阻塞 Explorer Hook 线程若在 Hook 内等待 | Explorer Hook 仅禁用 transitions + 通知 daemon 后放行原始最小化？（放行后窗口可能消失，抓不到）→ 需要 Explorer Hook 在目标仍可见时抓快照（会阻塞 Explorer 线程，风险）或让目标进程 Hook 捕获其 `SC_MINIMIZE`/`ShowWindow` 调用（在目标线程自捕获）。若 Explorer 通过 `SendMessage/PostMessage` 触发目标最小化，目标 Hook 会命中；若 Explorer 直接操作窗口位置/状态不经过目标 Hook，则需 Explorer 端抓图（设置严格超时/回退）。 |

> **P1 实验必须确认**：任务栏点击最小化/恢复时 Explorer 实际调用链（`ShowWindowAsync` / `SetWindowPlacement` / `PostMessage(WM_SYSCOMMAND, SC_MINIMIZE)` / 直接 `ShowWindow`），以及目标进程 Hook 是否能捕获到。mod 同时 Hook Explorer 和目标进程，说明不同路径都存在；我们需在 Win11 实测最小调用集。

**快照传输设计**：

- 在 Hook DLL 中通过 `CreateFileMapping(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, size, name)` 建匿名/命名共享节（或 daemon 预先创建的空闲节池，减少每次 `CreateFileMapping` 开销）；`MapViewOfFile` 写入 DIB 像素 + header；`DuplicateHandle` 把 section handle 传给 daemon（同会话同用户，权限 `SECTION_MAP_READ` 等），或传 section 名由 daemon 打开（ACL 当前用户）；daemon 映射后发 `SnapshotAck`，Hook 在收到 ack 后关闭本地映射（或由 daemon 负责关闭，避免悬空）。
- 任一环节失败（无内存、超尺寸、管道断开）→ 回退：恢复 transitions、不 cloak、放行原调用。

### 5.4 最小化时序：两种门控模式（P1 对比）

**模式 G1：首帧门控（mod 模式，最平滑但有延迟风险）**

1. Hook（目标线程）禁用 transitions、捕获快照、`CreateFileMapping`、发送 `MinimizeBegin`；
2. daemon 立即创建幽灵窗口、渲染第 0 帧（窗口原位置完整快照，恒等变换）、`UpdateLayeredWindow` / DComp Present、`DwmFlush`，发 `FirstFrameReady`；
3. Hook 等待 `FirstFrameReady`，超时阈值 `T_gate`（建议 P1 测试 40–80 ms；mod 用 200ms）；
4. 若就绪：Hook 调原始最小化（窗口在幽灵下消失）；若超时：Hook 直接调原始最小化（原生 transitions 已禁用，窗口瞬间消失，幽灵可能晚 1–2 帧出现，存在短暂空隙）；两种情况动画继续进行；
5. 动画结束释放资源、恢复 transitions。

**模式 G2：捕获即放行（低 UI 阻塞，可能有 1 帧空隙）**

1. Hook 禁用 transitions、同步捕获快照（`PrintWindow`，通常数毫秒到数十毫秒）、发 `MinimizeBegin`（含 section）、**立即**调原始最小化；
2. daemon 收到后尽快渲染幽灵；由于窗口已消失而幽灵尚未呈现，可能出现 1–2 帧桌面空隙（取决于捕获+启动延迟）。

> 建议：P1 分别测量 G1/G2 的“首帧延迟”和“空隙帧数”；对 1080p 标准窗口若 G1 首帧 <16ms 可优先 G1；若超过一个 vsync，采用 G2 或在鼠标悬停/前台时预建资源/预捕获（预热）降低延迟。不要在 Explorer 线程使用 G1 长等待。

### 5.5 恢复时序（无闪方案）

1. Hook（Explorer 或目标进程）拦截恢复调用：
   - 设置 `DWMWA_TRANSITIONS_FORCEDISABLED=TRUE`；
   - 检查 `DWMWA_CLOAKED`：若 `DWM_CLOAKED_APP` 已被应用 cloak，记录并**不**把该窗口标为我们的 cloak；否则 `DWMWA_CLOAK=TRUE` 并检查 HRESULT；
   - 调原始恢复（`ShowWindow_Original` / `DefWindowProcW_Original` / 对 Explorer 的 `ShowWindowAsync` 等）；
   - 通过 IPC 发 `RestoreBegin(hwnd, rect, dpi, monitor, was_app_cloaked)`；
   - Hook 立即返回，**不等待**快照/首帧（窗口已 cloaked，用户看不到；但恢复后的应用在 cloaked 下可绘制，UI 线程空闲）。
2. daemon：
   - 解析目标位置（若用户点击任务栏，Hook 附带事件时刻的光标位置用于快速路径；否则异步 UIA）；
   - 获取快照：最小化缓存（若存在且尺寸匹配）或对 cloaked 窗口 `PrintWindow` / WGC（带超时）；
   - 创建幽灵窗口，从任务栏目标小矩形到窗口矩形反向播放 Genie（首帧为 dock 图标大小，随后 grow；`t=1→0`）；
   - 完成后：先 `DWMWA_CLOAK=FALSE`（仅当 `we_cloaked`），此时幽灵末帧仍覆盖真实窗口；然后销毁幽灵；再 `TRANSITIONS_FORCEDISABLED=FALSE`；
   - 若任何步骤失败/超时：取消 cloak（若是我们加的）、恢复 transitions、销毁幽灵，保持窗口已恢复的原生显示。
3. 若用户点击任务栏图标恢复后应用自身又调用 `ShowWindow`/状态变化，Hook 需要防重入（`in_flight` 标志 + 短时间窗口）与 `g_AnimActive` 去重。

### 5.6 回滚、看门狗与卸载

- **Hook 内看门狗线程**：
  - 启动时 `OpenProcess(SYNCHRONIZE, FALSE, daemonPid)` + `RegisterWaitForSingleObject` 或 WaitForSingleObject 线程；
  - 维护 `tracked_windows`（锁保护的轻量数组/哈希）：每项记录 HWND、是否本 Hook cloak、是否禁用 transitions、关联动画 seq；
  - 若 daemon 退出/管道断开/收到 `CancelAll`：遍历表，对仍有效的 HWND `DWMWA_CLOAK=FALSE`（仅本 Hook 加的）、`TRANSITIONS_FORCEDISABLED=FALSE`，清除状态；之后逻辑禁用所有 Hook（回调直接调用 Original）。
  - 注意：不要对已销毁 HWND 调用；用 `IsWindow` 检查；不要 uncloak 应用自身 cloak。
- **daemon 异常退出**：幽灵窗口属于 daemon，进程死即消失；Hook 看门狗回滚 cloak/transitions，用户窗口保持系统恢复后的正常状态（可能从 cloaked→可见有一次显现，但不会永久隐藏）。
- **Explorer 重启**：旧 Explorer 进程死亡 → 旧 Hook DLL 随进程卸载（DWM 状态随窗口销毁不存在）；daemon 检测后清理旧动画/缓存、重新注入新 Explorer；不尝试从外部卸载 DLL。
- **逻辑禁用而非卸载**：用户禁用功能/暂停/升级 DLL 时，daemon 发 IPC 让 Hook 设 `disabled=true`（Hook 回调直接调 Original）；更新 DLL 文件通过“下次登录/重启 Explorer”生效，避免热卸载崩溃。
- **Hook 初始化安全**：导出函数在 `DLL_PROCESS_ATTACH` 之后由 daemon 的远程线程调用（或在 `DllMain` 外通过 `CreateThread` 延迟初始化）；`DllMain` 仅保存参数并返回 TRUE。Rust 侧 `panic=abort`，关键入口 `catch_unwind` 不可跨 FFI；所有指针/句柄检查合法。

---

## 6. IPC 与共享内存协议

### 6.1 传输选择

- 控制/事件通道：**命名管道**（单实例 server，overlapped I/O 或每客户端短连接）或 **注册消息 + 共享队列**。推荐命名管道（可传变长二进制、可校验、可多客户端 Hook/设置 UI 复用），配一个专用 daemon I/O 线程或 IOCP/消息循环。
- 共享内存：仅用于快照/大块像素；小消息（事件、ack、配置）走管道。
- 备选：自定义 `WM_COPYDATA` 注册消息（简单但需窗口消息泵、大小/安全限制多）；不推荐作为主协议。

### 6.2 协议消息（示意）

| 消息 | 方向 | 载荷（关键字段） | 说明 |
|---|---|---|---|
| `Hello` | Hook/UI → Daemon | protocol_version, client_pid, client_role, hook_version | 握手；版本不匹配拒绝 |
| `HelloAck` | Daemon → Client | daemon_version, capabilities, session_id | |
| `MinimizeBegin` | Hook → Daemon | seq, hwnd, target_pid, rect(ext), raw_rect, dpi, monitor, cursor(x,y), is_iconic, snapshot_section/size, capture_source, gate_mode | 同步捕获完成或 WGC 路径标记 |
| `RestoreBegin` | Hook → Daemon | seq, hwnd, target_pid, rect(ext), dpi, monitor, cursor(x,y), we_cloaked, was_app_cloaked, snapshot_section(optional) | 目标已 cloak + 已调用原始恢复 |
| `FirstFrameReady` | Daemon → Hook | seq, hwnd | 仅 G1 模式；Hook 等待此事件后放行原始最小化 |
| `SnapshotAck` | Daemon → Hook | seq, status | Hook 可释放映射 |
| `AnimationEnd` | Daemon → Hook | seq, hwnd, status | Hook 清理状态并恢复 transitions（或显式 `RestoreTransitions` 指令） |
| `Cancel` / `Fallback` | 双向 | seq, hwnd, reason | 任一失败立即回滚 |
| `SetConfig` / `GetStatus` | UI → Daemon | JSON/TOML 或二进制 | 设置 UI 用 |
| `Reinject` / `DisableHooks` | Daemon 内部 | pid/hwnd | Explorer 重启/安全模式 |

### 6.3 安全与健壮性

- 管道名带当前用户 SID/会话 ID；`CreateNamedPipe` 使用当前用户 SID 的 DACL（只允许当前用户/系统）；拒绝远程客户端；校验客户端 PID 与管道 `GetNamedPipeClientProcessId` 一致；校验客户端是与当前用户同会话的进程。
- 每条消息带 `magic`、`version`、`seq`、`byte_len`；总长度上限（如快照 section 单独走共享内存，不走管道 payload）；对超长/畸形消息直接断开。
- 共享内存头校验 `magic/version/width/height/stride/format/rect`；`width*height <= 64MP` 且 stride 合法；不信任像素内容（仅用于渲染，解析器不解释）；daemon 映射后校验大小不超过 section 大小。
- 超时：Hook 对 daemon 的同步等待仅用于 G1 的 `FirstFrameReady`（很短的 `T_gate`）；其余异步；管道断/超时→回退。
- 日志/诊断：Hook 侧只记录环形缓冲（共享内存或调试输出，避免文件 IO）；daemon 聚合日志并限大小；提供状态查询（当前动画、注入 PID、最近错误）。

---

## 7. 事件流与时序图

### 7.1 启动与 Explorer 就绪

```mermaid
sequenceDiagram
    autonumber
    participant OS as Windows 登录
    participant D as lumendockd
    participant W as MainLoop
    participant E as explorer.exe
    participant H as lumen-hook
    D->>D: 单实例互斥量 / 读取配置 / 初始化日志
    D->>W: 创建消息窗口 + 托盘图标(重试)
    D->>W: 订阅 TaskbarCreated / WinEvent / 显示器变化
    D->>E: 等待 Shell_TrayWnd 出现
    E-->>D: TaskbarCreated 或 FindWindow 成功
    D->>D: 枚举显示器 / 任务栏 / DPI / 任务栏类型
    D->>H: 注入 Hook DLL 到 explorer.exe + 版本握手
    H-->>D: HookReady(version, pid)
    D-->>OS: 进入阻塞消息循环，空闲 CPU ≈ 0
```

### 7.2 最小化（应用标题栏 / Win+Down，目标进程 Hook）

```mermaid
sequenceDiagram
    autonumber
    participant U as 用户
    participant A as 目标应用 UI 线程
    participant H as lumen-hook (目标进程)
    participant D as lumendockd
    participant L as TaskbarLocator
    participant R as Renderer
    U->>A: 点击最小化 / Win+Down
    A->>H: ShowWindow(SW_MINIMIZE) 或 DefWindowProcW(SC_MINIMIZE)
    H->>H: 资格检查 (non-child/visible/!iconic/not excluded)
    H->>A: DwmSetWindowAttribute(TRANSITIONS_FORCEDISABLED=TRUE)
    H->>H: PrintWindow(PW_RENDERFULLCONTENT) -> 共享内存快照
    H->>D: Pipe: MinimizeBegin(seq, hwnd, rect, dpi, cursor, section, G1/G2)
    D->>L: 解析目标 X (光标在任务栏? 立即用光标X : 异步 UIA)
    D->>R: 创建幽灵窗口 + 渲染 frame 0 (恒等变换) + 提交 + DwmFlush
    R-->>D: FirstFramePresented
    D-->>H: FirstFrameReady(seq)
    H->>A: ShowWindow_Original (真实最小化，transitions 已禁用)
    D->>R: 播放 0->1 Genie 帧 (VSync/定时器)
    D->>L: 若 UIA 返回则更新 targetX (frame>=1)
    R-->>D: 完成
    D->>R: 销毁幽灵 + 释放临时资源
    D-->>H: AnimationEnd(seq)
    H->>A: 恢复 TRANSITIONS_FORCEDISABLED=FALSE (若窗口仍存在)
```

> G2 模式变化：Hook 发 `MinimizeBegin` 后不等待 `FirstFrameReady`，立即调用原始最小化；daemon 异步启动幽灵，可能产生 1–2 帧空隙。P1 测量后二选一。

### 7.3 最小化（点击任务栏按钮，Explorer 路径）

```mermaid
sequenceDiagram
    autonumber
    participant U as 用户
    participant E as Explorer UI 线程
    participant HE as lumen-hook (Explorer)
    participant HT as lumen-hook (目标进程, 若已注入)
    participant D as lumendockd
    participant R as Renderer
    U->>E: 点击任务栏应用按钮
    E->>HE: ShowWindowAsync / SetWindowPlacement / SendMessage(SC_MINIMIZE)
    HE->>HE: 记录光标位置, 检查目标进程同权限
    HE->>HT: (若目标已注入) 目标 Hook 在其 UI 线程捕获/捕获快照
    Note over HE,HT: P1 必须实测 Explorer 实际调用路径;<br/>若目标 Hook 收不到, 由 Explorer Hook 以严格超时捕获或回退
    HE->>HT: DwmSetWindowAttribute(TRANSITIONS_FORCEDISABLED=TRUE)
    HE->>D: MinimizeBegin(...)
    D->>R: 幽灵 frame 0 -> FirstFrameReady (G1 短超时)
    HE->>E: 原始调用放行
    D->>R: 播放 Genie
    D-->>HE: AnimationEnd -> 恢复 transitions
```

> 风险点：如果由 Explorer 线程直接 `PrintWindow` 抓取目标快照，可能阻塞 Explorer（官方：`PrintWindow` 同步等待目标处理 `WM_PRINT`）；如果目标线程挂起，超时机制无法中断 `PrintWindow`。因此优先让目标进程 Hook 捕获；Explorer Hook 只做轻量 DWM 操作 + 通知。P1 用最小化路径抓包/日志确认可达性。

### 7.4 恢复（点击任务栏按钮）

```mermaid
sequenceDiagram
    autonumber
    participant U as 用户
    participant E as Explorer UI 线程
    participant HE as lumen-hook (Explorer)
    participant A as 目标应用
    participant D as lumendockd
    participant C as Capturer
    participant R as Renderer
    U->>E: 点击最小化窗口的任务栏按钮
    E->>HE: ShowWindowAsync(SW_RESTORE) / SetWindowPlacement / SC_RESTORE
    HE->>HE: 读取光标位置; 检查 DWMWA_CLOAKED; 完整性检查
    HE->>A: DwmSetWindowAttribute(TRANSITIONS_FORCEDISABLED=TRUE)
    HE->>A: DwmSetWindowAttribute(DWMWA_CLOAK=TRUE) (若未被应用自身cloak)
    HE->>E: 原始恢复调用(窗口在 cloaked 状态恢复)
    HE->>D: RestoreBegin(seq, hwnd, rect, dpi, cursor, we_cloaked, app_cloaked)
    HE-->>E: 立即返回 (不等待截图/渲染)
    D->>C: 取缓存快照 或 PrintWindow(cloaked) / WGC (带超时)
    C-->>D: Snapshot(w,h,BGRA premultiplied)
    D->>R: 创建幽灵, 从图标小矩形 -> 窗口矩形反向播放 (t: 1->0)
    R-->>D: 动画完成 (幽灵末帧覆盖窗口)
    D->>A: 若 we_cloaked: DWMWA_CLOAK=FALSE (真实窗口在幽灵下显露)
    D->>R: 销毁幽灵 + 释放资源
    D->>A: TRANSITIONS_FORCEDISABLED=FALSE
    D-->>HE: AnimationEnd(seq)
```

### 7.5 失败回退 / daemon 退出 / Explorer 重启

```mermaid
sequenceDiagram
    autonumber
    participant H as lumen-hook
    participant D as lumendockd
    participant A as 目标窗口
    participant W as ExplorerWatcher
    alt 截图/设备/管道超时
        D-->>H: Fallback/Cancel(seq, reason)
        H->>A: 若 we_cloaked: DWMWA_CLOAK=FALSE
        H->>A: TRANSITIONS_FORCEDISABLED=FALSE
        H->>A: 调用原始 API (原生动画)
    else daemon 进程崩溃/退出
        H->>H: watchdog 线程检测 daemon 句柄 signaled
        H->>A: 遍历 tracked_windows: 取消本 Hook cloak + 恢复 transitions
        H->>H: disabled=true (后续 Hook 直通 Original)
    else Explorer 重启
        W->>D: TaskbarCreated / 进程句柄 signaled
        D->>D: 取消全部动画, 销毁幽灵, 清理任务栏定位缓存
        D->>W: 等待新 Shell_TrayWnd
        D->>H: 向新 explorer.exe 重新注入 Hook DLL (旧进程自然死亡)
        D->>D: 30s 内重启次数超阈值 -> Safe Mode (不注入, 通知用户)
    end
```

### 7.6 并发/重入规则

- 同一 HWND 同时只允许一个动画（`g_AnimActive` 等价物，daemon 侧权威 + Hook 侧 `in_flight` 快速拒绝）。
- 全局同时动画数上限（建议 1 或 2）：其余请求直接回退原生，避免高负载卡顿；P1 实测多窗口同时最小化的实际频率与体验。
- 窗口在动画中销毁/隐藏/再次最小化：Hook 收到 `WM_DESTROY`/状态变化通知 daemon `Cancel`；daemon 立即 teardown；确保不会对无效 HWND 调 DWM。
- Hook 自身调用 DWM/API 时设置线程局部 `in_hook` 标记，防止递归进入自己的 Hook（若 Hook 了被调用的函数）。

---

## 8. 渲染方案

### 8.1 两个候选渲染后端

#### R1：Direct2D DCRenderTarget + DIB + `UpdateLayeredWindow`（基线）

- 幽灵窗口：`CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE, L"STATIC", NULL, WS_POPUP, ...)`，普通 STATIC 类，无自定义 WndProc。
- 绘制：`ID2D1DCRenderTarget`（GDI 兼容）→ `BeginDraw/Clear/SetAntialiasMode/PushLayer(geometricMask)/FillGeometry/PopLayer/EndDraw` → DIB（32 位预乘 BGRA）→ `UpdateLayeredWindow(hGhost, hScreenDC, ..., ULW_ALPHA)`。
- 优点：
  - 与 mod 已验证路径一致；实现简单；无需 DXGI/DComp 设备生命周期；空闲时没有 GPU 设备常驻，容易满足 5–15MB 空闲内存；
  - 兼容 RDP/无独立显卡/虚拟机（走 GDI/D2D 软件或基础加速）。
- 缺点：
  - `ID2D1DCRenderTarget` 经 DC/DIB + `UpdateLayeredWindow`，每帧整块 DIB 提交 + DWM 重定向，CPU/内存带宽开销高（大窗口/高刷新/4K 明显）；mod 注释反馈过 AMD 驱动大画布卡顿（缩紧画布缓解）。
  - 每帧 tile 几何对象分配（需优化为预生成三角/复用）。
- 适合：P1 首版、低端/远程桌面回退、硬件加速不可用场景。

#### R2：D3D11 + DXGI SwapChain + DirectComposition + Direct2D（长期主路径）

- 幽灵窗口：`CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE, ...)`，`WS_POPUP`；使用 `IDCompositionDesktopDevice::CreateTargetForHwnd(hwnd, TRUE, &target)` + `CreateVisual` + `SetContent(swapchain)` + `SetRoot` + `Commit`。
- GPU 管线：
  - `D3D11CreateDevice`（按需选择适配器；优先集显避免笔记本独显唤醒？需实测；失败回退 WARP）→ `IDXGIFactory2::CreateSwapChainForComposition`（`DXGI_FORMAT_B8G8R8A8_UNORM`，`DXGI_ALPHA_MODE_PREMULTIPLIED`，`DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL`/`FLIP_DISCARD`，2–3 buffers）；
  - `ID2D1Factory1::CreateDevice` + `CreateDeviceContext` → 绑定 swapchain backbuffer 作为 target；
  - 每帧：`BeginDraw` → 绘制网格（可预生成/实例化 quad；纹理坐标映射快照纹理）→ `EndDraw` → `Present(1, 0)`（VSync）；
  - 快照：从共享内存 DIB 上传到 D3D11 纹理（`ID2D1Bitmap` / `ID3D11Texture2D`）；或 WGC 直接提供 `IDirect3DSurface` 纹理（零 CPU 回读）。
- 优点：GPU 加速合成、低 CPU、支持高分辨率/高刷、与 WGC 纹理衔接自然；官方 DirectComposition 支持透明/变换/合成，独立于 UI 线程。
- 缺点/风险：D3D11/DComp 设备初始化延迟与空闲占用；设备丢失/驱动重置；混合显卡/多显示器不同刷新率；RDP/VM；窗口透明/点击穿透/顶层行为需测试；比 R1 复杂。
- 适合：P1 E5 验证通过后的正式路径；否则退回 R1。

### 8.2 渲染方案决策路径（P1 实验驱动）

```mermaid
flowchart LR
    A["E5: 实现 R1 基线 + R2 spike"] --> B{"R1 达到验收阈值?"}
    B -->|"是"| C["P1 采用 R1, R2 继续评估"]
    B -->|"否"| D{"R2 达到阈值且空闲资源达标?"}
    D -->|"是"| E["采用 R2 + R1 fallback"]
    D -->|"否"| F["收窄支持范围/降低分辨率目标<br/>或重新评估 NO-GO"]
    C --> G["P2 再决定是否切 R2"]
```

> 设计上先实现 `Renderer` trait，R1/R2 可切换（配置/能力探测/回退），不要让 Hook/时序逻辑依赖具体渲染后端。

### 8.3 动画网格与性能优化

- 复用 mod 的 macOS lamp 曲线公式（`CalculateLampVertex`/镜像/侧边交换），但以 clean-room Rust 实现并写单元测试；几何计算在 CPU 上微不足道（35×35 网格约 1.3k 顶点）。
- **彻底避免每帧创建/销毁 1225 个 PathGeometry**：
  - R1：预生成单位四边形/三角形顶点索引；每帧只更新顶点位置 + UV；可用单个 batch 或按 tile 传变换；评估 `ID2D1Mesh`/`FillGeometry` 复用；至少缓存并复用 tile 几何/减少对象分配。
  - R2：顶点缓冲 + 索引缓冲（三角网格，每 quad 2 三角形；UV 直接映射快照纹理；用像素着色器/顶点缓冲传变换，或直接把每个顶点映射到屏幕坐标 + 对应源 UV，一次 draw call 完成整个网格）；圆角轮廓遮罩可用模板/alpha mask 或在顶点阶段裁剪。
- Tile 数自适应：默认 24–32（设置 8–64）；小窗口/低性能设备降低；按窗口尺寸与目标距离决定，避免固定 35×35 在高刷下浪费。
- 动画时长默认 300–450ms（设置 100–1000ms），smoothstep 缓动；支持用户关闭动画/减少动效。
- 帧节奏：
  - R2：`Present(1, 0)` 同步 vsync；或 waitable swapchain（`DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT` + `SetMaximumFrameLatency(1)`）实现低延迟。
  - R1：不要每帧 `DwmFlush`（mod 注释：会串行化、降低吞吐）；用高精度 waitable timer 以 1× 刷新率（而非 2×）提前少量提交；实测若出现丢帧可微调提前量（如 1.25×）但记录 CPU 成本；避免忙等。
- 首帧同步：首帧提交后一次 `DwmFlush`（R1）或等待 `Present` 完成（R2）再 `FirstFrameReady`；后续帧不 `DwmFlush`。
- 透明/alpha：快照预乘 alpha；R2 swapchain 预乘 alpha；DComp visual 不作额外不透明背景；幽灵窗口 `WS_EX_TRANSPARENT` 不接收鼠标输入。
- Z 序：topmost + toolwindow + noactivate；不抢焦点；不出现在 Alt+Tab（`WS_EX_TOOLWINDOW`）；动画结束销毁；不覆盖 UAC 安全桌面。
- 自动隐藏任务栏：目标图标可能不可见；P1 选择“跳过动画/直接目标到任务栏边缘中心/不强行 `SetForegroundWindow`”，避免 mod 的焦点 hack；若必须显示任务栏，需单独 E 实验验证低侵入方案。

### 8.4 截图后端策略

| 后端 | 适用 | 风险 | 建议 |
|---|---|---|---|
| C1 `PrintWindow(PW_RENDERFULLCONTENT)` | 最小化时在目标 Hook 线程自捕获；恢复 cloaked 后 daemon 捕获 | 同步阻塞；D3D/WebView2/UWP 黑图/部分；透明区域处理；`PW_RENDERFULLCONTENT` 非官方文档列出 flag | **P1 默认基线**，带超时、严格回退；限制调用线程与尺寸 |
| C2 WGC (`GraphicsCaptureItem` + `Direct3D11CaptureFramePool`) | C1 黑图/半透明窗口/Live 纹理 | 默认黄框（Win10 无法移除、Win11 需检查 `IsBorderRequiredSupported`）；启动延迟；最小化/cloaked 帧行为未知；需要 D3D11 + WinRT | **P1 并行 spike（E3）**；若黄框/延迟不可接受则不用于主路径 |
| C3 桌面 `BitBlt` | 仅前台/无遮挡关闭动画回退 | 会把遮挡窗口/任务栏抓进来；最小化/恢复常见场景不合适 | 不作为常规路径；仅异常兜底且需校验前台与 z 序 |
| 缓存快照 | 最小化时保存供恢复 | 全尺寸 DIB 占用大；内容可能过时 | 默认不常驻；如需保留，采用总量上限 + 压缩/降采样，计入空闲预算 |

---

## 9. 动画状态机

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> MinimizeGate: Hook captures minimize
    MinimizeGate --> CapturingM: accepted
    MinimizeGate --> Fallback: excluded or invalid
    CapturingM --> AwaitFirstFrame: snapshot ready
    AwaitFirstFrame --> MinimizeReal: FirstFrameReady
    AwaitFirstFrame --> MinimizeReal: T_gate timeout
    MinimizeReal --> AnimatingM: original call returned
    Idle --> CloakRestore: Hook captures restore
    CloakRestore --> RestoredCloaked: original restore returned
    RestoredCloaked --> CapturingR: RestoreBegin
    CapturingR --> AnimatingR: snapshot ready
    CapturingR --> Fallback: capture failed
    AnimatingM --> FinishingM: duration elapsed
    AnimatingR --> FinishingR: duration elapsed
    FinishingM --> Cleanup: destroy ghost, release resources
    FinishingR --> Uncloak: real window under ghost
    Uncloak --> Cleanup: destroy ghost, release resources
    Cleanup --> Idle: restore transitions
    Fallback --> Idle: undo cloak/transitions, original call
```

状态说明：

| 状态 | 含义 | 退出/兜底 |
|---|---|---|
| `Idle` | 无动画 | Hook 事件进入 |
| `MinimizeGate` | Hook 已禁用 transitions，正在捕获/通知 | 过滤/排除→`Fallback` |
| `CapturingM` | 快照写入共享内存/等待 daemon | 失败→`Fallback`（恢复 transitions，原生最小化） |
| `AwaitFirstFrame` | G1：Hook 等待 daemon 首帧（短超时）；G2 直接跳过 | 超时→放行原始最小化，动画异步继续或取消 |
| `MinimizeReal` | 原始最小化执行 | 进入 `AnimatingM` |
| `CloakRestore` | Hook 禁用 transitions、cloak 目标、调用原始恢复 | cloak 失败→`Fallback` 原生恢复 |
| `RestoredCloaked` | 目标已恢复但不可见，等待 daemon 捕获/渲染 | 超时/失败→uncloak + 原生 |
| `CapturingR` | daemon 获取快照（缓存/PrintWindow/WGC） | 失败→`Fallback`（uncloak、恢复 transitions、销毁幽灵） |
| `AnimatingM/R` | 幽灵播放 Genie | 窗口销毁/取消/用户操作→`Cleanup/Fallback` |
| `Uncloak` | 仅 rising：幽灵末帧覆盖下取消本 Hook cloak | 必须保证不取消应用自身 cloak |
| `Cleanup` | 销毁幽灵、释放 D2D/D3D/DIB/事件/线程资源、恢复 transitions | 回 `Idle` |
| `Fallback` | 任何失败路径统一收敛点：恢复所有被改状态、调用/放行原 API | 回 `Idle` |

---

## 10. 配置、设置界面与可观测性

- 配置格式：`%LOCALAPPDATA%\LumenDock\config.toml`（或 JSON）；字段：
  - `enabled`、`animation_duration_ms`、`animation_style`（genie/scale? v1 仅 genie）、`max_tile_count`、`dpi_scaling`、`multi_monitor`、`target_mode`（taskbar / dock_future）；
  - `excluded_apps`（路径/进程名）、`skip_high_integrity`（默认 true）、`disable_on_battery`、`respect_reduced_motion`（默认 true）；
  - `autostart`（写 HKCU Run）、`log_level`、`safe_mode`。
- 配置热加载：daemon 监听文件变化（`ReadDirectoryChangesW` 按需/低频）或通过设置 UI 管道更新；校验失败保留旧配置并记录日志；原子写（临时文件 + rename）。
- 设置界面（Tauri 2 独立进程）：
  - 托盘“设置…”启动；单窗口；无托盘；关闭退出；不自动启动；
  - 通过命名管道请求 `GetStatus/GetConfig/SetConfig/TestAnimation`；只做配置编辑与简单状态显示；
  - 如果 Tauri 构建体积/内存不理想，可退化为纯 Win32 设置对话框；architecture 不依赖 Tauri。
- 诊断：
  - 托盘菜单：暂停/恢复、状态（Hook 是否注入 Explorer/当前动画数/最近错误）、打开日志、退出；
  - 日志默认 `warn`，支持 UI 临时开启 `debug`；动画事件记录（hwnd 只用匿名/序号，避免泄露标题/路径？隐私考虑；可配置）；限大小滚动；
  - 安全模式：连续失败/Explorer 重启循环时自动禁用注入并提示。

---

## 11. 安全与隐私考虑

- 最小权限：daemon `asInvoker`，清单 `PerMonitorV2`、`longPathAware`；不请求管理员，不安装服务/驱动，不写 HKLM。
- 注入目标白名单/排除黑名单：只注入 Explorer + 非系统关键 GUI 进程；排除安全/系统/高清完整性/反作弊/本程序；验证目标 PID 属于当前会话/用户。
- DLL 路径：安装目录需只允许当前用户/管理员写入，加载使用绝对路径 + `LOAD_LIBRARY_SEARCH_SYSTEM32`/`SetDefaultDllDirectories`；不复制 DLL 到共享可写临时目录；签名（Authenticode）以减少 AV 误报。
- IPC 安全：当前用户 SID ACL 的命名管道 + `GetNamedPipeClientProcessId` 校验 + 消息长度/版本校验；共享内存句柄限制权限；不执行客户端提供的任意路径/代码/回调。
- 隐私：仅处理窗口句柄/矩形/标题（用于 UIA 匹配，内存中处理，不持久化）；日志不记录窗口标题/文件路径；不联网（除可选更新检查需用户开启；v1 不联网）。
- 合规：明确告知用户 DLL 注入/Hook 范围；提供卸载与回滚；不冒充系统/不替换 Explorer；不绕过安全机制。

---

## 12. 建议代码仓库布局（P1 再创建，P0 不写代码）

```text
lumen-dock/
├─ Cargo.toml                 # workspace
├─ docs/                      # 本 P0 报告 + 后续 ADR
├─ crates/
│  ├─ protocol/               # 消息、共享内存头、配置结构（serde）
│  ├─ geometry/               # lamp 曲线、网格、裁剪、DPI 数学（纯 Rust + tests）
│  ├─ hook/                   # cdylib: lumen_hook (x64/x86)
│  ├─ daemon/                 # bin: lumendockd
│  │   └─ src/{main,win,ipc,taskbar,capture,render,inject,watcher}.rs
│  └─ settings-ui/            # Tauri 2 独立 bin（按需）
└─ scripts/                   # P1 基准/soak 自动化脚本（PowerShell/Python）
```

构建目标：
- `lumen-hook`：`crate-type = ["cdylib"]`，`panic = "abort"`，x64 优先；x86 视用户需求；导出 `LumenHookInit`/`LumenHookShutdown`（或类似）；不依赖 CRT 动态初始化重活。
- `daemon`：`windows` crate 按 feature 引入（`Win32_Foundation`, `Win32_UI_WindowsAndMessaging`, `Win32_Graphics_Dwm`, `Win32_Graphics_Direct2D`, `Win32_Graphics_DirectComposition`, `Win32_Graphics_Direct3D11`, `Win32_Graphics_Dxgi`, `Win32_UI_Accessibility`, `Win32_System_Com`, `Windows_Graphics_Capture` 等）；按需尝试动态加载/延迟初始化图形组件以降低空闲工作集。
- 静态/动态 CRT：MSVC 默认动态 CRT 会加载 vcruntime/ucrt 系统 DLL（工作集影响需实测）；若静态 CRT 增大二进制但减少 DLL 依赖，可 P1 比较（不先入为主）。

---

## 13. P1 最小可行原型（MVP）范围与验收 Gate

> 目标：用最小代码量验证最危险的假设，而不是先做完整产品。

### 13.1 P1 原型包含

1. **纯 Rust geometry crate**：实现 lamp 曲线、网格生成、边界裁剪、DPI 缩放，单元测试与参考数值对比（可对照 mod 公式手算/小脚本）。
2. **测试宿主窗口**：一个最小 Win32 测试应用（或直接用 Notepad 等）用于可控触发 `ShowWindow`/`WM_SYSCOMMAND`/`SetWindowPlacement` 路径。
3. **最小 daemon + Hook DLL**：
   - 注入到测试进程（先本地/可控，再注入 Explorer）；
   - Hook `ShowWindow`/`ShowWindowAsync`/`SetWindowPlacement`/`SetWindowPos`/`DefWindowProcW`（最小集合，按需补 `CloseWindow` 不用于关闭动画）；
   - DWM transitions + cloak 控制；共享内存快照；看门狗回滚；命名管道/IPC。
4. **Renderer R1 基线**（D2D DCRenderTarget + DIB + `UpdateLayeredWindow`）完成最小化/恢复 Genie；
5. **E1–E5 专项实验**：
   - E1：五类应用（Win32/Electron/Chromium/Firefox/WinUI3 或 UWP）cloak/transitions/防闪；
   - E2：Explorer Hook 稳定性 1000 次最小化/恢复；Explorer 重启 20 次；高完整性跳过；
   - E3：PrintWindow vs WGC 截图成功率/延迟/黄框/最小化与 cloaked 行为；
   - E4：Win11 任务栏 UIA/光标定位准确率与延迟（左/居中、多显示器、多窗口、DPI）；
   - E5：R1 基准 + R2 spike（D3D11+DComp）对比首帧延迟/帧时间/CPU/GPU/空闲私有工作集/显存/资源释放。

### 13.2 P1 验收硬门槛（建议，详见性能预算）

- 无 Explorer 崩溃/挂起；1000 次最小化恢复循环 Explorer 进程存活、UI 可操作；无窗口残留 cloaked/transitions 禁用；
- 标准 Win32 窗口（1080p）恢复无可感知闪帧（120fps 屏幕录制/高速相机检查无黑帧/白帧）；最小化首帧空隙 ≤1 帧或 G1 首帧 ≤16–33ms（按实验结论定）；
- 任务栏目标定位准确率 ≥95%（非合并/单窗口场景；合并/多窗口明确限制并 fallback）；UIA 不阻塞 UI 线程 >20ms；
- 空闲（10 分钟后 60s 平均）：CPU ≤0.1%、GPU 0%、私有工作集 ≤15MB（目标 5–10MB）、无 WebView 常驻；
- 动画结束 1s 内释放临时渲染资源；10s 后私有内存回到基线 +2MB 内；1000 次动画后无单调增长 >5MB、句柄/GDI/USER 对象稳定；
- 截图失败/设备失败/daemon 被杀时 100% 回退原生，不留下隐藏/被禁用过渡的窗口；
- 许可证：无 GPL 代码复制，第三方声明完整。

### 13.3 早停条件（任一触发则重新评估）

- Explorer 注入后无法在 1000 次循环中保持稳定，或无法避免 UI 线程阻塞/死锁；
- 跨进程 `DWMWA_CLOAK`/transitions 在主流应用（尤其是 Win11 默认应用）上大面积失败，或恢复始终有 2 帧以上可见闪烁；
- 任务栏 UIA 定位在 Win11 多显示器/DPI/多窗口下准确率无法达到可用阈值且光标快速路径覆盖不了标题栏/键盘路径；
- R1/R2 都无法在 5–15MB 空闲预算下保持可接受的首帧/帧率，且保留设备导致空闲 GPU/内存不可接受；
- 安全/合规（AV/EDR 误报、用户授权/签名成本）导致普通用户环境不可用。

---

## 14. 未决问题（P1 需回答）

1. Explorer 对任务栏按钮点击最小化/恢复在 Win11 22H2/23H2/24H2 上的**确切调用路径**是什么？目标进程 Hook 能否全覆盖，还是必须 Explorer Hook 抓取？
2. `DWMWA_CLOAK` 跨进程对 WinUI 3 / UWP / Electron / DirectComposition / Mica 窗口是否可靠？应用自身已 cloak 时如何准确区分 `DWM_CLOAKED_APP` 归属？
3. `PrintWindow(PW_RENDERFULLCONTENT)` 在目标 Hook 线程自调用的最坏阻塞时间？是否会对某些应用造成重入/崩溃？
4. WGC 在 `IsBorderRequired=false` 可用性、最小化/cloaked 窗口帧、启动延迟上的实际表现能否作为主捕获？
5. 任务栏按钮定位能否通过 UIA 更可靠地映射到具体窗口（包括合并按钮/同进程多窗口）？是否需要用户设置“从不合并任务栏按钮”作为限制？
6. 定向注入在前台切换时是否会漏掉快速操作（用户瞬间最小化）？是否需要在窗口创建时预注入？注入被 AV/EDR 拦截的概率？
7. R1 与 R2 的空闲工作集/显存/首帧延迟真实数据；是否值得保留 D3D 设备短时保活？
8. 多显示器不同 DPI/不同刷新率/任务栏停靠边/自动隐藏任务栏的实际行为与可接受降级。
9. Explorer 重启/崩溃循环/安全模式下用户体验与恢复逻辑。
10. 无障碍/减少动效（系统关闭动画）与全屏/专注模式下的行为策略。

---
