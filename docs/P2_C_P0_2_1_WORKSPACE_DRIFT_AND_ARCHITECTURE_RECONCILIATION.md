# P2-C-P0-2.1：UIA Helper 外部工作区漂移取证与架构合并审查

阶段：P2-C-P0-2.1（取证 / 审查 / 计划，不修改产品源码）
仓库：`G:\Github-Warehouse\Lumen Dock`
基线：`main` @ `7b3fda9`（= `origin/main`，0 ahead / 0 behind；未 commit、未 push）
日期：2026-12-26
最终结论：**CONDITIONAL READY**

> [!IMPORTANT]
> 本阶段只新增本报告与 `target/p2c_p0_2_1_evidence/` 证据目录；未修改、未恢复、未删除任何产品源码，未运行 P0-1 A–F 资源实验或历史 P2-A/B、CPU-1/2/3 全量测试，未 commit/push。
> 结论为 CONDITIONAL READY 的原因与放行条件见 §10、§11：外部实现可作为唯一 P0-3 实施骨架，但必须先经人工确认单一基线，并在 P0-3 批次 A/B 修复本报告列出的 P0/P1 问题后才能通过集成门禁。

---

## 0. 执行摘要

1. **外部漂移确实存在且不是本阶段 P0-2 原型所为**：工作区在 11:24–11:54 期间出现一套与 P0-2 原型**协议不兼容**的独立实现（固定 44/96 字节协议 + one-shot helper + 单并发 supervisor + daemon 接入），并删除了 `crates/daemon/src/uia.rs`。外部设计文档 `docs/P2_C_P0_2_UIA_HELPER_ARCHITECTURE_DESIGN.md` 写于 11:24，但其自身声明“设计阶段，不写实现代码；审核前不得进入实现阶段”，代码与构建产物在其后出现。
2. **来源无法确认具体执行者**：代码结构与外部设计文档高度一致，**高度可能**来自另一个并行执行体按该设计文档实现；但无外部任务记录、无 commit、无实现阶段报告，无法确认具体 Agent/进程身份或授权流程。
3. **外部实现可复用性较高**：结构完整（独立 `uia-helper-protocol` / `uia-helper` crate、`uia_scheduler.rs`、daemon 非阻塞接入、daemon 移除 `windows`/UIA/COM 依赖），P2-B 唯一性解析与缓存逻辑基本保留，且外部遗留日志显示 `cargo test --workspace` 通过（33 passed / 2 ignored）、release 构建通过，以及真实桌面验收（daemon Handles 90→101→103–106、无 UIA DLL、helper 峰值 H183/T9、故障回收与并发去重）通过。
4. **但外部实现不能原样作为正式基线**：它采用与 P0-2 原型/报告不同的协议与安全边界，存在 **P0/P1 缺口**（目标 PID/窗口身份绑定缺失、缓存无 PID 失效、Unique 响应没有匹配按钮矩形/中心校验、helper 仍内置 Invoke 诊断能力、helper 无输入/自超时、超时终止结果未校验、并发上限 1 与原型的 2 不一致等）。
5. **建议的 P0-3 唯一基线**：以**外部实现为骨架**，协议保留固定长度思路但补齐身份/矩形/超时契约（协议版本升级），合并 P0-2 原型已验证的安全校验、故障注入与资源门禁；P0-2 原型仅作为已实测参考和证据保留，不作为产品代码直接并入。详见 §8–§11。

---

## 1. 当前工作区状态

### 1.1 Git 状态（快照时刻 2026-12-26 12:02:14）

- 分支：`main`；HEAD：`7b3fda92e8be88ec36ccdc1045186f5e2ea045be`
- `origin/main`：`7b3fda92e8be88ec36ccdc1045186f5e2ea045be`；`git rev-list --left-right --count main...origin/main` = `0\t0`
- 未 commit、未 push；近 5 条提交为 `7b3fda9`、`65b1c75`、`58b5864`、`64e06cd`、`ec28498`（HEAD 与 origin/main 指向同一提交）。
- `git status --short`（快照）：

```
 M Cargo.lock
 M Cargo.toml
 M crates/daemon/Cargo.toml
 M crates/daemon/src/daemon.rs
 M crates/daemon/src/main.rs
 M crates/daemon/src/render.rs
 D crates/daemon/src/uia.rs
 M crates/hook/src/lib.rs
?? crates/daemon/src/uia_scheduler.rs
?? crates/uia-helper-protocol/
?? crates/uia-helper/
?? docs/P2_A_MINIMIZE_LATENCY_REPORT.md
?? docs/P2_B_TASKBAR_TARGETING_REPORT.md
?? docs/P2_C1_B1_FAIR_BENCHMARK_AND_RESOURCE_REVIEW.md
?? docs/P2_C1_B2_RESOURCE_ROOT_CAUSE_AND_ROUTE_DECISION.md
?? docs/P2_C1_FREEZE_REVIEW.md
?? docs/P2_C1_RENDER_BASELINE_AND_DCOMP_SPIKE.md
?? docs/P2_C_CPU_1_RASTER_OPTIMIZATION_REPORT.md
?? docs/P2_C_CPU_2_SNAPSHOT_OWNERSHIP_REPORT.md
?? docs/P2_C_CPU_3_MINIMIZE_SNAPSHOT_OWNERSHIP_REPORT.md
?? docs/P2_C_CPU_FINAL_PERFORMANCE_AND_ACCEPTANCE_REPORT.md
?? docs/P2_C_GPU_FEASIBILITY_REVIEW.md
?? docs/P2_C_GPU_RENDER_DIAGNOSIS.md
?? docs/P2_C_P0_1_UIA_IDLE_RESOURCE_REMEDIATION.md
?? docs/P2_C_P0_2_UIA_HELPER_ARCHITECTURE_AND_SPIKE.md
?? docs/P2_C_P0_2_UIA_HELPER_ARCHITECTURE_DESIGN.md
?? experiments/p2c0_2-uia-helper-spike/
?? experiments/p2c1-dcomp-spike/
```

- `git diff --stat`（相对 HEAD，包含历史 P2-A/B/CPU/P0-1 改动及外部漂移，不仅是外部漂移）：

```
 Cargo.lock                  |  19 +-
 Cargo.toml                  |   2 +
 crates/daemon/Cargo.toml    |  21 +-
 crates/daemon/src/daemon.rs | 387 +++++++++++++++----
 crates/daemon/src/main.rs   |   2 +-
 crates/daemon/src/render.rs | 897 +++++++++++++++++++++++++++++++++++++++++++--
 crates/daemon/src/uia.rs    | 279 --------------
 crates/hook/src/lib.rs      | 433 ++++++++++++++-------
 8 files changed, 1504 insertions(+), 536 deletions(-)
```

- `git diff --name-status`：`M Cargo.lock`、`M Cargo.toml`、`M crates/daemon/Cargo.toml`、`M crates/daemon/src/daemon.rs`、`M crates/daemon/src/main.rs`、`M crates/daemon/src/render.rs`、`D crates/daemon/src/uia.rs`、`M crates/hook/src/lib.rs`。
- 未跟踪文件共 45 个（含历史报告、P0-2 原型、外部新增 crate/文档）；`target/` 被 `.gitignore` 忽略，不属于 git 状态但包含外部测试产物（见 §2.4）。

### 1.2 P0-2 原型、报告与证据完整性

- `experiments/p2c0_2-uia-helper-spike/`：7 个文件（Cargo.toml/lock、src/lib.rs、src/protocol.rs、src/bin/{uia_helper,helper_daemon,spike_window}.rs）完整，SHA256 与 P0-2 `baseline_manifest.json`（11:41:46）逐一相同（见 `verification_summary.json`）。
- `docs/P2_C_P0_2_UIA_HELPER_ARCHITECTURE_AND_SPIKE.md` 存在；`target/p2c_p0_2_evidence/` 顶层 11 个文件与 `runs/` 下 11 个正式组（A_real_daemon、A_controller_cold、B、C、C_persistent_10、D、E、F、G、H、S）+ 6 个 smoke 组完整；`analysis_summary.json` 存在（105056 字节）。
- P0-2 原型二进制 `target/p2c_p0_2_evidence/cargo-target/release/{uia-helper,uia-helper-daemon,spike-window}.exe` 哈希与 11:41 manifest 相同。
- 结论：**P0-2 原型/报告/证据未受损、未被覆盖**。

### 1.3 本阶段建立的取证快照

目录：`target/p2c_p0_2_1_evidence/`（gitignored，仅新增，不修改产品树）：

| 文件 | 说明 |
| --- | --- |
| `snapshot/git_status_short.txt`、`git_diff_stat.txt`、`git_diff_name_status.txt`、`git_branch_head.txt`、`git_head.txt`、`git_origin_main.txt`、`git_ahead_behind.txt`、`git_log5.txt` | git 状态原始输出 |
| `snapshot/git_diff_tracked.patch` | 全部 tracked 改动的完整二进制 diff（111314 字节，含 `uia.rs` 删除内容） |
| `snapshot/diff_daemon.txt`、`diff_uia_deleted.txt`、`diff_uia_scheduler_untracked.txt` | 指定文件 diff（后者为空，因 untracked） |
| `snapshot/original_uia_at_HEAD.rs` | 从 `git show HEAD:crates/daemon/src/uia.rs` 只读导出（12709 字节，SHA256 `A1B44CB325327C176729FF300872E7871CFEF29CEA00B5EA629BA20C8612F3B7`）——注意这是 **HEAD 的 P1 评分版**，不是被删的 P2-B 未提交版 |
| `snapshot/untracked_files.txt`、`untracked_snapshot.zip` | 45 个 untracked 非 ignored 文件清单与完整压缩备份（374651 字节） |
| `snapshot/key_sha256.csv` | 46 条关键文件（modified / drift / historical / prototype / evidence / release bin）当前 SHA256、mtime、HEAD blob 对照 |
| `snapshot/drift_metadata.csv`、`snapshot_manifest.json` | 漂移文件创建/修改时间与 SHA256；快照摘要 |
| `verification_summary.json` | 12:10:17 复核结果：46 条快照条目全部未变，source_changed_since_snapshot=[]；P0-2 基线对比 |
| `external_artifacts_manifest.csv` | 外部 `target/p2c0_2_acceptance/` 与 `target/p2c0_2_evidence/` 共 114 个文件的清单/耗时/哈希 |
| `capture_snapshot.py`、`verify_hashes.py` | 快照与校验脚本（只读产品树） |

---

## 2. 外部漂移文件清单

### 2.1 源码与文档漂移（非本阶段 P0-2 原型所为）

