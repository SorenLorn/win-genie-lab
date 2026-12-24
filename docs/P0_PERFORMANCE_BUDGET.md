# P0 性能预算与测量方案：Rust macOS Genie 窗口动画（Windows）

> 配套文档：[技术预研](P0_TECHNICAL_RESEARCH.md) · [架构建议](P0_ARCHITECTURE_PROPOSAL.md) · [风险登记册](P0_RISK_REGISTER.md)  
> **重要声明**：本文件中的所有数字均为**设计目标、预算上限或验收阈值**，不是已测得的性能数据。P0 阶段未运行原型/基准测试；P1 实测后必须用原始数据回填并调整本预算，禁止伪造或选择性汇报。

## 1. 指标定义（先统一口径）

| 指标 | 定义 | 采集方式 |
|---|---|---|
| **私有工作集（Private Working Set）** | 进程独占、当前驻留物理内存的部分；任务管理器“内存”列的主要口径 | `Get-Counter "\Process(lumendockd)\Working Set - Private"`，或 `GetProcessMemoryInfo`（`WorkingSetSize` 仅作参考） |
| **Working Set（工作集）** | 含共享 DLL 页的总驻留内存，会随系统裁剪波动 | `Get-Counter "\Process(lumendockd)\Working Set"` / `Get-Process.WorkingSet64` |
| **Private Bytes / Commit** | 进程已提交的私有虚拟内存，比工作集更稳定地反映泄漏 | `Get-Counter "\Process(lumendockd)\Private Bytes"` |
| **CPU（单逻辑核百分比）** | `ΔCPU时间 / Δ墙钟时间`，以单逻辑核为 100%；避免多核归一化歧义 | `GetProcessTimes` 前后差值；`Get-Counter "\Process(...)\% Processor Time"` 辅助交叉验证 |
| **GPU 使用率** | 本进程在 GPU Engine 上的利用率（按引擎/适配器合计） | 任务管理器“GPU”/`Get-Counter "\GPU Engine(*)\Utilization Percentage"`（按 PID 过滤）；动画期间可用 PresentMon 辅助 |
| **句柄/GDI/USER 对象** | 进程句柄数、GDI 对象数、USER 对象数 | `Get-Process.HandleCount`；`GetGuiResources(hProcess, GR_GDIOBJECTS / GR_USEROBJECTS)`（需 P/Invoke） |
| **线程数** | 进程线程数 | `Get-Process.Threads.Count` / `Get-Counter "\Process(...)\Thread Count"` |
| **首帧延迟 `T_first_present`** | 从 Hook 捕获用户动作（或 `RestoreBegin`）到幽灵窗口第一帧真正被 DWM 合成呈现的时间 | 原型内 `QueryPerformanceCounter` 打点（Hook 事件、IPC 收到、快照完成、首帧提交/DwmFlush 返回）；屏幕高速录制辅助验证 |
| **Hook 阻塞时间 `T_hold`** | Hook 回调内阻塞调用线程（应用 UI 线程或 Explorer UI 线程）的时长 | Hook 内打点/共享内存记录；必须区分 Explorer 线程与应用线程 |
| **帧间隔 / 丢帧** | 相邻已呈现帧的时间间隔；超过 `1.5 × 刷新间隔` 记为丢帧 | 原型打点（Present 返回时间）+ 屏幕录制/ETW；记录 p50/p95/p99、最大间隔、丢帧率 |
| **清理完成时间 `T_release`** | 动画结束到幽灵窗口/纹理/DIB/设备/句柄释放完成 | 原型打点 + 动画后 10s 的 `Private Bytes`/`Working Set`/GPU 内存与基线对比 |
| **长跑漂移** | idle 8h 或 10,000 次动画前后基线的变化量 | 定时采样 CSV + `GetProcessMemoryInfo`/句柄/GDI/USER 计数 |

