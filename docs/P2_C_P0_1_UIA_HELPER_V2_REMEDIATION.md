# P2-C-P0-1：Lumen Dock UIA Helper v2 最终验收失败归因与修复准备

> 日期：2026-12-26  
> 仓库：`G:\Github-Warehouse\Lumen Dock`  
> Git 基线：`main` @ `7b3fda92e8be88ec36ccdc1045186f5e2ea045be`（未提交工作区；未 reset/checkout/stash）  
> 当前报告：`docs/P2_C_P0_1_UIA_HELPER_FINAL_ACCEPTANCE.md`（最终集中验收 FAIL 记录，保留不覆盖其结果）  
> 历史报告备份：`target/p2c_final_acceptance/historical/P2_C_P0_1_UIA_HELPER_FINAL_ACCEPTANCE.previous.md`（v1 定点验收记录）  
> 本阶段结论：**已完成 FAIL 归因与最小修复；当前 v2 源码/Release 构建/单测/真实 daemon-helper 快速冒烟已恢复通过；完整集中验收需按下一阶段计划重跑。**

---

## 一、工作区基线

### 1.1 Git 与工作区状态

- HEAD：`7b3fda92e8be88ec36ccdc1045186f5e2ea045be`；分支：`main`。
- 工作区为 dirty 未提交状态，包含既有 F5/P2-C/P0-2 未提交修改与本阶段 v2/修复修改；未执行 reset、checkout、stash、clean、提交或推送。
- 未删除任何原始实验数据；历史证据目录 `target/p2c0_2_acceptance/`、`target/p2c0_2_evidence/`、`target/p2c0_2_final/`、`target/p2b_evidence/` 保留。
- 验收期间（2026-12-26 12:38:55–12:39:31）发现外部并发修改：4 个 v2 文件被改为新协议骨架，但未同步 daemon/`uia.rs`；该状态已在当前报告记录为 FAIL 根因。本阶段将 v2 集成补齐并重建 Release。

### 1.2 当前 v2 协议/实现基线

| 项目 | 当前值 | 说明 |
| :--- | :--- | :--- |
| 协议版本 | `PROTOCOL_VERSION = 2` | 请求 56B / 响应 136B（v1 为 44B/96B） |
| 请求字段 | `request_id, tray_hwnd, app_hwnd, target_pid, deadline_ms, target_create_time, flags, reserved` | 新增目标 PID + 进程创建时间绑定 |
| 响应附加字段 | `app_create_time, button_rect, monitor_rect` | 新增按钮矩形与 monitor 校验 |
| Helper 协议模式 | one-shot；56B stdin / 136B stdout；stdin 有界等待 1500ms；`uia-test` 仅 lookup 诊断 | 已移除 `uia-invoke`；helper 源码中 Invoke 代码已删除 |
| daemon 调度 | 单 supervisor、单 Helper、Job `KILL_ON_JOB_CLOSE` + `ActiveProcessLimit=1`、硬超时 2000ms | 沿用 v1 已验证资源与回收路径 |
| daemon 缓存 | 键为 HWND；校验 taskbar HWND/rect、TTL、**目标 PID+创建时间** | 本阶段最小补充，防 PID/HWND 复用误命中 |
| Release 二进制 | `lumendockd.exe` 13:07:54（454144 B）；`lumen-uia-helper.exe` 13:07:53（234496 B） | 已按当前 v2 源码重建 |

### 1.3 当前文件指纹（SHA-256 前缀）

| 文件 | SHA-256 前缀 |
| :--- | :--- |
| `crates/uia-helper-protocol/src/lib.rs` | `B1D1C25884668C93` |
| `crates/uia-helper/src/main.rs` | `170403F22B79932E` |
| `crates/uia-helper/src/uia.rs` | `C8EB1AE3A03C7086` |
| `crates/daemon/src/uia_scheduler.rs` | `9CE280F4F50718EE` |
| `crates/daemon/src/daemon.rs` | `41FBBAFA3069BDC0` |
| `target/release/lumendockd.exe` | `2469D3AE86671ED4` |
| `target/release/lumen-uia-helper.exe` | `1817D27F6F1354FB` |

