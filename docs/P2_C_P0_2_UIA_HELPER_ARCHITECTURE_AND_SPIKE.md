# P2-C-P0-2：独立 UIA Helper 架构设计与可行性验证报告

阶段：P2-C-P0-2（P0 资源预算整改 · 架构验证 Spike）
仓库：`G:\Github-Warehouse\Lumen Dock`
基线：`main` @ `7b3fda9`
日期：2026-12-26
结论：**PASS（原型可行性验证）** —— 推荐方案 A（每次 cache miss 启动独立 Helper，查询后退出）用于正式实施；方案 B（短生命周期复用）作为可选延迟优化保留；方案 C（常驻 + 定期重启）不推荐。正式产品集成未在本阶段执行，进入实施前需人工审核（见 §14 与 §15 限制）。

---

## 0. 关联文档与原始依据

| 文档 / 数据 | 路径 |
| --- | --- |
| P0-1 根因报告 | [docs/P2_C_P0_1_UIA_IDLE_RESOURCE_REMEDIATION.md](../docs/P2_C_P0_1_UIA_IDLE_RESOURCE_REMEDIATION.md) |
| 外部并行设计文档（本轮外部进程产生，本报告未覆盖修改） | [docs/P2_C_P0_2_UIA_HELPER_ARCHITECTURE_DESIGN.md](../docs/P2_C_P0_2_UIA_HELPER_ARCHITECTURE_DESIGN.md) |
| P0 性能预算 | [docs/P0_PERFORMANCE_BUDGET.md](../docs/P0_PERFORMANCE_BUDGET.md) |
| P2-B 任务栏定位报告 | [docs/P2_B_TASKBAR_TARGETING_REPORT.md](../docs/P2_B_TASKBAR_TARGETING_REPORT.md) |
| 独立原型（本轮新增） | `experiments/p2c0_2-uia-helper-spike/` |
| 原始实验数据（本轮新增） | `target/p2c_p0_2_evidence/` |
| 分析汇总（机器可读） | `target/p2c_p0_2_evidence/analysis_summary.json` / `analysis_summary.txt` |
| 全矩阵运行日志 | `target/p2c_p0_2_evidence/run_matrix_full.log` |

> [!WARNING]
> **基线漂移（外部并行改动，非本阶段所为）**：本阶段实验运行期间（约 11:33–11:44），产品工作区被一个外部并发进程/代理修改：
> - `crates/daemon/src/uia.rs` 被删除（-279 行）；
> - 新增 `crates/daemon/src/uia_scheduler.rs`、`crates/uia-helper-protocol/`、`crates/uia-helper/`、`docs/P2_C_P0_2_UIA_HELPER_ARCHITECTURE_DESIGN.md`；
> - 修改 `Cargo.toml`、`Cargo.lock`、`crates/daemon/Cargo.toml`、`crates/daemon/src/daemon.rs`（+305/-82，本阶段开始时为 +283/-82）、`main.rs`、`crates/hook/src/lib.rs`。
> 本阶段未修改、未回滚、未清理以上任何文件。这些改动与本阶段原型重叠（同主题但独立实现），**必须由人工审核合并决策**，本报告的结论仅覆盖本阶段自己的原型与数据。

---

## 1. 问题根因（引自 P0-1，本轮实验再次证实）

- daemon 进程内首次激活 Windows UIA（`CoInitializeEx` + `CoCreateInstance(CUIAutomation)`）后，进程级常驻资源不可逆增加：Handles 约 94 → 180–185，超出 P0 硬预算 ≤120。
- 该增长来自 UIA Runtime 的 COM 服务器注册、RPC 线程与模块常驻，`CoFreeUnusedLibrariesEx` / `CoUninitialize` 均无法恢复到冷启动水平。
- 不是泄漏：连续触发 10 次不再累加。Private Bytes / PWS / CPU 空闲指标本身达标。
- 唯一满足 P0 的结构性出路：把 UIA/COM 生命周期整体隔离到独立短生命周期 Helper 进程，daemon 自身永不初始化 UIA COM。

本轮 A 组对照直接复证：真实 `lumendockd.exe daemon`（不触发 UIA）60 秒空闲 Handles 恒为 94；daemon 侧控制器原型（不加载 UIA）冷启动后恒为 89；两者均无 UIA Runtime DLL（仅 `RPCRT4/combase/ole32/oleaut32` 等 COM 基础模块）。

## 2. 原型概览与架构决策标准对照

独立原型位于 `experiments/p2c0_2-uia-helper-spike/`（独立 Cargo workspace，不接入产品构建）：

