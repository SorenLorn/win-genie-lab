# P2-C-P0-3：Lumen Dock UIA Helper 外部并发实现接管、完整性收敛与交付报告

> 日期：2026-12-26  
> 仓库：`G:\Github-Warehouse\Lumen Dock`  
> 分支/HEAD：`main` @ `7b3fda92e8be88ec36ccdc1045186f5e2ea045be`（与 `origin/main` 同步，0 ahead / 0 behind；未 commit、未 push）  
> 状态：工作区保留全部历史未提交修改（P2-A/B、C1、B2、CPU-1/2/3、P0-1/2/2.1 等）；未执行 reset / checkout / stash / clean；未删除任何历史证据；未进入 P0-4  
> 证据目录：`target/p2c_p0_3_evidence/`（本轮独立验证；历史 `target/p2c_v2_final_acceptance/`、`target/p2c0_2_acceptance/`、`target/p2c0_2_evidence/`、`target/p2b_evidence/` 等均未覆盖）

## 结论摘要

**最终结论：CONDITIONAL PASS**

- 已停止重复搭建，直接接管并收敛了外部并发实现（Protocol v2 56B/136B、独立 Helper、Scheduler、daemon 接入）作为唯一基线；未重建第二套 Protocol/Helper/Scheduler。
- 接管后修复了外部混合工作区中会阻塞构建/破坏契约的 4 类缺口（Arg 顺序、GENERIC_WRITE 导入、墙钟/单调时钟不一致、Helper 缺失失败原因与回退错误码），其余保持外部实现骨架不变。
- 最终 Release 二进制完成 47 项单元/集成测试（0 failed，2 ignored 基准）及真实桌面/进程级验证：P2-B 10/10 与 syscommand 3/3、真实任务栏唯一 AppId 定位、Helper 超时/崩溃/畸形/缺失/损坏、同 HWND 去重、双并发硬上限=2（3 请求仅 2 个并发 Helper）、Ambiguous 安全失败不缓存、daemon 退出/强杀 Job 回收、无 UIA 残留下完整 10 分钟 idle + 正式 60s×1s P0 采样。
- P0 预算（daemon Handle ≤120、Threads ≤6、PWS/PB/CPU、daemon 不加载 UIA DLL、Helper 退出回收）：**最终 Release 独立 10 分钟正式采样全部 PASS**（正式 60s：Handles 109 恒定、Threads 4、PDH PWS 0.742 MB、PB 1.426 MB、CPU 全 0.0%；等待期单次 15.625ms tick 瞬态与 GPU 逐秒 0% 未采已如实披露，见 §7）
- 条件/残余：全局 `cargo fmt --all -- --check` 因 9 个历史/关联文件既有格式漂移返回 1（本轮新增/收敛的 P0-3 核心文件逐个 `rustfmt --check` 均已为 0）；外部报告已列出的长稳/环境项（真实 Provider 永久挂起、Explorer 重启自动重注入与 20 次重启、10,000 次动画、8h soak、ETW、多显示器/高 DPI/其他语言/自动隐藏、受限嵌套 Job、daemon 专用 GPU 0% 逐秒采样、Helper 逐实例模块完整性）继续 **NOT VERIFIED**；`crates/geometry/src/lib.rs` 存在接管前的外部 `PI` 常量改动（未由本轮修改，按要求保留）。

---

## 1. 外部实现最终接管情况

### 1.1 时间线与稳定确认

- **12:24:34**：首次发现外部并发写入，上一轮按规则停止写入并生成 `target/p2c_p0_3_evidence/CONFLICT_RECORD.md`（记录 `uia.rs`、`daemon.rs`、`uia_scheduler.rs`、`uia-helper-protocol`、`scripts/*` 等漂移）。
- **12:32:34 / 12:33:10**：建立候选稳定快照并校验 30 秒稳定（早先轮次）。
- **12:39–13:24**：外部执行体继续实施 v2 协议/Helper/Scheduler 与验收（外部 `docs/P2_C_P0_1_UIA_HELPER_FINAL_ACCEPTANCE.md` 最后更新 **13:24:13**；外部 `target/p2c_v2_final_acceptance/` 生成 10 分钟采样与故障矩阵，使用 13:07:53/54 构建的旧二进制）。
- **13:27:25**：接管前检查进程与文件：外部 `codex` PID 40320（13:12:04 启动）及 node_repl 子进程存在，但无 cargo/rustc/python 写入或构建活动；所有 P0-3 源码最后修改时间停留于 **13:11:05–13:13:19**（报告类为 13:24:13），超过 30 秒无写入。未强制结束身份不明进程。
- **13:27:25**：记录全部关键文件 SHA256 至 `target/p2c_p0_3_evidence/current_hashes_pre_edit.json`，随后进入只读审阅与收敛修复。接管期间未再检测到外部写入。

### 1.2 接管原则与最终归属

- 以外部最新实现为**唯一候选基线**：`crates/uia-helper-protocol/` v2、`crates/uia-helper/` 独立进程、`crates/daemon/src/uia_scheduler.rs` 独立调度器、`daemon.rs` 异步接入、`scripts/e2e_test.py`、`scripts/check_uia_helper_layout.py`。
- 外部实现方向与 P0-2.1 审查要求一致：目标 PID + 进程创建时间绑定、响应携带匹配按钮 `button_rect` 与 `monitor_rect`、移除 Invoke/uia-invoke、daemon 移除 `windows`/UIA/COM 依赖、缓存绑定 PID/创建时间、Scheduler 并发硬上限 2、每个 Helper 独立 Job（`KILL_ON_JOB_CLOSE` + `ActiveProcessLimit=1`）。
- 未重新创建 Helper/Protocol/Scheduler；仅在既有实现上修复明确缺口。
- 与接管前 SHA256 对照（`current_hashes_pre_edit.json` → `final_hashes.json`）：**仅 4 个源码文件被本轮收敛修改**（见 §3），其余关键文件（protocol lib、helper win.rs、helper tests、daemon main.rs、daemon win.rs 等）哈希完全一致；历史 P2-A/B/CPU 文件 `render.rs`（`3c897997…`）、`hook/src/lib.rs`（`dbd5648a…`）未被本轮修改。
- 说明：外部报告 `docs/P2_C_P0_1_UIA_HELPER_FINAL_ACCEPTANCE.md` 与 `target/p2c_v2_final_acceptance/` 对应**外部旧二进制**且最终结论为 FAIL（fmt/clippy 门禁与长稳未验证）；本报告新增独立证据 `target/p2c_p0_3_evidence/` 对应当前最终源码重建的 Release 二进制，不将外部旧结果冒充本轮实测，但保留外部证据不删除。

---

## 2. 最终文件和模块结构

