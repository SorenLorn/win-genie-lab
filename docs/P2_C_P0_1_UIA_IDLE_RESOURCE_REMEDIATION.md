# P2-C-P0-1：UIA 生命周期与空闲资源预算缺口处置报告

> 阶段：P2-C-P0-1  
> 日期：2026-12-26  
> 提交状态：**未提交、未推送，等待人工审核**  
> 基线：`main`，HEAD `7b3fda9`。本轮**未修改任何产品源码、Hook、协议、SnapshotHeader、cloak 握手、正式渲染器或 GPU Spike**，仅新增本报告与 `target/p2c_p0_1_evidence/` 下的诊断/实验证据。

---

## 一、结论摘要

### 1.1 最终判定

| 维度 | 结论 | 说明 |
| :--- | :--- | :--- |
| 生命周期/句柄增长根因定位 | **PASS** | 完整追踪 COM/UIA/线程/缓存/退出生命周期；未发现可修复的泄漏缺陷 |
| 句柄持续增长验证 | **PASS** | 单次触发后固定阶跃；连续 10 次触发、12 轮 minimize/restore、60s 空闲均无持续增长（10 次触发每次均为 180 句柄） |
| P2-B 定位与安全失败回归 | **PASS** | 首事件 `target_unresolved` 安全失败、不渲染动画；异步解析 `unique via appid target_x=646`；后续动画均使用 646；所有 minimize/restore 状态与 cloak=0 通过 |
| P0 空闲资源预算（进程内 UIA） | **NO-GO / FAIL（仅 Handle Count 缺口）** | 触发 UIA 后 60s 空闲句柄 180–185 > 120；180s 后部分内部运行时线程/句柄自回收至 H175/T3（+81 句柄），仍 >120；无法由对象释放或 `CoFreeUnusedLibrariesEx` 回收；Private Bytes / Private Working Set / Working Set / CPU 均在预算内，稳态线程 3–6 ≤6（触发后早期 9>6） |
| 本轮阶段总评 | **CONDITIONAL PASS** | 根因/无泄漏验证 PASS，未发现可实施的最小生命周期修复；P0 空闲句柄预算的进程内 UIA 路线 **NO-GO**，需人工在“UIA 独立短生命周期 helper 进程”与“明确修订/豁免 P0 句柄预算”之间决策 |

> **关键判定口径**：本轮没有“可修复的泄漏”。触发 UIA 后空闲句柄超标来自 Windows UIA/COM 运行时在进程内的一次性常驻加载成本；进程内代码无法安全卸载它。若验收唯一标准是“当前进程内架构必须满足 Handle ≤ 120”，则结论为 **NO-GO**；若验收标准是本轮“定位缺口并提供可执行满足路径”，则生命周期部分 PASS，Pending 人工架构决策。

### 1.2 关键发现

1. **一次 UIA 触发使 `lumendockd` 句柄 94 → 180（+86）、线程 5 → 9（+4），并加载 `uiautomationcore.dll` / `UiaManager.dll`。** 180s 长空闲后部分运行时线程/句柄渐次回收至 **175 句柄 / 3 线程**（仍比触发前 +81 句柄，模块仍加载）。
2. **这不是泄漏**：
   - 连续 10 次独立 HWND 触发后每次采样均为 `180` 句柄、`9` 线程；
   - 独立诊断探针（与 daemon 相同查询路径）累计创建/释放 `126/126` 个 COM 接口包装（1 次 CoCreateInstance-only + 5 次完整查询×25），`live=0`，句柄稳定在 `186`、线程稳定在 `8`；
   - 所有 COM 对象通过 Rust RAII（`windows::core::Interface`）在查询作用域结束或错误提前返回时释放；`ComGuard` 成对调用 `CoUninitialize`；每个查询线程退出；无 UIA 事件订阅/walker/缓存请求。
3. **为什么无法释放**：完整查询后即使所有 COM 对象已释放、`CoUninitialize` 已调用并执行 `CoFreeUnusedLibrariesEx(0,0)`，探针仍保持 `186` 句柄 / `8` 线程 / `32` 模块，模块与线程托管资源不卸载。P1-E4.1 ADR 的 Plan A1/A2/B 也独立观察到 +92 句柄无法回收（187–190，shutdown 仅回收约 3 个句柄）。
4. **内存口径纠正**：最终报告曾引用 `Working Set` 增加约 9.4 MiB；本轮按 P0 口径分别测量：
   - **Private Working Set（PDH `\Process(*)\Working Set - Private`）**：UIA 后仅 `0.84 → 1.85 MiB`（+~1.0 MiB），远低于 P0 `≤ 15MB`；
   - **Private Bytes**：`1.26 → 2.45 MiB`，远低于 `≤ 20MB`；
   - **Working Set（含共享 DLL 页）**：`7.80 → 16.42 MiB`，增加主要来自 `uiautomationcore.dll` / `UiaManager.dll` 等文件共享页，非 Private WS；
   - **180s 长空闲后**：PWS 进一步降至 `1.336 MiB`、Private Bytes `2.223 MiB`、Working Set `16.309 MiB`，模块仍常驻。
5. **线程口径纠正**：本机环境新进程初始存在 3 个临时线程（A 组 60s 内 5 → 2 自愈；与 UIA 无关）。UIA 运行时首次触发净增加 4 个线程；`B_long180` 观测到 9 → 6（61.2s，环境 3 临时线程退出）→ 5（69.7s）→ 4（125.1s）→ 3（136.9s，2 daemon + 1 UIA），即 3 个 UIA 运行时线程在 ~70–137s 内逐步退出；60s 时 6（≤6 边界），180s 稳态 3（≤6），但触发后早期 9 >6。
6. **动画路径不是句柄缺口来源**：无 UIA 的纯动画对照 F 组仅一次性 +6 句柄（94 → 100）、线程不变、动画后 GDI=0/USER=4/PWS 回落，满足 P0 ≤120 / ≤6。

---

## 二、工作区保护与执行环境

### 2.1 Git 状态（执行前后一致）

- 分支：`main`；HEAD：`7b3fda9`。
- 既有修改完整保留（本轮未触碰）：
  - `crates/daemon/src/daemon.rs`：`+226 / -45`
  - `crates/daemon/src/render.rs`：`+872 / -25`
  - `crates/daemon/src/uia.rs`：`+640 / -139`
  - `crates/hook/src/lib.rs`：`+298 / -135`
- 既有未跟踪报告/实验（P2-A、P2-B、C1、B1、B2、CPU-1/2/3/FINAL、GPU 诊断）与 `experiments/p2c1-dcomp-spike/` 全部保留；本轮仅新增 `docs/P2_C_P0_1_UIA_IDLE_RESOURCE_REMEDIATION.md` 与 gitignored `target/p2c_p0_1_evidence/`。
- 未执行 commit / push / reset / checkout / stash / clean。

### 2.2 关键文件与二进制指纹（SHA-256 前缀）

| 文件 | SHA-256（前 24 位） |
| :--- | :--- |
| `crates/daemon/src/uia.rs` | `8BBFB4F6274F3C84B46D6023` |
| `crates/daemon/src/daemon.rs` | `C46D0BE3106B6F119C1A156A` |
| `crates/hook/src/lib.rs` | `DBD5648AFE7EB05E0DB5FE81` |
| `crates/daemon/src/render.rs` | `3C897997FDA7DF46DEDA0D9E` |
| `target/release/lumendockd.exe` | `AC30E63757A0E2C52E491F39` |
| `target/release/lumen_hook.dll` | `AB9DAAD2C86AF6A55A32752A` |
| `target/release/lumen-test-app.exe` | `3B6AECE8550ED05DA355485B` |

`lumendockd.exe` 与 P2-C-CPU-FINAL 使用的 Release 构建哈希一致（`AC30E637...`）；A–F 与 long180 全部实验使用该重建前二进制。

> 本轮 §9.2 执行 `cargo build --release -p lumendockd` 后重建产物 SHA-256 前缀为 `B60AFCA5CD7714611E10915E`；逐节比对 PE 显示 `.text`（301056 B）、`.data`（1024 B）、`.reloc`（1536 B）、`.pdata`（9216 B）哈希与重建前完全一致，仅 `.rdata` 链接元数据不同；4 个源码文件哈希未变。

### 2.3 环境

| 项目 | 值 |
| :--- | :--- |
| OS | Windows 11 24H2，Build 26300（`10.0.26300.0`） |
| 显示/任务栏 | 1920×1080 单显示器，100% DPI；`Shell_TrayWnd` rect `0,1032..1920,1080` |
| Toolchain | Rust `1.100.1` / Cargo `1.100.1`；Python `3.12.10` |
| 运行形态 | 真实 `lumendockd.exe daemon`（Release）+ 注入 `lumen_hook.dll` 的 `lumen-test-app.exe` |