### 1.4 当前报告与历史报告差异

- `target/p2c_final_acceptance/historical/...previous.md`：上一轮 **v1（44/96）** 定点集成验收报告，结论为 CONDITIONAL PASS，包含 v1 的 10 分钟 P0/功能/清理证据，但未完成 8h/10k/Explorer20 等长周期项目。
- `docs/P2_C_P0_1_UIA_HELPER_FINAL_ACCEPTANCE.md`：本轮最终集中验收报告，因验收期间外部并发修改造成 v2 源码不可编译、Release 二进制仍为 v1，判定 **FAIL**。其保留的 v1 二进制 10 分钟 P0 数据仅作历史参考，不能代表 v2。
- 本文件：FAIL 归因、最小修复记录与下一阶段集中验收计划；不修改历史报告/原始数据。

---

## 二、FAIL 根因分类

按“实际产品缺陷 / 验收门禁未满足 / 仅未执行 / 测试工具或隔离环境缺失 / 已有实现证据不足”分类：

| 编号 | 现象 | 分类 | 证据与判断 |
| :--- | :--- | :--- | :--- |
| R-1 | 当前 v2 源码 `cargo check --workspace` exit 101（7 个错误）：`uia_scheduler` `Request::new` 参数数不符 1 个；`uia-helper` `verify_target_identity` 缺失 ×2、`matched_rect` 缺失 ×3、`lookup_protocol` 参数数不符 ×1 | **实际产品缺陷（集成不完整）** | `crates/uia-helper-protocol/src/lib.rs` 与 `uia-helper/src/main.rs` 已升级 v2，但 `uia-helper/src/uia.rs`、`daemon/src/uia_scheduler.rs`、`daemon/src/daemon.rs` 未同步；源码无法构建 |
| R-2 | v2 协议测试 `error_code_and_geometry_consistency_for_each_status` 失败（2 处未切换 status，却按 Unresolved/HelperError 断言） | **实际测试缺陷（已引入的新版本缺陷）** | 编译修复后 `cargo test --workspace` 报该测试 panic；修正测试状态字段后通过 |
| R-3 | `uia-helper` v2 已移除 `uia-invoke` 模式，但 daemon CLI 仍暴露并转发 `uia-invoke` → 运行时必然失败；且 helper `uia.rs` 仍保留死代码 Invoke 实现 | **实际产品缺陷（安全接口/回归）** | 对齐 P0-3 Batch A P1-1“移除生产 Invoke”；已从 daemon CLI 和 helper `uia.rs` 删除 Invoke 路径/代码 |
| R-4 | Release 二进制（12:34:48/49）早于 v2 源码修改（12:38/12:39）；实测仍为 v1 44/96 | **验收门禁未满足（构建产物与源码不一致）** | 已重建 Release（13:07:53/54），v2 快速冒烟通过 |
| R-5 | 10 分钟 P0 数据采集于 v1 过期二进制（12:35–12:46）；当前 v2 未重新执行正式 10 分钟 P0 | **已有实现证据不足 + 当前门禁未满足** | 现有 v1 数据（Handles 98/Threads 4/PWS 0.363MB/PB 1.246MB/CPU 0%）不能用于 v2 签收；属于下一阶段必要门禁，不判定为 v2 产品缺陷 |
| R-6 | v2 下未重新执行：P2-B 完整 10/10 与 syscommand 3/3、完整故障矩阵、Helper 逐实例模块捕获等 | **仅本轮未执行 / 证据不足** | 不是源码缺陷；历史 v1 证据与 v2 不对应，需下一阶段集中验收重跑 |
| R-7 | 8 小时空闲、10,000 次动画、Explorer 20 次重启、真实 provider 永久挂起、真实 ETW 定时器/磁盘轨迹、多显示器/高 DPI/其他语言/自动隐藏、嵌套 Job、GPU Engine | **仅未执行 / 测试环境缺失** | 未执行，不以短测/ mock 替代；ETW 非管理员被拒（Access denied）；Explorer 重启无隔离环境且缺少自动重注入实现（见 R-8） |
| R-8 | daemon 未实现 `TaskbarCreated` 自动重新注入 Explorer Hook；仅启动时 `--inject-explorer` 注入一次；UIA 缓存会按 taskbar HWND/rect/PID 失效 | **既定 P0 需求缺口（超出 UIA Helper v2 本阶段范围）** | `P0_ARCHITECTURE_PROPOSAL.md` 与 `P0_PERFORMANCE_BUDGET.md` H2 要求 Explorer 重启后重注入/重启循环保护；但 P0-3 批次 A/B/C（`P2_C_P0_2_1...` §11）只覆盖 UIA Helper 协议/调度/daemon 异步接入，不含 Explorer watcher。最小设计见 §五，未在本阶段擅自实现 |
| R-9 | 上一轮功能矩阵 `main_real` 缓存命中动画出现 target_x 869→227/310；测试监控对极短 stub helper 漏记 exit_code | **测试工具/隔离环境缺失** | 与验收期间外部桌面/光标并发活动及 4ms 轮询监控有关，非确认的 v2 产品缺陷；下一阶段必须在隔离桌面运行并保留 watcher 句柄等待退出码 |
| R-10 | 上一轮报告中的 `0.0156s` CPU 峰值疑点 | **已定性为测量/线程退出量化，非产品忙循环** | v1 10 分钟实测等待 600s 与正式 60s 均 CPU 0.0%；代码无空闲轮询（Condvar 15s 等待）；15.625ms=一个 64Hz tick。v2 未改该空闲路径；v2 正式 10 分钟仍需按计划复核 |

