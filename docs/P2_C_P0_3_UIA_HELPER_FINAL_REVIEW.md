# P2-C-P0-3：UIA Helper 独立最终复审与证据核验报告（收敛后更新）

> 日期：2026-12-26  
> 仓库：`G:\Github-Warehouse\Lumen Dock`  
> Git 基线：`main` @ `7b3fda92e8be88ec36ccdc1045186f5e2ea045be`（与 `origin/main` 同步，0 ahead / 0 behind；未 commit、未 push）  
> 审计对象：P2-C-P0-3 最终收敛状态（原 P0-3 冻结快照 `target/p2c_p0_3_evidence/manifest.json` 13:48:08 + 已审查并收敛的外部质量整改）；最终证据：`target/p2c_p0_3_final_evidence/`  
> 本报告更新历史：2026-12-26 19:38 版曾记录“P0-3 冻结快照 CONDITIONAL PASS、当前工作区因审计期间外部并发写入 FAIL/NO-GO”。本轮在外部 Codex 进程退出、唯一写入者确认后完成收敛复审与定点验证，当前工作区已重新冻结，故更新本报告的当前状态与最终判定。

---

## 1. 审计范围

- 只读核对原 P0-3 证据：`target/p2c_p0_3_evidence/manifest.json`（219 项）、`final_hashes.json`（22 项）、`current_hashes_pre_edit.json`（9 项）、`logs/*.exit`、`results/p0_10min.json` 与全部功能证据 JSON。
- 审计外部质量整改：对 14 个 tracked diff 文件、`uia_scheduler.rs`/`uia.rs` 及新增文档逐项审查；以原 P0-3 tracked 快照（由 `diff_tracked.patch` 在仓库外临时目录重建）为参照逐文件比对。
- 环境与写入者确认：核查 Codex/ChatGPT/node_repl/cargo/rustc/python 进程、命令行、父进程及最近写入时间；确认外部写入结束且无其他写入者后建立 `target/p2c_p0_3_final_evidence/snapshot/workspace_before.zip`（258 文件、3,176,831 B）与 `sha256_workspace_before.csv`。
- 验证：执行 fmt 检查、受影响 crate 定向测试、最终 Release 构建与真实 `uia-test` 冒烟；未重跑完整 `cargo test --workspace`、完整 P2-B E2E、完整 10 分钟资源采样、完整故障矩阵、GPU/Hook/渲染性能验证；未启动其他 Agent、未进入 P0-4。
- 限制遵守：未 commit/push/reset/checkout/stash/clean；未覆盖或删除原 P0-3 证据；本轮未修改产品源码；仅更新本报告并新增最终交付报告及新证据目录。

---

## 2. 外部并发漂移的发现、确认与处置

### 2.1 阶段 A 确认结果

- 2026-12-26 19:42 检查时，`codex.exe` PID 13604（父 `ChatGPT.exe` PID 30120，子 `node_repl.exe` 11744/28900/23092）仍在运行；源码最后写入 19:36:33，外部质量产物 `target/p2c_v2_quality/` 最后写入 19:37:14，`.codex/logs_2.sqlite-wal` 19:40:45 仍有更新。因无法安全确认唯一写入者，本轮先停止并报告，未修改任何文件。
- 19:47 复查：PID 13604 及全部 `node_repl` 子进程已退出；系统中仅剩本会话自身的 PowerShell、`agy-meme` 插件 Python（PID 14512，非仓库写入者）及空闲 `codex-windows-sandbox-service.exe`。源码自 19:36:33 起无新写入，外部产物自 19:37:14 起无变化。确认外部 Codex 任务已结束、当前无其他写入者。
- 19:48 建立当前工作区快照与 SHA256 清单（258 文件），并比对原 P0-3 `final_hashes.json`：Cargo.lock/Cargo.toml/daemon Cargo.toml/helper Cargo.toml/helper main+win+tests/helper-protocol Cargo+lib/两份外部文档/两份脚本等 13 项保持原快照哈希；9 项变化（见 §2.2），另 `protocol/src/lib.rs`、`test-app/src/main.rs` 被改写（不在 `final_hashes` 或原快照未修改）。

### 2.2 外部改动清单与处置