---

## 三、计数器与测量口径（严格区分，不混用）

| 指标 | 采集 API / 工具 | 准确口径 |
| :--- | :--- | :--- |
| Handle Count | `GetProcessHandleCount` | 进程句柄表中所有内核对象句柄总数（含文件/Event/Section/Thread/ALPC/EtwRegistration 等），非 GDI/USER 对象数 |
| 句柄类型分布 | `NtQuerySystemInformation(SystemExtendedHandleInformation=64)` + `NtQueryObject(ObjectTypesInformation=3)` | 按 `ObjectTypeIndex` 映射类型名统计各 handle 类型；累计值与 `GetProcessHandleCount` 一致（A 组 pre 94 = 94，post 180 = 180） |
| GDI Objects | `GetGuiResources(h, GR_GDIOBJECTS=0)` | 进程 GDI 对象数；空闲为 0 |
| USER Objects | `GetGuiResources(h, GR_USEROBJECTS=1)` | 进程 USER 对象数（窗口/菜单/消息队列相关 users）；非 Handle Count |
| Private Bytes | `K32GetProcessMemoryInfo` → `PROCESS_MEMORY_COUNTERS_EX.PrivateUsage` | 进程私有提交字节（commit charge），对应 `\Process\Private Bytes` |
| Private Working Set | **主口径**：PDH `PdhAddEnglishCounterW("\\Process(*)\\Working Set - Private")` + `PdhCollectQueryData` + `PdhGetFormattedCounterArrayW`，用 `\Process(*)\ID Process == PID` 精确匹配实例；**交叉校验**：`QueryWorkingSet` + `QueryWorkingSetEx` 统计有效且 `Shared=0` 的页 × 4096 | 与任务管理器/P0 §3.2 “Private Working Set” 同义；**不含共享文件页** |
| Working Set（总） | `PROCESS_MEMORY_COUNTERS_EX.WorkingSetSize` | 包含私有页 + 共享 DLL/文件页；仅作 P0 “≤40MB 仅参考”和解释 UIA DLL 共享页差异 |
| Thread Count | `CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD)` + `Thread32First/Next`，匹配 `th32OwnerProcessID == PID` | 存活的 OS 线程数（不含已退出线程对象） |
| CPU | `GetProcessTimes` 累计 kernel+user；空闲阶段首尾差除以墙钟 | 60s 空闲阶段单核百分比 |
| 模块 | `CreateToolhelp32Snapshot(TH32CS_SNAPMODULE)` | 已加载 DLL 列表 |
| COM 创建/释放 | 独立诊断探针 `uia_probe.exe` 的 `Counted<T: Interface>` 包装 | 构造 COM 包装时 `created += 1`；`Drop` 时（其字段随后立即由 Windows crate 调用 `IUnknown::Release`）`released += 1`；`live = created - released` |

> 所有采样均在独立 Python 进程中通过只读 API 完成，不向目标进程注入/修改任何状态。

---

## 四、UIA 句柄增长根因分析

### 4.1 当前代码调用链与生命周期

核心代码（均为既有未提交 P2-B 版本，本轮只读检查）：

- `crates/daemon/src/uia.rs`
  - `ComGuard`（L123-L131）：在 `hr_init.is_ok()` 时于作用域结束调用 `CoUninitialize()`。
  - `lookup_taskbar_button`（L337-L399）：新查询在主线程之外的短生命周期线程内执行 `CoInitializeEx(None, COINIT_MULTITHREADED)` → `CoCreateInstance(CUIAutomation8)`（失败回退 `CUIAutomation`）→ `ElementFromHandle(tray_hwnd)` → `enumerate_taskbar_buttons` → `WindowInfo::from_hwnd` / `resolve_target`；所有 COM 接口变量为作用域局部变量，按 Rust 逆序析构（`IUIAutomationElement`/条件/数组先于 `IUIAutomation` 释放，随后 `ComGuard` 反初始化）。
  - `enumerate_taskbar_buttons`（L282-L334）：每次查询新建 2 个 `CreatePropertyCondition` + 1 个 `CreateOrCondition` → `FindAll(TreeScope_Descendants)` → 循环 `GetElement(i)` 读取属性；返回 `Vec<(IUIAutomationElement, Candidate)>` 在函数结束时释放。**没有** `AddAutomationEventHandler` / `AddPropertyChangedEventHandler` / `TreeWalker` / `CacheRequest`（全文件检索 0 匹配）。
  - `invoke_taskbar_button`（L414-L513）为诊断 CLI 路径，共用同一枚举/解析逻辑，同一 RAII 模式；naive daemon 运行时不走该路径。
- `crates/daemon/src/daemon.rs`
  - `uia_cache`（L162-L223）：`HashMap<isize, CacheEntry>`（`x, taskbar_hwnd, taskbar_rect, at_ms`），`TTL=60_000ms`、`MAX=64`；只存纯值，不持有任何 COM/UIA 对象或内核句柄。
  - `uia_inflight`（L225-L228）：`HashSet<isize>` 防止同 HWND 并发重复查询；仅存 `isize` 键。
  - `spawn_uia_lookup`（L230-L256）：每次缓存未命中 `std::thread::spawn` 新建 OS 线程运行 `lookup_taskbar_button`；完成后若 `target_x=Some` 则 `cache_put`；最后从 `uia_inflight` 移除 key 并退出线程。**没有持久化 worker 线程，没有线程复用池，没有超时取消**。
  - `target_for`（L258-L308）：光标在任务栏 rect 内走光标快速路径（`cursor_x` 入缓存）；否则查缓存，未命中则 `spawn_uia_lookup` 并立即返回 `Err("target_unresolved")`（安全失败，由 `handle_event` 调 `rollback_event`）。
  - `handle_event`（L343-L545）：仅 `target_for` 成功后打开 `first_frame/done/uncloak/uncloaked` 事件并在 `render_genie` 返回后 `CloseHandle`；`open_snapshot` 的 `OpenFileMapping`/`MapViewOfFile` 在所有路径 `UnmapViewOfFile`/`CloseHandle`；`signal_named_event` 每次打开/关闭；`rollback_event` 的 `uncloaked` ack 句柄亦关闭。

### 4.2 COM/UIA/worker 生命周期图

```mermaid
sequenceDiagram
    participant W as daemon anim worker
    participant C as uia_cache / uia_inflight
    participant T as lookup OS thread (std::thread::spawn)
    participant COM as COM / UIA runtime (in-process)

    W->>C: cache_get(hwnd, taskbar_hwnd, taskbar_rect, now)
    alt 缓存命中（TTL 60s 内、布局未变）
        C-->>W: Some(target_x)
    else 缓存未命中 / 光标不在任务栏
        W->>C: uia_inflight.insert(hwnd)
        W->>T: spawn 新线程（不等待结果）
        W-->>W: target_for Err(target_unresolved) → rollback_event（安全失败）
        T->>COM: CoInitializeEx(COINIT_MULTITHREADED)
        T->>COM: CoCreateInstance(CUIAutomation8 / fallback CUIAutomation)
        Note over COM: 进程首次触发：加载 uiautomationcore.dll / UiaManager.dll<br/>一次性驻留 +86 句柄、+4 OS 线程、+~1MiB PWS
        T->>COM: ElementFromHandle(Shell_TrayWnd)
        T->>COM: CreatePropertyCondition ×2 + CreateOrCondition
        T->>COM: FindAll(Descendants) + GetElement/属性读取
        Note over T: 查询结束/任一错误提前返回：局部 COM 包装全部 Drop/Release<br/>ComGuard 配对 CoUninitialize；无事件订阅
        T->>COM: Drop 全部 COM 接口 → CoUninitialize()
        T-->>C: Unique 则 cache_put(target_x, ...)
        T->>C: uia_inflight.remove(hwnd)
        T->>T: 线程退出
    end
```

> 说明：图中“进程首次触发”为一次性常驻状态，不是每次查询产生；后续查询只创建并释放自己的 COM 包装/查询线程，不叠加常驻句柄或线程。

### 4.3 逐项生命周期检查结果

