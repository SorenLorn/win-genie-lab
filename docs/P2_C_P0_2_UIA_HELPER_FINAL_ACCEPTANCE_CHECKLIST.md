# P2-C-P0-2：UIA Helper 最终工程收尾与验收准备清单

> 日期：2026-12-26  
> 仓库：`G:\Github-Warehouse\Lumen Dock`  
> 基线：`main` @ `7b3fda92e8be88ec36ccdc1045186f5e2ea045be`  
> 状态：最终工程收尾完成；所有既有未提交修改保留；**未提交、未推送；等待人工审核**  
> 关联文档：
> - `docs/P2_C_P0_1_UIA_IDLE_RESOURCE_REMEDIATION.md`
> - `docs/P2_C_P0_2_UIA_HELPER_ARCHITECTURE_DESIGN.md`（新增 §16 收尾记录）
> - `docs/P2_C_P0_1_UIA_HELPER_FINAL_ACCEPTANCE.md`（历史定点验收报告，未修改其结果）

---

## 一、结论摘要

本阶段在保留全部既有未提交修改的前提下，完成了 UIA Helper 最终工程收尾与快速定点验证：

- **已闭合**：shutdown 终态竞态与轮询等待、缓存防覆盖的同毫秒/排队窗口、任务栏 PID 身份校验、响应 `helper_pid` 与实际 spawn PID 对照、超时 Job 级终止、协议字符串 BSTR 有界转换、带空格/Unicode 路径与 Debug/Release 同目录定位检查、损坏 Helper 安全降级、P2-B 10/10 E2E 脚本断言。
- **CPU 峰值疑点已定性**：supervisor 空闲退出路径无忙循环/轮询；20ms 粒度定向探针显示退出时 Handle 101→98、进程 CPU 增量 `0.0000s`（147 个样本、`nonzero_steps: []`）。历史验收报告中的单次 `0.0156s` 恰为一个 64Hz 时钟 tick（15.625ms），属于线程退出/采样量化，不是产品缺陷；未修改 CPU 统计口径。
- **未执行项保持 NOT VERIFIED**：正式 10 分钟 P0 稳态与 1s CPU 峰值、长跑 soak、真实 provider 永久挂起、多显示器/高 DPI/其他语言/自动隐藏、受限/嵌套 Job、完整 P2-B 10/10 与 syscommand 3/3 重跑（本轮按要求不重复动画测试）。
- 本轮仅执行快速编译与定点验证；未重跑完整 A–F 矩阵、180s 空闲测试、长时间 Soak 或大规模动画测试；未删除原始实验数据，未修改历史测试结果。

---

## 二、当前工作区改动范围

> 以下包含 F5-1 之前既有未提交修改与 UIA Helper 实现；本轮收尾新增/修改见括号说明。未执行 reset/checkout/stash。

| 路径 | 变更 | 说明 |
| :--- | :--- | :--- |
| `Cargo.toml`、`Cargo.lock` | 修改 | 加入 `uia-helper-protocol`、`uia-helper` workspace 成员及依赖 |
| `crates/daemon/Cargo.toml` | 修改 | 移除进程内 UIA/COM `windows` 依赖；保留窗口/渲染/Job/管道所需 `windows-sys` 特性 |
| `crates/daemon/src/main.rs` | 修改 | `mod uia` → `mod uia_scheduler`；`uia-test`/`uia-invoke` 保留 CLI 兼容并转发 helper |
| `crates/daemon/src/daemon.rs` | 修改 | cache miss 非阻塞调度 helper；`cache_put_lookup_result`；shutdown；诊断转发；**本轮：缓存防覆盖 `>=` 与测试用例** |
| `crates/daemon/src/uia.rs` | 删除 | 进程内 UIA/COM 查询代码移除 |
| `crates/daemon/src/uia_scheduler.rs` | 新增 | supervisor/Job/管道/超时/退避/响应校验；**本轮：shutdown 终态与 Condvar 等待、Job 超时终止、tray PID/helper PID 校验、enqueue 时间防覆盖、新增单测** |
| `crates/uia-helper-protocol/` | 新增 | 44B 请求 / 96B 响应纯协议；**本轮：拒绝 `helper_pid=0`，新增 `tray_pid=0`/`helper_pid=0` 断言** |
| `crates/uia-helper/` | 新增 | 短生命周期 helper 二进制、P2-B 解析器迁移、有界枚举；**本轮：BSTR 长度先校验再转换及单测** |
| `scripts/e2e_test.py` | 修改 | **本轮：增加 10/10 日志/metrics 断言、光标移出任务栏、失败退出码 1** |
| `scripts/check_uia_helper_layout.py` | 新增 | **本轮：Debug/Release helper 同目录布局与空格/Unicode 路径诊断启动检查** |
| `docs/P2_C_P0_2_UIA_HELPER_ARCHITECTURE_DESIGN.md` | 修改（追加 §16） | **本轮：实现收尾记录、已闭合问题、CPU 探针结论与 NOT VERIFIED** |
| `docs/P2_C_P0_2_UIA_HELPER_FINAL_ACCEPTANCE_CHECKLIST.md` | 新增 | 本清单 |
| `crates/daemon/src/render.rs`、`crates/hook/src/lib.rs`、既有 `docs/*`、`experiments/*` | 保留 | 既有未提交修改/实验数据，未回滚、未覆盖；历史验收报告未修改 |

