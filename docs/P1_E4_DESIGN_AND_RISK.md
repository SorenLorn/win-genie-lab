# P1-E4 实验设计和技术风险分析

> 阶段：P1-E4（任务栏目标窗口定位与多环境兼容性验证）
> 产出前置文档：本文件在实验实施之前编写；正式报告见 [P1_E4_TASKBAR_TARGET_DISCOVERY_REPORT.md](P1_E4_TASKBAR_TARGET_DISCOVERY_REPORT.md)
> 基线：HEAD `65b1c75`（P1-E3.1 已提交推送、CONDITIONAL PASS）

## 一、执行前只读检查结论

1. **Git**：分支 `main`，HEAD `65b1c75`，`65b1c75` 在历史中（`git merge-base --is-ancestor` 为真）；工作区仅有上一轮 E4 先行探索文件（`docs/P1_E4_TASKBAR_LOCALIZATION_REPORT.md`、`docs/P1_E4_TASKBAR_DECISION.md`、`experiments/e4-taskbar/`），无既有代码改动需保护。
2. **既有文档**：`docs/P1_EXPERIMENTS.md`（P1 总体计划与原 UIA 原型问题）、`docs/P1_E1_FINAL_REVIEW.md`（E1 收尾）、`docs/P1_E3_CAPTURE_RELIABILITY_REPORT.md` / `docs/P1_E3_CAPTURE_DECISION.md`（E3.1 复验结论），以及 P0 的 §2.5（任务栏定位）、§4 TaskbarLocator、§4.1/H5（性能与验收门槛）、R-05/R-06/R-21（风险）。
3. **已有可复用设施**：
   - `experiments/e4-taskbar/`：UIA 专用 worker 线程（`uia.rs`，含 AutomationId 读取与评分）、任务栏/显示器枚举（`taskbar.rs`）、有界缓存与光标快速路径、单线程测试窗口。
   - `crates/daemon/src/uia.rs`：生产侧 `lookup_taskbar_button` 与 `invoke_taskbar_button`（`IUIAutomationInvokePattern` / `LegacyIAccessible DoDefaultAction` — 不合成鼠标输入，直接触发 Explorer 任务栏点击处理器）。
   - `crates/daemon/src/win.rs`：显示器/DPI/窗口/进程路径等辅助 API（仅作为 API 选择参考，不修改产品代码）。
   - 先行探索（上一轮，未提交）：UIA 评分 baseline 20/25 vs AutomationId 改进 25/25、UIA 延迟 89–413ms、缓存 0.73µs 命中、句柄/内存驻留观察 — 作为 E4 背景，核心验收数据由本轮独立实验产出。
4. **既有设计契约核对**（P0 §4 TaskbarLocator）：专用 UIA 线程；目标优先级 = 光标快速路径 → UIA（含 AutomationId/ClassName 改进）→ 回退（缓存/中心/跳过）；缓存有界（LRU/TTL/布局签名失效）；UIA 不得在 UI/Hook/Explorer 线程同步执行；首帧不依赖目标。**本轮实验设计与上述契约一致，无冲突。**

## 二、本机环境与可测性边界（事先声明的 BLOCKED 项）

只读枚举结果（详见正式报告）：
- OS：Windows 11 专业版 10.0.26300（Build 26300，x64）。
- 显示器：**1 台**，主显示器 0,0..1920,1080，工作区 0,0..1920,1032。
- 任务栏：`Shell_TrayWnd`，底部，rect 0,1032..1920,1080（48px），DPI **96（100%）**，`TaskbarAl=0`（左对齐），非自动隐藏，副任务栏 **0** 个。

为避免篡改用户系统配置（不修改显示分辨率/缩放、不重启 Explorer、不更改任务栏设置），以下矩阵单元**无法在本机真实环境验证**，将在报告与原始 CSV 中显式标为 `BLOCKED`（不得以其它环境的推断冒充 PASS）：

