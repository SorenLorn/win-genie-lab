# P2-C-P0-3：最终收敛与一次性交付报告

> **日期**：2026-12-26
> **仓库**：`G:\Github-Warehouse\Lumen Dock`
> **Git 基线**：`main` @ `7b3fda92e8be88ec36ccdc1045186f5e2ea045be`（与 `origin/main` 同步，0 ahead / 0 behind；未 commit、未 push）
> **最终证据目录**：`target/p2c_p0_3_final_evidence/`（新增；原 `target/p2c_p0_3_evidence/` 未覆盖/未删除）
> **外部质量证据**：`target/p2c_v2_quality/`（历史保留，已审查并复用有效结果）

## 摘要

> **最终判定：CONDITIONAL PASS**
> 核心功能、安全边界、构建与定点验证全部通过；保留明确披露的 NOT VERIFIED 长稳/环境项及原 P0 资源数据复用限制；无未解决 P0/P1 缺陷。

## 目录

- [1. 最终 Git 基线与工作区状态](#1-最终-git-基线与工作区状态)
- [2. 外部并发漂移完整处置清单](#2-外部并发漂移完整处置清单)
- [3. 保留、修复、放弃的修改及理由](#3-保留修复放弃的修改及理由)
- [4. 最终源码与 P0-3 冻结快照的差异](#4-最终源码与-p0-3-冻结快照的差异)
- [5. Protocol、Helper、Scheduler、daemon 安全边界最终核对](#5-protocolhelperschedulerdaemon-安全边界最终核对)
- [6. 实际执行的构建与定点测试](#6-实际执行的构建与定点测试)
- [7. 原 P0 资源数据复用范围与限制](#7-原-p0-资源数据复用范围与限制)
- [8. 最终 Release 二进制](#8-最终-release-二进制)
- [9. 所有未验证项目及其风险](#9-所有未验证项目及其风险)
- [10. 最终 Git diff、文件哈希与工作区状态](#10-最终-git-diff文件哈希与工作区状态)
- [最终判定](#最终判定)

---

## 1. 最终 Git 基线与工作区状态

| 项目 | 状态 |
| :--- | :--- |
| 分支 | `main` |
| HEAD | `7b3fda92e8be88ec36ccdc1045186f5e2ea045be` |
| 与 `origin/main` 关系 | 同 SHA；`git rev-list --left-right --count main...origin/main` = `0 0` |

- 未执行 commit、push、reset、checkout、stash、clean；未启动其他 Agent；未进入 P0-4。
- 外部并发写入已确认结束：原 `codex.exe` PID 13604 及其父 `ChatGPT.exe` PID 30120、子 `node_repl.exe` 11744/28900/23092 均已退出；系统中仅存本会话自身的 PowerShell、`agy-meme` 插件 Python（PID 14512，不写仓库）及空闲 `codex-windows-sandbox-service.exe`。源码最后写入 19:36:33，外部质量产物最后写入 19:37:14；之后至最终交付无新写入。
- 最终 `git status --short`：42 项（14 个 tracked 修改/删除 + 28 个 untracked，含本报告和更新后的 `P2_C_P0_3_UIA_HELPER_FINAL_REVIEW.md`）。
- 最终 `git diff --stat`：`14 files changed, 2832 insertions(+), 783 deletions(-)`。

**受保护边界最终状态**：

- `crates/protocol/src/lib.rs`：仅纯格式化（SnapshotHeader/常量/布局未变）。
- `crates/hook/src/lib.rs`：仅 clippy 等价修复与格式化（cloak/uncloak/Done 握手与 hook 安装逻辑未变）。
- `crates/daemon/src/render.rs`：生产光栅算法未变。
- GPU Spike 目录：未修改。
- `crates/geometry/src/lib.rs`：`PI` 位级等价且未额外修改。

---

## 2. 外部并发漂移完整处置清单

### 2.1 时间线与写入者确认

| 时间 | 事件 |
| :--- | :--- |
| 18:49:35 | 外部 OpenAI Codex `codex.exe` PID 13604（父 ChatGPT.exe PID 30120）启动 |
| 19:31:40–19:36:33 | 外部质量整改逐个写入 `hook/src/lib.rs`、`daemon.rs`、`render.rs`、`win.rs`、`uia-helper/src/uia.rs`、`uia_scheduler.rs`，并于 19:36:18 批量写入 `capture.rs`、`daemon/main.rs`、`geometry/lib.rs`、`protocol/lib.rs`、`test-app/main.rs` 等 |
| 19:36:37–19:37:14 | 外部写入 `target/p2c_v2_quality/` 的 after 结果：`clippy_after.exit=0`、`fmt_after.exit=0`、`test_after.exit=0`（workspace 47 passed/0 failed/2 ignored）、`build_release_after.exit=0`（19:37:06）、`diff_stat_after.txt` |
| 19:42–19:47 | 因 PID 13604 及 node_repl 仍存活、`.codex/logs_2.sqlite-wal` 19:40:45 仍有更新，无法确认唯一写入者，按规则停止并报告；19:47 复查全部 Codex 进程已退出、源码与外部产物无新写入，确认唯一写入者后于 19:48 建立工作区快照与 SHA256 清单（258 文件，`snapshot/workspace_before.zip` 3,176,831 B） |
| 19:48–19:51 | 完成逐文件审查、定点测试、最终 Release 构建确认、`uia-test` 冒烟与静态扫描；19:52 前完成报告 |

### 2.2 逐文件漂移与处置

| 文件 | P0-3 快照 → 最终（大小/哈希） | 外部改动目的/性质 | 处置 |
| :--- | :--- | :--- | :--- |
| `crates/daemon/src/capture.rs` | 7,452 `c311317d1b307482...` → 7,927 `c11d3306493c0ec7...` | 纯 rustfmt | 保留（无逻辑变化） |
| `crates/daemon/src/daemon.rs` | 39,406 `dc7962944c4f2f3a...` → 40,660 `b1f6925cc36f22c3...` | rustfmt + clippy：`type EventSender`、`CacheWrite` 结构体、移除未使用导入、`c""` 字面量 | 保留（缓存/回滚/shutdown 语义等价） |
| `crates/daemon/src/main.rs` | 5,503 `28769dd5d9aec9f5...` → 6,602 `d47d978e15e5df3a...` | 纯 rustfmt | 保留（CLI 行为不变） |
| `crates/daemon/src/render.rs` | 56,969 `3c897997fda7df46...` → 63,962 `075ec99cac13f907...` | rustfmt + clippy（`is_multiple_of`、测试类型别名、`as_chunks` 仅测试、bench 格式串合并、移除未使用 `HDC`） | 保留（生产光栅与字节 oracle 未变） |
| `crates/daemon/src/uia_scheduler.rs` | 63,113 `d31c655a697c609d...` → 62,883 `7bc7113db362e962...` | clippy：`CacheWrite` 调用适配、`LiveIdentity` 重构身份复核、`clamp(1,100)`、`is_empty` | 保留（并发/Job/超时/身份复核语义等价） |
| `crates/daemon/src/win.rs` | 12,923 `a3d406938c3b8a08...` → 13,517 `03de57edba6ffc36...` | rustfmt + clippy（未使用导入、`map(get_window_pid)`、`c"LoadLibraryW"`、显式 `transmute` 类型） | 保留（行为等价） |
| `crates/geometry/src/lib.rs` | 8,981 `cb7cc5518d5a28e0...` → 9,227 `4d6f684cf58c47f0...` | 纯 rustfmt；`PI` 行未改 | 保留；位级等价 `0x40490FDB`，无额外修改 |
| `crates/hook/src/lib.rs` | 39,814 `dbd5648afe7eb05e...` → 40,462 `a13de11ea80deab1...` | rustfmt + clippy（未使用导入、`BOOL`→`Bool`、无 Drop 的 `mem::forget` 移除、`SnapshotHeader` 字面量等价、折叠 if、`GetProcAddress` 去冗余 cast） | 保留（cloak/SnapshotHeader 语义未变） |
| `crates/protocol/src/lib.rs` | 4,651 → 4,604 `a52d02b5df39a69c...` | **纯 rustfmt**（仅 `RectI32` 函数体换行） | 保留并说明（SnapshotHeader/常量/wire 布局未变；仅为 fmt 门禁） |
| `crates/test-app/src/main.rs` | 6,227 → 6,306 `78d6a5d308ed19b0...` | **纯 rustfmt** | 保留并说明（无逻辑/窗口行为变化） |
| `crates/uia-helper/src/uia.rs` | 36,482 `4fb350dd9e7df73a...` → 36,448 `8d3f2ee1c3d57ab9...` | clippy：`WinHwnd(tray_hwnd)` 去除同类型指针 cast | 保留（行为等价） |
| `Cargo.lock`、`Cargo.toml`、`crates/daemon/Cargo.toml`、`crates/daemon/src/uia.rs`（删除）、`scripts/e2e_test.py` | 与 P0-3 `final_hashes` 一致（未变化） | 原 P0-3 处置 | 保留原样 |
| 未变化核心文件 | `uia-helper/src/{main,win}.rs`、`uia-helper/tests/helper_protocol.rs`、`uia-helper-protocol/src/lib.rs`、`uia-helper-protocol/Cargo.toml`、`uia-helper/Cargo.toml`、文档 `P2_C_P0_1_*`、`scripts/check_uia_helper_layout.py` | 与 P0-3 快照哈希一致 | 未改动 |

- 外部改动均无未完成实现或回归；未发现需要“放弃/回退”的外部改动。
- 原 P0-3 冻结快照未被整体恢复（避免丢失有价值的 fmt/clippy 修复），也未盲目保留未审查内容（逐文件已在仓库外重建 P0-3 tracked 快照并比对）。
- 未修改原 P0-3 证据清单或实现报告（`docs/P2_C_P0_3_UIA_HELPER_IMPLEMENTATION_REPORT.md` 保持 `cedd5eed...`）。

---

## 3. 保留、修复、放弃的修改及理由

### 保留

> 上述全部外部质量整改（纯 rustfmt + 等价 clippy 修复）。

理由：

1. 生产语义/接口/线程/进程/Job/超时/缓存/回滚/光栅算法未改变；关键重构（`CacheWrite`、`LiveIdentity`、`SharedSection` 去 `mem::forget`、`is_multiple_of`/`clamp`/`as_chunks` 仅等价改写）已逐项核对并通过测试。
2. 解决了此前独立复审记录的两个非阻断门禁：全局 `cargo fmt --all -- --check` exit 0、workspace `cargo clippy --all-targets --all-features -- -D warnings` exit 0。
3. `protocol` 与 `test-app` 的保护范围变化经逐行 diff 确认仅为 rustfmt，无协议字段/结构/顺序改变；`hook` 的 SnapshotHeader/cloak 逻辑无行为改变；`render` 无 CPU-1 算法改变；GPU Spike 未触碰。

### 修复

本轮在逐项审查后未发现新的 P0/P1 缺陷，未额外修改任何产品源码；无需最小修复项。

### 放弃

无外部源码修改被放弃；仅作废此前“当前工作区因外部漂移 FAIL/NO-GO”的中间状态结论（外部写入结束后已重新收敛冻结）。原 P0-3 证据的 `logs/finalize_evidence.log` 自引用哈希、`resource_final.py` exit 1 等历史瑕疵不修改原证据，保留披露。

---

## 4. 最终源码与 P0-3 冻结快照的差异

- P0-3 冻结快照（13:48:08 manifest，13:31 Release 二进制）对应源码中：**13/22** 个 `final_hashes` 文件保持完全一致（含 Cargo.lock/Cargo.toml、daemon/Cargo.toml、helper Cargo/main/win/tests、helper-protocol Cargo/lib、两份外部文档、两份脚本）。
- **9 个** `final_hashes` 文件变化：`capture.rs`、`daemon.rs`、`daemon/main.rs`、`render.rs`、`uia_scheduler.rs`、`win.rs`、`geometry/lib.rs`、`hook/lib.rs`、`uia-helper/src/uia.rs`（均为已审查的 rustfmt/clippy 等价整改，见 §2.2）。
- 另有 **2 个**不在 `final_hashes` 的受保护/辅助文件变化：`crates/protocol/src/lib.rs`、`crates/test-app/src/main.rs`（均纯 rustfmt）。

> 与 P0-3 快照相比：没有新增业务功能、没有改变 P0-3 架构方向、没有修改 Helper 协议版本/字段、没有修改 `render` CPU-1 算法、没有修改 `hook` cloak 握手逻辑、没有修改 GPU Spike。

完整逐文件 diff 归档：`target/p2c_p0_3_final_evidence/snapshot/workspace_before.zip` 与 `target/p2c_p0_3_final_evidence/git/`；P0-3 参照由 `target/p2c_p0_3_evidence/git/diff_tracked.patch` 在仓库外临时目录重建。

---

## 5. Protocol、Helper、Scheduler、daemon 安全边界最终核对

| 模块 | 最终核对结果 |
| :--- | :--- |
| Protocol | 56B/136B、magic/version/kind、flags/reserved=0、request_id/hwnd/pid/create_time、deadline 100..=1800、helper_pid/tray_pid≠0、layout/button_rect 边界（8..=1024、tray/monitor 包含、center_x==target_x i64）、状态/via/error_code 一致性全部保持；仅 `RectI32` 格式化变化，SnapshotHeader 未变；4 个协议单测本轮通过 |
| Helper | 独立 one-shot 进程、raw 管道 IPC、1500ms stdin 超时/尾随/截断、MTA COM 生命周期、查询前后 PID+create_time 身份复核、tray 类/rect/pid/创建时间/monitor 复核、P2-B AppId→Title→ProcessStem 唯一性、Ambiguous/Unresolved 无 target_x、有界枚举/BSTR、无 Invoke；本轮 10 单元 + 8 进程/桌面集成测试通过 |
| Scheduler | 硬上限 `MAX_CONCURRENT_HELPERS=2`；每请求独立 Job（`KILL_ON_JOB_CLOSE` + `ActiveProcessLimit=1`）；`CREATE_SUSPENDED` + stdin/stdout/NUL 句柄白名单 + `AssignProcessToJobObject` 后 `ResumeThread`；2000ms 硬超时、Job 终止/回退 TerminateProcess、250ms reap；shutdown 终态 + Condvar；去重/负冷却/队列/限速/退避/熔断；`RawOutcome` 长度/decode/validate_for/helper_pid/退出码；仅 Unique 写缓存且写前身份复核；`LiveIdentity` 重构后逻辑逐项一致；本轮 lumendockd 20 passed（2 ignored 基准） |
| daemon | 无 `windows`/COM/UIA 依赖；`target_for` 捕获目标 PID+create_time，缺失 fail-closed；miss 非阻塞 `request_lookup` 并 `target_unresolved`；无 960 回退；`rollback_event` uncloak 等待/transitions/done；缓存 TTL 60s/容量 64、PID/create_time/taskbar hwnd/rect 失效、F-2 防覆盖、单调时钟统一；退出 `uia_scheduler::shutdown()`；`uia-test` 仅转发 Helper；最终二进制静态扫描 daemon 无 UIA/COM/Invoke 符号 |
| 保护边界 | `protocol` 仅格式化（SnapshotHeader/常量无变化）；`hook` SnapshotHeader 等价构造、cloak/uncloak/Done 逻辑未变；`render` CPU-1 字节 oracle 测试通过；GPU Spike 未改；`geometry` PI 位级等价（`0x40490FDB`） |

---

## 6. 实际执行的构建与定点测试

### 6.1 复用的外部质量结果（同一最终源码状态）

- `fmt_after.exit=0`；`clippy_after.exit=0`（`cargo clippy --workspace --all-targets --all-features -- -D warnings`）；`test_after.exit=0`（workspace 47 passed / 0 failed / 2 ignored）；`build_release_after.exit=0`（19:37:06）。
- 依据：外部源码最后修改 19:36:33、质量结果 19:36:37–19:37:14；本轮 `sha256_workspace_before.csv` 与后续核对显示源码未再变化。

### 6.2 本轮独立执行（日志位于 `target/p2c_p0_3_final_evidence/logs/`）

| 命令 | 退出码 | 结果 |
| :--- | ---: | :--- |
| `cargo fmt --all -- --check` | 0 | 全局 fmt 清洁 |
| `cargo test -p lumendockd` | 0 | 20 passed / 0 failed / 2 ignored（scheduler/cache/render 字节 oracle） |
| `cargo test -p uia-helper` | 0 | 10 单元 + 8 进程/真实桌面集成 passed |
| `cargo test -p uia-helper-protocol` | 0 | 4 passed |
| `cargo test -p lumen-geometry` | 0 | 5 passed |
| `cargo build --release --workspace` | 0 | 最终源码 up-to-date；Release 二进制已存在且与源码一致（19:37:02–19:37:06 构建） |
| `target/release/lumendockd.exe uia-test --class Shell_TrayWnd` | 0 | 真实任务栏 `target_x=Some(165)`、`button_rect=(143,1032,187,1080)`、`outcome=unique via=Some("appid")` 154.53ms；`UIA_WARM` 100.05ms |
| 最终二进制静态扫描 | 0 | daemon：无 UIA/COM/Invoke，仅 `lumen-uia-helper` 字符串；helper：`CoCreateInstance`/`CoInitializeEx`，无 Invoke/uia-invoke |

- 未重复执行：完整 `cargo test --workspace`（复用外部 47 passed）、完整 P2-B E2E、完整 600s+60s 资源采样、完整故障矩阵、GPU/Hook/渲染性能项目。

---

## 7. 原 P0 资源数据复用范围与限制

- **原数据**：`target/p2c_p0_3_evidence/results/p0_10min.json`（600 等待 + 60 正式）对应 **P0-3 冻结快照二进制**：`lumendockd.exe 1e226fd2...` / `lumen-uia-helper.exe 848f0b26...`（13:31 构建）。
- **复核结论（原数据有效）**：正式 60s Handles 109、Threads 4、Private Bytes 1.426MB、PDH PWS 0.742MB、CPU 全 0.0%、GDI0/USER4、I/O 首尾一致；600s 等待 mean CPU 0.00262%，唯一非零样本 591.001s（0.0157s 单 tick，1.57%）；Helper 峰 Handles 189/Threads 9/PB 2.637MB/QWS 1.824MB，寿命 93.3ms，exit0，无残留；全阶段 `uia_modules=[]`。

> **复用限制**：本轮未重跑 10 分钟采样；最终 Release 二进制（19:37）未直接进行 10 分钟资源采样。允许复用的前提是：外部整改经逐项审查无进程/Job/线程/缓存/资源生命周期变化（仅 rustfmt/clippy 等价改写与测试/format 改动），且本轮定向测试/uia-test 通过。上述 P0 数值不得表述为“最终 19:37 二进制实测”；若需对最终二进制作正式资源认证，须另行执行 10 分钟采样。当前判定据此保留 NOT VERIFIED/复用说明，不影响核心功能结论。

---

## 8. 最终 Release 二进制

| 二进制 | 大小 | SHA256 | 构建时间 |
| :--- | ---: | :--- | :--- |
| `target/release/lumendockd.exe` | 466,944 | `50de33269d74f9ff1b1365d421d1793899bc0905f98e0b47cf746f0f319357c3` | 2026-12-26 19:37:06 |
| `target/release/lumen-uia-helper.exe` | 235,008 | `c647f907d6a0f2e764006e337636558d540246dd11220450cb572ca86b11e4fb` | 2026-12-26 19:37:05 |
| `target/release/lumen_hook.dll` | 187,904 | `31584fdc9360b697a5f03e7dc1e22773d53bc1d1a3aeec2eae9d20290f7b9e74` | 2026-12-26 19:37:03 |
| `target/release/lumen-test-app.exe` | 146,432 | `c04dd1f8e0b218df9c954b1071dac507ed384a33345348247d0ebd1763325280` | 2026-12-26 19:37:02 |

- 最终源码最后修改时间 19:36:33；外部 Release 构建 19:37:02–19:37:06；本轮 `cargo build --release --workspace` 19:51 返回 exit 0（incremental up-to-date，未触发重编译），确认二进制与最终源码一致。源码在本轮报告撰写前未再修改。
- 哈希与静态扫描明细：`target/p2c_p0_3_final_evidence/results/release_sha256_final.txt`、`binary_static_scan_final.json`。

---

## 9. 所有未验证项目及其风险

| 未验证项目 | 影响/风险 |
| :--- | :--- |
| 真实 UIA Provider 永久挂起 | 仅用挂起替身验证 2s 进程级 Job 超时；真实 Provider 阻塞行为未实测，依赖进程级终止兜底 |
| Explorer 重启自动重注入与 20 次重启 | 未实现 `TaskbarCreated` 自动重注入，开发机禁止杀 Explorer；Explorer 重启后依赖新事件/缓存失效 |
| 10,000 次动画 soak | 仅历史 10/3 次 E2E 与单元测试；长期句柄/内存/GDI/USER 无单调增长未证明 |
| 8 小时空闲 soak | 仅原 10 分钟采样；长期内存/CPU 漂移未证明 |
| 真实 ETW 定时器/磁盘轨迹 | 非管理员无法启动 ETW；无法直接排除 <1s 轮询/定时器 |
| 多显示器/高 DPI/非 zh-CN/自动隐藏/顶部/侧边任务栏 | 当前 96 DPI 单屏 1920×1080 底部任务栏；相关布局/坐标未验证；极窄右侧任务栏可能被 `tray_rect_valid` 拒绝 |
| 受限/嵌套 Job、受限令牌、Job 分配失败注入 | 仅验证正常 Job 与超时/强杀回收；assign 失败路径未实测（代码 fail-closed） |
| daemon 专用 GPU Engine 逐秒 0% | 未逐秒采集；仅模块与静态符号检查 |
| Helper 逐实例模块并集完整性 | 短生命周期实例 `modules_union=[]`；daemon 无 UIA DLL 已独立确认 |
| 最终二进制 10 分钟资源采样 | 未重跑；P0 资源数据复用原冻结二进制，仅作无生命周期变化的推断 |
| 最终二进制完整 P2-B E2E/故障矩阵 | 未重跑；复用原快照证据与本轮定向测试/uia-test；外部改动经逐项审查为等价 rustfmt/clippy |
| `cargo clippy -- -D warnings` 本轮独立重跑 | 未重跑；复用外部 `clippy_after` exit 0（同一源码状态） |
| 残余设计项 | `cancel_lookup` 未接热路径；Helper 路径无签名/哈希/ACL；无配置 kill switch；`force_unresolved` 极端布局回退 fail-closed；`scripts/explorer_test.py` 仍引用历史 `uia-invoke`；原证据 `finalize_evidence.log` 自引用哈希、`resource_final.py` exit 1 与实现报告文字小瑕疵保留 |

---

## 10. 最终 Git diff、文件哈希与工作区状态

### 10.1 最终关键文件哈希

| 文件 | 大小 | SHA256 |
| :--- | ---: | :--- |
| `crates/uia-helper-protocol/src/lib.rs` | 36,634 | `b1d1c25884668c932a38dc5c3ea14c41c875122da092c54b27dd31a3bcb04618` |
| `crates/uia-helper/src/main.rs` | 15,493 | `3fc8f4ec830d4731906a5812f8cda8aaffeef274a9dcf21a185817ee95e05044` |
| `crates/uia-helper/src/uia.rs` | 36,448 | `8d3f2ee1c3d57ab9fe2f35a3f3bee74db0184987a67b19495075c8aa0368fe24` |
| `crates/uia-helper/src/win.rs` | 5,752 | `3a4c686743579f3886aa8652a4e561017df7eb83ca57cdea148b2f6a06a3847d` |
| `crates/uia-helper/tests/helper_protocol.rs` | 9,526 | `a32269b2cc6f9b1d355fbd2c98db13b347a29d3d6b0495d3847334e022ac6ee6` |
| `crates/daemon/src/daemon.rs` | 40,660 | `b1f6925cc36f22c3f06291d62499d5db6688ae37cbf3a19f2ab1926b5e030109` |
| `crates/daemon/src/uia_scheduler.rs` | 62,883 | `7bc7113db362e96213e49df4955470f1fa947f878f02ddc48638872ac0336bdc` |
| `crates/daemon/src/main.rs` | 6,602 | `d47d978e15e5df3a037064ed86d4b6f97825328cec10591f9194704cdc6ed112` |
| `crates/daemon/src/win.rs` | 13,517 | `03de57edba6ffc36acca7b68f3b62be046e970a5f544b9558917a7d84314e1c5` |
| `crates/daemon/src/capture.rs` | 7,927 | `c11d3306493c0ec782be23adf32038a5259b7e06988a6fed2c58a102052f1741` |
| `crates/daemon/src/render.rs` | 63,962 | `075ec99cac13f907c3159bc380352d8015b80ba1a32600f40aa57ce99a698b54` |
| `crates/geometry/src/lib.rs` | 9,227 | `4d6f684cf58c47f08c4b0137b3a6b5dc93cd20e8c16b409a5d0d8931072fd3ca` |
| `crates/hook/src/lib.rs` | 40,462 | `a13de11ea80deab1dcc66ac8d63b75123b98309c80566e9399f70f64574352f8` |
| `crates/protocol/src/lib.rs` | 4,604 | `a52d02b5df39a69c412828bdf33e4922614344e7ee744fa6615cfbe32566d414` |
| `crates/test-app/src/main.rs` | 6,306 | `78d6a5d308ed19b0feff6be66dc76b3f8a337ffbf3a8c50b406ae86b65d144df` |
| `scripts/e2e_test.py` | 10,601 | `22c76363bb03659cb8b59cb9522abbc7a7e0ac6678ed9131ca2add21b9bbfd9f` |
| `scripts/check_uia_helper_layout.py` | 4,283 | `c9d19a822837c09d9b9ba1172b4cfd837681a8b0cf5041565933cefb585be262` |
| `docs/P2_C_P0_3_UIA_HELPER_IMPLEMENTATION_REPORT.md` | 46,616 | `cedd5eed21ba8d7c85c6d830eab430924d09a4113d8157d031b73866c488226d` |
| `docs/P2_C_P0_3_UIA_HELPER_FINAL_REVIEW.md` | 18,990 | `e50426f3e99d1054a0062ddbe351d4c34adeb6c9e5f53041d2497351590023aa` |

> 最终 Release 二进制哈希见 §8；本报告自身哈希及全部证据文件哈希见 `target/p2c_p0_3_final_evidence/manifest.json`。`crates/daemon/Cargo.toml`、`Cargo.toml`、`Cargo.lock`、`uia-helper-protocol/Cargo.toml`、`uia-helper/Cargo.toml` 与 P0-3 快照哈希一致（见 `final_hashes.json` 与 `snapshot/sha256_workspace_before.csv`）。

### 10.2 最终 Git 状态

- **tracked diff（14 项）**：`Cargo.lock`、`Cargo.toml`、`crates/daemon/Cargo.toml`、`crates/daemon/src/capture.rs`、`crates/daemon/src/daemon.rs`、`crates/daemon/src/main.rs`、`crates/daemon/src/render.rs`、`crates/daemon/src/uia.rs`（删除）、`crates/daemon/src/win.rs`、`crates/geometry/src/lib.rs`、`crates/hook/src/lib.rs`、`crates/protocol/src/lib.rs`、`crates/test-app/src/main.rs`、`scripts/e2e_test.py`；`git diff --stat` = 14 files changed, 2832 insertions(+), 783 deletions(-)。
- **untracked 28 项**：P0-3 新 crate/调度器/脚本、历史 docs/experiments，以及本报告、`docs/P2_C_P0_3_UIA_HELPER_IMPLEMENTATION_REPORT.md`、`docs/P2_C_P0_3_UIA_HELPER_FINAL_REVIEW.md` 等；`git status --short` 总计 42 项。
- 原 P0-3 证据 `target/p2c_p0_3_evidence/` 保持 219 项不变；新增 `target/p2c_p0_3_final_evidence/`（snapshot/git/logs/results/manifest）；外部 `target/p2c_v2_quality/` 保留。
- 未 commit、未 push、未 reset/checkout/stash/clean；未启动其他 Agent；未进入 P0-4。

---

## 最终判定

> **CONDITIONAL PASS**

- 无未解决的 P0/P1 缺陷；外部并发漂移已结束并逐项审查、保留/披露清晰；最终源码、定向验证、Release 二进制与最终报告一致；P0-3 核心安全边界成立。
- 保留的未验证/限制项（真实 Provider 永久挂起、Explorer 重启、10,000 动画、8h soak、ETW、多显示器/高 DPI/其他语言/自动隐藏、受限 Job、daemon GPU 逐秒 0%、Helper 模块并集、最终二进制 10 分钟资源采样未重跑而复用原冻结快照数据）均已明确披露，**不得视为 PASS**。