---

## 三、收尾阶段已闭合问题

| # | 问题 | 修复 | 验证证据 | 状态 |
| :---: | :--- | :--- | :--- | :--- |
| 1 | supervisor 空闲退出后 `shutdown()` 未置 `shutdown=true`，晚到请求可能重新启动 supervisor/helper | 新增 `SchedulerState::begin_shutdown()` 无条件置终态、清队列/inflight/running；`request_lookup` 在 shutdown 后直接返回 | `begin_shutdown_is_terminal_and_clears_state`、`request_lookup_is_ignored_after_shutdown` | **已闭合** |
| 2 | `shutdown()` 用 5ms `sleep` 轮询且可能在 supervisor 仍使用 Job 句柄时关闭句柄 | 改用同一 Condvar `wait_timeout` 等待 `started=false`（≤500ms）；仅在确认 supervisor 结束后关闭 Job 句柄；否则由进程退出由 OS 关闭（`KILL_ON_JOB_CLOSE`） | `shutdown_active` 探针：活动挂起替身 helper 下 daemon exit 0 / 13.7ms，helper 已退出、无残留 | **已闭合** |
| 3 | `cache_put_lookup_result` 同毫秒或排队期间可能被旧异步结果覆盖 | 比较改为 `>=`；使用 `PendingRequest.enqueued_at_ms` 作为防覆盖起点 | `cache_put_lookup_result_does_not_overwrite_newer_entry`（含同毫秒、排队期间、旧缓存替换用例） | **已闭合** |
| 4 | Unique 写缓存前未校验当前任务栏进程 PID（仅 HWND/rect） | 新增 `response_identity_matches()` 校验当前 tray HWND/rect/PID 与响应一致，以及 app window/PID | `response_identity_matches_checks_tray_and_app`；真实桌面主场景仍通过 | **已闭合** |
| 5 | 响应 `helper_pid` 未与实际 spawn PID 对照；协议未拒绝 `helper_pid=0` / `tray_pid=0` | `Response::validate_for` 拒绝 `helper_pid=0`；`RawOutcome` 记录 `pi.dwProcessId`，`into_outcome` 拒绝不匹配 | 协议单测（`tray_pid=0`、`helper_pid=0`）；调度器单测（helper PID 不匹配、97B 超长响应） | **已闭合** |
| 6 | 硬超时仅 `TerminateProcess`，未显式覆盖 Job 内所有进程 | 超时优先 `TerminateJobObject(job, 0xDEAD)`，失败回退 `TerminateProcess`，再 250ms 有界 reap；Job 保持 `KILL_ON_JOB_CLOSE` + `ActiveProcessLimit=1` | `timeout_recovery` 探针：首次 timeout `exit=Some(57005)`，1.2s 后新事件触发第 2 个 helper 并再次 timeout（`helper_spawns=2`、`streak=2`、`backoff_ms=1000`），daemon 存活、无残留 | **已闭合** |
| 7 | 协议字符串 BSTR 在校验前即转换 `String`，超长 provider 字符串可能造成额外分配 | 新增 `bstr_to_string()`：先检查 `BSTR` UTF-16 长度 ≤ `MAX_STRING_CHARS`，再转换/校验 | `bstr_text_is_bounded_before_conversion` | **已闭合** |
| 8 | 空闲 supervisor 退出 CPU 疑点需区分产品忙循环与观测误差 | 审查确认 supervisor 无任务仅 `cv.wait_timeout(15s)`，超时关 Job/置 `started=false`/退出；无轮询/重试。20ms 探针显示退出时 Handle 101→98、CPU 增量 `0.0000s`（147 样本，无单步增量）；原 `0.0156s` = 一个 64Hz tick，属线程退出/采样量化；未改统计口径 | `target/p2c0_2_final/cpu_exit/cpu_exit.json` | **已闭合（定性）**；正式 1s 峰值仍需 P0 采样 |
| 9 | 空格/Unicode 路径与 Debug/Release helper 同目录定位缺少检查入口 | 新增 `scripts/check_uia_helper_layout.py`；真实调度器 `CreateProcessW` 在 `路径 with space 测试` 目录完成一次 cache miss 解析 | `layout_check.json`（debug/release 布局 ok，诊断 exit 0）；`probes.json` 的 `path_spawn`（`UIA_RESOLVED ... outcome=unique via=appid`，helper 退出、无残留） | **已闭合** |
| 10 | 损坏 Helper（存在但无法执行）安全降级缺少证据 | 0 字节 `lumen-uia-helper.exe` 探针 | `corrupt_probe.json`：`UIA_HELPER_FAIL ... reason=create_process`，daemon 存活、无 helper、exit 0 | **已闭合** |
| 11 | P2-B 10/10 E2E 脚本仅打印状态、无目标 X/UIA/helper 断言 | `scripts/e2e_test.py` 增加光标外移、日志/metrics 解析与断言、失败退出码 1；覆盖 `UIA_RESOLVED`、所有 `ANIM target_x`、`target_for failed`、`UIA_HELPER_FAIL`、metrics | `python -m py_compile` exit 0；**本轮按要求未重跑 10 轮动画** | **实现已闭合；运行待最终验收** |