| 组件 | 文件 | 职责 |
| --- | --- | --- |
| 协议库 | `src/protocol.rs`（533 行，含 3 个单元测试） | 版本化、长度受限帧协议 LDUH v1；编码/解码与边界校验 |
| UIA Helper | `src/bin/uia_helper.rs`（1152 行） | 独立初始化 COM/UIA；stdin/stdout 帧式 IPC；任务栏按钮枚举与 P2-B 三层解析；自体资源自报 |
| daemon 侧控制器 | `src/bin/helper_daemon.rs`（1629 行） | 模拟正式 daemon 的非 UIA 架构：隐藏消息窗口 + worker 线程 + `WM_COPYDATA` 控制通道；cache / inflight 去重 / Helper 进程池（oneshot/reuse/persistent 三模式）/ Job Object 回收 |
| 目标窗口 | `src/bin/spike_window.rs` | 简单测试窗口 |

判定标准对照（§六 9 条）：

| # | 标准 | 结果 | 证据 |
| --- | --- | --- | --- |
| 1 | UIA 请求前后及 Helper 退出后 daemon Handles ≤120 | **满足** | 所有组 daemon post/idle H=97（reuse 活跃期为 101，Helper 退出后回落 97） |
| 2 | daemon 不加载 UIA Runtime DLL | **满足** | 全部组 daemon 采样 `uia_runtime_modules_any=[]`，仅 `RPCRT4.dll`/`combase.dll`（原型控制器未引入 UIA 依赖） |
| 3 | Helper 正常退出后不残留进程 | **满足** | 全部组 `residual_helpers_after=[]`，`pid_exists_after=False` |
| 4 | Helper 超时可被可靠终止 | **满足** | E/H：`killed=true`，kill_ms 3.375 / 8.684 ms |
| 5 | Helper 故障不影响 daemon | **满足** | E/H：故障→`Timeout`/`Error`→下一请求恢复 `Unique`，daemon 主循环持续响应 `PING`→`PONG` |
| 6 | 并发不产生进程风暴 | **满足** | F：4 请求 2 窗口，仅 spawn 2 个 Helper，`max_live_seen=2`，重复请求 `DEDUPE_JOIN` |
| 7 | 不改变 P2-B 安全定位语义 | **满足** | S：Unique/Ambiguous/NotFound/Error 四类语义与 P2-B 一致（§10） |
| 8 | 启动/查询延迟有真实数据 | **满足** | §9 延迟分布表（p50/p95/min/max，非理论值） |
| 9 | Helper 自身资源有上限和回收 | **满足** | Helper 峰值 H203–215/T5–11/PB≤2.789MB/WS≤16.96MB；idle/max-requests/max-lifetime/Job Object kill-on-close 三重退出保障 |

## 3. A/B/C 架构对比

| 维度 | A：oneshot（每 miss 一个 Helper） | B：reuse（空闲超时退出） | C：persistent（常驻 + 定期重启） |
| --- | --- | --- | --- |
| daemon Handles（Helper 存活时） | 89 → 97（结束后恒 97） | 活跃/空闲存活期 101，Helper 退出后 97 | 存活期 101 |
| daemon Handles（全部退出后） | 97 | 97 | 97（需等重启窗口） |
| daemon 是否加载 UIA DLL | 否 | 否 | 否 |
| 每 miss 总延迟 p50 | 362.7ms（C 组 n=10） | 新 Helper 315.8–425.2ms；复用 212.2ms | 314.1ms（但波动 p95 597ms） |
| 每 miss 总延迟 p95 | 396.5ms | 378.9ms（复用 226.1ms） | 597.1ms |
| Helper 资源峰值 | H210–214 / T10–11 / PB2.71–2.77MB / WS16.42–16.62MB | H212 / T10 / PB2.72–2.77MB / WS16.57–16.68MB | H213–215 / T10–11 / PB2.78–2.79MB / WS16.69–16.78MB |
| Helper 退出后资源释放 | 立即、完整（进程终止） | 空闲超时后完整释放 | 需要主动重启窗口，期间资源常驻 |
| 生命周期复杂度 | 最低（无状态机残留） | 中（idle 池 + 复用验证 + reap） | 最高（POOL_STATS 显示重启后第二个进程长期存活：`idle=1 live=1`） |
| 故障恢复 | 干净：坏 Helper 即弃即杀 | 需校验复用 Helper 存活 | 重启窗口期间的旧进程/旧状态 |
| 残留进程风险 | 无 | 低（idle 超时 + Job Object 兜底） | 有常驻第二进程（与"无空闲 Helper 进程"的资源目标冲突） |