```text
crates/
  uia-helper-protocol/
    Cargo.toml
    src/lib.rs                 # 纯数据 v2 协议：56B Request / 136B Response + validate_for
  uia-helper/
    Cargo.toml                 # 独立 windows/windows-sys 依赖（COM/UIA/Ole/Variant/Pipes）
    src/main.rs                # one-shot stdin/stdout 原始管道 IPC + 单次有界 lookup/诊断 uia-test
    src/uia.rs                 # COM/UIA 生命周期、只读枚举、P2-B 统一性解析、身份/矩形严格校验
    src/win.rs                 # Raw Win32 窗口/显示器/进程创建时间辅助
    tests/helper_protocol.rs   # 真实进程协议与真实桌面 roundtrip / PID & create_time 负例
  daemon/
    Cargo.toml                 # 已移除 windows 依赖；无 UIA/COM features；新增 uia-helper-protocol
    src/main.rs                # mod uia_scheduler；CLI（uia-test 转发 Helper）
    src/daemon.rs              # 缓存(TTL/PID/create_time/layout)、异步 miss、rollback、单调时钟统一
    src/uia_scheduler.rs       # 并发上限 2 的 worker 池、每 Helper Job、管道/超时/退避/熔断/shutdown
    src/win.rs                 # 增加 get_process_creation_time(pid)
    src/render.rs, capture.rs, hook/lib.rs ...  # 历史修改保留未动
scripts/
  scripts/e2e_test.py          # P2-B 10/10 断言（外部既有修改保留）
  scripts/check_uia_helper_layout.py  # Debug/Release 同目录 + 空格 Unicode 路径诊断
docs/
  P2_C_P0_3_UIA_HELPER_IMPLEMENTATION_REPORT.md  # 本报告
```

运行时数据流：`Hook event → daemon worker → open_snapshot → target_for` →
- 命中：daemon 缓存（TTL 60s、容量 64，键 HWND，校验 PID/create_time/taskbar HWND/rect）直接生成目标；
- 未命中：`uia_scheduler::request_lookup` 非阻塞入队并立即返回 `target_unresolved` → daemon `rollback_event` 安全失败；Scheduler worker 在并发≤2 限额内 `CreateProcessW(CREATE_SUSPENDED)` 启动同目录 `lumen-uia-helper.exe`，仅继承 stdin/stdout/NUL，加入独立 Job 后 `ResumeThread`，写入 56B 请求并等待 136B 响应（硬超时 2000ms）→ `Response::decode` + `validate_for` + helper_pid/当前布局/目标身份复核 → 仅 `Unique` 写入缓存 → 后续事件走缓存动画。

关键文件 SHA256（完整清单见 `target/p2c_p0_3_evidence/final_hashes.json`，二进制见 `release_sha256.txt`）：

| 文件 | 大小 | SHA256 |
| :--- | ---: | :--- |
| `crates/uia-helper-protocol/src/lib.rs` | 36,634 | `b1d1c25884668c932a38dc5c3ea14c41c875122da092c54b27dd31a3bcb04618` |
| `crates/uia-helper/src/main.rs` | 15,493 | `3fc8f4ec830d4731906a5812f8cda8aaffeef274a9dcf21a185817ee95e05044` |
| `crates/uia-helper/src/uia.rs` | 36,482 | `4fb350dd9e7df73a379b1fb82c105dc5a075d1fe675a7c7d2d5e95acdaff6225` |
| `crates/uia-helper/src/win.rs` | 5,752 | `3a4c686743579f3886aa8652a4e561017df7eb83ca57cdea148b2f6a06a3847d` |
| `crates/uia-helper/tests/helper_protocol.rs` | 9,526 | `a32269b2cc6f9b1d355fbd2c98db13b347a29d3d6b0495d3847334e022ac6ee6` |
| `crates/daemon/src/uia_scheduler.rs` | 63,113 | `d31c655a697c609d7604965862a574f516a8185bad5c3eb2bb9e833c55c4297d` |
| `crates/daemon/src/daemon.rs` | 39,406 | `dc7962944c4f2f3a2c11592483366d2f41c9f7bb8c1d25c537c1a20b622fcfeb` |
| `crates/daemon/src/main.rs` | 5,503 | `28769dd5d9aec9f5d4ee0bf96880f6733b7723c949eca9ba876454ccaf7489ba` |
| `crates/daemon/src/win.rs` | 12,923 | `a3d406938c3b8a080bc4daca6144210bcbb8b18abd5f95854e524dd401a43200` |
| `crates/daemon/Cargo.toml` | 993 | `2463b0ad8dcf984e03a22a0f70bc30827da034e739e38e0b5e9390d8a5074e44` |
| `crates/uia-helper/Cargo.toml` | 987 | `d9b86b999beb990456c2c4c036a0148b8c990b269dfd73f519d2ba3173c899eb` |
| `crates/hook/src/lib.rs`（历史，未改） | 39,814 | `dbd5648afe7eb05e0db5fe81067378429913964bb34d931a32aeabc2f991d93f` |
| `crates/daemon/src/render.rs`（历史，未改） | 56,969 | `3c897997fda7df46deda0d9ef16f18430acde55299bd2ebd89eccac79531933f` |
| `crates/geometry/src/lib.rs`（接管前外部改动保留） | 8,981 | `cb7cc5518d5a28e066de9e6c76a2216be35c74296e0664c24a62aa6ae988153e` |

Release 二进制（`target/p2c_p0_3_evidence/results/release_sha256.txt`）：

| 二进制 | 大小 | SHA256 |
| :--- | ---: | :--- |
| `target/release/lumendockd.exe` | 466,944 | `1e226fd270da1ca5cbb3226406c825f71b54b27b95b4763cef5fe240e70a485d` |
| `target/release/lumen-uia-helper.exe` | 235,008 | `848f0b26d5a0d25e28ba6cdca8acd63e73dce437e6e1defd339657c6521940fe` |
| `target/release/lumen_hook.dll`（既有） | 187,904 | `d05e55164859736afc5154f358da9c371fe8600cee6d6d0cd08567ae204d57c3` |
| `target/release/lumen-test-app.exe`（既有） | 146,432 | `97ffd27a7ee7f67143c4a04a3c6adc4c35384a8c7746112737a797e2904de52d` |

---

## 3. 实际修复内容