---

## 三、真实缺陷清单与本阶段已修复内容

### 3.1 已修复（最小、可验证）

| # | 修复内容 | 涉及文件 | 验证 |
| :---: | :--- | :--- | :--- |
| 1 | 补齐 v2 protocol/helper 调用链：`UiaLookup`/`ProtocolLookup` 增加 `matched_rect`；新增 `verify_target_identity(app, target_pid, target_create_time)`（校验 HWND、PID、进程创建时间，返回 `TargetHwndDestroyed`/`TargetChangedDuringQuery`/`WindowInfoUnavailable`）；`lookup_protocol` 改为 `(tray, app, tray_rect, monitor_rect, target_pid, target_create_time, deadline)`；Unique 必须通过 `button_rect_valid`（否则 `Unresolved(MatchedRectInvalid)`）；查询前后校验目标身份 | `crates/uia-helper/src/uia.rs`、`crates/uia-helper-protocol/src/lib.rs`（公开 `button_rect_valid`） | `cargo test -p uia-helper`（10 passed）、真实桌面 helper_protocol 测试、v2 冒烟 |
| 2 | 更新 helper 进程集成测试到 v2：56B 请求 / 136B 响应、`PROTOCOL_VERSION=2`、真实桌面请求携带 Shell_TrayWnd PID 与创建时间 | `crates/uia-helper/tests/helper_protocol.rs` | `cargo test --workspace`（40 passed / 0 failed / 2 ignored） |
| 3 | 删除生产 Invoke 残留：移除 helper `UiaInvokeResult`/`invoke_taskbar_button` 及 InvokePattern/Legacy 导入；移除 daemon `uia-invoke` CLI 分支/转发与 usage | `crates/uia-helper/src/uia.rs`、`crates/daemon/src/daemon.rs`、`crates/daemon/src/main.rs` | 编译/测试通过；v2 冒烟确认仅 `uia-test`/lookup 可用 |
| 4 | daemon `win.rs` 增加 `get_process_creation_time(pid)`（FILETIME 非 0 64 位值）；daemon `target_for` 捕获当前 HWND 的 PID/创建时间并传入 scheduler；`request_lookup`/`PendingRequest` 携带身份字段；`run_one_helper` 以 v2 6 参数构造 Request | `crates/daemon/src/win.rs`、`crates/daemon/src/daemon.rs`、`crates/daemon/src/uia_scheduler.rs` | `cargo test --workspace`；v2 真实 daemon 冒烟 |
| 5 | daemon 缓存升级：`CacheEntry` 增加 `pid`/`create_time`，`cache_entry_valid`/`cache_get`/`cache_put`/`cache_put_lookup_result` 全部校验目标进程身份，防 HWND 复用/PID 复用误命中；保留 TTL/布局/容量/F-2 时间守卫 | `crates/daemon/src/daemon.rs` | `cache_entry_valid_checks_layout_pid_identity_and_ttl`、`cache_put_is_bounded_and_cache_get_invalidates`、`cache_put_lookup_result_does_not_overwrite_newer_entry` |
| 6 | daemon 写缓存前身份校验升级：`response_identity_matches` 额外校验当前 tray monitor_rect、响应/当前 app PID 与创建时间、tray PID/HWND/rect；`apply_outcome` 传入新参数；scheduler 单测补充对应断言 | `crates/daemon/src/uia_scheduler.rs` | scheduler 17 passed（含 `response_identity_matches_checks_tray_and_app`） |
| 7 | 修正 v2 协议测试两处缺失的 `status` 赋值（原测试把 Ambiguous 当作 Unresolved/HelperError 断言） | `crates/uia-helper-protocol/src/lib.rs` | `cargo test --workspace` 4/4 protocol tests 通过 |
| 8 | 重建 Release workspace 二进制（v2 协议一致）并验证 daemon-helper 真实握手 | `target/release/`、验证脚本/证据 | 见 §3.2 |