| 文件 | 外部改动性质 | 处置 | 理由 |
| :--- | :--- | :--- | :--- |
| `crates/daemon/src/capture.rs` | 纯 rustfmt（+53/-10） | 保留 | 无逻辑变化；参与统一 fmt 门禁 |
| `crates/daemon/src/daemon.rs` | rustfmt + clippy（`type EventSender`、`CacheWrite` 结构体重构内部缓存写入参数、移除未使用导入、`c""` 字面量、格式整理） | 保留 | `CacheWrite` 字段/顺序与 `cache_put_lookup_result` 语义逐项一致；F-2 防覆盖、TTL 60s/64、单调时钟、rollback/shutdown 不变 |
| `crates/daemon/src/main.rs` | 纯 rustfmt | 保留 | CLI 行为不变；无逻辑变化 |
| `crates/daemon/src/render.rs` | rustfmt + clippy（`is_multiple_of`、测试类型别名、`as_chunks` 仅测试、bench 格式串内联常量、未使用 `HDC` 移除） | 保留 | CPU-1 光栅生产逻辑与字节级 oracle 测试未变；仅 Python/数学等价改写与格式整理 |
| `crates/daemon/src/uia_scheduler.rs` | clippy（`CacheWrite` 调用适配、`LiveIdentity` 结构体重构 `response_identity_matches`、`rate_wait.clamp(1,100)`、`is_empty`） | 保留 | 并发上限 2、Job、2000ms 超时、shutdown、身份复核与缓存写入逻辑逐项等价；单测同步更新并通过 |
| `crates/daemon/src/win.rs` | rustfmt + clippy（移除未使用导入、`map(get_window_pid)`、`c"LoadLibraryW"`、显式 `transmute` 类型） | 保留 | 行为等价；`get_process_creation_time` 与 `find_taskbar_for_rect` 未改变语义 |
| `crates/geometry/src/lib.rs` | 纯 rustfmt（PI 行未改） | 保留 | `PI = std::f32::consts::PI` 与 `3.14159265f32` 位型均为 `0x40490FDB`；无额外修改 |
| `crates/hook/src/lib.rs` | rustfmt + clippy（未使用导入移除、`BOOL`→`Bool` 别名、`SharedSection` 无 Drop 的 `mem::forget` 移除、`SnapshotHeader` 结构体字面量等价构造、折叠 if、`GetProcAddress` 去冗余转换） | 保留 | 无 `impl Drop for SharedSection`，移除 `mem::forget` 无副作用；`SnapshotHeader` 字段赋值等价；cloak/uncloak/Done 握手与 hook 安装逻辑未变 |
| `crates/protocol/src/lib.rs` | **纯 rustfmt**（仅 `RectI32` 构造函数/方法换行，无字段/常量/布局变化） | 保留并说明 | 为使全局 `cargo fmt --check` 通过；SnapshotHeader/协议常量/wire 布局完全未变；不属于功能修改 |
| `crates/test-app/src/main.rs` | **纯 rustfmt**（仅换行/格式） | 保留并说明 | 测试辅助程序，无逻辑/窗口行为变化；不属于功能修改 |
| `crates/uia-helper/src/uia.rs` | clippy（`WinHwnd(tray_hwnd)` 去除同类型指针 cast） | 保留 | 同一指针类型，行为等价；P2-B 解析与身份/矩形校验未变 |
| `Cargo.lock`、`Cargo.toml`、`crates/daemon/Cargo.toml`、`scripts/e2e_test.py`、`crates/daemon/src/uia.rs`（删除） | 原 P0-3 快照内容，未被外部质量整改修改 | 保留 | 哈希与 P0-3 `final_hashes` 一致 |

- 外部质量任务本身未产生任何 P0/P1 产品缺陷；本轮未发现需要额外最小修复的源码问题，故未修改任何产品源码。
- 原 P0-3 证据 `target/p2c_p0_3_evidence/` 未覆盖、未删除；外部质量目录 `target/p2c_v2_quality/` 保留为历史证据，仅复用其结果并记录来源。

---

## 3. 源码核对结果（最终状态）