| 检查项 | 代码/实测结论 |
| :--- | :--- |
| UIA 初始化与 COM apartment | 每个 lookup 线程内 `CoInitializeEx(MTA)`；`ComGuard` 在所有正常/错误返回路径配对 `CoUninitialize`；不跨线程共享 `IUIAutomation`；主线程与 anim worker 不初始化 COM |
| Client / Element / Condition / Array 引用计数 | 探针每次完整查询创建并释放 25 个接口包装（1 `IUIAutomation` + 1 root `IUIAutomationElement` + 3 `IUIAutomationCondition` + 1 `IUIAutomationElementArray` + 19 个按钮 `IUIAutomationElement`）；5 次查询累计创建 126 / 释放 126 / live 0；错误提前返回由作用域析构覆盖 |
| UIA worker 线程 | daemon 无持久化 UIA worker，仅每次 cache miss `spawn` 短线程；10 次连续触发期间线程数恒为 9（含 UIA 运行时 + 环境临时线程），未累加；空闲 60s 后环境临时线程退出为 6；standalone probe 显示 UIA 运行时阶段净增 4 线程（CoCreateInstance 阶段 +3，首次完整查询 +1）；`B_long180` 进一步观测到 UIA 运行时线程渐次退出（60s 6 → 69.7s 5 → 125.1s 4 → 136.9s 3 = 2 daemon + 1 UIA），180s 稳态 3 ≤6，但触发后早期 9 >6 |
| 消息队列 / 事件订阅 / 回调 | daemon 无 UIA 事件订阅/回调注册；仅主消息窗口 `GetMessageW` 与 anim worker `mpsc`；`uia_cache` 仅纯数据值；无 UIA element 跨查询缓存（符合 ADR） |
| 缓存与任务栏布局缓存 | `CacheEntry` 有 TTL=60s、容量 64、layout 校验；无句柄/COM 引用；10 次不同 HWND 触发各自写入缓存后句柄仍恒为 180 |
| 超时 / 取消 | `spawn_uia_lookup` 无显式超时/取消机制：调用方立即异步返回 `target_unresolved`（不阻塞动画线程）；后台查询完成后自动退出；正常路径无滞留任务。若 provider 永久挂起，detached 查询线程会挂起（P1 ADR 已列为未验证风险；本轮未构造 provider 挂起，不作为空闲泄漏来源） |
| 异常退出 / 早退 | `CoCreateInstance`/`ElementFromHandle`/condition/`FindAll` 失败均在函数作用域释放已创建接口并执行 `CoUninitialize`；无新增句柄/回调；现有 `uia_inflight` 移除非 RAII（P2-B F-5，仅查询线程 panic 时影响该 HWND 重试，不造成句柄/线程泄漏） |
| 重复初始化 | 每个查询独立 MTA 线程/对象，不共享 COM 状态；10 次重复触发句柄 180 恒定；standalone probe 5 次重复查询句柄 186 恒定 |
| 正常退出 | WM_CLOSE → `GetMessageW` 返回 0 → `run_daemon` 返回 → 进程退出码 0（实测 4.0–6.75ms）；E 组确认 PID 从进程快照消失，无残留后台进程/子进程；OS 回收整个进程句柄表和工作集 |

### 4.4 独立诊断探针：分阶段拆分（隔离 COM/UIA 运行时加载成本）

可执行实验探针（仅存于 `target/p2c_p0_1_evidence/uia_probe/`，**不修改产品源码**）使用 `windows 0.101` 与 daemon 相同 UIA API，在每一步结束后暂停由外部同口径采样器采样：

| 阶段 | 句柄 | 相对 fresh | 线程 | 相对 fresh | Private Bytes MB | PWS (PDH) MB | PWS (QWSEx) MB | WS MB | 模块数 | COM created / released / live |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | :--- |
| `00_fresh` | 89 | — | 4 | — | 1.074 | 0.707 | 0.676 | 7.109 | 17 | 0 / 0 / 0 |
| `01_co_init_uninit_thread`（仅 CoInitializeEx + CoUninitialize） | 92 | +3 | 4 | 0 | 1.211 | 0.816 | 0.785 | 7.973 | 20 | 0 / 0 / 0 |
| `02_co_create_release_thread`（CoCreateInstance+Release，不查询） | 129 | +40 | 7 | +3 | 1.547 | 1.098 | 1.066 | 10.543 | 23 | 1 / 1 / 0 |
| `03_after_lookup1_thread`（首次完整查询，19 按钮） | 186 | +97 | 8 | +4 | 2.691 | 1.910 | 1.879 | 16.727 | 32 | 26 / 26 / 0 |
| `04_after_lookup5_thread`（累计 5 次完整查询） | 186 | +97 | 8 | +4 | 2.691 | 1.914 | 1.883 | 16.730 | 32 | 126 / 126 / 0 |
| `05_after_cofreeunusedlibraries_thread`（`CoFreeUnusedLibrariesEx(0,0)` + CoUninitialize） | 186 | +97 | 8 | +4 | 2.691 | 1.914 | 1.883 | 16.734 | 32 | 126 / 126 / 0 |

阶段观察：

- 单纯 COM 初始化/反初始化仅 +3 句柄、无线程变化。
- 仅 `CoCreateInstance(CUIAutomation8)` + Release（不执行任何查询）就产生 +37 句柄、+3 线程、+0.28 MiB PWS；说明运行时初始化本身会驻留资源。
- 首次完整查询再增加 +57 句柄、+1 线程、+0.81 MiB PWS，并加载 9 个 DLL（含 `uiautomationcore.dll`、`UiaManager.dll`、`OLEACC.dll`、`CoreMessaging.dll`、`dwmapi.dll`、`windowmanagementapi.dll`、`wintypes.dll`、`advapi32.dll`、`CRYPTBASE.DLL`）。
- 第 2–5 次完整查询各自创建并释放 25 个 COM 包装（合计 +100 创建/+100 释放），句柄 186、线程 8、模块 32、PWS 1.914 完全不变；`com_live=0`。
- 规范 COM 清理 API `CoFreeUnusedLibrariesEx(0,0)` + `CoUninitialize` 后，句柄、线程、已加载模块、PWS 全部保持原位，证明无法通过 COM 生命周期 API 卸载 UIA 运行时或回收其常驻资源。

### 4.5 四类资源区分

1. **真正泄漏的 HANDLE**：**未发现**。单次查询创建/释放一一配对（探针 126/126, live=0）；10 次 daemon 触发句柄恒定 180；12 轮动画句柄回到 184（warmup→post 差值 0）；60s 空闲恒定；正常退出后进程消失。daemon 事件/共享内存路径的所有句柄均在早退/正常路径关闭。
2. **COM/UIA 正常运行时常驻资源**：触发一次后常驻 daemon 进程：
   - 句柄 `+86`（B 组 `94→180`；D 组含首次动画为 `+90` → 184）：类型为 `Event +25`、`EtwRegistration +19`、`Key +8`、`ALPC Port +7`、`WaitCompletionPacket +7`、`Mutant +4`、`Thread +4`、`IoCompletion +3`、`File +2`、`IRTimer +2`、`Section +2`、`IoCompletionReserve +1`、`Timer +1`、`TpWorkerFactory +1`；
   - 180s 空闲后部分内部资源自回收：句柄平台 **175（+81）**，类型为 `EtwRegistration +19`、`Event +23`、`Key +8`、`ALPC Port +6`、`WaitCompletionPacket +7`、`Mutant +4`、`Thread +3`、`IoCompletion +3`、`File +2`、`IRTimer +2`、`Section +2`、`TpWorkerFactory +1`、`IoCompletionReserve +1`（`Timer` 与 7 个临时句柄消失，但 ~81 句柄仍常驻）；
   - 线程初始 `+4`，180s 后剩 `+1`（总 3 = 2 daemon + 1 UIA）；模块 `uiautomationcore.dll`、`UiaManager.dll` 180s 后仍加载；
   - PWS 初始 `+~1.0 MiB`，180s 后仍 `+0.49 MiB`（1.336 vs 0.848）；Private Bytes 初始 `+~1.2 MiB`，180s 后 2.223（+0.96）；USER Objects `+1`（3→4），GDI 保持 0；
   - 总 Working Set 初始 `+~8.6 MiB`、180s 后 +8.5 MiB，主要来自共享文件页（UIA DLL 映像），不是 Private WS。
3. **线程与消息队列资源**：daemon 自身常态 2 线程（主消息循环 + `lumen-anim-worker`；本机环境额外 3 个新进程临时线程在 30–60s 内退出，A 组 5→2 证实）；每次 UIA 查询仅瞬时新增 1 个 lookup 线程并退出；UIA 运行时净增 4 线程。daemon 不创建消息队列/UIA 事件循环，仅已有隐藏消息窗口 + mpsc channel。
4. **OS/Explorer/外部波动**：所有组均从同一 daemon 进程采样；B/C/D/E 的句柄波动仅 ±1–2（180–182、183–185），发生在 UIA/运行时内部定时清理前后，方向不增长；A 冷空闲 94 稳定；无 Explorer 重启等其他进程干扰。不把 `Working Set`、`PWS`、`Private Bytes`、`Handle`、`GDI`、`USER` 混用。

---

## 五、最小复现实验 A–E（附对照 F）

### 5.1 设计与阶段

