# P2-C-P0-1：Lumen Dock UIA Helper v2 最终集中验收报告

> 日期：2026-12-26  
> 仓库：`G:\Github-Warehouse\Lumen Dock`  
> 基线：`main` @ `7b3fda92e8be88ec36ccdc1045186f5e2ea045be`（未提交工作区；未 reset/checkout/stash）  
> 协议：v2（56B 请求 / 136B 响应）  
> 验收证据目录：`target/p2c_v2_final_acceptance/`（独立于历史 `target/p2c_final_acceptance/`、`target/p2c0_2_acceptance/` 等；未覆盖历史原始数据）  
> 原 FAIL 报告备份：`target/p2c_v2_final_acceptance/historical/P2_C_P0_1_UIA_HELPER_FINAL_ACCEPTANCE.v2_FAIL_previous.md`  
> 提交状态：未提交、未推送

## 最终结论：FAIL

判定依据（严格按“PASS：所有强制门禁通过；CONDITIONAL PASS：核心门禁通过且有明确批准的非阻断遗留项；FAIL：任何强制门禁失败”）：

1. **强制构建门禁失败**：
   - `cargo fmt --all -- --check` exit **1**（9 个既有文件存在 rustfmt 差异）；
   - `cargo clippy --workspace --all-targets --all-features -- -D warnings` exit **101**（lumen-hook 11、lumendockd 22/25 test、uia-helper 2 个 warnings 被提升为错误）。
2. **强制功能/长稳门禁未通过或未验证**：
   - 真实 UIA Provider 永久挂起未构造 → **NOT VERIFIED**（未用替身进程代替 Provider 挂起）；
   - Explorer 重启恢复与 Explorer 20 次重启：当前 daemon 无 `TaskbarCreated` 自动重注入实现，且无隔离 VM/Sandbox（开发机用户桌面禁止杀 Explorer）→ **NOT VERIFIED / 功能缺口**；
   - 10,000 次动画（500ms–1s 间隔，≥约 83 分钟）→ **NOT VERIFIED**；
   - 8 小时空闲 Soak → **NOT VERIFIED**；
   - 真实 ETW 定时器/磁盘轨迹非管理员被拒 → **NOT VERIFIED**；
   - 多显示器/高 DPI/其他语言/自动隐藏/受限 Job/Job 分配失败等环境项无对应环境 → **NOT VERIFIED**。
3. 本阶段已执行的 **构建（test/release）、版本一致性、v2 真实 daemon-helper 功能矩阵、P2-B 10/10、syscommand 3/3、10 分钟正式 P0 稳态采样** 等结果记录如下；这些通过项不能抵消上述强制门禁失败/未验证项。

---

## 一、构建与基础验证（实际退出码）

| 命令 | 退出码 | 结果 | 证据 |
| :--- | ---: | :--- | :--- |
| `cargo fmt --all -- --check` | **1** | FAIL：9 个既有文件有 rustfmt diff（capture.rs 8、daemon.rs 27、daemon/main.rs 5、render.rs 46、win.rs 13、geometry/lib.rs 6、hook/lib.rs 22、protocol/lib.rs 1、test-app/main.rs 7）。新增/修改的 UIA 核心文件已单独 rustfmt 通过 | `logs/cargo_fmt_check.log`、`.exit` |
| `cargo clippy --workspace --all-targets --all-features -- -D warnings` | **101** | FAIL：warnings as errors。lumen-hook 11（unused imports、`forget_non_drop`、collapsible_if、field_reassign_with_default、missing_safety_doc 等）；lumendockd 22（unused imports、too_many_arguments、manual_is_multiple_of、unused assignment、transmute 注解、raw pointer cast 等）；uia-helper 2（`quoted literal`/`unused variable`/等，详见日志）；lumendockd test 25 | `logs/cargo_clippy_deny.log`、`.exit` |
| `cargo test --workspace` | **0** | PASS：**40 passed / 0 failed / 2 ignored**：lumen-geometry 5、lumendockd 17（+2 ignored bench）、uia-helper 10、helper_protocol 4、uia-helper-protocol 4 | `logs/cargo_test.log`、`.exit` |
| `cargo build --release --workspace` | **0** | PASS：Release 构建完成；`lumendockd.exe` SHA-256 `2469D3AE...`、`lumen-uia-helper.exe` SHA-256 `1817D27F...` | `logs/cargo_build_release.log`、`.exit`、`results/release_sha256.txt` |
| Helper 与 daemon 版本一致性 | — | **PASS**：源码协议 `PROTOCOL_VERSION=2`、`REQUEST_SIZE=56`、`RESPONSE_SIZE=136`；两二进制均按当前源码构建；真实 v2 握手（`v2_smoke`）成功；helper `uia-test` 输出带 `button_rect` | `results/v2_smoke.json`、`results/environment_probe.json` |