- **Protocol**（哈希与 P0-3 快照一致：`crates/uia-helper-protocol/src/lib.rs` `b1d1c258...`）：56B/136B、magic/version/kind、flags/reserved=0、request_id/hwnd/pid/create_time、deadline 100..=1800、helper_pid/tray_pid≠0、layout/button_rect（8..=1024、tray/monitor 包含、center_x==target_x 使用 i64）、状态/via/error_code 一致性校验均未变；4 个协议单测通过。
- **Helper**（`main.rs`/`win.rs`/`tests` 与 P0-3 快照一致；`uia.rs` 仅一处等价 cast 简化）：raw 管道 IPC、1500ms stdin 超时、尾随/截断/EOF 退出码、MTA COM + ComGuard、CUIAutomation8→CUIAutomation、查询前后 PID+create_time 身份与 tray 类/rect/pid/创建时间/monitor 复核、P2-B AppId→Title→ProcessStem 唯一性、Ambiguous/Unresolved 无 target_x、4096/512/1024 上限与 BSTR 有界转换、无 InvokePattern/LegacyIAccessible/uia-invoke 均保持。
- **Scheduler**：并发上限 `MAX_CONCURRENT_HELPERS=2`；每请求独立 Job（`KILL_ON_JOB_CLOSE` + `ActiveProcessLimit=1`）；`CREATE_SUSPENDED` + 仅 stdin/stdout/NUL 句柄白名单 + `AssignProcessToJobObject` 后 `ResumeThread`；2000ms 硬超时、`TerminateJobObject` 回退 `TerminateProcess`、250ms 有界 reap；`shutdown` 终态 + Condvar 等待；去重/负冷却/队列 8/5s 过期/100ms 间隔/20 次每 10s/退避 500→5000ms/熔断 30s→300s；`helper_executable_path` 同目录/常规文件/精确文件名；`RawOutcome::into_outcome` 校验长度/decode/`validate_for`/helper_pid/退出码；仅 `Unique` 写缓存且写前 `response_identity_matches` 复核 tray hwnd/rect/pid 与 app hwnd/pid/create_time。`LiveIdentity`/`clamp`/`CacheWrite` 重构均为等价改写。
- **daemon**：`Cargo.toml` 无 `windows`/COM/UIA features；`main.rs` 无 `uia-invoke`；`target_for` 捕获目标 PID+create_time，任一为 0 返回 `target_identity_unavailable`；缓存 miss 非阻塞入队并立即 `target_unresolved`，无 960 回退；`rollback_event` 执行 uncloak 等待、transitions 恢复、done 信号；缓存 TTL 60s/容量 64、PID/create_time/taskbar_hwnd/taskbar_rect 失效、F-2 防覆盖、daemon 与 scheduler 共用 `monotonic_now_ms()`；`run_daemon` 退出尾部调用 `uia_scheduler::shutdown()`；`uia-test` 仅转发独立 Helper。
- **保护边界**：`protocol` 仅 `RectI32` 格式变化，SnapshotHeader 定义与布局未变；`hook` 中 `SnapshotHeader` 赋值等价、cloak/uncloak/Done 握手代码路径未变；`render` 无 CPU-1 算法改动；GPU Spike 目录未改动；`geometry` PI 位级等价（`0x40490FDB`），未因历史报告错误描述额外修改。
- 详细逐文件差异与最终哈希见 `docs/P2_C_P0_3_FINAL_DELIVERY_REPORT.md` 与 `target/p2c_p0_3_final_evidence/`。

---

## 4. 证据核对结果

### 4.1 原 P0-3 冻结证据（未改动）

- `manifest.json`：219 项中 218 项哈希匹配；唯一不匹配仍为 `logs/finalize_evidence.log`（manifest 2406B/`ed5633dc...` vs 实际 440B/`4e970298...` 自引用截断日志）。原证据保持原状，未覆盖。
- `key_files` 7 项全部匹配：P0-3 报告 `cedd5eed...`、外部旧报告 `36ff9f09...`/`15c50c9a...`、原 Release 二进制 `1e226fd2...`/`848f0b26...`/`d05e5516...`/`97ffd27a...`。
- `final_hashes.json` 22 项：当前最终源码与 P0-3 快照 13 项相同、9 项因已审查并保留的外部质量整改而变化（见 §2.2 与交付报告差异表）。
- 原测试/功能证据有效：`cargo_test_workspace.log` 47 passed/0 failed/2 ignored；`v2_smoke`、`v2_timeout_smoke`、`v2_fault_matrix` 7/7、`ambiguous_path`、`concurrency_cap` max_concurrent=2、`e2e_appmsg10` 10/10、`e2e_syscommand3` 3/3、`uia_test_shell_tray`、`layout_check`、静态扫描均与实现报告一致。

### 4.2 最终证据与外部质量结果

- 新证据目录：`target/p2c_p0_3_final_evidence/`（快照 ZIP/CSV、git 状态与 diff、定点验证日志与退出码、最终 Release 哈希与静态扫描）。
- 复用外部质量结果：`target/p2c_v2_quality/logs/fmt_after.exit=0`、`clippy_after.exit=0`（`cargo clippy --workspace --all-targets --all-features -- -D warnings`）、`test_after.exit=0`（workspace 47 passed/0 failed/2 ignored）、`build_release_after.exit=0`；其执行源码与当前最终源码时间/哈希一致（源码最后修改 19:36:33，外部构建 19:37:06）。
- 本轮独立执行的定点验证全部通过（详见 §6 与交付报告）。
- 报告小瑕疵仍记录但不影响判定：P0-3 实现报告 §9 写 36 项（当时 `status_short_final` 为 37；当前为 41 含两份复审/交付文档）；摘要“4 类缺口”vs §3 七行；“uia-test”热查询报告写 67.83ms，原 `uia_test_shell_tray.txt` 为 72.73ms；`concurrency_cap` 限流日志仅 2 条；`resource_final.py` 尾部 `NameError` 导致原 exit 1（数据经独立验证）。原实现报告不修改，以保持 manifest key_file 哈希。