独立 Python 驱动（`target/p2c_p0_1_evidence/lifecycle_harness.py`）对真实 Release daemon + Hook + `lumen-test-app.exe` 执行 6 组独立运行；每组 fresh 进程，采样阶段包含：

- `pre`：启动完成、尚未触发 UIA；
- 触发/动画阶段（B/C：光标在任务栏外 `(400,300)`，触发缓存未命中/异步 UIA；D：首次 UIA + 12 轮 minimize/restore；F：光标在任务栏内、完全不走 UIA 的 12 轮动画对照；E：与 B 相同后正常退出）；
- `post`：触发完成后（D 为 12 轮动画完成后；C 为 10 次触发完成后）；
- `idle`：**1 分钟（60s）× 约 1s 采样**空闲（每组独立），记录 56–57 个样本（首样本在前一阶段结束后 0.3s）；
- `exit`：`WM_CLOSE` 发往 `LumenDockDaemonWnd` 正常退出，检查退出码、退出耗时、PID 是否仍存在；之后清理测试 app。

> 追加 180s 空闲复核（B 组同条件、`idle-s=180`）用于确认 60s 之后资源平台期（见 5.7）。

### 5.2 A–F 四阶段资源总表

表中为各阶段实测值；`idle` 行为 60s 空闲结束时的值（括号内为 60s 内范围/均值）。完整 1s 样本见各组 `samples.csv`。

| 组 | 阶段 | Handles | Threads | GDI | USER | Private Bytes MB | Private WS MB (PDH) | Working Set MB |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **A** 冷启动无 UIA | pre | 94 | 5 | 0 | 3 | 1.258 | 0.840 | 7.801 |
| | idle 60s 结束 | **94**（94–94） | **2**（5→2 @30.4s） | 0 | 3 | 1.172（mean 1.212） | **0.793**（mean 0.815） | 7.754（mean 7.776） |
| **B** 单次 UIA | pre | 94 | 5 | 0 | 3 | 1.262 | 0.844 | 7.801 |
| | post | **180** | **9** | 0 | 4 | 2.453 | 1.852 | 16.422 |
| | idle 60s 结束 | **181**（180–182，mean 181.0） | **6**（9→6 @61.1s） | 0 | 4 | 2.367（mean 2.448） | **1.805**（mean 1.849） | 16.367（mean 16.415） |
| **C** 10 次 UIA | pre | 94 | 5 | 0 | 3 | 1.270 | 0.848 | 7.809 |
| | post | **180** | **9** | 0 | 4 | 2.660 | 1.965 | 16.602 |
| | idle 60s 结束 | **181**（180–181，mean 180.61） | **6**（9→6 @61.5s） | 0 | 4 | 2.574（mean 2.648） | **1.918**（mean 1.958） | 16.547（mean 16.590） |
| **D** UIA + 12 轮动画 | pre | 94 | 5 | 0 | 3 | 1.270 | 0.848 | 7.809 |
| | after UIA+1st restore | **184** | 9 | 0 | 4 | 2.496 | 1.859 | 16.844 |
| | active（75 样本） | 184–189（mean 186.05） | 9 | max 4 | max 6 | mean 6.245 | mean 5.581 | mean 22.544（peak 30.855） |
| | post（12 轮结束） | **184** | 9 | 0 | 4 | 2.500 | 1.863 | 16.926 |
| | idle 60s 结束 | **183**（183–185，mean 184.35） | **5**（9→6 @60.5s→5 @70.1s） | 0 | 4 | 2.383（mean 2.456） | **1.797**（mean 1.838） | 16.852（mean 16.894） |
| **E** UIA + 正常退出 | pre | 94 | 5 | 0 | 3 | 1.266 | 0.844 | 7.805 |
| | post | **180** | **9** | 0 | 4 | 2.672 | 1.910 | 16.484 |
| | idle 60s 结束 | **181**（180–182，mean 181.04） | **6**（9→6 @60.9s） | 0 | 4 | 2.332（mean 2.536） | **1.770**（mean 1.858） | 16.336（mean 16.428） |
| | exit | 进程正常退出（见 5.4） | — | — | — | — | — | — |
| **F** 纯动画无 UIA 对照 | pre | 94 | 5 | 0 | 3 | 1.281 | 0.855 | 7.816 |
| | active（36 样本） | 94–105（mean 101.64） | 5 | max 3 | max 6 | mean 4.670 | mean 4.182 | mean 13.636 |
| | post（12 轮结束） | **100** | 5 | 0 | 4 | 1.395 | 0.941 | 8.754 |
| | idle 60s 结束 | **100**（100–100） | **2**（5→2 @60.4s） | 0 | 4 | 1.297（mean 1.373） | **0.887**（mean 0.929） | 8.699（mean 8.741） |

> 交叉校验：`QueryWorkingSetEx` 非共享页计算的 Private WS 与 PDH `Working Set - Private` 在所有组中差异约 0.02–0.04 MiB（如 B idle mean：PDH 1.849 vs QWS 1.817；C 1.958 vs 1.927；D 1.838 vs 1.807），两者一致；与总 `Working Set`（含共享 DLL 页，16–17 MiB）明显不同。B_long180（180s）见 §5.7：末值 H175 / T3 / PB 2.223 / PWS 1.336 / WS 16.309 MiB。
>
> 空闲 CPU：A/B/C/D/E/F 各组 60s 空闲期间的进程 kernel+user 累计 CPU 差值均为 `0.0000s`（0.0000%/单核）。线程下降（5→2 / 9→6 / 9→6→5）与 Private/PWS 小幅下降 ~0.07 MiB 同时发生，且 A 组（无 UIA）也出现 5→2 的同一环境临时线程退出，证实初始 5 线程中的 3 个是本机环境的新进程临时线程，而非 daemon 或 UIA 独有。

### 5.3 A 组：冷启动、未触发 UIA

- 日志：无 `UIA_*`、无 `ANIM`、无 `target_for failed`；metrics 文件为空（0 行）。
- 60s 空闲：句柄恒定 94；Private Bytes 1.258→1.172 MiB；PWS 0.840→0.793 MiB；WS 7.801→7.754 MiB；线程 5→2（约 30.4s 环境临时线程退出），CPU 0.0000s。
- 正常退出：exit code 0，4.0 ms，PID 消失。

### 5.4 B 组：单次 UIA 触发与 E 组：正常退出

**B 组（触发）**：

- 光标移至 `(400,300)`（任务栏外），发送 `WM_APP_MINIMIZE`。daemon 日志：
  - `[worker] target_for failed: target_unresolved`（安全失败，未渲染动画；metrics 1 行 `ok=0, note=target_fail:target_unresolved`）；
  - `UIA_RESOLVED hwnd=0xF0A80 target_x=646 outcome=unique via=Some("appid") elapsed_ms=98.57`（触发→解析完成墙钟 142.07 ms）。
- post：Handles 94→**180**（+86），Threads 5→**9**（+4），USER 3→4（+1），GDI 仍 0，Private Bytes 1.262→2.453 MiB（+1.191），PWS 0.844→1.852 MiB（+1.008），总 WS 7.801→16.422 MiB（+8.621，主要来自 UIA DLL 共享页）。
- 模块：`uiautomationcore.dll`、`UiaManager.dll` 新加载并在 60s 空闲后仍存在。
- 60s 空闲：Handles 180–182（mean 181.0），Threads 9→6（61.1s 时环境临时线程退出），GDI 0，USER 4，PWS 1.849 mean，CPU 0.0000s。**无持续增长，句柄平台 ~181。**

**E 组（正常退出）**：

- 与 B 相同触发一次 UIA；Post 180 句柄 / 9 线程 → 60s 空闲 180–182 / 6 线程，CPU 0.0000s；退出前句柄 181。
- 向 daemon 消息窗口发送 `WM_CLOSE`：`exit_code=0`，退出耗时 **6.75 ms**，`pid_still_exists_after=false`，`normal_exit_reclaimed=true`；之后测试 app 正常关闭，无残留 `lumendockd.exe` / `lumen-test-app.exe` / 子进程。
- 资源回收方式：进程退出时 Windows 回收整个进程句柄表、线程、私有页与已映射模块；daemon 无子 helper 进程，无持久化文件/共享内存句柄遗留。

### 5.5 C 组：连续 10 次 UIA 触发（不同 HWND）

启动 10 个独立 `lumen-test-app.exe`（各自不同 HWND/缓存键），daemon 启动时注入各自 Hook；光标置于任务栏外，逐个发送 `WM_APP_MINIMIZE`，每个窗口等待自身 `UIA_RESOLVED` 后 0.35s 采样：