| 单元 | 状态 | 原因 |
| :--- | :--- | :--- |
| E4-B 居中对齐 | BLOCKED | 需修改 `TaskbarAl` 并重启 Explorer（E2 中 Explorer 重启为 BLOCKED；不擅自改系统设置） |
| E4-B 任务栏左/上/右停靠、自动隐藏 | BLOCKED | 需更改系统任务栏设置 |
| E4-B 任务栏隐藏/自动隐藏状态 | 部分可测：可用自建 TopMost 全屏覆盖窗口观察「任务栏被遮挡」；真正 auto-hide 隐藏仍 BLOCKED |
| E4-C 125% / 150% / 175% / 200% 缩放 | BLOCKED | 本机 100% 缩放；更改系统缩放需修改显示设置 |
| E4-C 跨 DPI 显示器移动窗口 | BLOCKED | 单显示器 |
| E4-D 双显示器 / 不同分辨率 / 不同 DPI / 主副屏位置变化 / 负坐标副屏 | BLOCKED | 硬件仅 1 台显示器；无法在不加虚拟显示驱动的情况下构造 |
| E4-F 真实显示器布局变化 | BLOCKED（仅做布局签名失效逻辑测试） | 单显示器，不改系统显示布局 |

可真实测试：E4-A 全部映射用例（自建多进程/多窗口夹具）、E4-B 左对齐+底部布局与坐标偏移、E4-C 100% 下的物理/逻辑坐标与 DPI API/线程感知行为、E4-D 单显示器 API 行为（MonitorFromWindow/Point/GetMonitorInfo）、E4-E 全部性能路径、E4-F 除真实显示布局变化外的全部故障恢复。

## 三、实验设计

### 3.1 测试夹具（自建、可清理、不触碰用户窗口）

- 新增独立夹具进程 `e4-window-fixture`（同 Cargo 工程，`src/bin/e4-window-fixture.rs`）：单 UI 线程创建 1..N 个普通 Win32 顶层窗口（可 `--fullscreen` 创建 TopMost 无边框全屏窗口），消息循环在窗口全部关闭后退出。
- 控制器把该 exe **复制为不同文件名**（`fixture-a.exe`、`fixture-b.exe`、`fixture-c.exe`、`fixture-o.exe`、`fixture-x1.exe`、`fixture-x2.exe`、`fixture-f.exe`），因为 Windows 11 任务栏按钮的 `AutomationId = "Appid: <exe 路径>"`，不同路径 = 不同「应用」任务栏分组：
  - `fixture-a.exe` ×1 进程 ×1 窗口 → 单窗口应用（E4-A 单窗口、最小化、遮挡、真实任务栏交互）。
  - `fixture-b.exe` ×1 进程 ×2 窗口 → 同一进程多个顶层窗口（同组）。
  - `fixture-c.exe` ×2 独立进程 ×1 窗口 → 同一应用多个独立进程（同 Appid）。
  - `fixture-x1.exe` / `fixture-x2.exe` 各 1 窗口，**相同标题** → 多候选歧义用例（标题无法区分、Appid 可区分）。
  - `fixture-o.exe` → 置顶遮挡窗口。
  - `fixture-f.exe --fullscreen` → 全屏覆盖任务栏（观察任务栏显示状态变化）。
- 所有夹具窗口由控制器在结束时通过 `WM_CLOSE` 关闭并等待进程退出；仅操作自建窗口；**绝不点击/Invoke 用户已有应用的任务栏按钮**。

### 3.2 目标发现算法（`src/target.rs`）

输入：目标窗口 HWND（来自任务栏/标题栏/快捷键 Hook 事件，见 P0）；任务栏 HWND/rect；UIA 按钮列表；窗口注册表（`EnumWindows` 枚举的任务栏候选窗口）。