| 文件 | 状态 | 大小 (B) | 创建时间 | 修改时间 | SHA256（前缀/完整见 key_sha256.csv） |
| --- | --- | ---: | --- | --- | --- |
| `crates/daemon/src/uia.rs` | **D（删除）** | — | — | — | HEAD 版本 SHA256 `1A2417F223960232...`；当前不存在 |
| `crates/daemon/src/uia_scheduler.rs` | 新增 untracked | 39101 | 11:38:59 | 11:54:09 | `D5B541FB2CB74F30...` |
| `crates/uia-helper-protocol/Cargo.toml` | 新增 untracked | 172 | 11:34:07 | 11:34:07 | `11219F281A1581A0...` |
| `crates/uia-helper-protocol/src/lib.rs` | 新增 untracked | 22369 | 11:34:07 | 11:43:37 | `92DD90482FEB8FCC...` |
| `crates/uia-helper/Cargo.toml` | 新增 untracked | 961 | 11:34:22 | 11:44:31 | `3525E64496597020...` |
| `crates/uia-helper/src/main.rs` | 新增 untracked | 11589 | 11:36:42 | 11:39:08 | `B76BEBA44181F0FB...` |
| `crates/uia-helper/src/uia.rs` | 新增 untracked | 31896 | 11:34:23 | 11:39:08 | `43E0758CB4E5FB30...` |
| `crates/uia-helper/src/win.rs` | 新增 untracked | 4576 | 11:34:34 | 11:34:43 | `3ADC0B3729A85CA3...` |
| `crates/uia-helper/tests/helper_protocol.rs` | 新增 untracked | 3483 | 11:44:30 | 11:44:30 | `C4B7F2B768CF6210...` |
| `docs/P2_C_P0_2_UIA_HELPER_ARCHITECTURE_DESIGN.md` | 新增 untracked | 64169 | 11:24:08 | 11:24:20 | `08D82683D3FF21D2...` |
| `Cargo.toml` | 修改 tracked | 361 | — | 11:36:54 | `0BEECC971103948F...`（+members 两项） |
| `Cargo.lock` | 修改 tracked | 7552 | — | 11:40:27 | `1D549FBEDB36EE98...` |
| `crates/daemon/Cargo.toml` | 修改 tracked | 993 | — | 11:39:36 | `2463B0AD8DCF984E...` |
| `crates/daemon/src/main.rs` | 修改 tracked | 6282 | — | 11:39:37 | `065D5835CA166F26...`（`mod uia` → `mod uia_scheduler`） |
| `crates/daemon/src/daemon.rs` | 修改 tracked | 35925 | — | 11:44:51 | `CF088CDE971F83C7...` |

> 注意：`crates/daemon/src/render.rs`（`3C897997...`）与 `crates/hook/src/lib.rs`（`DBD5648A...`）也出现在 `git diff` 中，但它们是 P2-A/B/CPU-1/2/3 的历史未提交改动；其哈希与 P0-2 baseline_manifest 完全一致，**不是本轮外部漂移**。P2-A/B/CPU/Cloak/Render 关键代码与 P0-2 原报告均仍在。

### 2.2 外部遗留测试/验收产物（gitignored，非本阶段创建）

在 `target/` 下发现与外部实现配套的产物（不是本阶段运行产生）：

- `target/p2c0_2_acceptance/`（注意名字是 `p2c0_2`，与 P0-2 我们的 `p2c_p0_2_evidence` 不同）：
  - `run_acceptance.py`（27631 B，12:01:08）、`capture_modules.py`（12:03:55）、`dedup_acceptance.py`（12:04:35）
  - `logs/cargo_test_workspace.log`（17886 B，exit_code=0，12:03:37）、`logs/cargo_build_release.log`（exit_code=0，12:03:38）、`logs/uia_test_shell_tray.log`（exit_code=0）、`logs/dedup.log`（exit_code=0）
  - `results/acceptance_summary.json`（37738 B，12:02:29）、`cache_hit_degraded.json`、`daemon_exit_active_helper.json`、`dedup.json`、`modules_full.json`
  - `cases/{main_real,stress,cache_hit,helper_missing,timeout,crash,malformed,dedup,daemon_exit_active_helper,daemon_crash_active_helper}/daemon.log` 等
- `target/p2c0_2_evidence/`（另一套外部证据，区别于我们的 `target/p2c_p0_2_evidence`）：
  - `stub_helper.rs`、`stub_dir/`、`stub_runs/{timeout,crash,malformed,missing,dedup,crash_recovery,cache_hit}/` 及 `stub_runs/results.json`
  - `runs/group_B_helper_real/`、`group_B_helper_idle20/`、`group_B_helper_final/` 的 `summary.json`、`samples.csv`、`uia_modules.json`、`handle_types.json`、`daemon.log`

这些外部日志显示外部执行体在 11:45–12:04 期间构建并运行了测试/验收（见 §5.5）；**它们不是本阶段重跑的结果，自身来源也未签收**。

### 2.3 本阶段新增文件（仅取证/报告，不触碰产品源码）

- `docs/P2_C_P0_2_1_WORKSPACE_DRIFT_AND_ARCHITECTURE_RECONCILIATION.md`（本报告）
- `target/p2c_p0_2_1_evidence/`（快照、备份、校验脚本与清单；gitignored）

---

## 3. 文件来源可信度

| 对象 | 可信度 | 依据 |
| --- | --- | --- |
| HEAD/main/origin 指向 `7b3fda9`；无 commit/push | **已确认** | `git rev-parse`/`rev-list`/`log`/`status` 快照 |
| P0-2 原型 7 文件、报告、11 组证据与原型二进制 | **已确认** | 与上一阶段 `baseline_manifest.json` 的 SHA256 全部一致；时间戳 11:21–11:59；本阶段未修改 |
| 历史 P2-A/B/C CPU/P0-1 源码与报告（render.rs、hook、P0 budget、P2-B/P0-1/CPU final/B2 报告等） | **已确认** | 哈希与 P0-2 baseline_manifest 一致；render.rs `3C897997...`、hook `DBD5648A...`、P0 budget `3852FFD6...` 未变；render 指标字段/CPU-1 测试、Hook cloak 逻辑、daemon restore snapshot 与 rollback 仍在 |
| 外部漂移文件存在、内容、SHA256、时间戳；`uia.rs` 被删 | **已确认** | 文件系统元数据、`git diff`/status、快照哈希 |
| 外部 `docs/...DESIGN.md` 自述“仅设计、未改源码、未运行实现” | **已确认（文档自述）** | 文档 §15 第 653–658 行；代码在其后（11:34–11:54）出现 |
| 外部实现与外部设计文档同源、为某并行执行体按设计实施 | **高度可能** | 协议字段/44-96 字节/常量/模块名/单并发 supervisor/CLI 迁移与设计文档逐项一致；设计文档 mtime 11:24:20 早于代码 11:34–11:54；外部验收脚本/日志与代码配套 |
| P2-B 未提交 `uia.rs` 的解析职责已迁移到 `crates/uia-helper/src/uia.rs` | **高度可能** | 新 helper 含 P2-B 唯一性解析函数/注释/8 个同名测试；daemon 不再引用 UIA；但原未提交文件本身不在 git 中，无法逐字节证明完全相同 |
| 外部构建/测试/验收产物由外部执行体生成，且对应当前源码 | **高度可能** | `cargo_test_workspace.exit`/`cargo_build_release.exit` 为 0，日志时间 12:03–12:04 晚于最后源码修改 11:54:09；源码哈希自 12:02 至 12:10 未变；外部验收脚本存在；但本阶段未重跑 |
| 外部修改的具体执行者身份、会话/任务 ID、授权原因、是否单一 Agent | **无法确认** | 工作区内没有外部任务记录/实现阶段报告/提交记录；不能根据时间接近推断身份 |
| P2-B 未提交 `uia.rs` 与当前 helper 版本的逐字节等价性 | **无法确认** | git HEAD 只有 279 行 P1 版；被删的 P2-B 版不在 git 对象库/工作区；无备份；仅能依据 P2-B 报告、P0-2 原型解析器与 8 个迁移测试交叉验证 |
| 外部验收结果是否经过独立审核、是否有未记录的额外运行 | **无法确认** | 外部日志是 `target/` 下自留文件；本阶段只读取未重跑；观察到一个与 Lumen Dock features 不符的 `cargo test --locked --lib --features sdk-js,sdk-material` 进程（PID 27872/39484，11:57 启动），与其关系无法确认（不作归属推断） |

---

## 4. P0-2 原型与外部实现对照