| 触发 # | 结果（全部 `unique via appid target_x=646`） | UIA elapsed ms | 墙钟 ms | Handles | Threads | GDI | USER | Private MB | PWS MB |
| ---: | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | `UIA_RESOLVED hwnd=0x7F10F0` | 85.82 | 122.81 | **180** | **9** | 0 | 4 | 2.656 | 1.887 |
| 2 | `UIA_RESOLVED hwnd=0x5503E6` | 62.44 | 102.04 | **180** | **9** | 0 | 4 | 2.656 | 1.887 |
| 3 | `UIA_RESOLVED hwnd=0x50A88` | 57.54 | 101.78 | **180** | **9** | 0 | 4 | 2.656 | 1.895 |
| 4 | `UIA_RESOLVED hwnd=0xB30840` | 60.77 | 101.57 | **180** | **9** | 0 | 4 | 2.656 | 1.898 |
| 5 | `UIA_RESOLVED hwnd=0x290B00` | 61.80 | 102.82 | **180** | **9** | 0 | 4 | 2.656 | 1.914 |
| 6 | `UIA_RESOLVED hwnd=0x40A96` | 69.44 | 101.98 | **180** | **9** | 0 | 4 | 2.656 | 1.922 |
| 7 | `UIA_RESOLVED hwnd=0x28095A` | 59.67 | 102.73 | **180** | **9** | 0 | 4 | 2.656 | 1.957 |
| 8 | `UIA_RESOLVED hwnd=0x409FC` | 61.65 | 102.43 | **180** | **9** | 0 | 4 | 2.656 | 1.957 |
| 9 | `UIA_RESOLVED hwnd=0x4303EC` | 55.39 | 102.27 | **180** | **9** | 0 | 4 | 2.656 | 1.961 |
| 10 | `UIA_RESOLVED hwnd=0x3200DE` | 81.77 | 123.32 | **180** | **9** | 0 | 4 | 2.660 | 1.965 |

- 10/10 成功唯一定位（`via=appid, target_x=646`）；10/10 `target_fail:target_unresolved`（未渲染动画）。
- **第 1 次到第 10 次句柄恒为 180、线程恒为 9、Private Bytes 2.656–2.660 MB**；PWS 仅 1.887→1.965 MB（+0.078 MB，含工作集采样波动）；GDI=0/USER=4。无累加趋势。
- post 180/9 → 60s 空闲 180–181（mean 180.61）、线程 9→6（61.5s）、CPU 0.0000s；exit code 0（6.08ms）。

### 5.6 D 组：UIA 后多轮 minimize/restore 与 F 组：纯动画对照

**D 组（UIA + 12 轮 minimize/restore）**：

- 首次最小化：`[worker] target_for failed: target_unresolved`（安全失败，metrics 1 行 ok=0）；UIA 解析 `target_x=646 outcome=unique via=appid elapsed=92.82ms`；首次恢复起缓存命中，目标 646。
- 12 轮循环共产生 25 条 `ANIM`（1 次 warmup restore + 12×2）；全部 `target_x=646`；12/12 轮 `iconic_after_min=true`、`iconic_after_rest=false`、`cloak_after_rest=0`（`all_cycles_ok=true`）。**UIA 仅触发 1 次**，后续 24 次动画全部命中缓存。
- 12 轮动画期间（75 个 active 样本）：Handles 184–189（峰值 +5）、GDI 峰值 4、USER 峰值 6、PWS 均值 5.581 MiB（峰值约 10.8 MiB，来自动画快照/画布）、总 WS 均值 22.544 MiB、线程恒 9。
- 12 轮完成后：Handles **184**、GDI 0、USER 4、PWS 1.863 MiB、WS 16.926 MiB；warmup→post 的句柄类型差值 **{}（0）**，证明多轮动画无句柄累积，所有临时 GDI/USER/内存回落。
- 相对 B/C 的 180 句柄，首次动画一次性增加 4 个常驻句柄（`EtwRegistration +3`、`ALPC Port +1`）；D 组 pre→post 类型差：`Event +25, EtwRegistration +22, ALPC Port +8, Key +8, WaitCompletionPacket +7, Mutant +4, Thread +4, IoCompletion +3, File +2, IRTimer +2, Section +2, IoCompletionReserve +1, Timer +1, TpWorkerFactory +1`（+90）。
- 60s 空闲：Handles 183–185（mean 184.35）、线程 9→6（60.5s）→5（70.1s）、GDI 0、USER 4、PWS 1.797 末值 mean 1.838、CPU 0.0000s；exit code 0（6.02ms）。

**F 组（纯动画、无 UIA 对照）**：

- 光标放在任务栏内，每次事件走 `inside_taskbar` 快速路径；`uia_count=0`（无 `UIA_RESOLVED`/`UIA_EMPTY`），未加载 `uiautomationcore.dll`/`UiaManager.dll`。
- 12 次 `ANIM` 全部成功，12 轮状态全部正确（`all_cycles_ok=true`），无 `target_fail`。
- 动画 active 峰值：Handles 105（mean 101.64）、GDI 3、USER 6、PWS 均值 4.182 MiB、Private 均值 4.670 MiB；结束后回落 Handles **100**（+6：`EtwRegistration +3`、`ALPC Port +1`、`Event +1`、`IoCompletion +1`）、GDI 0、USER 4、PWS 0.941 MiB、WS 8.754 MiB。
- 60s 空闲：Handles 恒定 **100**、线程 5→2（60.4s 环境临时线程退出）；CPU 0.0000s；exit code 0（6.02ms）。
- 结论：**纯动画路径一次性只增加 6 个句柄、线程不增，远低于 P0（≤120、≤6）；~86 句柄缺口的来源确认为 UIA 运行时加载，不是动画/渲染/事件路径。**

### 5.7 句柄类型、模块与时间曲线汇总

**B/C/E（单次或 10 次 UIA，无动画）pre→post 句柄类型增量（总计 +86）**：

| 类型 | pre | post | Δ |
| :--- | ---: | ---: | ---: |
| Event | 15 | 40 | **+25** |
| EtwRegistration | 38 | 57 | **+19** |
| Key | 8 | 16 | **+8** |
| ALPC Port | 2 | 9 | **+7** |
| WaitCompletionPacket | 6 | 13 | **+7** |
| Mutant | 1 | 5 | **+4** |
| Thread | 0 | 4 | **+4** |
| IoCompletion | 3 | 6 | **+3** |
| File | 7 | 9 | **+2** |
| IRTimer | 4 | 6 | **+2** |
| Section | 0 | 2 | **+2** |
| IoCompletionReserve | 0 | 1 | **+1** |
| Timer | 0 | 1 | **+1** |
| TpWorkerFactory | 2 | 3 | **+1** |
| **合计** | **94** | **180** | **+86** |

- `File`/`Section` 增量对应 UIA DLL 与依赖加载；`EtwRegistration` 为 UIA/依赖向 ETW 注册的 provider 句柄（OS 生命周期内常驻，应用代码不持有注册对象）；`Event`/`ALPC Port`/`WaitCompletionPacket`/`IoCompletion`/`Thread` 等为 COM/UIA 运行时线程池与内部通信对象。均为运行时结构，不是 daemon 业务打开的未关闭句柄。
- post→idle60：B/C 仅 `ALPC -1, Event +1, Thread +1`（净 +1）；D 仅 `ALPC -1`；E 0 变化。无单调增长。
- 模块：pre 仅已加载 `ole32.dll/combase.dll/RPCRT4.dll/oleaut32.dll`；post/idle60 额外常驻 `uiautomationcore.dll`、`UiaManager.dll`。

**追加长空闲复核（`group_B_long180`，单次 UIA + 180s idle）**：

| 时间（Recorder elapsed_s） | 事件/阶段 | Handles | Threads | Private MB | PWS MB | WS MB |
| ---: | :--- | ---: | ---: | ---: | ---: | ---: |
| 1.967 | pre（冷启动） | 94 | 5 | 1.262 | 0.848 | 7.809 |
| 3.467 | post（UIA 完成） | 180 | 9 | 2.668 | 1.840 | 16.469 |
| 32.446 | idle_27 | 182 | 9 | 2.406 | 1.809 | 16.430 |
| 61.186 | idle_54 | 182 | 6 | 2.316 | 1.758 | 16.379 |
| 63.322 | idle_56 | 181 | 6 | 2.316 | 1.758 | 16.379 |
| 69.689 | idle_62 | 179 | 5 | 2.285 | 1.738 | 16.359 |
| 125.138 | idle_114 | 177 | 4 | 2.254 | 1.352 | 16.328 |
| 136.870 | idle_125 | 175 | 3 | 2.223 | 1.336 | 16.309 |
| 182.725 | idle_last（180s 末） | **175** | **3** | **2.223** | **1.336** | **16.309** |