> 断言与历史日志交叉核对（只读，未重跑）：`target/p2b_evidence/e2e/daemon.log` 为 `uia=1 / anim=19 / target_fail=1 / helper_fail=0 / anim_target_x=693`；`e2e_syscommand/daemon.log` 为 `uia=1 / anim=5 / target_fail=1 / helper_fail=0 / anim_target_x=693`，满足更新后的脚本断言。

---

## 四、快速验证命令与真实退出码

所有日志/退出码保存在 `target/p2c0_2_final/logs/`（gitignored）。历史 `target/p2c0_2_acceptance/` 与 `target/p2b_evidence/` 未被覆盖。

| 命令（工作目录：`G:\Github-Warehouse\Lumen Dock`） | 退出码 | 结果摘要 | 证据 |
| :--- | ---: | :--- | :--- |
| `cargo test --workspace --no-fail-fast` | **0** | **38 passed / 0 failed / 2 ignored**：lumen-geometry 5、lumendockd 17（+2 ignored timing benchmark）、uia-helper 9、helper_protocol 4、uia-helper-protocol 3；doc-tests 0 | `target/p2c0_2_final/logs/cargo_test.log`、`.exit` |
| `cargo build --workspace` | **0** | Debug 构建通过；`target/debug/lumendockd.exe` 与 `lumen-uia-helper.exe` 同目录 | `logs/cargo_build_debug.log`、`.exit` |
| `cargo build --release --workspace` | **0** | Release 构建通过；`target/release/lumendockd.exe` 与 `lumen-uia-helper.exe` 同目录 | `logs/cargo_build_release.log`、`.exit` |
| `python scripts/check_uia_helper_layout.py --profiles debug,release --diag --diag-profile release` | **0** | debug/release 均含 daemon/helper/hook；在 `路径 with space 测试` 目录运行 `uia-test` exit 0，含 `UIA target_x=` 与 `UIA_WARM` | `target/p2c0_2_final/layout_check/layout_check.json`、`uia_test_spaced_unicode.log`、`logs/layout_check.log/.exit` |
| `python -m py_compile scripts/e2e_test.py scripts/check_uia_helper_layout.py` | **0** | 脚本语法通过 | 终端记录（本轮） |
| `python target/p2c0_2_final/final_probes.py` | **0** | `path_spawn`：空格/Unicode 目录真实调度器解析 `target_x=825 outcome=unique via=appid`，helper 退出；`timeout_recovery`：2 次 timeout（2268.9ms / 2101.2ms）、2 个 helper 均退出、daemon 存活；`shutdown_active`：活动挂起 helper 下 exit 0 / 13.7ms、无残留 | `target/p2c0_2_final/probes.json`、`probes/*/daemon.log` |
| `python target/p2c0_2_final/corrupt_probe.py` | **0** | 0 字节 helper → `reason=create_process`；daemon 存活、exit 0 / 11.1ms、无 helper | `target/p2c0_2_final/corrupt_probe.json` |
| `python target/p2c0_2_final/cpu_exit_probe.py` | **0** | 20ms 采样 147 点；Handle 101→98；CPU 恒定 `0.0156s`，增量 `0.0000s`，`nonzero_steps: []`；daemon close exit 0 / 7.4ms | `target/p2c0_2_final/cpu_exit/cpu_exit.json` |