> **口径提醒**：Windows 的工作集可能被内存管理器裁剪，单次读数波动大；判定内存预算应以 **10 分钟稳定空闲后的 60 秒均值 + 分位数** 为准，并同时记录 Private Bytes。GPU 内存（专用/共享）在任务管理器中可能不完全计入进程工作集，必须单独记录。

---

## 2. 设计目标总表（对应用户预算）

| 状态 | 用户目标 | 细化为可验证目标（设计/验收阈值） | 现实性评估 |
|---|---|---|---|
| 后台空闲 | RAM 5–15MB | 稳定空闲（启动 10 分钟后）60s 平均：**Private Working Set ≤ 15MB（目标 5–10MB）**；Private Bytes ≤ 20MB；Working Set（含共享页）≤ 40MB 仅作参考；线程 ≤ 6；句柄 ≤ 120；无 WebView2 子进程 | **可行但偏紧**：纯 Rust 原生 daemon 可达；常驻 D3D/DComp 设备、全尺寸快照缓存、WebView/XAML 会破坏预算 |
| 后台空闲 | CPU 接近 0% | 60s 平均单核 CPU ≤ 0.1%（10 分钟测量 ΔCPU/ΔWall ≤ 0.1%）；无周期 <1s 的定时器/轮询；无动画时 GPU 0% | **可行**：事件驱动 `MsgWaitForMultipleObjectsEx(INFINITE)` + out-of-context WinEvent；需避免 UIA/定时器空转 |
| 动画进行中 | 流畅优先，按需使用 GPU | 帧率跟随显示器刷新率（60Hz 目标 ≥55fps；120Hz 目标 ≥100fps）；p95 帧间隔 ≤1.25×刷新间隔；无连续卡顿（最大间隔 ≤2×刷新间隔）；首帧目标见第 4 节；CPU/GPU/内存预算见第 4 节 | **可行但依赖实现**：R2（D3D11+DComp）优于 R1；需优化网格/避免每帧对象分配、合理节流 |
| 动画结束 | 立即释放临时渲染资源 | 动画结束后 **≤1s** 释放幽灵窗口、DIB、纹理/swapchain/D2D 对象、事件/映射；**10s 内** Private Bytes/Working Set 回到动画前基线 +2MB 内（若保留缓存/设备须计入预算并单独说明） | **可行**：需明确所有权/RAII；D3D 设备是否短时保活需实测权衡 |
| 长时间运行 | 无明显内存增长 | idle 8h：Private Bytes 热身后增长 <1MB/小时且总增长 <3MB；10,000 次动画后：Private Bytes 较基线增长 <5MB、句柄/GDI/USER 无单调增长、线程数稳定、无 GPU 内存泄漏 | **可行但必须 soak 验证**：最大风险是快照缓存/COM/UIA 对象/GDI/事件未释放 |

---

## 3. 空闲资源预算（5–15MB 是否现实？）

### 3.1 预算分解（待 P1 实测校验的假设）

| 组成部分 | 设计预算（Private Working Set） | 说明/风险 |
|---|---|---|
| Rust 可执行代码 + 基础堆/栈 | ~1–3MB | `windows` crate 单态化代码大小会影响工作集；`windows-sys` 更小；可 P1 对比 |
| Win32 消息窗口 + 托盘图标 + 配置/状态表 | <1MB | 原生 Win32 托盘；不常驻任何 UI 框架 |
| IPC 缓冲/日志环形缓冲/定位缓存 | <1–2MB | 缓存必须有界（LRU/TTL）；日志空闲不写盘 |
| 图形库/GPU 设备 | **0（空闲时）** | 不在启动时创建 D2D/D3D11/DComp 设备；图形 DLL 仅在动画时按需加载/使用；动画后释放；不加载 WebView2 |
| 快照缓存 | **0（默认）** | 默认不保留全窗口 DIB；若保留必须限量并计入总预算（见 5.2） |
| 共享系统 DLL 页 | 不计入 Private Working Set / 单独记录 | 工作集含共享页会高于 5–15MB；报告需区分口径 |
| **合计目标** | **Private Working Set 5–10MB（硬上限 15MB）** | 这是设计目标，非实测结论；若 Rust 基线超 15MB，先查 crate/CRT/日志/缓存/图形库加载 |