| # | 文件/位置 | 发现的问题 | 修复 | 验证 |
| :---: | :--- | :--- | :--- | :--- |
| 1 | `crates/daemon/src/uia_scheduler.rs` L754–762 | 与外部接管后的 `daemon.rs::cache_put_lookup_result(hwnd, x, pid, create_time, taskbar_hwnd, taskbar_rect, query_started, completed)` 8 参签名顺序不一致（原调用为 `hwnd, x, tray_raw, tray_rect, target_pid, target_create_time, enqueued, now`），无法编译且语义错位 | 按 daemon 最终签名重排为 `hwnd, target_x, target_pid, target_create_time, tray_raw, tray_rect, enqueued_at_ms, now`；保持“同毫秒/排队期间较新缓存不被旧异步结果覆盖”的 F-2 语义 | `cargo check --workspace` exit 0；`cargo test --workspace`；`cache_put_lookup_result_does_not_overwrite_newer_entry` 通过 |
| 2 | `crates/daemon/src/uia_scheduler.rs` L22–24 | `GENERIC_WRITE` 错误从 `Win32::Storage::FileSystem` 导入，`cargo check` 报 E0432（该符号在 `Win32::Foundation`） | 从 `Win32::Foundation` 导入，并从 `FileSystem` 移除 | `cargo check --workspace` exit 0；`cargo build --release --workspace` exit 0 |
| 3 | `crates/daemon/src/daemon.rs` L175–178 | daemon `now_ms()` 使用 `SystemTime` 墙钟，而 `uia_scheduler` 全部使用 `monotonic_now_ms()`（`Instant` 起点）；缓存 TTL 与 `cache_put_lookup_result` 的时间比较跨时钟源失效，且受系统时钟跳变影响 | `now_ms()` 统一返回 `crate::uia_scheduler::monotonic_now_ms()`；缓存 TTL、布局/身份失效、F-2 覆盖判定均使用同一单调毫秒时钟 | `cargo test lumendockd`（cache 相关 3 测试）通过；`v2_smoke` 首次解析后二次事件缓存命中（`ANIM target_x=869`）；`e2e_test` 首次 miss 后 19/5 条动画命中 |
| 4 | `crates/daemon/src/uia_scheduler.rs` L880–899 | 同目录 Helper 缺失时 `helper_executable_path()` 先做 `canonicalize` 失败，返回 `reason=helper_path`，与外部故障矩阵/交付契约要求的 `helper_missing` 不一致 | 路径解析失败分支改为 `reason="helper_missing"`（仍 fail-closed；零字节损坏文件继续走 `create_process`） | `v2_fault_matrix.py` exit 0：missing → `reason=helper_missing` spawn 0；corrupt → `reason=create_process` |
| 5 | `crates/uia-helper/src/main.rs` L329、L426–438 | ① `error_code` 不可变绑定后在响应构造后仍被超时/身份变化分支改写（编译期 E0384，接管时文件被外部改成中间态）；② 二次协议校验失败回退 `force_unresolved(..., InternalError)` 时，`InternalError` 不在 `Unresolved` 允许错误码集合中，可能产出协议层不一致响应 | ① 改为 `let mut error_code: ErrorCode;` 并在三处分支明确赋值/仅在合法状态改写；② 二次失败回退错误码改为 `WindowInfoUnavailable`（符合 `unresolved_error_allowed`），仍保留 fail-closed | `cargo check` exit 0；`uia-helper` 10 单测 + 8 真实进程测试通过 |
| 6 | `crates/uia-helper/src/main.rs`、`src/uia.rs`、`crates/daemon/src/uia_scheduler.rs` | 接管时 3 个 P0-3 新文件未通过 rustfmt（外部遗留格式） | 仅对上述 3 个 P0-3 文件执行 `rustfmt --edition 2021`（无逻辑重构）；`uia.rs` 哈希变化仅来自格式化 | 6 个新增/核心 P0-3 文件逐个 `rustfmt --check` exit 0；未改动的历史文件不重排 |
| 7 | `crates/daemon/src/uia_scheduler.rs` L355 | `cancel_lookup` API 未从当前 daemon 调用路径触发，触发 `dead_code` warning | 标注 `#[allow(dead_code)]` 保留显式取消接口与单测，不改变事件热路径 | `cargo check` 无新增该 warning；`cancel_lookup_removes_pending_or_marks_running` 通过 |

审阅确认、**无需修改**的既有实现（均保留外部骨架）：
- Protocol v2：`PROTOCOL_VERSION=2`、`REQUEST_SIZE=56`、`RESPONSE_SIZE=136`；请求含 `request_id/tray_hwnd/app_hwnd/target_pid/deadline_ms(100..=1800)/target_create_time`（flags/reserved 必须 0）；响应含 `status/via/target_x/monitor_right/tray_hwnd/tray_rect/app_hwnd/app_pid/tray_pid/helper_pid/elapsed_ms/counts/error_code/button_rect/monitor_rect/app_create_time`；`validate_for` 严格校验长度/版本/kind/flags/reserved/request_id/hwnd/helper_pid≠0/layout/tray_pid≠0/Unique 按钮矩形尺寸 8..=1024、包含于 tray/monitor、center_x==target_x（用 i64 防溢出）/target PID+create_time 匹配/各状态 via 与 error_code 一致性；`button_rect_valid` 公开供 Helper 复用。
- Helper：raw `GetStdHandle + PeekNamedPipe + ReadFile/WriteFile` 管道 IPC；stdin 1500ms 空闲超时/EOF/截断/尾随字节检测；MTA `CoInitializeEx` + `CUIAutomation8→CUIAutomation` + `ComGuard` 释放；查询前后 `verify_target_identity`（PID+create_time）并复核 tray 类/rect/PID/create_time/monitor；one-shot `max_requests=1`；P2-B AppId→Title→ProcessStem 唯一性规则；Ambiguous/Unresolved 永不返回 target_x；严格 rect 上限与零高度/越界拒绝；`MAX_UIA_ELEMENTS=4096`、`MAX_CANDIDATES=512`、`MAX_STRING_CHARS=1024` 与 BSTR 先有界检查再转换；无 InvokePattern / LegacyIAccessible / `uia-invoke` 实现。
- Scheduler：worker 池硬上限 `MAX_CONCURRENT_HELPERS=2`（`desired_total_workers` 封顶；单测验证）；每请求独立 Job（`KILL_ON_JOB_CLOSE` + `ActiveProcessLimit=1`）；`CreateProcessW(CREATE_SUSPENDED)` + 仅继承 stdin/stdout/NUL 的 `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` + `AssignProcessToJobObject` 后 `ResumeThread`；硬超时 2000ms 从 CreateProcess 前计时，超时优先 `TerminateJobObject(0xDEAD)` 并回退 `TerminateProcess`，250ms 有界 reap 并记录 `termination_confirmed`；`shutdown()` 置终态、清理 pending/running 状态、终止所有运行中 Job 并通过同一 Condvar 等待 worker 退出（≤500ms）；worker 空闲 15s 退出；同 `TargetKey(hwnd, pid, create_time)` in-flight 去重与 1s 负冷却、队列上限 8、5s 过期、100ms 最小启动间隔、10s 内 20 次 spawn 限速、失败退避 500→5000ms、连续 5 次熔断 30s→300s；`helper_executable_path` 强制当前 exe 同目录、canonicalize、常规文件且文件名精确为 `lumen-uia-helper.exe`；`RawOutcome::into_outcome` 校验长度恰好 136B/解码/`validate_for`/`helper_pid==spawn pid`/退出码 0，仅 `Unique` 进入缓存写入且写前 `response_identity_matches` 复核 tray hwnd/rect/pid 与 app 窗口 PID/create_time。
- daemon：`target_for` 捕获目标 PID + process creation time，缓存 miss 仅非阻塞 `request_lookup` 并立即返回 `target_unresolved`；`rollback_event` 保持 cloak 回滚与 `done` 通知；无任务栏中点(960)回退；缓存 60s TTL / 64 上限，校验 PID/create_time/taskbar_hwnd/taskbar_rect；`cache_put_lookup_result` 防止旧异步结果覆盖较新缓存；`run_daemon` 正常退出尾部调用 `uia_scheduler::shutdown()`；daemon 诊断 `uia-test` 转发独立 Helper，无进程内 UIA/COM 依赖。

---

## 4. Protocol / Helper / Scheduler / daemon 完成情况