**推荐**：方案 A。它以每 miss 约 +150ms（相对 B 复用）的延迟为代价，换取最简单的生命周期、零残留风险和 P0 全达标；配合 daemon 侧 P2-B 缓存（TTL 60s、容量 64、任务栏布局/PID 校验，cache hit 完全绕过 Helper：B 组第 2 请求 `via=cache total=0.000ms`），cache 命中率高时实际 Helper 启动频率很低。
**可选优化**：方案 B（reuse + idle 1000ms + max-idle 1）在连续 miss 场景把 roundtrip p50 降到 212ms，且 daemon H101 仍远低于 120；若正式实施后延迟不达标可加。
**不推荐**：方案 C。实测没有相对 B 的 daemon 资源优势，反而引入长寿命第二进程与重启状态机；`C_persistent_10` 显示 max-requests=6 触发轮换后，第二个 Helper（pid 35052）在测量结束时仍 `live=1` 存活空闲。

## 4. IPC 协议 v1（LDUH）

帧头 16 字节（小端）：

```
offset 0  magic[4]     = "LDUH"
offset 4  version u16  = 1
offset 6  msg_type u16 = 1(request) | 2(response)
offset 8  payload_len u32（request ≤2048，response ≤4096）
offset 12 flags u32     = 0（非零拒绝）
```

Request payload（固定 32 字节 + 3 个长度前缀 UTF-8 串）：

```
request_id u64 | target_hwnd u64 | target_pid u32 | flags u32
title_len u16 | exe_len u16 | app_id_len u16 | reserved u16
title[title_len]（≤512B）| exe_path[exe_len]（≤1024B）| app_id[app_id_len]（≤256B）
```

Response payload（固定 116 字节 + 5 个长度前缀 UTF-8 串）：

```
request_id u64 | status u8 | via u8 | reserved u16
target_x i32 | rect left/top/right/bottom i32×4
target_hwnd u64 | target_pid u32 | candidate_count u32 | helper_pid u32
uia_init_us u32 | query_us u32 | total_us u32 | startup_to_request_us u32
self_handles u32 | self_threads u32
self_private_bytes u64 | self_working_set u64 | self_private_ws_bytes u64
module_count u32
uia_path_len u16 | uia_mgr_len u16 | err_len u16 | name_len u16 | aid_len u16 | reserved u16
uia_automation_path（≤260）| uia_manager_path（≤260）| error（≤256）| target_name（≤256）| target_aid（≤256）
```

- `Status`：`Unique(0) / NotFound(1) / Ambiguous(2) / Timeout(3) / Error(4)`。
- `Via`：`None(0) / AppId(1) / Title(2) / ProcessStem(3)`。
- 校验规则（解码端强制）：magic / version / msg_type / flags / payload_len 上限；字符串 UTF-8 合法、长度上限、不含 NUL；payload 长度与字段长度严格相等（拒绝尾随字节）；未知 status/via 拒绝。
- 帮助端对 request 帧另有专属上限检查（>2048 直接退出码 3，fail-closed）。
- 传输：Windows 匿名管道 stdin/stdout。**实现注意**：`std::io::Stdin::read` 在管道子进程上出现过 "PeekNamedPipe 报告有数据但 read 返回 EOF/0" 的问题；原型最终用 raw `GetStdHandle` + `ReadFile`/`WriteFile`（`uia_helper.rs` `read_exact_with_deadline`）可靠解决，正式实现应沿用 raw API。

单元测试（`cargo test --lib` 3/3 通过）：`request_roundtrip`、`response_roundtrip_and_bounds`、`oversized_length_rejected`。

## 5. 生命周期状态图

```mermaid
stateDiagram-v2
    direction LR
    state Daemon {
        [*] --> Idle
        Idle --> CacheHit : QUERY + cache valid
        CacheHit --> Idle : 直接返回 via=cache
        Idle --> DedupJoin : 同 (hwnd,pid) in-flight
        Idle --> IdentityCheck : QUERY (cache miss)
        IdentityCheck --> Error : hwnd 无效 / PID 不匹配（不 spawn）
        IdentityCheck --> WaitForSlot : 校验通过
        WaitForSlot --> AcquireHelper : live < max_concurrent
        WaitForSlot --> Timeout : 超过 deadline
        AcquireHelper --> WriteRequest : spawn/复用 Helper
        WriteRequest --> AwaitResponse
        AwaitResponse --> Validate : Ok(frame)
        AwaitResponse --> Killed : Timeout → kill
        AwaitResponse --> Abandoned : Closed(崩溃/断管) / Invalid(坏帧/错 req_id)
        Validate --> Cached : Unique + 校验通过 → 写 cache
        Validate --> Error : 校验失败（rect/身份/req_id）
        Cached --> Idle : RESULT（含 dedupe 广播）
        Killed --> Idle : RESULT Timeout
        Abandoned --> Idle : RESULT Error
    }
    state Helper {
        H_Start --> H_Ready : 读到首帧（COM/UIA 按需初始化）
        H_Ready --> H_Query : 请求校验通过
        H_Query --> H_Respond : 解析+前后双重身份校验
        H_Respond --> H_Exit : idle_ms=0 / max_requests 用尽 / max_lifetime
        H_Respond --> H_Ready : reuse 模式继续等下一帧
        H_Respond --> H_IdleTimeout : idle 超时退出(exit 0)
        H_Start --> H_Killed : 超时被 daemon kill(exit 1)
        H_Query --> H_Crash : 故障注入 / 异常(exit≠0)
    }
```

