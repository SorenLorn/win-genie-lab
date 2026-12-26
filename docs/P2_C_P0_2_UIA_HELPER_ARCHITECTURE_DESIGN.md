# P2-C-P0-2：独立短生命周期 UIA Helper 进程架构设计

> 阶段：P2-C-P0-2（仅架构设计，待架构审核）  
> 日期：2026-12-26  
> 仓库：`G:\Github-Warehouse\Lumen Dock`  
> 基线：`main` @ `7b3fda9`  
> 状态：**仅新增本设计文档；未修改任何产品源码、未提交、未推送；不得自动进入实现阶段**

---

## 0. 结论摘要

本设计承接 `docs/P2_C_P0_1_UIA_IDLE_RESOURCE_REMEDIATION.md` 的推荐方案 1：

- 将 UIA/COM 激活、任务栏按钮枚举、AppId/标题/进程名唯一性解析全部移入**独立的短生命周期 helper 进程**（`lumen-uia-helper.exe`）。
- `lumendockd` 只保留：光标快速路径、纯值缓存（`uia_cache`）、异步调度器（有界队列 + 去重 + 看门狗）、进程/IPC 生命周期管理与响应校验。
- daemon **不链接、不加载 UIA/COM**，不调用 `CoInitializeEx` / `CoCreateInstance` / `CUIAutomation*` / `IUIAutomation*`；helper 每个任务只处理一次查询，写出一个响应后正常退出，Windows 在进程退出时回收其全部 UIA/COM DLL、线程和句柄。
- 缓存命中（含光标快速路径）完全绕过 helper；只有缓存未命中时由 anim worker 非阻塞投递请求并照旧返回 `target_unresolved`，首帧安全失败语义不变。
- 硬超时、Job Object 兜底、有界并发/队列、无自动重试、退避与熔断、响应校验共同保证：不无限等待、不无限重试、不因 helper 故障阻塞主循环、不产生孤儿进程、不降低 P2-B 的定位安全性与唯一性规则。

本阶段只产出设计，不写实现代码；所有新增 crate、字段、常量均为实现阶段的契约建议，需评审确认后实施。

---

## 1. 范围与约束

### 1.1 本设计覆盖

1. daemon 内 UIA 调度、通信、超时/回收、并发去重、安全边界；
2. helper 进程的职责、启动路径、协议、退出与故障模型；
3. P2-B 目标定位、缓存、`target_unresolved` 安全失败与唯一性解析的不回归；
4. 资源所有权划分及 P0 空闲预算（Handle ≤120、Threads ≤6、PWS/Private Bytes、无空闲辅助进程）的验证方式；
5. 测试方案、风险清单与回滚方案。

### 1.2 非目标与硬边界

- **不改变** Hook DLL、共享内存快照格式、`SnapshotHeader`/`HookEvent`、cloak 握手、命名事件语义与 `rollback_event` 行为。
- **不改变** P0 阈值（`docs/P0_PERFORMANCE_BUDGET.md` 原文不改）。
- **不改变** P2-B 解析规则：`AppId → 标题 → 进程 stem` 三层唯一性优先、`Ambiguous/Unresolved` 永不产生 `target_x`、应用按钮过滤、rect 有效性规则、不取首个、不回退中点 960。
- **不把** UIA Invoke 能力暴露给 daemon 的 helper 协议；`uia-invoke` 仅作为人工诊断 CLI 保留在 helper 侧（或后续独立移除），daemon 永不调用。
- **不**在 daemon 进程内保留任何“临时/降级进程内 UIA”开关；回滚走安全降级或整体回退，不回到进程内 UIA 路线。
- **不**添加网络通信、文件系统持久化、注册表写入或第三方常驻进程。

---

## 2. 现状检查与关键问题分析

### 2.1 现有调用链（代码证据，基线 `7b3fda9` + 既有未提交修改）

| 组件 | 位置 | 现状 |
| :--- | :--- | :--- |
| daemon 入口/主循环 | `crates/daemon/src/daemon.rs:547-644` | 隐藏消息窗口 `LumenDockDaemonWnd` + `GetMessageW`；Hook 事件经 `LumenDockHookEvent`（`:566-568`）进入 mpsc，由单个 `lumen-anim-worker` 线程顺序 `handle_event`（`:554-563`）；无其他常驻线程/服务 |
| 事件处理与失败回滚 | `crates/daemon/src/daemon.rs:343-545`、`:325-341` | `handle_event` 顺序处理事件；`target_for` 失败等 4 条路径调用 `rollback_event`（解 cloak、恢复 transitions、signal `done`） |
| 目标定位 | `crates/daemon/src/daemon.rs:258-308` | 光标在任务栏 rect 内直接走 `cursor_x` 快速路径并写缓存；否则 `cache_get`；未命中调用 `spawn_uia_lookup` 后立即 `Err("target_unresolved")`，无中点回退 |
| 缓存 | `crates/daemon/src/daemon.rs:162-223` | `HashMap<isize, CacheEntry>`：`x`、`taskbar_hwnd`、`taskbar_rect`、`at_ms`；TTL 60s、容量 64、布局/HWND/TTL 校验；只缓存 `Unique` 与光标快速路径结果，无 COM/UIA 对象 |
| 并发去重 | `crates/daemon/src/daemon.rs:225-256` | `uia_inflight: HashSet<isize>` + 每次 miss `std::thread::spawn` 一个 detached 查询线程，无显式超时/回收/进程隔离；`spawn_uia_lookup` 完成后 `cache_put`（存在 P2-B F-2 竞态） |
| UIA 查询 | `crates/daemon/src/uia.rs:337-399` | 查询线程内 `CoInitializeEx(MTA)` → `CoCreateInstance(CUIAutomation8/CUIAutomation)` → `ElementFromHandle(tray)` → `FindAll(Descendants)` 枚举按钮 → `resolve_target`；`ComGuard`（`:123-131`）配对 `CoUninitialize` |
| 唯一性解析 | `crates/daemon/src/uia.rs:133-253` | `is_taskbar_app_button`、`appid_matches_window`（AppId 不等/路径/basename/stem ≥4 子串）、`decide_tier`（0→下一层，1→Unique，>1→Ambiguous，rect 校验 `right > left && left < monitor_right - 50`）、`resolve_target`；`Ambiguous/Unresolved` 的 `target_x()` 恒为 `None` |
| 诊断 CLI | `crates/daemon/src/daemon.rs:751-778`、`:769-778`，`crates/daemon/src/main.rs:84-113` | `lumendockd uia-test` / `uia-invoke` 与 daemon 同二进制、同进程；`uia-invoke` 使用 `InvokePattern`/LegacyIAccessible，仅诊断用途 |
| Hook/daemon 现有 IPC | `crates/protocol/src/lib.rs:142-164`、`crates/daemon/src/daemon.rs:81-160,566-568` | 共享内存快照 section + 5 个命名事件（FirstFrame/Mapped/Done/Uncloak/Uncloaked）+ 窗口消息；无通用 IPC server/管道，无 helper 机制；协议无 Windows 依赖 |
| Cargo 依赖 | `crates/daemon/Cargo.toml` | daemon 直接依赖 `windows` 的 `Win32_UI_Accessibility`、`Win32_System_Com`、`Win32_System_Ole`、`Win32_System_Variant`（当前仅供 `uia.rs` 使用） |

### 2.2 现状根因（来自 P2-C-P0-1，已实测，不重复验收）

- daemon 内首次触发 UIA/COM 后，`uiautomationcore.dll`/`UiaManager.dll` 等运行时在进程内一次性常驻：句柄约 `94 → 180`（+86）、线程 +4、后续 10 次触发平台恒为 180；180s 长空闲后仍 175 句柄（+81），无法通过释放 COM 对象、`CoUninitialize` 或 `CoFreeUnusedLibrariesEx` 回收。对象引用本身无泄漏（探针 126 created / 126 released，live=0）。
- 根因不是代码可修的泄漏，而是**进程内 UIA 运行时的常驻成本**；因此必须把 UIA/COM 隔离到独立进程，由进程退出触发 OS 回收。

### 2.3 任务要求的 10 项分析结论

| # | 问题 | 设计结论（详见对应章节） |
| --- | --- | --- |
| 1 | UIA 激活和查询真实调用链 | `HandleEvent → handle_event → target_for → spawn_uia_lookup → lookup_taskbar_button → CoInitializeEx/CoCreateInstance/ElementFromHandle/FindAll/resolve_target → cache_put`；唯一性解析在枚举之后完成（§2.1、§3） |
| 2 | 哪些留 daemon，哪些隔离到 helper | daemon 留：事件/回滚、光标快速路径、缓存、调度器、进程/超时/响应校验；helper 独占：COM 初始化、UIA 对象/DLL、按钮枚举、窗口信息读取、三层唯一性解析（§3、§10） |
| 3 | cache hit 是否完全绕过 Helper | 是。光标在任务栏内走快速路径；有效缓存命中直接返回 `target_x`；两者不进入调度器、不启动进程、不触碰 helper（§5.1、§11） |
| 4 | cache miss 如何异步请求 Helper | `target_for` 在 anim worker 中非阻塞投递请求后立即返回 `Err("target_unresolved")`，保持现有安全失败/`rollback_event`；lazy supervisor 线程异步启动 helper、等待退出、校验响应并写缓存（§4、§5） |
| 5 | Helper 启动、响应、超时、退出、异常恢复 | 绝对路径启动 + Job Object + 限制句柄继承；固定二进制请求/响应；硬超时 2000ms 到点强杀 + 有界回收；正常返回后 exit(0)；崩溃/超时/畸形/缺失均安全失败、清 inflight、退避/熔断，无自动重试（§4、§7） |
| 6 | 并发 cache miss 如何去重 | 单 supervisor、`MAX_CONCURRENT_HELPERS=1`、`hwnd` 级 `in_flight/queued` 去重、有界队列（8）、队列过期丢弃、每 key 负结果冷却、全局最小间隔/速率限制（§8） |
| 7 | Helper 崩溃、无响应、恶意/异常窗口响应 | 崩溃/EOF/非零退出：失败清理 + 退避；无响应：硬超时终止 + Job 兜底 + 有界回收；异常窗口/UIA provider：helper 侧有界枚举、出错/截断 fail-closed、不调用 Invoke、目标 HWND/PID 前后校验；daemon 侧严格校验响应字段与范围，校验失败丢弃不缓存（§7、§9） |
| 8 | 如何避免 daemon 加载 UIA DLL / 初始化 COM | 独立 helper crate + 独立可执行文件；daemon 删除 `uia.rs`/`mod uia`/UIA CLI 与 `windows` 的 Accessibility/Com/Ole/Variant 特性；不依赖 helper crate（协议放无 Windows 依赖的薄 crate）；实现后做源码/导入表/运行期模块三重验证（§10） |
| 9 | Helper 启动路径、进程权限、参数验证、协议与安全边界 | daemon 可执行文件同目录绝对路径（`current_exe().parent()/lumen-uia-helper.exe`），不走 PATH/shell/用户参数；同用户同完整性级别、不请求提权、`CREATE_NO_WINDOW`；Job Object（KillOnJobClose、ActiveProcessLimit=1）、仅继承 stdin/stdout 管道；固定 44/96 字节版本化协议、严格校验；匿名管道无全局命名空间；helper 仅 lookup、无网络/文件/回调（§5、§9） |
| 10 | 如何保证 P2-B 不回归 | 解析算法原样迁入 helper（测试随迁/保留）；daemon 只接受 helper 的 `Unique` 结果并校验 taskbar 身份/rect/TTL 后写缓存；`Ambiguous/Unresolved` 不缓存、不产生 target、`target_unresolved` 安全失败与 `rollback_event` 原样；顺带以查询起点/布局/缓存时间戳守卫关闭 F-2 覆盖竞态，不改解析规则（§11） |