| 模块 | 检查项 | 结果 | 证据 |
| :--- | :--- | :--- | :--- |
| Protocol | 固定长度 56/136、长度/截断保护、magic/version/kind/flags/reserved、request_id、helper_pid≠0、PID/create_time、Rect 严格校验（含 i64）、error_code 与各状态一致 | **完成** | `crates/uia-helper-protocol/src/lib.rs`；4 个协议单测通过（`request_roundtrip_and_rejections`、`response_roundtrip_and_validation`、`response_contract_invariants`、`error_code_and_geometry_consistency_for_each_status`）；`v2_smoke`/fault matrix |
| Helper | raw ReadFile/WriteFile；stdin 超时/尾随/截断；查询前后身份验证；P2-B AppId/标题/进程 stem 唯一性；Ambiguous 安全失败；无 Invoke；one-shot max-requests=1 + 1.5s idle stdin + 1.5s 软 deadline；异常退出码；无残留 | **完成** | `crates/uia-helper/*`；10 单元测试 + 8 进程/真实桌面测试；`v2_smoke` helper EOF/malformed/invalid tray/real roundtrip；`ambiguous_path`；`uia-test` 真实任务栏 |
| Scheduler | TTL/容量（daemon 侧 60s/64）、PID/布局失效、Unique-only 缓存、in-flight 去重、max_concurrent=2 硬限制、独立 Job kill-on-close、超时终止确认、shutdown、过期响应丢弃、Helper 路径安全 | **完成** | `crates/daemon/src/uia_scheduler.rs`；20 个 daemon 单测（含 9 个 scheduler + 3 个 cache）；`concurrency_cap` max_concurrent=2；`v2_timeout_smoke` exit 57005/2.0s；`v2_fault_matrix` daemon exit/kill active helper 回收 |
| daemon | 无直接 UIA/COM 依赖；异步查询不阻塞 worker；首次未就绪安全失败；无中点回退；保留 P2-B 语义；失败回滚；不接受过期定位；缓存绑定 PID/create_time/layout | **完成** | `crates/daemon/Cargo.toml` 无 `windows` 依赖；`daemon.rs`/`uia_scheduler.rs`；先 miss→`target_unresolved`→rollback→`UIA_RESOLVED`→缓存命中的日志序列；`v2_smoke`/`e2e_appmsg10`/`e2e_syscommand3`/`ambiguous_path` |

---

## 5. 测试结果与退出码

### 5.1 构建与测试（本轮最终源码/Release，实际退出码）

| 命令 | 退出码 | 结果 | 证据（`target/p2c_p0_3_evidence/logs/`） |
| :--- | ---: | :--- | :--- |
| `cargo fmt --all -- --check` | **1** | 全局存在 9 个既有/关联文件格式漂移（`capture.rs`、`daemon.rs`、`daemon/main.rs`、`render.rs`、`win.rs`、`geometry/lib.rs`、`hook/lib.rs`、`protocol/lib.rs`、`test-app/main.rs`）；本轮未对历史/关联文件做无关格式化。6 个 P0-3 新增核心文件（protocol/lib.rs、helper main.rs/uia.rs/win.rs/tests、scheduler.rs）单独 `rustfmt --check` 均为 **0**（注意 `daemon.rs` 仍是既有漂移文件） | `cargo_fmt_check.log`、`cargo_fmt_check.exit` |
| `cargo check --workspace` | **0** | 通过（保留历史 warnings，无 error） | `cargo_check.log`、`cargo_check.exit` |
| `cargo build --release --workspace` | **0** | 通过；release 二进制已重建（`lumendockd.exe` 13:31:07，`lumen-uia-helper.exe` 13:31:07） | `cargo_build_release.log/.exit`、`results/release_sha256.txt` |
| `cargo test -p uia-helper-protocol` | **0** | 4 passed / 0 failed | `cargo_test_uia_helper_protocol.log/.exit` |
| `cargo test -p lumendockd` | **0** | 20 passed / 0 failed / 2 ignored（2 个既有 render timing benchmark） | `cargo_test_lumendockd.log/.exit` |
| `cargo test --workspace` | **0** | **47 passed / 0 failed / 2 ignored**：lumen-geometry 5、lumendockd 20(+2 ignored)、uia-helper 10、helper_protocol 8、uia-helper-protocol 4；doc-tests 0 | `cargo_test_workspace.log/.exit` |
| `python target/p2c_p0_3_evidence/scripts/v2_smoke.py` | **0** | 真实 daemon ↔ 真实 v2 helper：EOF=3、malformed=2(136B)、invalid tray=2(136B, err=5)、`uia-test` exit 0、首次 miss `UIA_RESOLVED hwnd=0x551164 target_x=869 outcome=unique via=Some("appid") elapsed_ms=96.00`（触发墙钟 229.1ms）；helper PID 32348 寿命 86.9ms、峰值 H189/T9/PB 2.648MB/QWS 1.82MB、exit 0；cache-hit restore/minimize 动画 `target_x=[869,869]`；状态 `{restore iconic:false cloak:0, minimize iconic:true cloak:0}`；关闭后无 helper、daemon exit 0/5.0ms | `logs/v2_smoke.log/.exit`、`results/v2_smoke.json` |
| `python target/p2c_p0_3_evidence/scripts/v2_timeout_smoke.py` | **0** | 挂起替身 helper：`UIA_HELPER_FAIL ... reason=timeout streak=1 exit=Some(57005) backoff_ms=500`，2022.3ms 完成；1 次 spawn(pid 10268) 已退出；daemon 存活，close exit 0/7.2ms；无残留 | `logs/v2_timeout_smoke.log/.exit`、`results/v2_timeout_smoke.json` |
| `python target/p2c_p0_3_evidence/scripts/v2_fault_matrix.py` | **0** | **7/7 PASS**：helper_missing(`reason=helper_missing`, spawn 0)、helper_corrupt(0 字节, `create_process`)、helper_crash(`exit_nonzero exit=Some(7)`)、helper_malformed(96B→`protocol_length`)、same_hwnd_dedup(3 事件仅 1 spawn, exit 9)、daemon_exit_active(close 0/7.2ms, helper 回收)、daemon_kill_active(force kill 5.4ms, KILL_ON_JOB_CLOSE 回收)；各场景均 daemon alive、无残留 | `logs/v2_fault_matrix.log/.exit`、`results/v2_fault_matrix.json` |
| `cargo build --release --manifest-path target/p2c_p0_3_evidence/ambiguous_stub/Cargo.toml` | **0** | 构造协议合法的 Ambiguous 替身 helper（独立证据目录，不进入产品源码） | `logs/ambiguous_stub_build.log/.exit` |
| `python target/p2c_p0_3_evidence/scripts/ambiguous_path.py` | **0** | `UIA_EMPTY hwnd=0x750FC8 outcome=ambiguous via=Some("title") elapsed_ms=5.00 err=Some("none")`；无 ANIM、无 UIA_RESOLVED、3 条 target_unresolved；同目标冷却下 3 次触发仅 1 个 helper spawn 且已退出；窗口 cloak=0，daemon close exit 0/5.0ms，无残留/无 UIA DLL | `logs/ambiguous_path.log/.exit`、`results/ambiguous_path.json` |
| `python target/p2c_p0_3_evidence/scripts/concurrency_cap.py` | **0** | 3 个不同目标几乎同时触发（3 次 INJECTED）；`HelperLifecycleMonitor` 118 次轮询观测 **max_concurrent=2**；实际 3 个 helper 依次超时回收（PID 17980/27752/32528，寿命 1887.3/1672.6/1972.7ms，exit 57005），均退出、无残留；daemon close exit 0/6.5ms | `logs/concurrency_cap.log/.exit`、`results/concurrency_cap.json` |
| `python scripts/e2e_test.py --cycles 10 --out target/p2c_p0_3_evidence/results/e2e_appmsg10` | **0** | P2-B 10/10 `E2E_ASSERTIONS_OK`（见 §6） | `logs/e2e_appmsg10.log/.exit`、`results/e2e_appmsg10/e2_results.json` |
| `python scripts/e2e_test.py --trigger syscommand --cycles 3 --out target/p2c_p0_3_evidence/results/e2e_syscommand3` | **0** | syscommand 3/3 `E2E_ASSERTIONS_OK`（见 §6） | `logs/e2e_syscommand3.log/.exit`、`results/e2e_syscommand3/e2_results.json` |
| `target/release/lumendockd.exe uia-test --class Shell_TrayWnd` | **0** | 真实任务栏 `Shell_TrayWnd` hwnd=0xA0658 pid=35472 rect=(0,1032,1920,1080) monitor=(0,0,1920,1080)；`UIA target_x=Some(165) button_rect=Some(143,1032,187,1080) outcome=unique via=Some("appid") elapsed_ms=96.51`；`UIA_WARM ... elapsed_ms=67.83` | `logs/uia_test_shell_tray.exit`、`results/uia_test_shell_tray.txt` |
| `python scripts/check_uia_helper_layout.py --diag --out-dir target/p2c_p0_3_evidence/results/layout_check` | **0** | Debug/Release 均含 daemon/helper/hook；在 `路径 with space 测试` 目录运行 `uia-test` exit 0，含 `UIA target_x=` 与 `UIA_WARM` | `logs/layout_check.log/.exit`、`results/layout_check/layout_check.json` |
| 二进制静态符号扫描 | **0** | daemon 无 `uiautomationcore.dll`/`UiaManager.dll`/`CoCreateInstance`/`CoInitializeEx`/`IUIAutomation`/`CUIAutomation`/`InvokePattern`/`uia-invoke`；helper 含 `CoCreateInstance`/`CoInitializeEx`，无 `InvokePattern`/`uia-invoke`（已移除 Invoke 能力） | `results/binary_static_scan.json` |
| 10 分钟 P0 正式资源验证（最终 Release） | **1**（脚本末尾打印缺 `import json`；11m10s 采样已完成，`summarize_p0.py`/数据校验均 0，详见 §7.1） | 600s 等待 + 正式 60s×1s 完整；正式 Handles 109、Threads 4、PWS 0.742MB、PB 1.426MB、CPU 0.0%；daemon 无 UIA DLL；Helper 回收无残留；脚本 bug 已修复 | `logs/resource_final.log/.exit`、`logs/p0_summary.log/.exit`（0）、`logs/p0_validation.log/.exit`（0）、`results/p0_10min.json`、`results/p0_summary.json`、`results/p0_all_samples.csv` |

