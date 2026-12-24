# P0 技术预研报告：Rust macOS Genie 窗口动画（Windows 桌面工具）

> **阶段**：P0 只读技术预研与可行性审计  
> **日期**：2026-12-23  
> **约束执行**：本阶段未创建正式项目代码，未修改系统配置/注册表/环境变量，未安装软件/驱动/依赖，未注入任何进程或运行 Hook，未修改或创建 Git 仓库。全部结论来自公开仓库源码、公开 Issue/README/注释与 Microsoft 官方文档；未进行运行时基准测试，因此本文不包含任何“实测性能数据”。

## 0. 最终结论（先看这里）

**结论：CONDITIONAL GO（条件性 GO）——建议进入 P1，但仅限先做小规模、可淘汰的技术验证原型，不应直接进入完整产品开发。**

理由：

1. **技术路径存在且已被社区验证可行**：`windhawk-mods/mods/macos-minimize-animation.wh.cpp`（v3.3.1，3,334 行）证明“Hook 最小化/恢复 API + DWM 禁用过渡 + 窗口快照 + 透明幽灵窗口逐帧 Genie 扭曲”在 Windows 10/11 上可以实现；但其实现依赖 Windhawk 的**全进程注入**与运行时，不能直接等同于独立后台程序。
2. **核心难点不在 Genie 数学，而在时序、注入与稳定性**：能否在最小化/恢复**动作发生前**可靠拦截、如何在 Explorer / 目标进程内安全运行 Hook、如何避免 Explorer 卡死或崩溃、如何无闪烁地恢复窗口、如何在不常驻 GPU/WebView 的情况下保持 5–15 MB 空闲内存，这些都必须先用原型验证。
3. **不存在“纯外部、零注入、100% 覆盖”的可靠方案**：普通 `SetWinEventHook` 的 out-of-context 回调是异步排队且不能阻止事件；要获得同步前置拦截与无闪烁恢复，至少需要一个极小的原生 Hook DLL 注入 Explorer 和/或目标 GUI 进程。管理员/高完整性进程、受保护进程、独占全屏游戏、反作弊进程、安全桌面按设计无法被普通完整性进程注入或 Hook。
4. **必须明确接受的限制**：无法保证所有窗口类型（UWP/WinUI 3/DirectComposition/Electron/自绘标题栏）100% 覆盖；同一应用多窗口合并任务栏按钮时图标定位可能失败；高完整性窗口只能回退系统原生动画；Windows 11 不同版本任务栏 UIA 结构可能变化。
5. **推荐先验证的实验**：见第 9 节“待实验假设”与 `docs/P0_ARCHITECTURE_PROPOSAL.md` 的 P1 原型范围；如果 DWM cloak/transitions、Explorer Hook 稳定性、截图延迟、任务栏定位、渲染器空闲资源这五项中有任一项达不到 `docs/P0_PERFORMANCE_BUDGET.md` 的硬性门槛，应缩小范围（例如仅支持标准 Win32 + 正常权限）或退回 NO-GO，而不是用补丁堆叠。

---

## 1. 调查范围、方法与证据等级

### 1.1 实际调查的仓库与版本

| 仓库 | 本地临时克隆路径 | Commit | 主要调查文件 |
|---|---|---|---|
| `ramensoftware/windhawk-mods` | `%TEMP%\p0_research\windhawk-mods` | `d438983475b8393be2f219951be06b401eb19bcd`（2026-12-23） | `mods/macos-minimize-animation.wh.cpp`（v3.3.1）、`README.md` |
| `ramensoftware/windhawk` | `%TEMP%\p0_research\windhawk` | `929b711c063b7b976b3e1727bde30dd34823e68c`（2026-12-03） | `ARCHITECTURE.md`、`LICENSE`、`src/windhawk/engine/mod.cpp`、`mods_api.cpp`、`all_processes_injector.cpp`、`new_process_injector.cpp`、`dll_inject.cpp`、`process_lists.h` |
| `TranslucentTB/TranslucentTB` | `%TEMP%\p0_research\TranslucentTB` | `62276f0d1b43be03ada0ae90063f2cb95a74c2f3`（2026-11-24） | `TranslucentTB/main.cpp`、`application.cpp/.hpp`、`mainappwindow.cpp`、`taskbar/taskbarattributeworker.cpp/.hpp`、`ExplorerHooks/*`、`ExplorerTAP/*`、`windows/window.cpp`、`windows/messagewindow.cpp`、`managers/startupmanager.cpp`、`loadabledll.cpp`、`resources/TranslucentTB.manifest`、`LICENSE.md` |
| `Potassiumuncher/MacOS-Animation-for-windows` | `%TEMP%\p0_research\potassium` | `2cdf5a0b63d4ed6959a6ce0f25778e990ccace58` | 仅含两个 GIF，无源码、无 README、无 LICENSE（与 mod 中“ported verbatim”引用不一致，见第 8 节） |

> 说明：以上仓库仅在系统临时目录以 `--depth 1` 克隆用于只读分析，未写入工作区，也未修改任何仓库。

### 1.2 证据等级标记

本文对每条关键结论使用以下标记，避免把推测当成已验证事实：

- **【源码已验证】**：直接来自克隆源码的具体文件、函数、行号或官方仓库文档。
- **【官方文档已验证】**：直接来自 Microsoft Learn 页面正文（已抓取或核对）。
- **【合理推断】**：由源码/文档与 Windows 机制推导，尚未在本机运行验证。
- **【待实验假设】**：必须在 P1 原型中用实验证伪/证实，不能作为已确定事实。

### 1.3 本次未做的事

- 未编译或运行 Windhawk mod / TranslucentTB。
- 未在本机注入 DLL、调用 Hook、修改窗口样式、运行基准测试。
- 未验证本机 Windows 版本上的 `DWMWA_CLOAK` 跨进程行为、UIA 任务栏树、WGC 边框/最小化帧行为等；这些均列明为待实验项。

---

## 2. MacOS Minimize Animation（Windhawk Mod）源码分析

### 2.1 基本信息与总体结构

- 文件：`mods/macos-minimize-animation.wh.cpp`（3,334 行），版本 **3.3.1**，作者 Abdullah Masood；元数据声明 `@include *`、`@license MIT`，编译选项链接 `dwmapi/gdi32/d2d1/ole32/oleaut32/uuid/shell32`。
- 功能范围：最小化 Genie、恢复反向 Genie、应用启动（实验）、窗口关闭（实验）、隐藏到托盘作为关闭（可选）、WinMac Dock 目标集成、Classic（GDI 扫描线）与 Modern（Direct2D 网格）两套渲染器。
- 依赖的 Windhawk 运行时 API（非独立程序可直接复用的部分）：
  - 元数据：`@id`、`@name`、`@include *`、`@compilerOptions`、`@license`。
  - 生命周期：`Wh_ModInit`（3265 行）、`Wh_ModSettingsChanged`（3289 行）、`Wh_ModBeforeUninit`（3296 行）、`Wh_ModUninit`（3301 行）。
  - 设置：`Wh_GetIntSetting` / `Wh_GetStringSetting` / `Wh_FreeStringSetting`（`MacGenieLoadSettings`，569–622 行）。
  - Hook 安装：`Wh_SetFunctionHook`（7 处，3279–3285 行）。

Mod 内部全局状态（503–549 行）：

- `g_SnapshotCache: unordered_map<HWND, SnapCache>`：保存每个已最小化窗口的 32 位 DIB 快照，用于恢复动画。
- `g_IconPositions`、`g_ProcessIconPositions`：按 HWND / 进程学习到的任务栏图标 X 坐标缓存。
- `g_LaunchSeen`、`g_AnimActive`：启动动画去重与“每窗口同时只跑一个动画”。
- `g_WorkerThreads` + `g_WorkerThreadsMutex` + `g_unloading`：卸载协作，确保 `Wh_ModUninit` 等所有工作线程退出后才释放 D2D 工厂和缓存。
- `g_d2dFactory`：多线程 `ID2D1Factory`，在 `Wh_ModInit` 创建（3274 行）。由于 `@include *`，它会在**每个被注入的进程**中执行这段初始化。

### 2.2 Hook 安装与最小化/恢复/启动/关闭调用链

`Wh_ModInit`（3265–3287 行）安装 7 个 user32 函数的内联 Hook：

| Hook API | 原函数类型 | Hook 函数（行号） | 拦截目的 |
|---|---|---|---|
| `DefWindowProcW` | `LRESULT(HWND, UINT, WPARAM, LPARAM)` | `DefWindowProcW_Hook`（3024–3140） | 捕获 `WM_SYSCOMMAND` 的 `SC_MINIMIZE` / `SC_RESTORE`；关闭消息；`WM_WINDOWPOSCHANGED` 等生命周期；响应 WinMac Dock 的 `GenieCanAnimate` 消息 |
| `DestroyWindow` | `BOOL(HWND)` | `DestroyWindow_Hook`（2959–2978） | 捕获 Chromium/Firefox/Electron 等自行销毁窗口的关闭路径 |
| `ShowWindow` | `BOOL(HWND, int)` | `ShowWindow_Hook`（2980–3022） | 捕获 `SW_MINIMIZE`/`SW_SHOWMINIMIZED`/`SW_SHOWMINNOACTIVE`、`SW_RESTORE`/`SW_SHOWNORMAL`、`SW_HIDE`（关闭/托盘）以及首次显示（启动） |
| `ShowWindowAsync` | `BOOL(HWND, int)` | `ShowWindowAsync_Hook`（3152–3177） | 捕获自定义标题栏应用、WinUI/UWP 等通过异步方式最小化/恢复/隐藏的路径 |
| `SetWindowPlacement` | `BOOL(HWND, const WINDOWPLACEMENT*)` | `SetWindowPlacement_Hook`（3179–3197） | 捕获通过 `WINDOWPLACEMENT.showCmd` 最小化/隐藏/恢复的路径 |
| `CloseWindow` | `BOOL(HWND)` | `CloseWindow_Hook`（3199–3202） | 捕获通过 `CloseWindow` 最小化的路径（Windows 上 `CloseWindow` 实际执行最小化） |
| `SetWindowPos` | `BOOL(HWND, HWND, int, int, int, int, UINT)` | `SetWindowPos_Hook`（3205–3224） | 捕获 Store/UWP 通过 `SWP_SHOWWINDOW`/`SWP_HIDEWINDOW` 显示/隐藏窗口的路径 |

> 关键设计点：**Hook 安装在调用这些 API 的那个进程里**。最小化可能由应用自己调用（标题栏、快捷键 `Win+Down`、自定义标题栏），也可能由 Explorer/任务栏调用（点击任务栏按钮、任务栏菜单）；恢复同样可能由 Explorer 调用 `ShowWindowAsync`/`SetWindowPlacement`/发送 `WM_SYSCOMMAND`。这是 `@include *`（所有进程注入）的根本原因。

主调用链（Modern 路径）：

```text
Wh_ModInit
 ├─ MacGenieLoadSettings
 ├─ D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED)
 └─ Wh_SetFunctionHook × 7

[最小化，应用自身触发]
ShowWindow_Hook(SW_MINIMIZE)
 / ShowWindowAsync_Hook / SetWindowPlacement_Hook / CloseWindow_Hook
 / DefWindowProcW_Hook(WM_SYSCOMMAND, SC_MINIMIZE)
   ├─ ShouldAnimateMinimizeRestore / MacGenieShouldAnimate
   ├─ MacGenieSetDwmTransitions(hWnd, FALSE)   // DWMWA_TRANSITIONS_FORCEDISABLED = TRUE
   ├─ StartMacGenieAnim(hWnd, rising=FALSE, ...)
   │    ├─ 资格检查 / g_AnimActive 去重
   │    ├─ MonitorFromWindow / GetWinMacDock
   │    ├─ 目标 X：光标在任务栏外? GetTaskbarButtonX(UIA) : 光标 X
   │    ├─ CreateDIBSection + PrintWindow(PW_RENDERFULLCONTENT) + CopySnapshot
   │    ├─ 缓存快照副本到 g_SnapshotCache[hWnd]
   │    ├─ CreateEvent(hFirstShown) + MacGenieSpawnWorker(Modern/Classic)
   │    └─ WaitForSingleObject(hFirstShown, 200ms)
   └─ ShowWindow_Original / DefWindowProcW_Original（真实最小化发生）

[恢复，任务栏/应用触发]
ShowWindow_Hook(SW_RESTORE | SW_SHOWNORMAL, IsIconic)
 / DefWindowProcW_Hook(WM_SYSCOMMAND, SC_RESTORE)
   ├─ MacGenieSetDwmTransitions(hWnd, FALSE)
   ├─ MacGenieSetCloak(hWnd, TRUE)             // DWMWA_CLOAK = TRUE
   ├─ ShowWindow_Original / DefWindowProcW_Original（窗口在 cloaked 状态恢复）
   └─ StartMacGenieAnim(hWnd, rising=TRUE, cloakHidden=TRUE)
        ├─ 从 g_SnapshotCache[hWnd] 复制快照；无缓存则 CaptureNow()（对 cloaked 窗口 PrintWindow）
        └─ MacGenieSpawnWorker(MacGenieAnimThread / Classic)

[工作线程]
MacGenieAnimThread（Modern，1204–1771） / MacGenieAnimThreadClassic（1782–2177）
   ├─ 每帧：几何计算 → 网格/扫描线变形 → 写入 DIB → UpdateLayeredWindow → PlaceGenieFrame
   ├─ 首帧非退化：DwmFlush(); SetEvent(hFirstFrameShown); firstFrame=FALSE
   ├─ 高精度 waitable timer 按 2×刷新率节流；超时则 SwitchToThread / Sleep(1)
   └─ Teardown：恢复窗口可见性(取消 cloak / layered alpha)、恢复 DWM transitions、
                完成关闭 / 延迟最小化、释放 D2D/GDI/DIB/幽灵窗口、清理 g_AnimActive
```

启动/关闭动画（实验性）额外路径：

- 启动：`ShowWindow_Hook` / `ShowWindowAsync_Hook` / `SetWindowPos_Hook(SWP_SHOWWINDOW)` → `MacGenieLaunchPrepare`（2669–2703 行）禁用 transitions 并用 DWM cloak（Firefox 首窗例外用 `WS_EX_LAYERED` + alpha 0）提前隐藏窗口 → 调用原始显示 → `MacGenieLaunchCommit` 启动 `MacGenieLaunchThread`（3229–3263 行），等待 60ms + shell cloak 解除后播放 rising Genie。
- 关闭：`DestroyWindow_Hook` / `DefWindowProcW_Hook`（`WM_CLOSE`/`SC_CLOSE`，针对 Console/Terminal/Task Manager/WinUI 类）/ `ShowWindow(SW_HIDE)` / `ShowWindowAsync(SW_HIDE)` / `SetWindowPlacement(SW_HIDE)` / `SetWindowPos(SWP_HIDEWINDOW)` → `MacGenieStartClose`（2808–2822 行）→ `StartMacGenieAnim(isClosing=TRUE)` → 等待首帧后 cloak 真实窗口 → `MacGenieWaitCloseAnim`（2760–2777 行，使用 `MsgWaitForMultipleObjectsEx` 泵送 sent messages）或 `MacGenieFinishClose`（1004–1052 行）重新投递关闭消息。

### 2.3 窗口生命周期识别

- **基础资格** `MacGenieShouldAnimate`（721–742 行）：
  - 非桌面/壁纸/ Dock 表面（`IsDockOrWallpaperSurface`，626–647 行，排除 `WorkerW`/`Progman`（同 Explorer PID）、`WinUIDesktopWin32WindowClass` 标题为 `WinMac Dock`）。
  - 非 `WS_CHILD`；窗口尺寸 ≥ 40×40；不在 `MonitorFromRect(..., MONITOR_DEFAULTTONULL)` 之外（排除停放在屏外的壁纸播放器）。