- 180s 空闲汇总（n=169）：Handles min 175 / max 182 / mean 178.57；Threads min 3 / max 9；GDI 0；USER 4；Private Bytes mean 2.349（末 2.223）；PWS mean 1.592（末 1.336）；QWS mean 1.561；WS mean 16.372（末 16.309）；179s 空闲 CPU 总增量 0.0000s（0.0000%/核；UIA 触发本身累计 CPU 约 0.0313s）。
- 末态模块仍包含 `uiautomationcore.dll`、`UiaManager.dll`；句柄类型相对 pre 仍多 **+81**：`Event +23, EtwRegistration +19, Key +8, WaitCompletionPacket +7, ALPC Port +6, Mutant +4, Thread +3, IoCompletion +3, File +2, IRTimer +2, Section +2, IoCompletionReserve +1, TpWorkerFactory +1`（`Timer` 等 7 个临时句柄在长空闲中消失）。
- 解释：UIA 运行时在 60–137s 内逐步退出 3 个内部线程并释放 7 个临时句柄（180→175、9→3、PWS 1.84→1.336）；最后 ~46s（136.9→182.7s）观测平台未再下降，仍远高于 P0 Handle ≤120。稳态 3 线程 = 2 个 daemon 自有线程（主消息循环 + anim worker）+ 1 个 UIA 常驻线程。10 分钟正式空闲采样仍未验证，但按 180s 平台不能假设会降至 ≤120。

---

## 六、修复原则对照、修复 diff 与决策

### 6.1 是否存在明确生命周期缺陷

按任务“只有发现明确的生命周期缺陷才实施最小修复”的原则逐项检查：

| 优先检查项 | 结果 | 证据 |
| :--- | :--- | :--- |
| 未释放的 COM 引用 | **无** | 源路径全部局部 RAII；探针 5 次查询 `126 created / 126 released / live=0`；错误提前返回由 Rust 作用域析构 |
| 重复创建的 worker | **无** | daemon 不持有常驻 UIA worker；每次 cache miss 仅 1 个短生命周期 lookup 线程并退出；10 次连续触发线程恒 9（含环境临时线程），未累加 |
| 未注销的事件订阅/回调 | **无** | 源码检索无 `AddAutomationEventHandler` / `AddPropertyChangedEventHandler` / Walker / CacheRequest；UIA 未注册任何事件回调 |
| 未关闭的句柄 | **无（daemon 业务路径）** | `open_snapshot`、`signal_named_event`、`open_named_event`、`rollback_event` 在所有路径关闭；动画 active 峰值（Handles 189、GDI 4、USER 6）结束后回落（184、GDI 0、USER 4）；纯动画对照 F 稳态 100/GDI 0 |
| 超时后保留无效任务 | **无观测到的无效任务** | daemon 不等待 UIA：`target_for` 立即返回 `target_unresolved` 并安全失败，后台线程查询完成后退出并清 `uia_inflight`；当前无显式 UIA 超时/取消机制（如 provider 永久挂起则 detached 线程风险仍在，P1 ADR 已记录，本轮未观测到，不影响空闲句柄平台值） |
| 重复初始化/异常早退 | **无句柄/线程累积** | 每次独立 MTA 线程/对象；失败路径已有 `ComGuard` 与 RAII；`uia_inflight` 移除非 RAII（P2-B F-5，仅 panic 时影响该 HWND 重试，非本缺口） |

**结论：未发现明确生命周期缺陷；唯一的可观测缺口来自 Windows UIA/COM 运行时首次在进程内加载后的一次性常驻资源。**

### 6.2 修复 diff

**本轮未修改任何产品源码，修复 diff 为空。** 未触碰：

- `crates/hook/**`（含 P2-A 冻结改动）、`crates/protocol/**`、`SnapshotHeader`、cloak 握手；
- `crates/daemon/src/render.rs`、`capture.rs`、`daemon.rs`、`uia.rs` 既有 P2-A/P2-B/C1/CPU-1/CPU-2 改动；
- `experiments/p2c1-dcomp-spike/**` 与全部历史报告/证据；
- P0 阈值（`docs/P0_PERFORMANCE_BUDGET.md` 未改）。

修复 attempt（仅诊断，不改产品代码）：

- 在独立探针中调用 `CoFreeUnusedLibrariesEx(0, 0)` + `CoUninitialize()`：模块 32、句柄 186、线程 8 保持不变（见 §4.4 stage 05）。
- 未尝试 `FreeLibrary` 强卸 UIA 运行时等不受支持/不安全手段。

### 6.3 对 P2-B 行为的影响评估

- **零源码改动**，P2-B 的 AppId 优先级、三层唯一性裁决、缓存 TTL/容量/布局失效、安全失败与 `rollback_event` 全部保持原样。
- 本轮实测确认：首个非任务栏触发仍 `target_unresolved` 安全跳过动画；异步 `UIA_RESOLVED` 仍为 `outcome=unique via=Some("appid") target_x=646`；D 组后续 25 次动画全部 `target_x=646`、12/12 状态与 cloak=0 正确；F 组纯动画 12/12 正确；A–F 全部退出正常、无 render/open/uncloak 错误。

---

## 七、P0 空闲资源预算对照

依据 `docs/P0_PERFORMANCE_BUDGET.md` §3.2（启动完成等待 10 分钟，采样 60s×1s）及 §6.2 长期阈值；**不得修改 P0 阈值**。本轮提供的是 60s 空闲采样（A–F 各组）+ 180s 空闲平静复核（B_long180），**未执行 10 分钟启动稳态/60s 正式采样**，故在对应条目注明“本轮 60s/180s 实测；10min 正式采样仍待补”。

| P0 原始要求 | 本轮实测（60s 空闲；A 冷基线 / B 单 UIA / C 10 次 / D UIA+动画 / E 退出前 / F 纯动画） | 判定 |
| :--- | :--- | :--- |
| **Handle Count ≤ 120** | A：94 恒定；F：100 恒定；**触发 UIA 后 B：180–182（mean 181），C：180–181（mean 180.61），E：180–182（mean 181.04），D（+动画）：183–185（mean 184.35）**；`B_long180`：180s 内 182→175（mean 178.57，末值 175，仍 +81） | **FAIL（UIA 触发后）**；冷启动 / 纯动画路径通过；180s 后仍 >120 |
| **Threads ≤ 6** | A：5→2（30s 环境临时线程退出后 2）；F：5→2；UIA 组：触发后早期 9（含 3 个本机环境临时线程 + 4 个 UIA 线程），60s 空闲后 B/C/E=6、D=5；`B_long180`：9→6（61s）→5（69.7s）→4（125.1s）→3（136.9s；2 daemon + 1 UIA），末值 3 | **CONDITIONAL PASS**：180s 稳态 3 ≤6；60s 时 6 恰在边界；触发后前 ~60s 为 9 >6；10min 正式稳态未测 |
| Private Working Set 均值 ≤15MB（目标 5–10MB），p95 ≤15MB | 60s 空闲均值：A 0.815，B 1.849，C 1.958，D 1.838，E 1.858，F 0.929 MiB；最高单样本 < 2.0 MiB；`B_long180` 180s mean 1.592、末值 1.336 MiB | **PASS（60s/180s）**；10min 启动稳态仍待补 |
| Private Bytes 均值 ≤20MB | 60s 空闲均值：A 1.212，B 2.448，C 2.648，D 2.456，E 2.536，F 1.373 MiB；`B_long180` mean 2.349、末值 2.223 MiB | **PASS（60s/180s）**；10min 仍待补 |
| Working Set（含共享页）≤40MB 仅参考 | 60s 空闲：A 7.776，B 16.415，C 16.590，D 16.894，E 16.428，F 8.741 MiB；`B_long180` mean 16.372、末值 16.309 MiB；D active 均值 22.544、采样峰值 30.855 MiB | **参考项通过（<40MB）**；不能与 PWS 混用 |
| 空闲 CPU 平均 ≤0.1% 单核（1s 峰值 ≤0.5%） | 组级 60s 首尾累计 CPU 差均为 `0.0000s`（0.0000%/核）；`B_long180` 179s 累计 CPU 差 `0.0000s` | **PASS（60s/180s）**；10min 正式采样仍待补 |
| 无动画时 GPU 引擎 0%（噪声 <0.5%） | CPU 路线无 D3D/DXGI/DComp/GPU 设备创建（代码审计；P2-C 最终已确认）；本轮未采 GPU Engine 计数器 | **未正式验证**（架构上无 GPU 使用） |
| 无 WebView2 子进程 / 无额外子进程 | 原生 Rust 单进程 daemon；A–F 运行期间无子进程产生，退出后无残留 | **PASS** |
| GDI / USER 对象空闲稳定 | GDI 0（A–F idle 均 0）；USER 3（A/F 纯空闲）→ 4（UIA 触发后 +1）；动画 active 峰值 GDI 4/USER 6，结束后回落 GDI 0/USER 4 | **PASS（稳定可回落；USER +1）** |
| 10s 内资源回到动画前基线 +2MB | D 动画 active PWS 均值 5.581 MiB / 峰值约 10.8 MiB，结束后 1.863 MiB（接近动画前 1.859）；总 WS 30.855→16.926 MiB；GDI/USER/句柄回落（除一次性+4） | **PASS（动画临时资源回落）** |
| 10,000 次动画 soak / 8h idle / Explorer 20 次重启 | 未执行；本轮 D（12 轮 25 动画）、F（12 动画）、B_long180（180s）无增长 | **未验证（完整长跑需后续阶段）** |