**现实性判断**：

- 一个**不常驻 WebView/XAML、不常驻 GPU 设备、不缓存全尺寸快照**的 Rust Win32 daemon，5–15MB 私有工作集是**合理可达**的设计目标（TranslucentTB 也宣称 few MB，但它是 C++ 且运行结构不同；不能直接类比）。
- **不可接受**的常驻项：Tauri/WebView2（通常带来数十 MB 的 `msedgewebview2.exe` 进程，必然超预算）、常驻 WinUI/XAML 运行时、每个注入进程创建 D2D 工厂（Windhawk `@include *` 模式会让系统总内存膨胀）、为每个最小化窗口保留 4K DIB（33MB/个）。
- **紧密耦合的权衡**：若 E5 实测 D3D11+DComp 冷启动导致首帧延迟超标，而选择常驻 D3D 设备，空闲工作集/显存可能超出 5–15MB/0 GPU，此时必须在“首帧延迟”与“空闲资源”之间做产品取舍（例如：保持 R1 作为首帧/低端路径，或短时保活并在 idle 一段时间后释放，并重新定义预算）。

### 3.2 空闲验收条件

- 启动完成（托盘就绪 + Explorer Hook 完成）后等待 **10 分钟**，采样 60s×1s：
  - Private Working Set 均值 ≤ 15MB（目标 5–10MB）；p95 ≤ 15MB；
  - Private Bytes 均值 ≤ 20MB；
  - CPU 平均 ≤ 0.1% 单核，1s 采样峰值 ≤ 0.5%（允许偶发系统事件）；
  - GPU 引擎利用率总和非本进程活动时为 0（数值噪声 <0.5%）；无 `msedgewebview2.exe` 子进程；
  - 线程数 ≤ 6（主循环、IPC/渲染等待、UIA 线程可按需懒启动；空闲时尽量少）；句柄 ≤ 120；无每秒/每分钟空转的定时器（可用 ETW/Procmon 或代码审计确认）；
  - 磁盘写入：空闲时 0（除日志轮转/配置保存）；日志默认 level=warn，不写周期心跳。

---

## 4. 动画期间资源预算

### 4.1 时序与延迟目标

| 指标 | 1080p 标准 Win32 窗口目标 | 4K/复杂窗口（D3D/WebView2）目标 | 硬性回退条件（超过则回退原生） |
|---|---|---|---|
| Hook 阻塞目标应用 UI 线程 `T_hold`（应用自身最小化） | ≤ 20ms（目标），**硬上限 50ms** | 同左（若快照慢则用异步/降级） | > 50ms 仍无首帧 ack → 放行原始最小化并继续/取消动画 |
| Hook 阻塞 Explorer UI 线程 `T_hold`（任务栏路径） | **≤ 5ms**（只做 DWM 设置/发消息；绝不等待首帧/不做长 PrintWindow） | 同左 | > 10ms 立即放行并回退 |
| 快照获取（最小化，Hook 线程内 `PrintWindow`） | ≤ 15ms（典型）；≤ 50ms（上限） | ≤ 80ms（上限）；失败→WGC/回退 | > 100ms 或失败 → 回退原生 |
| 首帧呈现 `T_first_present`（Hook 事件→幽灵第一帧被 DWM 呈现） | G1 目标 ≤ 33ms（2 帧@60Hz）；G2 记录空隙帧数，目标 ≤ 1 帧 | ≤ 50ms 目标；否则回退/接受 G2 | > 100ms 且出现明显空隙/闪烁 → 回退原生 |
| 动画总时长 | 默认 350ms（可配 150–800ms） | 同左 | — |
| 恢复快照（daemon，cloaked 窗口） | ≤ 30ms（缓存命中 ≤ 5ms） | ≤ 80ms；失败→回退 | > 150ms → 取消动画、uncloak、原生 |
| 帧间隔（目标刷新率） | 60Hz：p95 ≤ 20.8ms；120Hz：p95 ≤ 10.4ms；最大 ≤ 2×刷新间隔 | 同左（或按设备降级） | 连续丢帧 > 3 帧 → 可提前结束/降级 |
| 清理 `T_release` | ≤ 1s 释放资源；10s 内私有内存回到基线 +2MB | 同左 | 释放失败记 Critical 泄漏 |