> 说明：`cargo fmt --all -- --check` 的全局退出码为 1 是既有工作区格式漂移，不是本轮新增源码错误；未执行 clippy `-D warnings`（历史大量 warnings，外部报告已记录为未通过；本轮要求列表不含 clippy）。本轮未重跑 P0-1 A–F 全矩阵或 GPU 实验。


## 6. P2-B 行为回归

| 回归项 | 结果 | 证据 |
| :--- | :--- | :--- |
| P2-B AppId 唯一性解析（8 个 resolver 单测） | **PASS**：Notepad 本地化标题 AppId 唯一、Explorer 含干扰标题仍 AppId 唯一、Ambiguous AppId/标题/进程 stem 永不返回 target_x、非应用按钮过滤、Unresolved/非法 rect 不产生目标、严格矩形边界（零高度/超宽/越界）拒绝 | `uia-helper` 单测 10 passed（含 8 个 `uia::tests::*`）；`cargo_test_workspace.log` |
| P2-B 10/10 完整循环 | **PASS / `E2E_ASSERTIONS_OK`**（exit 0）：10 周期全部 `iconic_min=true`、`iconic_rest=false`、`vis_rest=true`、`cloak=0`、app/daemon alive；`uia_resolved_count=1`、`resolved_target_x=869`、`anim_count=19`（≥18）、全部动画 `target_x=869`、`any_anim_960=false`、`target_fail_count=1`、`helper_fail_count=0`、metrics 20 行（19 ok + 1 target_fail） | `results/e2e_appmsg10/e2_results.json`、`logs/e2e_appmsg10.log/.exit`、`results/e2e_appmsg10/e2_metrics.csv` |
| syscommand 3/3 | **PASS / `E2E_ASSERTIONS_OK`**（exit 0）：3 周期状态全通过；`resolved_target_x=869`、`anim_count=5`（≥4）、全部动画 `target_x=869`、`any_anim_960=false`、`target_fail_count=1`、`helper_fail_count=0`、metrics 6 行（5 ok + 1 target_fail） | `results/e2e_syscommand3/e2_results.json`、`logs/e2e_syscommand3.log/.exit`、`results/e2e_syscommand3/e2e_metrics.csv` |
| 首次未就绪安全失败 | **PASS**：首次 cache miss 立即 `target_for failed: target_unresolved`，不渲染动画、不回退任务栏中点 960；随后 `UIA_RESOLVED ... target_x=869 outcome=unique via=Some("appid")` 后所有后续事件命中缓存 | e2e / v2_smoke / ambiguous 日志与 JSON |
| 失败回滚 / cloak 清理 | **PASS**：e2e 全周期 `cloak_min/rest=0`；首次 target_unresolved 走 `rollback_event` 解除 cloak/禁用状态并 signal done；ambiguous/helper 失败后窗口 `cloak=0` 且 app 存活 | e2e 断言、`ambiguous_path.json`、`v2_fault_matrix.json` |
| 真实任务栏定位 | **PASS**：`Shell_TrayWnd`（0xA0658，pid 35472）→ `target_x=165`、`button_rect=(143,1032,187,1080)`、`outcome=unique via=Some("appid")`（96.51ms）；热查询 67.83ms | `results/uia_test_shell_tray.txt` |
| 空格/Unicode 部署路径 | **PASS**：Debug/Release 同目录布局通过；`路径 with space 测试` 下 `uia-test` exit 0 且输出 `UIA target_x=`/`UIA_WARM` | `results/layout_check/layout_check.json` |
| 缓存命中/失效语义 | **PASS（单测+集成）**：TTL 60s、容量 64、PID/create_time/taskbar HWND/rect 失效、同毫秒/排队防覆盖、负结果 1s 冷却；v2_smoke 与 e2e 首次 miss 后缓存命中 target_x 一致 | `cargo_test_workspace.log`、`v2_smoke.json`、e2e 结果 |
| daemon 不加载 UIA Runtime DLL | **PASS**：v2_smoke/ambiguous/资源脚本模块检查均 `uia_modules=[]`；二进制静态扫描 daemon 无 UIA/COM 符号；`crates/daemon/Cargo.toml` 无 `windows`/COM/UIA features | `v2_smoke.json`、`ambiguous_path.json`、`binary_static_scan.json`、`p0_summary.json`（§7） |

