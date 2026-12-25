# P1-E4.1 UIA 生命周期架构决策记录（ADR）

- 文档编号：P1-E4.1-ADR-001
- 日期：2026-12-25
- 状态：**建议方案（待审核）** — 推荐方案 B（受条件约束），但句柄预算问题未由 A/B 任一方案解决，见第 6、7 节
- 范围：任务栏目标定位链路中 UI Automation（UIA）COM 对象的生命周期架构；不修改正式产品代码，不改变定位协议，不新增 IPC
- 关联：
  - P1-E4 正式报告：[P1_E4_TASKBAR_TARGET_DISCOVERY_REPORT.md](file:///G:/Github-Warehouse/Lumen%20Dock/docs/P1_E4_TASKBAR_TARGET_DISCOVERY_REPORT.md)
  - P1-E4.1 环境与架构总报告：[P1_E4_1_ENVIRONMENT_AND_ARCHITECTURE_REPORT.md](file:///G:/Github-Warehouse/Lumen%20Dock/docs/P1_E4_1_ENVIRONMENT_AND_ARCHITECTURE_REPORT.md)
  - 原始数据目录：[out/e4.3-uia-lifecycle](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.3-uia-lifecycle)、[out/e4.3-multienv](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.3-multienv)
  - 实验代码：`experiments/e4-taskbar/src/bin/e4-uia-lifecycle.rs`、`e4-env-probe.rs`、`e4-center-retest.rs`、`e4-hwnd-reuse.rs`、`src/uia.rs`、`src/uia_direct.rs`

---

## 1. 背景与决策问题

P1-E4 正式实验（CONDITIONAL PASS）验证了任务栏目标定位链路：AppId 匹配 + 窗口枚举 + 光标快速路径在 9 个映射用例中 0 错选，UIA 热查询 p50 121.6ms（E4 基线），同时暴露出 UIA 句柄驻留导致进程句柄数超过 P0 空闲预算（≤120）的 P1 风险。E4 实验在后台工作线程中持有单个 `IUIAutomation` 对象并复用查询上下文（当时实际采用的写法），但并未对比"按需创建、查询后释放"的方案，也没有实测 UIA 对象的跨线程、provider 失效、Explorer 重启、超时回收、长时间内存增长等边界。

本 ADR 要回答的问题：

1. 方案 A（每次查询按需创建 UIA COM 对象、查询后释放）与方案 B（专用后台 MTA 线程持有 `IUIAutomation` 并复用）在延迟、资源、故障与生命周期风险上的实测差异；
2. 是否存在足以支持长期缓存 `IUIAutomation` 或 `IUIAutomationElement` 的证据（答案：**不能缓存 element；IUIAutomation 对象可在单线程内复用，但不能假设无限期有效**）；
3. 最终推荐架构、故障恢复策略、资源管理策略；
4. 哪些结论证据不足。

---

## 2. 对比方案定义

| 方案 | 实现 | 线程模型 | 查询方式 |
| :--- | :--- | :--- | :--- |
| **A1（按需线程）** | 每次查询新建短生命周期线程：`CoInitializeEx(MTA)` → `CoCreateInstance(CUIAutomation8/CUIAutomation)` → `ElementFromHandle` + `FindAll` → drop → `CoUninitialize` → 线程退出 | 每查询一条 MTA 线程 | 无复用；调用方超时后该线程仍会继续执行直至返回（只能被抛弃，不能取消） |
| **A2（同线程按需创建）** | 同一线程 `CoInitializeEx` 一次；每次查询 `CoCreateInstance` → 查询 → drop | 单线程 | 同步、不可超时中断（查询在调用线程阻塞） |
| **B（专用工作线程复用）** | 一条专用 MTA 线程 `CoInitializeEx` + `CoCreateInstance` 一次并持有 `IUIAutomation`；调用方通过 channel 发送查询命令并带显式超时；每次查询新建 `ElementFromHandle` 根与条件对象，不跨查询缓存 element | 单条后台 MTA 线程 | 异步非阻塞；调用方超时返回，工作线程继续执行并在之后丢弃过期回复 |

实验程序：`e4-uia-lifecycle`（测试矩阵见第 3 节），环境：Windows 11 Build 26300、单显示器 1920×1080、100% DPI、左对齐底部任务栏（23 个任务栏元素 / 14 个应用按钮）。

---

## 3. 实测数据

原始文件：

- Plan A/B 逐次查询：[lifecycle_planA.csv](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.3-uia-lifecycle/lifecycle_planA.csv)、[lifecycle_planB.csv](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.3-uia-lifecycle/lifecycle_planB.csv)
- 资源采样：[resources_planA.csv](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.3-uia-lifecycle/resources_planA.csv)、[resources_planB.csv](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.3-uia-lifecycle/resources_planB.csv)、[worker_shutdown.csv](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.3-uia-lifecycle/worker_shutdown.csv)
- 故障与失效：[lifecycle_faults.csv](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.3-uia-lifecycle/lifecycle_faults.csv)、[element_invalidation.csv](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.3-uia-lifecycle/element_invalidation.csv)、[hwnd_reuse.csv](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.3-uia-lifecycle/hwnd_reuse.csv)、[hwnd_reuse_multi.csv](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.3-uia-lifecycle/hwnd_reuse_multi.csv)
- 非阻塞与跨线程：[blocking_probe.csv](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.3-uia-lifecycle/blocking_probe.csv)、[cross_thread.csv](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.3-uia-lifecycle/cross_thread.csv)
- Explorer 重启 / 任务栏重建：[explorer_restart.csv](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.3-multienv/explorer_restart.csv)、[e4-env-probe.log](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.3-multienv/e4-env-probe.log)
- 汇总：[stats_summary.txt](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.3-uia-lifecycle/stats_summary.txt)

### 3.1 延迟对比（毫秒，线性插值分位数）

| 指标 | n | min | p50 | p95 | p99 | max | mean | 错误 |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Plan A1 全流程（新线程 + COM 初始化 + 创建对象 + 查询 + 释放 + 反初始化） | 30 | 44.677 | 50.355 | 58.856 | 79.280 | 87.175 | 52.445 | 0/30 |
| Plan A1 其中：`CoCreateInstance` | 30 | 0.108 | 0.143 | 0.189 | 5.538 | 7.716 | 0.393 | — |
| Plan A1 其中：UIA 查询（`ElementFromHandle`+`FindAll`+读字段） | 30 | 44.512 | 50.201 | 58.709 | 72.387 | 77.521 | 51.971 | — |
| Plan A2 同线程创建/释放（每次 `CoCreateInstance` 0.109ms p50） | 30 | 43.837 | 49.498 | 55.431 | 60.805 | 62.959 | 50.182 | 0/30 |
| Plan B 热查询（工作线程复用 `IUIAutomation`） | 30 | 45.575 | 49.992 | 56.029 | 57.026 | 57.263 | 50.226 | 0/30 |
| Plan B 长跑（300 次连续查询） | 300 | 44.504 | 51.293 | 64.890 | 68.245 | 76.882 | 52.974 | 0/300 |

关键观察：

- **三种形态的查询延迟无实质差异**（p50 49.5–50.4ms）。`CoCreateInstance(CUIAutomation8)` 本身仅 0.11–0.14ms（p50），耗时几乎全部来自 UIA 跨进程遍历任务栏 provider（`FindAll` p50 30.1–30.6ms、属性读取 p50 16.8–17.3ms）。
- Plan A1 首次调用 87.175ms（首次加载 UIA/COM 运行时），Plan B 在该进程中 init 仅 0.221ms，是因为同一进程此前已由 Plan A 加载过 UIA 运行时；**独立进程**中 Plan B worker 初始化实测 9.27ms / 15.72ms / 16.73ms / 22.64ms（见 `e4-env-probe.log`、`center_retest.log`、`e4-quick-uia` 输出及 E4 基线 13.90ms），即冷启动工作线程初始化约 **9–23ms**，量级远小于单次查询。
- Plan B 300 次长跑无错误，p99 68.2ms，未见随查询次数退化。

### 3.2 资源对比（进程句柄数 / Working Set / Private Bytes）

| 阶段 | 句柄数 | WS (MiB) | Private (MiB) | 来源 |
| :--- | ---: | ---: | ---: | :--- |
| 进程基线（尚未使用任何 UIA/COM） | 95 | 7.43 | 1.10 | `resources_planA.csv` baseline |
| Plan A1 第 1 次查询后（对象已释放、线程已退出） | 189 | 16.84 | 2.36 | `resources_planA.csv` seq=1 |
| Plan A1 30 次查询后 | 189 | 17.01 | 2.55 | `resources_planA.csv` seq=30 |
| Plan A1 全部退出 + `CoUninitialize` + 1s | 187 | 16.98 | 2.48 | `resources_planA.csv` after_1s |
| Plan A2 30 次同线程创建/释放 + `CoUninitialize` + 1s | 187 | 17.02 | 2.52 | `resources_planA.csv` all_after_1s |
| Plan B 启动前（UIA 运行时已被 Plan A 加载） | 187 | 17.02 | 2.52 | `resources_planB.csv` before_start |
| Plan B worker 启动后 | 188 | 17.06 | 2.57 | `resources_planB.csv` after_start |
| Plan B 30 次热查询后 | 190 | 17.20 | 2.72 | `resources_planB.csv` warm 30 |
| Plan B 长跑 50 / 100 / 200 / 300 次 | 190 | 17.24 / 17.19 / 17.24 / 17.25 | 2.76 / 2.71 / 2.76 / 2.77 | `resources_planB.csv` |
| Plan B 关闭前（含超时/故障/阻塞探测后） | 197 | 17.54 | 2.81 | `worker_shutdown.csv` before |
| Plan B `shutdown()` 后 / 1.5s 后 | 194 | 17.51 | 2.74 | `worker_shutdown.csv` |

关键观察（**推翻"按需创建可避免资源驻留"的直觉**）：

1. 进程**第一次**使用 UIA 后，句柄从 95 跳升到 187–189（约 +92），WS 从 7.43MiB 升到 ~17MiB（约 +9.4MiB）；此后销毁 `IUIAutomation`、`CoUninitialize`、等待 1s，句柄仍为 187、WS 仍为 ~17MiB。**这部分开销来自进程内加载/初始化 UIA/COM 运行时，而不是缓存 `IUIAutomation` 对象**，方案 A 无法避免。
2. Plan B 在 UIA 已加载的基线上只多占 1–3 个句柄（187→188→190），300 次查询句柄恒定 190，WS 仅漂移 +0.05MiB（17.20→17.25），Private 漂移 +0.05MiB（2.72→2.77），**未观察到随查询次数增长的泄漏**。
3. `shutdown()` 只回收约 3 个句柄、32KB WS、71KB Private；UIA/COM 运行时缓存仍驻留。
4. 这解释了 P1 的"空闲句柄超预算"风险：它是 UIA 进程内使用的**固有成本**，与 A/B 选择无关。若 P0 的空闲句柄预算（≤120）为硬门槛，则 **A、B 均无法满足**，需要另行决定（例如接受预算调整、让 UIA 驻留到独立进程、或只在特定交互窗口内按需启用并接受句柄常驻）。本 ADR 不会把该问题包装成由方案 B 解决。

### 3.3 超时恢复与队列积压

`query(..., timeout=1ms)` 调用方实际返回耗时 9.114 / 11.772 / 4.513 ms（Windows 计时器粒度约 4–16ms，非精确 1ms）。超时后工作线程继续完成该查询并在稍后丢弃回复；等待 450ms 后的下一次正常查询均成功（51.6 / 58.7 / 51.1ms，21 个按钮）。

连续发起 5 个 1ms 超时查询（每次调用方 10.2–15.9ms 返回）后立即发起正常查询：调用方等待 215.454ms 才收到结果（成功，`total_ms=49.733`，21 个按钮）。原因是 5 个已超时的查询仍按顺序排在工作线程中执行（约 4×50ms 积压）。**结论：调用方超时不会取消底层 UIA 调用；工作线程会继续排队处理，后续查询延迟 = 积压查询时间 + 本次查询时间。**

Plan A1 在调用方超时后可抛弃该线程，但被抛弃的线程/COM 对象仍存活直至 UIA 返回（无法安全取消）；若 provider 真正挂起，将导致线程与 COM 资源泄漏。Plan A2 同步调用无超时能力，会直接阻塞调用线程。

### 3.4 故障、Element 失效与 HWND 销毁

| 场景 | 结果 | 耗时 | 说明 |
| :--- | :--- | ---: | :--- |
| `query(0x7FFFFFF0)` 无效 HWND（Plan B） | `ElementFromHandle: 0x80040201`（UIA_E_ELEMENTNOTAVAILABLE） | 0.390ms | 工作线程保持可用 |
| fixture 窗口销毁后按其旧 HWND 查询 | `ElementFromHandle: 0x80040201` | 0.195ms | 工作线程保持可用 |
| 故障后立即查询正常任务栏 | 成功，21 个按钮 | 85.314ms | 无需重建 `IUIAutomation` |
| 持有查询得到的 root element，关闭窗口后读取 `CurrentName`/`CurrentBoundingRectangle` | 两者均 `0x80040201` | 2.915ms | **Element 随窗口/provider 销毁而失效，绝不可跨查询缓存** |
| 关闭窗口后新建同名/新标题 fixture，重新 `ElementFromHandle` | 成功，读到新标题 | — | 每次查询必须重新获取根与元素 |
| 进程内窗口：关闭后读取旧 element / 按旧 HWND `ElementFromHandle` | `0x80040201` / `0x80040201`（`IsWindow=false`） | — | 同上 |
| 40 次进程内创建/销毁窗口，检测 HWND 重用 | **0 次重用**（40 个不同 HWND：`0x...0362` 递增 0x10000） | — | 本次硬件/系统条件下未能观察到 HWND 重用；重用后旧 element 行为**证据不足**（见第 7 节） |

### 3.5 Explorer.exe 重启与任务栏重建（provider 重建）

测试条件：`HKCU\...\Explorer\Advanced\TaskbarAl=1`，`taskkill /F /IM explorer.exe` 后由 WMI 启动新 `explorer.exe`（避免 shell 成为实验进程子进程）；随后恢复 `TaskbarAl=0` 并再次重启。原始记录：[explorer_restart.csv](file:///G:/GitHub-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.3-multienv/explorer_restart.csv)，日志：[e4-env-probe.log](file:///G:/GitHub-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.3-multienv/e4-env-probe.log)。

| 观测项 | 实测结果 |
| :--- | :--- |
| 任务栏 HWND 变化 | 旧 `0x5009E`（`IsWindow=false`）→ 新 `0x1A028E`（Explorer PID 11100）；恢复左对齐后新 `0x80446`（PID 29108）；重测中 `0x90450` / `0xA0658` |
| 工作线程用旧 HWND 查询 | 0.938ms，返回 `ElementFromHandle: 0x80040201` |
| 工作线程首次用新 HWND 查询 | 232.581ms，返回 **0 个按钮且无错误**（任务栏按钮尚未填充） |
| 新任务栏按钮就绪时间（轮询至出现应用按钮） | **6488.1ms / 5 次尝试**（恢复左对齐重启：4043.4ms / 5 次；重测：5019.7ms / 4 次、5110.4ms / 5 次）→ 稳定范围约 **4.0–6.5s** |
| 重启前缓存的 root / button element 在重启后读取 | 均 `0x80040201`（失效） |
| 重启前创建的 `IUIAutomation` 对象（跨重启持有） | 旧 HWND → `0x80040201`；新 HWND → **成功，23 个按钮** |
| 重启后新建 `IUIAutomation` 对象 | 新 HWND → 成功，23 个按钮 |
| 重启前 UIA worker（Plan B） | 无需重建，跨两次 Explorer 重启持续可用（旧 HWND 报错、新 HWND 正常） |

关键观察：

- **`IUIAutomation` COM 对象本身可以在单线程内跨 provider 重建继续使用**（未观察到对象失效或崩溃），但 **所有 `IUIAutomationElement` 都会失效**，必须每次查询重新从 HWND 获取。
- **任务栏重建后有一段时间（约 4–6.5s）UIA 查询返回 0 个元素且 `error=None`**，不是错误。若定位逻辑把"0 个按钮"当作"应用不存在/未运行"，会在 Explorer 重启后误判。必须按"空结果 = 未就绪或隐藏"重试并做退避。
- Explorer 重启还会使旧 HWND 失效。缓存的任务栏 HWND/按钮坐标/映射必须随任务栏 HWND 或 Explorer PID 变化而失效。E4 的布局签名机制需要包含 Explorer PID / 任务栏 HWND 或重启事件，不能仅依赖分辨率/任务栏矩形。

### 3.6 自动隐藏对 UIA 空结果的影响（补充）

实测（[layout.csv](file:///G:/GitHub-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.3-multienv/layout.csv)）：任务栏自动隐藏且未悬停时，任务栏窗口矩形为 `0;1078..1920;1126`，UIA 查询返回 **0 个 Button/ListItem 元素（无错误）**；光标移至底部触发条 `(960;1079)` 后约 **151ms** 任务栏滑出为 `0;1032..1920;1080`，UIA 恢复 23 个元素（14 个应用按钮），AppId 匹配与快速路径均正常。因此"0 元素"的语义是 **任务栏不可见/未就绪**，不是"无此应用"；定位链路必须安全失败或等待/重试，不能据此错选。

### 3.7 跨线程 / 跨 Apartment 使用（重要负面发现）

[cross_thread.csv](file:///G:/GitHub-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.3-uia-lifecycle/cross_thread.csv)：把在一个线程（MTA 或 STA）创建的 `IUIAutomation` 原始接口指针不做 COM 封送直接交给另一线程（MTA/STA 四种组合）调用 `ElementFromHandle`/查询，**四种组合全部返回成功（21 个按钮）**，没有 `RPC_E_WRONG_THREAD` 或崩溃。

这不是"支持跨线程"的证据，而是**缺少安全护栏的证据**：

- COM 公寓规则要求接口指针在同一公寓内使用；跨公寓必须通过 COM 封送（`CoMarshalInterThreadInterfaceInStream` / GIT / 代理）。
- UIA 客户端文档要求 `IUIAutomation` 在创建它的线程/公寓中使用；原始指针跨线程调用属于未定义行为，本次"成功"依赖当前进程内实现细节，未保证在其它 Windows 版本、其它 provider 或并发访问下安全。
- 结论：**架构上必须强制单线程所有权**；不得以"实测能用"为依据共享 `IUIAutomation` 指针。方案 B 的专用工作线程（创建、使用、释放都在同一线程）满足此约束。

### 3.8 后台查询是否阻塞交互线程

[blocking_probe.csv](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e4-taskbar/out/e4.3-uia-lifecycle/blocking_probe.csv)：工作线程执行一次完整查询（57.9–64.0ms）期间，调用线程忙等自旋并记录连续迭代最大间隔：

| 试验 | 自旋迭代次数 | 最大间隔 (ms) | 查询耗时 (ms) |
| :--- | ---: | ---: | ---: |
| 1 | 427,228 | 0.051 | 63.964 |
| 2 | 399,681 | 0.107 | 57.917 |
| 3 | 427,461 | 0.114 | 62.795 |

方案 B 的 channel + 专用线程隔离使调用线程不被 UIA 阻塞（最大调度延迟 ≤0.114ms，远小于 16ms 帧预算）。这是方案 B 相对"单线程同步 UIA"（如 A2 在交互线程调用）的核心优势。

---

## 4. 生命周期风险清单（按题目要求逐项）

| 风险项 | 实测/分析结论 | 严重度 |
| :--- | :--- | :--- |
| COM Apartment 初始化与线程归属 | 必须在工作线程内 `CoInitializeEx(MTA)` 并配对 `CoUninitialize`；MTA 选择避免消息泵依赖。跨线程原始指针调用虽未报错（3.7），但属未定义行为，必须禁止 | 高（必须约束） |
| UIA 对象是否跨线程使用 | Plan B 严格同线程创建/使用/销毁；Plan A1 每查询独立线程、A2 同线程。禁止共享 | 高 |
| Provider 销毁与失效 | 窗口关闭后 element 立即失效（0x80040201）；`IUIAutomation` 仍可用；`ElementFromHandle` 每次查询重新获取 | 中（可恢复） |
| Explorer.exe 重启 / 任务栏重建 | HWND 变化、旧 element 失效、空结果窗口约 4–6.5s（0 元素且无错误）；`IUIAutomation` 跨重启可用但不可假设无限期有效；恢复后需重新发现任务栏 HWND 并等待就绪 | 高（需重试/重建逻辑） |
| HWND 销毁与重用 | 销毁后查询返回 0x80040201；40 次创建/销毁未观察到 HWND 重用，重用场景证据不足；无论如何，解析结果必须用 `IsWindow`+进程/标题/exe 校验，不能仅凭缓存 HWND | 中（需校验） |
| UIA 超时后的资源回收 | 调用方超时后查询仍占用 worker（连续超时造成 215ms 级积压）；worker 本身可继续服务；无法取消 in-proc COM 调用；若 provider 永久挂起，Plan B 后续查询全部排队，Plan A1 每条挂起泄漏一个线程 | 高（需看门狗/重建） |
| 长时间运行内存增长 | 300 次查询：句柄恒定 190，WS 17.20→17.25MiB（+0.05），Private +0.05MiB，无增长趋势；更长（小时级）未测 | 低（300 次内无泄露） |
| 冷查询 vs 热查询延迟 | 独立进程 worker 冷启动 9–23ms；单次查询热态 45–77ms（p50 ~50ms，p99 ~68ms）；首次 UIA 查询含运行时加载 ~87ms；`CoCreateInstance` 仅 0.13ms | 低 |
| 线程退出与 COM 资源释放 | `shutdown()` 后工作线程 join，COM 反初始化执行；仅释放 ~3 句柄/32KB WS；UIA 运行时 ~+92 句柄常驻，无法通过销毁对象释放 | 高（句柄预算冲突） |
| 后台查询阻塞交互线程 | 不阻塞（最大间隔 0.114ms）；调用方通过 channel 超时返回 | 低（方案 B 已验证） |
| 无限期缓存假设 | **禁止**：element 失效已实测；`IUIAutomation` 对象跨 provider 重建虽可用，但任务栏重建期间空结果、HWND 变化、非预期错误要求按"可回收 worker + 空结果重试 + 任务栏身份变化检测"设计，不假设无限期有效 | 高（设计约束） |

---

## 5. 故障恢复策略（推荐架构的一部分）

1. **工作线程生命周期**：专用线程内依次 `CoInitializeEx(COINIT_MULTITHREADED)` → `CoCreateInstance(CUIAutomation8)`（失败回退 `CUIAutomation`）→ 就绪握手；失败则上报不可用并走无 UIA 的降级路径（仅事件源 HWND + 光标/枚举）。线程退出路径保证调用 `CoUninitialize`（仅当初始化成功）；所有失败路径释放 COM 对象。
2. **调用方超时**：单次查询超时建议 500ms（当前热查询 p95 56–65ms、p99 68ms，留足余量；E4 基线某些负载 p95 161ms 时可配置 600–800ms）。超时只表示调用方放弃等待，**不取消底层调用**。
3. **看门狗与 worker 重建**：记录连续超时次数与"worker 无响应时长"；连续 2–3 次超时或超过阈值（例如 2s 未回包）时，停止使用旧 worker（尝试带超时 join；无法 join 时 detach 并标记泄漏），重建新的 MTA 线程与 `IUIAutomation`，并限制重建频率（退避），避免无限创建线程。队列积压（连续超时遗留查询）也应触发重建，而不是继续向旧队列投递。
4. **空结果处理**：查询成功但应用按钮数为 0，或 `ElementFromHandle` 返回 0x80040201 → 判定"任务栏未就绪/已隐藏/已重建"，**绝不当作"无目标"直接错选**；安全返回 unresolved，并按 300–500ms 退避重试（Explorer 重启后实测就绪需 4.0–6.5s，应允许 ≥8s 的重试窗口或由下一次交互重新触发）。自动隐藏隐藏态同理。
5. **任务栏身份变化检测**：每次（或周期性）校验任务栏身份：`FindWindow("Shell_TrayWnd")` 的 HWND 与所属 PID（Explorer）是否变化；变化即清空缓存的任务栏 HWND、布局签名与按钮映射，等待新任务栏按钮就绪。`ElementFromHandle` 每次重新取根，不缓存 element。
6. **结果校验与安全失败**：任何依据 UIA 按钮解析出的目标 HWND 在使用前校验 `IsWindow`、可见/最小化状态、进程 exe/标题匹配；不满足则不返回目标（E4 的 0 错选语义）。光标快速路径只在事件时刻光标点位于任务栏矩形内时使用，并在目标按钮 rect 内做边界校验（本次实验中外部光标移动时，错误位置会被边界校验捕获为 `wrong_target=true`，见 `center_retest.csv` baseline/left attempt#2）。
7. **缓存策略**：可以缓存"任务栏定位结果"（布局签名 + TTL + 任务栏身份校验），但不得缓存 `IUIAutomationElement`；`IUIAutomation` 对象仅存活于 worker 线程，不跨线程、不跨进程、不假定永不失效。
8. **关闭顺序**：先停止投递 → 带超时等待 worker 结束并 join → 释放 COM 对象 → 线程内 `CoUninitialize`；调用线程若也初始化过 COM，需在调用线程配对 `CoUninitialize`（禁止在初始化失败或不同线程反初始化）。

---

## 6. 最终推荐架构

**推荐方案 B（专用后台 MTA 工作线程持有 `IUIAutomation`，严格单线程所有权 + 显式调用方超时 + 看门狗重建 + 空结果重试 + 不缓存 element）**，并附带两项必须同时处理的条件：

- **条件 1（资源预算）**：进程内使用 UIA 会使句柄常驻增加约 92（基线 95→187）并将 WS 提高约 9.4MiB，A/B 任一方案均无法在 `CoUninitialize`/对象释放后回收。如果 P0 空闲句柄 ≤120 是硬门槛，则 **方案 A 与方案 B 都不可接受**；此时本 ADR 建议 **暂缓最终架构决策/集成**，需先决定：(a) 接受该句柄预算修订，或 (b) 将 UIA 查询移到独立进程/按需宿主，或 (c) 仅在需要时启用 UIA 并将常驻成本纳入预算。这是产品级资源决策，不能由实验偷换为"方案 B 已解决"。
- **条件 2（任务栏重建与隐藏态）**：必须实现第 5 节的空结果重试（4–6.5s 就绪窗口）与任务栏身份变化失效逻辑；否则 Explorer 重启或自动隐藏隐藏态会被误判为"无目标"。

在资源预算可接受（或另行解决）的前提下，方案 B 的推荐理由：

1. 延迟与方案 A 相同甚至略优（p50 50.0ms vs 50.4ms；300 次长跑 p99 68.2ms）；
2. 查询在独立线程执行，实测不阻塞调用线程（忙等最大间隔 0.114ms），满足动画/交互线程预算；
3. 资源在 300 次查询内完全平稳（句柄 190 恒定、WS +0.05MiB），无缓存泄漏；
4. `IUIAutomation` 对象跨 Explorer 重启仍可查询新任务栏（实测成功），减少重建抖动；但 element 不缓存、看门狗可回收 worker；
5. 生命周期边界清晰：COM 初始化、对象持有、反初始化、线程退出集中在一个 worker 内，便于审计与故障恢复。

**为什么不选择方案 A：**

- 性能无优势：`CoCreateInstance` 仅 0.13ms，查询耗时由 UIA 本身主导；A1/A2 p50（50.36/49.50ms）与 B（49.99ms）无实质差异。
- **资源无优势（关键反证）**：A1 在每次查询释放对象并 `CoUninitialize` 后，句柄仍为 187（基线 95，+92）、WS 16.98MiB（+9.55MiB）；说明驻留来自 UIA 运行时加载，按需创建无法降低句柄预算。
- 超时能力更差：A2 同步阻塞调用线程，无法超时；A1 虽然调用方可超时，但被抛弃的线程与 COM 对象仍存活到 provider 返回，永久挂起时按查询泄漏线程。
- 无额外隔离收益：干扰调用线程的风险需要靠"不同线程"解决，B 的专用线程已满足且可控制并发串行化与看门狗回收。

---

## 7. 当前证据不足的部分

1. **真正挂起的 provider（无限阻塞）**：仅测试了调用方 1ms 超时（查询正常约 50ms 完成）与无效 HWND；未能构造任务栏 UIA provider 永久挂起/死锁场景，因此看门狗重建的实际效果与线程泄漏量未验证。
2. **超长时运行**：仅 300 次连续查询（约 16 秒），未测多小时/多天内存与句柄漂移；300 次内无增长趋势。
3. **HWND 重用**：40 次进程内创建/销毁窗口及 2 次独立创建均未观察到 HWND 被重用；"旧 HWND 被新窗口重用后旧 element 行为 / 是否误命中新窗口"缺少实测证据。
4. **跨线程 COM 封送**：仅实测了未封送原始指针的未定义用法（四组合均"成功"）；未测试正式封送（GIT/流）后的 STA 代理路径，也不建议采用。
5. **多显示器 / 负坐标 / 125%–200% DPI**：受硬件与会话限制标为 BLOCKED（见 E4.1 报告）；UIA 坐标与物理/逻辑坐标关系仅在单屏 1920×1080、100% DPI 下验证。
6. **系统与语言范围**：仅 Windows 11 Build 26300、中文（简体）系统、当前任务栏按钮集合（23 元素/14 应用按钮）；不同 Windows 版本、语言、任务栏扩展（第三方任务栏）未验证。
7. **Explorer 重启就绪时间**：实测 4.0–6.5s（4 次重启、每次 4–5 次轮询），但样本有限，且未测用户高负载/开机后首次启动的最坏情况。
8. **句柄预算归属**：新增 +92 句柄是 UIA 运行时加载成本，未进一步拆分各 DLL/COM 组件的精确来源，也未评测"延迟初始化 UIA 直到首次需要"对空闲期预算的影响（若空闲指从未触发 UIA，则可在空闲期保持低句柄；一旦曾触发则常驻）。

---

## 8. 决策结论

- **若仅考虑 UIA 对象生命周期与故障隔离，推荐方案 B**（专用 MTA worker 复用 `IUIAutomation` + 显式超时 + 看门狗重建 + 每次重新取 element + 空结果重试 + 任务栏身份校验）。
- **不推荐方案 A**：实测无延迟/资源收益，且超时/挂起隔离更差。
- **同时明确**：进程内 UIA 带来的约 +92 个常驻句柄与 +9.4MiB WS 无法由任何一方案消除；若 P0 空闲句柄 ≤120 是硬约束，则两种方案均存在不可接受风险，应 **暂缓最终架构决策**，先做资源预算或进程隔离决策。本 ADR 不强行把方案 B 宣称为满足该预算。
- 待审核方决定是否接受条件 1、是否按方案 B 进入实现前的架构阶段（不进入 E5）。