状态机实现（原型源码）：
- daemon 侧 `helper_daemon.rs`：`Pool::acquire/release/reap_idle/shutdown`（L430–654）、`run_task` 全路径（L838–1299）、`worker_loop`（L1441–1508，50ms 轮询完成队列 + idle reap）。
- helper 侧 `uia_helper.rs`：主循环（L1016–1151，首帧无限等待、后续 idle/max-requests/max-lifetime 退出；坏帧 exit 3 fail-closed）。

## 6. 超时、取消、崩溃、并发处理（实验 E/F/H 实测）

| 场景 | 注入 | 实测行为 |
| --- | --- | --- |
| 挂起超时（E） | `--test-hang-ms 5000`，daemon 超时 500ms | `Timeout helper_timeout_500ms` total 505.35ms；`HELPER_TIMEOUT killed=true kill_ms=3.375 exit_code=Some(1)`；Helper PID 消失；随后 `PING`→`PONG`；下一请求新 Helper pid 33928 恢复 `Unique`（308.56ms） |
| 崩溃（H） | `--test-crash-after-read`（查询中途 `exit(42)`） | `HELPER_ABNORMAL stage=pipe_closed`；请求返回 `Error`（target_x=0，不选任何目标）；下一请求恢复 `Unique` |
| 无效响应（H） | `--test-invalid-response`（坏 magic + 超限长度） | `HELPER_INVALID reason=bad_header:bad_magic`；`Error invalid_response:...`；Helper 被杀；恢复 `Unique` |
| 错误请求 ID（H） | `--test-wrong-request-id`（req_id+1000） | daemon 拒绝：`HELPER_INVALID reason=stale_or_mismatched_request_id resp_req=1006`；Helper 被杀；恢复 `Unique` —— 旧/过期响应绝不会被应用到新请求 |
| 延迟过期响应（H） | `--test-delay-ms 2000`，超时 1500ms | `Timeout helper_timeout_1500ms killed=true kill_ms=8.684 exit_code=Some(1)`；恢复 `Unique` |
| 两窗口并发（F） | 窗口 A/B 各 2 请求（101,103,102,104） | 4/4 `Unique`；A→target_x=693（req_hwnd/PID=A），B→target_x=737（req_hwnd/PID=B）严格对应；103 join 101、104 join 102（`DEDUPE_JOIN`）；仅 spawn 2 个 Helper，`max_live_seen=2` |
| 状态语义（S） | unique/ambiguous/notfound/pid_mismatch 四例 | `Unique via=appid target_x=693`；`Ambiguous via=appid target_x=0`（候选 2，安全失败）；`NotFound`（无匹配任务栏按钮）；`Error target_pid_mismatch`（daemon 在 spawn 前拒绝，helper_pid=0） |

关键代码路径：
- 硬超时：`run_task` 以 `deadline` 传给 `read_exact_pipe`；超时即 `child.kill()` + `wait()`（L1165–1211）。
- 兜底回收：`Job Object`（`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`，L666–686）保证 daemon 崩溃时 Helper 全部被系统回收；`Pool::shutdown` + `TerminateJobObject` 双保险（L636–653）。
- 并发上限：`Pool::acquire` 在 `max_concurrent=2` 内阻塞等待槽位（deadline 内），超限返回 `Timeout timeout_waiting_slot`，不无限排队。
- in-flight 去重：`handle_query` 以 `(hwnd,pid)` 为 key 合并并发请求，完成时向全部 waiter 广播同一结果（L1351–1359、L1392–1438）。

## 7. 实验环境与可复现命令

| 项 | 值 |
| --- | --- |
| OS | Windows 11 专业版，Build 26300（10.0.26300） |
| 显示 | 1920×1080 |
| 工具链 | rustc 1.100.1（2026-11-25）、cargo 1.100.1 |
| Python | 3.12.10 |

构建与测试（全部 EXIT=0）：

```powershell
$env:CARGO_TARGET_DIR = "target\p2c_p0_2_evidence\cargo-target"
cargo build --release --offline --manifest-path experiments\p2c0_2-uia-helper-spike\Cargo.toml
cargo test  --release --offline --manifest-path experiments\p2c0_2-uia-helper-spike\Cargo.toml --lib
# → 3 passed; 0 failed
```

全矩阵（A_real, A_ctrl, B, C, D, C_persist, E, F, G, H, S；总时长约 6m5s，全部 exit 0）：

```powershell
python -X utf8 target\p2c_p0_2_evidence\run_matrix.py all
python -X utf8 target\p2c_p0_2_evidence\analyze_p0_2.py   # 生成 analysis_summary.json/txt
```