## 7. daemon 与 Helper 独立资源统计及 P0 预算判定

### 7.1 最终 Release 10 分钟资源验证（独立执行）

- 脚本：`target/p2c_p0_3_evidence/scripts/resource_final.py`（基于外部 `p0_10min.py` 流程增强：冷启动 → 1 次真实 cache-miss Helper → 10 次缓存命中 minimize/restore 循环 → 600s 等待（1s light，10s full 内存）→ 正式 60s×1s full 采样 → 模块检查 → 优雅关闭）。
- 被测对象：本轮最终源码重建的 `target/release/lumendockd.exe`（SHA256 `1e226fd2…`）与同目录 `lumen-uia-helper.exe`（`848f0b26…`），daemon PID 13252、test-app PID 38312、真实 Helper PID 23824。
- 原始数据：`results/p0_10min.json`、`results/p0_summary.json`、`results/p0_all_samples.csv`、`results/p0_key_fields.txt`；日志：`logs/p0_summary.log/.exit`（0）、`logs/p0_validation.log/.exit`（0）。
- 透明记录：`resource_final.py` 在完整跑完 11m10s、写出 `p0_10min.json` 且已正常关闭 daemon/app 之后，末尾诊断 `print(...)` 因漏 `import json` 抛 `NameError`，导致外层 PowerShell 记录 `logs/resource_final.exit=1`，脚本随后已补 `import json`（因耗时未重跑）；该退出码是**测试脚本末尾打印 bug，不是产品失败**。实际数据完整性由 `summarize_p0.py` exit 0 与 `p0_validation.log`（断言 600/60 样本、close exit 0、阈值全通过）exit 0 验证。

**表 7-1：daemon 独立资源统计（全程独立于 Helper）**

| 阶段 | Handles | Threads | Private Bytes | Private Working Set（PDH / QWS） | Working Set（参考） | GDI / USER | CPU |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | :--- |
| 冷启动 `pre` | 96 | 5 | 1.254 MB | 0.832 / 0.801 MB | 7.508 MB | 0 / 3 | 累计 0.0156s |
| 首次真实 UIA 解析后 `post_trigger` | 106 | 6 | 1.355 MB | 0.898 / 0.867 MB | 8.070 MB（峰值 12.508） | 0 / 5 | 累计 0.0312s |
| 10 次缓存命中循环后 `post_cycles` | 111 | 6 | 1.516 MB | 1.023 / 0.992 MB | 8.953 MB（峰值 20.145） | 0 / 5 | 累计 0.9531s |
| 600s 等待（600 样本，span 600.001s） | 109–111（mean 109.02 / p95 109） | 2–6（mean 2.64 / p95 5） | 1.359–1.516 MB（mean 1.3807） | — | 8.875–9.047 MB | 0 / 4–5 | mean **0.00262%**（Δ总 0.0157s；599 样本 0.0%，1 个样本 1.57%，见下） |
| **正式 60s×1s（60 样本，span 60.001s）** | **109 恒定**（min/max/mean/p95=109） | **4 恒定** | **1.426 MB 恒定** | **0.742 / 0.711 MB 恒定（p95 0.742）** | 9.047 MB | **0 / 4 恒定** | **每样本 0.0%**，Δ总 0s |

- 正式 60s 内 I/O 首尾完全一致（ReadOps 1/136B，WriteOps 29/17267B，Other 279/7634B），无空闲读写增长；GDI=0；USER=4；Handles 自 60s 起恒定 109（worker 线程 15s idle 退出后 111→109）。
- 600s 等待期在 **591.001s** 出现唯一非零 CPU 样本：ΔCPU=0.0157s（恰好 1 个 15.625ms 系统 tick，1s 粒度 1.57%），同一时刻 Threads 2→4、PB 1.359→1.426 MB、WS 8.996→9.047 MB、IO Other +2，随后至 600s 及正式 60s 完全回落平稳（Handles 始终 109，无周期重复）。这与 P0-2 收尾时已定性的一次性单 tick/线程创建现象一致，不是忙循环或轮询定时器；正式 60s 窗口 CPU 全 0.0%。
- daemon 模块：`pre_modules_uia=[]`（20 模块）、`post_trigger_modules_uia=[]`（21）、`formal_modules_uia=[]`（25，含动画后按需的 `dcomp.dll`/`Microsoft.Internal.WarpPal.dll`/`OLEAUT32.dll`，无 `uiautomationcore.dll`/`UiaManager.dll`）。
- 关闭：daemon graceful close `exit_code=0`，`exit_dt=7.1ms`，`daemon_exited=true`；`helper_pids_after_trigger=[]`、`helper_pids_before_close=[]`、`helper_pids_after_close=[]`。

**表 7-2：Helper 独立资源统计（不与 daemon 常驻资源混同）**

| 项目 | 实测 |
| :--- | :--- |
| 首次真实一次性 Helper（PID 23824，目标 AppId 定位 `target_x=869`，解析耗时 117.00ms，触发墙钟 258.7ms） | 观测寿命 **93.3ms**；peak Handles **189**；peak Threads **9**；peak Private Bytes **2.637 MB**；peak QWS Private WS **1.824 MB**；`exit_code=0`；`max_concurrent=1`；退出后助手列表 `[]` |
| 10 次缓存命中 minimize/restore 循环（共 21 条 ANIM，全部 `target_x=869`，10/10 `min_iconic=true/rest_iconic=false/cloak=0`） | 循环期 Helper 监控 355 次轮询：`processes=[]`、`max_concurrent=0`、`helper_pids_after_cycles=[]`（缓存命中不启动 Helper） |
| 3 目标并发场景（见 §5 `concurrency_cap.py`） | `HelperLifecycleMonitor` 观测 **max_concurrent=2**（硬上限）；3 个 Helper PID 17980/27752/32528 寿命 1887.3/1672.6/1972.7ms，均被 Job 终止（exit 57005）且无残留；daemon close exit 0/6.5ms |
| 超时/故障回收（见 §5） | 2s 超时 exit 57005 + reap；missing/corrupt/crash/malformed/daemon exit/daemon kill 全场景 helper 均退出、残留 `[]` |

### 7.2 P0 预算判定（最终 Release 实测 vs `docs/P0_PERFORMANCE_BUDGET.md`）

