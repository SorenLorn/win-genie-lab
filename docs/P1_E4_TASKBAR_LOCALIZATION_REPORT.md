# P1-E4：任务栏图标定位验证报告（UIA + 光标快速路径）

> **先行探索（非正式验收报告）**：本文件为正式 E4 任务说明下达前的探索性子研究（UIA 评分/延迟/缓存/句柄）；正式验收报告见 [P1_E4_TASKBAR_TARGET_DISCOVERY_REPORT.md](file:///G:/Github-Warehouse/Lumen%20Dock/docs/P1_E4_TASKBAR_TARGET_DISCOVERY_REPORT.md)（数据目录 `out/e4.2-target-discovery/`）。

> 阶段：P1-E4（独立实验，不修改产品代码、不进入 E5）
> 对应 P0 条款：[P0_TECHNICAL_RESEARCH.md](file:///G:/Github-Warehouse/Lumen%20Dock/docs/P0_TECHNICAL_RESEARCH.md) §2.5 / [P0_ARCHITECTURE_PROPOSAL.md](file:///G:/Github-Warehouse/Lumen%20Dock/docs/P0_ARCHITECTURE_PROPOSAL.md) §4 TaskbarLocator / [P0_PERFORMANCE_BUDGET.md](file:///G:/Github-Warehouse/Lumen%20Dock/docs/P0_PERFORMANCE_BUDGET.md) §4.1、H5 / [P0_RISK_REGISTER.md](file:///G:/Github-Warehouse/Lumen%20Dock/docs/P0_RISK_REGISTER.md) R-05/R-06/R-21
> 前序结论：P1 原型（P1_EXPERIMENTS.md §3.4）UIA 准确率 3/4，本地化匹配失败（记事本 0 分），延迟 83–272ms，首次动画回退到任务栏中心。

## 一、执行摘要

| 项目 | 结果 |
| :--- | :--- |
| **总体结论** | **CONDITIONAL PASS** |
| 任务栏 / 显示器枚举 | **PASS** — Shell_TrayWnd 找到（rect 0,1032..1920,1080，48px，DPI 96，TaskbarAl=0 左对齐，autohide=false，1 显示器，0 副任务栏） |
| UIA 任务栏按钮枚举 | **PASS** — 20–21 个元素/次；应用按钮可经 `ClassName=Taskbar.TaskListButtonAutomationPeer` 或 `AutomationId="Appid: …"` 识别 |
| 定位准确率 — baseline（P0 2.5 启发式） | **FAIL** — 已完成查询 20/25=80.0%；非合并单窗口 10/14=71.4%（记事本中文按钮名 0/4）；未达 H5 ≥95% |
| 定位准确率 — improved（+AutomationId `Appid` 匹配） | **PASS** — 25/25=100%；非合并单窗口 14/14=100%（含记事本 4/4）；误差 0px（按钮宽 44px） |
| UIA 查询延迟 | 冷查询 311ms（find_all 217ms + read_fields 54ms，init 10ms）；59 次成功查询 p50 **147ms** / p95 324ms / p99 413ms / max 413ms；warm_30 p50 132ms — **远超 20ms，不可在 UI/Hook 线程同步调用** |
| 线程隔离 / 超时 | **PASS（设计有效）** — 专用 worker 线程；UIA 运行 127–324ms 期间调用线程忙等最大间隔 **0.907ms**；timeout=1ms 于 5.64ms 返回后 worker 仍可用 |
| 光标快速路径 | **PASS** — 光标在任务栏 rect 内 → 直接取光标 X（0.1–0.5µs）；模拟点击偏移 ±20px ≤ 按钮宽 44px；光标在任务栏外 → 不命中快速路径，回退 UIA/缓存 |
| 定位缓存 | **PASS** — 命中均耗 0.73µs；布局签名变化失效；TTL 过期失效；上限 2 淘汰至 2 项 |
| 同进程多窗口 / 重复标题 | 任务栏合并为单按钮 `e4-controller.exe - N 个运行窗口`，UIA 无法区分单窗口（仅能定位到组按钮中心）；单窗口精准定位需依赖光标快速路径 |
| 资源占用 | UIA 初始化 +50 句柄 / +3.75MB WS；~60 次查询后 +148 句柄 / +13MB WS；worker 关闭后仅 −6 句柄 / −0.02MB WS → **UIA/COM 占用在释放后仍基本驻留**；初始化后句柄 167 已超 P0 空闲 ≤120 目标 |
| 未验证 / BLOCKED | 多显示器/副任务栏、竖向/侧边任务栏、自动隐藏、非 100% DPI 任务栏、Explorer 重启后的缓存失效实测、其他系统语言、UWP 打包应用（除记事本） |

**最终结论：CONDITIONAL PASS** —— 任务栏定位链路（UIA + 光标快速路径 + 缓存）验证可行；但必须采用 **AutomationId（Appid）增强匹配**（baseline 启发式未达 H5 95%），UIA 必须异步后台线程 + 超时，且 UIA 的驻留资源需在架构上处理。

---

## 二、测试环境

| 项目 | 值 |
| :--- | :--- |
| 操作系统 | Microsoft Windows 11 专业版 10.0.26300 (Build 26300, x64) |
| 显示器 | 1 台，主显示器 `0,0..1920,1080`，工作区 `0,0..1920,1032` |
| 任务栏 | `Shell_TrayWnd` hwnd=0x100D8；rect `0,1032..1920,1080`（1920×48, 底部停靠）；DPI 96（100%）；`TaskbarAl=0`（左对齐）；`SHAppBarMessage(ABM_GETSTATE)` 状态 0（非自动隐藏）；副任务栏 0 个 |
| 权限 | 普通用户、同一完整性级别 |
| 实验工程 | `experiments/e4-taskbar/`（独立 Cargo 项目，debug 构建，`windows-sys 0.101` + `windows 0.61` UIA/COM） |
| 最终输出目录 | [out/e4.1-taskbar/](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.1-taskbar) |
| 首轮迭代（已修正的探针/句柄泄漏问题） | [out/e4.1-taskbar-run1-prev/](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.1-taskbar-run1-prev)（保留作对比，不用于结论） |

任务栏按钮几何（UIA 实测）：应用按钮宽 **44px**、高 48px，间距 44px，左起 x=55（开始按钮 74px 后）；记事本按钮 `539..583`（cx=561）；自建窗口按钮 `495..539`（cx=517）。本节及后续「容差」以按钮宽度 44px 作为 P0 H5「误差 ≤ 图标宽度」的保守上界（实际图标宽约 24px，±20px 偏移亦 ≤ 24px）。

---

## 三、实验设计

### 3.1 UIA 查询器（`src/uia.rs`）

- 专用 worker 线程（`COINIT_MULTITHREADED`）持有 `IUIAutomation`（优先 `CUIAutomation8`，失败回退 `CUIAutomation`）；主线程通过通道收发请求/响应，**不直接调用任何 UIA API**。
- 每次查询：`ElementFromHandle(Shell_TrayWnd)` → `CreatePropertyCondition(ControlType == Button)` 与 `ListItem` → `CreateOrCondition` → `FindAll(TreeScope_Descendants)` → 读取每个元素的 `CurrentName / CurrentBoundingRectangle / CurrentAutomationId / CurrentClassName / CurrentControlType / CurrentIsOffscreen`。
- 分阶段计时：`find_all_ms`、`read_fields_ms`、`total_ms`。
- 超时：主线程 `recv_timeout`；超时后 worker 仍继续完成当前查询（响应被丢弃），不影响后续请求。

### 3.2 评分（baseline vs improved）

- **baseline**（P0 2.5 启发式）：名称与标题完全相同 +1000；否则标题与名称包含 +500；名称包含进程名（stem）+400；浏览器别名 +900；标题中长度 ≥4 的词出现在名称中 +50/词；名称含 start/search/task view/widgets（含中文 开始/搜索/任务视图/小组件）-500。仅在 `ClassName` 含 `TaskListButtonAutomationPeer` 或 `AutomationId` 以 `Appid:` 开头 的应用按钮中取最高分（score>0）。
- **improved**：baseline + 若按钮 `AutomationId`（小写）包含进程 stem（如 `Appid: Microsoft.WindowsNotepad_8wekyb3d8bbwe!App` 含 `notepad`；`Appid: G:\…\e4-controller.exe` 含 `e4-controller`）则 **+600**。
- 真值（GT，独立于评分）：指定 `hint`（记事本用系统任务栏可见标签「记事本」）→ 窗口标题包含 → 进程 stem 包含，依次查找任务栏按钮。

### 3.3 测试用例

| 用例 | 窗口/标题 | 说明 |
| :--- | :--- | :--- |
| `A_single` | 自建窗口 A「E4 Taskbar Alpha」（单窗口） | 10 次查询 |
| `A_with_B_same_process` / `B_with_B_same_process` | A + B「E4 Taskbar Beta」同进程两窗口 | 各 3 次（观察合并行为） |
| `A_with_duplicate_title` / `C_duplicate_title` | A + B + C（C 标题同 A）同进程三窗口 | 各 2 次 |
| `notepad_file_title` | 自行启动 `notepad.exe` 打开临时 txt；加载后标题 `e4_taskbar_localization.txt - Notepad`；任务栏按钮 `记事本 - 1 个运行窗口` | 4 次（复现原型本地化失败场景） |
| `synthetic_prototype_en_title_notepad` | 不额外查询，用记事本按钮快照回放原型标题 `使用说明.txt - Notepad` | 评分回放 1 次 |

### 3.4 光标快速路径 / 缓存 / 资源

- 光标快速路径：`PtInRect(taskbar_rect, cursor)` → 目标 X = 光标 X；否则不命中（走 UIA/缓存）。用模拟点击点测试（按钮中心、中心 ±20px、任务栏外）。
- 缓存：`HashMap<HWND,(x, layout_signature, inserted_ms)>`，上限 128，布局签名 = `tb=<hwnd>;rect=<l,t,r,b>`，TTL。测试：命中延迟（1000 次平均）、布局签名变化失效、TTL=1ms 过期、上限=2 插入 3 项淘汰。
- 资源：`GetProcessHandleCount` + `GetProcessMemoryInfo` 在 4 个阶段采样。

---

## 四、结果

### 4.1 任务栏按钮枚举（`taskbar_buttons.csv`，4 次 dump）

| dump | 时机 | 按钮总数 | 应用按钮数 | 备注 |
| :--- | :--- | :--- | :--- | :--- |
| 1 | A 创建后 | 20 | 11 | 含 `e4-controller.exe - 1 个运行窗口`(cx=517) |
| 2 | A+B | 20 | 11 | `e4-controller.exe - 2 个运行窗口`(cx=517) — **同进程窗口合并为一个按钮** |
| 3 | A+B+C | 20 | 11 | `e4-controller.exe - 3 个运行窗口`(cx=517) |
| 4 | 记事本打开后 | 21 | 12 | 新增 `记事本 - 1 个运行窗口`(cx=561, `Appid: Microsoft.WindowsNotepad_8wekyb3d8bbwe!App`) |

- 系统托盘按钮类为 `SystemTray.*`、开始按钮类为 `ToggleButton`，与 `TaskListButtonAutomationPeer` 明确区分。
- Win32 应用任务栏按钮的 `AutomationId` 为 `Appid: <exe 路径或 AppId>`（如 `Appid: G:\…\e4-controller.exe`、`Appid: Microsoft.WindowsNotepad_8wekyb3d8bbwe!App`、`Appid: Microsoft.Windows.Explorer`）。
- 按钮 `Name` 为本地化显示名 + ` - N 个运行窗口`（+ `已固定`）。

### 4.2 定位准确率（`accuracy.csv`）

| 用例 | 查询次数 | baseline | improved |
| :--- | :--- | :--- | :--- |
| A_single（非合并单窗口） | 10 | 10/10 | 10/10 |
| A_with_B_same_process | 3 | 3/3 | 3/3 |
| B_with_B_same_process | 3 | 3/3 | 3/3 |
| A_with_duplicate_title | 2 | 2/2 | 2/2 |
| C_duplicate_title | 2 | 2/2 | 2/2 |
| notepad_file_title（非合并单窗口） | 4 | **0/4** | **4/4** |
| synthetic_prototype_en_title_notepad（评分回放） | 1 | 0/1 | 1/1 |
| **合计（已完成查询）** | **25** | **20/25 (80.0%)** | **25/25 (100%)** |
| **非合并单窗口（H5 口径）** | **14** | **10/14 (71.4%)** | **14/14 (100%)** |

- 所有 accurate 命中的 `error_px = 0`（预测即按钮中心，按钮宽 44px，容差 44px，≤ 图标宽 24px 亦成立）。
- **本地化失败复现**：记事本打开文件后窗口标题 `e4_taskbar_localization.txt - Notepad`（英文后缀），任务栏按钮名 `记事本 - 1 个运行窗口`，进程 stem `notepad`：
  - baseline 得分 0（名称不含标题/进程，标题词也不在名称中）→ 无预测（0/4），与 P1 原型记录一致；
  - improved 匹配 `AutomationId = Appid: Microsoft.WindowsNotepad_8wekyb3d8bbwe!App`（含 `notepad`）→ 得分 **600**，4/4 命中；
  - 原型标题回放（`使用说明.txt - Notepad`）：baseline 0 分失败、improved 600 分命中。
- 自建窗口 baseline 命中依赖进程名 +400；improved 命中得分 1000（进程名 +400 与 Appid +600）。
- 同进程多窗口/重复标题被任务栏合并为单一按钮（`- N 个运行窗口`），两者都只能定位到组按钮中心（cx=517）；该场景下「单窗口精准定位」UIA 无法提供——需光标快速路径。

### 4.3 UIA 查询延迟（`uia_latency.csv`，59 次成功查询 + 1 次刻意超时）

| 口径 | n | min | p50 | p95 | p99 | max | mean |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| 全部成功查询 total_ms | 59 | 89.17 | **146.98** | 323.92 | 412.63 | 412.63 | 167.33 |
| warm_30（连续 30 次） | 30 | 97.74 | **132.17** | 228.10 | 323.92 | 323.92 | 146.15 |
| find_all_ms | 59 | — | 76.25 | 219.29 | — | 229.92 | — |
| read_fields_ms | 59 | — | 54.19 | 102.91 | — | 183.45 | — |

- 冷查询（进程首个 UIA 查询）：`total=311.20ms`（`find_all=216.53ms`，`read_fields=54.20ms`）；worker 初始化（`CoCreateInstance`）`10.08ms`。
- **结论**：UIA 单次查询 89–413ms，始终 >> 20ms 门槛 → **绝不能在 UI/Hook/Explorer 线程同步执行**；必须专用线程 + 超时 + 缓存/光标快速路径，且首帧不依赖目标位置（P0 架构 §4 已如此要求）。
- 超时路径：`timeout=1ms` 调用于 **5.64ms** 返回超时；400ms 后再次查询成功（262.72ms）→ worker 未受超时影响。

### 4.4 线程隔离（不阻塞调用线程）

- 使用忙等探针（`try_recv` + `spin_loop`，不做 sleep）在 UIA worker 执行期间轮询 30 次查询：调用线程相邻迭代最大间隔 **0.907ms**（vs 查询耗时 98–324ms）→ 调用线程在 UIA 工作期间持续运行、未被阻塞。
- 对比：若同步调用，调用线程每次会被阻塞 89–413ms（远超 20ms 门槛与 P0 Hook 阻塞上限）。
- 说明：首轮运行用 5ms `recv_timeout` 计时得到 20.56ms 最大间隔，那是 Windows 15.6ms 定时器粒度所致，已改为忙等探针（最终数据采用忙等结果）。

### 4.5 光标快速路径（`cursor_fastpath.csv`）

| 用例 | 光标 | in_taskbar | route | pred_x | gt_center | err(px) | 按钮宽 | accurate | 耗时 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| click_at_button_center | (517,1056) | true | cursor_fast_path | 517 | 517 | 0 | 44 | true | 0.40µs |
| click_center_minus_20px | (497,1056) | true | cursor_fast_path | 497 | 517 | 20 | 44 | true | 0.50µs |
| click_center_plus_20px | (537,1056) | true | cursor_fast_path | 537 | 517 | 20 | 44 | true | 0.20µs |
| cursor_outside_taskbar | (400,300) | false | fallback_uia_or_cache | 517（缓存/UIA） | 517 | 0 | 44 | true | 0.10µs |

- 光标在任务栏矩形内立即得到目标 X（亚微秒级），误差 = |光标 X − 按钮中心|；±20px 模拟偏移 ≤ 按钮宽 44px（也 ≤ 图标宽 24px 的 20/24 边界内）。
- 光标在任务栏外正确地不命中快速路径，走 UIA/缓存回退。

### 4.6 定位缓存（`cache.csv`）

| 用例 | 结果 |
| :--- | :--- |
| 命中延迟（1000 次 lookup 平均） | **0.73µs**（cached_x=517） |
| 布局签名变化（taskbar hwnd/rect 变化） | lookup → `None`（失效） |
| TTL=1ms，5ms 后 | lookup → `None`（过期） |
| 上限=2，插入 3 项 | len = 2（有界淘汰） |

- 缓存命中延迟（~0.7µs）远低于 UIA 查询（~100–400ms），恢复/重复操作应优先使用缓存（TTL + 布局签名失效；Explorer 重启/任务栏或 DPI 变化时清空）。

### 4.7 资源占用（`resources.csv`）

| 阶段 | 句柄 | Working Set (bytes) | Private Bytes (bytes) |
| :--- | :--- | :--- | :--- |
| baseline_before_uia | 117 | 8,609,792 (8.21 MiB) | 1,351,680 (1.29 MiB) |
| after_uia_init（worker 启动） | **167 (+50)** | 12,369,920 (+3.59 MiB) | 1,908,736 (+0.53 MiB) |
| after_queries（~60 次查询 + 4 次 dump） | **315 (+148)** | 25,505,792 (+16.1 MiB) | 4,018,176 (+2.54 MiB) |
| after_uia_shutdown（worker 退出 + `CoUninitialize`） | **309 (−6)** | 25,485,312 (−0.02 MiB) | 3,948,544 (−0.07 MiB) |

- UIA 初始化即 +50 句柄；查询期间继续累积到 +198；worker 退出并 `CoUninitialize` 后仅释放 6 个句柄、约 20KB WS → **UIA/COM 的句柄与内存占用在释放后仍基本驻留进程**（与 P1 原型「UIA 初始化后常驻 +90 句柄」观察一致）。
- 初始化后句柄 167 已超过 P0 空闲句柄 ≤120 目标（即使以 release daemon 约 90 为基线，+50 亦超 120）。需架构决策：UIA 仅按需/短时启用、或把 UIA 查询放到可回收的独立进程/次进程，或在 P2 重新评估 UIA 常驻成本。
- 说明：首轮实验因 `OpenProcess` 未 `CloseHandle` 导致句柄曲线被污染，已修复后重跑；最终数据为修复后结果（`e4.1-taskbar-run1-prev` 为修复前记录）。

### 4.8 清理行为

- 自建窗口关闭 `confirmed=true`；记事本通过 `WM_CLOSE` 正常关闭；所有 UIA worker 正常退出 `CoUninitialize`；进程退出码 0，无崩溃/挂起。

---

## 五、P0 门槛核验

| P0 条款 | 要求 | 结果 | 判定 |
| :--- | :--- | :--- | :--- |
| H5 任务栏定位准确率（非合并单窗口，误差 ≤图标宽度） | ≥95% | baseline 10/14 = **71.4%** ❌；improved（AutomationId Appid）14/14 = **100%** ✅；误差 0px（按钮宽 44px）、光标 ±20px ≤ 44px | baseline 未达标；**improved 达标** |
| H5 UIA 不阻塞 UI 线程 >20ms | 不允许 | 专用 worker 线程：调用线程忙等最大间隔 **0.907ms**；UIA 查询本身 89–413ms（不在 UI/Hook 线程执行） | **达标（架构满足）** |
| 4.1 Explorer Hook 线程 `T_hold` ≤5ms，禁止在 Hook 中做 UIA/PrintWindow | ≤5ms | E4 验证 UIA 不可同步调用（89–413ms）；E2 已验证 Hook 仅做轻量操作 | 与既有设计一致 |
| 光标快速路径（任务栏点击） | 点击时目标 X 准确、首帧不依赖 UIA | 任务栏 rect 内直取光标 X，0.1–0.5µs，模拟点击误差 0–20px ≤ 44px | **达标** |
| 缓存（命中延迟 / 失效） | 命中 ≤5ms 级 | 0.73µs；布局变化/TTL/上限均正确 | **达标** |
| P0 空闲句柄 ≤120（参考） | 空闲预算 | UIA 初始化 +50 句柄（117→167），释放后基本驻留 | **未达标，需架构处理** |

---

## 六、仍未验证 / BLOCKED 项目

1. **多显示器 / 副任务栏**（`Shell_SecondaryTrayWnd`）：本机仅 1 显示器（`secondary_taskbar_count=0`）→ 未验证（BLOCKED）。
2. **任务栏停靠左/上/右、自动隐藏、垂直任务栏**：本机为底部水平 + 非自动隐藏 → 未验证（BLOCKED）。
3. **非 100% DPI / 多屏混合 DPI**：本机任务栏 DPI=96（100%）→ 与 P1 原型（125% 缩放）场景不同，未覆盖高 DPI（BLOCKED）。
4. **Explorer 重启后的缓存失效实测**：E2 中 Explorer 重启为 BLOCKED；E4 仅对布局签名变化做了逻辑级验证，未实际重启 Explorer（BLOCKED）。
5. **其他系统语言**（英文任务栏名 / 英文标题混合）：仅中文系统 + 中文/英文标题混合场景。
6. **UWP/打包应用**：除记事本（Win11 打包版，命中 `Appid: Microsoft.WindowsNotepad_…!App`）外未覆盖其他 UWP。
7. **任务栏合并设置变化**（从不合并 / 任务栏满时合并）：本机 Win11 默认按进程合并（同进程 N 窗口合并为 1 按钮）；未测试「从不合并」时是否产生同进程多按钮及其评分。
8. **Explorer 繁忙/无响应时 UIA 行为**：未模拟 Explorer 卡死；本次观察到查询 89–413ms 波动，但未测试超时极端情况。
9. **UIA 长时驻留/1000 次以上查询的资源曲线**：仅 ~60 次查询 4 个采样点。

---

## 七、问题与建议

| 编号 | 级别 | 说明 | 建议 |
| :--- | :--- | :--- | :--- |
| E4-01 | P1 | baseline（P0 2.5 启发式）本地化场景失败（记事本 0/4），H5 非合并单窗口仅 71.4% | 采用 **AutomationId（`Appid:`）匹配**（进程 stem / exe 名）+ 名称评分组合；本次 improved 100% |
| E4-02 | P1 | UIA 查询 89–413ms，绝不可同步调用；首帧不能等 UIA | 架构已要求专用 worker 线程 + 超时 + 首帧恒等变换后异步更新；配合光标快速路径（任务栏点击）与缓存（≥0.7µs 命中） |
| E4-03 | P1 | UIA 释放后句柄/内存基本驻留（init +50 句柄；+160/13MB 后关闭仅释放 6 个股柄）| 需在 P2 决策：UIA 懒启动且动画后释放？独立进程？接受超 P0 句柄预算并修订？ |
| E4-04 | P2 | 同进程多窗口/重复标题被任务栏合并，UIA 只能定位到组按钮中心 | 已知限制：单窗口精准目标依赖光标快速路径（任务栏点击）；非任务栏触发（标题栏/键盘）在合并场景只能目标到组按钮中心；记录到风险登记册 |
| E4-05 | P2 | 本机任务栏配置单一（单屏、底部、100% DPI、左对齐、非自动隐藏、中文） | 多显示器/高 DPI/其它停靠边/自动隐藏/其它语言 标记 BLOCKED，后续在对应环境补测 |
| E4-06 | P2 | 未测 Explorer 重启后的实际缓存清空与重新定位 | 结合 E2（Explorer 重启 BLOCKED），后续补测 |

---

## 八、原始数据与复现

- 代码：[experiments/e4-taskbar/](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar)（`src/main.rs`、`src/controller.rs`、`src/taskbar.rs`、`src/uia.rs`、`src/test_window.rs`）
- 最终数据：[out/e4.1-taskbar/](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.1-taskbar)
  - `environment.csv`（12 项环境枚举）
  - `taskbar_buttons.csv`（4 次 dump，共 81 行：name/automation_id/class_name/control_type/rect/width/center_x）
  - `accuracy.csv`（25 次查询 × baseline/improved = 50 行）
  - `uia_latency.csv`（60 行：cold、accuracy、warm_30、dump、timeout_1ms、after_timeout）
  - `cursor_fastpath.csv`（4 行）
  - `cache.csv`（4 行）
  - `resources.csv`（4 阶段）
  - `e4-controller.log`（完整日志）
- 复现：`cd experiments/e4-taskbar && cargo run`
- 中间记录：`out/e4.1-taskbar-run1-prev/`（首轮：修复 gap 探针/句柄泄漏前）
- 所有统计均由原始 CSV 计算；未删除失败/超时样本。

---

## 九、结论

**CONDITIONAL PASS**

- 任务栏定位链路可行：UIA 枚举任务栏应用按钮、光标快速路径、有界缓存、超时与线程隔离均经实测验证；采用 AutomationId（`Appid`）增强匹配后，非合并单窗口准确率 **14/14 = 100%**（误差 0px，容差 44px），满足 H5 ≥95%。
- UIA 查询延迟 89–413ms，必须专用线程异步执行 + 超时（本次验证调用线程未被阻塞 >1ms、超时路径 5.64ms 返回）；任务栏点击场景由光标快速路径（0.1–0.5µs）覆盖首帧目标。
- 遗留问题：baseline 启发式本地化失败（必须升级为 AutomationId 匹配）；UIA 释放后句柄/内存驻留（初始化 +50 句柄超 P0 空闲 ≤120 目标）；同进程多窗口合并场景 UIA 无法区分单窗口；多显示器/非默认任务栏配置/Explorer 重启/其他语言未验证（BLOCKED）。