| 功能 | P0-2 原型（实测 / 原型源码） | 外部实现（实际代码） | 结论 |
| --- | --- | --- | --- |
| **协议** | LDUH v1：16B 帧头（`LDUH`/version/type/len/flags），请求固定 32B + title/exe/appid 字符串（总≤2048B；title≤512/exe≤1024/appid≤256），响应固定 116B + 5 字符串（≤4096B）；状态含 `Timeout`；`Unique` 含校验后的按钮 `rect`、目标 HWND/PID、请求 ID；3 个协议单测 + A–H/S 实测 | 固定 44B/96B、8B 头（magic4/version2/kind2）：请求仅 `request_id, tray_hwnd, app_hwnd, deadline_ms, flags, reserved`；响应含 `target_x, monitor_right, tray_hwnd, tray_rect, app_hwnd, app_pid, tray_pid, helper_pid, elapsed_ms, candidate/app_button_count, error_code`；无字符串/PID/title/exe/按钮 rect；无 `Timeout` 状态（软超时映射 `Unresolved(DeadlineExceeded)`，硬超时由 daemon 失败）；3 个协议单测 + 外部验收 | **修改**：不直接采用原型 LDUH 动态协议；保留外部固定帧骨架，**协议升版**补齐目标身份（至少 target PID）、匹配按钮 rect/center、超时语义/错误码一致性校验 |
| **IPC** | Helper 用 raw `GetStdHandle`+`ReadFile/WriteFile`；控制器原型用 `std::process::Command` + stdio，测试 harness 用 `WM_COPYDATA`；全部仅实验 | daemon `CreateProcessW(CREATE_SUSPENDED)` + `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` 仅继承 stdin/stdout/NUL + `AssignProcessToJobObject` 后 `ResumeThread`；Helper raw `ReadFile/WriteFile`，无 `std::io` 生产路径；stderr=NUL；单请求 44B 后关闭 stdin | **保留外部 IPC**；原型控制器/WM_COPYDATA/调试池不进入产品 |
| **COM 生命周期** | Helper 内 `CoInitializeEx`/`CoCreateInstance(CUIAutomation8→CUIAutomation)`/`ComGuard`；按请求延迟初始化；支持 oneshot/reuse/persistent（实测推荐 oneshot）；协议路径不 Invoke | 每进程 one-shot；`lookup_protocol` 内 `CoInitializeEx(COINIT_MULTITHREADED)`、`CoCreateInstance`、`ComGuard(CoUninitialize)`；返回前按声明顺序释放 COM 对象；协议路径不调用 Invoke；**但 helper 二进制保留 `uia-invoke` 模式与 Invoke 代码** | **保留外部 one-shot COM 生命周期；弃用 reuse/persistent；移除/拆分 helper 的 Invoke 诊断能力** |
| **身份校验** | daemon 请求前校验 `IsWindow`/PID/title/exe；Helper 查询前/后校验 `IsWindow`/PID，返回 button rect+center；daemon `validate_unique` 校验 rect 非空、尺寸≤4096、`target_x==center_x`、hwnd/pid/identity、查询后窗口身份未变；H 组错 req_id/坏帧/过期全部拒绝 | Helper：校验 tray 类名 `Shell_TrayWnd/Shell_SecondaryTrayWnd` + rect；读取 live `WindowInfo`（title/exe）与 PID；查询后仅检查 `IsWindow` + `app_pid_before==0 || app_pid_after==app_pid_before`（l.255–263）及 tray rect 未变；response `validate_for` 校验 request_id/tray_hwnd/app_hwnd、target_x∈tray_rect、app_pid/tray_pid≠0；daemon `apply_outcome` 再校验 tray hwnd/rect 与 `IsWindow(app)+pid==resp.app_pid`；**无原目标 PID/title/exe 绑定、无按钮 rect/center 校验、无 trailing 输入检查** | **修改**：合并原型的强身份/矩形校验到外部固定帧；见 P0-2/P0-3 |
| **并发控制** | oneshot + `max_concurrent=2`（硬限制）+ `max_idle=1` + `(hwnd,pid)` in-flight dedupe + Job kill-on-close；F 组双窗口 4 请求仅 2 helper，max_live=2 | 单个 lazy supervisor 线程、**硬上限 1 个活动 Helper**（`JOB_OBJECT_LIMIT_ACTIVE_PROCESS` + `ActiveProcessLimit=1`，l.290–313）；pending 队列≤8，同 hwnd 去重，1s 负冷却，最小间隔 100ms，10s 内最多 20 次启动，失败退避 500→5000ms，连续 5 次失败熔断 30s→300s；无自动重试 | **修改（评审确认）**：保留外部有界调度（更安全、无进程风暴），但需把“max_concurrent=1”写入 P0-3 契约并补多窗口排队延迟/正确性门禁；原型 F 组 max=2 不作为产品必须值 |
| **超时回收** | helper 支持 idle/max-requests/max-lifetime；daemon 超时 kill+wait（E/H：kill_ms 3.4–8.7ms）；Job kill-on-close；G 180s idle 回落；H 故障恢复 | 软预算 1500ms（helper 阶段边界检查）+ 硬超时 2000ms（`WaitForSingleObject`）；超时 `TerminateProcess` + Wait 250ms；Job kill-on-close；外部验收 timeout 请求 2.7s 内失败、helper 退出、daemon 存活；daemon exit/crash 活动 helper 均回收；**无 helper 内部输入/自超时；超时 kill 返回值与 Wait 结果未校验；Job/shutdown 有竞态** | **修改**：保留外部软/硬超时与 Job；补 kill 结果校验/Job 失败处理/关停竞态修复；helper 增加输入读超时/自超时或明确由 daemon 约束并测试 |
| **缓存** | daemon 持有；TTL 60s、max 64；Entry 含 `x, pid, taskbar_hwnd, taskbar_rect, at_ms`；只缓存 Unique + 光标快速路径；B 组 cache hit 绕过 helper | daemon 持有（`daemon.rs:162–263`）；TTL 60s、max 64；Entry 仅 `x, taskbar_hwnd, taskbar_rect, at_ms`（**无 PID**）；只缓存 Unique + 光标快速路径；`cache_put_lookup_result` 以 `query_started_at` 防覆盖较新项（关闭 F-2）；外部验收 cache_hit 正常 | **修改**：保留外部缓存结构与 F-2 守卫，**增加 PID/窗口身份失效条件**（P0-2 已要求；P2-B 原基线同样无 PID，属需补齐的安全项） |

---

## 5. Protocol / Helper / Scheduler / daemon 审查结论

### 5.1 Protocol（`crates/uia-helper-protocol/src/lib.rs`）

**实际契约（与 P0-2 原型不同）**：

- 帧不是 16B LDUH：固定 8B 头（magic `UAIR/UAIS` 4B、version 2B=1、kind 2B=1/2），总长严格 44B 请求 / 96B 响应（常量 l.9–21、Request l.173–254、Response l.256–455）。
- 不存在 `request ≤2048B / response ≤4096B / title ≤512B / exe ≤1024B / appid ≤256B` 字段；请求根本没有标题/exe/AppId/PID 字符串；这些是外部设计文档的取舍（固定二进制，避免字符串解析攻击面）。
- 长度/版本/消息类型校验完整：`Request::decode`/`Response::decode` 必须精确 44/96 字节，拒绝 magic/version/kind 错误、unknown status/via/error_code、非零 flags/reserved、越界 deadline（100..=1800）、零 request_id/hwnd；固定字段无动态长度，无整数溢出/截断/尾随字节解析问题。`Response::validate_for`（l.400–454）校验 request_id、tray_hwnd、app_hwnd、Unique 的 via/error=None/monitor_right>0/tray_rect 有效/left<monitor_right-50/target_x∈tray_rect/app_pid≠0/tray_pid≠0，以及非 Unique 的 via=None/target_x=0。
- **缺口**：
  1. `Unique` 只携带 `target_x` 与 `tray_rect`，**没有匹配按钮的 rect/中心字段**；`validate_for` 只能验证 `target_x` 位于整个 tray_rect 内，不能验证它确实是命中按钮中心；`setup` 的 `tray_rect` 宽度/高度也没有上限检查（l.410–435）。
  2. 请求只带裸 `tray_hwnd`/`app_hwnd`，不带目标 PID/title/exe；协议层无法绑定“这次请求针对的窗口身份”（仅 helper 侧局部检查，见 §5.2）。
  3. `Response::validate_for` 对 `Ambiguous` 未要求 `error_code==None`；对 `Unresolved/HelperError/InvalidRequest` 未校验 error_code 与 status 的一致性（l.436–451）。
  4. 没有 `Timeout` 状态（Status 只有 Unique/Ambiguous/Unresolved/HelperError/InvalidRequest，l.40–48）；软超时变为 `Unresolved(DeadlineExceeded)`，硬超时由 scheduler 失败，P0-2 原型要求的 `Timeout` 结构化结果未保留。
  5. 测试：3 个单测覆盖 fixed length ±1、magic/version/kind/flags/reserved、status/via/error_code、请求字段范围和 Unique/non-Unique 不变量（l.457–590），**不覆盖**按钮 rect/center 验证、末字节/尾随 stdin、非 Unique error_code 一致性；较原型 3 个动态长度测试更适配固定帧，但安全契约覆盖不足。

**结论**：实现自洽、无内存越界/解析炸弹风险，但安全契约弱于 P0-2 原型与 P0-2 报告要求；必须升级协议/校验（Batch A）后才能作为正式基线。

### 5.2 Helper（`crates/uia-helper/`）

**满足项**：

- **独立 COM/UIA 生命周期**：`uia.rs:412–515` 中 `CoInitializeEx(COINIT_MULTITHREADED)` + `CoCreateInstance(CUIAutomation8).or_else(CUIAutomation)`，`ComGuard`（l.146–154）在 Drop 调用 `CoUninitialize`；COM 对象都是局部变量，早于 `_com` 释放；one-shot 后进程退出，无内部常驻线程/COM 泄漏；`invoke_taskbar_button` 也成对初始化/释放。
- **raw 管道 IPC**：`main.rs:151–199` 使用 `GetStdHandle(STD_INPUT_HANDLE/STD_OUTPUT_HANDLE)` + `ReadFile`/`WriteFile`；生产协议路径不使用 `std::io`（仅测试 `tests/helper_protocol.rs` 用 `std::io::Write` 供水）；规避了 P0-2 原型中 `std::io` 管道 EOF 问题。
- **完整帧校验**：读恰好 44B、写恰好 96B；错误请求返回 `InvalidRequest` 响应退出 2；短请求/EOF 退出 3；协议/写入错误退出 4；`Response::validate_for` 自检失败降级 `HelperError`（main.rs:295–298）。但**未检查 stdin 在 44B 之后的尾随字节**（固定长度直接截断读取），与固定协议“输入只有 44B”假设一致，属加固项。
- **P2-B 解析**：`uia.rs:24–298` 完整保留 AppId（exact exe / basename / ≥4 字符 stem）→ 标题 → 进程 stem 三层唯一性优先；`is_taskbar_app_button` 过滤；`Ambiguous`/`Unresolved` 永无 `target_x`；`decide_tier` 唯一命中无效 rect 时 fail-closed，不回退弱层；8 个解析器单测（l.653–918）覆盖 Notepad/Explorer/Ambiguous/未知/过滤/非法 rect。
- **有界枚举/fail-closed**：`enumerate_taskbar_buttons`（l.331–409）限制 `MAX_UIA_ELEMENTS=4096`、`MAX_CANDIDATES=512`、`MAX_STRING_CHARS=1024`；任何 `GetElement`/`Current*` 属性失败即中止整个枚举（不静默跳过，避免把歧义误判唯一）；阶段边界检查 deadline；外部设计文档 §9.3 的收紧要求基本落地。
- **无协议路径点击**：stdin 协议路径只调用 `lookup_protocol`（只读属性），不调用 Invoke；stderr 仅错误日志（daemon 重定向 NUL）；stdout 只有 96B 响应。
- **外部单元/进程测试**：外部测试日志显示 `uia-helper` 8 passed、`helper_protocol` 4 passed（含真实桌面 roundtrip、EOF、malformed、invalid tray，exit code 0/2/3 约定）。

**缺口/问题**：