> 说明：`target/p2c_final_acceptance/logs/` 中是修复阶段（上一阶段）的验证记录；本阶段独立证据在 `target/p2c_v2_final_acceptance/`。

---

## 二、功能验收矩阵

| 功能项 | 执行情况 | 结果 | 证据 |
| :--- | :--- | :--- | :--- |
| P2-B 10/10 | `python scripts/e2e_test.py --cycles 10 --out target/p2c_v2_final_acceptance/results/e2e` | **PASS（exit 0）**：10/10 状态全通过；`uia_resolved_count=1`（target_x=**913**，unique appid）；`anim_count=19`（>=18）；all_anim_targets_match=true；any_anim_960=false；target_fail_count=1（首次 miss 安全跳过）；helper_fail_count=0；metrics 20 行（19 ok / 1 target_fail）；`E2E_ASSERTIONS_OK` | `logs/e2e_10.log`、`.exit`、`results/e2e/e2_results.json`、`results/e2e/daemon.log` |
| syscommand 3/3 | `python scripts/e2e_test.py --trigger syscommand --cycles 3 --out target/p2c_v2_final_acceptance/results/e2e_syscommand` | **PASS（exit 0）**：3/3 状态通过；`uia_resolved_count=1`（target_x=913）；`anim_count=5`；all_anim_targets_match=true；any_anim_960=false；target_fail_count=1；helper_fail_count=0；metrics 6 行（5 ok / 1 target_fail）；`E2E_ASSERTIONS_OK` | `logs/e2e_syscommand.log`、`.exit`、`results/e2e_syscommand/e2_results.json` |
| UIA cache hit / miss | `v2_smoke.py`（真实 daemon + 真实 helper v2） | **PASS（exit 0）**：首次 miss `UIA_RESOLVED hwnd=0x121164 target_x=913 outcome=unique via=Some("appid") elapsed_ms=120.00`（trigger wall 269.8ms）；cache-hit restore/minimize 均 `target_x=913`，状态 `{iconic:false/true, cloaked:0}`；helper PID 35404 exit_code 0、寿命 104.5ms、峰值 215/10/2.773MB/1.977MB；无 UIA DLL；daemon exit 0 / 8.0ms | `results/v2_smoke.json`、`logs/v2_smoke.log`、`.exit` |
| 同 HWND 并发去重 | `v2_fault_matrix.py`（替身 sleep_crash 真实进程） | **PASS（exit 0）**：min/restore/min 3 事件仅 1 次 helper spawn（PID 29040，exit 9）；daemon 存活，close exit 0 / 5.5ms，无残留 | `results/v2_fault_matrix.json`、`cases/dedup/daemon.log` |
| Provider 永久挂起 | — | **NOT VERIFIED**：无法构造真实 UIA Provider 永久挂起场景；未用替身进程冒充该项。Helper 超时另项验证 | — |
| Helper 超时 | `v2_timeout_smoke.py`（真实 daemon v2 + 挂起替身 helper 进程） | **PASS（exit 0）**：`UIA_HELPER_FAIL ... reason=timeout streak=1 exit=Some(57005) backoff_ms=500`，2.114s；1 次 spawn（PID 5396）已退出；daemon 存活，close exit 0 / 5.2ms，无残留 | `results/v2_timeout_smoke.json`、`logs/v2_timeout_smoke.log`、`.exit` |
| Helper 崩溃 | `v2_fault_matrix.py`（替身 crash exit 7） | **PASS**：`reason=exit_nonzero exit=Some(7)`；helper PID 34928 退出；daemon 存活、close exit 0 / 8.3ms、无残留 | `results/v2_fault_matrix.json` |
| Helper 畸形响应 | `v2_fault_matrix.py`（替身 96B malformed） | **PASS**：`reason=protocol_length exit=Some(0)`（v2 期望 136B，96B 被拒）；helper PID 11000 退出；daemon 存活、close exit 0 / 6.1ms、无残留 | `results/v2_fault_matrix.json` |
| Helper 缺失 / 损坏 | `v2_fault_matrix.py` | **PASS**：缺失 `reason=helper_missing`（spawn 0，daemon exit 0/5.4ms）；0 字节 helper `reason=create_process`（daemon exit 0/6.0ms），均无残留 | `results/v2_fault_matrix.json` |
| daemon 正常退出（活动 helper） | `v2_fault_matrix.py`（替身 hang） | **PASS**：活动 helper PID 36228 存在时关闭 daemon，exit 0 / 7.5ms；helper 随后退出、可见列表 `[]`、daemon gone | `results/v2_fault_matrix.json` |
| daemon 异常退出/强杀（活动 helper） | `v2_fault_matrix.py` | **PASS**：强制 kill 返回 exit 1 / 4.6ms；活动 helper PID 33540 退出、无残留、daemon gone（Job KILL_ON_JOB_CLOSE 生效） | `results/v2_fault_matrix.json` |
| Explorer 重启恢复 | — | **NOT VERIFIED / 功能缺口**：daemon 无 `TaskbarCreated` 自动重新注入实现；无隔离 VM/Sandbox（P1-E2 §8 禁止在开发机杀 Explorer） | 代码审计 + `docs/P1_E2_HOOK_STABILITY_REPORT.md` §8 |
| Minimize/restore 动画 | P2-B 10/10、syscommand 3/3、v2_smoke | **PASS**：19/5/2 条动画 target_x 与解析一致；restore `{iconic:false,cloaked:0}`、minimize `{iconic:true,cloaked:0}` | 上述 e2e/v2_smoke 证据 |
| `target_unresolved` 安全失败 | e2e 10/10、syscommand 3/3、v2_smoke | **PASS**：首次 miss 均先 `target_for failed: target_unresolved`（metrics 1 条 target_fail），之后 cache 生效；无 960 中点回退 | `results/e2e/e2_metrics.csv`、`results/e2e_syscommand/e2_metrics.csv`、`cases/v2_real/daemon.log` |
| AppId 唯一性解析 | e2e 10/10、syscommand 3/3、v2_smoke、helper_protocol 真实桌面 | **PASS**：全部 `outcome=unique via=Some("appid")`；诊断 `uia-test` target_x=165（Explorer 固定按钮）unique appid；真实 helper 进程 roundtrip 通过 | `results/e2e/e2_results.json`、`results/v2_smoke.json`、`logs/cargo_test.log` |