### 3.2 修复后的快速定点验证（本阶段执行）

| 命令/验证 | 退出码 | 结果 | 证据 |
| :--- | ---: | :--- | :--- |
| `cargo test --workspace --no-fail-fast` | **0** | **40 passed / 0 failed / 2 ignored**：geometry 5、lumendockd 17（+2 ignored）、uia-helper 10、helper_protocol 4、uia-helper-protocol 4 | `target/p2c_final_acceptance/logs/cargo_test_v2_final.log/.exit` |
| `cargo clippy --workspace --all-targets` | **0** | 无 error；既有 warnings 仍存在（lumen-hook 11、lumendockd 22/25 test、uia-helper 2） | `target/p2c_final_acceptance/logs/cargo_clippy_v2_fix.log` |
| `cargo build --release --workspace` | **0** | 生成 v2 Release：`lumendockd.exe` 13:07:54、`lumen-uia-helper.exe` 13:07:53 | `logs/cargo_build_release_v2_final.log/.exit` |
| `python scripts/check_uia_helper_layout.py --profiles debug,release --diag --diag-profile release` | **0** | debug/release 同目录布局通过；空格/Unicode 路径 `uia-test` exit 0，输出含 `button_rect` | `logs/layout_check_v2.log`、`results/layout_check.json`（target/p2c_final_acceptance/layout_check） |
| `python target/p2c_final_acceptance/scripts/v2_smoke.py` | **0** | helper EOF exit 3；56B malformed exit 2 + 136B response；invalid tray exit 2 + 136B `TrayInvalid`；`uia-test` exit 0 + `button_rect`；真实 daemon 首次 miss `UIA_RESOLVED hwnd=0x3F06E0 target_x=869 outcome=unique via=appid elapsed=254.00`（trigger wall 544.9ms）；cache-hit restore/minimize 均 `target_x=869`，状态 `{iconic:false/true,cloaked:0}`；helper PID 27416 exit_code 0，寿命 266.8ms，peak 189/9/2.664MB/1.871MB；无 UIA DLL；daemon exit 0，无残留 | `target/p2c_final_acceptance/results/v2_smoke.json`、`logs/v2_smoke.log/.exit` |
| `python target/p2c_final_acceptance/scripts/v2_timeout_smoke.py` | **0** | 真实 daemon v2 + 真实挂起替身 helper：`UIA_HELPER_FAIL ... reason=timeout streak=1 exit=Some(57005) backoff_ms=500`，2.2119s 完成；helper 已退出、daemon 存活、exit 0 / 7.5ms、无残留 | `target/p2c_final_acceptance/results/v2_timeout_smoke.json`、`logs/v2_timeout_smoke.log/.exit` |