1. **查询前后身份校验不完整**：`main.rs:236` 取 `app_pid_before`，`lookup_protocol` 在枚举后才判 `IsWindow(app)`；`main.rs:255–263` 的 `app_ok = IsWindow(app) && (app_pid_before == 0 || app_pid_after == app_pid_before)`：若 before 为 0 则接受任意 after；只比较 PID，不比较 title/exe/进程启动时间，也不校验 daemon 原始目标 PID（协议没有）；同 PID HWND 重用或窗口替换可能漏检。`tray` 查询后只比较 `IsWindow` + rect，不复核 class/PID。
2. **矩形安全校验弱于原型**：`uia.rs:201` `decide_tier` 仅 `rect.right > rect.left && rect.left < monitor_right - 50`，不检查 `bottom > top`、宽高上限、center 位于 monitor/tray；零高度/超大 rect 的 Unique 会通过 helper 的 `validate_for`（只查 `target_x∈tray_rect`），随后 daemon 会接受并缓存。响应无按钮 rect，daemon 无法补验。
3. **Helper 无 idle/max-requests/max-lifetime/输入超时**：外部是 one-shot（读完一条请求、写响应后 `process::exit`），因此等价 `max_requests=1`，正常路径无复用；但 `read_stdin_exact`（main.rs:151–174）没有读超时，`run_protocol` 的 deadline 在读完请求并验证 tray 之后才从 `Instant::now()` 计算（main.rs:238）。若直接被错误/恶意调用且 stdin 不关闭，helper 可无限阻塞；在 daemon 路径依赖 2000ms 硬超时与 Job 回收。P0-2 要求的“明确超时和退出策略”只在 daemon 侧成立，helper 自身不足。
4. **仍然内置 Invoke 诊断能力**：`uia.rs:548–651` 保留 `IUIAutomationInvokePattern` / `IUIAutomationLegacyIAccessiblePattern::DoDefaultAction` 的 `invoke_taskbar_button`；`main.rs:131–149,325–334` 接受 `uia-invoke` CLI 并执行点击；daemon `daemon.rs:764–798` 的 `cmd_uia_invoke` 会启动该 helper CLI。虽然 stdin 协议路径无法触发 Invoke、daemon 主循环不调用，但二进制本身具备“点击任务栏按钮”能力且接受任意调用方 `--hwnd/--title/--class`，违反 P0-2 “Helper 只负责定位与结果返回”的最小权限目标；应拆分到独立诊断工具或在生产 helper 移除。
5. **小问题**：`invoke_taskbar_button` 中 `IUIAutomation`/按钮元素调整顺序等仅诊断；`RectI32` 的 `i32` 减法在极端 UIA rect 下可能溢出（debug panic/release wrap）；`main.rs` 对外部无效窗口仍会先做枚举（未在 spawn 前/枚举前 fail-fast），浪费一个 helper；无尾部输入校验。

### 5.3 Scheduler（`crates/daemon/src/uia_scheduler.rs` + daemon 缓存）

**满足项**：

- **非阻塞入口**：`request_lookup`（l.160–215）只做短锁去重/入队/懒启动 supervisor，立即返回；`target_for` 在 miss 时调用后返回 `Err("target_unresolved")`（daemon.rs:284–295），不阻塞 anim worker。
- **有界队列/去重/防风暴**：`pending_or_running`（`(hwnd)` 级）合并同 HWND 请求；队列上限 8；队列项 5s 过期丢弃；出队前检查 taskbar hwnd/rect 是否仍匹配（l.350–363）；同 hwnd 失败/负结果 1s 冷却；最小启动间隔 100ms；滑动窗口 10s 最多 20 次启动；失败退避 500→5000ms；连续 5 次失败熔断 30s→300s；单请求只尝试一次，不自动重试。**不存在无限创建进程路径**。
- **并发与回收**：单 supervisor 串行，Job Object `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS`（`ActiveProcessLimit=1`，l.290–313）；`CreateProcessW` 使用 `CREATE_SUSPENDED`，先 `AssignProcessToJobObject` 再 `ResumeThread`（l.816–865）；`PROC_THREAD_ATTRIBUTE_HANDLE_LIST` 仅继承 stdin/stdout/NUL（l.766–806）；所有管道/进程/线程句柄的常规成功/失败路径都有关闭（l.721–905）。
- **响应严格校验**：`read_pipe_bounded` 最多读 `RESPONSE_SIZE+1`（97B），`RawOutcome::into_outcome`（l.639–703）要求无 spawn error、退出码 0、退出字节恰好 96B、`Response::decode` 成功、`validate_for` 通过；`Unique` 才 `RunOutcome::Unique`，`Ambiguous/Unresolved` 为 Negative，`HelperError/InvalidRequest`/非 0 退出/超时/坏帧均为 Failure；不写缓存。
- **缓存写入守卫**：`apply_outcome`（l.462–566）仅 Unique 调 `cache_put_lookup_result`；先重读当前 tray hwnd/rect 与请求快照比较、重读 `IsWindow(app)`/PID 与 `resp.app_pid` 比较；daemon `cache_put_lookup_result`（daemon.rs:238–263）用 `existing.at_ms > query_started_at_ms` 防旧结果覆盖新光标快速路径缓存（关闭 P2-B F-2）；`cache_put` 保持 TTL 60s / max 64 / layout 校验，仅缓存 Unique/光标快速路径。外部日志 `cache_put_lookup_result_does_not_overwrite_newer_entry`、cache 单测均通过。
- **启动失败无死锁**：helper 路径缺失、Job 创建失败、CreateProcess/pipe/写请求/Job 分配/Resume 失败均返回 Failure/记录退避，队列继续；`request_lookup` 线程启动失败会回滚入队；不会阻塞 daemon。外部 stub 验收 `missing`（spawn 0）、`timeout`（helper 退出）、`crash`、`malformed`、`dedup`、`daemon exit/crash active helper` 均通过。

**缺口/问题**：

1. **缓存无 PID**：`CacheEntry`（daemon.rs:165–171）无 pid；`cache_entry_valid`（daemon.rs:185–194）只校验 `taskbar_hwnd/taskbar_rect/TTL`；HWND 在 60s 内被新进程重用时，缓存可能返回旧窗口的 x，导致错误动画目标。P2-B 原基线同样无 PID（P0-1 报告记载），但 P0-2 原型已加 PID，本任务 4.3 明确要求检查。
2. **请求/结果无原目标身份绑定**：`PendingRequest`（l.60–67）无目标 pid/title/exe；协议请求也不带；`apply_outcome` 只判断 `IsWindow(app)` 且 `resp.app_pid !=0` 时 `app_pid_now == resp.app_pid`（l.486–487），不校验目标是否仍是最初事件的 `(pid,title,exe)`；同 PID HWND 重用/替换窗口时可接受旧查询结果。
3. **超时/终止未确认 + Job 关停竞态**：`run_helper_process` 超时分支（l.894–901）调用 `TerminateProcess` 后忽略其返回值，`WaitForSingleObject(250)` 的结果也未检查即关闭进程句柄；若终止未成功，`ActiveProcessLimit=1` 下后续 `AssignProcessToJobObject` 可能失败，直到 Job 关闭/空闲退出。`shutdown`（l.219–260）在锁外 `TerminateJobObject/CloseHandle` 时，supervisor 可能已复制 `job_handle` 在 `run_helper_process` 内使用（l.436–439）；虽然最坏路径最终由 Job/进程退出兜底，仍应消除竞态并校验回收。硬超时 `WaitForSingleObject` 从 `ResumeThread+WriteFile` 后开始，未计入 spawn/assign 时间（通常很小）。
4. **并发数契约偏离**：外部实现是“硬上限 1 个 Helper”，不是 P0-2 原型/报告中的 `max_concurrent=2`；单个 supervisor 串行化所有不同 hwnd 请求。这不产生进程风暴且更保守，但多窗口请求延迟会累加（外部 stress 5 个不同窗口依次 helper，UIA 查询耗时 428–1101ms，总约 5.7s）。P0-3 需人工批准该契约变更并做多窗口延迟门禁，或显式改回可配置 2（需评估 Job `ActiveProcessLimit` 和并发状态管理复杂度）。
5. **无显式取消 + 部分竞态仍靠事后过滤**：运行中的 helper 不会因窗口关闭/任务栏变化被立即取消，只在 apply 阶段校验并丢弃；队列只丢弃过期/布局变化项。没有 title/exe/原 PID 绑定与按钮 rect 验证，使“过期结果被接受”的防护不完整（见 P0 风险）。
6. **计时口径**：scheduler 的 `now_ms()`（l.112–117）用 `SystemTime` 墙钟，而非单调时钟；系统时间跳变可能影响 TTL、队列年龄、冷却、退避、熔断、速率窗口；缓存 TTL 也沿用 P2-B 的墙钟。建议 P0-3 内部调度计时改 `Instant`。
7. **未校验 helper_pid/响应其他不变量**：响应 `helper_pid` 未与实际子进程 PID 对比；`Response::validate_for` 对非 Unique 的 error_code 不校验；`target_x` 未与 monitor_right 严格比较；`run_helper_process` 等待进程退出后才读 stdout（固定 96B 小于管道缓冲，目前安全，但若有异常大输出会因写满管道提前被硬超时杀死，需保持 96B 上限）。`uia_lookup_enabled` 回滚开关在外部代码中未实现（设计文档 §13.2 提到，P0-3 可补）。

### 5.4 daemon 接入（`daemon.rs` / `main.rs` / `Cargo.toml`）

**满足项**：

- **非阻塞**：`target_for` 缓存 miss 调 `uia_scheduler::request_lookup`（daemon.rs:288–293）后立即 `Err("target_unresolved")`；`handle_event` 调用 `rollback_event` 写 `target_fail` 指标，不渲染动画（l.432–439）；无同步等待 helper。
- **首次未就绪安全失败**：不回退任务栏中点（无 960 回退），不猜测位置；外部验收 `main_real`：先出现 2 次 `target_unresolved`，`anim_before_resolve=false`，之后才 `UIA_RESOLVED ... target_x=693`，后续事件走缓存；`helper_missing` 场景安全失败且 daemon 存活。
- **P2-B 语义保持**：解析器算法迁移到 helper，保留 AppId 优先/唯一性/Ambiguous 安全失败/非应用按钮过滤/非法 rect 不产生 target；daemon 不再有 `crate::uia` 引用，只有 `mod uia_scheduler`（main.rs:5）；`daemon.rs` 中 `target_for` 使用 helper/cache 返回的 `target_x`，无中点回退；`rollback_event` 与原恢复/cloak 逻辑保持不变。
- **daemon 不直接引用 UIA/COM**：
  - `crates/daemon/src` 全文检索 `windows::`、`Win32_UI_Accessibility`、`Win32_System_Com/Ole/Variant`、`CoInitializeEx/CoCreateInstance/IUIAutomation` 等：**仅 main.rs 的 `mod uia_scheduler` 匹配**，无任何 UIA/COM 直接调用；
  - `crates/daemon/Cargo.toml` 移除了 `windows` 依赖（含 Direct2D/COM/UIA/Variant/Ole features），只保留 `windows-sys`（无 COM/Accessibility features）并新增纯数据依赖 `uia-helper-protocol`；不依赖 `uia-helper` crate；
  - `target/release/lumendockd.exe` 二进制字符串扫描不含 `CoCreateInstance`/`CoInitializeEx`/`IUIAutomation`/`uiautomationcore`/`UiaManager`；`target/release/lumen-uia-helper.exe` 含 `CoCreateInstance`/`CoInitializeEx`；
  - 外部验收日志 `modules_full.json`：daemon 运行前/后模块列表均无 `uiautomationcore.dll`/`UiaManager.dll`，`main_real` helper 模块列表含两者；`daemon_uia_pre/post=[]`，helper close 后无残留。