### 7.1 缺口归类（本轮结论）

1. **唯一硬性预算 FAIL**：触发 UIA 后 `Handle Count` 180–185 > 120（稳定平台，非持续增长；独立探针 186/186、P1 ADR +92 句柄佐证）。来源是 Windows UIA 运行时在进程内的一次性常驻加载，无法由进程内 COM 生命周期 API 回收；P0 阈值未改。
2. **需口径确认/边界项**：`Threads ≤ 6`——60s 稳态 6（边界）或 5，`B_long180` 180s 稳态 3 ≤6；触发后前 ~60s 为 9 >6（含本机环境 3 个临时线程）；10min 正式采样未测。`PWS/Private Bytes` 实际上远低于 15/20MB，纠正了此前把含共享页 Working Set（+~9MB）当作私有内存的误解。
3. **未验证项**（不能声称合规）：10 分钟启动后 60s 正式采样（本轮为触发后 60s/180s 空闲）、GPU Engine 采样、10,000 次动画、8h 空闲、Explorer 20 次重启、空闲磁盘写/定时器 ETW 观测、provider 永久挂起超时场景。

---

## 八、为何无法释放，以及如何满足 P0 空闲预算

### 8.1 为何进程内无法释放

1. **对象引用已正确释放，不等于运行时卸载**：`IUIAutomation` / `IUIAutomationElement` / condition / element array 的 `Release` 只减少 COM 对象引用计数；Windows 的 UIA 客户端实现（`uiautomationcore.dll` + `UiaManager.dll`）在首次激活后保留进程级运行时状态：provider/事件基础设施、ETW provider 注册、AppCompat/注册表句柄、ALPC/RPC 端口、线程池完成端口与等待包，以及若干后台线程。
2. **独立实测证明**：
   - 探针在全部 COM 包装释放（`live=0`）并 `CoUninitialize` 后，执行文档化的 `CoFreeUnusedLibrariesEx(0,0)`，仍保持 186 句柄 / 8 线程 / 32 模块，无任何下降；
   - daemon B/C/E 在 60s 空闲内，10 次重复触发句柄恒为 180；60s 平台 180–182；`B_long180` 180s 末 175（+81）；UIA 模块仍加载；
   - P1-E4.1 ADR 独立佐证：Plan A1（每查询新线程、释放、CoUninitialize）第 1 次后 189 句柄，30 次后 189，退出后 187（基线 95，+92）；Plan A2 30 次后 187；Plan B 300 次热查询恒 190；`shutdown()` 仅回收约 3 句柄；A/B 任一方案均无法回收该 +92。
3. **不可用的“强行卸载”**：UIA 运行时含有由系统/COM 托管的后台线程与进程内全局注册；产品代码调用 `FreeLibrary` 强制卸载 DLL 属于未定义/不安全行为，且无法可靠清理已启动线程/ETW/回调，不在本阶段可行修复范围。
4. **正常退出可回收**：E 组验证 `WM_CLOSE` 正常退出后进程完全消失（exit 0，6.75ms），OS 销毁整个地址空间/句柄表/线程；无子进程/孤儿进程。但这只发生在进程退出，不能解决“进程运行期间空闲预算 ≤120”。

### 8.2 如何满足 P0 空闲预算（供人工架构决策，不在本轮实施）

P0 未包含强制“UIA 必须在 daemon 进程内”的约束；当前缺口来自进程内加载 UIA。可选路径对比：

| 路径 | 做法 | 预算结果（估算/依据） | 优点 | 代价/风险 | 本轮建议 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **选项 1（推荐）：短生命周期 UIA helper 进程** | 仅在 cache miss 时由 daemon 异步启动独立短生命周期 helper（复用现有 `uia.rs` API 与唯一性解析；通过内部 CLI/子进程输出返回 `target_x` 与诊断信息，helper 查询完成后立即退出）；daemon 只持有缓存结果，不在自身进程加载 UIA 运行时 | daemon：触发前后约 94→100 句柄（若无动画仍 94）、线程 2（含本机环境 5）、PWS 0.84–0.94MB、Private 1.26–1.40MB，**全部满足 P0 ≤120 / ≤6 / ≤15 / ≤20**；helper 仅存在 ~100–300ms 后退出，空闲时无第二进程 | 严格满足 P0 且保留 P2-B 全部定位/安全失败/缓存语义；无需改 Hook、协议、`SnapshotHeader`、cloak 握手 | 每次 miss 承担新进程初始化 + UIA 冷加载（参考 P2-B 观测冷查询 138–299ms；异步解析，首帧本已按 `target_unresolved` 安全跳过，后续缓存命中热路径无影响）；需设计进程超时/强杀与回收、daemon 退出时子进程清理、防参数注入、并发去重、单实例/重复触发保护；若 helper 挂起需看门狗 | 若必须坚持 P0 当前阈值，**推荐先立项按此方向设计/评审**；本轮不扩大范围直接改架构 |
| **选项 2：人工修订/豁免 P0 空闲名额** | 由产品/审核方明确将“已触发 UIA 后的稳态”列为独立预算：例如 Handles ≤200、Threads 维持 ≤6（或允许触发初期临时线程）、PWS/PB/CPU 现行门槛不变；P0 文档与验收口径同步修订 | 实测：Handles 180–185（≤200 可纳入）、稳态 6 线程（若按 10min 稳态；本机环境初期 9 因额外 3 临时线程）、PWS 1.8–2.0MB、PB 2.4–2.7MB、CPU 0 | 无需新增进程/IPC/生命周期复杂度；保持当前已验收 UIA 行为与最低延迟 | 直接改变 P0 原始预算（本阶段明确禁止擅自修改）；需产品正式批准并记录风险；180+ 句柄对长期资源余量/多实例/第三方监控不友好 | 仅作为需人工签署的产品例外，本阶段不修改 P0 |
| 选项 3：常驻 UIA helper 进程 | 单独常驻 helper 持有 UIA | daemon 空闲达标，但系统总包仍存在 ~180+ 句柄/8–9 线程的第二进程；空闲多进程 | daemon 自身数字好看 | 违反“空闲最少进程/无空闲辅助进程”取向，未减少总资源 | 不推荐 |
| 选项 4：禁用 UIA，仅支持任务栏点击光标路径 | 删除/禁用非任务栏 UIA 解析 | daemon 冷空闲 94/2、纯动画 100/2，满足 P0 | 无 UIA 开销 | 破坏 P2-B 非任务栏点击/键盘触发/本地化 AppId 唯一定位与安全失败设计；功能回退 | 不推荐 |

**本轮决策建议**：

- **不要**为了凑 Handle Count 做 `FreeLibrary`、破坏 P2-B 或把 UIA 降级为不安全启发式；
- **如果 P0 空闲预算（Handle ≤120 / Thread ≤6）必须原样满足**：选择选项 1，先单独评审/实现短生命周期 UIA helper 进程（需要修改 daemon 进程启动/回收逻辑，跨进程输出解析；不改 Hook/协议/SnapshotHeader；需单独 E2E 与异常测试）；
- **如果产品接受进程内 UIA 作为 P0 明确例外**：选择选项 2，由审核方修订预算口径并记录（届时 Handles 180–185、稳态 PWS ~1.9MB 等有本轮完整实测支撑）；
- 本轮到此停止，不擅自开展上述任一架构修改。

---

## 九、验证

### 9.1 范围与构建/测试策略

- 本轮**未修改产品源码**（无修复 diff），未触碰 Hook、协议、`SnapshotHeader`、cloak 握手、渲染器与 GPU Spike；也未修改 P0 阈值。
- 依据任务“如有修复，执行 Release build / 测试 / 重跑相关测试，不重复完整 P2 测试矩阵”，本轮仍执行基础构建与单元测试以确认工作区可构建、既有测试全部保持通过，并执行针对本次问题的 A–F 生命周期实验与探针阶段实验。
- 原 P2-A/P2-B/C1/CPU-1/CPU-2 报告与既有测试证据未删除、未覆盖；本轮未重跑完整 P2-B 矩阵（因无代码改动，且任务明确要求只重跑相关测试）。