---

## 3. 总体架构与进程边界

### 3.1 为什么必须独立进程与新 crate

- 在同一进程内即使卸载/释放所有 COM 对象，`uiautomationcore.dll`/`UiaManager.dll` 的运行时常驻资源仍不退出（P2-C-P0-1 §4、§8.1 已证明）。因此 helper 必须是**独立进程**，通过进程退出让 OS 回收。
- 不能在 `lumendockd` 二进制里保留 `uia-test`/`uia-invoke` 或其他 UIA 调用路径再用参数关闭；否则 daemon 仍链接 UIA/COM 代码与特性，存在误触发加载的风险且无法通过导入表审计。实现时必须把 COM/UIA 查询代码与 daemon 彻底拆开。
- 推荐 workspace 拆分（仅为设计，不在本阶段创建）：
  - `crates/uia-helper-protocol`（库）：纯协议类型、常量、编解码与校验，无 Windows 依赖、无 `windows`/COM 依赖。
  - `crates/uia-helper`（bin）：`lumen-uia-helper.exe`；拥有 `windows` 的 `Win32_UI_Accessibility`、`Win32_System_Com`、`Win32_System_Ole`、`Win32_System_Variant` 与最少量的 `windows-sys` 窗口/进程/显示器查询代码；同时容纳纯 `resolve_target` 及原 `uia.rs` 解析单测（可放 `src/resolver.rs` 只依赖纯类型）。
  - `crates/daemon`：只依赖 `uia-helper-protocol` 与既有依赖；新增 `uia_scheduler.rs`（或 `uia_helper_client.rs`）管理 supervisor/进程/Job/排队；保留 `win.rs` 中非 COM 的窗口与任务栏查询；删除 `crates/daemon/src/uia.rs` 的 COM 查询与 `mod uia`。
- 不修改 `lumen-protocol` 的共享内存/事件结构；新 helper 协议完全独立，避免触碰 Hook 协议版本 `PROTOCOL_VERSION = 1`。

### 3.2 进程架构图

```mermaid
flowchart LR
    subgraph Explorer["Explorer/Foreground window (external)"]
        TK["Shell_TrayWnd / taskbar buttons"]
        APP["Target app HWND"]
    end

    subgraph Hook["Injected Hook DLL (unchanged)"]
        H["Snapshot + named events + cloak handshake"]
    end

    subgraph Daemon["lumendockd process (no UIA DLL / no COM init)"]
        ML["Main message loop (GetMessageW)"]
        AW["lumen-anim-worker (sequential handle_event)"]
        TF["target_for: cursor fast path + uia_cache"]
        SCH["UIA supervisor thread (lazy; bounded queue; watchdog)"]
        JOB["Job Object (KillOnJobClose, ActiveProcessLimit=1)"]
        LOG["Rate-limited diagnostic logs"]
    end

    subgraph Helper["lumen-uia-helper.exe (per request; short-lived)"]
        HP["stdin request -> validate"]
        COM["CoInitializeEx(MTA) -> CUIAutomation8/8 fallback"]
        ENUM["ElementFromHandle(tray) -> FindAll -> cap"]
        RES["AppId -> title -> process_stem resolver"]
        OUT["stdout fixed 96-byte response -> exit(0)"]
    end

    H -->|"Hook msg + shared snapshot"| ML
    ML --> AW
    AW --> TF
    TF -->|"cache hit or cursor fast path"| AW
    TF -->|"cache miss: enqueue (non-blocking) then target_unresolved"| SCH
    SCH -->|"CreateProcessW via absolute path"| HP
    SCH -->|"stdin 44-byte request; stdout 96-byte response"| JOB
    JOB --> Helper
    HP --> COM --> ENUM --> RES --> OUT
    ENUM -->|"read-only UIA properties"| TK
    RES -->|"WindowInfo (title/exe/PID) + IsWindow"| APP
    OUT -->|"exit wake + pipe closed"| SCH
    SCH -->|"validated Unique -> cache_put (pure value)"| TF
    SCH --> LOG
```

### 3.3 缓存未命中时序图

```mermaid
sequenceDiagram
    participant AW as lumen-anim-worker
    participant TF as target_for / cache
    participant SCH as UIA supervisor
    participant HLP as lumen-uia-helper.exe
    participant JOB as Job Object
    participant UIA as UIA/COM runtime (helper only)

    AW->>TF: target_for(header)
    alt cursor inside taskbar
        TF-->>AW: target_rect(cursor_x); cache_put; no helper
    else cache hit valid
        TF-->>AW: target_rect(cached x); no helper
    else cache miss
        TF->>SCH: enqueue_if_absent(hwnd, tray, rect, now) (non-blocking)
        TF-->>AW: Err("target_unresolved")
        Note over AW: rollback_event (uncloak/transitions/done) as before
        SCH->>JOB: create/assign suspended process then resume
        SCH->>HLP: write 44B request, close stdin write end
        HLP->>UIA: CoInitializeEx(MTA) + CoCreateInstance
        UIA-->>HLP: buttons + window info
        HLP->>HLP: resolve_target (uniqueness-first)
        HLP-->>SCH: 96B response, flush, exit(0)
        SCH->>SCH: WaitForSingleObject(exit, hard deadline)
        alt exit in time + valid response
            SCH->>SCH: validate magic/version/id/status/range/layout
            SCH->>TF: cache_put only if Unique and layout/timestamp guard passes
            SCH->>SCH: clear inflight; log sanitized UIA_RESOLVED/UIA_EMPTY
        else timeout or crash/malformed
            SCH->>HLP: TerminateProcess (if still alive)
            SCH->>SCH: bounded reap; discard result; cooldown/backoff
        end
    end
```

---

## 4. daemon 侧职责与并发模型

### 4.1 职责拆分

| 职责 | 归属 | 说明 |
| :--- | :--- | :--- |
| 窗口消息循环、Hook 事件接收、事件队列 | daemon 主线程 / `lumen-anim-worker` | 不因 helper 等待；`send` 到 worker 的通道保持现有行为 |
| `target_for` 快速路径与缓存 | daemon anim worker | 光标快速路径、`cache_get` 同步返回；miss 只做非阻塞 enqueue |
| `uia_cache` | daemon | 纯值 `CacheEntry`，不存 COM/UIA 对象、不存进程/管道句柄 |
| UIA supervisor | daemon（懒启动独立线程） | 唯一负责启动 helper、超时、回收、解析响应、校验、写缓存、退避/熔断、清理 |
| 目标定位解析（AppId/标题/stem 唯一性） | helper | daemon 不做解析、不读取窗口标题/进程路径做 UIA 匹配 |
| COM/UIA 生命周期 | helper | 仅 helper 进程内 `CoInitializeEx`/`CoCreateInstance`/`CoUninitialize`，随进程退出回收 |
| 任务栏/系统窗口探测 | daemon（既有 `win::find_taskbar_for_rect` 等）+ helper 内复核 | daemon 仍决定目标任务栏与快速路径；helper 独立计算/校验 tray/monitor 并返回观测布局 |

### 4.2 线程与生命周期

- 不新增常驻线程在空闲态：采用**懒启动单 supervisor 线程**。
  - 首次 cache miss 时，`target_for` 在短临界区内初始化 supervisor（线程 + Job Object 可懒创建）并投递请求；初始化失败（线程创建/Job 创建失败）直接安全失败并进入全局冷却，不影响主循环。
  - supervisor 线程阻塞等待任务/退出信号；无任务且无运行中 helper 超过 `SUPERVISOR_IDLE_EXIT_MS = 15_000 ms` 时，自行关闭 Job Object（确保无活动 helper）、退出线程；状态回到 `Stopped`，daemon 空闲线程回到基线（主循环 + anim worker + 环境临时线程）。
  - supervisor 退出后留下 `uia_cache` 纯值缓存（缓存命中不依赖 supervisor）；下次 miss 重新懒启动。
- 主循环/anim worker 永不 `join` supervisor、永不等待管道/进程；只做有界内存操作。
- 锁纪律：调度器状态锁只在 enqueue/dequeue/状态转移的极短临界区持有；**进程创建、写管道、等待退出、读取/解析响应、TerminateProcess/回收均在锁外执行**，避免持锁阻塞。
- 关闭：
  - 正常 `WM_CLOSE` 退出时，`run_daemon` 返回前调用 `uia_scheduler::shutdown(deadline)`：置 `ShuttingDown`、清空 pending、向 supervisor 发停止；supervisor 若有活动 helper，先 `TerminateProcess`（若未退出）并有界等待退出，再关闭 Job、退出线程；daemon 最多等待 `SUPERVISOR_JOIN_TIMEOUT_MS = 500 ms`，超时则继续退出（Job 的 `KILL_ON_JOB_CLOSE` 会终止 helper，防止残留）。
  - daemon 崩溃/被强杀：Job 对象句柄随进程关闭，`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` 由 OS 终止所有已分配 helper；helper 不创建子进程（`ActiveProcessLimit=1`），无孤儿。