- **排除程序** `MacGenieIsExcluded`（656–687 行）：按窗口所属进程的可执行文件路径/文件名/去 `.exe` 名称匹配设置列表；刻意不依赖 Windhawk 的按进程排除列表，因为动画往往由另一个进程（Explorer/Shell）触发。
- **最小化/恢复资格** `ShouldAnimateMinimizeRestore`（744–756 行）：如果 WinMac Dock 发布了 `WinMac.Dock.GenieLookup.v3` 全局 atom，且 `Local\WinMac.Dock.UseDefaultMinimize.v1` 事件存在，则把动画让给 Dock 默认行为。
- **每窗口单动画**：`g_AnimActive` 插入（2256–2274 行）；任何启动/最小化/恢复动画成功后把 HWND 加入 `g_LaunchSeen`，避免启动动画二次触发。
- **关闭目标资格** `MacGenieIsCloseTarget`（2861–2884 行）：可见、非最小化、`GetAncestor(GA_ROOT)==hwnd`、由当前线程拥有、非 child/工具窗口/有 owner、非弹窗类（`MacGenieIsPopupClass`，2825–2835 行）、非 Explorer 非文件夹窗口（`MacGenieIsBlockedShellWindow`，2852–2855 行）、未 cloaked、宽高 ≥ 300×300。
- **隐藏到托盘作为关闭** `MacGenieShouldTreatHideAsClose`（2899–2932 行）：同进程主窗口、≥300×300、且距上次显示超过 1500ms（用 `GenieShownTick` 窗口属性防止应用启动/恢复时 show→hide→re-show 循环）。
- **窗口属性状态机**：`GenieCloseAnimating`、`GenieCloseHandled`、`GenieCloseBypass`、`GenieBypass`、`GenieShownTick`（RemoveProperty 在 `WM_DESTROY`/重新显示时清理）。
- **WinMac Dock 集成**：通过 `SetPropW` 全局 atom（`WinMac.Dock.GenieEdge.v2`、`WinMac.Dock.GenieCenter.v2`、`WinMac.Dock.GenieIconPixels.v2`、`WinMac.Dock.GenieItem.<HWND>`）与注册消息 `WinMac.Dock.GenieLookup.v3` / `WinMac.Dock.GenieReveal.v1` 完成；与任务栏目标无关时可完全忽略。

### 2.4 窗口截图（快照）机制

核心代码在 `StartMacGenieAnim`（2191–2603 行）：

1. **几何**：先 `GetWindowRect`（原始窗口矩形，含不可见调整边框），再用 `DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)` 取合成后的实际可见边框；`offsetX/offsetY = extRect - winRect`，`w/h` 取扩展边框尺寸。超过 `MACGENIE_MAX_CANVAS_PIXELS`（64 MPixels，1171 行）直接放弃动画回退系统原生动画。
2. **分配**：`CreateDIBSection` 创建 32 位 top-down DIB（`BI_RGB`），`data->hBitmap/pBits` 即快照像素（2375–2405 行）。
3. **`CaptureNow`（2463–2495 行）**：
   - 另建 `rawW×rawH` 临时 32 位 DIB（`GetWindowRect` 原始尺寸）。
   - 通常：`PrintWindow(hWnd, hTempDC, PW_RENDERFULLCONTENT)`（`PW_RENDERFULLCONTENT = 2`，320–322 行定义；注意官方 `PrintWindow` 文档页面只列出 `PW_CLIENTONLY`，该 flag 在 SDK 头文件中存在）。
   - 关闭动画且目标为前台窗口时例外：用屏幕 `BitBlt` 抓取（代码注释解释：Chromium 关闭时 `PrintWindow` 可能只返回标题栏带）。
   - `GdiFlush()` 后 `CopySnapshot`。
4. **`CopySnapshot`（2415–2456 行）**：
   - 将 `rawW×rawH` 按 `offsetX/offsetY` 裁剪到 `w×h` 的扩展边框快照；
   - 保留每像素预乘 alpha（`a == 0 ? 0 : p`），避免 Mica/acrylic 半透明区域变灰；
   - 兜底：若非主显示器上超过 50% 像素 alpha 为 0（DWM 不返回 Mica/acrylic 背景），强制把这些像素置为不透明深色，避免窗口背景完全消失。
5. **缓存**：最小化捕获完成后，除当前动画 DIB 外，再分配一份同尺寸 DIB 复制到 `g_SnapshotCache[hWnd]`（2534–2552 行），供恢复使用。恢复时若缓存尺寸一致则 `memcpy` 使用，否则对 cloaked 恢复后的窗口调用 `CaptureNow()`（注释称 `PrintWindow` 对 cloaked 窗口有效，2497–2519 行）。
6. **首帧同步**：对最小化/关闭（`rising == FALSE`）创建 `CreateEvent`；`DuplicateHandle` 给 worker；`StartMacGenieAnim` 在返回前 `WaitForSingleObject(hFirstShown, 200)`（2578–2583 行），保证幽灵窗口第一帧（`UpdateLayeredWindow` + `DwmFlush`）呈现后才继续真实最小化。

已知截图局限（来自源码注释与 README“Known issues”）：

- 硬件加速/DirectComposition/WebView2/UWP 窗口的 `PrintWindow(PW_RENDERFULLCONTENT)` 可能返回黑图、空白或仅部分内容；Chromium 关闭时已用屏幕抓取规避，但说明 `PrintWindow` 并不可靠。
- Mica/acrylic 实时模糊不能被静态快照捕获；非主显示器上 DWM 常返回全透明，代码回退为不透明深色背景。
- 受保护内容（DRM 视频等）无法被 `PrintWindow`/WGC 捕获。
- 官方文档明确 `PrintWindow` 是**同步阻塞**函数，取决于目标窗口/线程响应；在 UI 线程调用可能导致应用无响应（见第 4 节）。

### 2.5 任务栏图标定位

1. **找到目标监视器的任务栏** `FindTaskbarForMonitor(HMONITOR)`（809–821 行）：
   - 主任务栏：`FindWindowW(L"Shell_TrayWnd", NULL)`；
   - 非主监视器：枚举 `FindWindowExW(NULL, ..., L"Shell_SecondaryTrayWnd", NULL)`，返回 `MonitorFromWindow == hMon` 的那个。
2. **定位按钮 X** `GetTaskbarButtonX(hWndApp, fallbackX, hMon)`（829–991 行）：
   - 取进程名（`OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` + `QueryFullProcessImageNameW`），生成 `processKey = lowercase(exeBase) + "_" + hMon`。
   - `CoInitializeEx(COINIT_APARTMENTTHREADED)`（调用线程通常是 GUI/Explorer 线程；若是 MTA 返回 `RPC_E_CHANGED_MODE` 也继续）。
   - `CoCreateInstance(CUIAutomation8)`，失败回退 `CUIAutomation`。
   - `ElementFromHandle(hTray)`，`FindAll(TreeScope_Descendants, ControlType == Button OR ListItem)`。
   - 遍历元素，取 `CurrentName` 和 `CurrentBoundingRectangle`，按启发式打分（925–958 行）：
     - 名称与窗口标题完全相同 +1000；
     - 标题包含按钮名/按钮名包含标题各 +500；
     - 按钮名包含进程名 +400；对 Chrome/Edge/Firefox/Brave/Opera/Vivaldi 做别名映射后匹配 +900；
     - 标题中长度 ≥4 的单词出现在按钮名 +50/词；
     - 名称含 `start` / `search` / `task view` / `widgets` 各 -500；
     - 取分数最高且 `bRect.right > bRect.left && bRect.left < monRight - 50` 的按钮中心 X。
   - 缓存：`g_IconPositions[hWndApp]`、`g_ProcessIconPositions[processKey]`；UIA 找不到时使用缓存或 fallback。
3. **快速路径与默认值**（`StartMacGenieAnim` 2303–2350 行）：
   - 读 `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarAl`：0 → `monLeft + 160`；否则 → 屏幕水平中心。
   - **光标在任务栏区域外**（`!PtInRect(&workArea, pt)`）时：直接采用光标 X 作为目标并写入 `g_IconPositions[hWnd]`（用户点击了该窗口的任务栏按钮，X 最准确，尤其同进程多窗口时）。
   - 否则（标题栏/键盘最小化）：每次调用 `GetTaskbarButtonX` 做 UIA 查询。
   - 对 WinMac Dock：跳过 UIA/光标逻辑，使用 Dock 属性提供的 `point`。
4. **已知问题与局限**（源码注释 + README + 合理推断）：
   - 同一进程多窗口（多个浏览器 Profile 等）在 UIA 名称打分中会并列；mod 注释明确承认 UIA 无法可靠区分，因此依赖“光标点击任务栏”路径学习每个 HWND。
   - 任务栏合并按钮/分组、固定应用（pinned）、任务栏溢出、多显示器不同缩放、Windows 10 经典任务栏 vs Windows 11 XAML 任务栏的 UIA 树都可能影响匹配。
   - 代码只求按钮中心 **X**，并假设任务栏水平位于底部或顶部（Modern 几何使用 `iGeom` 22×`COMPAT_ICON_SIZE`，对垂直任务栏/侧边任务栏无完整支持；Classic 用 `dockY` 只区分上下）。
   - UIA 在 Hook 线程同步执行，可能耗时数十至数百毫秒；Explorer 卡死时可能阻塞。
   - 对 Win11 的 `TaskbarAl` 仅反映对齐方式，不反映“多显示器任务栏只在主屏”/自动隐藏等状态。

### 2.6 Genie 网格扭曲实现

#### Modern 引擎（Direct2D，默认设置实际为 Classic，见下）

入口 `MacGenieAnimThread`（1204–1771 行）：

1. **线程优先级**：`THREAD_PRIORITY_HIGHEST`（1211 行；注释解释不使用 `TIME_CRITICAL` 以免抢占宿主 UI 线程）。
2. **目标几何**（1213–1285 行）：
   - `wGeom = { targetRect.left, targetRect.top, width, height }`（屏幕坐标）。
   - 通过 `Shcore.dll` 的 `GetDpiForMonitor`（System32-only `LoadLibraryExW(..., LOAD_LIBRARY_SEARCH_SYSTEM32)`）得到 `dpiScale`。
   - 默认任务栏高度 `COMPAT_TASKBAR_HEIGHT=70`、图标尺寸 `COMPAT_ICON_SIZE=33`（按 DPI 缩放）；再用 `FindTaskbarForMonitor` + `GetWindowRect` 的真实任务栏 top 覆盖 `iGeom.y`。
   - 任务栏目标 `iGeom`：x = `targetDockX - 11`，y = 任务栏 top，宽 22，高 `33*dpiScale`（若 WinMac Dock 则用 Dock 点与图标宽度）。
   - 关闭动画：目标改为屏幕边缘中心（按 `close_direction`：左/右/上/下）。
3. **画布裁剪**（1291–1339 行）：
   - 以窗口矩形与 Dock 目标点构造紧致 bounding box，并加 sway 余量：`sway = max(|w.left - i.left|, |w.right - i.right|) / 7`，`padX = max(w/2, sway) + 1`；侧边 Dock 额外加纵向 sway。
   - `GetGenieMonitorUnion`（1120–1146 行）取窗口所在监视器与目标监视器并集；`ClampGenieCanvas`（1152–1165 行）裁剪但保证不切掉窗口或目标列；`ClipGenieCanvasToDesktop`（1180–1193 行）再裁剪到虚拟桌面并检查 64MP 上限。
   - 注释说明：v3.1.3 从整虚拟桌面缩小到紧致包围盒，以消除 AMD GPU 上 `UpdateLayeredWindow` 大画布卡顿。
4. **资源创建**（1341–1406 行）：
   - 屏幕 DC、兼容 DC、32 位 DIB section（画布 `vWidth×vHeight`）、幽灵窗口：
     `CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE, L"STATIC", NULL, WS_POPUP, ...)`；
   - Direct2D：`ID2D1DCRenderTarget`（`D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE`，`DXGI_FORMAT_B8G8R8A8_UNORM`，预乘 alpha），从快照 `pBits` 创建 `ID2D1Bitmap` 和 `ID2D1BitmapBrush`（线性插值 + clamp）。
5. **帧循环**（1408–1673 行）：
   - **时间与缓动**：`QueryPerformanceCounter`；`raw = min(elapsed / duration, 1)`；`eased = raw²(3-2raw)`；`t = rising ? 1-eased : eased`（恢复时反向播放 1→0）。
   - **刷新率与节流**：`DwmGetCompositionTimingInfo(NULL, &ti)` 得到 `rateRefresh`，`frameInterval = 1000 / (hz * 2)`（默认 240Hz fallback）；`CreateWaitableTimerExW(CREATE_WAITABLE_TIMER_HIGH_RESOLUTION)`，失败则普通 waitable timer。每帧按 `max(render, interval)` 节流，超时 `SwitchToThread`，无 timer 时 `Sleep(1)`（避免忙等）。
   - **网格计算**：`tile_count` 默认 35（设置范围 8–96），建 `(yTiles+1)×(xTiles+1)` 网格；对每个 `(tx, ty)` 调用 `CalculateLampVertex`（1102–1113 行），内部按目标在窗口上方/下方决定是否镜像坐标，再调用 `CalculateLampVertexMacOS`（1077–1096 行）。
     - macOS “lamp” 曲线公式（源码实现）：
       - `split = 0.3`；`k = p <= split ? p/split : 1`；`j = p > split ? (p-split)/(1-split) : 0`；
       - `expandHeight = i.y - w.y - w.height`；`fullHeight = (i.y - w.y) - expandHeight*(1-k)`；`height = fullHeight*(1-j)`；
       - `y = ty * height`；
       - `x = tx*i.width + tx*(w.width-i.width)*(1-j)*(1-ty) + tx*(w.width-i.width)*(1-k)*ty`；
       - `effectX = sin(((height-y)/fullHeight)*2π + π) * (w.x + w.width*tx - (i.x + i.width*tx)) / 7 * k`；
       - `offsetX = (i.x-w.x)*(y/(fullHeight+0.1))*k + (i.x-w.x)*j`；
       - `offsetY = i.y - w.y - height - expandHeight*(1-k)`；
       - 输出 `(w.x + x + offsetX + effectX, w.y + y + offsetY)`。
     - 左右侧 Dock（`dock.edge == 2/3`）交换 `w/i` 的 x/y 传入曲线。
   - **退化保护与轮廓缓存**（1482–1562 行）：计算网格包围盒；若宽或高 <2px 标记 `degenerate` 并跳过呈现（避免收尾时闪一条线）；构建圆角矩形外轮廓 `ID2D1PathGeometry`（圆角半径 `min(12, min(w,h)/2)`，三次贝塞尔 `K=0.5523`），包围盒移动 >0.5px 才重建并缓存。
   - **绘制**（1564–1615 行）：
     - `PushLayer` 用轮廓几何作为 `geometricMask`（`D2D1_ANTIALIAS_MODE_PER_PRIMITIVE`）。
     - 对每个网格 quad：`CreateQuadGeo` 生成四边形（向中心膨胀 `BloatPoint`，`bloatAmt` 为 `0.05*min(quadW,quadH)` 并 clamp 到 0.20–0.40，弥补接缝）；由 p1/p2/p3 计算仿射变换矩阵 `m11,m12,m21,m22,m31,m32`；`bmpBrush->SetTransform(...)`；`rt->FillGeometry(quadGeo, bmpBrush)`；每帧每 quad 创建/释放一个 `ID2D1PathGeometry`（35×35 = 1225 个/帧）。
     - `PopLayer`，`EndDraw`。
   - **呈现与首帧同步**（1617–1648 行）：
     - 非退化帧：`UpdateLayeredWindow(hGhost, hScreenDC, &ptDst, &sz, hMemDC, &ptSrc, 0, &bf, ULW_ALPHA)`；`PlaceGenieFrame`（WinMac Dock 场景下把幽灵窗口插入到 Dock material 窗口之下/之上）。
     - 首帧：`DwmFlush()` 保证已呈现，置 `firstFrame=FALSE`，`SetEvent(hFirstFrameShown)` 通知 Hook 线程放行真实最小化/关闭。
6. **Teardown**（1675–1770 行）：
   - rising：恢复窗口可见性（cloak 或 `SetLayeredWindowAttributes(255)` + 恢复原始 `GWL_EXSTYLE`）；
   - 非延迟最小化/非关闭：`MacGenieSetDwmTransitions(hWnd, TRUE)`；
   - closing：`MacGenieFinishClose(data)`；
   - 释放 `bmpBrush/snapshotBmp/rt`、恢复/删除 DC、删除 DIB、`ReleaseDC`、`DestroyWindow(hGhost)`；
   - 关闭/置位首帧事件；
   - 延迟最小化（自动隐藏任务栏）：等待到 `unhideDurationMs`，用 `GenieBypass` 属性 + `SendMessageTimeoutW(WM_SYSCOMMAND, SC_MINIMIZE)` 完成真实最小化，取消 cloak、恢复 transitions、`SetForegroundWindow(nextApp/Progman)`；
   - `g_AnimActive.erase(hRealWnd)`，`delete data`。

#### Classic 引擎（GDI 逐扫描线）

入口 `MacGenieAnimThreadClassic`（1782–2177 行），与 Modern 共用 `MacGenieAnimData`、建立/捕获/首帧事件/Teardown 契约：

