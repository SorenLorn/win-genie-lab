# P1-E4.1 多环境补测与 UIA 生命周期架构决策报告

- 日期：2026-12-25
- 仓库：`SorenLorn/win-genie-lab`（工作区 `g:\Github-Warehouse\Lumen Dock`）
- 基线 HEAD：`65b1c75`（`P1-E3.1: Fix capture experiment validity and re-verify PrintWindow/WGC`），分支 `main`
- 结论：**CONDITIONAL PASS**（部分环境项 BLOCKED；架构建议为方案 B 但受句柄预算条件约束，见第 5、6 节）
- 严格约束遵守情况：未修改正式产品代码（`crates/`、产品 `src/` 无改动）；未改变定位协议；未新增 IPC；未进入 E5；未开始动画引擎；未提交/推送；所有系统设置已修改并逐项验证恢复。

关联文档：

- ADR：[P1_E4_1_UIA_LIFECYCLE_ARCHITECTURE_ADR.md](file:///G:/Github-Warehouse/Lumen%20Dock/docs/P1_E4_1_UIA_LIFECYCLE_ARCHITECTURE_ADR.md)
- E4 正式报告（未改动）：[P1_E4_TASKBAR_TARGET_DISCOVERY_REPORT.md](file:///G:/Github-Warehouse/Lumen%20Dock/docs/P1_E4_TASKBAR_TARGET_DISCOVERY_REPORT.md)
- E3.1 报告（已提交基线）：`65b1c75`

---

## 1. 基线冻结（Part 1）

### 1.1 Git 状态

- 当前分支：`main`；HEAD：`65b1c75`；`git merge-base --is-ancestor 65b1c75 HEAD` 为 **True**。
- 工作区在 E4.1 开始前即有 4 个未提交的 E4 文档与 `experiments/e4-taskbar/` 未跟踪目录（E4 阶段产物，未获提交指示）；E4.1 开始前 `git diff --stat` 为空（无已跟踪文件改动）。
- E4.1 全过程未修改任何已跟踪文件；新增内容全部为未跟踪文件（见第 8 节）。

### 1.2 已核实 E4 结论（只读核对，不重跑）

- E4 正式结论：**CONDITIONAL PASS**；无 P0 缺陷；P1 为 UIA 句柄驻留导致空闲句柄超预算（≤120）；P2/P3 为多环境 BLOCKED、1:N 分组限制、UIA 延迟 100–280ms 不可同步调用、任务栏按钮名称不含窗口标题、UIA Invoke 无效、超时计时器粒度。
- 原始数据核对（`experiments/e4-taskbar/out/e4.2-target-discovery/`）：
  - `mapping.csv`：9 个用例，错选 HWND 计数 `wrong_sum=0`；结果分布 `unique_perfect:4`、`unique_group:4`、`unresolved_safe_fail:1`。
  - `performance.csv`：1112 行，成功 1112，错选 0；E4 报告记录 UIA 热查询 p50 121.604ms / p95 161.086ms、光标快速路径 p50 0.10µs、窗口枚举 p50 2.369ms、完整管线 p50 222.873ms。
  - E4 报告、设计文档、E4 原始数据未修改、未重跑。

### 1.3 依赖限制

E3/E4 无会阻断 E4.1 的 P0 问题。E3.1 遗留的 Electron/WinUI/cloaked/持久 WGC 限制不影响本阶段的坐标/定位与 UIA 生命周期实验。E2 Explorer 重启限制仅影响 E2 Hook 验收；本阶段独立执行 Explorer 重启，已记录过程与恢复（第 4 节）。

---

## 2. 多环境补测结果（Part 2）

测试环境：Windows 11 Pro Build 26300、单显示器 `H24F8`（`\\.\DISPLAY1`）、1920×1080、100% DPI（96）、左对齐底部任务栏、简体中文系统。测试程序：`e4-env-probe`（`experiments/e4-taskbar/src/bin/e4-env-probe.rs`），重测：`e4-center-retest`（`src/bin/e4-center-retest.rs`）、HWND 重用：`e4-hwnd-reuse`（`src/bin/e4-hwnd-reuse.rs`）、诊断：`e4-quick-uia`（`src/bin/e4-quick-uia.rs`）。

原始数据目录：[experiments/e4-taskbar/out/e4.3-multienv](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.3-multienv)。所有结论均来自真实桌面执行；未使用模拟数据。

### 2.1 汇总矩阵

| 矩阵项 | 结果 | 状态 | 关键证据 |
| :--- | :--- | :--- | :--- |
| DPI 100% | GetDpiForSystem=96；monitor DPI=96；taskbar `GetDpiForWindow`=96；`GetCursorPos`==`GetPhysicalCursorPos`；UIA 按钮物理坐标 → 光标中心点 → 快速路径命中同一 x | **PASS** | `dpi.csv`、`layout.csv` baseline_left |
| DPI 125% | 未执行：系统缩放需交互式设置/注销；SDK 26100 `DISPLAYCONFIG_DEVICE_INFO_TYPE` 无 GET/SET_DPI_SCALE；`PerMonitorSettings` 键不存在 | **BLOCKED** | `dpi.csv`、`monitor.csv` 说明 |
| DPI 150% | 同上 | **BLOCKED** | `dpi.csv` |
| DPI 200% | 同上 | **BLOCKED** | `dpi.csv` |
| 任务栏左对齐 | 应用按钮块 55..671，块中心 363，屏幕中心 960（偏移 -597）；fixture 按钮 627..671；AppId 匹配成功；快速路径 649 命中按钮 | **PASS** | `layout.csv` baseline_left / left_restored |
| 任务栏居中对齐 | 应用按钮块 675..1291，块中心 983，屏幕中心 960（偏移 +23）；AppId 匹配成功；重测按钮 895..939 中心 (917,1056)，光标 (917,1056) → `fast_x=917` 命中，`WindowFromPoint=MSTaskSwWClass (root=Shell_TrayWnd)` | **PASS**（含共享桌面光标竞争说明，见 2.4） | `layout.csv` center_bottom、`center_retest.csv` |
| 任务栏自动隐藏 | 隐藏态：矩形 `0;1078..1920;1126`、工作区 `0;0..1920;1080`，UIA 返回 **0 个元素**（无错误），定位安全失败 `unresolved`、`wrong_target=false`；光标移至底部触发条 (960,1079) 后 151.3ms 滑出恢复矩形 `0;1032..1920;1080`，UIA 23 元素（14 应用按钮），AppId 匹配与快速路径正常；恢复后 `ABM_GETSTATE=0`、矩形/工作区恢复 | **CONDITIONAL PASS**（隐藏态 UIA 无元素，需悬停/等待；无错选） | `layout.csv` autohide_hidden/revealed/restored、`auto_hide_notes.csv`、`env_snapshots.csv` |
| 单显示器 | 1 显示器 `0;0..1920;1080`，工作区 `0;0..1920;1032`；`QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS)` 活跃路径=1（`src=\\.\DISPLAY1; target=H24F8`）；次级任务栏=0 | **PASS** | `monitor.csv`、`env_snapshots.csv` |
| 不同分辨率（单显示器） | `ChangeDisplaySettingsExW` 临时切换（dwFlags=0）：1600×900@60 与 1280×720@60 均成功；任务栏矩形、工作区、UIA 按钮块随分辨率变化，AppId 匹配与快速路径正常；恢复 1920×1080@180 成功 | **PASS** | `resolution.csv`、`env_snapshots.csv` |
| 双显示器 | 仅 1 条物理显示路径（`QueryDisplayConfig` active paths=1；`EnumDisplayMonitors=1`；次级任务栏=0）；未安装虚拟显示驱动，未改动硬件 | **BLOCKED** | `monitor.csv`、`e4-env-probe.log` |
| 双屏不同分辨率 | 需第二块显示器；单屏分辨率切换已在 `resolution.csv` 单独验证，不能冒充双屏 | **BLOCKED** | `monitor.csv` |
| 双屏不同 DPI | 需第二块显示器 + 系统 DPI 缩放（注销）；两者均不可执行 | **BLOCKED** | `monitor.csv` |
| 负坐标 | 单显示器原点为 (0;0)，无左/上侧显示器，无法产生负虚拟桌面坐标 | **BLOCKED** | `monitor.csv` |

### 2.2 任务栏左对齐与分辨率切换细节

| 状态 | 分辨率/模式 | 任务栏矩形 | 主显示器矩形/工作区 | 应用按钮块 | 偏移（块中心-960） | 结果 |
| :--- | :--- | :--- | :--- | :--- | ---: | :--- |
| baseline_left | 1920×1080@180 | `0;1032..1920;1080` | `0;0..1920;1080` / work `0;0..1920;1032` | 55..671（14 个应用按钮，总 23 元素） | -597 | AppId 匹配；按钮 `627..671`；光标/物理 `649;1056`；`fast_x=649` 命中；`wrong=false` |
| res_1600x900 | 1600×900@60（test=0, apply=0） | `0;852..1600;900` | `0;0..1600;900` / work `0;0..1600;852` | 55..671 | -745（相对新屏幕中心 800） | 按钮就绪 95.7ms；AppId 匹配；fast path ok |
| res_1280x720 | 1280×720@60（test=0, apply=0） | `0;672..1280;720` | `0;0..1280;720` / work `0;0..1280;672` | 55..671 | -295（相对新屏幕中心 640） | 按钮就绪 123.8ms；AppId 匹配；fast path ok |
| resolution_restored | 1920×1080@180（apply=0） | `0;1032..1920;1080` | `0;0..1920;1080` / work `0;0..1920;1032` | — | — | 与 baseline 一致 |
| left_restored（Explorer 重启后） | 1920×1080@180 | `0;1032..1920;1080` | 同上 | 55..671（23 元素/14 应用） | -597 | UIA 就绪 4043.4ms/5 次；AppId 匹配；重测按钮 `275..319` 中心 (297,1056) fast=297 命中 |

说明：任务栏分辨率变化与 Explorer 重启后，UIA 按钮块左边界保持 55（左对齐、100% DPI），按钮宽度 44px，fixture 按钮位置随运行应用/固定项顺序变动（属正常任务栏排序）。定位逻辑依赖 AppId 与按钮矩形，不依赖固定坐标。

### 2.3 自动隐藏细节

- `SHAppBarMessage(ABM_SETSTATE, lParam=ABS_AUTOHIDE)` 返回 1；`ABM_GETSTATE=1`；任务栏矩形由 `0;1032..1920;1080` 变为 `0;1078..1920;1126`（滑出屏幕下方 46px，仅 2px 位于 1080p 屏幕内），工作区扩展为全屏 `0;0..1920;1080`。
- 隐藏态（光标移至 960,420 等待 900ms）：UIA 返回 **0 个 Button/ListItem 元素**（`total_button_elements=0`），查询无错误；本地解析得到 `unresolved`、`wrong_target=false`（安全失败，没有错选）。
- 光标移至 `(960,1079)` 底部触发条后，任务栏矩形在 **151.3ms** 内回到 `0;1032..1920;1080`；UIA 恢复 23 元素/14 应用按钮；fixture 按钮 `627..671`，AppId 匹配，`fast_x=649` 命中。
- 恢复 `SHAppBarMessage(ABM_SETSTATE, lParam=ABS_ALWAYSONTOP)` 返回 1；`ABM_GETSTATE=0`（与 baseline 相同）；矩形/工作区恢复；`autohide_restored` 探测正常（23 元素/14 应用，`fast_x=649` 命中）。
- 结论：自动隐藏隐藏态下 UIA 树为空（0 元素且无错误），与 Explorer 重启就绪前的行为一致。定位链路必须把"0 元素"视为"不可见/未就绪"并安全失败或等待悬停，不能当作"无目标应用"。

### 2.4 居中对齐与重测说明（重要）

- `TaskbarAl=1` 写入成功；通过 `taskkill /F /IM explorer.exe` + WMI 启动新 `explorer.exe` 生效；新任务栏 PID 11100，`TaskbarAl=1`，矩形 `0;1032..1920;1080`。
- 居中几何：应用按钮块 **675..1291**，块中心 **983**，屏幕中心 960，偏移 **+23**（对比左对齐偏移 -597），确认任务栏按钮块整体居中；UIA 返回 23 元素/14 应用按钮，AppId 匹配成功。
- 首次 `e4-env-probe` 的 `center_bottom` 探测中，`SetCursorPos(873,1056)` 返回后 `GetCursorPos` 读到 `(1272;700)`（光标被外部输入/其它进程移走），导致 `fast_x=none`、`fast_ok=false`，**并非坐标/快速路径算法错误**。随后写入 `e4-center-retest` 进行 3 次尝试：
  - `center_bottom` attempt #1：按钮 `895..939`，中心 `(917,1056)`，`SetCursorPos=1`，读回 `(917,1056)`，`fast_x=917`、`fast_ok=true`、`WindowFromPoint=MSTaskSwWClass`（root `Shell_TrayWnd`）；
  - attempt #2：读回 `(921,1058)`（仍在漂移），`fast_x=921`、`fast_ok=false`（外部移动）；
  - attempt #3：读回 `(917,1056)`，`fast_x=917`、`fast_ok=true`。
  - 同一重测中 `left_restored` attempt #1：按钮 `275..319`，中心 `(297,1056)`，读回 `(297,1056)`，`fast_x=297`、`fast_ok=true`。
- 说明：本机为共享交互桌面，测试期间真实光标被用户/其它常驻程序移动（`center_retest.log` 中 baseline/left attempt #2/#3 也出现光标偏离设定点）。这也验证了"快速路径必须基于事件时刻光标位置做按钮矩形边界校验"的必要性：当光标落到相邻位置（如 677,1043）时，`wrong_target` 被正确标为 `true`，不会误判命中。居中布局的坐标、AppId 匹配与快速路径在光标稳定时均验证通过，因此该项判为 **PASS（含输入竞争说明）**。
- 恢复：`TaskbarAl=0` + 重启 Explorer；新任务栏 PID 29108，随后重测恢复为 PID 35472 / HWND `0xA0658`，`TaskbarAl=0`，矩形 `0;1032..1920;1080`；左对齐按钮块恢复 55..671（偏移 -597）。

### 2.5 DPI 与多显示器 BLOCKED 依据

- **DPI 125% / 150% / 200%**：Windows 11 系统缩放通过"设置 → 显示 → 缩放"交互式应用并提示注销生效；Win32 SDK 10.0.26100 `wingdi.h` 中 `DISPLAYCONFIG_DEVICE_INFO_TYPE` 仅定义到 `SET_WCG_STATE=17`，不含公开的 GET/SET_DPI_SCALE；`HKCU\Control Panel\Desktop\PerMonitorSettings` 键不存在；`WindowMetrics\AppliedDPI=120` 为历史值，非活动缩放（实时 `GetDpiForSystem=96`）。为避免注销终止当前会话（会中断实验与用户会话），未强制改注册表/缩放；因此 125%/150%/200% 全部标记 **BLOCKED**，不以模拟/进程级 DPI 感知切换冒充系统缩放。
- **双屏 / 混合 DPI / 负坐标**：`QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS)` 活跃路径=1（`\\.\DISPLAY1 → H24F8`），`EnumDisplayMonitors=1`，`Shell_SecondaryTrayWnd=0`，主显示器原点 (0;0)；未安装虚拟显示驱动、未改硬件；负坐标需左侧/上方显示器才能产生。全部标记 **BLOCKED**。
- 单显示器不同分辨率已通过临时 `ChangeDisplaySettingsExW` 实测（见 2.2），此项不等同于双屏不同分辨率。

---

## 3. UIA 生命周期架构对比结果（Part 3）

详见 ADR：[P1_E4_1_UIA_LIFECYCLE_ARCHITECTURE_ADR.md](file:///G:/Github-Warehouse/Lumen%20Dock/docs/P1_E4_1_UIA_LIFECYCLE_ARCHITECTURE_ADR.md)。核心实测结论（原始数据在 [out/e4.3-uia-lifecycle](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.3-uia-lifecycle)）：

| 维度 | 方案 A（按需创建/释放） | 方案 B（专用 MTA worker 复用 `IUIAutomation`） |
| :--- | :--- | :--- |
| 查询延迟 p50 / p95 / p99 (ms) | A1 线程版：50.355 / 58.856 / 79.280（n=30）；A2 同线程：49.498 / 55.431 / 60.805（n=30） | 热态：49.992 / 56.029 / 57.026（n=30）；长跑 300 次：51.293 / 64.890 / 68.245 |
| `CoCreateInstance` 开销 | 0.109–0.143ms p50 | 每个 worker 一次（独立进程冷启动 9–23ms） |
| 错误率 | 0/30（A1），0/30（A2） | 0/30 热态，0/300 长跑 |
| 句柄（UIA 加载后） | 基线 95 → 首次查询 189；释放并 `CoUninitialize` 后仍 187（+92 常驻） | UIA 已加载基线 187 → worker 启动 188 → 热态/长跑恒 190（300 次无增长）；关闭后 197→194 |
| 内存（WS / Private） | 基线 7.43 / 1.10MiB → 首次 16.84 / 2.36 → 释放后 16.98 / 2.48MiB | 17.02 / 2.52 → 长跑 300 次 17.25 / 2.77MiB（+0.05MiB）；关闭后 17.51 / 2.74MiB |
| 超时能力 | A2 不可超时（阻塞调用线程）；A1 可抛弃线程但线程/COM 继续存活至返回 | 调用方超时返回（1ms 请求实测 4.5–11.8ms 返回），worker 继续执行；连续 5 次超时导致下次查询积压 215ms |
| 阻塞调用线程 | A2 阻塞；A1 在线程内阻塞 | 不阻塞（自旋探测最大间隔 0.051–0.114ms） |
| 跨线程约束 | A1 独立线程天然隔离；A2 仅同线程 | 必须严格同线程；原始指针跨线程四组合均"成功"（无护栏，属未定义行为） |
| Provider 失效 | element 失效 0x80040201；每次查询重新取 element 即可 | 同左；`IUIAutomation` 跨 Explorer 重启后仍可查询新任务栏（旧 HWND 报 0x80040201，新 HWND 成功） |
| 挂起风险 | A1 永久挂起会泄漏线程/COM；A2 卡死调用线程 | 永久挂起会阻塞后续查询（需看门狗+worker 重建） |

架构建议：**推荐方案 B**（严格单线程所有权、显式超时、空结果重试、任务栏身份变化失效、看门狗重建 worker、绝不在查询外缓存 `IUIAutomationElement`）；**不选择方案 A**（延迟相同、不能减少常驻句柄、超时/挂起隔离更差）。**同时明确**：进程内 UIA 使用带来的约 +92 个常驻句柄（95→187）与 +9.4MiB WS 无法由 A/B 任一方案消除；若 P0 空闲句柄 ≤120 为硬门槛，则两种方案均不可接受，应暂缓最终架构决策或先做资源预算/进程隔离决策。

---

## 4. 实验过程、系统恢复与原始数据索引

### 4.1 过程说明与失败运行保留

- 第一次 `e4-env-probe` 运行（`out/e4.3-multienv-run1-prev/`，保留未删）存在两类缺陷：CSV 中矩形字符串含逗号导致列错位；Explorer 重启后立即查询时任务栏按钮尚未填充（返回 0），导致中心/恢复探测误判。该次数据不作为结论依据。
- 在修正后重跑期间，曾取消承载第一次运行的 PowerShell 任务；由于第一次运行将 `explorer.exe` 作为子进程启动，任务树终止连带结束了桌面 shell（`Shell_TrayWnd` 消失）。随后通过 WMI `Win32_Process.Create` 恢复 shell（PID 9784），并修改 `e4-env-probe`：重启 shell 改为经 WMI 启动（脱离实验进程树），同时增加 `wait_for_buttons` 轮询就绪（最长 15s）。
- 正式数据来自第二次 `e4-env-probe`（`out/e4.3-multienv/`，exit=0，35s）及后续 `e4-center-retest`（exit=0，26s）、`e4-hwnd-reuse`（exit=0）。第二次运行记录显示：Explorer 重启后 UIA 按钮就绪耗时 6488.1ms/5 次尝试（恢复左对齐 4043.4ms/5 次）；重测为 5019.7ms/4 次与 5110.4ms/5 次。
- 测试前用户已打开的资源管理器窗口 `G:\deepseek-harness\dsh-mari-skin-dev`（run1 记录，run2 开始时已不在）在全部实验后已通过 WMI `explorer.exe` 重新打开并确认存在（资源管理器 PID 5580，标题 `dsh-mari-skin-dev - 文件资源管理器`）。
- 最终进程检查：无 `e4-*` / `fixture-*` 残留；Shell `explorer.exe` PID 35472 正常运行；用户文件夹窗口存在。`final_state_check.txt` 记录：`taskbar_al=0`、`taskbar_hwnd=0xA0658`、`taskbar_rect=0;1032..1920;1080`、`taskbar_dpi=96`、`screen=1920x1080`、`per_monitor_settings=False`。

### 4.2 系统设置恢复验证

`restore_verification.csv`（run2）：

| 项 | 修改前 | 修改后 | restored |
| :--- | :--- | :--- | :---: |
| `TaskbarAl` | Some(0) | Some(0) | true |
| 自动隐藏状态（ABM_GETSTATE） | Some(0) | Some(0) | true |
| 显示分辨率 | 1920×1080@180 | 1920×1080@180 | true |
| 任务栏矩形 | `0;1032..1920;1080` | `0;1032..1920;1080` | true |
| 显示器数量 | 1 | 1 | true |
| Explorer 任务栏存在 | true | true | true |
| 用户资源管理器窗口 | run2 开始时记录=0（窗口已在 run1 后关闭） | 实验后手动重开并验证存在 | true（人工补验，见 4.1） |

`env_snapshots.csv` 按顺序记录 baseline → autohide_set/hidden/revealed/restored → res_1600x900/res_1280x720/resolution_restored → center_aligned/center_restored → final_restored。

### 4.3 原始数据索引

| 文件 | 内容 |
| :--- | :--- |
| `out/e4.3-multienv/env_snapshots.csv` | 10 个关键时刻的环境快照（任务栏 HWND/矩形/可见性/状态位/DPI、TaskbarAl、显示器矩形/工作区/DPI、系统 DPI、Explorer PID） |
| `out/e4.3-multienv/layout.csv` | baseline_left、autohide_hidden/revealed/restored、center_bottom、left_restored 的 UIA 元素统计、按钮块几何、AppId 匹配、光标/物理坐标、快速路径与 wrong_target |
| `out/e4.3-multienv/resolution.csv` | 1600×900 / 1280×720 切换与恢复的 CDS 返回值、实际模式、任务栏/显示器矩形、按钮块、匹配与快速路径 |
| `out/e4.3-multienv/dpi.csv` | 100% 实测与 125/150/200% BLOCKED 说明 |
| `out/e4.3-multienv/monitor.csv` | 单屏、DisplayConfig 活跃路径、次级任务栏、双屏/混合 DPI/负坐标 BLOCKED 及单屏分辨率结论 |
| `out/e4.3-multienv/auto_hide_notes.csv` | 自动隐藏设置、悬停恢复（151.3ms）、恢复的记录 |
| `out/e4.3-multienv/explorer_restart.csv` | 重启前后任务栏 HWND/PID、旧 HWND 查询、新 HWND 首次查询、按钮就绪、缓存 element 失效、跨重启 `IUIAutomation` 与新建对象、恢复记录 |
| `out/e4.3-multienv/center_retest.csv` / `center_retest.log` | 居中/左对齐 3 次光标与快速路径重测（含光标漂移记录） |
| `out/e4.3-multienv/restore_verification.csv` | 恢复验证表 |
| `out/e4.3-multienv/final_state_check.txt` | 实验结束后的独立 PowerShell 状态核对 |
| `out/e4.3-multienv/e4-env-probe.log` | 环境探测全过程日志 |
| `out/e4.3-multienv-run1-prev/` | 第一次无效运行（保留，不作结论依据） |
| `out/e4.3-uia-lifecycle/lifecycle_planA.csv` | Plan A1/A2 30 次逐查询耗时、创建/查询/读字段拆分、错误 |
| `out/e4.3-uia-lifecycle/lifecycle_planB.csv` | Plan B 30 次热查询 + 300 次长跑逐次数据 |
| `out/e4.3-uia-lifecycle/resources_planA.csv` / `resources_planB.csv` | 句柄、WS、Private Bytes 采样 |
| `out/e4.3-uia-lifecycle/worker_shutdown.csv` | 关闭 worker 前后及 1.5s 后的资源 |
| `out/e4.3-uia-lifecycle/lifecycle_faults.csv` | 1ms 超时/恢复、连续超时积压、无效 HWND、已销毁 fixture HWND、故障后正常查询 |
| `out/e4.3-uia-lifecycle/blocking_probe.csv` | 调用线程自旋最大间隔 3 次试验 |
| `out/e4.3-uia-lifecycle/element_invalidation.csv` | 持有 element 随窗口关闭失效、销毁 HWND 查询、新窗口正常 |
| `out/e4.3-uia-lifecycle/hwnd_reuse.csv`、`hwnd_reuse_multi.csv`、`hwnd_reuse_multi.log` | 进程内窗口销毁/重建与 40 次 HWND 重用探测（0 次重用） |
| `out/e4.3-uia-lifecycle/cross_thread.csv` | MTA/STA 创建 × MTA/STA 调用（未封送原始指针）探测 |
| `out/e4.3-uia-lifecycle/stats_summary.txt`、`e4-uia-lifecycle.log` | 汇总统计与全过程日志 |
| `experiments/e4-taskbar/verify_e4_1_stats.py` | 只读校验/汇总脚本，可由原始 CSV 重新计算第 2/3 节数值 |

---

## 5. 建议与待决事项

1. **UIA 生命周期**：采用 ADR 中的方案 B 架构（专用 MTA worker、调用方超时、看门狗重建、空结果重试、任务栏身份校验、不缓存 element）。
2. **待决：句柄预算**：进程内 UIA 使句柄常驻增加约 92（95→187）且 `CoUninitialize`/worker 关闭不回收；若 P0 空闲句柄 ≤120 为硬门槛，需先决定接受预算修订或将 UIA 移出进程，否则应暂缓最终架构决策。
3. **待决：任务栏隐藏/重建语义**：自动隐藏隐藏态与 Explorer 重启后 4–6.5s 内 UIA 返回 0 元素且无错误；定位链路需按"未就绪/不可见"重试退避或安全失败，不能误判为无目标。
4. **未解决验证缺口**：DPI 125/150/200、双屏/混合 DPI/负坐标、真实 provider 永久挂起、-hours 级长时间资源趋势、HWND 重用（0 次命中）仍需在具备条件后补测（BLOCKED 不被视为通过）。

---

## 6. 最终状态

- **P1-E4.1 总体：CONDITIONAL PASS**。
  - 已完成并通过：基线冻结与 E4 数据核对；单屏/分辨率切换/左对齐/居中对齐/自动隐藏（带隐藏态限制）实测；系统设置恢复验证；UIA 生命周期 A/B 对比（延迟、资源、超时、失效、Explorer 重启、非阻塞、跨线程、HWND 销毁）。
  - BLOCKED：DPI 125%/150%/200%、双屏、双屏不同分辨率/混合 DPI、负坐标（证据与原因已记录，未模拟）。
  - 条件性项：自动隐藏隐藏态 UIA 为空（安全失败，需重试/悬停）；中心对齐的快速路径在共享桌面光标漂移下出现外部污染，重测在光标稳定时通过；架构建议方案 B 受句柄预算条件约束。
- 未修改任何正式产品代码；未改变定位协议；未新增 IPC；未进入 E5；未提交/推送。

---

## 7. 变更文件与 Git Diff 说明

E4.1 未产生任何已跟踪文件的修改，`git diff --stat` 为空。`git status --short`（E4.1 完成后）：

```
?? docs/P1_E4_DESIGN_AND_RISK.md
?? docs/P1_E4_TASKBAR_DECISION.md
?? docs/P1_E4_TASKBAR_LOCALIZATION_REPORT.md
?? docs/P1_E4_TASKBAR_TARGET_DISCOVERY_REPORT.md
?? experiments/e4-taskbar/
```

其中 E4.1 新增/更新的文件（均位于未跟踪的 `experiments/e4-taskbar/` 或新增文档）：

- 文档（新增）：
  - `docs/P1_E4_1_UIA_LIFECYCLE_ARCHITECTURE_ADR.md`
  - `docs/P1_E4_1_ENVIRONMENT_AND_ARCHITECTURE_REPORT.md`
- 实验代码（新增/更新）：
  - `experiments/e4-taskbar/Cargo.toml`（新增 bin 注册与 `Win32_Devices_Display` feature；该文件整体处于未跟踪目录）
  - `experiments/e4-taskbar/src/uia_direct.rs`（新增：按需创建/直接查询/缓存 element 读取辅助）
  - `experiments/e4-taskbar/src/bin/e4-uia-lifecycle.rs`（新增：Plan A/B 生命周期实验）
  - `experiments/e4-taskbar/src/bin/e4-env-probe.rs`（新增：多环境探测）
  - `experiments/e4-taskbar/src/bin/e4-center-retest.rs`（新增：居中/左对齐光标重测）
  - `experiments/e4-taskbar/src/bin/e4-hwnd-reuse.rs`（新增：HWND 销毁/重用探测）
  - `experiments/e4-taskbar/src/bin/e4-quick-uia.rs`（新增：诊断辅助）
  - `experiments/e4-taskbar/verify_e4_1_stats.py`（新增：只读汇总校验脚本）
- 原始输出（新增）：
  - `experiments/e4-taskbar/out/e4.3-uia-lifecycle/`（14 个文件，见 4.3）
  - `experiments/e4-taskbar/out/e4.3-multienv/`（14 个文件，见 4.3）
  - `experiments/e4-taskbar/out/e4.3-multienv-run1-prev/`（保留的第一次无效运行）

未改动：`crates/` 及产品代码、E4 文档与 `out/e4.2-target-discovery/`、`out/e4.1-taskbar/`、E3/E3.1 产物、`docs/P1_E4_*.md` 既有文件。