> 说明：`final_probes.py`、`corrupt_probe.py`、`cpu_exit_probe.py` 为本轮临时定点探针，位于 gitignored `target/p2c0_2_final/`；未修改/覆盖 `target/p2c0_2_acceptance/` 或 `target/p2b_evidence/` 历史证据。`path_spawn` 的 `target_x=825` 为当前任务栏布局下 `lumen-test-app` 按钮中心（历史验收时布局为 693）；断言使用 `outcome=unique via=appid` 且非零，不硬编码布局坐标。

---

## 五、关键证据路径

### 5.1 本轮收尾（`target/p2c0_2_final/`）

- `logs/cargo_test.log` / `.exit`、`logs/cargo_build_debug.log` / `.exit`、`logs/cargo_build_release.log` / `.exit`
- `logs/layout_check.log` / `.exit`
- `layout_check/layout_check.json`、`layout_check/uia_test_spaced_unicode.log`
- `probes.json`、`probes/path_spawn/daemon.log`、`probes/timeout_recovery/daemon.log`、`probes/timeout_recovery/stub_spawns.log`、`probes/shutdown_active/daemon.log`、`probes/shutdown_active/stub_spawns.log`
- `corrupt_probe.json`、`probes/corrupt_helper/daemon.log`
- `cpu_exit/cpu_exit.json`、`cpu_exit/daemon.log`
- 临时探针脚本：`cpu_exit_probe.py`、`final_probes.py`、`corrupt_probe.py`

### 5.2 历史证据（未修改，继续保留）

- 定点集成验收：`target/p2c0_2_acceptance/`（`results/acceptance_summary.json`、`results/cache_hit_degraded.json`、`results/daemon_exit_active_helper.json`、`results/dedup.json`、`results/modules_full.json`、`cases/*`、`logs/*`、`cases/main_real/idle_samples.json`）
- 实现阶段证据：`target/p2c0_2_evidence/`（`runs/group_B_helper_final/summary.json`、`runs/group_B_helper_idle20/summary.json`、`stub_runs/results.json`、`stub_dir/`）
- P2-B 历史证据：`target/p2b_evidence/`（`e2e/`、`e2e_syscommand/`、`first_anim/`、`fastpath/`、`p2b_results.json`、`uia_test_notepad.txt`、`uia_test_explorer.txt`）

---

## 六、P0 门禁与当前状态对照

