# P1-E4：任务栏目标窗口定位与多环境兼容性验证报告

> 阶段：P1-E4（独立技术验证；不修改产品代码，不进入 E5）
> 基线：HEAD `65b1c75`（P1-E3.1 已提交推送）
> 前置文档：[P1_E4_DESIGN_AND_RISK.md](file:///G:/Github-Warehouse/Lumen%20Dock/docs/P1_E4_DESIGN_AND_RISK.md)（实验设计与风险分析，实验前编写）
> 先行探索（非正式验收，作为补充佐证）：`docs/P1_E4_TASKBAR_LOCALIZATION_REPORT.md`、`docs/P1_E4_TASKBAR_DECISION.md`、`experiments/e4-taskbar/out/e4.1-taskbar/`（UIA 评分/延迟/缓存/句柄先行测量）
> 正式原始数据：[experiments/e4-taskbar/out/e4.2-target-discovery/](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.2-target-discovery)
> 复现命令：`cd experiments/e4-taskbar && cargo build --bins && .\target\debug\e4-target-controller.exe`；统计脚本 `python verify_e4_stats.py`

---

## 1. 实验目标与范围

验证在 Windows 11 环境中，能否根据任务栏交互准确找到用户实际点击的目标窗口，并可靠获得对应 HWND、窗口边界与显示器信息；覆盖任务栏按钮↔窗口 HWND 映射、同应用多窗口、对齐/停靠布局、DPI 缩放、多显示器、UIA 延迟与稳定性、光标快速路径 vs UIA 对比、失败安全回退。

范围与边界：
- 仅独立技术验证；未开发动画引擎/Dock UI/安装器/自启动；未进行 Windows Hook；未修改 E1/E3 实现与产品代码。
- 未修改任何系统设置（显示分辨率、DPI 缩放、任务栏对齐/位置/自动隐藏、Explorer 未重启），因此相关多环境矩阵单元按实际条件标记 **BLOCKED**，不做推断性 PASS。
- 所有夹具窗口均为自建进程（`e4-window-fixture` 的独立 exe 副本），仅对自建单窗口夹具的按钮做了一次真实鼠标点击（安全断言通过后）；未操作任何用户已有窗口。

---

## 2. 测试机器和 Windows Build

| 项目 | 实测值 |
| :--- | :--- |
| 操作系统 | Microsoft Windows 11 专业版 |
| Build | 10.0.26300（`RtlGetVersion`：10.0.26300，x64） |
| 架构 | 64 位 |
| 权限 / 会话 | 普通用户、同一完整性级别、交互式桌面会话 |
| 测试工程 | `experiments/e4-taskbar/`（Rust，debug 构建；`windows-sys 0.101` + `windows 0.61`） |
| 新增二进制 | `e4-window-fixture.exe`（夹具窗口进程）、`e4-target-controller.exe`（E4 正式控制器） |

原始记录：`environment.csv`（13 行）。

---

## 3. DPI、显示器和任务栏配置

| 项目 | 实测值 | 状态 |
| :--- | :--- | :--- |
| 显示器数量 | **1**（`EnumDisplayMonitors`） | 真实环境验证 |
| 主显示器 | rect `0,0..1920,1080`；工作区 `0,0..1920,1032`；`primary=true`；DPI 96 | 真实环境验证 |
| 副任务栏 | 0 个 `Shell_SecondaryTrayWnd` | 真实环境验证 |
| 系统 DPI / 缩放 | 96 DPI = **100%**（`GetDpiForSystem`） | 真实环境验证 |
| 任务栏窗口 | `Shell_TrayWnd` hwnd `0x100D8` | 真实环境验证 |
| 任务栏矩形 | `0,1032..1920,1080`（1920×48，底部停靠） | 真实环境验证 |
| 任务栏 DPI | 96（`GetDpiForWindow`） | 真实环境验证 |
| 任务栏对齐 | 注册表 `TaskbarAl=0`（左对齐）；几何检测结论 `left`：应用按钮块 `left=55..right=803`、块中心 429 vs 屏幕中心 960 | 真实环境验证 |
| 任务栏自动隐藏 | `SHAppBarMessage(ABM_GETSTATE)=0` → `ABS_AUTOHIDE=false` | 真实环境验证 |
| 任务栏按钮几何 | 应用按钮宽 44px、高 48px、间距 44px（如 fixture 按钮默认 rect `539,1032..583,1080`，cx=561） | 真实环境验证 |
| 测试时任务栏应用按钮 | dump#1：共 25 个 UIA 元素，其中应用按钮 17 个（含用户已有应用 11 个 + 自建夹具 5 类 6 个按钮） | 真实环境验证 |

**多环境可用性结论**：本机仅有单显示器、100% 缩放、底部/左对齐/非自动隐藏任务栏 —— 因此 E4-B 居中/其他停靠/自动隐藏、E4-C 125–200% 缩放、E4-D 多显示器等矩阵为 **BLOCKED**（见 §9）。

---

## 4. 技术实现及 API 选择依据

### 4.1 夹具与窗口身份（`src/bin/e4-window-fixture.rs`）

- 单 UI 线程创建 1..N 个普通 Win32 顶层窗口（或 `--fullscreen` TopMost 无边框全屏窗口），全部关闭后退出。
- 控制器把夹具 exe 复制为不同文件名（`fixture-a.exe` / `fixture-b.exe` / `fixture-c.exe` / `fixture-x1.exe` / `fixture-x2.exe` / `fixture-o.exe` / `fixture-f.exe`），因 Win11 任务栏按钮 `AutomationId = "Appid: <exe 路径>"`，不同路径即不同任务栏「应用」分组；同一 `fixture-c.exe` 启动 2 个独立进程对应「同一应用多进程」。
- **窗口身份不以 PID 代表**：`WindowRec` 以 `HWND` 为唯一键，附 `pid/tid/title/class/exe_path/exe_stem/rect/iconic/visible/cloaked/monitor_index/dpi`（`src/target.rs`）。同进程多窗口时 PID 对应 2 个 HWND（实测 `pid_only_unique=false`），算法从不用 PID 选窗口。

### 4.2 窗口枚举与任务栏候选（`src/target.rs`，API 见括号）

- 任务栏候选窗口：`EnumWindows` → `IsWindowVisible` / `GetWindowTextLengthW` / `GetWindowLongW(GWL_EXSTYLE)` 排除 `WS_EX_TOOLWINDOW` / `GetWindow(GW_OWNER)==NULL`；字段取 `GetWindowRect`、`IsIconic`、`DwmGetWindowAttribute(DWMWA_CLOAKED=14)`、`GetWindowThreadProcessId`、`OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)+QueryFullProcessImageNameW`（已 `CloseHandle`）、`GetDpiForWindow`、`MonitorFromWindow`+`GetMonitorInfoW`+`shcore!GetDpiForMonitor`。
- 任务栏：`FindWindowW("Shell_TrayWnd")`、`GetWindowRect`、`GetDpiForWindow`、`HKCU\...\Explorer\Advanced\TaskbarAl`（`RegGetValueW`）、`SHAppBarMessage(ABM_GETSTATE)`；副任务栏 `EnumWindows` 匹配 `Shell_SecondaryTrayWnd`。
- 光标/坐标：`GetCursorPos`、`GetPhysicalCursorPos`、`SetThreadDpiAwarenessContext`（主线程 `PER_MONITOR_AWARE_V2`；对照线程 `UNAWARE`）；`MonitorFromWindow/MonitorFromPoint(MONITOR_DEFAULTTONEAREST)`；`WindowFromPoint`+`GetAncestor(GA_ROOT)`；`SetCursorPos`+`mouse_event`（仅真实任务栏点击测试）。

### 4.3 UIA 查询（复用 `src/uia.rs`）

- 专用 worker 线程 `COINIT_MULTITHREADED`；`CoCreateInstance(CUIAutomation8)` 失败回退 `CUIAutomation`；`ElementFromHandle(Shell_TrayWnd)` → `CreatePropertyCondition(ControlType=Button / ListItem)` → `CreateOrCondition` → `FindAll(TreeScope_Descendants)` → 读取 `CurrentName / CurrentBoundingRectangle / CurrentAutomationId / CurrentClassName / CurrentControlType / CurrentIsOffscreen`。
- 主线程仅通过通道收发；查询带 1500ms 超时（`recv_timeout`），超时后 worker 继续完成当前查询、响应丢弃，后续请求不受影响。分阶段计时 `find_all_ms` / `read_fields_ms` / `total_ms`。

### 4.4 目标解析（`src/target.rs`）

- 应用按钮判定：`ClassName` 含 `TasklistButtonAutomationPeer` 或 `AutomationId` 以 `Appid:` 开头。
- 匹配（**唯一性优先**）：
  1. **Appid 匹配**：按钮 `AutomationId`（`Appid:` 后）与目标窗口 `exe_path` 相等、或以其 exe basename 结尾、或（stem 长度 ≥4 时）包含 exe stem（兼容打包 AppId，如 `microsoft.windowsnotepad_...`）；若恰 1 个按钮 → `Unique(appid)`；>1 → `Ambiguous`；
  2. 弱回退：按钮 `Name` 含窗口标题（恰 1 个 → `Unique(title)`；>1 → `Ambiguous`）；
  3. 按钮 `Name` 含 exe stem（唯一 → `Unique(process_stem)`；>1 → `Ambiguous`；0 → `Unresolved`）。
- 按钮→窗口集合：`mapped_hwnds` = 任务栏候选中满足「Appid 匹配 / 名称含 exe stem / 名称含标题」的窗口；`group_shared = len>1` 表示同组多窗口（1:N）。
- 目标 X = 匹配按钮 `BoundingRectangle` 中心 `center_x`；**Ambiguous/Unresolved 绝不输出 X**（安全失败）。
- 优先级回退链：① 光标快速路径（`PtInRect(taskbar_rect, cursor)` → X=光标 X）→ ② UIA 目标解析（仅 Unique；Ambiguous 直接安全失败）→ ③ 有界缓存（TTL + 布局签名 `tb`+`rect`）→ ④ `Unresolved` 安全失败。
- 真实交互测试：仅对自建 `fixture-a` 单窗口按钮，在安全断言（`Name` 含 `fixture-a`、`mapped_hwnds==[A]`、`via==appid`、点击点位于该按钮 rect 内）通过后：先尝试 UIA `IUIAutomationInvokePattern`（回退 `LegacyIAccessible DoDefaultAction`），再执行真实鼠标点击（`SetCursorPos`+`mouse_event` 左键按下/抬起，结束后恢复原光标位置），观察 `IsIconic` 跳变。

### 4.5 不含 Mock 的说明

- 任务栏、窗口、UIA、光标/DPI/显示器均来自真实 Windows 桌面；唯一「合成」输入是 E4-F 的 `multiple_candidates_ambiguous`（在真实按钮列表上复制一个同 Appid 按钮以构造多候选）与 `monitor_layout_signature_change`（构造变化后的布局签名），均在原始数据与报告中明确标注为逻辑/合成测试。

---

## 5. 每项实验的执行步骤

| 步骤 | 内容 |
| :--- | :--- |
| 0 | 设置控制器线程 `PER_MONITOR_AWARE_V2`；枚举 OS build、显示器、任务栏（hwnd/rect/DPI/TaskbarAl/ABM_GETSTATE/副任务栏）写入 `environment.csv`；记录基线句柄/内存 |
| 1 | 创建夹具：A（`fixture-a.exe` 单窗口「E4-A Single Window」80,100,420×260）、B（`fixture-b.exe` 同进程 2 窗口「E4-B Multi One/Two」80/520,400）、C1/C2（`fixture-c.exe` 两独立进程「E4-C Proc One/Two」980,100/400）、X1/X2（`fixture-x1.exe`/`fixture-x2.exe`，同标题「E4-X Duplicate Title」80/520,700）；等待 1300ms 使任务栏按钮出现 |
| 2 | 启动 UIA worker（记录 init_ms）；首次冷查询并 dump 全部按钮（dump#1）→ `taskbar_buttons.csv`；枚举任务栏候选窗口（snapshot#1）→ `windows_snapshot.csv` |
| 3 | E4-A 映射：对 A、B1、B2、C1、C2、X1 运行 `AppIdFirst` 解析；对 X1 额外运行 `TitleOnly` 对照；写入 `mapping.csv`。随后最小化 A（`ShowWindow(SW_MINIMIZE)`，等 `IsIconic=true`）→ UIA 查询 + snapshot#2 + 映射 `minimized_A` → 恢复；再启动遮挡夹具 O（`fixture-o.exe`「E4-A Occluder」同位置置顶）→ `WindowFromPoint` 校验被遮挡 → UIA + snapshot#3 + 映射 `occluded_A` → 关闭 O |
| 4 | E4-A 真实交互：解析 A 按钮 → 安全断言 → 记录 UIA invoke 尝试（无状态变化）→ 真实鼠标点击按钮中心 (561,1056) 两次，分别验证 `normal→minimized`、`minimized→normal`，恢复光标；写入 `click_test.csv` |
| 5 | E4-B 布局：从按钮列表与任务栏 rect 计算对齐检测、按钮宽/间距、块位置；记录注册表/几何；启动 `fixture-f.exe --fullscreen`（TopMost 无边框 1920×1080）覆盖任务栏 → 记录 `WindowFromPoint`、`IsWindowVisible(taskbar)`、UIA 按钮数量/offscreen → 关闭后复核；写入 `layout.csv`；将居中/其他停靠/自动隐藏标 BLOCKED |
| 6 | E4-C DPI：记录系统/任务栏/窗口/显示器 DPI；PMv2 线程读 `GetWindowRect(A)`、UIA 按钮 rect（与任务栏 y 范围对照）、`GetCursorPos` vs `GetPhysicalCursorPos`；另起 `DPI_AWARENESS_CONTEXT_UNAWARE` 线程做同样读取对照；写入 `dpi.csv`；125/150/175/200 与跨 DPI 移动标 BLOCKED |
| 7 | E4-D 显示器：`MonitorFromWindow(A)`、`MonitorFromPoint`（窗口中心、(-100,-100)、(3000,500)）、`taskbar_rect` 是否在 monitor 内；写入 `monitor.csv`；多显示器矩阵标 BLOCKED |
| 8 | E4-E 性能：`uia_worker_init`(1)、`uia_cold`(1)、`uia_warm`(30)、`cursor_fast_path`(1000)、`window_enumeration`(50)、`uia_failure_fallback`(10：1ms 超时→缓存回退，每次间隔 400ms 让 worker 完成) 、`full_pipeline`(4 目标×5：枚举+UIA+解析)；写入 `performance.csv` |
| 9 | E4-F 故障恢复：空按钮列表、超时回退（光标内/缓存/无缓存）、失效任务栏元素（销毁的临时窗口 HWND 作任务栏句柄）、目标 HWND 销毁、快照后 HWND 变化、多候选歧义（复制按钮 + 真实列表 TitleOnly）、同组按钮 1:N、布局签名变化、无效任务栏 rect、安全失败后夹具状态检查；写入 `fault_recovery.csv` |
| 10 | 清理：关闭 UIA worker；对全部夹具窗口 `WM_CLOSE` 并等待进程退出（全部 `closed cleanly`）|

---

## 6. 原始测试数据

输出目录 `experiments/e4-taskbar/out/e4.2-target-discovery/`（未做汇总替换，保留每行原始记录）：

| 文件 | 内容 |
| :--- | :--- |
| `environment.csv` | 13 行环境枚举 + 基线句柄/内存 |
| `taskbar_buttons.csv` | 50 行：dump#1（25 按钮，基线夹具）、dump#2（25 按钮，最小化 A 后）；每行 name / automation_id / class_name / control_type / is_offscreen / rect / width / height / center_x |
| `windows_snapshot.csv` | 61 行：snapshot#1（20 窗口，7 夹具）、#2（20 窗口，A 为 `iconic=true`，最小化 rect `-32000,-32000..-31801,-31966`）、#3（21 窗口，含夹具 O 遮挡者） |
| `mapping.csv` | 9 行（E4-A 全部映射用例，22 列） |
| `click_test.csv` | 3 行（UIA invoke 尝试 + 真实鼠标点击最小化/恢复） |
| `layout.csv` | 16 行（13 verified / 3 BLOCKED） |
| `dpi.csv` | 19 行（14 verified / 5 BLOCKED） |
| `monitor.csv` | 12 行（7 verified / 5 BLOCKED） |
| `performance.csv` | 1112 行（E4-E 每样本一行） |
| `fault_recovery.csv` | 13 行（E4-F） |
| `e4-target-controller.log` | 完整运行日志 |
| `stats_summary.txt` | 独立 Python 脚本（`verify_e4_stats.py`）从原始 CSV 重算的统计 |

关键原始行摘录（`mapping.csv`）：

| case | target hwnd / pid / state | via | button（name / center_x / rect） | mapped_hwnds | included / wrong / group_shared / pid_only_unique | result |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| single_window_A | 0x190EBA / 33480 / visible | appid | `fixture-a.exe - 1 个运行窗口` / 561 / 539,1032..583,1080 | 0x190EBA | true / 0 / false / true | unique_perfect |
| same_process_B1 | 0x2A066E / 16140 / visible | appid | `fixture-b.exe - 2 个运行窗口` / 605 / 583,1032..627,1080 | 0x2A066E;0x1530692 | true / 0 / **true** / **false** | unique_group |
| same_process_B2 | 0x1530692 / 16140 / visible | appid | 同上 | 0x1530692;0x2A066E | true / 0 / true / false | unique_group |
| same_app_separate_process_C1 | 0x2B0348 / 34440 / visible | appid | `fixture-c.exe - 2 个运行窗口` / 649 / 627,1032..671,1080 | 0x2B0348;0xB051C | true / 0 / **true** / true | unique_group |
| same_app_separate_process_C2 | 0xB051C / 24836 / visible | appid | 同上 | 0xB051C;0x2B0348 | true / 0 / true / true | unique_group |
| duplicate_title_appid_X1 | 0x1B06B4 / 13388 / visible | appid | `fixture-x1.exe - 1 个运行窗口` / 693 / 671,1032..715,1080 | 0x1B06B4 | true / 0 / false / true | unique_perfect |
| duplicate_title_titleonly_X1 | 0x1B06B4 / 13388 / visible | none | — | - | false / 0 / false / true | unresolved_safe_fail（reason=no_title_match） |
| minimized_A | 0x190EBA / 33480 / **minimized** | appid | `fixture-a.exe - 1 个运行窗口` / 561 | 0x190EBA | true / 0 / false / true | unique_perfect（IsIconic=true） |
| occluded_A | 0x190EBA / 33480 / visible（被 O 覆盖） | appid | `fixture-a.exe - 1 个运行窗口` / 561 | 0x190EBA | true / 0 / false / true | unique_perfect（covered_by_own_occluder=true） |

`click_test.csv` 原始行：

| case | method | before | after | confirmed | elapsed_ms | note |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| invoke_single_A | uia_invoke | normal | normal | **false** | 137.52 | pattern=legacy_default_action; state_changed=false |
| mouse_click_single_A_minimize | mouse_click | normal | **minimized** | **true** | 247.71 | click_point=(561;1056); button_rect=539..1032;583..1080; safety_own_fixture=true |
| mouse_click_single_A_restore | mouse_click | minimized | **normal** | **true** | 249.71 | 同上 |

`fault_recovery.csv` 摘要（13 行完整见文件）：

| case | outcome | resolved | target_x | reason |
| :--- | :--- | :--- | :--- | :--- |
| uia_empty_result | safe_fail | false | — | unresolved reason=no_taskbar_button_matches_window |
| uia_timeout_fallback_cursor_in_taskbar | resolved | true | 561 | cursor_fast_path x=561 cursor=(561;1056) |
| uia_timeout_fallback_cache | resolved | true | 561 | cache_hit x=561 |
| uia_timeout_fallback_none | safe_fail | false | — | unresolved reason=uia_unavailable;no_cache |
| uia_taskbar_element_invalid | safe_fail | false | — | ElementFromHandle: 0x80040201（销毁 HWND） |
| hwnd_destroyed | safe_fail | false | — | target_hwnd_destroyed |
| hwnd_changed_during_query | safe_fail | false | — | target_hwnd_destroyed（快照过期） |
| multiple_candidates_ambiguous | safe_fail | false | — | ambiguous via=appid; candidates=2 |
| duplicate_title_titleonly | safe_fail | false | — | no_title_match |
| group_button_hwnd_ambiguous | safe_fail | false | — | ambiguous via=group_button_1_to_N; 2 hwnds |
| monitor_layout_signature_change | safe_fail | false | — | layout_changed_cache_invalidated（逻辑级） |
| invalid_taskbar_rect | safe_fail | false | — | uia_unavailable;no_cache |
| safe_fail_no_side_effects | — | true | — | 7 个夹具窗口状态均为 visible，未被误操作 |

`layout.csv` 关键原始行（16 行完整见文件）：`taskbar_edge=bottom`、`alignment_detected_from_geometry=left`、`button_width=44`、`button_spacing=min=44 max=44`、`app_buttons_block=left=55 right=803 center=429 screen_center=960`、`fullscreen_cover_top_at_taskbar_center=0xC0EA6 (fullscreen=0xC0EA6)`、`fullscreen_cover_taskbar_visible=true`、`fullscreen_cover_uia_buttons=total=27 app=17 offscreen=0`、`fullscreen_cover_after_close_top_at_taskbar=0x100D8`；`center_alignment`、`taskbar_dock_top_left_right`、`taskbar_autohide` = `not tested [BLOCKED]`。

`dpi.csv` 关键原始行：`system_dpi=96`、`taskbar_dpi=96`、`fixture_a_dpi=96`、`primary_monitor_dpi=96`、`scale_percent=100`、`pmv2_getwindowrect_fixture_a=80;100..500;360`、`pmv2_uia_button_rect_fixture_a=539;1032..583;1080 (inside taskbar=true)`、`pmv2_getcursorpos=1919;1079`、`pmv2_getphysicalcursorpos=1919;1079`、`unaware_getwindowrect_fixture_a=80;100..500;360`、`unaware_getcursorpos=1919;1079`、`unaware_getphysicalcursorpos=1919;1079`、`unaware_vs_pmv2_same_at_100pct=true`；`scale_125/150/175/200_percent`、`cross_dpi_window_move` = BLOCKED。

`monitor.csv` 关键原始行：`monitor_count=1`、`monitor_0=rect=0;0..1920;1080 work=0;0..1920;1032 primary=true dpi=96`、`monitor_from_window_fixture_a=monitor_Some(0)`、`monitor_from_point_window_center=monitor_Some(0)`、`monitor_from_point_neg100_neg100=monitor_Some(0)`、`monitor_from_point_3000_500=monitor_Some(0)`、`taskbar_rect_inside_monitor_0=true`；`dual_monitor` 等 5 项 = BLOCKED。

---

## 7. 准确率与性能统计

### 7.1 E4-A 目标识别准确率（真实环境验证）

| 指标 | 值 |
| :--- | :--- |
| 映射用例总数 | 9 |
| `unique_perfect`（单按钮精确对应单 HWND，含单窗口/最小化/遮挡/同标题 AppId） | 4（single_window_A、duplicate_title_appid_X1、minimized_A、occluded_A） |
| `unique_group`（同组多窗口 1:N，按钮正确映射到全部组内 HWND，含目标 HWND） | 4（B1、B2、C1、C2） |
| `unresolved_safe_fail`（TitleOnly 模式无法解析，安全失败不输出 X） | 1（duplicate_title_titleonly_X1） |
| **错误窗口选择（wrong_hwnd_count 总和）** | **0**（无独立缺陷） |
| 错误目标按钮（选错其他应用按钮） | **0** |
| 真实鼠标点击任务栏按钮验证（fixture-a 单窗口） | 最小化 `normal→minimized` ✅；恢复 `minimized→normal` ✅（各 ~248ms 含等待） |
| 同进程多窗口 PID 是否唯一 | `pid_only_unique=false`（B1/B2 同一 PID → 2 个 HWND）→ 证明 PID 不能代表窗口身份；算法以 HWND 为键并返回共享组按钮 + 2 个 mapped HWND |
| 同应用多进程 | C1/C2 两个 PID（34440/24836）共享同一 Appid → 1 个按钮 `fixture-c.exe - 2 个运行窗口`，mapped 2 个 HWND，按钮中心 cx=649 |

**多窗口目标识别结论**：单应用单窗口（含最小化、遮挡）与不同应用同标题场景：按钮级定位 100% 正确（4/4），真实点击验证正确；同组多窗口（同进程 2 窗 / 同应用 2 进程）：UIA 仅提供组按钮，按钮级目标正确（4/4）但窗口级为 1:N（不能从按钮区分单窗口），单窗口身份必须保持事件源 HWND；光标快速路径（任务栏点击）不依赖 UIA，点击坐标即目标。**全实验 0 次错误窗口选择。**

### 7.2 E4-E 定位性能（`performance.csv`，1112 行；全部 success，wrong_target=0）

| 方式 | 样本数 | min | p50 | p95 | p99 | max | mean | 成功率 | 错误目标 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| `uia_worker_init`（CoCreateInstance+线程） | 1 | 13.901 | 13.901 | 13.901 | 13.901 | 13.901 | 13.901 | 100% | 0 |
| `uia_cold`（首个查询，25 按钮） | 1 | 158.434 | 158.434 | 158.434 | 158.434 | 158.434 | 158.434 | 100% | 0 |
| `uia_warm` | 30 | 102.184 | **121.604** | 161.086 | 166.679 | 166.679 | 125.393 | 100% | 0 |
| `cursor_fast_path`（1000 次，单位 µs） | 1000 | 0.00 | **0.10** | 0.10 | 0.10 | 2.40 | 0.07 | 100% | 0 |
| `window_enumeration`（枚举+字段，20 窗） | 50 | 1.472 | **2.369** | 3.675 | 4.028 | 4.028 | 2.432 | 100% | 0 |
| `uia_failure_fallback`（1ms 超时→缓存） | 10 | 7.092 | 15.771 | 16.987 | 16.987 | 16.987 | 14.744 | 100% | 0 |
| `full_pipeline`（枚举+UIA+解析，4 目标×5） | 20 | 171.971 | **222.873** | 263.521 | 280.924 | 280.924 | 226.602 | 100% | 0 |

原始行示例：
- `uia_cold,0,158.434,buttons=25;find_all=69.18;read_fields=58.09;wait=159.01,true,false`
- `uia_warm,0,130.095,buttons=25;find_all=69.02;read_fields=56.37,true,false`
- `cursor_fast_path,0,0.002400,cursor=561;1056,true,false`
- `window_enumeration,0,2.552,windows=20,true,false`
- `uia_failure_fallback,0,7.092,timed_out=true;route=cache;x=Some(561),true,false`
- `full_pipeline,A#0,201.469,via=appid;button='fixture-a.exe - 1 个运行窗口';cx=561,true,false`

**对比结论**（准确性优先于速度，本实验所有路径错误目标均为 0）：
- 光标快速路径 0.10µs 级、窗口枚举 p50 2.37ms、UIA 热查询 p50 121.6ms / p95 161.1ms / p99 166.7ms / max 166.7ms、完整定位流水线 p50 222.9ms / max 280.9ms。
- UIA 路径耗时 100–280ms，**不可在 UI/Hook/Explorer 线程同步调用**；任务栏点击场景走光标快速路径（无需 UIA）；标题栏/快捷键触发时首帧不依赖目标，UIA 异步更新（与 P0 架构 §4 契约一致）。
- 超时回退（1ms 超时 → 缓存）p50 15.8ms（含 OS 定时器粒度），无错误目标。

### 7.3 E4-F 故障恢复统计（`fault_recovery.csv`，真实环境 + 2 项逻辑/合成）

- 安全失败用例（预期不输出目标 X）：`uia_empty_result`、`uia_timeout_fallback_none`、`uia_taskbar_element_invalid`、`hwnd_destroyed`、`hwnd_changed_during_query`、`multiple_candidates_ambiguous`、`duplicate_title_titleonly`、`group_button_hwnd_ambiguous`、`monitor_layout_signature_change`、`invalid_taskbar_rect` —— 共 10 项：全部 `resolved=false`、`target_x` 为空、`wrong=false`。
- 正确回退用例：`uia_timeout_fallback_cursor_in_taskbar` → x=561（正确）；`uia_timeout_fallback_cache` → x=561（正确）。
- 副作用检查：`safe_fail_no_side_effects` → 7 个夹具窗口状态均为 `visible`（未被误最小化/还原/操作）。
- 启动时 worker 超时不影响后续查询（控制器日志：timeout 后继续正常查询）。

---

## 8. 失败案例及复现步骤

> 说明：以下为「未能解析 / 无效果」的案例；**不存在错误窗口选择**。复现命令统一为：`cd experiments/e4-taskbar && cargo build --bins && .\target\debug\e4-target-controller.exe`（输出至 `out/e4.2-target-discovery/`）。

| # | 失败/限制案例 | 现象（原始数据） | 性质 | 复现要点 |
| :--- | :--- | :--- | :--- | :--- |
| F-01 | TitleOnly 模式无法定位（按钮名不含窗口标题） | `duplicate_title_titleonly_X1` → `unresolved_safe_fail (no_title_match)`；dump 中按钮名为 `fixture-x1.exe - 1 个运行窗口`（exe 名），不含标题 `E4-X Duplicate Title` | 算法约束（安全失败，无误选） | `mapping.csv` 该行；`taskbar_buttons.csv` dump#1 可见按钮 Name 为 exe 名 |
| F-02 | 两个应用同标题 | AppIdFirst 通过 Appid 唯一解析 X1 → `unique_perfect`；TitleOnly 无法区分（0 候选） | 已由 Appid 解决；TitleOnly 不可用 | 同上 + `windows_snapshot.csv` 两条同标题窗口 |
| F-03 | 多候选歧义（合成重复按钮） | `multiple_candidates_ambiguous` → `ambiguous via=appid`（2 候选），不输出 X，不随机选 | 安全失败（符合要求） | `fault_recovery.csv` 该行（日志中 `(dup)` 按钮） |
| F-04 | 同组按钮 1:N 无法推出唯一窗口 | `group_button_hwnd_ambiguous` → 2 个 HWND（`E4-B Multi One` / `Two`）；`same_process_B1/B2` 均 `unique_group` | 已知限制（P0 R-06）；组目标正确，单窗口身份需 HWND 事件源或光标点击 | `mapping.csv` B1/B2/C1/C2 行；`fault_recovery.csv` 该行 |
| F-05 | UIA InvokePattern / LegacyIAccessible 对 Win11 任务栏按钮无效果 | `invoke_single_A (uia_invoke)`：`LegacyIAccessible DoDefaultAction` 返回 ok，但 `state_changed=false`（窗口仍 normal） | 技术限制：InvokePattern 不可用（回退 Legacy），且调用不改变窗口状态；不能用于远程点击任务栏 | `click_test.csv` 第 1 行；随后真实鼠标点击两次均 confirmed=true |
| F-06 | 自定义 `fixture-c.exe` 第二次复制时文件被运行中进程锁定 | 首轮（`out/e4.2-target-discovery-run0-prev`）panic：`copy fixture exe failed: os error 32` | 实验脚本缺陷（已修复：已存在则复用副本 + 夹具 stdio 重定向 null） | `out/e4.2-target-discovery-run0-prev/e4-target-controller.log` |
| F-07 | UIA 返回空/超时/失效任务栏/销毁 HWND/查询中变化 | 均 `safe_fail`，无 X、无误操作 | 符合安全失败要求 | `fault_recovery.csv` 对应行 |
| F-08 | 真实显示器布局变化、多 DPI、多显示器、居中/其他停靠/自动隐藏 | 无法在本机验证 | **BLOCKED**（见 §9） | 无法在本环境复现；`layout.csv`/`dpi.csv`/`monitor.csv` 对应 BLOCKED 行 |

---

## 9. 未覆盖环境（按类别）

**A. 真实环境已验证（本机，Windows 11 10.0.26300）**
- E4-A：单窗口、同进程多窗口、同应用多进程、最小化、被自建窗口遮挡、同标题不同应用、真实鼠标点击任务栏按钮（自建单窗口夹具）。
- E4-B：单显示器底部/左对齐/非自动隐藏任务栏的几何与对齐检测；TopMost 全屏窗口覆盖任务栏时的观察（`IsWindowVisible(taskbar)=true`、UIA 仍返回 27 按钮/17 应用/0 offscreen、关闭后恢复）。
- E4-C：100% 缩放（系统/任务栏/窗口/显示器 DPI 均 96）；PMv2 与 Unaware 线程坐标读取一致（因 100% 下物理=逻辑）；`GetCursorPos` 与 `GetPhysicalCursorPos` 一致；UIA 按钮 rect 落在任务栏 y 范围（1032..1080）。
- E4-D：单显示器：`MonitorFromWindow`/`MonitorFromPoint`/`GetMonitorInfo` 一致性、任务栏 rect 在显示器内、负/越界点返回最近显示器。
- E4-E：全部 6 类路径（共 1112 样本，错误目标 0）。
- E4-F：空结果、超时回退三支、任务栏元素失效、HWND 销毁、HWND 查询中变化、多候选歧义、同组 1:N、无效 taskbar rect、安全失败无副作用。

**B. 仅自动化逻辑/合成验证**
- `multiple_candidates_ambiguous`（复制真实按钮构造歧义）与 `monitor_layout_signature_change`（构造变化布局签名使缓存失效）。

**C. 尚未覆盖 / 未验证**
- 「从不合并」任务栏设置下的按钮形态与同进程多按钮评分；任务栏合并设置变化。
- 其他系统语言（英文任务栏名）下的按钮名称与 Appid 行为。
- 其他 UWP/打包应用的 Appid 匹配（先行 E4.1 已测记事本 4/4，本正式矩阵未重复）。
- 真实显示器布局变化时的运行时行为（仅逻辑级签名失效）。

**D. 因硬件或系统环境无法验证（BLOCKED，本机为单显示器/100%/底部左对齐/非自动隐藏）**
- E4-B：居中对齐（需改 `TaskbarAl` + 重启 Explorer）、任务栏顶部/左侧/右侧停靠、自动隐藏（真正隐藏状态）。
- E4-C：125% / 150% / 175% / 200% 缩放、跨 DPI 显示器移动窗口、DPI 虚拟化（100% 下逻辑=物理，不可观察）。
- E4-D：双显示器、不同分辨率、每屏不同 DPI、主副屏位置变化、负坐标副显示器。

---

## 10. 技术风险与限制

| 编号 | 级别 | 说明 | 建议 |
| :--- | :--- | :--- | :--- |
| E4-R1 | P1（沿用 E4.1 已知） | UIA 初始化的句柄/内存驻留（先行 E4.1 实测：基线 117 → UIA init 167(+50) → 查询后 315 → 关闭 worker 后 309，仅 −6；Working Set 8.2→24.3 MiB）。初始化 +50 句柄已超 P0 空闲句柄 ≤120 目标 | 需 P2 架构决策（UIA 懒启动/按需生命周期或独立进程/修订预算）；本轮未改 P0 预算 |
| E4-R2 | P2 | UIA 查询 102–167ms（warm）/158ms（cold）/完整流水线 p50 223ms、max 281ms → 不能进入 UI/Hook/Explorer 线程；首帧不能等待 UIA | 保持 P0 架构：光标快速路径优先、UIA 后台线程 + 超时、首帧恒等变换、缓存 |
| E4-R3 | P2 | 任务栏按钮 `Name` 为 exe 名/本地化显示名（本机实测不含窗口标题），标题/进程名启发式不可用 | 必须以 `AutomationId = Appid:...` 为第一匹配；名称仅弱回退（且无法用于标题匹配） |
| E4-R4 | P2 | 同组多窗口（同进程或同应用多进程）任务栏合并为单按钮，1:N 映射；单窗口身份不能从 UIA 按钮推出 | 目标窗口身份始终用事件源 HWND；任务栏点击走光标快速路径；非点击触发在合并场景只到组按钮中心（已知限制，登记 R-06） |
| E4-R5 | P2 | 多显示器/混合 DPI/居中/其他停靠/自动隐藏均未在本机验证（BLOCKED） | 在具备双屏/可改缩放与任务栏设置的测试环境补测；在此之前不得宣称多环境兼容 |
| E4-R6 | P3 | UIA InvokePattern 在 Win11 任务栏按钮不可用（回退 LegacyIAccessible DoDefaultAction 返回成功但无效果） | 不要依赖 UIA Invoke 模拟任务栏点击；测试/自动化需真实鼠标点击 |
| E4-R7 | P3 | UIA 超时路径有 OS 定时器粒度影响（`recv_timeout(1ms)` 实测 ~7–17ms 返回） | 超时阈值应留余量（如 150–300ms 级），且回退不依赖超时精度 |

---

## 11. 最终结论

### 结论：**CONDITIONAL PASS**

**判定依据**：
- **核心目标（E4-A/E/E4-F）在真实环境验证通过**：任务栏按钮↔窗口映射在单窗口、同进程多窗口、同应用多进程、最小化、遮挡、同标题不同应用、真实鼠标点击 7 类场景下 **0 次错误窗口选择**；真实点击任务栏按钮可精确最小化/恢复对应 HWND（两次状态跳变均 confirmed）；性能 6 类路径（1112 样本）全部成功且错误目标 0；11 类故障/歧义用例均安全失败或正确回退，无副作用。
- **必须依赖 AppId 匹配而非标题/PID**：本机任务栏按钮名为 exe 名（不含窗口标题），TitleOnly 无法解析；同进程多窗口 PID 非唯一（`pid_only_unique=false`）；AppIdFirst 解析 8/8 可解析用例正确。
- **多环境兼容矩阵大部分 BLOCKED**：居中/其他停靠/自动隐藏、125–200% DPI、跨 DPI 移动、双显示器/不同分辨率/每屏 DPI/负坐标副屏 —— 因本机仅单显示器 100% 缩放且未修改系统设置，未验证，不能宣称 PASS。
- 另有沿用的 P1 已知问题（UIA 句柄/内存驻留超 P0 空闲句柄预算，需 P2 决策）与 2 个 P3 限制（UIA Invoke 无效、超时粒度）。

### 验收标准逐项

| 验收项 | 结果 | 验证方式 |
| :--- | :--- | :--- |
| E4-A 任务栏窗口映射（单窗口/同进程多窗口/同应用多进程/最小化/遮挡/同组多窗口） | **PASS**（9 用例，错误窗口选择 0，真实点击验证通过） | 真实环境验证 |
| E4-A 真实任务栏交互 | **PASS**（真实鼠标点击 normal→minimized→normal） | 真实环境验证 |
| E4-B 左对齐/底部布局坐标 | **PASS**（几何检测 left；按钮宽 44px、间距 44px、y 1032..1080；全屏覆盖观察一致） | 真实环境验证 |
| E4-B 居中 / 顶部左/右停靠 / 自动隐藏 | **BLOCKED**（需改系统任务栏设置 + Explorer 重启） | 因系统环境未验证 |
| E4-C 100% 缩放坐标/DPI API | **PASS**（系统/任务栏/窗口/显示器 DPI=96；PMv2 vs Unaware 一致；GetCursorPos=GetPhysicalCursorPos；UIA rect 在任务栏 y 范围） | 真实环境验证（100% 下逻辑=物理，缩放行为不可观察） |
| E4-C 125/150/175/200% / 跨 DPI 移动 | **BLOCKED** | 因系统环境未验证 |
| E4-D 单显示器 MonitorFromWindow/Point/GetMonitorInfo | **PASS** | 真实环境验证 |
| E4-D 双显示器/不同分辨率/不同 DPI/位置变化/负坐标副屏 | **BLOCKED** | 因硬件环境未验证 |
| E4-E 6 类路径性能（1112 样本） | **PASS**（成功率 100%，错误目标 0；UIA warm p50 121.6ms/p95 161.1ms/p99 166.7ms/max 166.7ms；光标 0.1µs；枚举 p50 2.37ms；回退 p50 15.8ms；全流水线 p50 222.9ms/max 280.9ms） | 真实环境验证 |
| E4-F 故障恢复 13 项 | **PASS**（10 项安全失败无 X；2 项正确回退；无副作用；2 项逻辑级） | 真实环境验证（+2 项自动化逻辑/合成） |
| 多窗口目标识别准确率 | **0 错误窗口选择**（无独立缺陷）；同组多窗口 1:N 为已知限制 | 真实环境验证 |

### 最终汇报（对应任务第 9 节问题）

1. **E4 是否达到验收标准**：**部分达到 → 整体 CONDITIONAL PASS**。核心任务栏目标定位（E4-A/E4-E/E4-F）在真实环境通过；多环境兼容（E4-B 多配置、E4-C 多缩放、E4-D 多显示器）为 BLOCKED，未达到可宣称 PASS 的覆盖度。
2. **哪些实验真实通过**：E4-A 全部映射与真实点击；E4-B 当前布局与全屏覆盖观察；E4-C 100% 缩放下 API/坐标一致性；E4-D 单显示器 API；E4-E 全部 6 类性能路径；E4-F 除真实显示布局变化外的全部故障恢复。
3. **哪些环境尚未验证**：居中对齐、任务栏顶部/左/右停靠、自动隐藏、125–200% DPI、跨 DPI 窗口移动、双显示器/不同分辨率/不同 DPI/主副屏位置变化/负坐标副屏、真实显示器布局变化、任务栏合并设置变化、其他系统语言、其他 UWP 打包应用。
4. **是否存在 P0/P1 缺陷**：**无 P0 缺陷**；**无错误窗口选择缺陷**；**P1 已知问题**：UIA 初始化 +50 句柄且释放后基本驻留，超出 P0 空闲句柄 ≤120 预算（E4.1 实测，需架构决策）；P2/P3：按钮名不含标题（必须 AppId 匹配）、同组多窗口 1:N 限制、UIA Invoke 对 Win11 任务栏按钮无效、多环境未验证。
5. **是否具备进入下一阶段的技术条件**：**核心链路具备（条件性）** —— 光标快速路径 + AppId 匹配 + 有界缓存 + 后台 UIA 线程/超时 + 安全失败已实测成立且 0 错选；进入下一阶段/正式开发前需在具备多显示器与可调整 DPI/任务栏设置的测试环境补测多环境兼容矩阵，并决策 UIA 句柄常驻的资源架构。