- **窗口身份** = `HWND` 为唯一键；附带 `PID`、`exe 路径`（`QueryFullProcessImageNameW`）、`标题`、`类名`、`状态`（可见/最小化/Cloaked/遮挡）、`rect`、`monitor`。**禁止 PID→窗口**：同进程多窗口时 PID 对应多个 HWND，算法任何分支都不得用 PID 直接选窗口。
- **匹配顺序**（唯一性优先）：
  1. `Appid` 匹配：按钮 `AutomationId`（`Appid: <exe 路径 / AppId>`）与目标窗口 exe 路径（或包 AppId）相等 → 候选按钮集合；
  2. 若 Appid 无候选（如打包应用 AppId 与 exe 路径不同），退到「标题 / 进程 stem 唯一匹配」；
  3. 候选按钮映射到窗口集合：该 Appid 对应的所有任务栏候选窗口（1:1 或 1:N 分组）；
  4. **唯一性裁决**：恰好 1 个按钮 → `Unique(button, mapped_hwnds)`；>1 个按钮且无法用 Appid 区分 → `Ambiguous(candidates)`（**安全失败，不输出 X**）；0 个 → `Unresolved(reason)`（安全失败）。
- `group_shared = mapped_hwnds.len() > 1`：记录「同组多窗口」事实；UIA 按钮只提供组级目标，单窗口身份仍由 HWND（事件源）保持。
- **辅助路径**：光标快速路径（光标在任务栏 rect 内 → X = 光标 X）；有界缓存（HWND→X，TTL + 布局签名 `taskbar_hwnd + taskbar_rect`）；失败回退顺序：光标快速路径 → 缓存 → `Unresolved`。
- **真实任务栏交互验证**（E4-A）：仅对单窗口夹具 `fixture-a` 的按钮调用 UIA `InvokePattern`（失败回退 `LegacyIAccessible DoDefaultAction`，复用 `crates/daemon/src/uia.rs` 思路），触发 Explorer 自己的任务栏点击处理器：观察 `IsIconic` 变化以证明「按钮 ↔ HWND」映射的真实正确性；调用前断言按钮名称含 `fixture-a` 且映射窗口数=1（防误点用户按钮）。同组（多窗口）按钮**不 Invoke**（避免弹出 Shell 缩略图浮窗干扰桌面），仅做非侵入验证。

### 3.3 实验矩阵与原始数据文件

输出目录：`experiments/e4-taskbar/out/e4.2-target-discovery/`

| 编号 | 实验内容 | 原始文件 |
| :--- | :--- | :--- |
| 环境 | OS build、显示器/任务栏/DPI/对齐/自动隐藏枚举 | `environment.csv` |
| E4-A | 8 类映射用例（单窗口/同进程多窗口/同应用多进程/最小化/遮挡/同组多窗口/重复标题歧义/真实 Invoke 交互） | `mapping.csv`、`click_test.csv`、`taskbar_buttons.csv`、`windows_snapshot.csv` |
| E4-B | 布局（左对齐、底部、任务栏 rect/按钮几何、对齐检测、全屏遮挡观察；其余 BLOCKED） | `layout.csv` |
| E4-C | DPI（系统/任务栏/窗口/显示器 DPI、PMv2 vs Unaware 坐标、GetCursorPos vs GetPhysicalCursorPos、UIA rect 坐标空间；125–200% BLOCKED） | `dpi.csv` |
| E4-D | 显示器（枚举、MonitorFromWindow/Point/GetMonitorInfo；多屏 BLOCKED） | `monitor.csv` |
| E4-E | 性能（UIA 冷/热、光标快速路径、窗口枚举路径、UIA 失败回退、完整定位流水线） | `performance.csv` |
| E4-F | 故障恢复（空结果、超时回退各分支、任务栏元素失效、HWND 销毁、查询中 HWND 变化、多候选歧义、显示器布局签名变化、无效 taskbar rect） | `fault_recovery.csv` |
| 日志 | 运行日志 | `e4-target-controller.log` |

统计口径：每项给出样本数、min/p50/p95/p99/max、成功率、错误目标数；所有统计由原始 CSV 计算（近邻秩百分位），不删除失败样本；错误窗口选择单独作为缺陷记录。

### 3.4 验收门槛（来自 P0，不降低标准）

- H5 任务栏定位准确率 ≥95%（非合并单窗口场景，误差 ≤ 图标/按钮宽度）；**任何错误窗口选择计为缺陷**。
- H5 UIA 不阻塞 UI 线程 >20ms（架构：专用线程 + 超时；本轮实测调用线程响应性）。
- 安全失败：无法确定唯一目标时不得输出目标 X、不得随机选择、不得操作其它窗口。
- 区分：真实环境验证 / 仅自动化逻辑测试 / 未覆盖 / 因硬件或系统环境无法验证（BLOCKED）。