---

## 5. 安全边界、资源门禁与 fmt 复核

### 5.1 安全边界（最终源码）

- Helper PID 与目标窗口 PID/创建时间绑定：`RawOutcome` 校验 `helper_pid == spawn pid`；请求/响应/helper 前后/daemon 缓存均校验 PID+create_time；`target_for` 在身份不可得时 fail-closed。PASS。
- 协议边界：精确 56/136、长度/字段/尾随字节/错误码一致性；Scheduler 上限 137B 并拒绝短/长/解码/校验失败。PASS。
- Rect/center/button：宽高 8..=1024、位于 tray/monitor、center_x==target_x（i64）、非 Unique 清零几何。PASS。
- Ambiguous/Unresolved 安全失败不缓存：`Negative` 仅写 1s 负冷却，不写缓存；`ambiguous_path` 0 动画/0 UIA_RESOLVED/3 target_unresolved/cloak=0。PASS。
- Scheduler 超时/Job/回收：并发≤2、每请求 Job、2000ms、TerminateJobObject+reap、shutdown；原超时/故障/并发证据有效；本轮定向测试通过。PASS。
- daemon 退出杀 Helper：`run_daemon` 尾部 `shutdown()` + KillOnJobClose；原 daemon_exit_active/daemon_kill_active 证据有效。PASS。
- 缓存失效：TTL 60s/64、PID/create_time/layout、F-2 防覆盖；`lumendockd` 缓存/scheduler 单测本轮 20 passed（2 ignored）。PASS。
- 残余：`cancel_lookup` 未接热路径；Helper 路径无签名/哈希/ACL；无配置 kill switch；窄右侧任务栏可能被 `tray_rect_valid` 拒绝；`force_unresolved` 极端布局回退 fail-closed；`scripts/explorer_test.py` 仍引用 `uia-invoke`（历史未运行脚本）。

### 5.2 资源门禁（复用原 P0-3 数据并明确限制）

- 原 600s 等待 + 正式 60s×1s 数据（原冻结二进制 `1e226fd2...`）独立复核：正式 60s Handles 109、Threads 4、PB 1.426MB、PDH PWS 0.742MB、CPU 全 0.0%、GDI0/USER4、I/O 首尾一致；600s 等待 mean CPU 0.00262%，唯一非零样本 591.001s（0.0157s 单 tick，1.57%）；Helper 峰 H189/T9/PB2.637MB、寿命 93.3ms、exit0、无残留；全阶段 `uia_modules=[]`。
- **限制**：本轮未重跑 10 分钟采样；上述数值直接对应 P0-3 冻结快照二进制，非最终 19:37 二进制实测。外部整改未改变进程/Job/超时/缓存/资源生命周期（已逐项复核），故按阶段规则复用；最终二进制的资源预算推断依赖该无生命周期差异结论，若需正式最终二进制资源认证需另行采样。

### 5.3 fmt 与 clippy

- 原 P0-3 快照 9 个漂移文件在 HEAD 基线即存在漂移；外部质量整改已对全部文件执行 rustfmt，并修复 clippy 项；本轮 `cargo fmt --all -- --check` exit 0，外部 `clippy_after` exit 0。本轮未新增批量格式化操作，仅验证既有整改结果。

---

## 6. 最终验证结果（实际执行）

| 命令 | 退出码 | 结果 |
| :--- | ---: | :--- |
| `cargo fmt --all -- --check` | 0 | 全部 Rust 文件 fmt 清洁 |
| `cargo test -p lumendockd` | 0 | 20 passed / 0 failed / 2 ignored（含 scheduler 9、cache 3、render 字节 oracle） |
| `cargo test -p uia-helper` | 0 | 10 单元 + 8 进程/真实桌面集成 passed |
| `cargo test -p uia-helper-protocol` | 0 | 4 passed |
| `cargo test -p lumen-geometry` | 0 | 5 passed |
| `cargo build --release --workspace` | 0 | 最终源码 up-to-date；Release 二进制位于 `target/release/`（构建时间 19:37:02–19:37:06） |
| `target/release/lumendockd.exe uia-test --class Shell_TrayWnd` | 0 | 真实任务栏 `target_x=Some(165)`、`button_rect=(143,1032,187,1080)`、`outcome=unique via=Some("appid")`（154.53ms）；`UIA_WARM` 100.05ms |
| 二进制静态扫描（最终二进制） | 0 | daemon 无 `uiautomationcore.dll`/`UiaManager.dll`/COM/UIA/Invoke；helper 含 `CoCreateInstance`/`CoInitializeEx`，无 Invoke/uia-invoke |