---

## 三、资源与稳定性门禁

> 正式 10 分钟 P0 采样结果（v2 源码/Release 二进制）见本节后续数据；10,000 次动画、8 小时空闲、Explorer 20 次重启、真实 ETW 均未执行。

### 3.1 正式 10 分钟 P0 稳态采样（v2）

执行时间：P0 脚本 `target/p2c_v2_final_acceptance/scripts/p0_10min.py`；流程：启动 test-app + daemon v2（真实 Release）→ 一次真实 cache miss（helper 解析并退出）→ 等待 600s（每 1s 采样，10s 一次完整内存）→ 正式 60s×1s 完整采样 → 模块检查 → 正常退出。

| 阶段/指标 | 实测值 |
| :--- | :--- |
| 进程 | app PID **12584**（creation unix `1798261941.747` / 本地 13:12:21）；daemon PID **1564**（creation unix `1798261941.883` / 13:12:21）；Helper PID **34028**（creation unix `1798261943.163` / 13:12:23） |
| 首次 cache miss | `UIA_RESOLVED hwnd=0x2010C02 target_x=869 outcome=unique via=Some("appid") elapsed_ms=122.00`；触发到解析墙钟 **279.4 ms** |
| 冷启动 `pre` | Handle **96**，Threads **5**，Private Bytes **1.246 MB**，PDH Private WS **0.828 MB**，QWS **0.797 MB**，总 WS 7.504 MB（参考），GDI 0，USER 3，CPU 累计 0.0156s |
| 解析后 `post_trigger` | Handle **107**，Threads **6**，Private Bytes **1.348 MB**，PDH Private WS **0.895 MB**，GDI 0，USER 5，CPU 累计 0.0469s |
| Helper 峰值/生命周期（真实 v2 Helper） | PID 34028；观测寿命 **140.0 ms**；peak Handles **189**、peak Private Bytes **2.652 MB**、peak QWS PWS **1.871 MB**；exit_code **0**（句柄等待捕获）；`max_concurrent=1`；peak Threads 采样值为 1（4ms 轮询在 140ms 生命周期内仅采到 2 点，线程峰值受采样窗口限制；另见 `v2_smoke` 专项观测为 10；均不改变“Helper 独立、退出后无残留”结论）；触发后/关闭前/关闭后 Helper 列表均为 `[]` |
| 600s 等待采样（600 样本） | Handles **104–107**（mean 104.075，p95 104）；Threads **2–6**（mean 2.5617，p95 4）；Private Bytes **1.207–1.348 MB**（mean 1.2254）；WS 8.012–8.145 MB；GDI **0**；USER **4–5**；CPU 每样本 0.0%，累计增量 **0.0s** |
| 正式 60s×1s 采样（60 样本，span 60.001s） | Handle **104** 恒定（min/max/mean/p95=104）；Threads **4** 恒定；Private Bytes **1.273 MB** 恒定；**PDH Private WS mean/max 0.6328/0.633 MB**（p95 0.633）；**QWS Private WS mean 0.6018 MB**；总 WS 8.137 MB（仅参考，不替代 PWS）；GDI **0**；USER **4**；**CPU 全部样本 0.0%，累计增量 0.0s**（1s 峰值 0.0%）；I/O 首尾完全一致（ReadOps 1 / 136B，WriteOps 7 / 370B，Other 211 / 5734B），**60s 无读写增量** |
| daemon UIA DLL | `pre_modules_uia=[]`、`post_trigger_modules_uia=[]`、`formal_modules_uia=[]`（无 `uiautomationcore.dll`/`UiaManager.dll`） |
| 关闭 | daemon exit_code **0**，exit_dt **4.5 ms**，daemon PID 消失；`helper_pids_after_close=[]` |