- **诊断 CLI**：`cmd_uia_test`/`cmd_uia_invoke`（daemon.rs:764–798）只负责以 `uia-test`/`uia-invoke` 参数启动 helper 二进制，daemon 本身不再链接 UIA；daemon 主路径不调用它们。
- **失败回滚**：`handle_event` 对 `target_for` 失败调用 `rollback_event`；`run_daemon` 退出前调用 `uia_scheduler::shutdown()`（daemon.rs:655）；外部验收 daemon exit/crash active helper helper 均退出，daemon 无残留。

**缺口/问题**：

- `target_for` 只传 `header`，没有把 `open_snapshot` 已持有的 `pid`/窗口身份传给 scheduler/Request；缓存和异步结果未绑定原窗口身份（见 P0-1/2）。
- `cmd_uia_invoke` 保留将 `uia-invoke` 交给 helper 的路径（见 helper Invoke 项）。
- `uia_scheduler::shutdown()` 只在 `run_daemon` 正常退出尾部调用；若更早路径 `?` 返回，Job 依赖进程退出关闭；外部验收 daemon crash/exit active helper 已证明 OS 回收，但代码层应保证静态 scheduler 的 Job 句柄随进程/显式 shutdown 释放。
- `helper_executable_path`（uia_scheduler.rs:135–147）只取当前 exe 同目录 `lumen-uia-helper.exe`（test cfg 环境变量覆盖），未校验文件哈希/签名/所有者 ACL；同用户同完整性运行，需在打包/发布门禁中约束（与设计风险一致）。
- 外部代码未实现 `uia_lookup_enabled` 回滚开关（设计文档提到但非硬性本阶段要求，建议 Batch C 补）。

### 5.5 架构边界证明（静态 + 外部遗留运行证据）

| 证明项 | 证据 | 结论 |
| --- | --- | --- |
| daemon 不加载 UIA Runtime DLL | 源码无 COM/UIA 引用；Cargo 无 `windows`/UIA/COM features；`lumendockd.exe` 字符串无 CoCreateInstance/CoInitializeEx/IUIAutomation/UIA DLL；外部 `modules_full.json`/`main_real` daemon 模块列表无 `uiautomationcore.dll`/`UiaManager.dll` | **满足**（外部运行日志非本阶段重跑，P0-3 再做独立复测） |
| UIA Runtime 仅在 Helper 加载 | 外部 `main_real`/`stress` helper 模块列表含 `uiautomationcore.dll`、`UiaManager.dll`；`uia-helper` crate 独立依赖 `windows`（UIA/COM/Ole/Variant） | **满足** |
| Helper 退出后 daemon Handles ≤120 | 外部 `main_real`：pre 90 → post_first 101 → idle 103–106（30 samples，均值 104.2，max 106）；外部 `group_B_helper_final` 101；`stress` post 101；P0 预算 120 | **满足**（当前证据来自外部；P0-3 需 10 分钟空闲独立复测） |
| 其他 P0 空闲资源 | 外部 main_real：Threads 6→5/6（≤6）、PWS max 0.965MB（≤15MB）、PB max 1.43MB（≤20MB）、CPU idle 单核 0.052%（≤0.1%） | 满足（短时 idle，约 35s；10 分钟长稳待 P0-3） |
| Helper 生命周期与 daemon 资源隔离 | daemon H90→101（+11：Job/Etws/IoCompletion/Event/Key/File 等；helper 退出后不回到 90，保留 Job/管道/调度器句柄但 ≤120）；helper 峰值 H183–185/T9/PB 2.59–2.64MB/PWS ~1.8MB，生命周期 400–850ms，结束后消失；`helper_monitor.max_concurrent=1`；daemon exit/crash active helper 后 helper 消失 | **满足** |
| Helper 异常不使 daemon 崩溃 | 外部 `stub_lifecycle`：timeout/crash/malformed/missing 均 daemon 存活、安全失败、不写缓存；`daemon_exit_active_helper`/`daemon_crash_active_helper` helper 退出；外部 `uia_scheduler` 单测覆盖 raw outcome/协议错误 | **满足**（本阶段静态审查未见 daemon panic 路径；仍需 P0-3 补 job 失败等注入） |
| P2-B 定位与安全失败 | helper 8 个 P2-B 解析单测通过；外部 `main_real`/`stress` 5 窗口均 `target_x=693 outcome=unique via=Some("appid")`；`first_trigger_lines` 先 `target_unresolved`，无动画；`cache_hit` 后续动画 target_x=693；`uia_test_shell_tray` 实测 `target_x=165 unique via=Some("appid") elapsed 553.53ms`；`Ambiguous/Unresolved` 单测 target_x None | **基本满足**；但缺 PID/rect 新安全项与部分负例测试（§6） |

> 外部日志摘要（仅取证，不冒充本阶段执行）：`cargo_test_workspace.exit=0`（日志：lumen-geometry 5 passed；lumendockd 13 passed/2 ignored；uia-helper 8 passed；helper_protocol 4 passed；uia-helper-protocol 3 passed；共 33 passed，2 ignored）；`cargo_build_release.exit=0`；`uia_test_shell_tray.exit=0`；`dedup.exit=0`；`acceptance_summary.json` main_real/stress/cache_hit/helper_missing/stub timeout-crash-malformed/daemon exit-crash 均记录成功回收与预期日志。原始路径见 §2.2 与 `external_artifacts_manifest.csv`。

---

## 6. 已发现的 P0/P1 风险

> 定义：**P0** = 影响唯一基线或窗口定位安全语义，必须在 P0-3 集成/验收前解决（本阶段只记录，不修复）；**P1** = 高优先级风险或契约/测试缺口，必须在对应批次解决。P2 级观察在表后附列。

### P0

| ID | 位置 | 问题与影响 | P0-3 修复建议 |
| --- | --- | --- | --- |
| **P0-1** | 全局：`docs/P2_C_P0_2_UIA_HELPER_ARCHITECTURE_DESIGN.md` vs `docs/P2_C_P0_2_UIA_HELPER_ARCHITECTURE_AND_SPIKE.md`；外部 44/96 协议 vs 原型 LDUH v1 | **双基线冲突 + 未经审核的外部并发实现**：两套协议、两套 helper、两套 scheduler/设计文档同时存在；外部设计文档声明设计阶段停止，但代码在之后出现且来源未知。若不清算，P0-3 可能按错误契约实现或合并冲突代码。 | 由人工审核批准唯一 P0-3 基线（本报告建议：外部实现为骨架 + 下方修正；原型仅参考）；冻结外部并发编辑；把外部设计文档更新/标注为 P0-3 实施契约并纳入审批；保留 P0-2 原型报告和证据不删。 |
| **P0-2** | `crates/daemon/src/daemon.rs:165–171,185–194,238–263`；`crates/daemon/src/uia_scheduler.rs:60–67,477–519`；`crates/uia-helper-protocol/src/lib.rs:173–179`；`crates/uia-helper/src/main.rs:236,255–263` | **目标身份/PID 绑定缺失，旧窗口结果可能用于新窗口**：缓存 Entry 无 PID；请求无原目标 PID/title/exe；scheduler 只比较“当前 app PID == 响应 app_pid”，不验证它等于原始事件窗口；helper 允许 `app_pid_before==0`；同 PID 窗口替换或 60s 内 HWND 重用时，过期结果可能被缓存/用于动画。直接违反 P0-2 “旧窗口定位结果不能用于新窗口”的检查点。 | Batch A/B：daemon 在事件入口记录目标 `(pid,title,exe/进程启动标识)`，传 target_pid 进请求；helper 要求前后 PID 非 0 且等于请求目标 PID，并复核窗口身份；响应携带校验后的身份；缓存 Entry 增加 PID（及必要时 title/exe 指纹）并纳入 `cache_entry_valid`/`cache_get`/`cache_put_lookup_result`；`apply_outcome` 校验原身份未变；补同 PID HWND 重用/缓存 PID 失效测试。 |
| **P0-3** | `crates/uia-helper-protocol/src/lib.rs:256–273,400–454`；`crates/uia-helper/src/uia.rs:190–221`；`crates/daemon/src/uia_scheduler.rs:477–519` | **Unique 目标矩形/中心验证缺失**：响应只有 `tray_rect` + `target_x`，无匹配按钮 rect；`validate_for` 只查 `target_x∈tray_rect`；helper `decide_tier` 只查 `right>left && left<monitor_right-50`，无 `bottom>top`/宽高上限/center 校验。异常 UIA provider 或畸形响应可产生/接受错误 target_x 并写入缓存，违反 P0-2 Unique 必须包含“经过校验的目标矩形/窗口标识/请求 ID”的要求。 | Batch A/B：helper 对命中按钮做完整 rect 有效性校验（bottom>top、合理宽高≤上限、left<monitor_right-50、center_x 在 monitor/tray 内且等于 target_x）；协议升版在 Unique 响应携带 button rect（及必要中心字段）；daemon 严格验证 rect 尺寸/位置/center_x 与 target_x 一致、身份匹配，否则拒绝不缓存；补零高度/超宽/越界/伪造 target_x 单测/故障用例。 |

### P1