| 门禁 | 预算阈值 | 最终 Release 实测 | 判定 |
| :--- | :--- | :--- | :--- |
| daemon Handle Count | ≤ 120 | 正式 60s 恒定 **109**；等待期 max 111；冷启动 96 → 解析后 106 → 10 循环后 111 → 稳态 109 | **PASS**（余量 11） |
| daemon Threads | ≤ 6 | 正式 60s 恒定 **4**；等待期 2–6（max 6） | **PASS** |
| Private Working Set | 均值 ≤ 15 MB（目标 5–10 MB）；p95 ≤ 15 MB | 正式 60s **PDH 0.742 MB**（mean/p95/max 均 0.742）；QWS 交叉校验 0.711 MB | **PASS** |
| Private Bytes | 均值 ≤ 20 MB | 正式 60s 恒定 **1.426 MB** | **PASS** |
| 空闲 CPU 平均 | ≤ 0.1% 单核 | 600s 等待 mean **0.00262%**（Δ0.0157s / 600s）；正式 60s 每样本 **0.0%**（Δ总 0s） | **PASS** |
| 空闲 CPU 1s 峰值 | ≤ 0.5% 单核（允许偶发系统事件） | 正式 60s×1s 全部 **0.0%**（峰值 0.0%）；600s 等待期 591s 有 1 个 **1.57%**（0.0157s=1 个 64Hz tick）瞬态，非周期、随后全 0 | **正式窗口 PASS；等待期单 tick 已如实披露** |
| daemon 不加载 UIA Runtime DLL | 无 `uiautomationcore.dll` / `UiaManager.dll` | `pre/post_trigger/post_cycles/formal` 均 `uia_modules=[]`；二进制静态扫描无 UIA/COM 符号；Cargo 无 `windows`/COM/UIA features | **PASS** |
| GDI / USER 对象 | 稳定 | 正式 60s GDI **0**、USER **4** 恒定；等待期 USER 4–5 | **PASS** |
| Helper 峰值与退出回收 | 仅诊断、退出无残留 | peak H189 / T9 / PB 2.637 MB / QWS 1.824 MB，寿命 93.3ms，exit 0；trigger/cycles/close 后均 `[]` | **PASS** |
| 稳态无持续增长 | 10 分钟窗口无单调增长 | 正式 60s Handles/Threads/PB/PWS 恒定；60–600s Handles 恒定 109，PB 在 1.359–1.426 MB 间小幅波动无单调上升；60s I/O 首尾一致 | **PASS（10 分钟窗口）** |
| GPU Engine 逐秒 0% | 空闲 0% | 本轮未逐秒采 GPU Engine 计数器（历史环境探针确认计数器可用且无实例；daemon 空闲不创建 GPU 设备；§7.1 模块检查无额外 GPU 设备路径新增） | **NOT VERIFIED（沿用外部）** |
| 参考：外部旧二进制 13:12–13:23 采样 | — | 外部 `target/p2c_v2_final_acceptance/results/p0_summary.json`：正式 60s Handles 104、Threads 4、PB 1.273 MB、PWS 0.633 MB、CPU 0.0%；与本轮最终 Release（109 / 4 / 1.426 / 0.742 / 0.0%）均达标；差值来自最终实现每 Helper 独立 Job/并发池与 10 轮缓存循环后的常驻结构，均 ≤120 预算 | 仅作历史参考，不代替本轮 PASS |

> P0 结论：**最终 Release 独立 10 分钟正式采样全部门禁 PASS（660 个等待/正式采样中，正式 60s 与 599/600 个等待样本均为 0.0% CPU；仅 600s 等待期 591s 的 1 个 15.625ms 单 tick 瞬态如实记录且未进入正式 60s 窗口；GPU 逐秒 0% 仍 NOT VERIFIED）**。daemon 冷启动 96 → 首次解析后 106（+10）→ 10 轮缓存循环后 111 → 稳态回落/保持 109（≤120），彻底消除了早期进程内 UIA 触发后的 180–185 Handles 超预算问题；Helper 资源完全独立且一次性退出无残留。


## 8. 剩余风险与 NOT VERIFIED 项

### 8.1 本轮工程级残余（非阻断，需人工确认）

1. **全局 `cargo fmt --all -- --check` exit 1**：9 个既有/历史文件有格式漂移（capture、daemon、daemon/main、render、daemon/win、geometry、hook、protocol、test-app）；严格遵守“不无关重构/保留历史改动”，未全仓格式化。本轮新增/收敛核心文件单独 rustfmt 校验通过（`daemon.rs` 为既有漂移文件，本轮仅局部修改未全文件重排）。
2. **`cargo clippy -- -D warnings` 未运行且历史不通过**：外部报告记录 clippy exit 101（hook/daemon 等既有 warnings）；本轮按要求未做全仓 warning 清理；`cargo check` 与 `build` 无 error。
3. **接管前既有 `crates/geometry/src/lib.rs` 改动**：外部于 12:34 将 `const PI: f32 = 3.14159265;` 改为 `std::f32::consts::PI`（浮点精度约 1e-7 差异），不属于 P0-3 UIA 范围；按要求保留未回滚，若要求与历史渲染逐字节一致需人工确认后单独处理。
4. **外部旧报告对应旧二进制**：`docs/P2_C_P0_1_UIA_HELPER_FINAL_ACCEPTANCE.md`（外部结论 FAIL）与 `target/p2c_v2_final_acceptance/` 在 13:23 使用 13:07 旧二进制；本报告独立数据 `target/p2c_p0_3_evidence/` 使用当前最终源码重建的 Release 二进制（13:31）。两者请勿混引。
5. **遗留诊断脚本引用旧 CLI**：`scripts/explorer_test.py` 仍引用已移除的 `uia-invoke` 命令（历史未运行脚本，本轮未修改）；新流程仅支持只读 `uia-test`，已无 Invoke 能力。
6. **Helper 路径信任边界**：`helper_executable_path` 强制当前 exe 同目录并 canonicalize/常规文件/精确文件名，但未验证文件签名/哈希/ACL；同用户可写部署目录或调试权限恶意进程属于 OS 信任边界，不在本阶段防御范围（与外部设计风险一致）。
7. **并发契约**：最终实现按本阶段要求为 `max_concurrent=2` 硬上限（外部旧报告/旧二进制观测为 1）；已由 `concurrency_cap.py`（3 目标 max=2）和单测验证。
8. **`force_unresolved` 极端回退**：Helper 若自身两次协议校验均失败，会在布局本身非法等极端情况下仍可能写出被 daemon 拒绝的 Unresolved 响应；daemon 按 `protocol_validation` 拒绝且 fail-closed，不会缓存或误动画。

### 8.2 NOT VERIFIED（沿用外部长稳/环境限制，不得视为 PASS）

- 真实 UIA Provider 永久挂起（本轮验证的是挂起替身 Helper 进程 2s Job 超时与回收，不冒充 Provider 挂起）。
- Explorer 重启后的自动重注入与 20 次 Explorer 重启（当前 daemon 未实现 `TaskbarCreated` 自动重注入；开发机真实桌面禁止杀 Explorer）。
- 10,000 次动画（500ms–1s 间隔，长时间 soak）。
- 8 小时空闲 soak（本轮完成 10 分钟正式 P0 + 60s×1s 采样，不代替 8h）。
- 真实 ETW 定时器/磁盘轨迹（非管理员会话无法启动 ETW；`GetProcessIoCounters` 首尾对照可作辅助）。
- 多显示器、高 DPI（当前 96 DPI 单屏 1920×1080）、非 zh-CN 语言、自动隐藏/顶部/侧边任务栏。
- 受限/嵌套 Job 的失败路径、受限令牌、Job 分配失败注入。
- daemon 专用 GPU Engine 计数器逐秒 0% 采样（环境探针支持计数器但不做逐秒采集；外部环境探针显示可读取 0%）。
- Helper 逐实例模块并集捕获完整性（短生命周期实例可能未被 4ms 轮询在模块扫描 tick 采到；daemon 无 UIA DLL 已由多路径模块检查与静态扫描确认）。
- P0-1 A–F 全矩阵/GPU 路线不重跑（按阶段约束；GPU 路线维持 NO-GO，CPU 路线保持）。