> 注：Hook 阻塞 Explorer 的 5ms 目标意味着**不能在 Explorer Hook 里做 `PrintWindow`/UIA/首帧等待**。如果 P1 发现任务栏最小化路径无法由目标进程 Hook 捕获，而必须 Explorer 抓图，则 E2/E3 需要重新评估该路径是否直接回退原生，不能以卡住 Explorer 换取动画。

### 4.2 内存与 GPU 预算（算术依据 + 设计上限）

快照/画布像素内存为算术值（非实测性能）：BGRA8 每像素 4 字节：

- 1080p（1920×1080）：8.3MB；
- 1440p（2560×1440）：14.7MB；
- 4K（3840×2160）：33.2MB。

动画期间（含快照 + 紧致画布 + 纹理/GPU 副本 + 运行时开销）设计上限：

| 窗口规模 | 额外私有内存峰值上限（设计） | GPU 内存/使用 | 备注 |
|---|---|---|---|
| 1080p | ≤ 40MB（典型预计 <25MB） | 仅动画期间；R2 纹理 ~8–16MB + backbuffer | 快照 8.3MB + 画布（可能 1–2×）+ 纹理；动画后全部释放 |
| 1440p | ≤ 70MB | 同上 | 画布 bounded box + sway pad 可能大于窗口 |
| 4K | ≤ 150MB（硬上限 200MB） | R2 纹理 ~33–66MB | 限制画布 ≤ 64MP（mod 上限为 256MB，本项目应更严格/clamp）；超限回退原生或降采样 |

GPU 使用目标：

- 空闲：GPU 0%（无设备/无后台动画）；
- 动画：允许按需使用 GPU；若 R2 可用，优先 GPU 合成（避免 R1 每帧整块 DIB CPU 拷贝）；CPU 渲染线程单帧 p95 目标 ≤ 4ms（R2）/ ≤ 8ms（R1，1080p）；整进程动画期间 CPU 平均目标 ≤ 25% 单逻辑核（4 核以上测试机，R1 可放宽至 40% 但需记录）；不把 GPU 打满导致系统卡顿。
- R1 降级：无 GPU/D3D11 失败/WARP 时允许 CPU 渲染，但必须降低 tile 数/目标帧率，并记录降级状态。

### 4.3 渲染器对比实验（E5）要测的指标

- R1（D2D DCRenderTarget + DIB + `UpdateLayeredWindow`）与 R2（D3D11 + DirectComposition + D2D）分别测：
  - 冷启动设备初始化时间（首次动画 vs 复用设备 vs 动画后释放再建）；
  - 首帧延迟（含快照）；
  - 帧间隔 p50/p95/p99、丢帧率（60Hz/120Hz）；
  - 动画期间 CPU（进程总/渲染线程）、GPU 引擎利用率、额外私有内存/GPU 内存峰值；
  - 动画结束 1s/10s 后工作集/Private Bytes/GPU 内存回到基线的情况；
  - 多显示器/混合 DPI/4K/高刷/RDP/WARP/混合显卡下的稳定性。

**决策规则（建议）**：若 R2 在保持空闲预算（设备不常驻或短时保活不超标）前提下，首帧/帧率/CPU 明显优于 R1，则选 R2 + R1 回退；若 R2 冷启动导致首帧超标或空闲资源不可控，则以 R1 为首版、R2 延后/仅在动画中复用设备并评估。不要为了使用 GPU 而牺牲 5–15MB 空闲目标。