**P0 门禁判定（v2 实测）**：

| 门禁 | 阈值 | 实测 | 判定 |
| :--- | :--- | :--- | :--- |
| Handle Count | ≤120 | 正式 60s 恒定 **104**（等待期间 max 107） | **PASS** |
| Threads | ≤6 | 正式 60s 恒定 **4**；等待 max 6 | **PASS** |
| Private Working Set 均值/p95 | ≤15 MB（目标 5–10） | PDH mean **0.6328 MB**，p95/max **0.633 MB**；QWS 交叉校验 0.602 MB | **PASS** |
| Private Bytes 均值 | ≤20 MB | 正式 60s 恒定 **1.273 MB** | **PASS** |
| 空闲 CPU 平均 | ≤0.1% 单核 | 600s 等待与正式 60s 全部样本 0.0%，累计增量 0.0s | **PASS** |
| 空闲 CPU 1s 峰值 | ≤0.5% 单核 | 1s 采样每样本 0.0%；未复现 15.625ms tick | **PASS** |
| daemon 不加载 UIA DLL | 无 UIA Runtime DLL | pre/post/formal 均 `[]` | **PASS** |
| GDI/USER | 稳定 | GDI 0；USER 4（post 5，空闲回落 4） | **PASS** |
| Helper 峰值资源/退出回收 | 仅诊断、退出无残留 | Helper peak 189 Handles / 2.652 MB PB / 1.871 MB PWS；exit 0；无残留 | **PASS** |
| 资源持续增长 | 稳态无增长 | 正式 60s 内 Handles/Threads/PB/PWS 恒定；等待期间无单调上升 | **PASS（10 分钟窗口）** |

**每分钟快照（600s 等待阶段）**：