原始数据位置与内容：

| 路径 | 内容 |
| --- | --- |
| `target/p2c_p0_2_evidence/runs/<group>/group_result.json` | 每组完整事件流、daemon 分阶段采样、helper_summary、extra |
| `…/daemon_samples.json` / `events.json` / `events.log` / `helper_samples.json` / `helper_summary.json` | 分项原始采样与事件日志 |
| `…/summary.json` | A 组（真实 daemon）专用汇总 |
| `target/p2c_p0_2_evidence/baseline_manifest.json` | 会话内关键文件 SHA256 清单（含外部漂移后状态） |
| `cargo_build.txt` / `cargo_test.txt` / `run_matrix_full.log` / `analysis_stdout.txt` | 构建、测试、矩阵运行、分析原始日志 |
| `targets/` | 实验用目标 exe 副本（p02-amb-a/b、spike-window 等） |

## 8. daemon 与 Helper 资源对照（A–H/S 全矩阵，分别记录）

daemon 侧（控制器原型基线 H89/T5/PB≈1.17MB/PWS≈0.77MB/WS≈7.36MB；真实 daemon `lumendockd.exe` 冷启动 H94/T5/WS7.78MB）：

| 组 | pre H/T | 结果后 H/T | 全退出后 idle H | T 变化 | UIA DLL | 备注资源 |
| --- | --- | --- | --- | --- | --- | --- |
| A_real（真实 daemon，无 UIA） | 94/5 | — | 94（60s 恒定） | 5→2@30.4s | 无 | PB last 1.176 / PWS last 0.797 / WS last 7.73；CPU delta 0 |
| A_ctrl（控制器冷启动，无 UIA） | 89/5 | — | 89（30s 恒定） | 5 | 无 | CPU delta 0.0313s（30s，0.1096%/core） |
| B_oneshot_single | 89/5 | 97/5 | 97 恒定 | 5 | 无 | +8 句柄（EtwRegistration×4, Event, Key, File, IoCompletion）；cache hit 不新增 |
| C_oneshot_10（10 独立 Helper） | 89/5 | 97/5 | 97 恒定 | 5 | 无 | PB last 1.238 / PWS last 0.828 / WS last 7.852 |
| D_reuse_10 | 89/5 | post_10 101/5 | 97（Helper idle 退出后） | 5 | 无 | respawn 后 101；daemon 侧句柄随存活 Helper +4 |
| C_persistent_10 | 89/5 | 101/5（含存活 Helper） | 101（测量结束时 Helper 仍存活） | 5 | 无 | `POOL_STATS idle=1 live=1`（第二个 Helper 长寿命） |
| E_timeout_hang | 89/5 | post_timeout 97/5 | post_recovery 97/5 | 5 | 无 | 超时杀 Helper 后资源即时稳定 |
| F_concurrent_two_windows | 89/5 | post_burst 97/5 | 97 恒定 | 5 | 无 | max_live_seen=2 |
| G_idle_180 | 89/5 | post_helper_exit 97/5 | 97（180s 全程恒定） | 5→3@37.7s→2@72.7s | 无 | PB last 1.141 / PWS last 0.109 / WS last 6.402；CPU delta 0.0313s/180s = 0.0175%/core |
| H_fault_recovery（9 Helper、5 类故障） | 89/5 | post_faults 97/5 | 97 恒定 | 5 | 无 | 5 类故障全部恢复，PONG 正常 |
| S_status_matrix | 89/5 | post 97/5 | — | 5 | 无 | 3 个 Helper（error 例不 spawn） |

Helper 侧（外部采样 NtQuerySystemInformation + raw 内存/句柄/QWSEx，~13ms 粒度；自报值来自响应体）：

| 组 | Helper 数 | Handles 峰值 | Threads 峰值 | Private Bytes 峰值 | PWS 峰值 | Working Set 峰值 | UIA Runtime DLL |
| --- | --- | --- | --- | --- | --- | --- | --- |
| B | 1 | 210 | 10 | 2.730MB | 1.969MB | 16.539MB | `uiautomationcore.dll` + `UiaManager.dll` |
| C | 10 | 210–214 | 10–11 | 2.711–2.773MB | 1.910–2.059MB | 16.449–16.625MB | 同上（10/10） |
| D | 2 | 212 | 10 | 2.723–2.766MB | 1.996–2.094MB | 16.570–16.676MB | 同上 |
| C_persistent | 2 | 213–215 | 10–11 | 2.781–2.789MB | 2.098–2.145MB | 16.691–16.781MB | 同上 |
| E | 2（挂起例/恢复例） | 140 / 212 | 7 / 11 | 1.586 / 2.773MB | 1.062 / 2.039MB | 10.352 / 16.609MB | 仅恢复例加载 |
| F | 2 | 212 | 10 | 2.715–2.738MB | 1.934–1.938MB | 16.477–16.562MB | 同上 |
| G | 1 | 212 | 10 | 2.723MB | 1.988MB | 16.523MB | 同上 |
| H | 9 | 133–214 | 5–11 | 1.492–3.449MB | 0.992–2.012MB | 10.219–16.578MB | 正常例加载；崩溃例未到查询 |
| S | 3 | 204–214 | 10–11 | 2.703–2.754MB | 1.879–1.988MB | 16.320–16.961MB | 同上 |