- 目标 Dock 坐标、几何边界裁剪与 Modern 类似，但只用 GDI：
  - `morphAt(v, tt)`：`m = tt*(1+SPREAD) - (1-v)*SPREAD`，`SPREAD=0.65`，clamp 到 [0,1] 后 smoothstep。
  - 每帧先 `memset` 清空 `boundW×boundH` 32 位画布。
  - 预先计算 `yb[k]`（每个源行 k=0..H 在屏幕上的落点）：`idY + (dockY - idY)*e + dockOffsetY*tt`。
  - 逐目标行 `yC`：找所在源行段 `kSeg`，线性插值 `v`；求该行 `width = W + (neckW-W)*em`、`cx = origCenterX + (dockXf-origCenterX)*em`；逐像素按最近邻 `u = (xC+0.5-leftCanvas)/width` 取源像素 `(srcX, srcRow)` 复制 RGBA（保留预乘 alpha）；最末 20% 进度用 `SourceConstantAlpha` 做整体淡出。
  - `UpdateLayeredWindow`（`ULW_ALPHA`）；首帧 `DwmFlush`；同样 2×刷新率 timer 节流；同样 Teardown。
- 特点：CPU 逐像素复制（`O(boundW×boundH)`/帧），无 D2D 对象创建开销；大窗口/高分辨率下 CPU 消耗高；边缘为最近邻采样，视觉较硬。

> **源码默认值差异**：README 第 42–49 行称 Modern 由 Potassiumuncher 贡献、第 61–62 行称“As of v3.0.0 the default animation is his engine”；但设置块第 270 行 `engine: classic`，原子变量第 520 行 `g_classicEngine{true}`，即 **v3.3.1 实际默认仍是 Classic**。报告以源码实际行为为准。

### 2.7 动画结束后的窗口状态处理

- **恢复动画结束时**：若原先用 cloak 隐藏（`hiddenByCloak == TRUE`），先 `DwmSetWindowAttribute(hWnd, DWMWA_CLOAK, FALSE)`；否则 `SetLayeredWindowAttributes(..., 255)` 并恢复原扩展样式。此时幽灵窗口仍在（topmost、覆盖窗口区域），随后统一销毁幽灵窗口，因此真实窗口是在幽灵覆盖下显露，避免桌面闪帧（顺序见 1680–1713 行）。
- **最小化动画结束时**：真实窗口已由原始最小化调用隐藏；只销毁幽灵窗口与缓存（快照缓存保留供恢复）；重新启用 DWM transitions。
- **关闭动画结束时**：`MacGenieFinishClose` 负责取消 cloak、移除属性、重新投递 `WM_CLOSE`/`SC_CLOSE`/`ShowWindowAsync(SW_HIDE)`（带 bypass 标记），或在 `WM_DESTROY` 路径下由等待中的 Hook 线程放行 `DestroyWindow_Original`。
- **失败回滚**：
  - `StartMacGenieAnim` 中任意失败调用 `BailOut`：释放 DC/DIB、`MacGenieUndoRisingHide`（取消 cloak 或 alpha）或恢复 transitions、移除 `g_AnimActive`、删除 data。
  - Worker 无法建立渲染时 `MacGenieSkipRender`（1062–1072 行）：给首帧事件置位让 Hook 放行，并保持关闭等待时长再完成关闭。
  - 捕获/分配失败时回退原生系统动画（transitions 恢复 TRUE）。
- **卸载安全**：`Wh_ModBeforeUninit` 在锁内设 `g_unloading=true`，禁止新 worker；`Wh_ModUninit` 在 hooks 已禁用后收集并 `WaitForSingleObject(INFINITE)` 所有 worker 句柄，再释放 D2D 工厂与 `g_SnapshotCache`（3293–3334 行）。这是 Windhawk 的 DLL 卸载协作模式；独立实现若直接 `FreeLibrary` 而仍有 worker 在 Mod 代码中执行，会导致宿主进程崩溃。

### 2.8 使用的 Windows / 图形 API 清单

- **Hook/窗口生命周期**：`Wh_SetFunctionHook`, `ShowWindow`, `ShowWindowAsync`, `SetWindowPlacement`, `SetWindowPos`, `CloseWindow`, `DestroyWindow`, `DefWindowProcW`, `IsWindowVisible`, `IsIconic`, `GetWindowPlacement`, `GetWindowRect`, `GetWindowLongPtrW`, `SetWindowLongPtrW`, `GetAncestor`, `GetWindow`, `GetWindowThreadProcessId`, `GetWindowTextW`, `GetClassNameW`, `EnumWindows`, `SetPropW/GetPropW/RemovePropW`, `RegisterWindowMessageW`, `SendMessageTimeoutW`, `PostMessageW`, `SetForegroundWindow`.
- **DWM**：`DwmSetWindowAttribute`（`DWMWA_TRANSITIONS_FORCEDISABLED`, `DWMWA_CLOAK`）、`DwmGetWindowAttribute`（`DWMWA_EXTENDED_FRAME_BOUNDS`, `DWMWA_CLOAKED`）、`DwmFlush`、`DwmGetCompositionTimingInfo`。
- **截图/GDI**：`GetDC(NULL)`, `CreateCompatibleDC`, `CreateDIBSection`, `SelectObject`, `PrintWindow(PW_RENDERFULLCONTENT)`, `BitBlt`, `GdiFlush`, `DeleteObject`, `ReleaseDC`, `UpdateLayeredWindow`。
- **Direct2D**：`D2D1CreateFactory`, `ID2D1Factory::CreateDCRenderTarget`, `ID2D1DCRenderTarget::BindDC/BeginDraw/Clear/EndDraw/SetAntialiasMode/PushLayer/PopLayer/FillGeometry/SetTextAntialiasMode`, `CreateBitmap`, `CreateBitmapBrush`, `ID2D1PathGeometry`/`ID2D1GeometrySink`（直线/贝塞尔），`D2D1_LAYER_PARAMETERS`。
- **UI Automation / COM**：`CoInitializeEx`, `CoUninitialize`, `CoCreateInstance(CUIAutomation8/CUIAutomation)`, `IUIAutomation::ElementFromHandle/CreatePropertyCondition/CreateOrCondition`, `IUIAutomationElement::FindAll/get_CurrentName/get_CurrentBoundingRectangle`, `IUIAutomationElementArray`。
- **Shell/任务栏**：`FindWindowW(Shell_TrayWnd)`, `FindWindowExW(Shell_SecondaryTrayWnd)`, `SHAppBarMessage(ABM_GETSTATE)`, `RegGetValueW(TaskbarAl)`, `QueryFullProcessImageNameW`, `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)`, `GetCursorPos`, `PtInRect`, `MonitorFromWindow`, `MonitorFromRect`, `MonitorFromPoint`, `GetMonitorInfoW`, `EnumDisplayMonitors`（间接）, `GetSystemMetrics(SM_XVIRTUALSCREEN...)`, `LoadLibraryExW("Shcore.dll", SYSTEM32)`, `GetDpiForMonitor`。
- **计时/同步**：`QueryPerformanceFrequency/Counter`, `CreateWaitableTimerExW(CREATE_WAITABLE_TIMER_HIGH_RESOLUTION)`, `SetWaitableTimer`, `WaitForSingleObject`, `CreateThread`, `CreateEventW`, `DuplicateHandle`, `SetEvent`, `SwitchToThread`, `Sleep`, `std::mutex/atomic/unordered_map/vector`。

### 2.9 Windhawk Runtime 依赖 vs 可独立实现

| 能力 | Mod 当前实现 | 是否依赖 Windhawk | 独立 Rust 实现方式 |
|---|---|---|---|
| 进程注入 | `@include *`，由 Windhawk `AllProcessesInjector` / `NewProcessInjector` 注入 mod DLL 到匹配进程 | **是** | 自研定向注入器（远程线程/APC `LoadLibrary`）或 `SetWindowsHookEx` 触发 DLL 加载；只注入 Explorer + 目标进程 |
| API Hook | `Wh_SetFunctionHook` → `LoadedMod::SetFunctionHook` → `MH_CreateHookEx`（MinHook，`mod.cpp` 2000–2057 行） | 是（引擎调用 MinHook） | Rust `cdylib` + MinHook（C 源码经 `cc` 编译）或纯 Rust inline-hook crate（`retour` 等） |
| 设置读写 | `Wh_GetIntSetting` / `Wh_GetStringSetting` | 是 | 自研 TOML/JSON 配置 + 文件热加载或 IPC |
| 生命周期/卸载 | Windhawk 调用 `Wh_ModBeforeUninit` → 禁用 hooks → `Wh_ModUninit` → 卸载 DLL | 是 | 自研 Hook 管理器：逻辑禁用 + 线程汇聚；目标进程存活期间不强制 `FreeLibrary` |
| 窗口/几何/截图/DWM | 普通 Win32/DWM/GDI/D2D/UIA API | **否** | 可用 Rust `windows`/`windows-sys` 直接实现 |
| 动画渲染 | `ID2D1DCRenderTarget` + `ID2D1BitmapBrush` + `UpdateLayeredWindow` 或 GDI 扫描线 | **否** | Rust `windows` crate 调用 D2D/DComp/D3D11；或 GDI fallback |
| 启动/关闭动画 | Hook + 消息屏蔽/重投 | 否 | 可选，P1 不建议纳入 |

**结论**：核心动画算法、截图、DWM 控制、UIA 定位都不依赖 Windhawk；但**“自动注入全进程 + 内联 Hook + 设置/卸载生命周期”**这部分是 Windhawk 提供的，独立程序必须用更克制、可控的方式重做（推荐定向注入，而不是全进程）。

### 2.10 源码中暴露的兼容性、稳定性、性能问题

1. **全进程注入与全局 Hook 风险（高）**：`@include *` 使 mod 被加载到几乎所有用户进程；Windhawk 引擎在 `all_processes_injector.cpp`（364–420 行）默认排除关键进程/不兼容程序/游戏，但其余进程仍会加载 mod 并在 `Wh_ModInit` 创建 D2D 工厂。对独立产品而言，这是巨大的资源、AV/EDR、反作弊、崩溃面。
2. **Hook 线程同步阻塞（高）**：`StartMacGenieAnim` 在 Hook 调用线程执行 `PrintWindow`（同步阻塞，官方文档明确警告 UI 线程）、UIA `FindAll`（可能慢）、DIB 分配/拷贝，并在最小化时最多等待首帧 200ms（2580 行）。在 Explorer 进程中拦截任务栏最小化/恢复时，可能卡住 Explorer UI。
3. **关闭动画等待更久（高，实验性）**：`MacGenieWaitCloseAnim` 在应用 UI 线程最多等待 3.5s（`MacGenieAnimateBeforeNativeHide`，2946 行）或 4s（`DestroyWindow_Hook`，2968 行），期间用 `MsgWaitForMultipleObjectsEx` 处理 sent messages；同线程其他窗口会被冻结。关闭动画本身超出 P0 核心目标，建议不做。
4. **截图不可靠（高）**：`PrintWindow(PW_RENDERFULLCONTENT)` 对 DirectComposition/WebView2/UWP/硬件加速窗口可能黑/白/部分；Mica/acrylic 无法保留实时模糊；非主显示器透明回退；`PW_RENDERFULLCONTENT` 未在官方 `PrintWindow` 文档页列出（仅 SDK 头定义）。
5. **DWM Cloak 依赖（中高）**：恢复防闪依赖 `DwmSetWindowAttribute(DWMWA_CLOAK)`，官方枚举文档确认它可用于 `DwmSetWindowAttribute`（“Cloaks the window such that it is not visible to the user. The window is still composed by DWM.”），但需实测跨进程、flip-model、DirectComposition、WinUI 3、应用自身 cloaked 等场景；失败时回退 `WS_EX_LAYERED + alpha 0`，mod 注释指出 winit/tao 会重写 `GWL_EXSTYLE`、Windows 会从 flip-model/DirectComposition 窗口剥离 `WS_EX_LAYERED`，会导致闪烁/失效。
6. **内存缓存无上限（中高）**：`g_SnapshotCache` 为每个最小化窗口保留完整 `w×h×4` DIB（4K ≈ 33MB/窗口），只在下次动画开始或 `WM_DESTROY` 清理；大量最小化 4K 窗口会显著超出 5–15MB 空闲预算。
7. **每帧对象分配（中）**：Modern 每帧为每个 tile 调用 `CreateQuadGeo`（`CreatePathGeometry` + sink + 释放），35×35 网格约 1225 个 COM 对象/帧，产生分配抖动；tile_count 可配置。
8. **2× 刷新率定时与高优先级线程（中）**：以 `2 × refresh` 节流（默认 240Hz），在 120/144Hz 显示器上目标 240/288fps，超出 DWM 合成需要，浪费 CPU/GPU；`THREAD_PRIORITY_HIGHEST` 可能影响低端机前台应用。
9. **任务栏定位启发式（高）**：UIA 名称打分对同进程多窗口、合并任务栏、固定图标、不同语言标题均可能错误；依赖 `TaskbarAl` 注册表与光标位置；只支持水平任务栏；UIA 在 Explorer 中调用。
10. **多显示器/DPI 兼容（中高）**：README 声明多显示器支持为实验性且默认关闭；已知问题包括副屏首帧偏移/侧滑；现代几何用 `Shcore.dll` 的 `GetDpiForMonitor`（Win8.1+，非 KnownDLL 特别处理路径）；虚拟坐标/负坐标/混合 DPI 处理复杂。
11. **DWM transitions 恢复时序竞争（中）**：真实最小化放行后立即或动画结束恢复 `TRANSITIONS_FORCEDISABLED=FALSE`；若窗口动画/关闭被取消或应用重入，可能出现过渡状态残留；代码通过 `BailOut`/`MacGenieUndoRisingHide` 处理，但路径多。
12. **卸载/DLL 生命周期（中高，独立实现更严重）**：mod 依赖 Windhawk 在 `Wh_ModUninit` 前禁用所有 hooks 并等待 worker 退出；独立注入的 DLL 若在 Explorer 中热卸载，其他线程可能仍在 Hook 代码栈上，存在崩溃风险。
13. **启动/关闭动画实验性（中）**：README 明确 “experimental”；关闭会吞掉 `WM_CLOSE` 再重投，保存提示/取消可能重复弹窗（README 第 203–206 行）；Gecko 首窗、`DestroyWindow` 持有、消息循环重入均有特殊处理。
14. **文档与代码不一致（低）**：README 声称 Modern 为默认，实际源码默认 Classic；`PrintWindow` flag 文档差异；WinMac Dock 协议为第三方耦合。
15. **许可证/来源不清晰（中，见第 8 节）**：mod 元数据 MIT，但明确写着 Modern 几何/UIA 等 “ported verbatim from Potassiumuncher's genie engine”，而所链接的 Potassiumuncher 仓库仅有两个 GIF、无 LICENSE/源码；Windhawk 引擎与 TranslucentTB 均为 GPL-3.0。

---

## 3. TranslucentTB 架构分析

> 仓库：`TranslucentTB/TranslucentTB`，commit `62276f0d1b43be03ada0ae90063f2cb95a74c2f3`（2026-11-24）；许可证 **GPL-3.0**（`LICENSE.md` 首行 “GNU GENERAL PUBLIC LICENSE Version 3”）。以下只借鉴架构思想，不复制其 GPL 代码。

### 3.1 主进程架构与按需 UI

- **入口与进程加固**：`TranslucentTB/main.cpp`
  - `HardenProcess()`（18–91 行）：`SetSearchPathMode(SAFE_SEARCHMODE)`、`HeapEnableTerminationOnCorruption`、`ProcessStrictHandleCheckPolicy`、强制 ASLR、禁用扩展点 DLL、签名策略、`PreferSystem32Images`、关闭 timer 异常抑制。
  - 单实例：命名互斥量 `MUTEX_GUID`（103–109 行）；若已存在实例，则 `MainAppWindow::PostNewInstanceNotification()`（127 行）向已运行窗口发送注册消息；`mainappwindow.cpp` 367–377 行用 `Window::Find(TRAY_WINDOW, APP_NAME)` + `AllowSetForegroundWindow` + `post_message`。
  - 退出时 `TerminateProcess(GetCurrentProcess(), ret)`（149 行），注释解释 WinUI XAML DLL 退出时可能读取空指针导致崩溃数据，故暴力终止；这是 UWP/XAML 特有妥协，非通用最佳实践。
- **Application 组合根**：`TranslucentTB/application.cpp` 73–121 行
  - 成员：`ConfigManager`、`DynamicLoader`、`TaskbarAttributeWorker`、`StartupManager`、两个 `DynamicDependency`（VCLibs 14.0、WinUI 2.8）、`winrt::TranslucentTB::Xaml::App`、`WindowsXamlManager`、`MainAppWindow`、`Window`（WelcomePage）、`XamlThreadPool`、`DispatcherQueue`。
  - 构造函数即创建 `m_XamlApp`、`m_XamlManager`、`m_AppWindow`、`m_Xaml`，加载 WinUI/VCLibs 动态依赖；`MainAppWindow` 继承 `TrayContextMenu` + `MessageWindow`，托盘窗口 `WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP`（`mainappwindow.cpp` 322–325 行）。设置/颜色选择器等高开销 XAML 页面通过 `CreateXamlWindow<T>` / `XamlThreadPool` 按需创建；颜色预览、编辑配置等交互都只在大窗口存在时消耗资源。