### 4.3 启动路径与进程创建实现要求

- **路径解析**：`std::env::current_exe()`（或 `GetModuleFileNameW`）→ 父目录 → `lumen-uia-helper.exe`；只接受该固定同目录路径。
  - 不通过 `PATH`、`cmd.exe`、shell、Working Directory 或环境变量查找/覆盖可执行文件；不把任何来自 Hook/窗口/用户的数据放入命令行。
  - 启动前检查路径为普通文件（可选对比版本/大小）；缺失视为 `helper_unavailable` 失败（不崩溃）。
  - 测试如需注入替身 helper 路径，只允许通过 `DaemonConfig` 的测试专用字段（编译期或显式测试构造）传入，不开放生产环境变量覆写。
- **命令行**：无用户参数；固定空参数或固定内部标记（例如仅靠 stdin 协议，推荐无参数）。
- **权限**：与 daemon 同用户、同令牌、同完整性级别；不调用 `runas`/UAC，不请求管理员，不设置 `CREATE_NEW_CONSOLE`；使用 `CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT`（以及实现需要的 `EXTENDED_STARTUPINFO_PRESENT`）；不传 `CREATE_BREAKAWAY_FROM_JOB`。
- **Job Object**：创建带 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` 与 `JOB_OBJECT_LIMIT_ACTIVE_PROCESS`（`ActiveProcessLimit = 1`）的 Job；用 `CreateProcessW(..., CREATE_SUSPENDED, ...)` 创建 helper，先 `AssignProcessToJobObject` 成功后再 `ResumeThread`。
  - `AssignProcessToJobObject` 失败（例如宿主环境 Job 限制/嵌套 Job 不支持）→ 立即 `TerminateProcess` 挂起的 helper、关闭全部句柄，按 `spawn_failure` 安全失败并退避；**不允许无 Job 保护地运行 helper**（若评审要求兼容受限环境，只能作为显式禁用开关返回 `target_unresolved`，不能静默放宽回收保证）。
- **句柄继承**：仅允许 helper 继承 stdin（子端读）与 stdout（子端写）两个管道句柄；优先使用 `STARTUPINFOEXW` + `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` 显式白名单（否则必须验证 `CreateProcessW` 的继承行为并确保 daemon 的 snapshot/event/job 等句柄均不可继承、无泄漏）；父进程在创建后立即关闭子端管道句柄；stderr 设为 `NUL`（`Stdio::null()`），不创建 stderr 管道以避免未读日志阻塞与日志注入。
- **最小环境**：可继承同用户环境（Windows 加载器需要 `SystemRoot` 等），但不向 helper 传入额外路径/开关；helper 不读取用户可写配置来决定行为。

---

## 5. 请求与响应协议

### 5.1 传输层与 framing

- 传输：`CreateProcessW` 创建的匿名管道（stdin 父写子读，stdout 父读子写）；**不使用**全局命名管道/窗口消息/共享内存，避免命名空间抢占、ACL 配置与跨会话访问问题。
- 编码：固定长度小端二进制（与仓库 `lumen-protocol` 风格一致），无字符串、无 JSON 解析器、无动态长度；所有整数显式序列化，避免结构体对齐差异。
- 一次进程一条请求、一条响应：
  1. daemon 向 stdin 写入恰好 `REQUEST_SIZE = 44` 字节后关闭 stdin 写端；
  2. helper 读取恰好 44 字节（`read_exact`），校验后执行；
  3. helper 向 stdout 写入恰好 `RESPONSE_SIZE = 96` 字节并 flush，随后关闭 stdout、正常退出（退出码按 §5.4）；
  4. daemon 等待 helper 退出（带硬超时），退出后读取 stdout 管道剩余字节；必须恰好 96 字节且无多余字节，否则视为协议错误。
- 写请求仅 44 字节，远小于 Windows 管道缓冲，不会阻塞；若写失败（helper 提前退出/崩溃）视为失败并清理。
- helper 的 stdout 只用于协议；调试/诊断输出禁止写 stdout（生产 stderr 为 NUL；人工诊断模式另行说明）。

### 5.2 请求（daemon → helper，44 字节）

| 偏移 | 类型 | 字段 | 约束与说明 |
| ---: | :--- | :--- | :--- |
| 0 | u32 | `magic` | 固定 `UIA_REQUEST_MAGIC`（实现定义唯一常量，如 `0x55494152`） |
| 4 | u16 | `version` | 必须为 `1` |
| 6 | u16 | `kind` | 必须为 `1`（`LOOKUP`） |
| 8 | u64 | `request_id` | daemon 单调递增/唯一（非 0）；响应必须原样回显 |
| 16 | u64 | `tray_hwnd` | 非 0；helper 复核 `IsWindow` 且窗口类为 `Shell_TrayWnd` 或 `Shell_SecondaryTrayWnd` |
| 24 | u64 | `app_hwnd` | 非 0；helper 复核 `IsWindow`；若已销毁返回 `Unresolved(target_hwnd_destroyed)` |
| 32 | u32 | `deadline_ms` | helper 软预算（默认 `1500`，范围 `[100, 1800]`）；helper 在阶段边界检查剩余时间，不能抢占阻塞中的 COM 调用 |
| 36 | u32 | `flags` | 必须为 0；非 0 返回 `INVALID_REQUEST` |
| 40 | u32 | `reserved` | 必须为 0 |

- daemon 不传窗口标题、进程路径、进程名、按钮名称等字符串；helper 自行从 `app_hwnd` 读取，消除参数注入/伪造输入面。
- helper 收到合法请求后才初始化 COM/UIA；请求非法/截断时不得加载 UIA DLL。

### 5.3 响应（helper → daemon，96 字节）

| 偏移 | 类型 | 字段 | 约束与说明 |
| ---: | :--- | :--- | :--- |
| 0 | u32 | `magic` | 固定 `UIA_RESPONSE_MAGIC` |
| 4 | u16 | `version` | `1` |
| 6 | u16 | `kind` | `2`（`LOOKUP_RESULT`） |
| 8 | u64 | `request_id` | 必须等于请求 `request_id` |
| 16 | u32 | `status` | `0=Unique`、`1=Ambiguous`、`2=Unresolved`、`3=HelperError`、`4=InvalidRequest` |
| 20 | u32 | `via` | `0=None`、`1=AppId`、`2=Title`、`3=ProcessStem`；`Unique/Ambiguous` 按实际命中的层填写，`Unresolved/Error` 为 0 |
| 24 | i32 | `target_x` | 仅 `Unique` 时为按钮中心物理像素 X；其余状态必须为 0 |
| 28 | i32 | `monitor_right` | helper 计算的分辨率/任务栏所属显示器右边界（物理像素） |
| 32 | u64 | `tray_hwnd` | helper 本次查询使用的 tray HWND；必须等于请求值 |
| 40 | 4×i32 | `tray_rect` | helper 查询时读取的 tray 窗口 rect（`left,top,right,bottom`） |
| 56 | u64 | `app_hwnd` | 必须等于请求值 |
| 64 | u32 | `app_pid` | helper 查询前后一致的 `app_hwnd` 所属 PID；变化/无效则不得返回 Unique |
| 68 | u32 | `tray_pid` | tray 所属 PID（供诊断/校验） |
| 72 | u32 | `helper_pid` | helper 进程 PID（诊断） |
| 76 | u32 | `elapsed_ms` | helper 内部查询耗时（毫秒，饱和截断） |
| 80 | u32 | `candidate_count` | 通过筛选进入排序的候选数量（有界，用于日志/统计） |
| 84 | u32 | `app_button_count` | 识别为应用按钮的数量（有界） |
| 88 | u32 | `error_code` | 枚举化错误/原因码（见 §5.4；不得传自由文本/窗口标题） |
| 92 | u32 | `reserved` | 必须为 0 |

#### 状态、via、错误码枚举（建议）

- `status`: `Unique=0`, `Ambiguous=1`, `Unresolved=2`, `HelperError=3`, `InvalidRequest=4`。
- `ErrorCode`（示例枚举，整数编码，响应中只带码，不带原始字符串）：
  - `0=None`、`1=NoTaskbarButtonMatches`、`2=MatchedRectInvalid`、`3=TargetHwndDestroyed`、`4=TargetChangedDuringQuery`、`5=TrayInvalid`、`6=EnumerationFailed`、`7=EnumerationTruncated`、`8=PropertyReadFailed`、`9=WindowInfoUnavailable`、`10=ComInitFailed`、`11=ComCreateFailed`、`12=ElementFromHandleFailed`、`13=InvalidRequest`、`14=DeadlineExceeded`、`15=InternalError`。
- 日志所需的旧字段可从 `status`/`via`/`elapsed_ms` 还原为 `UIA_RESOLVED` / `UIA_EMPTY`（见 §11.4），不要求 helper 回传原始候选名称。

### 5.4 响应有效性与双端校验规则

**helper 端（输入/自检）：**
- 请求 `magic/version/kind/flags/reserved/deadline_ms` 不合法 → 不初始化 COM，返回 `InvalidRequest`（`request_id=0` 或可读出的值），退出码 `2`。
- 完成解析后：
  - `Unique` 仅当 `Resolution::Unique { center_x, .. }`；必须同时满足 `target_x` 在 tray_rect 的 `[left, right]` 范围、位于有效 monitor 内、`tray_hwnd`/`app_hwnd` 与请求一致、`app_pid` 在查询前后一致；
  - `Ambiguous`/`Unresolved` 必须 `target_x=0`、`via` 按规则（`Ambiguous` 带命中层）；
  - 内部错误 → `HelperError` + 错误码，不得伪造 `Unique`。
- helper 普通解析结果（含 `Ambiguous`/`Unresolved`）都写有效响应并以 `0` 退出；协议/请求错误写错误响应并以 `2` 退出；初始化/内部失败可写 `HelperError` 响应并以 `3` 退出；panic（workspace `panic="abort"`）直接异常终止，由 daemon 按崩溃处理。

**daemon 端（严格校验，任一失败丢弃且不缓存）：**
1. 进程在硬超时内以退出码 `0` 结束；读取 stdout 恰好 96 字节；
2. `magic/version/kind/reserved` 正确；`request_id` 等于本次请求；`status/via/error_code` 为已知枚举；`via` 与 `status` 组合合法；
3. `tray_hwnd == request.tray_hwnd` 且 `app_hwnd == request.app_hwnd`；
4. 若 `status == Unique`：`target_x` 在 `tray_rect` 内且 `tray_rect` 有效（`right > left && bottom > top`）、`tray_rect.left < monitor_right - 50`（与 P2-B `decide_tier` 规则一致）、`monitor_right > 0`；`tray_pid` 非 0；
5. `status != Unique` 时 `target_x == 0`；
6. **时序/布局一致性**：helper 返回的 `tray_hwnd`/`tray_rect` 与 daemon 当前 `find_taskbar_for_rect`/`get_window_rect` 一致（允许查询完成后重新读取一次确认；若 taskbar 已重建/resolution 改变/rect 改变 → 丢弃，不缓存）；
7. `IsWindow(app_hwnd)` 仍为真且当前 `GetWindowThreadProcessId` PID 等于响应 `app_pid`（检测 HWND 销毁/重用；不满足丢弃）；
8. 只有校验通过的 `Unique` 才写 `uia_cache`；`Ambiguous/Unresolved/HelperError` 仅记录日志与调度器负结果冷却，不写目标缓存。

- **关于历史 F-1/F-3 风险**：解析规则保持 P2-B（不扩展宽松匹配）；helper 只保证相同输入得到相同 P2-B 结论。新增的 fail-closed 错误处理（枚举失败/截断不输出 Unique、属性读取失败不静默跳过候选）只会收紧安全性，不会放宽匹配。

---

## 6. 状态机

### 6.1 daemon UIA 调度器（supervisor）状态机

```mermaid
stateDiagram-v2
    [*] --> Stopped
    Stopped --> Idle: first cache miss enqueue (lazy start)
    Idle --> Idle: enqueue / dedup / queue full drop
    Idle --> Spawning: dequeue eligible request
    Spawning --> AwaitingExit: CreateProcess + Job assign + resume + request written
    Spawning --> Backoff: CreateProcess/Job/assign/write failure
    AwaitingExit --> Reading: WaitForSingleObject(exit, remaining) signaled
    AwaitingExit --> Killing: hard timeout (2000ms) or wait failure
    Reading --> Cooldown: valid response / malformed or non-zero exit
    Killing --> Cooldown: TerminateProcess + bounded reap
    Reading --> Cooldown: protocol/validation/layout/target failure
    Cooldown --> Idle: cooldown elapsed and queue has work
    Cooldown --> Idle: cooldown elapsed and no work
    Backoff --> Idle: backoff/circuit elapsed
    Idle --> Stopped: no work and no active helper for 15s (close Job, join thread)
    Idle --> Stopping: daemon shutdown
    Spawning --> Stopping: daemon shutdown
    AwaitingExit --> Stopping: daemon shutdown (kill/reap bounded)
    Cooldown --> Stopping: daemon shutdown
    Stopping --> [*]