### 9.2 构建与单元测试（本轮实跑）

| 检查 | 命令 | 结果 |
| :--- | :--- | :--- |
| Release 构建 | `cargo build --release -p lumendockd` | **EXIT=0**（Finished release 2.51s；重建产物 SHA-256 前缀 `B60AFCA5CD7714611E10915E`；`.text/.data/.reloc/.pdata` 与实验用 `AC30...` 字节一致，仅 `.rdata` 链接元数据不同） |
| daemon 单元测试 | `cargo test -p lumendockd` | **EXIT=0；16 passed / 0 failed / 2 ignored**（0.20s） |
| workspace 测试 | `cargo test --workspace` | **EXIT=0；lumen-geometry 5 passed，lumendockd 16 passed / 2 ignored，其余 0；合计 21 passed / 0 failed / 2 ignored**；doc-tests 0 |

> 说明：上述构建/测试不修改产品源码；Release 二进制哈希复核见 §2.2（`AC30E63757A0E2C5...`）。

### 9.3 UIA 生命周期与回归验证（本轮实测）

| 验收要求 | 本轮证据 | 结果 |
| :--- | :--- | :--- |
| UIA 首次触发 | B 组 `target_unresolved` 安全失败（无动画），`UIA_RESOLVED ... target_x=646 outcome=unique via=appid elapsed=98.57ms`；句柄 94→180，线程 5→9，GDI 0，USER 3→4 | PASS（行为正确；资源阶跃已记录） |
| 重复触发 10 次 | C 组 10/10 `unique via appid target_x=646`；每次句柄 180、线程 9、GDI 0、USER 4；PB 2.656–2.660MB，PWS 1.887→1.965MB；无累加 | PASS |
| 空闲回收（60s） | A：94 恒定，CPU 0.0000s；B/C/E：180–182 平台，线程 9→6（环境临时线程退出），CPU 0.0000s；D：183–185，线程 9→6→5；F：100→100，线程 5→2；`B_long180`：180s 末 H175/T3、PWS 1.336MB、CPU 0.0000s、模块仍加载；无持续增长 | PASS（无泄漏；180s 后 Handle 175 仍 > P0 120） |
| 正常退出 | A–F 全部 `WM_CLOSE` → exit_code=0、4.0–6.75ms、PID 从进程快照消失；E 组 `normal_exit_reclaimed=true`；无残留 `lumendockd.exe`/`lumen-test-app.exe`/子进程 | PASS |
| 任务栏定位与 minimize/restore E2E | D 组 1 次 UIA + 12 轮循环（25 动画，全部 `target_x=646`；12/12 状态 `iconic_after_min=true, iconic_after_rest=false, cloak_after_rest=0`）；F 组无 UIA 12 动画全部通过；A–F 无 render/open/uncloak 错误 | PASS |
| 失败回滚 | P2-B 既有 `target_unresolved` 安全失败 + restore 回滚证据保持不变；本轮 B/C/E/D 首次 `target_unresolved` 均安全失败不渲染；无源码变更不重跑完整 rollback 矩阵 | PASS（既有证据有效 + 本轮安全失败复验） |
| UIA 超时 / 挂起 | 当前实现无显式 UIA 超时；调用方异步立即返回 `target_unresolved`，不阻塞 anim worker；正常路径线程完成后退出；provider 永久挂起场景仍属 P1 ADR 未验证风险（本轮未构造，不影响空闲句柄平台结论） | 未验证（既有残余风险，记录） |
| P2-B 唯一性/安全失败无回归 | C 组 10/10、D 组 1/1 `outcome=unique via=Some("appid") target_x=646`；无 960 中点回退；首触发 `target_fail:target_unresolved`；后续全用缓存 646；F 组走光标快速路径无 UIA 也正常 | PASS |

### 9.4 结论验收核对

- **句柄数不再持续增长**：已证明（探针 5 次 186 恒定；daemon 10 次 180 恒定；12 轮动画 warmup→post 0 增长；60s/180s 空闲平台）。
- **空闲资源满足 P0 预算，或明确给出尚未满足原因**：未满足项明确为 **Handle Count 175–185 > 120**（P0 §3.2；60s 180–185，180s 末 175）；根因为进程内 UIA 运行时一次性常驻资源，无法由 COM/生命周期 API 释放，独立探针与 P1 ADR 双重证据支持。PWS/Private Bytes/Working Set/空闲 CPU/GDI/USER 均在预算内；稳态线程 3（180s）/6（60s）/5（D）≤6，触发后前约 60s 为 9（>6，本机环境额外 3 临时线程）。
- **P2-B 的定位正确性和安全失败行为没有回归**：已证明（本轮真实 daemon 触发与动画回归通过，且零源码改动）。

---

## 十、证据清单与复现

### 10.1 本轮新增证据（`target/p2c_p0_1_evidence/`）

| 路径 | 说明 |
| :--- | :--- |
| `resource_probe.py` | 统一采样器：Handle Count、GDI/USER、Private Bytes、PDH Private WS + QueryWorkingSetEx 交叉校验、Working Set、Thread Count、CPU、模块、句柄类型分布 |
| `probe_stages/probe_summary.json`、`probe_stdout.txt` | 独立 `uia_probe.exe` 分阶段（fresh → COM init → CoCreateInstance → 5 次完整查询 → CoFreeUnusedLibrariesEx）句柄/线程/PWS/模块/COM 创建释放计数 |
| `uia_probe/` | 独立诊断探针 Rust 工程（gitignored，未修改 workspace Cargo 配置/产品源码） |
| `run_uia_probe.py` | 驱动探针并在阶段边界暂停采样的脚本 |
| `lifecycle_harness.py` | A–F 六组最小复现实验驱动（真实 daemon+hook+test-app；60s idle；normal exit） |
| `analyze_runs.py`、`report_numbers.py`、`full_analysis.json`、`report_numbers.txt` | A–F 汇总与派生表 |
| `runs/group_A_full/` | 冷启动无 UIA（pre/idle60/exit、samples.csv、daemon.log、handle_types.json、uia_modules.json、summary.json） |
| `runs/group_B_full/` | 单次 UIA + 60s idle + 正常退出 |
| `runs/group_C_full/` | 10 次独立 HWND UIA 触发 + 60s idle + 退出 |
| `runs/group_D_full/` | UIA + 12 轮 minimize/restore（25 动画）+ 60s idle + 退出 |
| `runs/group_E_full/` | UIA + 60s idle + 正常退出回收检查 |
| `runs/group_F_full/` | 纯动画无 UIA 对照（12 轮）+ 60s idle + 退出 |
| `runs/group_B_long180/` | B 组同条件 180s 空闲扩展复核（末值 H175/T3/PWS1.336/模块加载；见 §5.7） |
| `runs/group_{B,C,D,F}_pilot*` | 预实验（参数校验；正式数据以 `_full` 与 `_long180` 为准） |
| `cargo_test_lumendockd.txt`、`cargo_test_workspace.txt`、`cargo_build_release.txt` | 本轮构建与测试原始输出 |

### 10.2 复现命令

```powershell
# 1) 独立 COM/UIA 分阶段探针
cargo build --release --offline --manifest-path target\p2c_p0_1_evidence\uia_probe\Cargo.toml
python -X utf8 target\p2c_p0_1_evidence\run_uia_probe.py

# 2) A-F 最小复现实验（每组 60s idle；约 7 分钟）
python -X utf8 target\p2c_p0_1_evidence\lifecycle_harness.py `
  --groups A,B,C,D,E,F --idle-s 60 --cycles-d 12 --tag _full

# 3) 180s 空闲平台复核（B 组）
python -X utf8 target\p2c_p0_1_evidence\lifecycle_harness.py `
  --groups B --idle-s 180 --tag _long180

# 4) 汇总
python -X utf8 target\p2c_p0_1_evidence\report_numbers.py
```

### 10.3 既有独立佐证

- `docs/P1_E4_1_UIA_LIFECYCLE_ARCHITECTURE_ADR.md`（§3.2 资源表：Plan A1/A2/B +92 句柄；§6 条件 1；§8 结论）
- `docs/P2_B_TASKBAR_TARGETING_REPORT.md`（AppId 唯一性解析、`target_unresolved` 安全失败、缓存与 rollback）
- `docs/P2_C_CPU_FINAL_PERFORMANCE_AND_ACCEPTANCE_REPORT.md`（P0 缺口记录：UIA 触发后空闲 Handle 184、WS +9.4MiB；Thread/PWS 未测）
- `docs/P0_PERFORMANCE_BUDGET.md`（§3.2 空闲验收、§6.2 长期阈值；本轮未修改）

> 本阶段完成：未修改产品源码、未提交/推送；停止并等待人工审核与 P0 架构决策。