- **主循环**：`Application::Run()`（138–171 行）
  - 核心是 `MsgWaitForMultipleObjectsEx(0, nullptr, INFINITE, QS_ALLINPUT, MWMO_ALERTABLE | MWMO_INPUTAVAILABLE)`；无消息时无限期阻塞，空闲 CPU 接近 0；仅有窗口消息时 `PeekMessage/TranslateMessage/DispatchMessage`，`WM_QUIT` 退出。没有轮询定时器。
- **工作线程**：`TaskbarAttributeWorker` 是 `MessageWindow`（`TTB_WORKERWINDOW`），所有 WinEvent 回调、任务栏属性刷新、Explorer 监控在同一消息线程（通过消息泵）；`TaskViewVisibilityMonitor` 在 Explorer 的 Hook DLL 内另起线程。

### 3.2 Explorer 集成方式（两个独立 DLL + 两种技术）

TranslucentTB 的 Explorer 集成比本项目需要的复杂得多，因为它要**直接修改 Explorer 任务栏的 XAML 视觉树/合成属性**，而 Genie 项目只需要拦截窗口生命周期。其实现：

1. **`ExplorerHooks.dll`**（`ExplorerHooks/`）：
   - 注入：`ExplorerHooks/api.cpp` 18–45 行。`OpenProcess(PROCESS_QUERY_INFORMATION|PROCESS_VM_READ)` 找到目标 PID，用 Microsoft Detours `DetourCopyPayloadToProcess` 写入 `EXPLORER_PAYLOAD` 标记，再 `SetWindowsHookEx(WH_CALLWNDPROC, CallWndProc, hmod, tid)` 触发 DLL 加载（`CallWndProc` 本身只是占位 `CallNextHookEx`）。
   - `ExplorerHooks/dllmain.cpp` 13–37 行：`DllMain` 中 `DetourFindPayloadEx(EXPLORER_PAYLOAD)` 确认注入来源后安装：
     - `SWCADetour::Install()`（`swcadetour.cpp` 38–67 行）：用 Detours 事务 hook `user32!SetWindowCompositionAttribute`；Hook 对 `WCA_ACCENT_POLICY` 的调用通过注册消息 `SendMessageTimeout` 转发给主进程 `TTB_WORKERWINDOW`（`SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT`，超时 **100ms**，`swcadetour.cpp` 20–36 行）；主进程无响应或返回失败则调用原函数。这是“避免 Explorer 因主进程卡死而冻结”的典型防御。
     - `TaskViewVisibilityMonitor::Install()`（`taskviewvisibilitymonitor.cpp`）：在 Explorer 中创建后台线程，`CoCreateInstance(CLSID_ImmersiveShell)` + `QueryService(SID_MultitaskingViewVisibilityService)` 注册 COM sink，通过注册消息回复 Task View 可见性；卸载时 `PostThreadMessage(WM_QUIT)` + `WaitForSingleObject`，超时则 `TerminateThread`（注意：`TerminateThread` 本身危险，仅用于进程即将卸载 DLL 的极端场景）。
   - 仅用于 **Classic / Mixed 任务栏**（`TaskbarAttributeWorker::InsertTaskbar` 1118–1128 行，`m_TaskbarType != TaskbarType::XAML` 时注入 `InjectExplorerHook`）。
2. **`ExplorerTAP.dll`**（`ExplorerTAP/`）：
   - 针对 Windows 11 22621+ 的 XAML 任务栏；利用 XAML Diagnostics（`Windows.UI.Xaml.dll!InitializeXamlDiagnosticsEx`）把 TAP DLL 注入 Explorer 的 XAML 进程，并创建 COM 服务 `TaskbarAppearanceService`。
   - 注入流程（`ExplorerTAP/api.cpp` 18–96 行）：`TaskbarAppearanceService::InstallProxyStub()` → Detours payload 标记 → `SetWindowsHookEx(WH_CALLWNDPROC)` 触发加载 → `SendNotifyMessage(window, WM_NULL)` 不等待 Explorer UI 线程 → 等待命名事件 `TAP_READY_EVENT`（Release 超时 35s）→ `GetActiveObject(CLSID_TaskbarAppearanceService)` 查询服务并校验 `TAP_API_VERSION`。
   - `ExplorerTAP/dllmain.cpp` 13–37 行：`DllMain` 发现 payload 后 `CreateThread(TAPSite::Install)`；`tapsite.cpp` 19–69 行加载 `Windows.UI.Xaml.dll`，循环调用 `InitializeXamlDiagnosticsEx`（最多 60 次 × 500ms），设置 `TAPSite` COM site 创建 `VisualTreeWatcher` 监听任务栏 XAML 元素变化（背景/边框）。
   - `TaskbarAppearanceService`（`taskbarappearanceservice.cpp`）：`RegisterActiveObject`（20–26 行）注册 COM 活动对象；`RestoreAllTaskbarsToDefaultWhenProcessDies(pid)`（161–190 行）`OpenProcess(SYNCHRONIZE)` + `RegisterWaitForSingleObject` 监控主进程死亡，主进程死掉后由 Explorer 端自动恢复任务栏默认外观（319–331 行）；`KillExplorerWhenPackageUninstalls`（192–219 行、333–349 行）监控包卸载/更新并 `TerminateProcess` 自身（Explorer），迫使卸载 DLL；`SetWindowSubclass` 子类化任务栏窗口，在 `WM_PAINT` 填黑底（399–434 行）。
   - 按任务栏类型分派：`TaskbarAttributeWorker::GetTaskbarType`（1177–1232 行）检查 Explorer 是否加载 `Taskbar.dll`，统计子窗口 `Windows.UI.Composition.DesktopWindowContentBridge` 且标题为 `DesktopWindowXamlSource` 的数量：2 = `Mixed`（Win11 22000/早期 22621），1 = `XAML`（22621+），0 = `Classic`（Win10）。`TaskbarType::XAML` 走 TAP，其余走 SWCA Hook。
3. **DLL 复制**：`TranslucentTB/loadabledll.cpp` 11–85 行。因为打包版位于 `WindowsApps`，Explorer 无法直接从该路径加载 DLL，所以复制到包 `TempState` 或 `%TEMP%\TranslucentTB` 后再 `LoadLibraryEx(..., LOAD_LIBRARY_SEARCH_SYSTEM32)`；复制遇共享冲突会提示重启并退出。**风险**：复制到可写临时目录再加载/注入，容易触发 EDR/杀毒，且存在 DLL 劫持面（虽然用了安全搜索路径）。

### 3.3 开机自启动机制

- 打包/MSIX 版：`StartupManager`（`managers/startupmanager.cpp` 9–46 行）使用 WinRT `Windows.ApplicationModel.StartupTask::GetAsync(L"TranslucentTB")` 获取任务，`RequestEnableAsync()` 启用；状态 `DisabledByUser` 时打开 `ms-settings:startupapps`；`application.cpp` 112–115 行仅在 `storageFolder.has_value()`（有包身份）时 `AcquireTask()`。需要应用打包身份和清单声明。
- 便携版：README“Add to Startup”说明通过“在 `%AppData%\Microsoft\Windows\Start Menu\Programs\Startup` 创建快捷方式”启动。
- 特点：无 Windows 服务、无计划任务；完全用户态（manifest `asInvoker uiAccess=false`，`TranslucentTB.manifest` 20–26 行），`PerMonitorV2` DPI 感知（31 行）。
- 对本项目：独立 Win32 Rust 程序不需要 MSIX，可用 **HKCU Run 注册表键**（官方文档：`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`，登录时运行，命令长度 ≤260）或任务计划程序“登录时”触发；无需管理员。注意自动启动时 Explorer/任务栏可能尚未就绪，需要等待 `Shell_TrayWnd` 或 `TaskbarCreated`。

### 3.4 事件驱动方式与空闲资源策略

- **WinEvent 监听**（`taskbarattributeworker.cpp` 1251–1257 行，均在 `WINEVENT_OUTOFCONTEXT` 下创建，`CreateHook` 1001–1010 行）：
  - `EVENT_SYSTEM_PEEKSTART/END`
  - `EVENT_OBJECT_CLOAKED/UNCLOAKED`
  - `EVENT_SYSTEM_MINIMIZESTART/MINIMIZEEND`
  - `EVENT_OBJECT_SHOW/HIDE`
  - `EVENT_OBJECT_CREATE/DESTROY`
  - `EVENT_SYSTEM_FOREGROUND`
  - `EVENT_OBJECT_REORDER`
  - `EVENT_OBJECT_LOCATIONCHANGE` / `NAMECHANGE` / `PARENTCHANGE`
- **其他事件源**：
  - `RegisterWindowMessage(WM_TASKBARCREATED)`（1262 行）等注册消息；
  - `RegisterPowerSettingNotification(GUID_POWER_SAVING_STATUS / GUID_ENERGY_SAVER_STATUS)`（1285–1296 行）；
  - `IAppVisibility` COM 事件（`CreateAppVisibility`，841 行起）、Task View / Search / Start 内部 COM 接口；
  - `Window::RegisterMessage` 用于跨进程通知。
- **合并刷新**：`AttributeRefresher` RAII（21–61 行）在一次事件处理内收集需要刷新的监视器集合，析构时统一 `RefreshAttribute`，避免重复刷新；`member_thunk` 生成可执行 thunk 直接把 WinEvent 回调绑定到成员函数，避免 std::function 堆分配。
- **空闲资源**：
  - 主循环无限阻塞（无轮询）；WinEvent 为 out-of-context，无需在 Explorer 中为状态监听额外常驻线程（但仍有 TAP/Hook DLL 注入 Explorer）。
  - 未发现显式 `EmptyWorkingSet` / `SetProcessWorkingSetSize` 裁剪工作集的代码；依靠事件驱动、按需 XAML 窗口、RAII 释放与动态库卸载；提供“Compact thunk heap”手动操作（`mainappwindow.cpp` 243–246 行）。
  - README 声称“uses a few MB of RAM and almost no CPU”，但本阶段未运行验证；其常驻 XAML/WinUI 运行时可能带来额外基数，且它本身是打包 UWP 结构。

### 3.5 进程间通信方式

- **注册窗口消息 + 查找窗口**：`Window::RegisterMessage` / `RegisterWindowMessage`，`Window::Find(class, title)` 找到目标 HWND 后 `post_message` / `send_message`；例如 `SendMessageTimeout(worker, s_RequestAttribute, 0, hWnd, SMTO_ABORTIFHUNG|SMTO_BLOCK|SMTO_ERRORONEXIT, 100, &result)`（`swcadetour.cpp` 20–36 行）；`WM_TTBHOOKREQUESTREFRESH`、`WM_TTBHOOKTASKVIEWVISIBILITYCHANGE` 等。
- **COM 活动对象 + 自定义 Proxy/Stub**：`ExplorerTAP` 的 `TaskbarAppearanceService` 通过 `CoRegisterClassObject(PROXY_CLSID_IS, ...)`、`CoRegisterPSClsid`、`RegisterActiveObject` 暴露跨进程 COM 接口；主进程 `GetActiveObject` 获取并调用（`ExplorerTAP/api.cpp` 74–95 行，`taskbarappearanceservice.cpp` 20–26、298–309 行）。
- **安全性**：所有调用都带超时（100ms）或 `SMTO_ABORTIFHUNG`，避免 Explorer 被主进程卡死拖住；COM 服务提供进程死亡回调恢复默认外观。没有命名管道/共享内存。

### 3.6 Explorer 崩溃或重启后的恢复机制

- 任务栏重建：收到 `WM_TASKBARCREATED` 或 `EVENT_OBJECT_CREATE` 检测到 `Shell_TrayWnd`/`Shell_SecondaryTrayWnd` 创建时调用 `ResetState()`（`taskbarattributeworker.cpp` 99–110 行、332 行起消息处理、1429–1614 行）。
- `ResetState` 关键步骤：
  1. 清空状态、`m_Taskbars`、`m_TaskbarService` 等；
  2. **保留旧 hooks 直到新 hooks 装好**：`auto oldHooks = std::move(m_Hooks); m_Hooks.clear();`，末尾再 `oldHooks.clear()`（1458–1460、1535–1536 行），注释“Keep old hooks alive while we rehook to avoid DLL unload”；
  3. 枚举 `Shell_TrayWnd`，校验属于 `explorer.exe`，比较 PID：若 PID 变化且距 `m_LastExplorerRestart` < 30 秒，则弹出 `IDS_EXPLORER_RESTARTED_TOO_MUCH` 并 `ExitProcess(1)`（1467–1480 行）——防 Explorer 崩溃循环；
  4. 检测任务栏类型；XAML 路径重新 `InjectExplorerTAP` 并注册进程死亡清理（1505 行）；非 XAML 路径 `InsertTaskbar` 内重新注入 `ExplorerHooks`；
  5. 枚举所有次级任务栏（1530–1533 行），重新枚举所有窗口并 `RefreshAllAttributes()`。
- **主进程死亡保护**：Explorer 端 `TaskbarAppearanceService::RestoreAllTaskbarsToDefaultWhenProcessDies` 用 `RegisterWaitForSingleObject` 监视主进程句柄，主进程异常退出时自动把任务栏恢复默认外观，避免 Explorer 留在被修改状态。
- **DLL 卸载**：`ExplorerTAP`/`ExplorerHooks` 本身没有显式卸载流程；Explorer 重启导致进程退出时自然卸载；包卸载/更新时 TAP 主动终止 Explorer 迫使卸载。

### 3.7 值得借鉴 vs 不适合本项目

| 机制 | 是否值得借鉴 | 说明 |
|---|---|---|
| 无限阻塞消息循环 + out-of-context WinEvent 监听 | **是** | 与本项目“空闲 CPU≈0”目标一致；用于跟踪前台/创建销毁/最小化状态、任务栏重建 |
| `TaskbarCreated` + PID 变化检测 + 重注入 | **是** | Explorer 重启恢复的成熟模式；加 30s 崩溃循环保护 |
| 保留旧 hook 直到新 hook 就绪 | **是** | 避免重注入期间的 DLL 卸载竞态；但本项目应进一步规定目标存活期不主动卸载 DLL |
| 跨进程调用使用 `SendMessageTimeout` + 超时/ABORTIFHUNG | **是** | 防止 Explorer 被后台进程拖死；Hook DLL 内必须遵守 |
| 单实例互斥量 + 注册消息 | **是** | 简单可靠；新实例通知已有实例 |
| 后台进程死亡时 Explorer 自动恢复视觉状态 | **是（思想）** | Genie 的 Hook 也必须有“daemon 死亡/超时 → 取消 cloak、恢复 transitions、回退原生动画”的看门狗 |
| 按需创建设置/颜色 UI，避免常驻大 UI | **是** | 对应 Tauri 设置界面只按需启动、退出即释放 WebView2 |
| UWP `StartupTask` | **否（本项目不打包）** | 需要 MSIX 包身份；独立桌面程序用 HKCU Run/任务计划即可 |
| WinUI 2.8 / XAML 常驻 + 动态依赖 | **否** | 对 5–15MB 空闲预算不利；本项目设置界面用独立按需进程（Tauri 2） |
| `ExplorerTAP` + `InitializeXamlDiagnosticsEx` + XAML 视觉树修改 | **否** | 仅为了修改任务栏外观；Genie 只需拦截窗口/任务栏操作，无需修改 XAML 树；且私有/诊断机制脆弱、C++ 重、需注入 Explorer 长期驻留 |
| `SWCADetour` 修改 `SetWindowCompositionAttribute` | **否** | 任务栏外观专用；本项目的 Hook 范围要小得多（窗口显示/最小化 API） |
| 复制 DLL 到 `%TEMP%` 供 Explorer 加载 | **谨慎** | 受 WindowsApps 读取限制才这么做；本项目安装目录可读则无需复制；若必须复制，需防 DLL 劫持/杀毒误报 |
| `TerminateProcess` 自身/Explorer 强行卸载 | **否** | 过于暴力，不能作为常规机制 |
| 通过注册消息 + COM 活动对象 IPC | **部分** | 注册消息可做轻量通知；更推荐命名管道/共享内存做版本化协议，避免 COM 代理/注册复杂度 |

---

## 4. Windows 原生窗口机制研究（官方文档依据）

### 4.1 关键 API 速览

#### 4.1.1 `SetWinEventHook`