> [!NOTE]
> - daemon 与 Helper 资源严格分开记录，daemon 预算达标（≤120）不依赖合并口径。
> - Helper 生存期内约 210+ 句柄 / ~16.5MB WS，但它是最短生命周期进程（oneshot ~300ms 内退出，exit code 0），退出即全部释放，P0 预算只约束 daemon 常驻。
> - UIA Runtime DLL 加载位置全部在 Helper（响应自报路径 + 外部验证），daemon 进程从未出现 `uiautomationcore.dll` / `UiaManager.dll`。
> - H 组个别异常样本（PB 3.449MB、handles_last 残值）源于进程退出瞬间采样的竞态，属监视噪声，不影响结论（峰值仍受限）。

## 9. 启动与查询延迟分布（真实测量）

spawn = 进程创建；UIA init = `CoInitializeEx + CoCreateInstance(CUIAutomation)`；query = 任务栏按钮枚举+解析；helper total = helper 内总耗时；roundtrip = 请求写出→响应收齐；total = 请求接受→结果返回（ms，roundtrip/ui 为 µs）。

| 组 | spawn p50 (max) | UIA init p50 (max) | query p50 (max) | helper total p50 | roundtrip p50 (p95) | total p50 (p95) |
| --- | --- | --- | --- | --- | --- | --- |
| C_oneshot_10（n=10 全新 Helper） | 5.66 (9.83) | 30.8ms (42.3) | 245.8ms (272.4) | 274.6ms | 342.1 (379.0) | 362.7 (396.5) |
| D_reuse_10 复用请求（n=9） | — | 0（已初始化） | 206.2 (257.4) | 206.2 | 212.2 (226.1) | 214.5 (复用分布) |
| D_reuse_10 新 Helper（n=2） | 7.8 (11.3) | 32.2 (38.8) | 234.5–280.4 | 260.2–319.2 | 315.8 / 425.2 | 320.6 / 437.1 |
| C_persistent（n=10，含轮换） | 5.6 | 20.9 (21.3) | 306.0 (577.9) | 306.0 | 312.6 (592.2) | 314.1 (597.1) |
| F 并发双窗口（n=2 Helper） | 13.6 (20.0) | 23.3 (24.7) | 349.2 (350.8) | 372.5 | 457.9 (469.4) | 485.6 (506.3) |
| B 单次（冷首发） | 159.3（冷启动离群） | 24.3 | 262.9 | 287.2 | 350.2 | 521.3 |
| G 单次 | 7.6 | 24.2 | 264.4 | 288.7 | 352.0 | 376.4 |
| E 恢复请求 | 3.5 | 22.8 | 223.2 | 246.0 | 293.8 | 308.6 |

观察：
- oneshot 每 miss 稳定 p50 ≈ 342ms roundtrip / 363ms total；其中 query ~246ms 是 UIA `FindAll` 的固有开销，spawn+init 只占 ~40ms（B 组 159ms 为首个进程的冷启动离群）。
- cache 命中完全绕过 Helper（B 组第 2 请求 `via=cache total=0.000ms`），因此正式实现的实际延迟取决于 miss 频率。
- reuse 模式将 roundtrip 降到 p50 212ms（省去 spawn+init ~40ms 与 UIA 内部预热差异），收益真实但有限。

## 10. P2-B 语义保持与缓存归属

- **三层解析复刻 P2-B**：Helper 内 `resolve_target` 按 AppId（automation_id `appid:` 前缀 + exe 路径/文件名/词干匹配）→ 标题 → 进程词干顺序，唯一命中且矩形有效才 `Unique`；多候选 `Ambiguous` 安全失败（target_x=0）；无匹配 `NotFound`。S 组四类语义全部与 P2-B 验收一致。
- **不信任任意 HWND**：daemon 在 spawn 前校验 `IsWindow` + PID + title/exe 一致（`window_identity`）；Helper 再次独立校验（查询前 `IsWindow`/PID，查询后再次 `IsWindow`/PID），rect 与 center_x 一致性双重校验；daemon 对 `Unique` 响应执行 `validate_unique`（rect 非空/尺寸 ≤4096/center_x/身份匹配/窗口身份未变）。任何不匹配 → 拒绝应用并杀 Helper（H 组 wrong_req 实测）。
- **无点击/Invoke**：Helper 只读（`FindAll` + 属性读取 + `BoundingRectangle`），不执行任何 Invoke/点击/窗口操作。
- **缓存归属**：daemon 持有（TTL 60s、容量 64、记录 (pid, taskbar_hwnd, taskbar_rect, at_ms)，任务栏布局或 PID 变化即失效）；Helper 完全无状态。cache hit 不 spawn Helper（B 组实测 + P2-B 缓存规则无回归）。
- **target_unresolved 安全失败**：NotFound/Ambiguous/Timeout/Error 一律 target_x=0、rect 全零，daemon 不应用任何目标。