| ID | 位置 | 问题与影响 | 修复建议 |
| --- | --- | --- | --- |
| **P1-1** | `crates/uia-helper/src/uia.rs:548–651`；`src/main.rs:131–149,325–334`；`daemon.rs:764–798` | **生产 Helper 二进制仍包含 UIA Invoke 能力与 `uia-invoke` CLI**：虽然 stdin 协议路径不触发 Invoke、daemon 主循环不调用，但违反“Helper 只定位、不点击/最小权限”的 P0-2 边界，且接受任意调用方 HWND/标题/类参数。 | 把诊断 Invoke 拆到独立工具或从生产 `lumen-uia-helper.exe` 移除；daemon 诊断命令改为调用独立工具；增加协议路径无 Invoke 的构建/导入表检查。 |
| **P1-2** | `crates/uia-helper/src/main.rs:151–174,208–238` | **Helper 自身无输入读取/自超时/生命周期上限**：`read_stdin_exact` 阻塞；deadline 在读完请求并验证 tray 后才建立；one-shot 无 idle/max-lifetime 配置。正常运行依赖 daemon 2000ms 硬超时与 Job；直接调用/管道不关闭时 helper 可长期阻塞。 | 增加读请求超时（PeekNamedPipe/等待或 overlapped）与进程级自超时保护；或在 P0-3 明确文档化“仅 daemon 启动且硬超时兜底”并测试 stdin 不关闭/半开管道；补齐 `max_requests=1` 等契约测试。 |
| **P1-3** | `crates/daemon/src/uia_scheduler.rs:43–58,290–313,315–450`；`crates/uia-helper-protocol/src/lib.rs:15–21` | **并发/超时契约偏离与延迟风险**：外部硬上限 1 个 Helper（非原型 max_concurrent=2）；外部 stress 5 窗口查询 428–1101ms、总约 5.7s；软预算 1500ms 与硬超时 2000ms 余量在慢查询（>1126ms 历史观测）下偏紧；单并发会排队。 | 人工确认并写入 P0-3 契约：保留单并发（推荐，更安全/最小复杂度）或改为批准的 2；增加多窗口排队延迟与 timeout 边界测试（含接近 1500/2000ms 的查询）；保留有界队列/退避/熔断。 |
| **P1-4** | `crates/daemon/src/uia_scheduler.rs:219–260,436–439,886–905` | **终止/回收确认不足与 shutdown/job 句柄竞态**：超时后 `TerminateProcess` 返回值与 `WaitForSingleObject(250)` 结果未检查；失败可能留下活动的 Job 成员，`ActiveProcessLimit=1` 阻塞后续 spawn；`shutdown` 在 supervisor 可能仍持有 `job_handle` 时终止/关闭 Job；硬超时未计入 CreateProcess/Job 分配时间。 | 检查 `TerminateProcess`/Wait 结果；失败时 `TerminateJobObject` 或关闭/重建 Job 并记录；`shutdown` 采用 join/握手或让 supervisor 独占 Job 关闭；为 Job 创建/分配失败/终止失败加注入测试；超时从进程创建/resume 起算。 |
| **P1-5** | `crates/uia-helper/src/main.rs:151–174,236,255–263`；`crates/uia-helper-protocol/src/lib.rs:400–454`；`crates/uia-helper/src/uia.rs:201` | **边界校验不完整**：stdin 尾随字节未检查；`validate_for` 对 Ambiguous 未要求 error_code=None、对 Unresolved/HelperError/InvalidRequest 未检查 error_code 语义；`target_x` 未严格限定 monitor 内；helper `app_pid_before==0` 接受任意 after；tray 查询后不复核 class/PID；未在枚举前对无效 app 做 fail-fast。 | 协议/连接层拒绝尾部字节（或明确单帧关闭语义并测试）；收紧 `validate_for` 的错误码/边界组合并补单测；helper 要求 before/after PID 非 0 且一致、复验 tray class/PID、枚举前 `IsWindow(app)` 失败即返回。 |
| **P1-6** | 外部测试/验收日志（`target/p2c0_2_acceptance/`、`target/p2c0_2_evidence/`）；本阶段未重跑 | **验证覆盖缺口（不能只依赖外部日志签收）**：外部 `cargo_test` 33 passed/2 ignored 与验收覆盖 main_real/stress5/cache/ stub timeout-crash-malformed-missing/dedup/daemon exit-crash，但缺：10 分钟 P0 空闲、同 PID HWND 重用/缓存 PID 失效、零高度/超大 rect/伪造 target_x、尾随输入、Job 失败/受限环境、队列满/速率限制/熔断真实运行、Explorer 重启/多显示器/高 DPI/其他语言、长时间 soak。 | Batch C 建立独立 P0-3 门禁重新执行关键资源/安全/故障测试（不重跑历史全量 P2-A/B/CPU-1/2/3）；至少覆盖 10min idle、P0 预算、P2-B 语义、故障注入、并发/队列、helper 残留、模块/导入表审计。 |
| **P1-7** | `crates/daemon/src/uia.rs` 已删除；`crates/uia-helper/src/uia.rs`；`git show HEAD:crates/daemon/src/uia.rs` | **P2-B 未提交版 `uia.rs` 无独立备份，存在隐性回归风险**：git HEAD 只有 279 行 P1 评分版；被删除的 P2-B 改版（原工作区 +640/-139）不在 git/工作区，也无备份；当前 helper 中的解析器是唯一存活实现；P2-B 报告记录的 F-1（AppId stem 子串）等遗留风险在新实现中保留。 | 人工对照 P2-B 报告/测试与 P0-2 原型解析器确认 helper 版本无功能遗漏；保留 P2-B 报告/证据；P0-3 Batch A 复核 8 个解析测试及新增边界测试；不重写/恢复旧 `uia.rs` 文件；F-1 留待后续独立评审。 |
| **P1-8** | `crates/daemon/src/uia_scheduler.rs:112–117,135–147`；`crates/daemon/src/daemon.rs:162–263`；`crates/protocol/src/lib.rs:28–31` | **计时/溢出/启动路径健壮性**：scheduler 与缓存用 `SystemTime` 墙钟，系统时钟跳变可破坏冷却/退避/TTL/队列年龄；`RectI32` 的 `i32` 宽高/center 运算对极端 UIA rect 可能溢出（helper debug panic / release wrap）；helper 路径未校验哈希/签名/ACL。 | 调度内部计时改 `Instant`（缓存 TTL 可保留墙钟或记录单调基准）；矩形计算用 i64/saturating 并拒绝异常 rect；打包/发布门禁校验 helper 完整性/同目录/权限（可加哈希清单/ACL 检查）。 |

**P2 级观察（不阻断）**：

- `run_helper_process` 在等待 helper 退出后才读 stdout（固定 96B 小于管道缓冲，当前安全；若未来响应变大需边读边等或保持硬上限）。
- `helper_pid` 响应字段未与子进程 PID 比对；`cmd_uia_*` 诊断路径与生产 helper 共用二进制；`uia_lookup_enabled` 回滚开关未实现；`POST` 日志/隐私总体良好（无标题/exe/候选原文进入 daemon 日志）。
- 外部验收中 main_real idle Threads 在 5↔6 间变化（H 103–106，≤6），未超过 P0 线程预算，但长稳行为（supervisor 15s idle 退出后的线程稳定性）需在 10min gate 中观察。

---

## 7. 不能直接复用的代码及理由

### 7.1 P0-2 原型中不能直接并入产品的代码

| 代码 | 理由 |
| --- | --- |
| `experiments/p2c0_2-uia-helper-spike/src/protocol.rs`（LDUH v1 动态字符串协议） | 与外部固定 44/96 协议不兼容；若选外部骨架，动态字符串/16B 帧头/2048/4096 限制需要完整替换外部协议/helper/scheduler/daemon 校验，复杂度高；应作为实验证据而非产品代码 |
| `experiments/p2c0_2-uia-helper-spike/src/bin/helper_daemon.rs` | 是实验控制器（`WM_COPYDATA` 控制通道、`std::process::Command`、oneshot/reuse/persistent 模式、故障注入参数、自报资源路径/指标），不是正式 daemon 架构；不直接复用 |
| `experiments/p2c0_2-uia-helper-spike/src/bin/uia_helper.rs` 的调试部分 | 含 `--test-hang-ms/--test-delay-ms/--test-crash-after-read/...` 注入开关、多请求复用循环、自资源采样与 UIA DLL 路径返回，不应进入生产 helper；只移植其安全校验/故障测试思路 |
| P0-2 原型的 reuse/persistent 模式 | P0-2 实测推荐方案 A（one-shot）；外部已按 one-shot 设计；reuse/persistent 增加生命周期复杂度且 C 不推荐，直接弃用 |

### 7.2 外部实现中不能原样保留、必须修改的代码

| 代码 | 理由 |
| --- | --- |
| `crates/uia-helper/src/uia.rs:548–651`、`src/main.rs:131–149,325–334`、`daemon.rs:764–798` | Invoke CLI/InvokePattern/LegacyIAccessible 能力违反 Helper 最小权限；协议路径虽未调用，但不能作为生产 helper 能力保留；拆分为独立诊断工具或移除 |
| `crates/daemon/src/daemon.rs:165–171,185–194,238–263` | `CacheEntry` 无 PID；HWND 重用/跨进程缓存会错误复用旧目标；需增加 PID/身份字段及失效校验 |
| `crates/uia-helper-protocol/src/lib.rs:173–179,256–273,400–454` | 请求无目标身份；响应无匹配按钮 rect；Unique/error_code/monitor 边界校验不足；需协议升版/扩展字段和严格校验 |
| `crates/uia-helper/src/uia.rs:190–221,331–535` | `decide_tier` 仅查 `right>left && left<monitor_right-50`，无 bottom>top/宽高/center 校验；`lookup_protocol` 前后身份只靠 PID 局部检查；需补齐完整 rect 与身份校验 |
| `crates/uia-helper/src/main.rs:151–174,208–263` | 无读请求超时/自超时；deadline 起始点偏晚；`app_pid_before==0` 条件过宽；需修正 |
| `crates/daemon/src/uia_scheduler.rs:219–260,290–313,436–439,886–905` | 删除/回收确认不足、Job/关停竞态、并发上限 1 需契约确认；需修复/补测试后才能作为正式产品调度器 |
| `docs/P2_C_P0_2_UIA_HELPER_ARCHITECTURE_DESIGN.md` | 文档声称仅设计且“审核前不得进入实现”，与实际代码/验收产物不一致；协议/缓存/Invoke/并发契约与 P0-2 报告冲突；不能未修订即作为批准文档 |
| `git show HEAD:crates/daemon/src/uia.rs`（P1 评分版） | 不是 P2-B 唯一性解析版本；禁止用它恢复/覆盖现有逻辑（且本阶段按要求未恢复/删除任何文件） |
| 外部 `target/` 下的 `p2c0_2_acceptance`/`p2c0_2_evidence` 脚本与日志 | 仅作为外部遗留证据，不直接作为产品测试/签收依据；P0-3 应把必要门禁以自有测试落地并独立运行 |

---

## 8. 推荐保留的实现

**推荐保留外部实现作为 P0-3 骨架，并按下列方式合并原型已验证机制**：