---

## 5. 资源释放与缓存策略

### 5.1 动画结束释放清单

每次动画结束/取消/失败都必须走统一清理路径（RAII/显式 `Drop`）：

- 幽灵覆盖窗口 `DestroyWindow`（若存在）；若使用 DirectComposition，先 `SetRoot(nullptr)`/关闭 target，再销毁窗口；
- 释放 D2D 资源（brush/bitmap/layer/geometry/device context）；
- 释放 D3D11 资源（RTV/SRV/纹理/swapchain/device context/device — 设备是否延迟释放见 5.3）；
- 释放 DIB/共享内存映射（`UnmapViewOfFile`/`CloseHandle`）；
- 释放事件/定时器/句柄；
- 恢复目标窗口状态（若动画失败或恢复中途取消）：取消 cloak（仅自己的）、restore transitions；
- 清除每 HWND 状态表条目；worker/渲染线程回到空闲（不退出也可，但阻塞等待事件，0 CPU）；
- 记录清理时间戳用于 `T_release` 验收。

### 5.2 快照缓存策略（与空闲预算直接冲突）

- **默认策略（满足 5–15MB）**：最小化后**不保留**全尺寸快照；恢复时在目标 cloaked/恢复后重新捕获（daemon 线程 `PrintWindow` 或 WGC）。代价：恢复首帧多一次捕获延迟（需 E3 验证）。
- **备选策略（若恢复延迟不达标）**：
  - 总量上限（例如 ≤ 8MB 总私有内存）的 LRU 缓存，仅缓存小尺寸/最近窗口；
  - 或压缩快照（JPEG/WebP/PNG）——需测编码/解码 CPU 与画质/透明（JPEG 无 alpha，需要额外 mask）；
  - 或仅保留低分辨率缩略图用于首帧，高分辨率画面等恢复捕获后替换（会有画质过渡）；
  - 无论哪种，缓存内存必须计入空闲验收（Private Working Set ≤ 15MB 含缓存）。
- **禁止**：`unordered_map<HWND, full DIB>` 无上限累积（mod 现状）；至少在动画结束、`WM_DESTROY`、Explorer 重启、显示器变更时清理。

### 5.3 D3D11/DComp 设备保活权衡

- 选项 A：**动画结束立即释放设备** → 空闲最干净（工作集/显存≈0），但下次动画冷启动可能增加首帧延迟。
- 选项 B：**短时保活**（如动画结束后 N 秒无动画再释放）→ 连续操作快，但空闲采样可能在“刚动画完”阶段看到 GPU/内存；需在稳态空闲（10 分钟后）归零，且评估保活期间是否超出瞬时预算。
- 选项 C：**常驻设备** → 不推荐，除非实测设备本身工作集/显存极低且 5–15MB/0 GPU 目标可放宽；需用户/产品明确同意。
- P1 必须测 A/B/C 的冷启动时间、稳态空闲占用、连续操作首帧延迟，再决定。

---

## 6. 长时间运行与泄漏预算

### 6.1 测试场景

1. **Idle soak**：开机自启后静置 8 小时，不做任何窗口操作；每 30s 采样一次内存/CPU/句柄/线程/GDI/USER；验证后台无轮询、无缓慢泄漏。
2. **Animation soak**：自动化脚本循环最小化/恢复一个 1080p 标准测试窗口 10,000 次（间隔 500ms–1s），每 100 次采样；验证每动画资源释放、无句柄/GDI/USER/线程增长、内存不单调增长。
3. **Explorer resilience**：强制结束 Explorer（或 `taskkill /f /im explorer.exe` 后由系统重启）20 次，混合动画进行中杀 Explorer；验证 daemon 不崩、重新注入、无残留幽灵窗口/动画状态。
4. **Daemon crash**：动画进行中杀 daemon 进程；验证 Hook 看门狗还原 cloak/transitions，目标窗口正常可见/最小化，无“永远不可见”窗口。
5. **Mixed stress**：多窗口同时最小化/恢复、4K 窗口、最大化窗口、多显示器窗口、视频播放窗口、DPI 变化、睡眠/唤醒；验证回退与清理。