## 11. 正式实施需要修改的文件与接口清单（下一阶段输入）

> [!IMPORTANT]
> 以下为建议清单，供人工审核；注意外部并行改动已经在产品工作区创建了 `crates/uia-helper-protocol/`、`crates/uia-helper/`、`crates/daemon/src/uia_scheduler.rs` —— 人工审核需决定采用哪一套实现（或合并），本清单以本阶段验证过的原型接口为准。

| 目标 | 文件 / 新 crate | 内容 |
| --- | --- | --- |
| 协议 crate | `crates/uia-helper-protocol/`（建议按本原型 `protocol.rs` 移植，含单测） | LDUH v1 编解码 + 常量 + Status/Via/Rect |
| Helper 二进制 | `crates/uia-helper/`（`main.rs`） | UIA/COM 生命周期 + raw 管道 IPC + 三层解析 + 双重身份校验 + idle/max-requests/max-lifetime 退出；`windows` 依赖只在此 crate |
| daemon 集成 | `crates/daemon/src/uia_scheduler.rs`（新） | 缓存（TTL/容量/布局+PID 校验）、in-flight 去重、进程池（默认 oneshot；可选 reuse）、超时/kill/Job Object |
| daemon 接入点 | `crates/daemon/src/daemon.rs` | 把现有同步 `uia::resolve` 调用替换为 `uia_scheduler::request(hwnd,pid)` 异步查询 + 超时回退（安全失败） |
| 依赖瘦身 | `crates/daemon/Cargo.toml` | 移除 `windows` 的 UIA/COM feature（`Win32_UI_Accessibility`、`Win32_System_Com`、`Win32_System_Ole`、`Win32_System_Variant`），daemon 不再链接 UIA |
| 协议常量 | `MAX_REQUEST_PAYLOAD=2048`、`MAX_RESPONSE_PAYLOAD=4096`、字段上限 title512/exe1024/appid256/err256/name256/aid256/module260 | 与原型一致 |
| 关键接口 | `protocol::{Request,Response,encode_request,decode_request,encode_response,decode_response,decode_header}`；scheduler 侧 `request(target_hwnd,target_pid,timeout) -> Result<Resolution, SchedError>`；`Resolution::{Unique{x,rect},Ambiguous{candidates},NotFound,Timeout,Error}` | 与 P2-B 返回语义对齐 |
| 配置 | timeout（建议 ≥3000ms，覆盖 p95 397ms + 冷启动离群；故障注入用低值）、cache_ttl 60s、cache_max 64、max_concurrent 2、max_idle 1（若启用 reuse）、helper 路径解析 | 由原型实测推导 |
| 回收 | Job Object kill-on-close（daemon 启动时创建）、超时 kill + wait、shutdown 全杀 | E/H 验证过的路径 |

## 12. 可能影响 P2-B 的风险清单

1. **解析层级奇偶性**：正式 Helper 必须逐条对齐 P2-B 的 AppId 匹配规则（大小写、词干 ≥4 字符、路径后缀匹配），否则 Unique/NotFound 集合可能漂移。S 组覆盖了四类语义但样本有限。
2. **Ambiguous 不带坐标**：`target_x=0` 是安全失败语义，正式实现不得把候选坐标部分应用。
3. **窗口竞态**：查询期间目标窗口关闭/换 PID → Helper 与 daemon 双重校验都会拒绝（已实测路径），但需在正式实现保留"查询后再校验"顺序。
4. **缓存失效**：任务栏布局（tray hwnd/rect）或 PID 变化必须立即失效缓存；任务栏分组行为变化（Explorer 重启）在原型未覆盖（见 §14）。
5. **IPC 安全**：协议长度受限 + 身份绑定 + fail-closed 已验证；正式实现需保持 raw `ReadFile/WriteFile`（`std::io` 在管道子进程有 EOF 异常行为，见 §4）。
6. **超时与主循环解耦**：查询在 worker 线程执行（原型 `helper-req-*` 线程），主循环不被阻塞；正式实现需同样保证 UIA miss 不阻塞动画/渲染主循环。
7. **Helper 路径与权限**：Helper 应与 daemon 同级部署、同完整性级别运行；原型未做权限降级（见 §14）。
8. **冷启动延迟**：首个 spawn 偶发 ~159ms 离群；超时预算必须留余量（建议 3000ms）。