---

## 9. Git diff 与工作区保护结果

- 基线：`main` @ `7b3fda92e8be88ec36ccdc1045186f5e2ea045be`；`git rev-list --left-right --count main...origin/main` = `0 0`；**未 commit、未 push、未 reset、未 checkout、未 stash、未 clean**。
- `git status --short`（36 项）与 `git diff --stat` 完整保存在 `target/p2c_p0_3_evidence/git/`：
  - `status_short.txt`、`diff_stat.txt`、`diff_name_status.txt`、`diff_tracked.patch`（完整 tracked diff）、`head.txt`、`branch.txt`、`ahead_behind.txt`；
  - `final_hashes.json`（22 个关键源码/文档/脚本路径 SHA256）；
  - `current_hashes_pre_edit.json`（接管前 9 个核心文件哈希，用于证明仅 4 个文件被本轮收敛修改）。
- tracked diff 统计：`11 files changed, 1747 insertions(+), 568 deletions(-)`。其中：
  - 历史保留：`Cargo.toml/lock`、`crates/daemon/Cargo.toml`、`crates/daemon/src/render.rs`、`crates/hook/src/lib.rs`、`Cargo.lock` 等 P2-A/B/CPU/P0-1/2 历史改动；`crates/daemon/src/uia.rs` 删除；
  - 外部/前序保留：`crates/daemon/src/main.rs`、`crates/daemon/src/win.rs`、`scripts/e2e_test.py`、`scripts/check_uia_helper_layout.py`、`crates/geometry/src/lib.rs`（PI 改动）、`docs/P2_C_P0_1_*` 报告、`experiments/*`、历史 target 证据；
  - 本轮修改：`crates/daemon/src/daemon.rs`、`crates/daemon/src/uia_scheduler.rs`（untracked）、`crates/uia-helper/src/main.rs`、`crates/uia-helper/src/uia.rs`（仅格式化）、`docs/P2_C_P0_3_UIA_HELPER_IMPLEMENTATION_REPORT.md`（新增）。
- untracked 新目录/文件：`crates/uia-helper-protocol/`、`crates/uia-helper/`、`crates/daemon/src/uia_scheduler.rs`、`scripts/check_uia_helper_layout.py`、`docs/P2_C_P0_3_UIA_HELPER_IMPLEMENTATION_REPORT.md` 及全部历史 docs/experiments 均完整保留。
- 未修改 Hook、通信协议（`crates/protocol/`）、SnapshotHeader、cloak 握手、GPU Spike、历史报告/证据；`crates/daemon/src/render.rs` 与 `crates/hook/src/lib.rs` 哈希与接管前相同。

---

## 10. 回滚与停止方案

- **未执行任何自动回滚/清理/提交**；全部改动仍为未提交工作区，等待人工审核。
- 运行时安全停用：移除/重命名部署目录中的 `lumen-uia-helper.exe` 即可触发 `helper_missing` 安全降级（缓存 miss 安全失败、回滚 cloak、不产生动画、不影响已有缓存命中/光标快路径/应用窗口），无需回滚源码；`uia-test` 亦会明确失败。
- 源码级回滚（如人工决定）：由于历史 P2-A/B/CPU/P0 改动与 P0-3 共享工作区且均未提交，**禁止 `git reset --hard` / `checkout` / `clean`**；需按 `target/p2c_p0_3_evidence/current_hashes_pre_edit.json` 与 `git diff_tracked.patch` 人工审阅后，仅回退本报告 §3 列出的 4 个文件修改（或保留全部实现等待人工取舍），并保留 `target/` 证据与历史目录。
- 本阶段到此停止：不 commit、不 push、不删除历史证据、不降阈值、不启动新并行任务、不进入 P0-4。

---

## 11. 最终结论与放行条件

**最终结论：CONDITIONAL PASS（核心实现、构建/测试、P2-B 回归、故障回收与最终 Release P0 预算全部通过；存在明确的非阻断条件与 NOT VERIFIED 项）**

通过项：
1. Protocol v2（56B/136B）、独立 Helper（无 Invoke、身份/矩形严格校验、真实进程及桌面测试）、Scheduler（去重、max_concurrent=2 硬上限、Job kill-on-close、超时/关停及取消语义）、daemon 接入（无 UIA/COM 依赖、非阻塞异步、安全失败/回滚、PID/create_time/layout 缓存）均完成，`cargo check --workspace`、`cargo build --release --workspace`、`cargo test --workspace`（47 passed / 0 failed / 2 ignored）全部 exit 0。
2. 真实桌面验证：P2-B 10/10、syscommand 3/3、真实任务栏 AppId 唯一解析、首次 miss 安全失败后缓存命中、Helper 超时/崩溃/畸形/缺失/损坏、同 HWND 去重、Ambiguous 安全失败不缓存、双并发上限=2、daemon 退出/强杀 Job 回收 全部 exit 0。
3. 最终 Release 独立 10 分钟 P0 采样：正式 60s 恒定 Handles 109（≤120）、Threads 4（≤6）、PDH PWS 0.742 MB（≤15）、Private Bytes 1.426 MB（≤20）、CPU 0.0%（≤0.1%）、daemon 全阶段无 UIA Runtime DLL、Helper 寿命 93.3ms/峰值 H189/T9/PB 2.637MB/exit 0 且退出无残留。

条件与保留项（均为非核心功能阻断，需人工在提交/后续阶段知悉）：
1. 全局 `cargo fmt --all -- --check` exit 1 仅因 9 个既有/历史文件格式漂移；本轮 P0-3 新增核心文件单独 `rustfmt --check` 全部为 0；未按“不无关重构”要求全仓重排。
2. 长稳/环境项 **NOT VERIFIED**：真实 UIA Provider 永久挂起、Explorer 重启自动重注入与 20 次重启、10,000 次动画、8h soak、ETW（非管理员）、多显示器/高 DPI/非 zh-CN/自动隐藏、受限嵌套 Job 失败路径、daemon 专用 GPU Engine 逐秒 0%、Helper 逐实例模块并集完整性。
3. 接管前外部 `crates/geometry/src/lib.rs` 的 `PI` 常量改动已按要求保留（不在 P0-3 范围，需人工确认是否与渲染逐字节基线兼容）；外部 `docs/P2_C_P0_1_UIA_HELPER_FINAL_ACCEPTANCE.md`（结论 FAIL）与 `target/p2c_v2_final_acceptance/` 对应当前外部旧二进制，仅作历史证据保留，不覆盖本轮结论。
4. 600s 等待期 591s 出现 1 个 15.625ms 单 tick CPU 瞬态（1s 粒度 1.57%，伴随 2 个系统线程注入及 +67KB 私有内存），随后及正式 60s 完全平稳（0.0%）；属已定性单 tick 非周期事件，非轮询/忙循环。

**交付状态：全部实现、验证与报告完成；未 commit、未 push、未 reset/checkout/stash/clean、未删除历史证据、未降低 P0 阈值、未进入 P0-4；按规则停止并等待人工审核。**