### 6.2 长期验收阈值（P1 建议）

- Idle 8h：热身后 Private Bytes 增长 <1MB/h 且总增长 <3MB；Private Working Set 均值 ≤15MB；句柄/GDI/USER/线程数无单调上升；CPU 总消耗对应 <0.1%/核。
- 10,000 次动画：结束后 Private Bytes 相对基线增长 <5MB；Working Set 增长 <5MB；句柄数量回到基线 ±10；GDI/USER 对象回到基线 ±10；无幽灵窗口残留；无 `g_AnimActive` 类状态残留（可通过状态查询验证）。
- Explorer 20 次重启：无 daemon 崩溃；每次重新注入成功（或安全模式明确记录）；无崩溃循环；无永久残留 Window 状态。
- Daemon 被杀：100% 窗口恢复可见/状态正常（除可能的一帧显现），无窗口留在 cloaked/transition 禁用。

---

## 7. 测量方法与工具

### 7.1 工具清单

| 目的 | 工具 | 备注 |
|---|---|---|
| CPU/内存/句柄/线程/IO 采样 | Windows 内置 `Get-Counter` / `typeperf`（Performance Counters）、PowerShell `Get-Process`、`GetProcessMemoryInfo`（P/Invoke/`psutil`） | 记录 CSV 原始数据，含时间戳；不要只截 Task Manager 截图 |
| CPU 时间精确测量 | Win32 `GetProcessTimes`（用户+内核）前后差值 | 计算“单逻辑核 %”，避免多核归一化误差 |
| GDI/USER 对象 | `GetGuiResources(hProcess, GR_GDIOBJECTS/GR_USEROBJECTS)` | 通过 PowerShell `Add-Type` P/Invoke 或小型测试工具 |
| GPU 使用率/显存 | 任务管理器性能页、`Get-Counter "\GPU Engine(*)\Utilization Percentage"`、`GPU Adapter Memory`；PresentMon（Intel 开源）辅助帧呈现 | 按 PID 过滤；区分适配器/引擎 |
| 帧呈现与丢帧 | 原型内 `QueryPerformanceCounter` 打点（首帧/每帧 Present 返回）；ETW（DWM/PresentMon）；高帧率屏幕录制（OBS/FFmpeg，120/240fps） | 打点需可导出 CSV；区分“提交时间”与“呈现时间” |
| 视觉闪烁/空隙验收 | 120/240fps 屏幕录制 + 逐帧回放；必要时高速相机拍屏幕 | 检查恢复瞬间有无黑帧/白帧/桌面帧；最小化有无窗口先消失空隙 |
| 首帧/阻塞打点 | Hook DLL 与 daemon 共享内存环形缓冲/日志（动画后汇总输出） | 记录 `event_time`, `hook_enter/exit`, `ipc_recv`, `capture_done`, `first_present`, `teardown_done` |
| 稳定性 | 自动化 PowerShell/Python 脚本调用 Win32 API 驱动测试窗口 `ShowWindow`/`SetWindowPlacement`/任务栏 UIA Invoke/鼠标注入 | 记录每次结果、错误码、Explorer PID、窗口可见/cloak 状态 |
| 系统事件/崩溃 | Event Viewer（Application/DWM）、WER 崩溃转储、Explorer 重启日志 | 记录 Explorer/daemon 崩溃事件与堆栈（若有） |

### 7.2 示例采集命令（P1 使用，P0 未执行）