## 四、技术风险分析

| 编号 | 风险 | 可能性/影响 | 缓解措施 |
| :--- | :--- | :--- | :--- |
| R1 | 修改任务栏/DPI/多显示器配置是侵入性操作（影响用户桌面、需重启 Explorer） | 高/高 | 不做任何系统设置修改；相关矩阵单元标 BLOCKED 并在报告中明确「未验证」；不以推断冒充 PASS |
| R2 | UIA 任务栏按钮不暴露目标窗口 HWND（只有 Appid/Name/rect），同组多窗口按钮是 1:N 映射 | 确认/高 | 明确区分「按钮定位（组级）」与「窗口身份（HWND，来自事件源）」；记录 `group_shared`、`mapped_hwnds`；不得声称 UIA 可区分同组单窗口 |
| R3 | 本地化标题/按钮名不匹配（如英文标题 vs 中文任务栏名） | 高/中 | 优先 Appid 匹配（上轮验证 100%），名称评分仅作弱回退；本轮继续验证 |
| R4 | UIA 查询慢（100–400ms）或超时 | 确认/中 | 专用 worker 线程 + 超时；性能与故障恢复分别实测；首帧不依赖 UIA |
| R5 | 对用户已有应用的任务栏按钮误 Invoke（会最小化/还原用户窗口） | 低/高 | 只对自建 `fixture-a` 单窗口按钮 Invoke；调用前断言按钮名含 `fixture-a`、映射窗口数=1、按钮 rect 在任务栏内；不 Invoke 用户按钮与同组按钮 |
| R6 | 同组（多窗口）按钮 Invoke 会弹出 Shell 缩略图浮窗，难以安全关闭 | 中/中 | 不对同组按钮 Invoke；仅非侵入验证；在报告中记录该行为未实测 |
| R7 | 本机 100% 缩放使物理/逻辑坐标重合，无法真正检验 DPI 缩放转换 | 确认/高 | 分别用 PMv2 与 Unaware 线程实测并如实标注「100% 下重合，缩放行为 BLOCKED」 |
| R8 | 全屏夹具窗口覆盖任务栏后可能改变 Shell 状态或抢焦点 | 低/中 | 使用自建 TopMost 无边框全屏窗口，短暂存在后 WM_CLOSE；验证恢复原状；如状态异常则记录并立即关闭 |
| R9 | 夹具 exe 复制路径/Appid 随时间变化导致按钮名不可预测 | 低/低 | 期望值不硬编码：真值由独立枚举（窗口列表 + 已知 HWND 集合）+ UIA 按钮字段交叉核对；所有原始字段写入 CSV |
| R10 | UIA worker 句柄/内存驻留（上轮观察到 init +50 句柄、释放后基本驻留） | 确认/中 | 本轮记录资源快照并在报告中登记为已知限制；不修改产品架构 |
| R11 | 长时间/大量 UIA 查询造成 Explorer 负载或超时 | 低/低 | 样本量控制在 ~60–80 次 UIA 查询；每查询带超时；失败不重试循环 |
| R12 | 夹具窗口清理失败残留 | 低/中 | 控制器结束时对全部夹具窗口发送 WM_CLOSE 并等待退出，超时则仅终止自己 spawn 的进程；不触碰非自建进程 |

## 五、实施步骤

1. 在本目录新增 `src/target.rs`、`src/bin/e4-window-fixture.rs`、`src/bin/e4-target-controller.rs`，并在 `Cargo.toml` 增加对应 `[[bin]]`；不修改先行探索 `e4-controller` 代码与数据。
2. 编译通过（0 error）→ 运行 `e4-target-controller.exe`，生成 `out/e4.2-target-discovery/` 原始 CSV/日志。
3. 外部脚本复核统计与关键一致性断言（如 CSV 交叉检查）。
4. 编写 `docs/P1_E4_TASKBAR_TARGET_DISCOVERY_REPORT.md`（11 个规定章节）与结论。
5. 停止并等待审核；不提交、不推送、不进入 E5。