| 保留项 | 处理方式 |
| --- | --- |
| `crates/uia-helper-protocol/` | 保留固定长度小端二进制、严格 magic/version/kind/enum 校验、3 个协议单测框架；**升级协议版本**补充 target PID/匹配按钮 rect/center、超时语义与错误码一致性校验；补充边界单测 |
| `crates/uia-helper/src/{main.rs,uia.rs,win.rs}` | 保留 raw `GetStdHandle`+`ReadFile/WriteFile` 管道、one-shot 退出、`ComGuard`、有界枚举/fail-closed、P2-B 三层解析与 8 测试；**修正**身份/rect 校验、输入自超时、`app_pid_before` 条件；**移除/拆分** Invoke CLI；保留真实 helper 进程测试 |
| `crates/daemon/src/uia_scheduler.rs` | 保留单个 lazy supervisor、pending 队列/过期/去重、负冷却、最小间隔/速率上限、指数退避/熔断、`CREATE_SUSPENDED`+Job `KILL_ON_JOB_CLOSE`+`ActiveProcessLimit=1`+handle list、严格 96B/退出码/`validate_for` 校验、F-2 时间戳守卫；**确认 max_concurrent=1 契约**（推荐保留单并发）并修复终止确认/Job 竞态/单调计时；补 fake helper/clock 单元测试与故障注入测试 |
| `crates/daemon/src/daemon.rs` | 保留 `target_for` 非阻塞 miss→`target_unresolved`、无中点回退、`rollback_event`、P2-B 缓存结构/TTL/64/布局失效、F-2 守卫、CLI proxy、`uia_scheduler::shutdown`；**增加**目标 PID/窗口身份传入与缓存 PID 失效 |
| `Cargo.toml` / `Cargo.lock` / `crates/daemon/Cargo.toml` / `main.rs` | 保留独立 helper crate workspace 与 daemon 移除 `windows`/UIA/COM 依赖的布局（daemon 仅依赖 pure protocol crate）；保留 `mod uia_scheduler`；P0-3 可增加 kill switch/配置（若评审要求） |
| P0-2 原型（保留为参考/证据） | 保留全部文件/报告/证据不删；移植其**目标 PID/title/exe 绑定、匹配按钮 rect 边界/中心校验、缓存 PID 字段、故障注入矩阵（E/F/H）与 180s/10min 资源采样方法**到 P0-3 测试/实现；不把其动态协议/控制器/多模式池直接并入产品 |
| 文档 | 保留两份既有报告（不覆盖）；P0-3 启动前由人工确认唯一契约（建议以本文 §10 基线与外部设计文档修订版作为实施依据；P0-2 spike 报告保持为实验证据） |

---

## 9. `uia.rs` 删除后的职责迁移情况

> **关键事实**：`git status` 的 `D crates/daemon/src/uia.rs` 相对 HEAD 删除的是 **HEAD 的 279 行 P1 评分版**（已备份 `snapshot/original_uia_at_HEAD.rs`）；P0-2/P2-B 期间的未提交改写版（原工作区 +640/-139，约 780 行）在外部删除前没有被 git/备份保存，工作区中已无独立副本；当前唯一存活实现是 `crates/uia-helper/src/uia.rs`。本阶段未恢复、未重写、未删除任何 `uia.rs`。

| 原 `uia.rs` 职责（P2-B 工作区版） | 迁移后位置 | 状态/差异 |
| --- | --- | --- |
| `Candidate`/`WindowInfo`/`Resolution`、`is_taskbar_app_button`、`appid_value`/`appid_matches_window`、`decide_tier`/`resolve_target`、`candidate_labels`/`resolution_error` | `crates/uia-helper/src/uia.rs:24–298` | **已迁移**（AppId→标题→process stem 唯一性规则保留；8 个解析测试 l.653–918 随迁/保留）。差异：`decide_tier` 未加入 P0-2 原型的 bottom>top/宽高上限/center 完整校验（见 P0-3） |
| `lookup_taskbar_button` / `ComGuard` / `CoInitializeEx` / `CoCreateInstance` / `FindAll` 枚举 / `ProcessImagePath` | `crates/uia-helper/src/uia.rs:146–154,331–533`；`crates/uia-helper/src/win.rs` | **已迁移**并加固为 `lookup_protocol`（有界元素/候选/字符串、属性读取失败 fail-closed、deadline 检查）；daemon 不再链接 COM/UIA |
| `invoke_taskbar_button` / `UiaInvokeResult`（诊断能力） | `crates/uia-helper/src/uia.rs:535–651`；helper `main.rs:131–149,325–334`；daemon `cmd_uia_invoke` proxy `daemon.rs:764–798` | **已迁移但不应保留在生产 helper**（见 P1-1）；协议路径不调用 Invoke |
| `uia_cache`/`CacheEntry`/`cache_get`/`cache_put`（布局/TTL/容量） | `crates/daemon/src/daemon.rs:162–263` | **留在 daemon**；新增 `cache_put_lookup_result`（query_start 守卫 F-2）与 3 个缓存测试；**仍无 PID**（需补） |
| `uia_inflight`/`spawn_uia_lookup`（每次 miss detached 线程，无超时） | `crates/daemon/src/uia_scheduler.rs`（supervisor/pending/pending_or_running/Job/超时） | **已替换**；daemon 源文件无 `spawn_uia_lookup` 残留（搜索确认）；旧 F-5 非 RAII inflight 问题由 supervisor 锁状态取代 |
| `target_for` 未命中异步触发 + `target_unresolved` + `rollback_event` | `crates/daemon/src/daemon.rs:265–320,432–439` | **已迁移/保留**；非阻塞入口、不回落中点、失败回滚与 P2-B 一致 |
| 诊断 CLI `uia-test`/`uia-invoke`（原在 daemon 内） | `crates/daemon/src/daemon.rs:764–798` + `main.rs:84–112` proxy → `lumen-uia-helper.exe` | **已迁出 daemon 代码**；但 helper 仍含 invoke 实现（P1-1） |
| P2-B F-1/F-2/F-3/F-4/F-5 风险 | — | F-2 由时间戳守卫缓解并加测试；F-5 由 scheduler 取代；F-1（AppId stem 子串）与 F-3/F-4 按 P2-B/外部设计文档仍保留为已知限制，需人工确认不扩大范围 |

**结论**：`uia.rs` 原有产品职责基本已被 `crates/uia-helper/src/uia.rs` + `uia_scheduler.rs` + daemon 缓存/代理接管，没有发现遗留调用点/死代码导致 daemon 仍链接 UIA；但 P2-B 未提交版没有独立备份，且迁移版未继承 P0-2 原型的全部安全强化（PID/rect/center），必须在 P0-3 补齐并人工确认。

---

## 10. P0-3 唯一实施基线

### 10.1 唯一基线声明（待人工批准）

**唯一 P0-3 实施基线 = 外部实现源码骨架（经本阶段审查与 §11 修正）**：

1. 协议：`crates/uia-helper-protocol`（固定长度小端二进制思路保留，升级为带目标身份/匹配矩形/超时语义的版本；具体常量/版本号在 Batch A 更新并写回契约文档）。
2. Helper：`crates/uia-helper`（one-shot、raw Win32 管道、独立 COM/UIA、P2-B 三层解析、有界 fail-closed 枚举）；移除生产 Invoke 能力，补输入/自超时与完整 rect/身份校验。
3. 调度：`crates/daemon/src/uia_scheduler.rs`（单 supervisor、硬上限 1 个活动 Helper、队列/去重/冷却/速率/退避/熔断、Job kill-on-close、严格响应校验、单调计时、可靠回收），daemon 缓存保留 TTL 60s/64/布局校验并增加 PID。
4. daemon：`daemon.rs` 非阻塞接入、`target_unresolved` 安全失败与 `rollback_event`、无中点回退、CLI proxy、无直接 UIA/COM 依赖；`main.rs`/Cargo 依赖布局保留。
5. P2-B 语义与历史保护：P2-B 解析/缓存/安全失败规则、Hook/协议/SnapshotHeader/cloak 握手、CPU 渲染改动、P0 预算文档保持不变；GPU/CPU-3 不重开。
6. P0-2 原型仅作参考/证据；不直接合并动态 LDUH 协议、控制器、多模式池；保留其安全强化与故障/资源验证方法作为 P0-3 门禁。

### 10.2 放行条件（CONDITIONAL READY 的条件）

在进入 P0-3 编码前/集成门禁前必须满足：

1. **人工确认**：接受“外部实现为骨架 + 本报告 §11 修正”作为唯一基线；更新/批准协议契约与外部设计文档（消解与 P0-2 spike 报告的 44/96 vs LDUH、max_concurrent1 vs 2、无 PID/rect 等冲突）。
2. **外部漂移处置**：确认外部并发实现来源合法、允许保留复用；冻结外部并发编辑（避免 P0-3 期间再次漂移）；保留本报告与快照/原 P0-2 报告不删除。
3. **P0/P1 修复前不得签收**：P0-2 身份/缓存 PID、P0-3 目标 rect/center、P1-1 Invoke 移除、P1-2 helper 自超时、P1-4 回收确认/Job 竞态必须在对应批次完成并有独立测试；外部验收日志不能替代 P0-3 独立门禁（尤其 10min idle）。

---

## 11. 分批任务和验证门禁

不混合架构变更与渲染优化；不改 Hook/通信协议/SnapshotHeader/cloak 握手/正式渲染器；每批独立验证、可独立回退。

### 批次 A：Protocol 完善 + Helper IPC/COM 生命周期 + Helper 独立测试

- 任务：
  - 定义协议 v2（或明确版本策略）：请求增加目标身份字段（至少 `target_pid`；如不传 title/exe，至少由 daemon 捕获/校验身份并回传窗口校验字段）；响应 Unique 增加匹配按钮 `rect`（含 center_x 校验）；明确 `Timeout` 或 `DeadlineExceeded` 映射；补齐 error_code/status/via 合法性、monitor/tray 边界、尾随输入策略；保持长度受限、整数安全、fail-closed。
  - Helper：补齐完整 rect 校验（`bottom>top`、宽高上限、center_x==target_x、monitor/tray 边界）、查询前后 `app_pid` 非 0 且一致、原目标 PID 绑定、tray class/PID 复核、枚举前无效窗口快速失败；保留 raw `GetStdHandle`+`ReadFile/WriteFile`、`ComGuard`、有界枚举、8 个 P2-B 解析测试；移除/拆分 `uia-invoke`/Invoke 代码出生产 helper；增加 stdin/自超时或明确由 daemon 约束并测试。
  - 测试：协议边界（magic/version/kind/flags/reserved/长度/枚举/整数/尾随/不可变式）、解析器边界（零高度/超大/越界 rect、AppId/标题/stem 唯一与歧义）、helper 进程测试（EOF/短/超长/非法/真实桌面 roundtrip、无 UIA on malformed 请求、无 stdout 污染、exit code 约定、无残留）。
- 门禁 A：`cargo test -p uia-helper-protocol -p uia-helper` 全部通过；真实 helper 进程测试通过；静态检查确认 helper 生产路径无 Invoke；代码审查通过。**不得**重跑历史 P2-A/B/CPU 全量测试。

### 批次 B：Scheduler 缓存 + in-flight 去重 + 进程池 + 超时/Job 回收 + Scheduler 单测