- 复用外部质量结果：`clippy_after`（workspace all-targets all-features `-D warnings`）exit 0；`test_after` workspace 47 passed/0 failed/2 ignored；`build_release_after` exit 0。
- 未执行：完整 `cargo test --workspace` 重跑、P2-B E2E、完整 10 分钟资源采样、完整故障矩阵、GPU/Hook/渲染性能项目（按阶段限制）。

---

## 7. NOT VERIFIED 与遗留风险

| 项目 | 状态/影响 |
| :--- | :--- |
| 真实 UIA Provider 永久挂起 | 仅挂起替身 Helper 验证进程级 2s Job 超时；真实 Provider 内阻塞未实测，依赖进程级终止路径 |
| Explorer 重启自动重注入与 20 次重启 | 当前 daemon 未实现 `TaskbarCreated` 自动重注入；开发机禁止杀 Explorer |
| 10,000 次动画 soak | 本轮仅 10/3 次 E2E 历史证据与单元测试；长期句柄/内存增长未证明 |
| 8 小时空闲 soak | 仅 10 分钟原快照采样；长期漂移未证明 |
| 真实 ETW 定时器/磁盘轨迹 | 非管理员无法启动 ETW |
| 多显示器/高 DPI/非 zh-CN/自动隐藏/顶部/侧边任务栏 | 当前 96 DPI 单屏底部任务栏；相关坐标/布局未验证 |
| 受限/嵌套 Job、受限令牌、Job 分配失败注入 | 仅验证正常 Job 与超时/强杀回收；assign 失败路径未实测（代码 fail-closed） |
| daemon 专用 GPU Engine 逐秒 0% | 未逐秒采集；仅模块/静态扫描 |
| Helper 逐实例模块并集完整性 | 短生命周期实例 `modules_union=[]`；daemon 无 UIA DLL 已独立证明 |
| 最终 Release 二进制资源采样 | 未重跑 10 分钟；资源数据复用原冻结二进制，最终二进制仅做定向测试/uia-test 冒烟 |
| 完整 P2-B E2E / 故障矩阵在新最终二进制上 | 未重跑；原证据对应冻结二进制；本轮定点测试/uia-test 通过，外部改动经审查为等价格式化/clippy |
| `cargo clippy -- -D warnings` | 本轮未重跑；复用外部 `clippy_after` exit 0（同一源码状态） |

---

## 8. 最终判定

**最终判定：CONDITIONAL PASS**

- 通过：当前最终源码已完成外部并发漂移审查与收敛；无 P0/P1 产品缺陷；Protocol/Helper/Scheduler/daemon 安全边界保持；fmt exit 0、外部 clippy exit 0、定向 crate 测试全部通过、最终 Release 二进制与最终源码一致；真实 `uia-test` 通过；原 P0-3 冻结快照核心功能/安全/资源证据有效且已明确区分复用范围。
- 条件：上表 NOT VERIFIED 长稳/环境项仍不得视为 PASS；最终 Release 二进制未重新采样 10 分钟资源（复用原冻结快照数据，无资源生命周期变化）；原 P0-3 证据的 `finalize_evidence.log` 自引用哈希、`resource_final.py` exit 1 及实现报告若干文字小瑕疵保留为历史记录（不修改原证据）。

---

## 9. Git 状态与最终证据

- 分支 `main`；HEAD `7b3fda92e8be88ec36ccdc1045186f5e2ea045be`；`origin/main` 同 SHA；0 ahead / 0 behind；未 commit/push/reset/checkout/stash/clean。
- 最终 `git status --short`：42 项（14 tracked 修改/删除 + 28 untracked，含本报告与最终交付报告）；`git diff --stat`：14 files changed, 2832 insertions(+), 783 deletions(-)。
- 原 P0-3 证据 `target/p2c_p0_3_evidence/` 保持 219 项不变；新增最终证据 `target/p2c_p0_3_final_evidence/`；外部质量证据 `target/p2c_v2_quality/` 保留。
- 最终源码、二进制、文档哈希及完整处置清单见 `docs/P2_C_P0_3_FINAL_DELIVERY_REPORT.md` 与 `target/p2c_p0_3_final_evidence/results/`。