- 官方文档：[SetWinEventHook function (winuser.h)](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwineventhook)
- 已验证要点：
  - `WINEVENT_OUTOFCONTEXT`：回调**不映射**到生成事件的进程地址空间，系统必须**排队事件**；文档原文 “Although this method is asynchronous, events are guaranteed to be in sequential order.” 回调在调用 `SetWinEventHook` 的同一线程投递（该线程必须有消息循环）。
  - `WINEVENT_INCONTEXT`：包含回调的 DLL 被映射到生成事件的进程；事件发生时同步通知。但需要 DLL；对控制台窗口、32/64 位不一致等情况即使指定 INCONTEXT 也会退化为 out-of-context；对 Windows Store app / WinRT broker 进程，除非 UIAccess 应用安装，否则不加载 hook DLL。
  - `EVENT_SYSTEM_MINIMIZESTART`（`0x0016`）/ `EVENT_SYSTEM_MINIMIZEEND`（`0x0017`）——头文件定义；`MINIMIZESTART` 语义为窗口即将最小化。
  - 回调可能重入；需防重入/乱序。
- 结论：适合做**状态监听**（TranslucentTB 用法），不适合作为“阻止原生动画/抢占时序”的同步门控（out-of-context 已排队，无法 prevent）。

#### 4.1.2 `SetWindowsHookEx` / `WH_CBT` / CBT Hook