> 说明：本轮未重跑 10 分钟 P0、P2-B 10/10、syscommand 3/3、180 秒空闲、8h/10k Soak（按本阶段测试策略）；上述 40 passed 与两项快速冒烟只证明 v2 协议/构建/基本端到端与超时回收已恢复，不替代集中验收。

---

## 四、尚未修复内容（明确分类）

### 4.1 属于既定 P0 需求但超出 UIA Helper v2 本阶段范围

1. **Explorer 重启自动恢复 / `TaskbarCreated` 自动重注入未实现**  
   - 现状：daemon 仅在启动时按 `--inject-explorer`/`--inject-pid` 注入一次；`daemon_wndproc` 未注册 `TaskbarCreated`；没有 Explorer PID 监控、重注入、30s 重启计数/安全模式。已有 UIA 缓存按 taskbar HWND/rect/PID 失效、`uia_scheduler` 请求前/后复核 tray identity，可防止旧任务栏结果误缓存。
   - 判定：**是 P0 总体产品需求**（`docs/P0_ARCHITECTURE_PROPOSAL.md`、`docs/P0_PERFORMANCE_BUDGET.md` H2），但**不是 P0-3 UIA Helper v2 批次 A/B/C 的已列任务**（`docs/P2_C_P0_2_1_WORKSPACE_DRIFT_AND_ARCHITECTURE_RECONCILIATION.md` §11）。本阶段未擅自实现；最小实现设计见 §五。
   - 影响：Explorer 20 次重启与“Explorer 重启后的恢复行为”在下一阶段集中验收前只能 NOT VERIFIED；若产品要求完整 P0，需另行批准并实现该功能后测试。

### 4.2 未在本阶段执行的验收门禁（不伪造通过）

- v2 的 10 分钟正式 P0 稳态（600s wait + 60s×1s）；v2 的完整故障矩阵；v2 的 P2-B 10/10 与 syscommand 3/3；Explorer 20 次重启；10,000 次动画；8 小时空闲；真实 UIA provider 永久挂起；真实 ETW 定时器/磁盘轨迹；多显示器/高 DPI/非中文/自动隐藏；受限/嵌套 Job；GPU Engine 0%。
- 上一轮 v1 数据仅保留为历史证据，不作为 v2 结果。

### 4.3 其他已知残余/后续改进项

- daemon/scheduler 时间戳仍使用 `SystemTime` 墙钟（`now_ms`），未改为单调 `Instant`（P0-3 Batch B 待办；本次不扩大范围）。
- `cargo fmt --all -- --check` 仍因既有 10 个文件格式漂移失败（新增/修改 UIA 核心文件已 rustfmt）；未全仓重排以免无关 diff。
- `docs/P2_C_P0_2_UIA_HELPER_ARCHITECTURE_DESIGN.md` 与旧验收清单仍描述 v1 44/96 协议，需在下一阶段同步 v2 56/136 与 target PID/create_time/button_rect 契约。
- P2-B 解析已知残余 F-1（stem 子串）/F-3（标题短词/rect 上界）沿用原冻结决定，未扩大修改。
- `scripts/explorer_test.py` 仍引用已移除的 `uia-invoke` 诊断命令（历史脚本，非本阶段验收入口）。
- Helper 模块逐实例捕获在部分短生命周期实例上可能因采样竞态为空；daemon 模块列表无 UIA DLL 的检查不受影响。

---

## 五、Explorer 重启恢复最小实现设计（未实施，供后续批准）

若将 R-8 纳入下一阶段（或 P1）：最小改动位于 daemon，不需要修改 Hook 协议/共享内存：