| 门禁 | 要求 | 当前证据 | 状态 |
| :--- | :--- | :--- | :--- |
| daemon Handle Count | ≤120 | 历史验收：冷启动 90 → 首次解析后 101 → 空闲 103–106（末值 103）；本轮未重跑 34.5s 空闲采样 | **PASS（历史验收；最终验收建议复测）** |
| daemon Threads | ≤6 | 历史验收：5–6（max 6） | **PASS（边界 6；历史验收）** |
| daemon Private WS | 均值 ≤15 MB，p95 ≤15 MB | 历史验收：34.5s 空闲 mean 0.960 MB、max 0.973 MB、末值 0.965 MB（QWS 末值 0.934 MB） | **PASS（历史 34.5s；10min 正式采样 NOT VERIFIED）** |
| daemon Private Bytes | 均值 ≤20 MB | 历史验收：mean 1.424 MB、末值 1.430 MB | **PASS（历史）** |
| 空闲 CPU 平均 | ≤0.1% 单核 | 历史验收：0.0156s / 34.552s ≈ 0.045%；本轮探针退出路径 0.0000s | **PASS（历史平均）** |
| 空闲 CPU 1s 峰值 | ≤0.5% 单核 | 未做正式 1s 峰值采样；历史单 tick 15.625ms 若落在 1s 窗口需正式复核 | **NOT VERIFIED** |
| daemon 不加载 UIA COM | 不加载 `uiautomationcore.dll` / `UiaManager.dll` | 历史验收：pre/post/idle/全量模块均无；源码无 UIA/COM 调用；`cargo tree` 无 `windows` crate/UIA feature；本轮未改变 daemon 依赖 | **PASS（历史 + 静态未变）** |
| Helper 正常查询退出 | 单任务退出、无残留 | 历史验收 + 本轮 `path_spawn`/`timeout_recovery`/`shutdown_active`/`corrupt_probe` 均无残留 | **PASS** |
| Helper 超时/异常回收 | 硬超时、崩溃、畸形响应、管道断开 | 历史替身故障注入 + 本轮 `timeout_recovery`（TerminateJobObject 路径，2 次超时后恢复） | **PASS（替身故障注入）** |
| daemon 退出/强杀回收 | 无孤儿 helper | 历史验收（正常退出/强杀）+ 本轮 `shutdown_active`（exit 0 / 13.7ms，helper 退出） | **PASS** |
| 并发/去重/无界积压 | 单并发、队列上限 8、过期 5s、去重、速率/退避/熔断 | 历史验收 stress/ dedup + 单元测试（dedup、stale queue、backoff/circuit、shutdown） | **PASS（定点）** |
| 旧响应污染 | request_id/字段/布局/PID 校验 | 协议单测 + 调度器单测（request_id、helper_pid、超长响应、tray/app identity） | **PASS** |
| P2-B 定位/安全失败/cache hit/cache miss/动画 | 不回归 | 历史验收定点通过；本轮仅 `path_spawn` 与 `layout` 诊断触发 UIA；完整 10/10 与 syscommand 3/3 未重跑 | **定点 PASS；完整矩阵 NOT VERIFIED（待最终验收）** |
| Helper 缺失/损坏降级 | 不崩溃、不循环 spawn、安全失败 | 历史 `helper_missing` + 本轮 `corrupt_probe`（`create_process`） | **PASS** |
| 10 分钟正式稳态 / 10k 动画 / 8h idle / Explorer 重启 | P0 长跑项 | 未执行 | **NOT VERIFIED** |
| 真实 provider 永久挂起 | 真实 provider 阻塞下硬超时 | 仅替身 `hang` 验证；真实 helper 查询约 0.17–0.85s | **NOT VERIFIED** |
| 多显示器/高 DPI/其他语言/自动隐藏/顶部侧边任务栏 | 兼容性 | 仅当前单屏中文桌面 | **NOT VERIFIED** |
| 受限/嵌套 Job、受限令牌、Job 分配失败 | 安全降级 | 未构造；代码 fail-closed（`job_create`/`job_assign` 失败不运行无 Job helper） | **NOT VERIFIED** |

---

## 七、最终集中验收待执行清单

以下为**尚未执行**的最终验收步骤（不得报告为 PASS）：

1. **基线确认**：确认工作区全部修改已评审；不 reset/checkout/stash；保留历史证据目录。
2. **构建与布局**：
   - `cargo test --workspace --no-fail-fast`（应保持全部通过，含本轮新增测试）
   - `cargo build --release --workspace`（必须使用 workspace，确保 helper 与 daemon 同目录；不要只用 `-p lumendockd`）
   - `python scripts/check_uia_helper_layout.py --profiles debug,release --diag`
3. **正式 P0 资源采样**：
   - 按 P0 原始流程启动后等待 10 分钟，执行 60s×1s 采样；
   - 单独计算 1s 粒度 CPU 峰值，并如实记录 supervisor 空闲退出可能出现的单 tick（15.625ms）；不得为美化数字改变统计口径或阈值；
   - 确认 Handle ≤120、Threads ≤6、PWS/PB/CPU 达标；确认 daemon 模块列表仍无 `uiautomationcore.dll` / `UiaManager.dll`。