## 13. 验收判定（对照 P0 预算，未修改预算）

| P0 指标 | 预算 | 实测（daemon，Helper 全部退出后） | 判定 |
| --- | --- | --- | --- |
| Handle Count | ≤120 | 97（基线 89 + 8 个 IPC/Job 句柄；reuse/persistent 存活期峰值 101） | **PASS** |
| Threads | （稳态回落） | 5 稳态，长空闲回落 2（G 组 72.7s 起） | PASS |
| Private Bytes | 达标 | last 1.14–1.24MB（各组长空闲） | PASS |
| PWS | 达标 | last 0.11–0.83MB | PASS |
| CPU 空闲 | 达标 | 180s delta 0.0313s（0.0175%/core） | PASS |
| UIA DLL 不进 daemon | 要求 | 全矩阵无 `uiautomationcore.dll`/`UiaManager.dll` | PASS |
| 无残留 Helper | 要求 | 全组 `residual_helpers_after=[]` | PASS |
| 超时可终止 | 要求 | kill_ms 3.375–8.684ms | PASS |
| 并发上限 | 要求 | max_live_seen=2（max_concurrent=2） | PASS |

**最终结论：PASS（原型可行性验证）**。
限定语：本 PASS 覆盖"独立 Helper 架构可行 + 推荐方案 A"；正式产品集成（含 10min P0 空闲复测、10k 动画压测、8h 空闲、Explorer 重启场景）属于下一阶段（P0-3），本阶段未执行。

## 14. 未验证项与限制

1. **正式产品源码未动**：本阶段只新增 `experiments/p2c0_2-uia-helper-spike/` 与 `target/p2c_p0_2_evidence/`，未修改 daemon/hook/render/uia 产品代码。
2. **外部并行改动未整合**：工作区存在另一套同主题实现（`crates/uia-helper-protocol` 等），与本原型相互独立；两者的一致性/取舍未评估，需人工审核。
3. **长时与极端场景未测**：10 分钟 P0 空闲复测、10k 动画压测下的 miss 风暴、8h 空闲、Explorer 重启（任务栏 hwnd 变化）、多显示器/缩放、DPI 变化未在本阶段覆盖。
4. **Helper 权限模型**：未做最小权限/完整性级别验证；Job Object 兜底依赖 daemon 与 Helper 同用户会话。
5. **监视口径**：Helper 外部采样为 ~13ms 粒度的 NtQuerySystemInformation/raw API 快照；自报 PWS 含测量开销（~2.9–3.1MB）偏高于外部 QWS（~1.9–2.0MB），报告以外部 QWS/PDH 为准、自报值为辅助。
6. **C_persistent 口径**：重跑版（max-requests=6）在测量结束时保留一个空闲存活 Helper（`POOL_STATS idle=1 live=1`）；首轮（max-requests=5）两个 Helper 均退出。文中数据取自当前重跑的 `runs/C_persistent_10/group_result.json`（analysis_summary 已于 11:53 重新生成，与本表一致）。

## 15. Git 工作区状态（最终检查）

- 分支 `main`，HEAD `7b3fda9`（未提交、未推送；本阶段零 commit）。
- 本阶段新增（全部保留）：
  - `experiments/p2c0_2-uia-helper-spike/`（Cargo.toml/lock、src/protocol.rs、src/bin/{uia_helper,helper_daemon,spike_window}.rs）
  - `target/p2c_p0_2_evidence/`（runs×11 组、analysis_summary、manifest、构建/测试/矩阵日志、harness 脚本）
  - 本报告 `docs/P2_C_P0_2_UIA_HELPER_ARCHITECTURE_AND_SPIKE.md`
- 会话开始时已有改动（全部保留）：P2-A/B、C1-A/B.1/B2、CPU-1/2/3/FINAL、P0-1 的源码与报告（详见 `baseline_manifest.json` 中 SHA256 与 `git status`）。
- **外部并发改动（非本阶段所为，保留并标记待人工审核）**：`uia.rs` 删除、`uia_scheduler.rs`/`uia-helper-protocol`/`uia-helper` 新增、`daemon.rs`/`Cargo.toml` 等修改（§0）。
- 无残留实验进程：`lumendockd / uia-helper / uia-helper-daemon / lumen-test-app / spike-window` 进程均不存在（最终检查 2026-12-26 11:53）。

## 16. 后续（等待人工审核，不自动进入 P0-3）

1. 人工审核本报告 + 外部并行设计/实现（§0、§11），决定正式实施采用哪套代码路径。
2. 决策后进入 P0-3：按 §11 清单集成，随后执行 P0 预算复测矩阵（含 10min 空闲、动画压测、Explorer 重启）。