- 官方文档：[SetWindowsHookExA (winuser.h)](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowshookexa)、[Hooks Overview](https://learn.microsoft.com/en-us/windows/win32/winmsg/about-hooks)、[CBTProc](https://learn.microsoft.com/en-us/windows/win32/winmsg/cbtproc)
- 已验证要点：
  - 全局 Hook（`dwThreadId == 0` 或跨进程线程）的 `lpfn` **必须位于 DLL 中**；Hook 运行在目标进程上下文，必须匹配目标“bitness”：32 位 DLL 不能注入 64 位进程，反之亦然，且需分别命名/构建。
  - `WH_CBT`：系统在**激活、创建、销毁、最小化、最大化、移动、调整大小**窗口之前，或在完成系统命令之前调用；返回值决定允许或阻止。
  - `CBTProc`：`HCBT_MINMAX` 表示“窗口即将最小化或最大化”；返回值 **0 允许，1 阻止**（`HCBT_ACTIVATE/CREATEWND/DESTROYWND/MINMAX/MOVESIZE/SETFOCUS/SYSCOMMAND` 均为 0/1）。
  - 官方 `Hooks Overview` 警告：Hook 增加系统每条消息处理开销，应仅在必要时安装并尽快移除；全局 Hook 仅建议调试目的避免使用。
  - UIPI（见 4.1.7）限制：低完整性进程不能向高完整性进程安装 Hook/注入 DLL。
- 结论：`WH_CBT` 是纯 Win32 中唯一“同步前置、可阻止最小化”的通用 Hook 机制，但代价是全局 Hook DLL（所有 GUI 进程）+ 同位数 + 完整性问题；对普通页面/自定义标题栏路径不一定覆盖（需测试 `HCBT_MINMAX` 是否捕获 `ShowWindowAsync`/DirectComposition 窗口操作）。

#### 4.1.3 `ShowWindow` / `ShowWindowAsync`

- 官方文档：[ShowWindow](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-showwindow)、[ShowWindowAsync](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-showwindowasync)
- 已验证要点：
  - `SW_MINIMIZE` = 6（最小化并激活 Z 序下一个顶层窗口）、`SW_SHOWMINNOACTIVE` = 7（显示为最小化但不激活）、`SW_SHOWMINIMIZED` = 2、`SW_RESTORE` = 9（激活并恢复最小化/最大化/排列窗口）、`SW_SHOWNORMAL` = 1。
  - `ShowWindowAsync`：**向目标窗口消息队列投递一个 show-window 事件**，不等待目标线程处理；用于避免调用方等待无响应应用的 show-window 处理。因此 Hook `ShowWindowAsync` 只能在**调用方进程**（可能是 Explorer）看到调用，目标进程内部随后处理消息时是否经过 `ShowWindow` 导出函数并不保证，需要 Hook 调用方 + 目标 `DefWindowProcW`/WndProc 路径。
  - `ShowWindow` 官方 Remarks 提到可用 `AnimateWindow` 做特殊效果（但它是另一套动画，需要窗口配合，不能替代 Genie）。

#### 4.1.4 `SetForegroundWindow`

- 官方文档：[SetForegroundWindow](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setforegroundwindow)
- 已验证要点：
  - 系统严格限制哪个进程可以调用 `SetForegroundWindow`：调用进程须是桌面应用、前台进程未 `LockSetForegroundWindow`、无活动菜单，且满足前台锁超时/由前台进程启动/无前台窗口/最近输入等条件之一；否则只会闪烁任务栏按钮。
  - 前台进程可用 `AllowSetForegroundWindow` 授权另一个进程；`LockSetForegroundWindow` 可禁用。
- 对本项目：不要依赖后台 daemon 随意 `SetForegroundWindow` 抢焦点；自动隐藏任务栏“临时唤出”的做法（mod 在 `DefWindowProcW_Hook` 中 `SetForegroundWindow(hTray)`，3121 行后）并不可靠且可能改变焦点，需要专门验证或跳过自动隐藏任务栏的动画。

#### 4.1.5 DWM API

- 官方文档：
  - [DWMWINDOWATTRIBUTE enumeration](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwmwindowattribute)
  - [DwmSetWindowAttribute](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/nf-dwmapi-dwmsetwindowattribute)
  - [DwmFlush](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/nf-dwmapi-dwmflush)
  - [DwmGetCompositionTimingInfo](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/nf-dwmapi-dwmgetcompositiontiminginfo)
  - [DwmRegisterThumbnail](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/nf-dwmapi-dwmregisterthumbnail)
  - [DWM Thumbnail Overview](https://learn.microsoft.com/en-us/windows/win32/dwm/thumbnail-ovw)
- 已验证要点：
  - `DWMWA_TRANSITIONS_FORCEDISABLED`（值 3）：**Use with `DwmSetWindowAttribute`**；`pvAttribute` 为 `BOOL`，`TRUE` 禁用 DWM transitions，`FALSE` 启用。这是避免系统原生最小化/恢复动画与自定义动画冲突的官方开关。
  - `DWMWA_EXTENDED_FRAME_BOUNDS`（值 9）：**Use with `DwmGetWindowAttribute`**；获取屏幕坐标扩展边框矩形（实际可见窗口边界，不含不可见调整边框/阴影）；mod 用它对齐快照与动画。
  - `DWMWA_CLOAK`（值 13）：**Use with `DwmSetWindowAttribute`**；原文：“Cloaks the window such that it is not visible to the user. The window is still composed by DWM.” 用于 `DwmSetWindowAttribute` 可 cloak 窗口（官方还说明与 DirectComposition 动画 bitmap 的用法）；Windows 7 及更早不支持。
  - `DWMWA_CLOAKED`（值 14）：**Use with `DwmGetWindowAttribute`**；返回 cloaked 原因：`DWM_CLOAKED_APP (0x1)`、`DWM_CLOAKED_SHELL (0x2)`、`DWM_CLOAKED_INHERITED (0x4)`。恢复时若窗口已被应用自身 cloak（`DWM_CLOAKED_APP`），不能贸然取消 cloak，否则会提前暴露应用窗口。
  - `DwmFlush`：阻塞调用线程直到下一次 Present、所有排队 DirectX 更新已呈现；文档明确 “does not flush the entire session rendering batch”。用于首帧同步；每帧调用会串行化渲染+呈现（mod 注释说明移除每帧 DwmFlush 以避免帧率减半）。
  - `DwmGetCompositionTimingInfo`：Windows 8.1+ 第一个 `hwnd` 参数必须为 `NULL`，否则 `E_INVALIDARG`；返回 `DWM_TIMING_INFO` 含 `rateRefresh`（刷新率分子/分母）。
  - DWM Thumbnail：`DwmRegisterThumbnail(hwndDestination, hwndSource, &thumb)`；文档要求**目的窗口必须是桌面窗口或由调用进程拥有**，源/目的都必须是顶层窗口；只提供二维目标矩形/可见性/不透明度等属性（`DWM_THUMBNAIL_PROPERTIES`），是实时缩略图连接，不支持任意网格扭曲；源最小化/cloaked 时实时更新行为受 DWM 影响。因此不能作为 Genie 渲染核心（最多用于无扭曲的简单缩放/实时预览）。
  - `DwmSetWindowAttribute` 文档：`DWMWA_NCRENDERING_ENABLED` 不能用于 set（用 `DWMWA_NCRENDERING_POLICY`）；DWM 关闭时返回 `DWM_E_COMPOSITIONDISABLED`（Win7 及更早）；未列出同进程限制。

#### 4.1.6 截图：`PrintWindow`、`Windows Graphics Capture`

- **`PrintWindow`**（[官方文档](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-printwindow)）
  - 已验证：文档 Parameters 只列 `PW_CLIENTONLY`；`PW_RENDERFULLCONTENT`（2）存在于 SDK 头（`winuser.h`），但**不在该页文档表格中**。
  - 关键警告（原文）：“This is a blocking or synchronous function and might not return immediately… Calling this function from a thread that manages interaction with the user interface could make the application appear to be unresponsive. The application that owns the window referenced by hWnd processes the PrintWindow call and renders the image in the device context… receives a WM_PRINT message or WM_PRINTCLIENT.”
  - 含义：`PrintWindow` 需要目标窗口线程处理 `WM_PRINT`。若 Hook 阻塞目标 UI 线程后由另一个进程调用 `PrintWindow`，会互相等待甚至卡死（重要架构约束，见架构提案）；由 Hook 线程自身调用自己的窗口则通常可同步完成；对挂起/无响应目标会阻塞调用线程。
- **Windows Graphics Capture (WGC)**
  - 官方文档：[GraphicsCaptureSession Class](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession)、[Screen capture (Windows)](https://learn.microsoft.com/en-us/windows/uwp/audio-video-camera/screen-capture)、[IsBorderRequired](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.isborderrequired)、[IsBorderRequiredSupported](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.isborderrequiredsupported)、[IGraphicsCaptureItemInterop](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.graphics.capture.igraphicscaptureiteminterop)（Windows App SDK；旧 WinRT 通过 `IGraphicsCaptureItemInterop::CreateForWindow` 互操作接口）。
  - 已验证：Windows 10 1803（10.0.17134）引入；`GraphicsCaptureSession.IsSupported()` 检查设备支持；API `GraphicsCaptureItem`、`Direct3D11CaptureFramePool`、`CreateCaptureSession`、`StartCapture`；`IsCursorCaptureEnabled` 控制是否捕获光标；`IsBorderRequired`（设置 false 仅 Windows 11 及以上支持，需检查 `IsBorderRequiredSupported`）；默认系统在捕获目标周围绘制**黄色通知边框**（官方页：“a yellow border is drawn by the system around the actively captured item”）。
  - 未经官方文档明确验证（列为待实验假设）：对**最小化/被 DWM cloak 的窗口**是否还能产出新帧；不同 Windows 11 build 的边框移除策略/系统设置；创建 `GraphicsCaptureItem` 是否需要用户选择器（Win32 可通过 `IGraphicsCaptureItemInterop::CreateForWindow` 编程创建，但需在 P1 验证 API 可用性与 UIPI/权限限制）。
  - 结论：WGC 是**硬件加速截图/实时纹理**候选后端（适合 DirectComposition/WebView2/部分 `PrintWindow` 黑图场景），但默认黄框、启动延迟、最小化/cloaked 帧行为是硬风险，P1 必须实测。

#### 4.1.7 渲染：Direct2D / DirectComposition / D3D11

- **Direct2D**（[官方概览](https://learn.microsoft.com/en-us/windows/win32/direct2d/direct2d-portal)）：硬件加速、立即模式 2D 图形 API，可与 GDI/GDI+/D3D 互操作。`ID2D1DCRenderTarget` 是绑定 GDI DC 的渲染目标（`D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE`），mod 用于输出到 32 位 DIB 再 `UpdateLayeredWindow`；该路径不直接使用 D3D11 SwapChain，性能/硬件加速程度需实测。`ID2D1DeviceContext` 可基于 `ID2D1Device`（D3D11）渲染到 GPU 纹理，是高性能路径。
- **DirectComposition**（[官方概览](https://learn.microsoft.com/en-us/windows/win32/directcomp/directcomposition-portal)）：Windows 8+，高性能位图合成，支持变换/效果/动画，独立于 UI 线程；可接受 DirectX 位图或 HWND 位图内容。官方提示 Win10 应用推荐 `Windows.UI.Composition`（Visual layer）；Win32 可直接用 `IDCompositionDevice`/`IDCompositionVisual`/`IDCompositionTarget`（HWND target，窗口常加 `WS_EX_NOREDIRECTIONBITMAP`）+ D3D11/DXGI SwapChain（预乘 alpha）或 D2D 绘制到纹理。
- **D3D11 / DXGI**（[Direct3D 11 graphics](https://learn.microsoft.com/en-us/windows/win32/direct3d11/atoc-dx-11-3)）：底层 GPU 设备与交换链；配合 DirectComposition 或 `Windows.UI.Composition` 实现硬件加速透明覆盖层；需处理设备丢失、混合显卡、WARP 回退、RDP/VM。
- **`UpdateLayeredWindow` + `WS_EX_LAYERED`**（[UpdateLayeredWindow](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-updatelayeredwindow)、[Layered Windows](https://learn.microsoft.com/en-us/windows/win32/winmsg/window-features)）：
  - 官方说明：`WS_EX_LAYERED` 创建分层窗口；`UpdateLayeredWindow` 适合应用直接提供形状和内容（逐像素 alpha 用 `ULW_ALPHA`）；用于动画窗口位置/大小时更高效，因为不需要系统维护重定向表面；但每帧需要完整的 DIB/DC 源。
  - 注意：mod 注释指出 Windows 会在 flip-model swapchain / DirectComposition 窗口上剥离 `WS_EX_LAYERED`（winit/tao 也可能重写 `GWL_EXSTYLE`），所以“用 layered window 隐藏真实窗口”在部分应用上会失败；幽灵窗口是普通 STATIC popup，不受此影响。

#### 4.1.8 其他相关官方机制

- **`TaskbarCreated`**（[Taskbar - Win32 apps](https://learn.microsoft.com/en-us/windows/win32/shell/taskbar)）：任务栏创建时广播 `RegisterWindowMessage("TaskbarCreated")`；官方示例说明收到该消息应假定任务栏图标已移除并重新添加；文档还提到 Windows 10 上主显示器 DPI 改变时也会广播该消息。用于 Explorer 重启/DPI 变化后的重新定位与重新注入。
- **DPI 感知**（[High DPI Desktop Application Development](https://learn.microsoft.com/en-us/windows/win32/hidpi/high-dpi-desktop-application-development-on-windows)）：推荐 `PerMonitorV2`（Windows 10 1703+）；应用收到 `WM_DPICHANGED` 并自行调整；使用 `GetDpiForWindow` / `GetDpiForMonitor`、`GetSystemMetricsForDpi`、`AdjustWindowRectExForDpi`、`SystemParametersInfoForDpi` 等 DPI-aware 变体；混合 DPI 场景下 Windows 不会位图拉伸 PMv2 窗口；不 DPI 感知会被虚拟化缩放导致坐标/清晰度问题。
- **UIPI**（[User Interface Privilege Isolation](https://learn.microsoft.com/en-us/windows/win32/winmsg/user-interface-privilege-isolation)）：低完整性进程不能向高完整性进程发送窗口消息或安装 Hook/注入；`ChangeWindowMessageFilter(Ex)` 只能放行特定消息，不能绕过 Hook 注入的完整性限制。Microsoft 文档说明 UIPI 不是安全边界但属于强制隔离机制，不应尝试绕过。
- **开机启动**（[Run and RunOnce Registry Keys](https://learn.microsoft.com/en-us/windows/win32/setupapi/run-and-runonce-registry-keys)、[StartupTask](https://learn.microsoft.com/en-us/uwp/api/windows.applicationmodel.startuptask)）：`HKCU\...\Run` 登录时运行用户级程序，命令 ≤260 字符；`StartupTask` 需包身份。用户态后台程序不应做成 Windows 服务（Session 0 隔离，无法直接操作交互桌面/窗口）。

### 4.2 七个关键问题的明确回答

#### Q1：普通窗口最小化前，能否可靠拦截？

**结论：不能仅靠外部监听/无注入方式可靠拦截；对同完整性级别的标准 Win32 窗口，使用注入 Hook DLL + 同步 Hook/WH_CBT 可以“尽力而为”地在最小化动作前拦截；无法保证所有窗口与权限级别。**（依据：官方文档 + 源码 + 合理推断）

- `SetWinEventHook` 的 out-of-context 实现是异步排队、不能阻止事件；不能作为前置拦截。
- 可用的同步前置机制：
  1. **目标进程内 API Hook**（mod 方式）：Hook `ShowWindow`、`ShowWindowAsync`、`SetWindowPlacement`、`SetWindowPos`、`CloseWindow`、`DefWindowProcW`；在原始调用之前执行禁用 transitions/截图/通知 daemon，并可延迟/阻止原调用（需小心阻塞）。覆盖 Explorer 发起 + 应用自身发起路径。
  2. **全局 `WH_CBT` Hook**：`HCBT_MINMAX` 在最小化/最大化前同步调用，返回 1 可阻止；需要 DLL 注入所有 GUI 进程、同位数、受 UIPI 限制；官方警告全局 Hook 影响系统性能。
- 不能保证的情况：高完整性（管理员）进程（UIPI 阻止中完整性注入）、受保护进程/安全桌面、反作弊游戏、部分 UWP/WinUI/DirectComposition 自定义显示路径、Windows 更新改变内部实现、禁止注入的环境（EDR/AppContainer）。这些必须显式回退系统原生动画。
- 若只 Hook Explorer（不注入目标应用）：可拦截任务栏点击触发的恢复/最小化请求（Explorer 进程内的 `ShowWindowAsync`/`SetWindowPlacement`/`DefWindowProcW`），但**无法拦截应用标题栏/自定义标题栏自己调用的 `ShowWindow`/`DefWindowProcW`**；除非再对前台/目标应用定向注入。

#### Q2：普通 WinEvent 监听是否太晚？

**结论：是。对于“阻止原生动画、最小化前截图、恢复前 cloak”，out-of-context WinEvent 太晚；只适合非时序关键的状态跟踪。**（依据：官方文档）

- 官方文档明确 `WINEVENT_OUTOFCONTEXT` 回调不注入源进程，系统必须 queue events；虽然顺序保证，但异步。`EVENT_SYSTEM_MINIMIZESTART` 的定义是 “window is about to be minimized”，但通知到达时动作可能已发生/已排队；无法 prevent。
- `WINEVENT_INCONTEXT` 可同步（事件发生时调用），但需要 DLL 注入源进程；官方说明控制台窗口、位数不一致、Windows Store app / WinRT broker 等情况仍会退化为 out-of-context（UWP 只有 UIAccess 才能注入 hook DLL）。
- 因此本项目应用 WinEvent 做：
  - 跟踪前台窗口、窗口创建/销毁、cloak/uncloak、显示/隐藏、最小化/恢复后的状态校正；
  - 监听 `TaskbarCreated` 等系统广播；
  - 不作为 `ShowWindow` 前置门控。前置门控必须在 Hook DLL 中同步完成。

#### Q3：如何避免系统原生最小化动画与自定义动画冲突？

**结论：在目标窗口状态改变前设置 `DWMWA_TRANSITIONS_FORCEDISABLED = TRUE`，动画结束/回退后恢复 `FALSE`；同时用“先呈现幽灵首帧再放行最小化 / 先 cloak 再恢复”的时序压制原生过渡。**（依据：官方文档 + 源码 + 合理推断）

- 官方 `DWMWINDOWATTRIBUTE` 文档：`DWMWA_TRANSITIONS_FORCEDISABLED` 用于 `DwmSetWindowAttribute`，`BOOL TRUE` 禁用 DWM transitions，`FALSE` 启用。应在调用原始最小化/恢复之前设置（Hook 中），并确保任何失败路径都恢复。
- 最小化：设置 transitions=TRUE 禁用 → 捕获快照、启动幽灵窗口 → （最优）等待首帧 `UpdateLayeredWindow`/Present + `DwmFlush` 后再放行真实最小化；若超时则立即放行并接受可能的短暂空隙（应用原生动画已禁，不会同时出现两套动画）。
- 恢复：设置 transitions=TRUE 禁用 → 对目标窗口 `DWMWA_CLOAK=TRUE` → 调用原始恢复（窗口在 cloaked 状态完成状态切换）→ 幽灵窗口播放反向 Genie → 结束时先取消 cloak（此时幽灵仍覆盖）再销毁幽灵 → 恢复 transitions=FALSE。
- 不要全局调用 `SystemParametersInfo(SPI_SETANIMATION, ...)` 关闭系统动画：会改用户全局设置、影响所有应用、不尊重单应用需求；且没有文档保证对所有 DWM 过渡生效。应尊重用户已关闭系统动画/减少动效（`SPI_GETCLIENTAREAANIMATION`）的偏好（合理推断/产品要求）。
- 若在纯 out-of-context WinEvent 回调中才设置 transitions，原生动画可能已开始/结束，无法可靠避免竞争；这是“需要 Hook DLL”的关键原因。

#### Q4：是否需要独立 Hook DLL？

**结论：要实现“最小化前拦截 + 恢复无闪烁”，需要至少一个极小的独立 Hook DLL；但不推荐 Windhawk 式全进程注入，推荐仅注入 Explorer + 目标/前台 GUI 进程。**（源码 + 官方文档 + 合理推断）

- 为什么需要 DLL：
  - 全局 `SetWindowsHookEx(WH_CBT)` / 全局 `WH_CALLWNDPROC` 等要求 Hook 过程在 DLL 中；
  - 内联 Hook `user32!ShowWindow` 等需要把代码映射到目标进程地址空间；
  - Explorer 的任务栏点击恢复/最小化发生在 Explorer 进程，应用标题栏最小化发生在应用进程，必须覆盖两处或做代理。
- 可否不要 DLL：
  - 可以做一个“仅监控/事后动画”的降级模式（WinEvent 到达时窗口已最小化/恢复，使用预先缓存快照或 WGC，先让系统动画完成或全局禁用原生 transition；但无法防止恢复时窗口瞬间出现闪帧，且无法拦截应用内最小化前的快照）。这达不到“macOS Genie 级平滑”的产品目标。
- 范围建议：
  - 方案 A（推荐 P1）：常驻注入 Explorer（处理任务栏点击），并对前台/目标顶层应用按需注入（处理标题栏/快捷键/自定义标题栏）。这样避免全进程注入的内存/AV/反作弊风险；代价是前台切换时注入时机与外部进程覆盖需测试。
  - 方案 B（参考 windhawk）：全局 `WH_CBT` 或全进程内联 Hook，覆盖最好但风险/资源最大，不作为默认。
  - 方案 C（无注入降级）：仅任务栏路径/事后动画，质量降级。

#### Q5：Rust 能否实现 Hook DLL？

**结论：能，且不需要 C++ 桥接；但需要严格遵守 Win32 ABI、Loader Lock、panic/异常、32/64 位、卸载安全与签名/AV 约束。**（合理推断 + Rust 工程约束）

- 实现方式：
  - `[lib] crate-type = ["cdylib"]`；导出 `DllMain`（`#[no_mangle] pub extern "system" fn DllMain(hinst, reason, reserved) -> BOOL`）或只导出初始化函数；`DllMain` 中仅做最小初始化（记录 HINSTANCE、`DisableThreadLibraryCalls`、创建线程或等待 `DLL_PROCESS_ATTACH` 后再安装 Hook），**不在 loader lock 内**执行分配、加载 DLL、COM、`PrintWindow`、日志文件 IO。
  - 使用 `windows-sys` 直接 FFI；Hook 库可用 MinHook（`cc` crate 编译其 C 源码，或社区绑定）、`retour`/`detour` 等纯 Rust inline hook；MinHook 需要 `MH_Initialize`、`MH_CreateHook`、`MH_EnableHook`（注意多线程冻结/恢复）。
  - `panic = "abort"`；所有 FFI 边界 `catch_unwind` 不可用时确保不 panic（或 abort，至少不把 unwind 传播进 C 调用方）；`extern "system"` 调用约定；`BOOL`/`HRESULT`/`HWND` 等类型精确匹配 `windows-sys` 定义。
  - 32 位 WoW64 应用需要 x86 DLL；64 位用 x64；如果支持 ARM64 需另编；32/64 DLL 文件名/路径必须不同（参考 `SetWindowsHookEx` 文档）。
  - Hook 线程安全：Hook 内不得长时间持锁；避免重入（Hook 自己调用的 API 必须调用 `*_Original` 或设置线程局部 bypass 标记）；异常/SEH 保护（Rust 默认不处理 Win32 SEH；可考虑 `std::panic` + 最小化逻辑，避免可能抛异常的调用）。
  - 卸载：不要在目标进程存活时从外部 `FreeLibrary` 注入的 DLL（其它线程可能正在 Hook 代码栈上/正进入回调，会直接崩溃）；应使用“逻辑禁用 Hook + 保持 DLL 常驻直到进程退出”，或在卸载前冻结/等待所有线程并确认无活动回调（极难安全）。Explorer 重启→旧进程消失→新进程重新注入，是更安全的重置方式。`DllMain` 的 `DLL_PROCESS_DETACH` 不要在未确定安全时触碰线程/锁。
- 非 Rust 部分：无必须的 C++ 桥接；MinHook C 源码可以随构建编译（许可证需检查，MinHook 为 BSD-2-Clause，属宽松许可；使用前核对版本许可证）。Windows COM/WinRT 可通过 `windows` crate 投影，不需要 C++/WinRT。

#### Q6：如何处理 Explorer 重启、多显示器、高 DPI、权限隔离？

**结论：分别采用“系统广播 + 进程监控 + 重注入”、“按监视器任务栏 + 虚拟坐标并集 + 显示/DPI 变化事件”、“PerMonitorV2 + 物理像素 + 按监视器 DPI API”、“明确不绕过 UIPI、高完整性回退原生”四套策略。**（官方文档 + TranslucentTB 经验）

- **Explorer 重启**：
  - 注册 `RegisterWindowMessage("TaskbarCreated")`（官方文档：任务栏创建时广播；Win10 主屏 DPI 变化也广播）；同时可用 `SetWinEventHook` 监听 `Shell_TrayWnd`/`Shell_SecondaryTrayWnd` 的 `EVENT_OBJECT_CREATE/DESTROY`，或 `OpenProcess(SYNCHRONIZE)` + `RegisterWaitForSingleObject` 等待 Explorer 进程退出。
  - 重启时：取消所有指向旧 HWND 的活动动画、释放幽灵窗口、清空任务栏按钮定位缓存、清除旧 Explorer 句柄、等待新 `Shell_TrayWnd` 出现、重新注入 Hook DLL 到新的 Explorer 进程、重新解析任务栏类型/位置。
  - 崩溃循环保护：记录上次 Explorer PID 与重启时间，短时间（如 30s）内频繁变化则禁用注入/提示用户（参考 TranslucentTB 1467–1480 行）。
  - 旧 Hook 句柄在重注入完成前保持有效（TranslucentTB `oldHooks` 模式），避免 DLL 被提前卸载；但独立实现更推荐旧进程自然退出、新进程重新注入。
- **多显示器**：
  - 使用 `EnumDisplayMonitors`/`GetMonitorInfo`（或 `EnumDisplayMonitors` 回调 + `MONITORINFOEX`）；识别主任务栏 `Shell_TrayWnd` 与每个副屏 `Shell_SecondaryTrayWnd`；按窗口所在监视器选择目标任务栏（可由设置决定是否始终主屏）。
  - 坐标使用虚拟桌面物理像素（可为负，如左侧/上方副屏）；动画画布为窗口与目标区域并集，再裁剪到涉及监视器并集与虚拟屏幕；参考 mod `GetGenieMonitorUnion` / `ClampGenieCanvas` / `ClipGenieCanvasToDesktop`。
  - 处理 `WM_DISPLAYCHANGE`、`WM_SETTINGCHANGE`、`WM_DPICHANGED`；任务栏位置/数量变化时重新枚举；动画中显示变更则中止并回退。
  - 任务栏停靠边（上/下/左/右）从任务栏窗口实际 rect / `SHAppBarMessage(ABM_GETTASKBARPOS)` 推导，而非假设底部。
- **高 DPI**：
  - 进程清单声明 `PerMonitorV2`（官方推荐 Windows 10 1703+）；在应用清单和线程级确认 DPI awareness。
  - 使用 `GetDpiForWindow` / `GetDpiForMonitor`（Win8.1+）计算每监视器缩放；所有绘制/几何用物理像素；图标/任务栏度量按 DPI 缩放；不要硬编码 96 DPI 像素。
  - 处理 `WM_DPICHANGED`（若幽灵窗口跨不同 DPI 监视器需重建/调整）；UIA 返回的屏幕坐标在 PerMonitorV2 进程中应与物理像素一致（待实验验证不同 UIA provider）。
  - 测试矩阵覆盖 100%、125%、150%、175%、200% 以及混合 DPI 双屏。
- **权限隔离（UIPI）**：
  - 官方与文档说明：低完整性进程不能向高完整性进程安装 Hook/注入；`SetWindowsHookEx` 到高完整性进程失败/受限；`ChangeWindowMessageFilter` 不能绕过 Hook 限制。
  - 本项目后台进程以普通用户（`asInvoker`, medium integrity）运行；**不尝试绕过 UIPI**、不安装内核驱动、不做提权服务。做法：
    - 启动/注入前检测目标进程完整性级别（`OpenProcessToken` + `GetTokenInformation(TokenIntegrityLevel)`）；若高于自身则跳过注入并回退原生动画；
    - 排除系统关键进程、受保护进程、游戏/反作弊（可用路径名单与进程属性）；
    - 管理员窗口（任务管理器/提权终端）最小化/恢复由系统原生动画处理；如果任务栏点击路径经 Explorer Hook 命中，可能仍可动画（Explorer 调用发生在 UIPI 检查之前，但 Explorer 能否操作提权窗口需实验验证，列为假设）；
    - 不采用 Windows 服务（Session 0 无法直接操作交互桌面）；不使用 UI Access（需要签名安装到 Program Files、复杂且仍有限制）。
  - 需明确产品文档：高完整性/受保护窗口不支持自定义动画，不是 bug。

#### Q7：如何实现恢复动画而不产生窗口闪烁？

**结论：核心顺序是“禁用 DWM transitions → 对目标 DWM cloak → 在 cloaked 状态执行恢复 → 捕获/缓存快照并在幽灵窗口播放反向 Genie → 在幽灵覆盖下 uncloak 真实窗口 → 销毁幽灵 → 恢复 transitions”。任何一步失败必须回滚并回退原生恢复。**（官方文档 + 源码时序 + 合理推断）

- 详细时序：
  1. Hook（Explorer 或目标应用）在原始恢复调用前：`DwmSetWindowAttribute(hWnd, DWMWA_TRANSITIONS_FORCEDISABLED, &TRUE, sizeof(BOOL))`。
  2. 检查 `DWMWA_CLOAKED`：若窗口已被应用自身 cloak（`DWM_CLOAKED_APP`），记录该状态，不把应用自己的 cloak 当成本项目 cloak；若未 cloak，调用 `DwmSetWindowAttribute(hWnd, DWMWA_CLOAK, &TRUE, sizeof(BOOL))`。若调用失败，回滚 transitions 并直接走原生恢复（不播放自定义动画）。
  3. 调用原始 `ShowWindow(SW_RESTORE)` / `DefWindowProcW(SC_RESTORE)` / `ShowWindowAsync` 等：窗口在 cloaked 状态完成“最小化→正常”状态变化（官方 `DWMWA_CLOAK`：仍被 DWM 合成但用户不可见）。
  4. 获取快照：优先使用最小化时缓存的快照（内容为最小化前画面，不依赖应用当前绘制）；若无缓存或尺寸/内容不匹配，Daemon 在窗口 cloaked（其 UI 线程已空闲）时调用 `PrintWindow(PW_RENDERFULLCONTENT)` 或 WGC/候选方案获取；`PrintWindow` 官方为阻塞函数，必须放在 Daemon 工作线程并设超时/监控，不能阻塞 Explorer UI 线程。捕获失败→取消 cloak、恢复 transitions、销毁幽灵，回退原生。
  5. Daemon 创建透明幽灵窗口（topmost、不激活、不进 Alt+Tab），首帧从最小尺寸/任务栏目标映射到窗口矩形（恢复是反向播放：`t` 从 1→0 或小→大），`UpdateLayeredWindow`/DComp Present 后 `DwmFlush()`（首帧一次）确保已呈现。
  6. 动画结束：幽灵最后一帧覆盖真实窗口矩形；先 `DwmSetWindowAttribute(DWMWA_CLOAK, &FALSE)` 取消本项目加的 cloak（若之前应用自己 cloak 则保持），此时真实窗口已在幽灵之下；然后销毁幽灵窗口；最后 `TRANSITIONS_FORCEDISABLED = FALSE`。顺序颠倒会露出桌面/空白帧（先销毁幽灵再 uncloak 会有一帧空洞；先 uncloak 后幽灵仍覆盖则无缝）。
  7. 若应用在动画中关闭/最小化/销毁窗口：监听 `IsWindow`/`EVENT_OBJECT_DESTROY`，立即清理、不 uncloak 无效句柄、恢复 transitions 仅在窗口仍存在时。
- 其他防闪细节：
  - 若目标应用在动画期间动态更新画面（视频/聊天），静态快照在 uncloak 瞬间会跳到实时画面；可在 P2 用 WGC 实时纹理替代快照，P1 接受静态快照并记录为已知限制。
  - 若目标窗口最终尺寸/位置在恢复时被应用改变（例如 DPI 变化、吸附），幽灵最终帧要与真实恢复后的扩展边框一致；使用 `DWMWA_EXTENDED_FRAME_BOUNDS` 在 cloak 前/后更新几何，或在 `StartAnimation` 前重新读取。
  - `DWMWA_CLOAK` 是否对 UWP/WinUI3/DirectComposition/Electron 跨进程可靠，属于 **待实验假设**；mod 依赖它并声明有效，但必须在 P1 对多类应用 / Win11 各 build 实测。失败时用 `WS_EX_LAYERED + alpha 0` 作为最后兜底已知会闪/被剥离，不应优先使用。
  - 不要把 `DwmFlush` 放在每帧（会串行化渲染与呈现、降低有效帧率）；首帧同步 + 后续 VSync/定时器节流即可（mod 注释经验）。

---

## 5. Rust 技术选型

### 5.1 核心依赖对比

| 技术/库 | 能力与优点 | 局限/风险 | 推荐用途 |
|---|---|---|---|
| **`windows` crate（windows-rs）** | Microsoft 官方 Rust 投影；类型安全封装（`Result`/HRESULT、`BOOL`、COM 智能指针、`windows-core`）；覆盖 Win32 COM（Direct2D/DirectComposition/D3D11/DXGI/UIA）与 WinRT（`Windows.Graphics.Capture`）；feature 模块化 | 编译时间较长、二进制/依赖体积比 `windows-sys` 大；API 版本迭代快；部分 WinRT/WGC 接口需核对 feature/SDK 版本 | **Daemon 主体、渲染、截图、UIA、DWM、WinRT WGC** |
| **`windows-sys` crate** | 零运行时开销的原始 FFI 绑定；编译快、依赖极小；覆盖全部 Win32 函数/常量/结构体；适合 `cdylib` | 全部 `unsafe`；无 COM/WinRT 封装（COM 需手写 vtable 或 `windows`）；类型/常量需小心 | **Hook DLL（`lumen-hook`）**；可选用于极简 daemon 核心模块 |
| **Direct2D** | 硬件加速 2D；`ID2D1DCRenderTarget` 可直接画到 DIB（mod 已验证路径）；`ID2D1DeviceContext` 可配 D3D11 纹理实现 GPU 渲染；路径几何/位图刷/图层遮罩成熟 | `ID2D1DCRenderTarget` + `UpdateLayeredWindow` 走 GDI/DC 兼容路径，性能和 GPU 加速程度需实测；每帧几何对象管理要复用 | **R1 基线渲染**（DCRenderTarget + DIB + UpdateLayeredWindow）；**R2 高性能渲染**（D2D DeviceContext on D3D11） |
| **DirectComposition** | Windows 8+；GPU 合成透明覆盖层；支持变换/效果/动画，独立于 UI 线程；适合 `WS_EX_NOREDIRECTIONBITMAP` 窗口 + DXGI 预乘 alpha SwapChain | 需要 D3D11/DXGI + 设备生命周期管理；Win10 官方推荐可用 `Windows.UI.Composition`（Visual layer）；RDP/多 GPU/WARP 兼容性需测；冷启动设备创建延迟 | **R2 长期主渲染路径**；P1 与 R1 对比基准后决策 |
| **D3D11 / DXGI** | 底层 GPU 设备与交换链；`Present(1,0)` VSync；可接收 WGC 的 `IDirect3DDevice`/`Direct3D11CaptureFrame` 纹理；支持 WARP 软件回退 | 设备创建/销毁开销与显存/工作集占用；设备丢失、混合显卡（iGPU/dGPU）、驱动差异；WARP 高分辨率 CPU 高 | **R2 渲染与 WGC 纹理管线** |
| **Windows Graphics Capture** | Windows 10 1803+；按窗口捕获（`GraphicsCaptureItem`）；`Direct3D11CaptureFramePool`；可拿 GPU 纹理，无需 CPU 回读；对部分 `PrintWindow` 黑图的 DirectComposition/WebView2 窗口可能更可靠 | 默认**黄色捕获边框**；`IsBorderRequired=false` 仅 Windows 11+ 且需 `IsBorderRequiredSupported`；Win10 无法去边框；首次帧延迟/启动开销；最小化/cloaked 窗口是否有帧未验证；需 WinRT + D3D11；用户选择器/程序化 `IGraphicsCaptureItemInterop` 需 P1 验证 | **候选截图后端 C2**（作为 `PrintWindow` 失败/黑图时的降级或主捕获，P1 实测后定） |
| **Tauri 2（仅设置 UI）** | Rust 后端 + Web 前端；快速搭建设置界面；可复用 Rust 配置结构体 | 依赖 WebView2（`msedgewebview2.exe` 多进程），常驻会带来数十 MB 内存；启动慢；与 daemon 共享运行时需隔离 | **仅作为按需启动的独立设置程序 `lumen-settings.exe`**；绝不嵌入 daemon 常驻 |

### 5.2 明确的技术决策

1. **核心后台进程用什么技术？**
   - Rust（stable，MSVC toolchain）+ `windows` crate 为主；UI 与 GPU 相关模块（D2D/DComp/D3D11/UIA/WGC）用 `windows` crate 的 feature 化导入；IPC/配置/几何/状态机用纯 Rust（`serde`/`tokio` 或标准库同步设施按需；核心消息循环建议 Win32 `GetMessage`/`MsgWaitForMultipleObjectsEx` + 事件驱动，避免为消息循环引入重型 async runtime 常驻内存）。
   - 若 P1 实测 `windows` crate 二进制/内存过大，可将 daemon 核心（消息循环、IPC、日志、配置、定位）切到 `windows-sys`，仅渲染/捕获模块保留 `windows`；从架构上按 crate 分层以支持替换。
2. **是否需要 DLL？**
   - **需要**：至少一个极小 `lumen-hook`（Rust `cdylib`，x64 优先、必要时 x86），通过定向注入进入 Explorer 和目标/前台 GUI 进程；只做生命周期 Hook、rollback、共享内存快照，不做渲染/UI/重型 COM。
   - 不采用 Windhawk 式全进程注入作为默认；不引入 C++ Hook 框架（除非 P1 证明 Rust inline-hook 不可行）。
3. **是否需要独立渲染进程？**
   - **P1/默认不需要**：daemon 内单独渲染线程（拥有独立消息泵/COM 线程，D3D11/DComp 设备仅在该线程使用），降低启动延迟、IPC 复杂度和内存；GPU 设备丢失/崩溃可通过重建设备处理。
   - 备选：若实测某些 GPU 驱动/编码器导致 daemon 崩溃，可将 Renderer 放到短生命周期子进程（预启动/按需启动），但会增加启动延迟与进程内存，列为 P2 以后评估。
4. **哪些功能可以完全使用 Rust？**
   - Daemon 全部逻辑、Windows 消息循环、托盘图标（Shell_NotifyIcon）、配置/日志、单实例、自动启动注册（HKCU Run）、进程/Explorer 监控、命名管道 IPC、共享内存、UIA（COM 调用）、DWM/窗口 API、PrintWindow/WGC、D2D/DComp/D3D11 渲染、Hook DLL（内联 Hook + 共享内存 + 看门狗）均可 Rust 实现。
5. **哪些 Windows API 可能需要少量 C/C++ 桥接？**
   - 推荐范围内 **不需要手写 C/C++ 桥接**。
   - 可选依赖：MinHook（C 源码）可通过 `build.rs` + `cc` crate 编译链接，避免自己写 inline-hook 引擎；若要纯 Rust，可用 `retour`/`hudhook`（MinHook 绑定）等，但需核对维护状态/许可证/兼容性。
   - Windows COM/WinRT 通过 `windows` crate 投影；无需 C++/WinRT。TranslucentTB 的 `InitializeXamlDiagnosticsEx`/XAML 视觉树 TAP 桥接**不需要**，因为本项目不修改任务栏 XAML，只定位按钮/拦截窗口。
   - 如果未来需要调用 `Windows.UI.Composition` 或未投影的私有接口，优先补 `windows` crate 的接口声明，而非引入 C++。
6. **如何避免常驻 WebView 导致资源浪费？**
   - Daemon 完全不链接 Tauri/WebView2；启动时不创建任何 WebView；托盘菜单可用纯 Win32 `TrackPopupMenu` 或轻量原生窗口。
   - Tauri 2 仅用于 `lumen-settings.exe`：用户从托盘打开设置时才启动，关闭窗口即退出进程（不驻留托盘、不自动启动）；通过命名管道读取/写入配置，daemon 监听配置变更；设置程序退出后 WebView2 进程自然释放（WebView2 可能共享系统常驻进程，但本应用不持有窗口/浏览器实例）。
   - 若设置界面使用频率低，也可先用纯 Win32 属性页/原生控件做最小设置，Tauri 2 作为后续增强；避免为低频设置引入 50MB+ 常驻开销。

---

## 6. 性能预算摘要（详见 `docs/P0_PERFORMANCE_BUDGET.md`）

| 状态 | 用户目标 | 现实性判断 | 关键前提/风险 |
|---|---|---|---|
| 后台空闲 | RAM 5–15MB，CPU 接近 0% | **可行但偏紧**，取决于是否常驻 GPU 设备/WebView/快照缓存 | 必须无 WebView、无轮询、懒加载图形库；GPU/D2D/DComp 对象与全尺寸快照不能常驻；需要 P1 实测私有工作集/Private Bytes |
| 动画进行中 | 流畅优先，按需使用 GPU | **可行**（DComp+D3D11 或 D2D 路径），但首帧延迟/截图耗时/设备冷启动是难点 | GPU 设备冷启动可能 10–100ms+；`PrintWindow` 同步阻塞；每帧 35×35 网格 + 1225 几何对象需优化；P1 需基准 R1/R2 |
| 动画结束 | 立即释放临时渲染资源 | **可行**，需显式 RAII/资源所有权管理 | 幽灵窗口/swapchain/textures/DIB/worker 句柄必须回收；是否保留 D3D 设备做短时保活需权衡空闲显存 |
| 长时间运行 | 无明显内存增长 | **可行**，前提是缓存有界、句柄平衡、无泄漏 | 快照缓存按窗口累计会膨胀；UIA/COM/D2D 对象泄漏需 soak 测试；Explorer 重启/多显示器变化需清理旧状态 |

**性能结论**：不虚构数值；`docs/P0_PERFORMANCE_BUDGET.md` 给出所有设计目标、测量方法与 P1 验收阈值。当前最关键的未知是 **D3D11/DComp 设备冷启动延迟与空闲内存/显存的权衡**，以及 **快照缓存策略（保快照 vs 恢复时重捕获）**；这两项必须由 P1 实测决定，不能先验承诺。

---

## 7. 可行性结论与建议范围

- **推荐范围（P1 原型 / v1）**：
  - Windows 11（先限定 22H2/23H2/24H2 中的实际测试 build；Win10 22H2 可选后置）；
  - 最小化 + 恢复 Genie；**不做**启动/关闭动画（实验性高、阻塞 UI 时间长、吞关闭消息风险大）；
  - 同完整性级别（普通用户）的标准 Win32 窗口为主要支持对象；Electron/Chromium/Firefox/部分 WinUI 3 作为扩展验证；UWP/受保护/提权/独占全屏/反作弊显式排除，回退系统原生动画；
  - 定向注入：Explorer + 前台/目标进程，避免全局全进程注入；
  - 支持单/多显示器常见水平任务栏、左/居中、100%–200% DPI；垂直/侧边任务栏与自动隐藏任务栏列为 P1 验证/可降级项；
  - 单实例 daemon + 独立按需 Tauri 2 设置程序。
- **P1 必须先验证的假设（Gate）**：见第 9 节 E1–E5 与 `P0_ARCHITECTURE_PROPOSAL.md` 的 “P1 最小可行原型”。
- 如果 E1（DWM cloak/transitions 无闪恢复）、E2（Explorer Hook 稳定性/覆盖）、E3（截图延迟/可靠性）、E4（任务栏定位精度）、E5（渲染/空闲资源）中任一硬门槛不达标：先缩小产品承诺（如仅标准 Win32 + 仅任务栏恢复 / 接受系统原生最小化），再决定是否继续；不应通过隐藏限制或全进程 Hook 硬推。

---

## 8. 许可证与代码复用审查

| 来源 | 许可证（核实结果） | 使用建议 |
|---|---|---|
| `macos-minimize-animation.wh.cpp`（windhawk-mods） | 文件头 `@license MIT`（第 10 行）；v3.3.1 | 若复用代码，保留 MIT 版权/许可声明并注明来源；建议只参考行为，重写为 Rust/自研架构 |
| `ramensoftware/windhawk-mods` 仓库 | 当前 HEAD 根目录**没有** `LICENSE` 文件（`git ls-tree` 核实）；`README.md` 写明“未指定许可证的 Mod 按 MIT 提交，第三方代码由作者负责” | 不能假定整个仓库单一许可；逐个检查 mod 头；第三方贡献部分存在不确定性 |
| `ramensoftware/windhawk` 引擎 | `LICENSE` 为 **GPL-3.0**（已读取首行） | 不复制 Windhawk 引擎代码；只参考架构/API 文档；若链接/复用须整体 GPL 合规 |
| `TranslucentTB/TranslucentTB` | `LICENSE.md` 为 **GPL-3.0** | 只借鉴架构思想（事件驱动、重启恢复、超时 IPC），**不复制代码**到非 GPL 项目 |
| `Potassiumuncher/MacOS-Animation-for-windows` | 仓库仅两个 GIF、无 README/无 LICENSE/无源码（已克隆核实 commit `2cdf5a0b...`）；搜索引擎摘要曾称 GPL-3.0，但无法从仓库核实 | mod 注释称 Modern 引擎/UIA 等 “ported verbatim from Potassiumuncher's genie engine” 且感谢其“handed it all over”；在未获得作者书面许可/明确许可证前，**不要把该部分视为可无条件复制的 MIT 代码**；建议 clean-room 重新实现几何数学与 UIA 逻辑，或取得授权/让原作者确认 MIT 归属 |
| MinHook（若采用） | 需在 P1 引入时核对具体版本（常见为 BSD-2-Clause） | 保留许可证文件；可考虑纯 Rust hook crate 减少依赖 |
| Microsoft Learn 文档/示例 | 文档文本与示例代码有各自许可（通常 CC-BY-4.0 / MIT，引用时需核对页面条款） | 只引用链接与事实；不整段复制示例代码 |

**结论**：P0 阶段未复制任何第三方代码。P1 开始写代码前应完成许可证清单（SBOM/third-party notices），核心 Genie 数学与 UIA 匹配逻辑优先 clean-room 实现，MIT 部分如复用须保留声明。

---

## 9. 已验证事实、合理推断、待实验假设

### 9.1 已验证事实（源码/官方文档直接支持）

1. **【源码已验证】** Mod 通过 `Wh_SetFunctionHook` Hook `DefWindowProcW`、`DestroyWindow`、`ShowWindow`、`ShowWindowAsync`、`SetWindowPlacement`、`CloseWindow`、`SetWindowPos` 七个 user32 API（`Wh_ModInit`，3279–3285 行）。
2. **【源码已验证】** Mod 用 `DwmSetWindowAttribute` 设置 `DWMWA_TRANSITIONS_FORCEDISABLED` 禁用/恢复 transitions（689–692 行），用 `DWMWA_CLOAK` 隐藏/显示窗口（699–701 行），用 `DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)` 对齐快照（2227–2242 行）。
3. **【源码已验证】** 快照通过 `PrintWindow(hWnd, hDC, PW_RENDERFULLCONTENT)` 获取；关闭前台窗口例外用 `BitBlt`；透明像素 alpha 保留，非主屏大面积 alpha=0 时回退不透明（2415–2495 行）。
4. **【源码已验证】** 任务栏目标定位主要依赖 UI Automation（`CUIAutomation8`/`CUIAutomation` + `FindAll` Button/ListItem + 名称/进程打分），光标在任务栏区域时直接使用光标 X，并缓存到 `g_IconPositions`/`g_ProcessIconPositions`（829–991、2303–2350 行）。
5. **【源码已验证】** Modern 渲染器使用 `ID2D1DCRenderTarget` + `ID2D1BitmapBrush` + macOS lamp 曲线网格 + 圆角路径遮罩 `PushLayer` + 每 tile 仿射变换 `FillGeometry` + `UpdateLayeredWindow`；首帧 `DwmFlush`；高精度 waitable timer 以 2×刷新率节流（1077–1113、1204–1771 行）。
6. **【源码已验证】** Classic 渲染器为 GDI 逐扫描线/逐像素最近邻变形 + `UpdateLayeredWindow`，末 20% 进度淡出（1782–2177 行）。
7. **【源码已验证】** v3.3.1 源码默认引擎为 `classic`（设置 `engine: classic` 第 270 行、`g_classicEngine{true}` 第 520 行），与 README 文字不一致。
8. **【源码已验证】** Mod 的 `@include *` 需要 Windhawk 将 mod DLL 注入进程；Windhawk 引擎 `SetFunctionHook` 调用 MinHook `MH_CreateHookEx`/`MH_QueueEnableHookEx`（`mod.cpp` 2000–2057 行）；`Wh_ModUninit` 前 Windhawk 调用 `Wh_ModBeforeUninit`、禁用所有 Hook（`mod.cpp` 1578–1617 行）；mod 在 `Wh_ModUninit` 中 join 所有 worker（3293–3334 行）。
9. **【源码已验证】** Windhawk 默认通过 `AllProcessesInjector`/`NewProcessInjector` 向进程注入，默认追加排除关键进程/不兼容程序/游戏名单（`all_processes_injector.cpp` 364–420 行、`process_lists.h`）；支持 `NtQueueApcThread`/远程线程等注入原语（`dll_inject.cpp`）。
10. **【源码已验证】** TranslucentTB 主循环 `MsgWaitForMultipleObjectsEx(..., INFINITE, QS_ALLINPUT, MWMO_ALERTABLE | MWMO_INPUTAVAILABLE)`；使用 out-of-context WinEvent 多种事件；`TaskbarCreated`/`ResetState` 处理 Explorer 重启；30 秒内重启检测弹窗退出；保留 oldHooks 直到重注入完成；TAP 服务通过 `RegisterWaitForSingleObject` 监控主进程死亡并恢复任务栏（见第 3 节行号）。
11. **【源码已验证】** TranslucentTB 是 GPL-3.0，Windhawk 是 GPL-3.0；mod 文件头是 MIT；Potassiumuncher 仓库仅 GIF、无许可证。
12. **【官方文档已验证】** `SetWinEventHook` 的 `WINEVENT_OUTOFCONTEXT` 是异步排队；`WINEVENT_INCONTEXT` 需要 DLL 且对控制台/位数/UWP 有限制。
13. **【官方文档已验证】** `SetWindowsHookEx` 全局 Hook 需要 DLL、32/64 位必须匹配且 DLL 名称不同；`WH_CBT` 在最小化/最大化前调用；`CBTProc` 的 `HCBT_MINMAX` 返回 0 允许、1 阻止。
14. **【官方文档已验证】** `DWMWA_TRANSITIONS_FORCEDISABLED`（`DwmSetWindowAttribute`，BOOL TRUE 禁用 transitions）、`DWMWA_EXTENDED_FRAME_BOUNDS`（`DwmGetWindowAttribute`）、`DWMWA_CLOAK`（`DwmSetWindowAttribute`，cloak 后仍被 DWM 合成）、`DWMWA_CLOAKED` 原因值。
15. **【官方文档已验证】** `PrintWindow` 是同步/阻塞函数，目标窗口线程需处理 `WM_PRINT`；在 UI 线程调用可能让应用无响应。
16. **【官方文档已验证】** `ShowWindowAsync` 只向目标窗口消息队列投递 show-window 事件；`SetForegroundWindow` 有严格前台限制；`TaskbarCreated` 在任务栏创建（及 Win10 主屏 DPI 变化）时广播。
17. **【官方文档已验证】** WGC 从 Windows 10 1803 引入，默认绘制黄色通知边框；`IsBorderRequired=false` 仅 Windows 11+；`GraphicsCaptureSession.IsSupported()` 检查支持；`IGraphicsCaptureItemInterop::CreateForWindow` 提供按窗口创建 capture item 的互操作。
18. **【官方文档已验证】** DirectComposition 是高性能位图合成/变换/动画 API，独立于 UI 线程；Direct2D 是硬件加速 2D API；`UpdateLayeredWindow` 用于直接提供分层窗口像素内容（`ULW_ALPHA` 逐像素 alpha）。
19. **【官方文档已验证】** PerMonitorV2 是 Win10 1703+ 推荐 DPI 模式，应用接收 `WM_DPICHANGED`，Windows 不位图拉伸；UIPI 阻止低完整性进程向高完整性进程发送消息/安装 Hook（`ChangeWindowMessageFilter` 不能绕过 Hook 注入限制）。
20. **【官方文档已验证】** HKCU Run 键在用户登录时运行程序（命令 ≤260 字符）；`StartupTask` 需要包身份。

### 9.2 合理推断（需 P1 验证但依据充分）

1. **纯 out-of-context WinEvent 无法满足产品的“无闪/无空隙”要求**：即使 `EVENT_SYSTEM_MINIMIZESTART` 语义是“即将”，异步排队意味着回调时窗口状态可能已改变；必须有同步 Hook。
2. **定向注入（Explorer + 前台应用）可覆盖绝大多数用户交互**：任务栏点击在 Explorer 进程被拦截；标题栏/快捷键最小化在应用进程被拦截。但前台切换时注入时机、后台应用通过自身代码最小化、Explorer 内部调用路径需实测覆盖。
3. **独立 daemon 若在 Hook 阻塞目标 UI 线程期间调用 `PrintWindow` 会死锁**：因为 `PrintWindow` 需要目标线程处理 `WM_PRINT`；因此最小化路径的快照必须在目标线程（Hook 内自调用 `PrintWindow`）或改用不依赖目标线程的 WGC/DWM 方案。
4. **5–15MB 空闲 RAM 在架构正确时可达，但在保留 D3D11/DComp 设备/全窗口快照缓存/WebView2 时不可达**；需要 P1 实测分解（Pure Rust daemon 基数、图形库载入、设备保活、缓存）。
5. **2×刷新率逐帧渲染对 60Hz 以上显示器浪费**；采用 VSync（D3D11 Present(1)）或 1×刷新率节流更合理；需实测避免卡顿。
6. **DWM cloak + transitions 的防闪恢复在标准 Win32 上可行**（mod 已验证被大量用户使用），但在 UWP/WinUI 3/DirectComposition/Electron 与跨进程场景需逐类验证；失败时回退原生比强行动画更安全。
7. **任务栏 UIA 定位在 Win11 上比 Win10 更脆弱**：Win11 XAML 任务栏 UIA 树/分组行为与 Win10 不同，多窗口合并/固定/溢出会导致匹配失败；光标点击路径比纯 UIA 可靠。

### 9.3 待实验假设（P1 Gate 实验）

> 详细验收标准见 `docs/P0_PERFORMANCE_BUDGET.md` 与 `docs/P0_ARCHITECTURE_PROPOSAL.md`。

- **E1（DWM 时序/防闪）**：跨进程 `DWMWA_TRANSITIONS_FORCEDISABLED` 与 `DWMWA_CLOAK` 在 Win11 各 build、标准 Win32 / Electron / WinUI 3 / UWP / DirectComposition 窗口上有效；恢复动画无可感知闪帧/黑帧；异常路径能恢复 cloak/transitions。若失败→评估仅支持标准 Win32 或 NO-GO 该体验。
- **E2（Hook 覆盖与 Exploror 稳定性）**：定向注入 Hook DLL 后，标题栏、`Win+Down`、任务栏点击、任务栏右键、自定义标题栏等路径的最小化/恢复覆盖率；1000 次循环无 Explorer 崩溃/挂起/残留窗口；高完整性应用能正确跳过。
- **E3（截图延迟/可靠性）**：`PrintWindow(PW_RENDERFULLCONTENT)` 与 WGC 对 Notepad/Explorer/Edge/VS Code/Calculator/Terminal/WebView2 示例的截图成功率、首帧延迟、黑图/半透明问题；WGC 黄框/最小化/cloaked 行为。
- **E4（任务栏图标定位）**：UIA 定位在 Win11 22H2/23H2/24H2、左/居中、100%/150% DPI、多显示器、多窗口同应用、合并按钮下的准确率与延迟；光标点击快速路径对比。
- **E5（渲染器与资源预算）**：R1（D2D DCRenderTarget + UpdateLayeredWindow）vs R2（D3D11 + DirectComposition + D2D）的首帧延迟、帧时间 p95/p99、CPU/GPU 占用、空闲私有工作集/显存、动画结束后资源回收；确定最终渲染方案与 D3D 设备保活策略。

---

## 10. 参考资料

### 10.1 源码文件索引

- Windhawk mod（`ramensoftware/windhawk-mods` @ `d438983`）：
  - `mods/macos-minimize-animation.wh.cpp`：1–298（元数据/README/设置）、300–330（头文件/常量）、345–549（全局结构/状态）、569–622（设置加载）、626–756（资格/排除/cloak/transitions）、776–991（D2D 辅助、任务栏/UIA 定位）、1004–1193（关闭收尾、跳过渲染、lamp 曲线、画布裁剪）、1204–1771（Modern 渲染线程）、1782–2177（Classic 渲染线程）、2191–2603（核心初始化/快照/缓存/worker 启动）、2605–3334（Hook/启动/关闭/卸载）。
- Windhawk 引擎（`ramensoftware/windhawk` @ `929b711`）：
  - `ARCHITECTURE.md`（9–17 行：全局注入与 Hook 博客、源码目录）
  - `src/windhawk/engine/mod.cpp`（1551–1617：ModInit/BeforeUninit/Uninit；2000–2143：MinHook `SetFunctionHook`/`ApplyHookOperations`）
  - `src/windhawk/engine/mods_api.cpp`（80–106：`Wh_GetIntSetting`/`Wh_SetFunctionHook` 等导出）
  - `src/windhawk/engine/all_processes_injector.cpp`（364–420：进程排除与配置；575–684：APC/远程线程注入）
  - `src/windhawk/engine/new_process_injector.cpp`（130–166：Hook `CreateProcessInternalW`；218–266：新进程注入）
  - `src/windhawk/engine/dll_inject.cpp`（521–630：`NtQueueApcThread`；802–828：APC/远程线程）
  - `src/windhawk/engine/process_lists.h`（关键/不兼容/游戏进程路径列表）
  - `LICENSE`（GPL-3.0）
- TranslucentTB（`TranslucentTB/TranslucentTB` @ `62276f0`）：
  - `TranslucentTB/main.cpp`（18–91 进程加固；103–131 单实例；139–149 主循环/退出）
  - `TranslucentTB/application.cpp`（73–121 组合根/动态依赖/StartupTask；138–171 主循环；173–221 Shutdown）
  - `TranslucentTB/application.hpp`（24–47 成员）
  - `TranslucentTB/mainappwindow.cpp`（11–59 消息处理；322–377 托盘窗口/单实例通知）
  - `TranslucentTB/managers/startupmanager.cpp`（9–46 StartupTask）与 `.hpp`
  - `TranslucentTB/taskbar/taskbarattributeworker.hpp`（42–304 成员/回调）与 `.cpp`（21–61 AttributeRefresher；64–280 WinEvent 处理；332–406 消息处理；1001–1010 CreateHook；1102–1129 InsertTaskbar；1177–1232 GetTaskbarType；1234–1311 构造；1429–1614 ResetState；1616–1622 析构）
  - `TranslucentTB/loadabledll.cpp`（11–85 DLL 复制/加载）
  - `TranslucentTB/windows/window.cpp`（188–212 `is_user_window`）与 `messagewindow.cpp`（7–43）
  - `TranslucentTB/resources/TranslucentTB.manifest`（20–35 `asInvoker`/`PerMonitorV2`/`SegmentHeap`）
  - `ExplorerHooks/api.cpp`（18–45 注入）；`ExplorerHooks/dllmain.cpp`（13–37）；`ExplorerHooks/swcadetour.cpp`（20–80）；`ExplorerHooks/taskviewvisibilitymonitor.cpp`（97–238）
  - `ExplorerTAP/api.cpp`（18–96 注入/GetActiveObject）；`ExplorerTAP/dllmain.cpp`（13–37）；`ExplorerTAP/tapsite.cpp`（19–91）；`ExplorerTAP/taskbarappearanceservice.cpp`（20–26、161–190、275–349、399–434）
  - `LICENSE.md`（GPL-3.0）
- `windows-sys` / `windows` crate 官方文档（P1 引入时核对版本）：<https://crates.io/crates/windows>、<https://crates.io/crates/windows-sys>。

### 10.2 Microsoft 官方文档链接

- [SetWinEventHook function (winuser.h)](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwineventhook)
- [SetWindowsHookExA function (winuser.h)](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowshookexa)
- [Hooks Overview](https://learn.microsoft.com/en-us/windows/win32/winmsg/about-hooks)
- [CBTProc callback function](https://learn.microsoft.com/en-us/windows/win32/winmsg/cbtproc)
- [ShowWindow function (winuser.h)](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-showwindow)
- [ShowWindowAsync function (winuser.h)](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-showwindowasync)
- [SetForegroundWindow function (winuser.h)](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setforegroundwindow)
- [DWMWINDOWATTRIBUTE enumeration (dwmapi.h)](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwmwindowattribute)
- [DwmSetWindowAttribute function (dwmapi.h)](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/nf-dwmapi-dwmsetwindowattribute)
- [DwmFlush function (dwmapi.h)](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/nf-dwmapi-dwmflush)
- [DwmGetCompositionTimingInfo function (dwmapi.h)](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/nf-dwmapi-dwmgetcompositiontiminginfo)
- [DwmRegisterThumbnail function (dwmapi.h)](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/nf-dwmapi-dwmregisterthumbnail)
- [DWM Thumbnail Overview](https://learn.microsoft.com/en-us/windows/win32/dwm/thumbnail-ovw)
- [PrintWindow function (winuser.h)](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-printwindow)
- [UpdateLayeredWindow function (winuser.h)](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-updatelayeredwindow)
- [Window Features（Layered Windows 等）](https://learn.microsoft.com/en-us/windows/win32/winmsg/window-features)
- [GraphicsCaptureSession Class (Windows.Graphics.Capture)](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession)
- [IsBorderRequired (GraphicsCaptureSession)](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.isborderrequired)
- [IsBorderRequiredSupported (GraphicsCaptureSession)](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.isborderrequiredsupported)
- [Screen capture (Windows)](https://learn.microsoft.com/en-us/windows/uwp/audio-video-camera/screen-capture)
- [IGraphicsCaptureItemInterop (Windows App SDK)](https://learn.microsoft.com/en-us/windows/windows-app-sdk/api/winrt/microsoft.graphics.capture.igraphicscaptureiteminterop)
- [Direct2D Overview](https://learn.microsoft.com/en-us/windows/win32/direct2d/direct2d-portal)
- [DirectComposition Overview](https://learn.microsoft.com/en-us/windows/win32/directcomp/directcomposition-portal)
- [Direct3D 11 graphics](https://learn.microsoft.com/en-us/windows/win32/direct3d11/atoc-dx-11-3)
- [Taskbar (Win32 apps) — TaskbarCreated](https://learn.microsoft.com/en-us/windows/win32/shell/taskbar)
- [High DPI Desktop Application Development on Windows](https://learn.microsoft.com/en-us/windows/win32/hidpi/high-dpi-desktop-application-development-on-windows)
- [User Interface Privilege Isolation (UIPI)](https://learn.microsoft.com/en-us/windows/win32/winmsg/user-interface-privilege-isolation)（注：本次抓取该 URL 返回 404/页面结构调整，事实依据搜索到的 Microsoft Learn 页面摘要与官方 Hooks 文档；P1 引用前建议再次核对最新链接）
- [Run and RunOnce Registry Keys](https://learn.microsoft.com/en-us/windows/win32/setupapi/run-and-runonce-registry-keys)
- [StartupTask Class](https://learn.microsoft.com/en-us/uwp/api/windows.applicationmodel.startuptask)

### 10.3 其他参考

- Windhawk 官方架构说明（`windhawk/ARCHITECTURE.md`）与全局注入/Hook 博客：<https://m417z.com/Implementing-Global-Injection-and-Hooking-in-Windows/>
- Windhawk Mod 页面：<https://windhawk.net/mods/macos-minimize-animation>
- Mod 作者/贡献者媒体仓库（仅 GIF，无源码）：<https://github.com/Potassiumuncher/MacOS-Animation-for-windows>

---