```

状态说明：

| 状态 | 含义 | 允许的转移与动作 |
| :--- | :--- | :--- |
| `Stopped` | 无 supervisor 线程/Job（首次 miss 前或空闲退出后） | 首次请求在短锁内启动 supervisor，进入 `Idle`；失败直接返回安全失败 |
| `Idle` | supervisor 等待 Condvar/任务队列 | 取队首并通过过期/冷却/速率/熔断检查 → `Spawning`；无任务 15s 关闭 Job 并退出 → `Stopped` |
| `Spawning` | 锁外创建 Job（如无）与挂起 helper，分配 Job，resume，写 44B 请求并关闭 stdin 写端 | 成功 → `AwaitingExit`；任一步失败 → 强杀/关闭句柄 → `Backoff` |
| `AwaitingExit` | 等待 helper 退出（含查询+写响应+退出），截止时间 = spawn 完成 + 2000ms | 进程 signaled → `Reading`；超时/等待异常 → 强杀 + 有界清理 → `Cooldown/Backoff` |
| `Reading` | 读取 ≤96 字节 stdout、解析、校验、更新缓存/inflight | 成功 Unique 且布局一致 → 写缓存；失败/负结果 → `Cooldown`（成功健康响应可清 failure count） |
| `Killing` | TerminateProcess + 关闭句柄 + 等待 ≤250ms | → `Cooldown`（记录 failure/退避） |
| `Cooldown` | 全局失败退避/每 key 负冷却/熔断窗口 | 到期后回到 `Idle`；期间请求可排队（受 TTL），不启动 helper |
| `Backoff` | spawn 级失败退避 | 到期回 `Idle`，不自动重试同一请求 |
| `Stopping` | 关闭中：清队列、终止 active helper、有界 reap、关 Job | → 线程退出 |

不变量：
- 任一时刻最多一个 `ActiveHelper`（`MAX_CONCURRENT_HELPERS = 1`）。
- 无自动重试同一请求；失败后的再次启动只能由**新的** cache miss 请求触发。
- 队列中的 `hwnd` 与 `in_flight` 集合始终一致；每次请求结束（成功/失败/超时/关闭）通过 RAII guard 从集合移除，杜绝 P2-B F-5 的 panic 泄漏。
- 主循环/anim worker 从不进入上述等待态。

### 6.2 helper 进程内部状态机

```mermaid
stateDiagram-v2
    [*] --> ReadRequest
    ReadRequest --> Validate: read exactly 44 bytes
    ReadRequest --> ExitError: EOF/short/extra
    Validate --> InvalidRequest: magic/version/kind/fields invalid
    Validate --> Query: valid LOOKUP
    InvalidRequest --> WriteErrorResponse: status=InvalidRequest
    WriteErrorResponse --> Exit2: flush + exit(2)
    Query --> Resolve: CoInitializeEx + CoCreateInstance + enumerate (bounded)
    Query --> HelperError: COM/element/enum/deadline failure
    Resolve --> WriteResult: Unique/Ambiguous/Unresolved
    HelperError --> WriteErrorResponse: status=HelperError
    WriteResult --> Exit0: write 96B + flush + exit(0)
    Exit0 --> [*]
    Exit2 --> [*]
    ExitError --> [*]