- 任务：
  - 缓存：`CacheEntry` 增加 PID/窗口身份指纹；`cache_entry_valid`/`cache_get`/`cache_put`/`cache_put_lookup_result` 校验 PID+布局+TTL；保持 TTL60s/64/最旧淘汰/只缓存 Unique/光标快速路径; 保留 F-2 时间戳守卫。
  - 调度：确认并记录 `max_concurrent=1`（或批准的配置）硬限制；保持 pending≤8、5s 过期、hwnd 去重、负冷却、100ms 最小间隔、20/10s 速率、失败退避、熔断；内部计时改单调 `Instant`；修复终止确认（检查 `TerminateProcess`/Wait，失败时 `TerminateJobObject`/重建 Job）、shutdown/job 关断竞态、CreateProcess/Job 失败路径、helper 路径校验/完整性。
  - 测试：注入 fake helper/clock 的 scheduler 单元/集成测试：同 hwnd 去重、队列满/过期、冷却/速率/退避/熔断/半开、超时强杀+回收、崩溃/非 0/短响应/超长响应/错 req_id/无效 Unique（零高度/超中心/越界 rect）/布局变化/app PID 变化/缓存 PID 失效/缓存新于查询、Job 创建/分配/终止失败、shutdown 有界 join；确认无死锁/无无限 spawn/无句柄泄漏。
- 门禁 B：scheduler/cache 测试全部通过；故障注入每一路径 daemon 不崩溃、不写错误缓存、不残留 Helper/句柄；无 `spawn_uia_lookup` 遗留引用；`cache_put_lookup_result` 竞态测试通过。

### 批次 C：daemon 异步接入 + 移除 daemon UIA/COM 依赖 + P2-B 回归 + 故障/资源门禁

- 任务：
  - daemon 接入：事件入口/`open_snapshot` 的目标 PID/窗口身份传入 `PendingRequest`/Request；`target_for` 保持非阻塞 miss→`target_unresolved`、无中点回退、`rollback_event`；`apply_outcome` 校验原目标身份未变才缓存/使用；`shutdown` 生命周期收口；可选补 kill switch。
  - 依赖与二进制：确认 daemon Cargo 无 `windows`/UIA/COM features、仅依赖 pure protocol；`cargo tree` 与二进制导入/字符串审计无 UIA；helper 独立同目录部署。
  - 回归与门禁（**独立重跑关键门禁，不重跑历史全量 P2-A/B/CPU-1/2/3**）：
    1. P2-B 回归：8+ 解析测试、cache/TTL/layout/PID 测试、真实桌面 Notepad/Explorer/test-app（Unique via appid、Ambig/NotFound 无 target、首次 target_unresolved 无动画、后续 cache hit、restore/minimize/cloak=0）。
    2. 故障矩阵：helper 挂起超时、崩溃、畸形/错 req_id/无效 Unique、缺失、Job 创建/分配失败、daemon 正常退出/强杀时活动 helper、队列满/速率/熔断；全部 daemon 存活、安全失败、无孤儿。
    3. 资源门禁（P0 预算）：daemon 触发 UIA 前后/空闲 10 分钟后 Handle≤120、Threads≤6、PWS≤15MB、PB≤20MB、CPU≤0.1% 单核、无 UIA Runtime DLL（daemon 模块列表）、helper 峰值与生命周期单独记录、helper 退出后无残留；建议补 180s/600s idle 采样。
    4. 并发/延迟门禁：多窗口（至少 2/5 窗口）正确对应、最大并发 Helper=1（或批准值）、队列有界；记录延迟分布（软 1500/硬 2000ms 余量与慢查询边界）。
    5. 安全门禁：无 Invoke 可从 daemon/协议触发；无尾随/超长输入越界；拒绝异常 rect/身份；日志无窗口标题/exe/候选名隐私泄露；helper 路径/权限/完整性清单。
- 门禁 C：上述全部通过并人工审核；`cargo test --workspace --offline` 通过（仅作为回归，不作为历史全量性能测试）；工作区变更与报告经人工确认后才允许按流程提交（本阶段不提交）。

---

## 12. Git 改动及文件哈希保护结果

### 12.1 本阶段操作保护

- 只新增：`docs/P2_C_P0_2_1_WORKSPACE_DRIFT_AND_ARCHITECTURE_RECONCILIATION.md`（本报告）、`target/p2c_p0_2_1_evidence/`（快照/脚本/清单，gitignored）。
- 未执行：`git reset`、`git checkout` 覆盖、`git clean`、`git stash`、删除/重命名/覆盖任何现有文件、commit、push；未恢复或重写 `uia.rs`；未修复现有 Helper 实现；未修改 P0 budget；未运行历史全量测试。
- `git status` 中产品源码/文档/外部漂移内容在本阶段期间保持不变：`verification_summary.json` 显示 46 条快照条目 `changed_since_snapshot=[]`、`source_changed_since_snapshot=[]`（复核时间 2026-12-26 12:10:17）。

### 12.2 关键哈希（快照/复核）

| 文件 | 当前 SHA256 | 对照 |
| --- | --- | --- |
| `crates/daemon/src/render.rs` | `3C897997FDA7DF46DEDA0D9EF16F18430ACDE55299BD2EBD89ECCAC79531933F` | 与 P0-2 baseline_manifest 相同（历史 CPU-1/2 等保留） |
| `crates/hook/src/lib.rs` | `DBD5648AFE7EB05E0DB5FE81067378429913964BB34D931A32AEABC2F991D93F` | 与 P0-2 baseline_manifest 相同 |
| `docs/P0_PERFORMANCE_BUDGET.md` | `3852FFD6242D071E5A70540413EC7E3EC10080F7399F44FB75A12696975F24B1` | 与 P0-2 baseline_manifest 相同（未修改） |
| `docs/P2_B_TASKBAR_TARGETING_REPORT.md` | `8CDBF0DF1885FB02FE4B854051BD157E91F5909DEA5EC1DF76DBA57B0645D189` | 相同 |
| `docs/P2_C_P0_1_UIA_IDLE_RESOURCE_REMEDIATION.md` | `4756D44779924F8A5E38A707FEA14A831D28B9BFC40A7F4704AF173A4D42D55D` | 相同 |
| `docs/P2_C_CPU_FINAL_PERFORMANCE_AND_ACCEPTANCE_REPORT.md` | `94B409A7853686747C0084CBB086C9A5B394DBDA4817239A384A4561E4B98C58` | 相同 |
| `docs/P2_C1_B2_RESOURCE_ROOT_CAUSE_AND_ROUTE_DECISION.md` | `499F9ACCC6FD4746EEE74BA5FB2811F3FE2AF1912AEA1EBCA11FF94A80DC2E75` | 相同 |
| `docs/P2_C_P0_2_UIA_HELPER_ARCHITECTURE_AND_SPIKE.md` | `9C5A9A69F9A78017...`（完整见 key_sha256.csv） | 本阶段未修改 |
| `experiments/p2c0_2-uia-helper-spike/` 7 文件 | 全部同 baseline_manifest | P0-2 原型完整 |
| `crates/daemon/src/daemon.rs` | `CF088CDE971F83C76C63AD2CB093BDAFDBF18B71CF7ED8BFAAA766A11F0683FC` | 与 11:41 baseline_manifest 的 `95EBC906...` 不同（外部在 11:44:51 继续修改；已快照） |
| `crates/daemon/src/uia_scheduler.rs` | `D5B541FB2CB74F306FA6F7AEC5FE1B2C48F61AA2076FEF0A1DB4F515AA80EEFB` | 外部新增 |
| `crates/uia-helper-protocol/src/lib.rs` | `92DD90482FEB8FCC14942886528E2F7540222699CEC3DF2CEBDD5DE0E5B54C72` | 外部新增 |
| `crates/uia-helper/src/main.rs` / `uia.rs` / `win.rs` | `B76BEBA4...` / `43E0758C...` / `3ADC0B37...` | 外部新增 |
| `crates/daemon/src/uia.rs` | 不存在（HEAD blob SHA `1A2417F223960232...`；原 HEAD 版本备份见 `snapshot/original_uia_at_HEAD.rs`，SHA `A1B44CB3...`） | 删除事实已记录 |
| `target/release/lumendockd.exe` | `3575FF4FD1D55FF2823BFB8D0276886BFEF7FE7954F80B5FB4FA7FC092659056` | 与 P0-2 baseline `B60AFCA5...` 不同（外部重建 11:54:29） |
| `target/release/lumen_hook.dll` | `D05E55164859736AFC5154F358DA9C371FE8600CEE6D6D0CD08567AE204D57C3` | 与 P0-2 baseline `AB9DAAD2...` 不同（外部重建 11:45:55） |
| `target/release/lumen-test-app.exe` | `97FFD27A7EE7F67143C4A04A3C6ADC4C35384A8C7746112737A797E2904DE52D` | 与 P0-2 baseline `3B6AECE8...` 不同（外部重建 11:45:53） |

- 完整 46 条哈希（含外部全部漂移文件、原型文件、证据文件）见 `target/p2c_p0_2_1_evidence/snapshot/key_sha256.csv`；漂移文件创建/修改时间见 `drift_metadata.csv`；完整 tracked diff 备份 `git_diff_tracked.patch`（111314 B）；untracked 45 文件压缩备份 `untracked_snapshot.zip`（374651 B）。
- 外部 `target/p2c0_2_acceptance`/`target/p2c0_2_evidence` 产物清单（114 文件）与哈希记录在 `external_artifacts_manifest.csv`；本阶段未修改这些文件。
- **无外部 commit/push**；未发生历史文件删除/覆盖（除外部已发生的 `uia.rs` 删除，已记录并由 `git diff` 可审计）。

---

## 13. 最终判定

# CONDITIONAL READY

**判定理由**：

- 可以形成唯一可信 P0-3 基线的部分：外部实现的 crate 划分、固定二进制协议思路、one-shot Helper、raw Win32 管道、独立 COM/UIA、严格有界解析、单并发有界 supervisor、Job Object 回收、daemon 非阻塞接入、缓存/TTL/F-2 守卫、daemon 移除 UIA/COM 依赖，以及外部遗留的 33 项单测通过和真实桌面验收资源数据（daemon H≤106、无 UIA DLL、helper 回收、故障恢复、P2-B target_x=693/165）均支持复用；P0-2 原型与历史 P2-A/B/CPU/P0-1 改动完整保留。
- 不能给 READY FOR P0-3 的原因：外部漂移来源/授权无法确认，且外部固定协议与 P0-2 已验收原型/报告存在未裁决冲突；P0-2/P0-3（身份/PID 缓存、匹配 rect/center）与 P1（Invoke 权限、自超时、回收竞态、测试覆盖、P2-B 未提交文件无备份）必须在人工批准基线后由 P0-3 批次 A/B/C 修复并独立验证。
- 不给 NO-GO 的原因：未发现无法修复的架构性阻断；外部骨架与外部验收证据表明资源预算、无 UIA 隔离、P2-B 语义与故障恢复可实现；修复路径已明确且可分批独立回退。
- 满足 §10.2 条件并完成 §11 门禁后，P0-3 可转为 PASS/正式验收；在此之前保持 **CONDITIONAL READY**。

（报告完；本阶段停止，等待人工审核。）