4. **P2-B 完整回归**（本轮按要求未跑动画）：
   - `python scripts/e2e_test.py --cycles 10 --out target/p2c_final_accept/e2e`
   - `python scripts/e2e_test.py --trigger syscommand --cycles 3 --out target/p2c_final_accept/e2e_syscommand`
   - 确认更新后的断言通过（`E2E_ASSERTIONS_OK`）、`UIA_RESOLVED ... outcome=unique via=Some("appid")`、全部 `ANIM target_x` 与解析值一致、无错误 960 目标、helper 失败 0、helper 退出无残留。
5. **长跑 Soak**：10,000 次动画、8h idle、Explorer 20 次重启；观察 Handle/Threads/PWS/PB/Helper 残留。
6. **真实 provider 永久挂起**（如可构造）：验证 2000ms 硬超时、Job 终止与后续恢复；若不可构造，继续以替身 `hang` 证据并明确标注 NOT VERIFIED。
7. **兼容性环境**：多显示器/高 DPI/非中文系统/自动隐藏/顶部或侧边任务栏；受限/嵌套 Job、受限令牌环境。
8. **最终验收报告**：汇总修改前后资源、进程/DLL 证据、测试命令与真实退出码、NOT VERIFIED 清单；由人工复核后决定是否提交/推送。

---

## 八、已知残余风险与边界（不阻断本阶段收尾）

1. **P2-B F-1 / F-3**：`appid_matches_window` 的 stem 子串匹配（如 `code` 与 `OpenAI.Codex`）与标题短词/rect 上界规则按 P2-B 冻结记录保留；本阶段未改变解析语义（架构设计 §13.1 明确后续单独收紧并补测试）。
2. **独立配置 kill switch**：未新增运行时配置开关；Helper 缺失/损坏/Job 不可用/连续失败均安全降级（不写缓存、保留光标快速路径与既有缓存），移除 `lumen-uia-helper.exe` 即等价安全 kill switch。
3. **同用户恶意进程**：Helper 仅使用匿名管道与句柄白名单、无命名对象；但 Windows 同用户/调试权限进程仍可篡改同用户进程（OS 信任边界），本轮新增 helper PID 对照与严格协议校验，不声称防御拥有调试权限的恶意同用户进程。
4. **BSTR 分配**：`bstr_to_string()` 在额外 `String` 转换前检查 BSTR 长度；provider 自身返回的 BSTR 分配仍由 UIA/COM 控制，由 Helper 进程隔离与 2000ms 硬超时兜底。
5. **Helper 模块逐实例采样**：历史验收中 `main_real` 与 `stress` 3/5 Helper 捕获到 `uiautomationcore.dll`/`UiaManager.dll`；2/5 因寿命短未采到模块并集（句柄/线程峰值一致且均退出）。
6. **单独 `cargo build -p lumendockd` 不会构建 helper**：最终发布必须使用 workspace 构建并检查同目录布局；运行时 helper 缺失会安全降级但无法 UIA 解析。
7. **`shutdown()` 500ms 超时**：若 supervisor 在 500ms 内未结束，shutdown 不关闭 Job 句柄以避免句柄竞态，由 daemon 进程退出时 OS 关闭 Job（`KILL_ON_JOB_CLOSE` 终止 helper）；仅在进程不退出而反复调用 shutdown 的非常规场景可能保留句柄，非当前 daemon 生命周期路径。
8. **CPU 1s 峰值**：本轮仅验证退出路径无忙循环；P0 1s 峰值仍需正式采样，可能观察到 supervisor 空闲退出的一次 15.625ms tick。

---

## 九、交付状态

- 已修改/新增文件见第二节；所有既有未提交修改、历史验收报告、`target/p2c0_2_acceptance/`、`target/p2c0_2_evidence/`、`target/p2b_evidence/` 均保留。
- 未执行 reset、checkout、stash；未提交、未推送；未进入 F5-2 或其他阶段。
- 本轮仅做快速编译与定点验证；未重跑 180s 空闲、完整 A–F 矩阵、长时间 Soak 或 10 轮动画。
- **等待人工审核**；审核通过后再执行第七节最终集中验收清单。