1. 在 `run_daemon` 消息窗口：`RegisterWindowMessageW("TaskbarCreated")`，在 `daemon_wndproc` 收到该消息时向控制/管理逻辑投递一次重启事件（或设置事件标志）；不新增网络/文件/注册表/命名对象。
2. 重启处理（单线程，避免阻塞主消息循环）：
   - 记录时间戳，30s 内计数；超过阈值（如 5 次）进入安全模式：记录日志、清空 UIA/taskbar 缓存、不再注入，需人工/下次启动恢复；
   - 使用 `FindWindowW("Shell_TrayWnd")` 带退避等待新任务栏（最多数秒），读取新 Explorer PID（`GetWindowThreadProcessId`）与创建时间；
   - 若 PID 与上一成功注入的 Explorer 不同且非 0，调用现有 `win::inject_dll(new_pid, hook_dll)`；失败记录并走安全模式/退避，不重启循环；
   - 清空 `uia_cache`（新增内部 `uia_cache_clear()`，不改变 TTL/容量规则）并丢弃旧 taskbar 关联缓存；旧 Explorer 已退出，旧 Hook 自然卸载（不调用 `FreeLibrary`）。
3. 资源/安全：无空闲轮询；仅由 `TaskbarCreated` 事件驱动；所有路径 fail-closed；日志不打印窗口标题/exe 路径。
4. 验证：仅在隔离 VM/Windows Sandbox 中执行 Explorer 重启 20 次（空闲/动画混合），禁止在用户真实桌面强制杀 Explorer。

> 本阶段按“仅修复当前 v2 可确认缺陷、不擅自扩展功能”的决定，**未实施**上述设计；请人工决定是否纳入下一阶段范围。

---

## 六、NOT VERIFIED 清单（当前仍不通过）

1. v2 10 分钟正式 P0 稳态（600s wait + 60s×1s；Handle/Threads/PWS/PB/CPU 1s 峰值/GDI/USER/无 UIA DLL/Helper 峰值回收）。
2. v2 完整功能矩阵：P2-B 10/10、syscommand 3/3、同 HWND 去重、cache hit/miss、Helper 缺失/损坏/超时/崩溃/畸形、daemon 退出/强杀、5 窗口并发。
3. 真实 UIA provider 永久挂起（仅用真实替身 helper 进程挂起验证了 daemon 硬超时/Job 回收）。
4. Explorer 重启后的恢复行为与 Explorer 20 次重启（无自动重注入实现 + 无隔离 VM/Sandbox）。
5. 10,000 次动画（500ms–1s 间隔，≥约 83 分钟）。
6. 8 小时空闲 Soak。
7. 真实 ETW 定时器/磁盘轨迹（非管理员 `logman`/`wpr` 被拒；仅可用 GetProcessIoCounters）。
8. 多显示器 / 高 DPI / 非中文系统 / 自动隐藏 / 顶部或侧边任务栏。
9. 受限/嵌套 Job、受限令牌、Job 分配失败。
10. GPU Engine 0%。
11. Helper 逐实例模块捕获完整性（历史部分实例为空；daemon 无 UIA DLL 已有多轮证据）。

---

## 七、下一阶段集中验收计划与成功标准

> 前置条件：人工确认单一基线、冻结并发编辑；不重跑 180 秒测试/10k/8h 以外的无变化历史实验可复用，但 v2 必须重新执行以下门禁。