| 等待时间 | Handles | Threads | Private Bytes MB | WS MB | CPU % |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 0s | 107 | 6 | 1.348 | 8.059 | 0.0 |
| 60s | 104 | 2 | 1.207 | 8.012 | 0.0 |
| 120s | 104 | 2 | 1.207 | 8.012 | 0.0 |
| 180s | 104 | 2 | 1.207 | 8.012 | 0.0 |
| 240s | 104 | 2 | 1.207 | 8.012 | 0.0 |
| 300s | 104 | 4 | 1.273 | 8.145 | 0.0 |
| 360s | 104 | 4 | 1.273 | 8.145 | 0.0 |
| 420s | 104 | 2 | 1.207 | 8.105 | 0.0 |
| 480s | 104 | 2 | 1.207 | 8.105 | 0.0 |
| 540s | 104 | 2 | 1.207 | 8.086 | 0.0 |
| 600s | 104 | 4 | 1.273 | 8.137 | 0.0 |

趋势：首次 miss 后 supervisor 空闲退出，Handles 从 107 降至 104 后恒定；线程数在 2–6 间波动（本机临时线程），≤6；Private Bytes 1.207–1.348 MB 稳定；CPU 600s + 正式 60s 全程 0.0%；Helper 仅 140ms 短生命周期并 exit 0；无 UIA DLL 加载。原始数据：`results/p0_10min.json`、`results/p0_summary.json`、`results/p0_all_samples.csv`、`results/resource_trend.svg`、`cases/p0_10min/daemon.log`。

### 3.2 10,000 次动画

**NOT VERIFIED**：P0 定义要求 500ms–1s 间隔循环 10,000 次（至少约 83 分钟）；本阶段未执行，未以短跑替代。P2-B 10/10 与 syscommand 3/3 仅覆盖 10/3 轮回归。

### 3.3 8 小时空闲 Soak

**NOT VERIFIED**：本阶段仅执行正式 10 分钟稳态；未执行 8 小时空闲，未用短测替代。

### 3.4 Explorer 20 次重启

**NOT VERIFIED（功能与隔离环境均缺失）**：
- 当前 daemon 仅在启动时注入 Explorer Hook 一次；`daemon_wndproc` 未处理 `TaskbarCreated`，无自动重注入、无 30s 重启循环保护；
- 当前为真实用户桌面，无隔离 VM/Windows Sandbox；`docs/P1_E2_HOOK_STABILITY_REPORT.md` §8 明确禁止在开发机强制杀 Explorer；
- 已提出最小实现设计（见 `docs/P2_C_P0_1_UIA_HELPER_V2_REMEDIATION.md` §五），但未在阶段一实现，故本轮 NOT VERIFIED。

### 3.5 ETW 定时器与磁盘轨迹

**NOT VERIFIED**：当前会话非管理员，`logman start ... -ets` 返回 `Access is denied`（2147942405）；`wpr -start CPU` 失败（0xc5585011）。证据：`results/environment_probe.json`。P0 期间 `GetProcessIoCounters` 可作为部分替代证据（见 3.1），但不等同于 ETW。

### 3.6 进程生命周期与资源趋势

见 3.1 P0 数据、`results/v2_smoke.json`、`results/v2_fault_matrix.json`；所有场景均记录了真实 PID、creation_time、helper exit_code、daemon exit_code 和原始 daemon.log。Helper 峰值资源单独记录，不与 daemon 常驻资源混同。

### 3.7 CPU 峰值与资源趋势分析

见 3.1 P0 数据；上一轮 v1 曾报告 supervisor 空闲退出单次 0.0156s（15.625ms tick），已定性为线程退出/采样量化而非忙循环；v2 未改 idle 路径，本轮正式采样结果见 3.1。

---

## 四、环境兼容性

当前环境实测（`results/environment_probe.json`）：

- OS：Microsoft Windows [Version 10.0.26300.10251]（Windows 11 24H2 系列）；
- 语言：`zh-CN`；显示器数：**1**（1920×1080）；DPI：**96**（100%）；当前进程已在 Job 中（`current_process_in_job=true`）；
- GPU Engine 计数器可用（`gpu_counter_supported=true`，采样返回 0% 实例）；
- ETW 不可用（非管理员）。