```powershell
# 空闲/动画采样（示例：进程名 lumendockd）
Get-Counter -Counter @(
  '\Process(lumendockd)\Working Set - Private',
  '\Process(lumendockd)\Working Set',
  '\Process(lumendockd)\Private Bytes',
  '\Process(lumendockd)\% Processor Time',
  '\Process(lumendockd)\Handle Count',
  '\Process(lumendockd)\Thread Count',
  '\Process(lumendockd)\IO Data Bytes/sec'
) -SampleInterval 1 -MaxSamples 600 | Export-Counter -FileFormat csv -Path .\idle_10min.csv

# 结构/基线
Get-Process lumendockd | Select-Object Id, StartTime, WorkingSet64, PrivateMemorySize64, HandleCount, @{n='Threads';e={$_.Threads.Count}} | ConvertTo-Json
```

> 说明：`% Processor Time` 在多核计数器中的归一化取决于工具，最终报告使用 `GetProcessTimes` 的 ΔCPU/ΔWall 计算单核百分比并注明逻辑核数。

### 7.3 测试环境矩阵

| 维度 | 取值 |
|---|---|
| OS | Windows 11 22H2（22621）、23H2（22631）、24H2（26100）；可选 25H2（若已发布/可获取）；Windows 10 22H2（19045）仅作兼容性参考 |
| 硬件 | 桌面 x64（Intel/AMD）；笔记本混合显卡（iGPU + dGPU）；至少 4 核 8 线程；8GB/16GB+ RAM |
| 显示 | 1920×1080@60、2560×1440@60/144、3840×2160@60；双屏（含不同分辨率/刷新率、副屏在主屏左侧负坐标） |
| DPI | 100%、125%、150%、200%；混合 DPI 双屏 |
| 电源 | AC 供电、电池模式（如笔记本） |
| 任务栏配置 | Windows 11 居中/左对齐；单屏/多屏；水平底部（v1 主测）；顶部/侧边/自动隐藏列为兼容性/降级测试 |
| 应用样本 | Notepad（Win32）、Explorer（Win32/特殊）、Edge（Chromium）、Firefox、VS Code（Electron）、Windows Terminal（WinUI/DirectComposition）、Calculator（UWP/WinUI，若当前系统版本可用）、4K 视频播放窗口、Mica 窗口（Win11 Notepad/Explorer）、管理员权限窗口（应跳过）、全屏游戏/反作弊（应排除） |
| 权限 | 普通用户（主测试）；管理员窗口（验证回退）；受保护进程/安全桌面（验证不崩溃/不注入） |
| 会话 | 本地交互；可选 RDP/虚拟机/WARP 兼容性测试 |

### 7.4 记录规范（反造假/可复现）

- 每次测试记录：日期、Windows build（`winver`/`[Environment]::OSVersion`）、硬件（CPU/GPU/驱动版本）、显示器配置/缩放、电源计划、应用版本、测试脚本版本、daemon/Hook 版本。
- 保存原始 CSV/日志/录制文件与汇总表；报告中的数值必须可追溯到原始文件。
- 分别报告均值、p50/p95/p99、最大值、样本数；不要只报最佳一次或剔除不利样本而不说明。
- 失败/回退次数与原因必须报告（覆盖率分母包含所有尝试，而非只算成功动画）。
- 未测量的项写“未测/待测”，禁止估算填入表格冒充实测。

---

## 8. P1 验收标准（Gate 汇总）

### 8.1 硬性门槛（所有必须通过才可进入 P2 / 完整开发）