| 阶段 | 执行项 | 成功标准 |
| :--- | :--- | :--- |
| 基线 | 检查 HEAD/分支/工作区；确认无并发修改；核对 release 二进制与源码哈希 | 基线唯一、无并发写入；`cargo tree`/源码静态检查确认 daemon 无 UIA/COM；helper 同目录存在 |
| A 构建/静态 | `cargo test --workspace --no-fail-fast`；`cargo clippy --workspace --all-targets`；`cargo fmt`（或经批准的范围）；`cargo build --release --workspace`；`check_uia_helper_layout.py --diag` | test exit 0 且 0 failed；clippy exit 0（无 deny 错误）；fmt 对改动文件通过（或人工批准基线）；Release build exit 0；debug/release layout+diag exit 0；Helper/daemon 协议版本一致（v2 56/136） |
| A Helper/IPC | 直接 helper：EOF、短/超长/尾随输入、坏 magic/version/kind/flags/reserved、无效 tray、真实桌面 roundtrip；超时/崩溃/畸形响应用真实替身进程注入 | EOF exit 3；非法输入 exit 2 + 136B 合法错误响应；真实回包 136B 通过 `validate_for`；超时硬杀/回收且 daemon 恢复；无残留 Helper |
| B P0 资源 | 隔离桌面；启动后一次真实 cache miss + Helper 退出；等待 600s；正式 60s×1s 采样（PDH PWS + QWS 交叉校验）；采集 GDI/USER、I/O、1s CPU 峰值、模块列表、Helper 峰值/生命周期 | 正式 60s：Handle ≤120（且无 UIA 阶跃）、Threads ≤6、PWS 均值 ≤15MB（目标 5–10，p95 ≤15）、PB ≤20MB、CPU 平均 ≤0.1% 单核、1s 峰值 ≤0.5%（若出现 15.625ms 单 tick 如实记录并分析）、GDI/USER 稳定；daemon 模块无 `uiautomationcore.dll`/`UiaManager.dll`；空闲无 Helper 残留 |
| C 功能回归 | 隔离桌面重跑 `scripts/e2e_test.py --cycles 10` 与 `--trigger syscommand --cycles 3`；v2 真实 daemon 冒烟/故障矩阵；5 窗口并发；cache hit 删除 helper 后仍命中；target_unresolved；AppId 唯一；Helper 缺失/损坏/超时/崩溃/畸形；daemon 退出/强杀；Explorer 恢复（若已实现） | 10/10 与 3/3 全通过（`E2E_ASSERTIONS_OK`），所有 ANIM target_x 与 UIA_RESOLVED 一致且无 960 错位；首次 miss `target_unresolved` 且无动画；故障场景 daemon 存活/安全失败/无残留；max_concurrent=1；无孤儿进程 |
| D 长周期 | 隔离环境执行：10,000 次动画（500ms–1s 间隔）；8 小时空闲（每 30s 采样）；Explorer 20 次重启（需先批准/实现自动重注入）；ETW（管理员或隔离环境） | 10k：PB 相对基线增长 <5MB、WS 增长 <5MB、Handles/GDI/USER 回基线 ±10、无幽灵窗口/无 Helper 残留；8h：热身后 PB 增长 <1MB/h 且总 <3MB、PWS ≤15MB、Handles 无单调上升、CPU 总量 ≤0.1%/核、无 Helper 残留；Explorer 20：daemon 不崩、无崩溃循环、每次重注入成功或安全模式有明确记录、无残留 cloak/transitions；ETW 证明无空闲磁盘写入/周期定时器 |
| 最终报告 | 生成/更新 `docs/P2_C_P0_1_UIA_HELPER_FINAL_ACCEPTANCE.md`，保留原 FAIL 报告备份与历史数据；逐项列出 PASS/CONDITIONAL/FAIL 与 NOT VERIFIED | 所有硬门禁有原始 PID/创建时间/退出码/日志/CSV/命令退出码；未执行项目明确 NOT VERIFIED，不伪造 PASS |

---

## 八、交付状态

- 已修改/新增产品源码（v2 集成修复）：`crates/daemon/src/win.rs`、`crates/daemon/src/daemon.rs`、`crates/daemon/src/main.rs`、`crates/daemon/src/uia_scheduler.rs`、`crates/uia-helper/src/uia.rs`、`crates/uia-helper/tests/helper_protocol.rs`、`crates/uia-helper-protocol/src/lib.rs`；`crates/uia-helper/src/main.rs` / `win.rs` 保留外部 v2 修改并完成联动；Release 二进制已重建。
- 已新增本报告：`docs/P2_C_P0_1_UIA_HELPER_V2_REMEDIATION.md`；最终 FAIL 报告与历史备份均保留。
- 未提交、未推送；未 reset/checkout/stash；未修改历史原始数据；未执行 8h、10k、180s 或完整集中矩阵。
- **停止并等待人工复审**；复审批准后按第七节执行下一阶段集中验收。