| 兼容项 | 状态 | 说明 |
| :--- | :--- | :--- |
| 多显示器 | **NOT VERIFIED** | 当前仅 1 台显示器 |
| 高 DPI | **NOT VERIFIED** | 当前 96 DPI（100%） |
| 不同系统语言 | **NOT VERIFIED** | 当前 zh-CN；未在英文/其他语言任务栏验证 |
| 自动隐藏任务栏 | **NOT VERIFIED** | 当前底部常显任务栏 |
| 受限及嵌套 Job | **部分验证 / NOT VERIFIED** | 当前进程在 Job 中，daemon 创建自己的 Job 并成功启动/回收 Helper（基本嵌套可用）；未验证禁止嵌套/受限令牌/Job 分配失败路径 |
| GPU Engine 计数器 | **可用，daemon 0% 待补测**（见 P0/环境） | 计数器可读取；本轮 P0 脚本未逐秒采集 daemon GPU Engine，仅环境探针确认可用且当前其他实例 0% → 严格标记 **NOT VERIFIED（daemon 专用 0%）** |

---

## 五、原始证据路径

- 构建/静态：`target/p2c_v2_final_acceptance/logs/cargo_fmt_check.log`、`cargo_clippy_deny.log`、`cargo_test.log`、`cargo_build_release.log` 及对应 `.exit`
- 版本/二进制：`results/release_sha256.txt`、`results/environment_probe.json`、`logs/env_probe.log`
- 功能：`results/v2_smoke.json`、`results/v2_timeout_smoke.json`、`results/v2_fault_matrix.json`、`results/e2e/e2_results.json`、`results/e2e_syscommand/e2_results.json`
- P0：`results/p0_10min.json`、`results/p0_summary.json`、`results/p0_all_samples.csv`、`results/resource_trend.svg`、`cases/p0_10min/daemon.log`（及 `idle_samples` 若生成）
- 原始 daemon 日志：`target/p2c_v2_final_acceptance/cases/*/daemon.log`
- 历史保护：`target/p2c_v2_final_acceptance/historical/P2_C_P0_1_UIA_HELPER_FINAL_ACCEPTANCE.v2_FAIL_previous.md`；`target/p2c_final_acceptance/` 与更早证据未修改

---

## 六、NOT VERIFIED 清单（不得视为通过）

1. 真实 UIA Provider 永久挂起（仅验证了 Helper 超时，不使用替身替代 Provider 挂起）。
2. Explorer 重启恢复行为与 Explorer 20 次重启（缺自动重注入实现 + 无隔离环境）。
3. 10,000 次动画（500ms–1s 间隔）。
4. 8 小时空闲 Soak。
5. 真实 ETW 定时器/磁盘轨迹（非管理员被拒）。
6. 多显示器、高 DPI、不同系统语言、自动隐藏任务栏。
7. 受限/嵌套 Job 的失败路径、受限令牌、Job 分配失败。
8. daemon 专用 GPU Engine 0% 逐秒采样（环境探针确认计数器可用，P0 未采）。
9. Helper 逐实例模块捕获完整性（部分短生命周期实例可能未捕获模块并集；daemon 无 UIA DLL 已确认）。

---

## 七、失败原因与后续建议

1. **构建卫生门禁**：`cargo fmt` 与 `clippy -D warnings` 未通过（既有代码格式漂移与大量历史 warnings）。若下一阶段要求该门禁通过，需单独批准全仓格式化与 warning 清理，并重跑 test/release。
2. **长稳/隔离环境**：10k 动画、8h idle、Explorer 20 重启、ETW 需在专用隔离环境/管理员会话执行；当前会话/硬件无法完成，均保持 NOT VERIFIED。
3. **Explorer 恢复功能缺口**：需按 `docs/P2_C_P0_1_UIA_HELPER_V2_REMEDIATION.md` §五 实现 `TaskbarCreated` 自动重注入与 30s 安全模式，再在隔离 VM/Sandbox 验收。
4. **真实 Provider 永久挂起**：需构造真实阻塞 UIA provider fixture（或专用测试程序）验证 helper/daemon 硬超时；否则保持 NOT VERIFIED。

---

**交付状态：报告已按实际执行更新；未提交、未推送；未修改/删除历史原始证据；等待人工审核。**