| # | 验收项 | 通过标准 | 测量/证据 |
|---|---|---|---|
| H1 | 空闲资源 | 10min 稳态：Private Working Set ≤15MB（目标 5–10MB）、Private Bytes ≤20MB、CPU ≤0.1% 单核、GPU 0%、无 WebView2 常驻 | 60s×1s Counter + GetProcessTimes + 任务管理器/GPU 计数器 |
| H2 | Explorer 稳定性 | 1000 次最小化/恢复 + 20 次杀 Explorer + 杀死 daemon：无 Explorer 崩溃/挂起；无窗口残留 cloaked/transitions 禁用；重注入/安全模式有效 | 自动化脚本 + 事件日志 + 状态查询/目视 |
| H3 | 恢复视觉质量 | 120fps 录制逐帧检查：标准 Win32 应用恢复无可见黑帧/白帧/桌面帧；最小化空隙 ≤1 帧（或 G1 首帧 ≤33ms） | 屏幕录制 + 打点 |
| H4 | 时序与阻塞 | Explorer Hook 阻塞 ≤5ms（p95）；应用 Hook 阻塞 ≤50ms 硬上限；超时 100% 回退原生 | Hook 打点 + 注入测试 |
| H5 | 截图与定位 | 标准应用快照成功率 ≥95%（失败回退不算崩溃）；任务栏定位准确率 ≥95%（非合并单窗口场景，误差 ≤图标宽度）；UIA 不阻塞 UI 线程 >20ms | E3/E4 矩阵 |
| H6 | 动画性能 | 1080p 标准窗口：60Hz 下 p95 帧间隔 ≤20.8ms、丢帧率 ≤1%；动画期间 CPU/GPU 不导致系统卡顿；首帧目标达标 | 打点 + PresentMon/录制 |
| H7 | 资源释放与长跑 | 动画结束后 1s 内释放临时资源、10s 内私有内存 ≤基线+2MB；10,000 次动画后 Private Bytes 增长 <5MB、句柄/GDI/USER 稳定；8h idle 无泄漏 | Soak 原始 CSV |
| H8 | 兼容性/回退 | 高完整性、受保护、UWP/不支持的窗口、全屏游戏：不注入/明确跳过/回退原生，不崩溃、不残留状态 | 测试矩阵 |
| H9 | 许可证 | 无 GPL 代码复制；MIT/第三方声明清单完成；Potassiumuncher 来源问题已解决或未复用其代码 | 代码/依赖审计 |

### 8.2 软性目标（可迭代，但需记录）

- 首帧延迟低于目标值（如标准 1080p G1 ≤16ms）；
- GPU 渲染（R2）在不破坏空闲预算前提下可用；
- 多显示器/混合 DPI/顶部或侧边任务栏/自动隐藏任务栏支持（可先降级）；
- 内存基线接近 5MB 下限；
- 支持更多应用类型（WinUI 3/UWP 等）。

> 如果 H1–H9 任一硬门槛失败：先收窄产品范围（例如仅支持标准 Win32 + 仅正常权限 + 接受 G2 1 帧空隙）并重新评审；如果核心 H2/H3/H6 无法达成且无可行降级，则结论转为 NO-GO，停止实现。

---

## 9. 结论：目标现实性总结

| 用户目标 | 结论 | 关键条件 |
|---|---|---|
| 空闲 RAM 5–15MB | **有条件现实** | 纯 Rust 原生 daemon；无 WebView/XAML/GPU 常驻；默认不缓存全尺寸快照；需 P1 实测基线 |
| 空闲 CPU 接近 0% | **现实** | 阻塞消息循环 + WinEvent/等待句柄事件驱动；无轮询/周期定时器 |
| 动画流畅按需用 GPU | **有条件现实** | R2（D3D11+DComp）或优化后的 R1；解决设备冷启动/首帧延迟与每帧对象分配；实测帧时间 |
| 动画结束立即释放 | **现实** | 明确资源所有权/RAII；统一 teardown；实测 T_release/内存回落 |
| 长时间运行无明显增长 | **现实但需验证** | 有界缓存/LRU + 窗口销毁/Explorer 重启清理 + 8h/10k 次 soak |

**最需要实测的两个性能矛盾**：

1. **快照缓存 vs 空闲内存**：保留全尺寸快照可降低恢复首帧延迟，但 4K 单窗口 33MB 直接超预算；默认不缓存、恢复时重捕获，需 E3 验证延迟。
2. **D3D11/DComp 设备冷启动 vs 空闲资源**：常驻设备可降低首帧延迟，但破坏 5–15MB/GPU≈0；立即释放空闲最干净但可能增加首帧延迟。该权衡必须由 E5 原始数据决定，不能凭直觉承诺。

---
