# P1-E4：任务栏图标定位决策文档

> **先行探索（非正式验收决策）**：正式验收报告与结论见 [P1_E4_TASKBAR_TARGET_DISCOVERY_REPORT.md](file:///G:/Github-Warehouse/Lumen%20Dock/docs/P1_E4_TASKBAR_TARGET_DISCOVERY_REPORT.md)。

> 依据：[P1_E4_TASKBAR_LOCALIZATION_REPORT.md](file:///G:/Github-Warehouse/Lumen%20Dock/docs/P1_E4_TASKBAR_LOCALIZATION_REPORT.md)（实测数据：[out/e4.1-taskbar/](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.1-taskbar)）

## 决策摘要

**最终结论：CONDITIONAL PASS**

| 决策项 | 结论 |
| :--- | :--- |
| 任务栏目标定位链路 | **采用**：光标快速路径（任务栏点击）→ 有界缓存（TTL + 布局签名）→ 后台 UIA 线程 + 超时 → 回退（组按钮中心/任务栏中心） |
| UIA 匹配算法 | **必须采用 AutomationId（`Appid:`）增强匹配**；仅用 P0 2.5 名称/进程启发式不达标（非合并单窗口 71.4%） |
| UIA 执行线程 | **专用 worker 线程 + 超时**，禁止在 UI/Hook/Explorer 线程同步调用（单次 89–413ms，远超 20ms） |
| 首帧目标 | 恒等变换首帧不依赖目标；目标由光标快速路径（点击）或缓存/UIA 异步更新 |
| UIA 资源策略 | **待 P2 决策**：UIA 初始化 +50 句柄、释放后仍驻留（超 P0 空闲 ≤120 目标） |
| 同进程多窗口合并 | 已知限制：UIA 只能定位到组按钮中心；单窗口精确目标依赖光标快速路径 |

---

## 关键问题回答

### 1. UIA 能否可靠定位任务栏应用按钮？

**能，但必须使用 AutomationId（Appid）增强匹配。**

- 任务栏 `Shell_TrayWnd` 下通过 UIA 可枚举 20–21 个 Button/ListItem；应用按钮类名 `Taskbar.TaskListButtonAutomationPeer`，与开始按钮（`ToggleButton`）和系统托盘（`SystemTray.*`）清晰区分。
- 按钮字段：`Name` = 本地化显示名 + `- N 个运行窗口`（+`已固定`）；`AutomationId` = `Appid: <exe 路径 / AppId>`；`BoundingRectangle` = 按钮完整 rect。
- **baseline（P0 2.5 名称/进程启发式）**：已完成查询 20/25=80.0%；非合并单窗口 10/14=71.4%（记事本 0/4）→ **不满足 H5 ≥95%**。
- **improved（+ AutomationId 包含进程 stem +600）**：25/25=100%；非合并单窗口 14/14=100%（记事本 4/4）；误差 0px（按钮宽 44px）→ **满足 H5 ≥95%**。
- 本地化失败已复现并解决：记事本窗口标题 `e4_taskbar_localization.txt - Notepad`，任务栏按钮 `记事本 - 1 个运行窗口`，baseline 得分 0 → 无预测；improved 匹配 `Appid: Microsoft.WindowsNotepad_8wekyb3d8bbwe!App`（含 `notepad`）→ 得分 600 → 命中。

### 2. UIA 查询延迟是否满足实时性要求？

**不满足同步调用要求，必须异步。**

| 口径 | p50 | p95 | p99 | max |
| :--- | :--- | :--- | :--- | :--- |
| 全部成功查询（n=59） total_ms | 146.98 | 323.92 | 412.63 | 412.63 |
| warm_30（n=30） | 132.17 | 228.10 | 323.92 | 323.92 |
| 冷查询 | 311.20（find_all 216.53 + read_fields 54.20）；worker init 10.08 | | | |

- 单次 89–413ms >> 20ms 门槛 → **绝不能在 UI/Hook/Explorer 线程同步调用**（P0 架构 §4 已要求专用线程 + 超时；P0 4.1 要求 Explorer Hook ≤5ms 且不得做 UIA）。
- 专用 worker 线程验证：UIA 执行期间调用线程忙等最大迭代间隔 **0.907ms**（未阻塞）；`timeout=1ms` 调用于 5.64ms 返回，worker 后续仍可用（262.72ms 查询成功）。
- 首次动画目标不能等待 UIA：任务栏点击走光标快速路径（0.1–0.5µs），其他触发首帧用恒等变换/缓存/回退，UIA 结果异步更新。

### 3. 光标快速路径是否可靠？

**是（任务栏点击场景的主路径）。**

- 光标在任务栏 rect 内 → 直接返回光标 X，耗时 0.1–0.5µs，无需 UIA。
- 模拟点击按钮中心：误差 0px；中心 ±20px：误差 20px ≤ 按钮宽 44px（≤ 图标宽 ~24px 边界内）。
- 光标在任务栏外 → 正确不命中，回退 UIA/缓存。

### 4. 定位缓存是否有效？

**有效。**

- 命中延迟 0.73µs（1000 次平均），远低于 UIA 100–400ms。
- 布局签名（taskbar hwnd + rect）变化 → 失效；TTL 过期 → 失效；上限 2 插入 3 项 → 淘汰到 2 项（有界）。
- 未实测 Explorer 重启后的缓存清空（Explorer 重启在 E2 为 BLOCKED）；通过布局签名在任务栏 hwnd/rect 变化时自动失效。

### 5. 同进程多窗口 / 重复标题如何处理？

- 本机 Win11 默认把同进程多窗口合并为单按钮：`e4-controller.exe - 1/2/3 个运行窗口`（cx=517 不变）。
- UIA 对该组按钮只能定位到组中心（app 级准确，无法区分 A/B/C 窗口）。
- 已知限制：单窗口精确目标依赖光标快速路径（任务栏点击即时精准）；非任务栏触发（标题栏/键盘）在合并场景只能目标到组按钮中心。

### 6. UIA 的资源代价是否可接受？

**当前数据暴露风险，需要架构处理。**

| 阶段 | 句柄 | Working Set | Private Bytes |
| :--- | :--- | :--- | :--- |
| baseline | 117 | 8.21 MiB | 1.29 MiB |
| UIA worker 启动 | 167 (+50) | 11.80 MiB (+3.59) | 1.82 MiB (+0.53) |
| ~60 次查询后 | 315 (+148) | 24.32 MiB (+16.1) | 3.83 MiB (+2.54) |
| worker 退出 + CoUninitialize | 309 (−6) | 24.30 MiB (−0.02) | 3.77 MiB (−0.07) |

- UIA 初始化即 +50 句柄；释放后句柄/内存基本驻留（与 P1 原型 +90 句柄常驻一致）。
- 167 句柄已超 P0 空闲 ≤120 目标。需在 P2 决策：UIA 懒启动/按需生命周期、独立进程执行 UIA、或修订空闲句柄预算；本轮实验不擅自修改 P0 预算或产品架构。

### 7. 是否满足 P0 H5 / 4.1 门槛？

| 门槛 | 结果 |
| :--- | :--- |
| H5 任务栏定位准确率 ≥95%（非合并单窗口，误差 ≤图标宽度） | baseline 71.4% ❌；improved **100%** ✅（误差 0px，容差 44px） |
| H5 UIA 不阻塞 UI 线程 >20ms | **满足**（专用线程；调用线程忙等最大间隔 0.907ms） |
| 4.1 快照/定位不进 Explorer Hook | 与 E2 设计一致；UIA 89–413ms 必须后台 |
| P0 空闲句柄 ≤120 | UIA 初始化 +50 → 未满足，待 P2 决策 |

---

## 最终决策

**CONDITIONAL PASS**

- **采用**「光标快速路径 + 有界缓存（TTL/布局签名）+ 后台 UIA worker（超时）+ AutomationId（Appid）增强评分」作为任务栏定位方案；在已测的非合并单窗口场景准确率 100%（14/14，误差 0px），满足 H5 ≥95%。
- **必须**放弃仅基于名称/进程名的 baseline 启发式（本地化场景 0/4、整体 71.4%）。
- **必须**保持 UIA 在专用线程异步执行并带超时；禁止在 UI/Hook/Explorer 线程同步调用。
- **遗留/未验证**：UIA 句柄/内存驻留超出 P0 空闲预算（需 P2 决策）；同进程多窗口合并场景 UIA 无法区分单窗口（依赖光标路径）；多显示器/副任务栏/非默认停靠边/自动隐藏/高 DPI/其他语言/Explorer 重启后缓存失效 未验证（BLOCKED）。