```

- helper 不处理第二条请求（写完响应立即退出）；没有循环监听、没有常驻状态。
- COM/对象生命周期严格限定在一次 `Query → Resolve` 栈帧内；无论成功/错误/提前返回，作用域析构释放全部接口并由 `ComGuard` 配对 `CoUninitialize`；随后进程退出，OS 回收所有 UIA 运行时资源。

---

## 7. 超时及失败策略

### 7.1 常量（初始设计值，实现后可依据实测调整但须评审）

| 常量 | 建议值 | 说明 |
| :--- | ---: | :--- |
| `HELPER_HARD_TIMEOUT_MS` | `2000` | 从 helper 进程成功创建（resume）到等待退出的硬上限；P2-B 观测冷查询约 138–299ms，个别探索达 1126ms，给足余量的同时保证有界 |
| `HELPER_SOFT_DEADLINE_MS` | `1500` | 写入请求的 `deadline_ms`；helper 在阶段边界检查，超预算提前返回 `Unresolved(DeadlineExceeded)`；不能中断阻塞 COM |
| `HELPER_REAP_TIMEOUT_MS` | `250` | `TerminateProcess` 后等待进程退出的上限；超时仅记录并依靠 Job 终止，不无限等待 |
| `SUPERVISOR_JOIN_TIMEOUT_MS` | `500` | daemon 退出时等待 supervisor join 的上限；超时继续退出，Job 负责杀 helper |
| `SUPERVISOR_IDLE_EXIT_MS` | `15_000` | 无任务/无 helper 时 supervisor 关闭 Job 并退出的超时，保证空闲线程回到基线 |
| `MAX_CONCURRENT_HELPERS` | `1` | 同一时刻最多一个 helper |
| `MAX_PENDING_REQUESTS` | `8` | 等待队列上限（含正在运行的请求去重集合之外的排队项） |
| `QUEUE_MAX_AGE_MS` | `5_000` | 排队请求超过该年龄直接丢弃，不启动过期查询 |
| `NEGATIVE_COOLDOWN_MS` | `1_000` | 同一 `hwnd` 的 `Ambiguous/Unresolved/HelperError` 结果后的再次触发抑制（不写目标缓存，仅调度节流） |
| `SPAWN_MIN_INTERVAL_MS` | `100` | 两次 helper 启动的最小间隔 |
| `SPAWN_RATE_WINDOW_MS` / `SPAWN_RATE_MAX` | `10_000` / `20` | 滑动窗口速率上限，防止事件风暴造成 helper 启动风暴 |
| `FAILURE_BACKOFF_BASE_MS` / `FAILURE_BACKOFF_MAX_MS` | `500` / `5_000` | 连续失败退避 `base * 2^(n-1)` 封顶 |
| `CIRCUIT_OPEN_THRESHOLD` / `CIRCUIT_OPEN_MS` | `5` / `30_000` | 连续失败达到阈值后打开熔断 30s；之后仅允许单个半开探测，失败继续打开并翻倍至 300s，成功清零 |

> 上述常量均为有界策略；**禁止**任何形式的无期限等待、无上限重试、无上限队列/进程数。

### 7.2 失败分类与处理表

| 场景 | daemon 检测 | 动作 | 缓存 | 后续 |
| :--- | :--- | :--- | :--- | :--- |
| helper 可执行文件缺失/不可执行 | 路径检查失败 / `CreateProcessW` 失败 | 关闭句柄；记 `UIA_HELPER_SPAWN_FAIL`（限频）；进入 failure backoff/熔断 | 不写 | 新事件在冷却后才可能重试；不循环 spawn |
| Job 创建/分配失败 | `CreateJobObject`/`AssignProcessToJobObject` 失败 | 终止挂起进程、清句柄；失败退避 | 不写 | 同上（安全失败） |
| 写请求失败（早退/管道 broken） | `WriteFile` 失败 | 关闭 stdin/stdout；确认/终止进程并 reap；记失败 | 不写 | 退避；不自动重试 |
| helper 正常退出且响应 Unique | `WaitForSingleObject` signaled、exit 0、96B 校验通过 | 再校验当前 taskbar identity/rect 与 app PID；通过后 `cache_put`（带 query_start 防覆盖守卫）；记 `UIA_RESOLVED` | 写入 | 清 failure count；下一事件命中缓存绕过 helper |
| 退出 0，响应 Ambiguous/Unresolved | 校验通过但 `status != Unique` | 不写目标缓存；记 `UIA_EMPTY`；记录 `last_negative[key]`；清 failure count | 不写 | 同 key 冷却 1s 后可再次由新事件触发 |
| 退出码非 0（协议/内部错误） | `GetExitCodeProcess != 0` | 读取有限字节仅用于诊断错误码；关闭句柄；记失败 | 不写 | 退避；不自动重试 |
| helper 崩溃/异常终止/EOF 早退 | 进程 signaled 但 stdout 短/无/退出码异常 | 视为失败，清 inflight、关闭所有句柄、限频日志 | 不写 | 退避/熔断；不影响 daemon |
| 无响应/卡死 | `WaitForSingleObject(handle, remaining)` 返回 `WAIT_TIMEOUT` | `TerminateProcess(handle, ...)` → 关闭管道 → `WaitForSingleObject(handle, 250)` 有界 reap → `CloseHandle`；记 `UIA_HELPER_TIMEOUT` | 不写 | 退避/熔断；Job 在极端情况下兜底回收 |
| 响应畸形/超长/字段不合法/不变量破坏 | 读长度 ≠96 或 §5.4 校验失败 | 丢弃；记 `UIA_HELPER_PROTOCOL_ERROR`（不含原始内容）；失败退避 | 不写 | 不重试同一请求 |
| 查询期间任务栏 HWND/rect 变化、app HWND 销毁/PID 变化 | §5.4 的 6/7 校验失败 | 丢弃结果；清 inflight；记 `UIA_HELPER_STALE` | 不写 | 新事件重新查 |
| daemon 关闭/崩溃 | shutdown / OS 关闭 Job 句柄 | shutdown：杀活动 helper + 有界 join；崩溃：Job `KILL_ON_JOB_CLOSE` 杀 helper | 进程内缓存销毁 | 无孤儿；下次启动重新探测 |
| `uia_cache` 锁失败（poisoned） | 现有 `if let Ok` 行为 | 视为 miss/不写；不影响主循环 | 不写 | 现有安全降级；测试覆盖 |

### 7.3 不等待与不无限重试保证

1. 每个 helper 都有 `HELPER_HARD_TIMEOUT_MS` 硬截止；等待退出是单次 `WaitForSingleObject`，不是无限 `join`。
2. 最多 1 个活动 helper，队列 8，队列条目 5s 过期，单个事件循环内不会累积无界任务。
3. 单个请求尝试一次 helper，失败**不重发**；仅后续新事件在冷却后触发新请求。
4. 连续失败有退避与熔断（半开单探测），最坏情况下也不会形成紧密 spawn 循环。
5. 主循环/anim worker 永不 await helper。
6. daemon 退出最多等待 500ms join；Job 保证最终回收，不因 helper 挂起拖死退出。

---

## 8. 并发去重策略

### 8.1 入口与键

- 去重键：目标窗口 `hwnd`（与现有 `uia_cache` 键、P2-B 行为一致）。
- 调度状态（由 supervisor 互斥锁保护）：
  - `pending: VecDeque<PendingRequest>`（含 enqueue 时间、`hwnd`、`tray_hwnd`、`tray_rect`、`request_id`）；
  - `pending_keys: HashSet<isize>` 或被 `pending`/`running` 覆盖的集合（避免重复入队）；
  - `running: Option<RunningHelper>`（`hwnd`、request_id、start 时间、查询起点布局快照）；
  - `last_negative: HashMap<isize, u64>`（每 key 负结果/失败后的冷却起点，有界/随缓存淘汰或容量上限 64）；
  - `failure_streak: u32`、`backoff_until: u64`、`circuit_open_until: u64`、`half_open_probe_in_flight: bool`、`spawn_times` 滑动窗口。
- `target_for` 在 cache miss 时调用 `uia_scheduler::request(hwnd, tray_hwnd, tray_rect, monitor_right)`：
  1. 若该 `hwnd` 已在 `pending_keys`/`running` → 直接返回（**同 HWND 并发 miss 合并为一次 helper**）；
  2. 若队列满（`pending.len() >= 8`）→ 拒绝新请求（丢弃，不启动 helper，限频日志）；
  3. 若全局熔断打开/冷却中/速率窗口超限 → 仅保存 pending？不：为避免无意义等待，直接返回不排队或仅保留短队列；推荐直接拒绝并在下一次事件再判断（不创建任务）；若队列未满但 `backoff_until/cooldown` 未到，允许入队等待到期（队列过期 5s 自动丢弃），或在 enqueue 时直接检查冷却拒绝；实现选择“入队但在 dequeue 时再次检查冷却/过期”，这样不会启动过期任务；
  4. 否则入队并唤醒 supervisor（懒启动）。
- 同一 `hwnd` 结果在缓存后，后续事件 `cache_get` 命中，不再进入调度器；只有不同 `hwnd` 或缓存失效（TTL/布局）才产生新 miss。

### 8.2 出队/启动条件（每次 supervisor 循环统一判定）

对队首 `PendingRequest`：
1. 年龄 `now - enqueued_at > QUEUE_MAX_AGE_MS` → 丢弃（不 spawn，清 `pending_keys`）；
2. `hwnd` 已在 running（理论上不会，去重保证）→ 丢弃；
3. 当前处于 `failure backoff` / `circuit open` / `rate limit` / `min spawn interval` → 等待/跳过，不 spawn；不自动重试；
4. `last_negative[hwnd]` 冷却未过 → 丢弃/留待过期，不 spawn；
5. 检查当前任务栏身份：若 `FindWindow(Shell_TrayWnd)` / `find_taskbar_for_rect` 或 rect 已与请求快照不同 → 丢弃旧请求（避免用旧布局与旧 tray HWND 查询）；
6. 通过后 `MAX_CONCURRENT_HELPERS=1` 启动 helper；启动前记录 `query_started_at`、`tray_hwnd`、`tray_rect`、`request_id`。

### 8.3 结果写回与竞态

- helper 返回 `Unique` 并通过 §5.4 校验后，写入缓存必须满足：
  - 当前 `find_taskbar_for_rect(header.rect)` 仍为 `tray_hwnd` 且 `get_window_rect == tray_rect`（与请求开始时相同）；
  - 缓存中没有在 `query_started_at` 之后写入的更新项（例如查询期间光标快速路径已写入 `cache_put`）：若 `cache.get(hwnd).at_ms > query_started_at` 则不覆盖；
  - `cache_put` 仍遵守 `UIA_CACHE_MAX=64`、最旧淘汰与 TTL=60s；缓存键/布局校验完全沿用 P2-B。
- 这解决了 P2-B F-2 的“异步结果覆盖较新快速路径缓存 / 查询期间布局变化”竞态，不改变正缓存语义（只写 Unique）。
- `Ambiguous/Unresolved/HelperError/Timeout/Crash` 均不写目标缓存；`last_negative` 仅用于调度节流，不是目标缓存，daemon 重启/布局变化即失效，不改变 P2-B“负结果不缓存”的语义。

---

## 9. 安全边界

### 9.1 信任模型与攻击面

| 对象 | 信任级别 | 边界与约束 |
| :--- | :--- | :--- |
| daemon `lumendockd` | 受信任 | 不加载 UIA/COM；只通过固定路径启动 helper；协议请求只含整数 HWND/deadline/request_id |
| helper `lumen-uia-helper.exe` | 最小化受信任子进程 | 同用户同完整性级别、无提权、无网络、无文件/注册表写入、仅 lookup（不 Invoke）、每任务退出；只接收父进程管道 |
| 任务栏/目标窗口/Explorer UIA provider | 不可信输入源 | helper 将所有 UIA 属性/候选/rect/名称/自动化 ID 当作不可信数据：有界枚举、长度/数量上限、失败/截断 fail-closed、不输出原始字符串、不调用危险 pattern |
| 其他同用户进程/低权限进程 | 不受信任 | 无法连接 helper（匿名管道仅父进程句柄，无命名对象）；helper 不监听网络/窗口消息/命名管道；不能注入请求 |
| Hook/协议 | 既有边界不变 | 本次不修改 Hook DLL/共享内存/事件；helper 不接触 snapshot/event 句柄（句柄白名单） |

### 9.2 启动与进程安全

- 绝对路径：同目录 `lumen-uia-helper.exe`；无 PATH/shell/用户可控参数/环境变量覆写；无 `cmd.exe`；启动失败安全降级。
- 权限：继承 daemon 用户与完整性级别；不请求管理员/UAC；`CREATE_NO_WINDOW`；不继承额外句柄（显式 handle list）；`ActiveProcessLimit=1` 阻止 helper 创建子进程；`KillOnJobClose` 保证 daemon 崩溃时 helper 也被终止。
- 若 `AssignProcessToJobObject` 失败：终止挂起进程并 fail-closed，不在 Job 外运行（受限环境可显式禁用 helper，但必须仍保持无 UIA 的安全降级）。
- helper 自身不派生进程、不加载外部 DLL（仅系统 UIA/COM DLL）、不写文件、不联网、不开全局命名对象；仅 stdout 协议输出，stderr 重定向 NUL。
- 可选：部署侧对 helper 做同目录完整性/签名校验与版本匹配（协议 `version` 不匹配即拒绝）；不信任环境变量决定行为。

### 9.3 协议与响应校验安全

- 固定长度二进制（44/96B）避免解析炸弹、超长字符串/JSON 递归/嵌入 NUL；所有字段先校验后使用；校验失败不写缓存、不 `unwrap/panic`（daemon `panic=abort`，任何输入都必须显式处理）。
- daemon最多读取 97 字节并检查恰好 96 字节；多余/不足都拒绝；不把 helper stdout 当日志打印；错误日志只输出错误码/枚举/无原始窗口标题/路径/候选名称（隐私最小化）。
- 响应不携带候选列表/窗口标题/进程路径，减少敏感信息在跨进程管道与日志中的暴露；人工诊断 `uia-test` 的候选输出仅在显式本地 CLI 请求时输出，不进入 daemon 日志。
- 恶意/异常窗口或 UIA provider 的防御：
  - 枚举前检查 tray HWND 有效且类名为 `Shell_TrayWnd`/`Shell_SecondaryTrayWnd`；`ElementFromHandle` 失败 → `HelperError/Unresolved`；
  - 设置上限（建议 `MAX_UIA_ELEMENTS = 4096`、`MAX_CANDIDATES = 512`、`MAX_STRING_UTF16 = 1024`）；达到上限或任何 `GetElement`/`Current*` 属性读取失败 → **不输出 Unique**，返回 `Unresolved`/`HelperError`（安全失败；绝不能因跳过错误候选而把歧义误判为唯一）；这与 P2-B 的“宁可不定位也不误定位”一致；
  - 不使用 `InvokePattern`/`LegacyIAccessible`/鼠标/键盘合成；只读属性；
  - 解析前后复验 `IsWindow(app_hwnd)`、PID 未变；`WindowInfo` 获取失败 → `Unresolved`；解析结果还需满足 rect 有效性；
  - 对 `BSTR` 使用有界读取；不把窗口文本用于协议外的任何用途；helper 内不写不安全检查的内存。
  - 解析器规则保持 P2-B 不变（见 §11）；新增的所有异常处理只收紧（fail-closed），不引入按标题/名称的宽松回退。

### 9.4 隐私与日志

- daemon 日志默认仅输出 `hwnd`、`outcome`、`via`、候选数量、耗时、错误码；不记录窗口标题、exe 路径、AppId 原文（除非人工诊断 CLI 显式本地运行）。
- 错误日志与限频：`UIA_HELPER_TIMEOUT/SPAWN_FAIL/PROTOCOL_ERROR` 使用内存计数 + 时间窗限频，避免在故障时写盘/刷日志；空闲无周期性日志。

---

## 10. 资源所有权

| 资源 | 所有者 | 生命周期 | 释放/回收 |
| :--- | :--- | :--- | :--- |
| `uia_cache`（`CacheEntry` 纯值） | daemon | daemon 全程；TTL 60s / 容量 64 / 布局失效 | 进程退出；P2-B 既有淘汰；无 OS 句柄/COM 引用 |
| supervisor 线程 | daemon | 首个 miss 懒创建；无任务 15s 后退出（或 daemon shutdown） | thread handle 关闭；空闲 daemon 回到基线线程数 |
| supervisor 互斥状态/队列/冷却表 | daemon | 同上；队列/负冷却表有界（≤8 / ≤64） | 线程退出/daemon 退出；无句柄 |
| Job Object | daemon supervisor | 首次 spawn 时创建；supervisor 空闲退出/daemon 关闭时关闭 | `CloseHandle`；`KILL_ON_JOB_CLOSE` 终止残留 helper |
| helper 进程句柄 / 管道句柄（stdin/stdout） | daemon supervisor | 单次请求期间；spawn 后父进程立即关闭子端，请求结束/失败/超时关闭全部 | 所有路径 RAII 关闭；不跨请求复用/缓存 |
| Hook 快照/命名事件句柄 | daemon（既有） | 每次事件 | 既有 `handle_event`/`rollback_event` 逻辑不改；helper 不继承、不打开这些句柄 |
| COM 公寓 / `IUIAutomation` / `IUIAutomationElement` / Condition / ElementArray | helper | 单次查询栈帧内 | 作用域 Drop/Release + `ComGuard` `CoUninitialize`；随后进程退出 |
| UIA 运行时 DLL（`uiautomationcore.dll`、`UiaManager.dll` 等）、运行时线程/ETW/ALPC/Event/Key 等句柄 | helper 进程 | helper 存活期（~100–300ms） | Windows 进程退出时由 OS 回收整个地址空间/句柄表/线程；Job 负责异常终止；daemon 永不加载 |
| helper 自身内存/栈/临时候选 | helper | 单次请求 | 进程退出由 OS 回收；有界分配 |

**daemon 不加载 UIA DLL / 不初始化 UIA COM 的保证与验证：**

1. 源码：daemon 删除 `mod uia`、`uia.rs` COM 查询、`cmd_uia_test`/`cmd_uia_invoke` 的 UIA 调用；不引用 `windows::Win32::UI::Accessibility::*`、`CUIAutomation*`、`IUIAutomation*`、`CoInitializeEx`/`CoCreateInstance`/`CoUninitialize`；daemon 不依赖 `crates/uia-helper`（只依赖无 Windows 的协议 crate）。
2. 构建：`crates/daemon/Cargo.toml` 移除 `Win32_UI_Accessibility`、`Win32_System_Com`、`Win32_System_Ole`、`Win32_System_Variant`（实施前审计 `render.rs`/`capture.rs` 是否还使用；若不使用则移除）；`crates/uia-helper` 独立声明 UIA/COM 依赖。验证 `cargo tree -p lumendockd` 与二进制导入表（dumpbin/llvm-objdump 或代码检查）不引用 UIA 导出。
3. 运行期：P2-C-P0-1 的同口径采样脚本验证：daemon 触发 UIA 后模块列表不含 `uiautomationcore.dll`/`UiaManager.dll`；daemon Handle Count/Threads 不出现进程内 UIA 阶跃；helper 存活窗口短暂出现并在退出后从进程快照消失；空闲（15s 后 / 10 分钟）无 helper 进程、daemon 线程回到基线、句柄满足 P0 ≤120。

> 说明：UIA 运行时资源只在 helper 进程存在期间占用；P0 空闲预算针对空闲态，helper 进程退出后无残留资源，符合“无空闲辅助进程/无空闲额外句柄”。helper 存活期间的系统总资源需在测试中单独记录，但不计入 daemon 空闲预算（见风险 §13）。

---

## 11. P2-B 不回归设计

### 11.1 定位解析保持

- `resolve_target` / `decide_tier` / `appid_matches_window` / `is_taskbar_app_button` / `solve` / `Candidate` / `WindowInfo` 的规则原样移入 helper（或 helper 内纯模块），现有 P2-B 单测随迁/保留于 helper crate：
  - Notepad 本地化名经 `Appid: Microsoft.WindowsNotepad_8wekyb3d8bbwe!App` 唯一命中；
  - Explorer `Appid: Microsoft.Windows.Explorer` 唯一命中且不被标题诱饵干扰；
  - 同 AppId 多候选 → `Ambiguous`，`target_x=None`；标题同词多候选 → `Ambiguous`；stem 唯一/歧义；非应用按钮过滤；resolved 0 / 非法 rect 不产生 target；`Ambiguous/Unresolved` 全部 `target_x()==None`。
- 解析仍严格要求唯一性：任何不确定性（多候选、枚举异常/截断、属性读取失败、窗口销毁/PID 变化）一律 `Ambiguous/Unresolved/HelperError`，不会产生 `target_x` 或写缓存。
- 不修改 `appid_matches_window` 的 E4 规则（P2-B F-1 遗留风险保持原状，不在本架构阶段扩大范围）；不新增宽松匹配/中点回退。

### 11.2 缓存与安全失败保持

- 光标快速路径：`header.cursor_x/y` 在 taskbar rect 内 → 直接 `target_x=cursor_x` + 既有 `cache_put`，不触发 helper；完全不变。
- 缓存命中：`cache_get` 校验 `taskbar_hwnd`、`taskbar_rect`、TTL 60s；命中直接返回，不触发 helper。容量 64、最旧淘汰、布局/TTL 失效逻辑沿用并保留单测。
- 未命中：`target_for` 投递异步请求后立即 `Err("target_unresolved")`；`handle_event` 的既有失败路径调用 `rollback_event`（uncloak、transitions、done），不渲染错位动画/不回退 960。
- 只有 `Unique` 结果可写目标缓存；`Ambiguous/Unresolved/HelperError` 不写缓存；不引入负缓存目标（调度器 `last_negative` 仅为短冷却，不改变“下次可重查”语义）。
- 布局/身份校验：缓存与结果写入仍校验 `taskbar_hwnd`+`taskbar_rect`；增加 helper 返回的 tray 身份/rect 与 daemon 当前值的核对及 query_start 时间戳守卫（关闭 P2-B F-2 覆盖竞态，只收紧安全性）。
- `rollback_event`、Hook 协议、snapshot、cloak 握手、`handle_event` 的失败分支保持不变。

### 11.3 诊断与日志兼容

- daemon 继续输出既有 `UIA_RESOLVED hwnd=... target_x=... outcome=... via=Some("appid") elapsed_ms=...` 与 `UIA_EMPTY hwnd=... outcome=... via=... elapsed_ms=... err=...` 形式的日志（由 helper 响应字段还原；`err` 用错误码枚举文本，不输出原始候选名/标题），以保持现有 P2-B/C 采样脚本对 `UIA_RESOLVED`/`UIA_EMPTY`、`ANIM`、`target_fail` 的解析不回归；新增 `UIA_HELPER_*` 限频故障日志供诊断。
- `uia-test`/`uia-invoke`：
  - 从 `lumendockd` 移除 UIA 代码；诊断功能迁移到 `lumen-uia-helper.exe uia-test ...` / `uia-invoke ...`（仅人工本地 CLI，daemon 不调用；`uia-invoke` 不进入 helper stdin 协议）；
  - 实施阶段同步更新 P2-B/C 证据脚本/文档中的命令路径（仅脚本/文档，不改 Hook 协议）；本设计阶段不修改这些文件。

---

## 12. 测试方案

### 12.1 单元测试（默认 CI，无需真实桌面）

| 层级 | 测试内容 | 断言要点 |
| :--- | :--- | :--- |
| 协议 crate | 44B 请求/96B 响应编解码 roundtrip；magic/version/kind/reserved 错误；截断/超长/尾随字节；非法 `status`/`via`/`error_code`；`Unique` 必须带合法 target 且其余状态 `target_x==0`；范围/溢出检查 | 纯函数无 panic；非法输入返回明确错误；不依赖 Windows |
| helper 解析器 | 迁移/保留 P2-B 全部 8+ 个 resolver 单测；新增枚举失败/截断、属性读失败、rect 越界、超长字符串、窗口销毁/PID 变化、tray 非法类名、UIA `None` 候选均 fail-closed | `Ambiguous/Unresolved/Error` 永不产生 `target_x`；AppId 优先与唯一性不变；应用按钮过滤不变 |
| helper 进程（本地真实 exe） | 无请求 EOF/短请求/非法字段 → 不加载 UIA（模块/句柄基线）、写错误响应或退出码非 0；有效请求但无效 HWND → 结构化 Unresolved 且 exit 0；发第二条请求不被处理；完成一条请求后进程退出 | 每次仅处理一条；exit code 约定；stdout 恰好 96B；无残留进程 |
| daemon 缓存（保留） | `cache_entry_valid_checks_layout_and_ttl`、`cache_put_is_bounded_and_cache_get_invalidates`、`uia_cache` 并发/边界 | P2-B 原测试全部保持通过 |
| daemon 调度器（注入 fake spawn/clock） | cache hit/cursor fast path 绝不调用调度器/spawn；同 hwnd 并发 dedup；不同 hwnd 排队上限 8 与过期丢弃；全局单并发；无自动重试；超时→kill/reap；崩溃/EOF/非零退出/畸形/校验失败/布局变化/覆盖竞态（F-2）；负结果冷却；退避与熔断/半开；空闲退出与懒重启；shutdown 有界 join；`uia_cache` 不写失败/负结果；P2-B F-5 RAII 清理 | 用可计数 FakeHelperRunner 断言 spawn 次数/timing/顺序；所有路径不 panic、不超出队列/并发/重试上限；锁不跨 I/O |
| 响应校验 | §5.4 每一条规则的独立失败样例：错 id、错 hwnd、target 越界、非 Unique 带 target、taskbar 变化、app PID 变化、额外字节、非 0 退出 | 任一失败：不 cache、不 panic、清 inflight、进入退避 |

### 12.2 集成 / E2E（真实 Windows 桌面，人工或专用环境）

| 场景 | 预期 |
| :--- | :--- |
| 首次非任务栏触发（冷缓存） | `target_fail:target_unresolved`，无动画；helper 短暂运行并退出；daemon 日志 `UIA_RESOLVED ... unique via appid target_x=正确值`；随后事件命中缓存，helper 不再启动 |
| 二次动画 / minimize-restore / 光标快速路径 | 缓存/快速路径不启动 helper；全部 `target_x` 正确、状态与 cloak=0；P2-B 10/10 与 syscommand 3/3 行为不变 |
| 10 个不同 HWND 连续触发 | 逐个解析并缓存；无并发多 helper；队列/限速生效；helper 峰值 ≤1；结束后无 helper 进程 |
| helper 挂起（测试用替身 helper 永不退出/不响应） | daemon 不阻塞、事件继续安全失败；2000ms 硬超时后强杀并回收；不写缓存；退避；后续新事件不形成紧密重试；无孤儿 |
| helper 崩溃/早退/输出截断/输出超长/错误 magic | daemon 继续运行，安全失败不缓存；无 panic；清 inflight；退避；下一新请求可恢复 |
| 恶意/异常窗口（异常 UIA provider 建议用测试 fixture/脚本模拟：枚举截断、属性读取失败、伪造名称/rect） | helper fail-closed，不输出错误 target；daemon 不缓存；不崩溃；正常窗口仍可定位 |
| daemon 运行中退出 / 强杀时 helper 活动 | 正常退出：shutdown 有界结束；强杀：Job 立即终止 helper；进程快照无残留 `lumen-uia-helper.exe` |
| helper 缺失 / 路径非法 / Job 分配失败 | 不崩溃、不循环 spawn、安全失败降级（仅光标快速路径可用）；错误限频记录 |
| P0 空闲/资源复核 | daemon 触发 UIA 后不加载 `uiautomationcore.dll`/`UiaManager.dll`，Handle Count 无 +86 阶跃，空闲（supervisor 退出后/10 分钟）Handle ≤120、Threads ≤6、PWS/PB 在预算内；空闲无 helper 进程；`uia_cache` 内存计入 Private WS |
| P2-B 安全性回归 | Notepad/Explorer AppId 唯一命中；Ambiguous/Unresolved 不产生 target、不写缓存；首次安全失败 + `rollback_event` 延迟（既有 ~92.59ms）；无 960 中点动画 |

### 12.3 验收 Gate（实现阶段建议）

1. `cargo test --workspace` 全通过（含新增协议/解析器/调度器/helper 进程测试；原 P2-B 15 tests 不降级）。
2. Release 构建通过；daemon 进程模块列表/导入表证实不含 UIA 模块/导出引用；helper 独立存在且仅 helper 加载 UIA DLL。
3. 真实桌面 E2E 首次安全失败 + helper 成功解析 + 后续缓存命中 + 10/10 回归通过。
4. 故障注入矩阵（挂起/崩溃/畸形/缺失/Job 失败/daemon 退出与强杀）全部无阻塞、无孤儿、无假成功、无错误缓存。
5. 资源：触发 UIA 后 daemon 空闲 Handle ≤120、Threads ≤6、PWS/PB/CPU 在 P0 预算；空闲无 helper 进程；helper 仅在查询期间短暂存在（记录其自身资源为诊断信息，不冒充 daemon 预算）。
6. 安全：无用户输入进入命令行/协议字符串、无额外句柄继承、无网络/文件/注册表写入、日志无敏感窗口文本泄露、无 `Invoke` 被 daemon 触发。

---

## 13. 风险清单与回滚方案

### 13.1 风险清单

| 风险 | 严重度 | 说明与缓解 |
| :--- | :--- | :--- |
| helper 启动/IPC 新增延迟 | 中 | 每次 miss 需进程创建 + 冷 UIA 加载；仍异步跳过首帧动画（现有 P2-B 语义）；cache hit/光标快速路径零 helper；记录墙钟与 helper 内耗时，必要时评审调整超时/冷启动预热但不得常驻 helper |
| UIA provider 无限挂起（helper 内 COM 无法取消） | 高 | 2000ms 硬超时 + `TerminateProcess` + Job `KillOnJobClose` + 有界 reap；daemon 不受影响；后续退避/熔断；不会无限等待 |
| Job Object 在受限/嵌套宿主环境分配失败 | 中 | 挂起方式创建；失败即终止并 fail-closed 退避；不无 Job 运行；提供显式禁用开关（安全降级）；测试覆盖嵌套 Job 环境 |
| 进程/句柄泄漏或孤儿 helper | 高 | RAII 关闭所有管道/进程/Job 句柄；Job kill-on-close；退出/崩溃/强杀测试；无子进程（ActiveProcessLimit=1）；限频日志 |
| 句柄继承泄漏敏感 Section/Event | 高 | `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` 仅 stdin/stdout；`CreatePipe` 非继承默认；实现后枚举 helper 句柄/继承验证；stderr=NUL |
| 恶意/异常 UIA 窗口或 provider | 中 | 有界枚举/字符串/候选；读取失败/截断 fail-closed 不产生 Unique；不调用 Invoke；PID/HWND 复核；daemon 校验响应范围/字段 |
| P2-B 定位回归（AppId 规则/唯一性/缓存/安全失败） | 高 | 解析器原样迁移 + 原测试全部保留；仅 Unique 写缓存；同一布局/TTL/容量；`target_unresolved`/`rollback_event` 不变；F-2 守卫只收紧；E2E + 回归 Gate |
| P2-B F-1/F-3 遗留解析风险（stem 子串/标题短词/rect 上界） | 中低 | 本架构不改变解析语义，继续沿用 P2-B 已记录风险；后续单独收紧解析规则并补测试，不在本阶段扩大范围 |
| 多显示器/高 DPI/其他语言/自动隐藏 | 中 | P2-B 已列为未验证范围；helper 仅承载同一逻辑，不改变验证范围；多屏 monitor/tray 传递用 HWND 由 helper 计算 monitor_right，避免客户端伪造；仍需多环境实测 |
| 事件风暴导致频繁 spawn | 中 | 单并发 + 队列上限/过期 + hwnd 去重 + 每 key 负冷却 + 最小间隔/10s 速率上限 + 失败退避/熔断；无自动重试 |
| daemon 打包/安装遗漏 helper 二进制或版本不匹配 | 中 | 同目录固定路径 + 协议版本校验；缺失/不匹配安全降级；发布检查清单与版本号；不通过 PATH 寻找替代 |
| 安全软件/EDR 对子进程启动的干扰/误报 | 中 | 固定同目录受信二进制、无注入/无网络/无提权/无参数用户输入、Job 约束；启动失败退避不循环；提供安全降级说明 |
| daemon 二进制仍因特性统一/遗留调用加载 UIA DLL | 高 | 拆分 crate/删除源码引用/移除 daemon Cargo 特性/迁移 CLI；实现后做 `cargo tree`、导入表、运行期模块列表和触发后 Handle 实测 |
| helper stdout 被意外日志污染/响应不完整 | 中 | 协议固定长度+严格校验；生产 stderr=NUL；禁止 println；测试覆盖截断/额外字节；失败不缓存 |
| 性能/电量：空闲 supervisor/Job 句柄 | 低 | supervisor 懒启动，15s 空闲退出并关闭 Job；空闲无 helper、无轮询、无定时器；仅事件驱动；Handle 预算实测 |
| 通知/日志隐私泄露窗口标题/路径 | 中 | 响应仅枚举/数字；daemon 日志不打印原始标题/exe/候选名；诊断 CLI 仅人工本地输出 |

### 13.2 回滚方案

1. **运行时 kill switch（安全降级，不恢复进程内 UIA）**：
   - 配置/编译开关（建议 `uia_lookup_enabled=false`）使 `target_for` 在缓存未命中时直接返回 `target_unresolved`（不启动 helper，不写缓存），保留光标快速路径、缓存读取与既有 `rollback_event`。
   - 行为效果：非任务栏首次/无缓存触发全部安全跳过动画（P2-B 的 `target_unresolved` 语义），任务栏光标快速路径仍可用；daemon 不加载 UIA，维持 P0 资源预算；不会产生错误目标。
   - 触发条件：helper 连续崩溃/超时触发熔断、打包遗漏/版本不匹配、E2E 发现回归、P0 资源异常或安全事件。
2. **打包/发布回滚**：
   - 移除/停用 `lumen-uia-helper.exe` 并启用 kill switch；或回退出厂包到上一稳定版本（不包含 helper）；**不**回退到 daemon 进程内 UIA 代码（会重新违反 P0 Handle ≤120 且已被判定 NO-GO）。
3. **源码回滚边界（供实现阶段提交策略）**：
   - 建议未来实现按可独立回退的提交划分：①协议 + 解析器迁移/测试（无行为改变）；②helper 可执行文件；③daemon 调度集成 + 删除进程内 UIA + CLI 迁移 + kill switch；④测试/E2E/报告。
   - 任一步失败可只回退对应提交；`crates/daemon`、`crates/uia-helper*`、`Cargo.toml`/`Cargo.lock`、脚本/文档变更范围清晰；不动 Hook/`lumen-protocol`，避免连带回滚。
4. **数据/状态回滚**：`uia_cache` 仅在内存，daemon 重启即清空；无持久化/注册表/文件需要清理；helper 退出后 OS 回收全部状态。

---

## 14. 实施前需评审确认的开放项

1. 超时常量（2000ms 硬超时 / 1500ms 软预算）与队列/退避/熔断阈值是否需要按实测调整（不得取消上限或改为无限重试）。
2. 打包/部署方式：helper 与 daemon 同目录发布、是否要求签名/版本校验；`uia-test`/`uia-invoke` 诊断 CLI 迁移到 helper 的具体命令形态及脚本更新范围（本阶段不改脚本）。
3. 受限环境（嵌套 Job/受限令牌）下 Job 分配失败时的策略：默认 fail-closed 安全降级，是否提供显式管理员配置的禁用/兼容模式（仍不允许无回收保证运行）。
4. 枚举/候选/字符串上限取值与“读取失败/截断 fail-closed”对现有 P2-B 性能与成功率的影响；需在实现阶段用真实任务栏回归验证。
5. supervisor 空闲退出时间（15s）与线程/句柄预算实测；若 P0 采样在更短时间内要求更严格，可调整为立即退出/更短空闲超时。

---

## 15. 当前交付状态

- 本阶段仅新增本设计文档：`docs/P2_C_P0_2_UIA_HELPER_ARCHITECTURE_DESIGN.md`。
- 未修改任何产品源码、Cargo 配置、Hook、协议、渲染器；未删除/覆盖任何既有未提交修改；未运行实现/构建/测试（本阶段无代码改动）；未提交、未推送。
- 等待架构审核；审核通过前不得进入实现阶段。

---

## 16. 实现收尾与最终验收准备（2026-12-26）

> 状态：实现与定点集成验收已完成（见 `docs/P2_C_P0_1_UIA_HELPER_FINAL_ACCEPTANCE.md`）；本节记录最终工程收尾阶段的修复、证据与仍未验证项。所有修改仍未提交、未推送。

### 16.1 收尾阶段闭合的问题

| 问题 | 处理 | 证据/测试 |
| :--- | :--- | :--- |
| `shutdown()` 在 supervisor 已空闲退出（`started=false`）时未设置 `shutdown=true`，晚到请求可能重新启动 supervisor/helper | `SchedulerState::begin_shutdown()` 无条件置 `shutdown=true`、清空队列/inflight/running，再由 `shutdown()` 调用；`request_lookup` 在 shutdown 后直接返回 | `begin_shutdown_is_terminal_and_clears_state`、`request_lookup_is_ignored_after_shutdown`；`target/p2c0_2_final/probes.json` 的 `shutdown_active` |
| `shutdown()` 使用 5ms `sleep` 轮询等待 supervisor，且可能在 supervisor 仍使用 Job 句柄时关闭句柄 | 改用同一 Condvar `wait_timeout` 等待 `started=false`（最多 500ms）；仅在确认 supervisor 结束后关闭 Job 句柄，否则留给进程退出由 OS 关闭（`KILL_ON_JOB_CLOSE` 仍生效） | `cargo test --workspace --no-fail-fast` exit 0；`shutdown_active` 探针：活动挂起 helper 下关闭 daemon exit 0 / 13.7ms，helper 已退出、无残留 |
| `cache_put_lookup_result` 使用严格 `>` 且传入 dequeue 时间，存在同毫秒/排队期间光标快速路径被旧异步结果覆盖的窗口 | 改用 `>=`，并以 `PendingRequest.enqueued_at_ms` 作为防覆盖起点；排队期间/同毫秒写入的缓存不被旧查询覆盖 | `cache_put_lookup_result_does_not_overwrite_newer_entry`（新增同毫秒与排队期间用例） |
| daemon 写入 Unique 缓存前未校验当前任务栏进程 PID（仅 HWND/rect），HWND 复用时可能接受过期身份 | 新增 `response_identity_matches()`，同时校验当前 tray HWND/rect/PID 与响应 tray HWND/rect/PID，以及 app window/PID | `response_identity_matches_checks_tray_and_app`；真实桌面主场景仍通过 |
| 响应中的 `helper_pid` 未与本次实际 spawn 的 PID 对照，协议也未拒绝 `helper_pid=0` / `tray_pid=0` | `Response::validate_for` 拒绝 `helper_pid=0`；`RawOutcome` 记录 `pi.dwProcessId`，`into_outcome` 拒绝 PID 不匹配的响应 | 协议单测（`tray_pid=0`、`helper_pid=0`）；调度器单测（helper PID 不匹配、97 字节超长响应） |
| 硬超时仅 `TerminateProcess`，未显式覆盖 Job 内所有进程 | 超时优先 `TerminateJobObject(job, 0xDEAD)`，失败时回退 `TerminateProcess`，再 250ms 有界 reap；Job 仍保持 `KILL_ON_JOB_CLOSE` + `ActiveProcessLimit=1` | 替身 `hang` 探针：首次 timeout `exit=Some(57005)`，1.2s 后新事件触发第 2 个 helper 并再次 timeout（`helper_spawns=2`，`streak=2`，`backoff_ms=1000`），daemon 存活、无残留（`target/p2c0_2_final/probes.json`） |
| 协议字符串 `BSTR` 在长度校验前即 `display().to_string()` 分配 | 新增 `bstr_to_string()`：先检查 `BSTR` UTF-16 长度 ≤ `MAX_STRING_CHARS`，再转换并校验字符数 | `bstr_text_is_bounded_before_conversion` |
| 空闲 supervisor 退出时报告出现一次 `0.0156s` CPU 增量，需排除忙循环 | 源码审查：supervisor 无任务时仅 `cv.wait_timeout(15s)`，超时后关 Job、置 `started=false`、退出；无轮询/重试。20ms 粒度定向探针（`target/p2c0_2_final/cpu_exit/cpu_exit.json`）显示 supervisor 退出时 Handle 101→98 而进程 CPU 增量 `0.0000s`；原 `0.0156s` 恰为一个 64Hz 时钟 tick（15.625ms），属线程退出/采样量化，不是产品忙循环。未修改 CPU 统计口径 | `target/p2c0_2_final/cpu_exit/cpu_exit.json`；正式 1s 峰值仍需 P0 采样复核 |
| 路径包含空格/Unicode、Debug/Release helper 同目录定位缺少可重复检查入口 | 新增 `scripts/check_uia_helper_layout.py`（检查 debug/release 的 `lumendockd.exe`/`lumen-uia-helper.exe`/`lumen_hook.dll` 同目录，并可在 `路径 with space 测试` 目录运行 `uia-test` 诊断）；真实调度器 `CreateProcessW` 路径也在带空格/Unicode 目录完成一次 cache miss 解析 | `target/p2c0_2_final/layout_check/layout_check.json`（exit 0）；`target/p2c0_2_final/probes.json` 的 `path_spawn`（`UIA_RESOLVED ... outcome=unique via=appid`，helper 退出、无残留） |
| Helper 损坏（存在但无法执行）的安全降级缺少定点证据 | 0 字节 `lumen-uia-helper.exe` 探针：记录 `UIA_HELPER_FAIL ... reason=create_process`，daemon 存活、无 helper 进程、正常退出 | `target/p2c0_2_final/corrupt_probe.json` |
| P2-B 10/10 E2E 脚本仅打印状态，未断言目标 X/UIA/helper 失败 | `scripts/e2e_test.py` 增加：启动前将光标移到任务栏外以稳定走 cache miss；解析 `daemon.log` 的 `UIA_RESOLVED`、全部 `ANIM target_x`、`target_for failed`、`UIA_HELPER_FAIL` 与 metrics；要求 10 轮状态通过、至少 1 次 UIA 解析、所有动画 target_x 与解析值一致、目标非 960 时不得出现 960 动画、helper 失败 0、动画数 ≥ 2×cycles−2；断言失败返回非 0。**本轮按要求未重跑 10 轮动画**，历史证据保留在 `target/p2b_evidence/` | `scripts/e2e_test.py`（`python -m py_compile` exit 0） |

### 16.2 收尾阶段未改变的范围

- 未改变 Rust QueueModel/PlayerService/AudioEngine/DB（非本仓库相关项）；未改变 P2-B 解析规则（`resolve_target`/`appid_matches_window`/`decide_tier` 语义保持；F-1 stem 子串与 F-3 标题短词/rect 上界仍按 P2-B 冻结记录为已知残余风险，不在本阶段扩大范围）。
- 未改变 Hook DLL、共享内存/事件协议、P2-A/P2-B 动画渲染逻辑。
- 未改变 P0 阈值；未删除任何原始实验数据；未修改历史验收报告/历史测试结果。
- 未新增 IPC 字段或命令；协议仍为 44B 请求 / 96B 响应、版本 1。
- 未提供独立配置开关；Helper 缺失/损坏/Job 分配失败/连续失败均走安全降级（不写缓存、仅光标快速路径与既有缓存可用），移除 `lumen-uia-helper.exe` 即等价于安全 kill switch。

### 16.3 仍需真实环境/正式 P0 验证（NOT VERIFIED）

1. 正式 10 分钟启动稳态 + 60s×1s 采样（本轮仅 34.5s 空闲与 20ms 退出定向探针）；1s 粒度 CPU 峰值 ≤0.5% 需正式采样确认。
2. 10,000 次动画 soak / 8h idle / Explorer 20 次重启。
3. 真实 UIA provider 永久挂起（超时回收已用替身 `hang` 验证；真实 helper 查询均在约 0.2–0.85s 完成）。
4. 多显示器 / 高 DPI / 非中文系统 / 自动隐藏任务栏 / 任务栏顶部或侧边。
5. 受限/嵌套 Job 环境、受限令牌、Job 分配失败路径。
6. 完整 P2-B 10/10 与 syscommand 3/3 回归需在最终集中验收时按更新后的 `scripts/e2e_test.py` 重跑（本轮未重跑动画测试）。
7. Helper 模块逐实例采样完整性（`main_real` 与 `stress` 3/5 已捕获 `uiautomationcore.dll`/`UiaManager.dll`；2/5 因寿命短未采到模块并集）。
8. 发布打包/安装流程（本仓库当前无安装器；`cargo build --release --workspace` 会将 helper 与 daemon 输出到同一 `target/release`，单独 `cargo build -p lumendockd` 不会构建 helper，最终发布必须用 workspace 构建并检查同目录布局）。

最终验收准备清单见 `docs/P2_C_P0_2_UIA_HELPER_FINAL_ACCEPTANCE_CHECKLIST.md`。
