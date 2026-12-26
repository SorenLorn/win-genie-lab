# P2-C 全项目终局验收与一次性交付报告

> 日期：2026-12-26
> 仓库：`G:\Github-Warehouse\Lumen Dock`（GitHub：`SorenLorn`）
> Git 基线：`main` @ `7b3fda92e8be88ec36ccdc1045186f5e2ea045be`（与 `origin/main` 同步，0 ahead / 0 behind；未 commit、未 push）
> 最终证据目录：`target/p2c_final_delivery_evidence/`（新增；历史证据目录均保留未覆盖）
> 最终判定：**CONDITIONAL PASS**（P0 空闲资源预算在最终二进制上全部达标，含此前遗留的句柄缺口已闭合；核心功能、安全边界、构建、测试、E2E 全部通过；保留需产品决策的渲染帧目标口径与 NOT VERIFIED 长稳/环境项）

---

## 1. 范围与基线

本轮是 Lumen Dock **整个 P2-C 的终局验收与一次性交付**，不新增阶段、不进入 P0-4+。目标是：以最终源码为基准，对 P2-A（Hook 捕获/交接）、P2-B（任务栏定位）、P2-C CPU 渲染、UIA Helper 进程隔离做统一验收，核对原始 P0 预算，处理工作区漂移，执行一次合并验证，构建最终 Release，产出最终交付报告与证据 manifest，给出唯一最终判定。

**权威参照（均已实际阅读，非仅凭摘要）：**

- `docs/P0_PERFORMANCE_BUDGET.md`（原始预算与阈值）
- `docs/P2_C_CPU_FINAL_PERFORMANCE_AND_ACCEPTANCE_REPORT.md`
- `docs/P2_C_P0_3_UIA_HELPER_IMPLEMENTATION_REPORT.md`
- `docs/P2_C_P0_3_UIA_HELPER_FINAL_REVIEW.md`
- `docs/P2_C_P0_3_FINAL_DELIVERY_REPORT.md`
- `docs/P2_C_P0_1_UIA_IDLE_RESOURCE_REMEDIATION.md`、`docs/P2_C_P0_2_1_WORKSPACE_DRIFT_AND_ARCHITECTURE_RECONCILIATION.md`
- `docs/P2_A_MINIMIZE_LATENCY_REPORT.md`、`docs/P2_B_TASKBAR_TARGETING_REPORT.md`
- 当前源码：`crates/{hook,daemon,uia-helper,uia-helper-protocol,protocol,geometry,test-app}/`

**Git 基线（本轮实测）：** 分支 `main`；HEAD `7b3fda92e8be88ec36ccdc1045186f5e2ea045be`；`git rev-list --left-right --count main...origin/main` = `0 0`；`git status --short` = 42 项（14 tracked 修改/删除 + 28 untracked）；`git diff --stat` = `14 files changed, 2984 insertions(+), 793 deletions(-)`。未执行 commit/push/reset/checkout/stash/clean，未切换分支，未启动其他 Agent。

---

## 2. 工作区接管与漂移处置

### 2.1 唯一写入者确认

- 接管时枚举 cargo/rustc/codex/node/python 进程及父进程、命令行，并核查 `crates/docs/scripts` 最新写入时间。
- 无 cargo/rustc/codex 活动写入者；仅存后台 `codex-windows-sandbox-service.exe`（空闲服务）、`agy-meme` 插件 Python、Antigravity sidecar/MCP node（均不写仓库）。确认唯一写入者为本会话。
- 建立工作区快照 `target/p2c_final_delivery_evidence/workspace_snapshot_20261226_201806.zip`（260 文件，3,177,633 B）与全量 SHA256 清单 `workspace_sha256.csv`（260 文件）。

### 2.2 发现并审查的新漂移：`rust_refactor` 轮

P0-3 交付 manifest（19:54:31）之后，检测到 **20:08–20:11 的新一轮源码改写**（9 个源文件 + 全部 Release 二进制哈希变化），无对应报告。对应证据目录 `target/rust_refactor/`（基线 20:03:57 + 整改后 20:12–20:15 的 fmt/clippy/check/test/build_release 证据）。

**处置方法：** 从 P0-3 冻结快照（`target/p2c_p0_3_final_evidence/snapshot/workspace_before.zip`）提取源文件，与当前工作区逐文件 `git diff --no-index` 比对，确认改动性质。

**结论：该轮为纯文档/注释补充，无行为/逻辑变化。** 逐文件 diffstat（vs P0-3 冻结）与改动内容：

| 文件 | diffstat（+/-） | 改动性质 |
| :--- | :---: | :--- |
| `crates/hook/src/lib.rs` | 125 / 9 | 补充 `# Safety` rustdoc；移动 `type Bool = i32` 定义并加文档；删除未使用的 `addr_of` 闭包。cloak/SnapshotHeader/Done 握手逻辑未变 |
| `crates/daemon/src/daemon.rs` | 13 / 1 | 补充 `# Safety` 文档与 `// Safety:` 注释（`daemon_wndproc`、`open_snapshot`、`CacheWrite`、`cmd_probe`）。逻辑未变 |
| `crates/daemon/src/render.rs` | 4 / 1 | `# Safety` 段落格式规范化 + 测试类型别名文档。CPU-1 光栅算法与字节 oracle 未变 |
| `crates/daemon/src/uia_scheduler.rs` | 11 / 0 | `// Safety:` 注释（`create_job`、`run_helper_process`、`read_pipe_bounded`）+ `LiveIdentity` 文档。Job/超时/身份逻辑未变 |
| `crates/daemon/src/win.rs` | 3 / 0 | `// Safety:` 注释（`inject_dll`）。行为未变 |
| `crates/daemon/src/capture.rs` | 4 / 0 | `// Safety:` 注释（`create_dib`、`capture_window`）。行为未变 |
| `crates/uia-helper/src/uia.rs` | 5 / 0 | `# Safety` 文档（`enumerate_taskbar_buttons`）。P2-B 解析逻辑未变 |
| `crates/uia-helper/src/main.rs` | 5 / 0 | `// Safety:` 注释（stdin/stdout 处理）。行为未变 |
| `crates/test-app/src/main.rs` | 4 / 0 | `# Safety` 文档（`wnd_proc`）。行为未变 |

**受保护边界确认未变：** `crates/protocol/src/lib.rs`、`crates/geometry/src/lib.rs`、`crates/daemon/src/main.rs`、`scripts/e2e_test.py` 与 P0-3 冻结快照**逐字节一致**（diff 为空）。即协议 SnapshotHeader、几何 PI、hook 握手、渲染光栅、调度器 Job/超时等保护范围语义均未变。

**处置：保留该轮文档改进。** 理由：纯文档/注释无代码生成变化，且其自带的 fmt/clippy/check/test/build 证据全部 exit 0（见 §7）。不回退、不重复格式化。

---

## 3. 各模块验收结果

### 3.1 P2-A：Hook 捕获与交接

- Hook DLL 注入目标进程，`ShowWindow`/`SetWindowPlacement`/`CloseWindow`/`DefWindowProcW` 挂钩；最小化时 Hook 线程内同步 `PrintWindow` 直写共享段（`capture_into`），消除中间 `Vec` 与二次整幅拷贝；cleanup 线程异步等待 `mapped_event`/`uncloak`/`done`。
- 历史实测（`docs/P2_A_MINIMIZE_LATENCY_REPORT.md`、CPU 终局报告 §4.1）：minimize 生效 p50 28.15 / p95 46.29 / max 48.03ms（≤50ms 硬上限通过，≤20ms 目标未达，因 Hook 线程同步 `PrintWindow`）；restore 生效 p50 1.06 / p95 3.88ms。
- 本轮最终二进制 E2E（§8）10 周期全部状态通过，cloak/uncloak 正确，无 render 错误、无 uncloak 超时。**结论：CONDITIONAL PASS**（硬上限通过，20ms 目标与 Hook 分段 `T_hold` 为已披露残余项）。

### 3.2 P2-B：任务栏定位

- AppId-first 三层唯一性解析（AppId → 标题 → 进程 stem），同层 >1 即 `Ambiguous`；应用按钮过滤；rect 合法性校验；删除任务栏中点 960 回退；缓存 TTL 60s/容量 64、布局/PID/create_time 失效、F-2 防覆盖；统一 `rollback_event`。
- 本轮 `uia-test --class Shell_TrayWnd` 实测：`target_x=Some(165)`、`button_rect=(143,1032,187,1080)`、`outcome=unique via=Some("appid")`，22 候选正确唯一命中文件资源管理器，冷 257.28ms / 热 145.33ms，exit 0。
- **结论：CONDITIONAL PASS**（真实任务栏唯一定位通过；F-1 stem 子串误命中、F-2 覆盖竞态、多屏/高 DPI/其他语言为已披露残余项）。

### 3.3 P2-C CPU 渲染（CPU-1/CPU-2/CPU-3）

- **CPU-1**：`render.rs` 三项优化（边方程精确预计算、对齐 u32 像素写入、bbox 局部清屏），0 字节差异；受控基准 avg 1.683→1.592ms（-5.4%）；真实 E2E steady_raster p50 -5.4%/-8.0%、p95 -10.8%/-7.5%。**CONDITIONAL PASS**。
- **CPU-2**：`FrameSource::from_snapshot` 按值移动 `pixels`，消除 1 次分配 + 2,600,472B memcpy，交接 0.5485→0.0003ms。**PASS**。
- **CPU-3**：Minimize `to_vec()` 为唯一必要跨进程复制，零拷贝 NO-GO，无源码改动。**NO-GO（保留）**。
- 本轮最终二进制性能复核（§5）与历史冻结快照一致，无回归。**结论：CONDITIONAL PASS**。

### 3.4 UIA Helper 进程隔离（P0-3）

- 独立 one-shot Helper 进程 + raw 管道 IPC（LDUH v1 帧协议）；daemon 侧 `uia_scheduler` 缓存/in-flight 去重/进程池/Job/超时/回收；daemon 不再直接依赖 UIA/COM Runtime。
- 本轮最终二进制静态扫描（§9）确认 daemon 无 UIA/COM/Invoke 符号，仅含 `lumen-uia-helper` 名称引用；Helper 含 `CoCreateInstance`/`CoInitializeEx`、无 Invoke。
- 本轮资源采样（§6）实测：触发 UIA 后 daemon 句柄 96（冷）→106（触发后）→109（稳态），Helper 单实例寿命 133.2ms、exit 0、无残留、`uia_modules=[]`。**结论：PASS**（句柄预算缺口闭合）。

---

## 4. 架构与安全边界

- **进程隔离：** UIA/COM 运行时驻留在独立短命 Helper 进程，daemon 仅通过管道 IPC 与调度器交互，不直接加载 UIA DLL。
- **协议边界：** 56B/136B 帧，magic/version/kind、flags/reserved=0、request_id/hwnd/pid/create_time、deadline 100..=1800、helper_pid/tray_pid≠0、layout/button_rect 边界、状态/via/error_code 一致性校验。
- **身份校验：** 请求/响应/Helper 前后/daemon 缓存均校验 PID+create_time；`target_for` 身份不可得时 fail-closed；仅 `Unique` 写缓存且写前 `response_identity_matches` 复核。
- **调度器：** `MAX_CONCURRENT_HELPERS=2`；每请求独立 Job（`KILL_ON_JOB_CLOSE` + `ActiveProcessLimit=1`）；`CREATE_SUSPENDED` + 句柄白名单 + `AssignProcessToJobObject` 后 `ResumeThread`；2000ms 硬超时、Job 终止/回退、250ms reap；shutdown 终态 + Condvar；去重/负冷却/队列/限速/退避/熔断。
- **保护边界未变：** protocol SnapshotHeader、geometry PI（`0x40490FDB` 位级等价）、hook cloak/uncloak/Done 握手、render CPU-1 光栅、GPU Spike 目录均未被本轮修改。

---

## 5. 基线 vs 最终性能

最终二进制性能复核（`scripts/e2e_test.py --cycles 10 --dwell 0.8 --tiles 24 --duration-ms 350`，20 行指标，1 行预期冷缓存 `target_unresolved` 排除）：

| 指标（最终二进制） | 实测（跨动画均值 / p50 / p95） | 与历史冻结快照对照 |
| :--- | :--- | :--- |
| `steady_raster` p50 | 6.048 / 6.350 / 10.030 ms | 与 CPU-1 optimized（4.5–7.7ms）一致，无回归 |
| `steady_frame` p50 | 6.909 / 7.070 / 10.900 ms | 与历史（5.4–9.0ms）一致 |
| `steady_int` p50 | 16.986 / 17.220 / 18.828 ms | ≈59fps，与 60Hz 节拍一致 |
| `interval` p95 / max | 18.285 / 19.300 / 30.710 ms | 多数 ≤20.8ms，与历史一致 |
| `capture_ms`（restore） | 10.851 / 19.390 / 23.570 ms | 与历史 21.5–31.7ms 同量级 |
| `first_frame_ms` | 14.138（均值） | 与历史一致 |
| `total_ms` | 346.083（均值） | ≈350ms 动画时长 |
| `render_p95` | 11.755（均值） | 与历史一致 |

**结论：** 纯文档重构未改变性能，最终二进制性能与历史冻结快照一致，无回归。渲染主成本仍为 CPU 软件光栅（约占稳态帧 83–89%），端到端延迟由捕获、Hook 同步 `PrintWindow`、首帧 `DwmFlush` 与 350ms 动画时长主导（与 CPU 终局报告一致）。

---

## 6. P0 预算逐项对比（最终二进制实测）

以 `docs/P0_PERFORMANCE_BUDGET.md` 原始阈值为准，本轮在**最终二进制**上执行 600s 等待 + 60s×1s 正式采样（`target/p2c_final_delivery_evidence/resource/`）。

### 6.1 空闲资源（正式 60s×1s 稳态）

| P0 指标 | 阈值 | 最终实测 | 判定 |
| :--- | :--- | :--- | :--- |
| 句柄 Handles | ≤120 | **109**（恒定） | ✅ PASS |
| 线程 Threads | ≤6 | **4** | ✅ PASS |
| Private Bytes | ≤20MB | **1.402 MB** | ✅ PASS |
| Private Working Set（PDH） | ≤15MB（目标 5–10MB） | **0.449 MB** | ✅ PASS |
| Private Working Set（QWS） | ≤15MB | **0.438 MB** | ✅ PASS |
| Working Set（含共享页，参考） | ≤40MB | **8.551 MB** | ✅ PASS |
| CPU（单核均值） | ≤0.1% | **0.0%** | ✅ PASS |
| GDI / USER | 稳定 | **0 / 4** | ✅ PASS |
| I/O | 空闲无持续写入 | 首==末（无增长） | ✅ PASS |
| WebView2 子进程 | 无 | 无 | ✅ PASS |

### 6.2 600s 等待段（漂移检查）

- 句柄 109–111（mean 109.02）；线程 2–6（mean 2.64）；Private Bytes 1.336–1.492 MB；Working Set 8.094–8.949 MB；CPU 全 0.0%；GDI 0；USER 4–5。**无单调增长、无漂移。**

### 6.3 Helper 生命周期

- 单实例，峰 Handles 191 / Threads 9 / Private 2.684 MB / QWS PWS 1.883 MB，观测寿命 133.2ms，exit 0，退出已观察，`max_concurrent=1`；触发后/关闭前/关闭后 `helper_pids=[]`（无残留）；全阶段 `uia_modules=[]`。

### 6.4 动画期间与帧时序（沿用历史 + 本轮复核）

- **句柄预算 FAIL 已闭合：** CPU 终局报告曾记录"空闲句柄 184 > 120（UIA 运行时常驻）"为 P0 FAIL；P0-3 Helper 隔离后，最终二进制实测稳态句柄 **109 ≤ 120**，缺口闭合。
- **渲染帧目标口径（保留披露）：** CPU R0 稳态单帧 p95 约 9.2–15.3ms（本轮 final 复核 `steady_raster` p95 均值 10.9ms），相对 P0 写作的 R1 ≤8ms / R2 ≤4ms 不达标。当前路线为 R0 CPU 基线，需产品/审核方决定是否接受为正式降级基线或按 R1 降级条款调整 tile/帧率（不由本轮擅自更改 60Hz/算法/tile 默认值）。
- **帧间隔：** 60Hz p95 多数 ≤20.8ms；高负载历史单动画最大稳态间隔 49.49ms（>33.3ms）为已披露尾延迟风险，本轮复核 interval max 30.71ms（本运行未复现极端值）。
- **动画时长：** 默认 350ms 生效（`total_ms` ≈346–373ms）。

---

## 7. 实际修复与文件

- **本轮未发现需要修复的 P0/P1 产品缺陷，未修改任何产品源码。**
- **保留：** `rust_refactor` 纯文档/注释改进（9 文件，见 §2.2），其自带 fmt/clippy/check/test/build 证据全部 exit 0。
- **未 reopen：** GPU 集成（正式 NO-GO）、Minimize 零拷贝（CPU-3 NO-GO）、Restore 进一步所有权改动、无证据微优化、60Hz/动画曲线/窗口状态机/协议/Hook 握手修改——均未触碰。
- **文件级变更汇总：** 相对 P0-3 冻结快照，9 个源文件为纯文档改动；`protocol`/`geometry`/`daemon/main.rs`/`e2e_test.py` 逐字节未变；4 个 Release 二进制因文档改动后的重新编译而哈希变化（逻辑等价）。

---

## 8. 完整测试矩阵

| 门禁/测试 | 命令 | 退出码 | 结果 |
| :--- | :--- | :---: | :--- |
| 格式化 | `cargo fmt --all -- --check` | 0 | 全局 fmt 清洁 |
| 静态分析 | `cargo clippy --workspace --all-targets --all-features -- -D warnings` | 0 | 无警告 |
| 类型检查 | `cargo check --workspace --all-targets --all-features` | 0 | 通过 |
| 全量测试 | `cargo test --workspace` | 0 | **47 passed / 0 failed / 2 ignored**（lumendockd 20+2ign、uia-helper 10+8、protocol 4、geometry 5） |
| Release 构建 | `cargo build --release --workspace` | 0 | up-to-date，最终二进制已生成 |
| 真实任务栏定位 | `lumendockd.exe uia-test --class Shell_TrayWnd` | 0 | target_x=165，unique via appid |
| 性能 E2E | `e2e_test.py --cycles 10 ...` | 0 | 10 周期断言全 OK，helper_fail=0 |
| 资源采样 | `resource_final.py`（600s+60s） | 0 | 全部 P0 空闲预算达标 |

日志位于 `target/p2c_final_delivery_evidence/logs/`、`resource/`、`perf_e2e/`。

---

## 9. 真实 Windows E2E 与静态扫描

- **真实任务栏 UIA 定位：** `Shell_TrayWnd` 任务栏，22 个候选按钮，正确唯一命中文件资源管理器（AppId 唯一），`target_x=165`，冷 257.28ms / 热 145.33ms，exit 0。
- **动画 E2E：** 10 周期 minimize/restore，全部 `iconic_min=true`、`!iconic_rest`、`visible_rest`、`cloak_rest=0`、app/daemon 存活；19 条 ANIM 全部 `target_x=649` 一致，`any_anim_960=false`，`helper_fail=0`，1 条预期冷缓存 `target_unresolved`。
- **静态扫描（最终二进制，ASCII+UTF16LE 精确计数）：**
  - `lumendockd.exe`：`uiautomationcore.dll`/`UiaManager.dll`/`CoCreateInstance`/`CoInitializeEx`/`IUIAutomation`/`CUIAutomation`/`InvokePattern`/`uia-invoke` 全部 **0 命中**；仅 `lumen-uia-helper` 2 命中（Helper 可执行名引用）。**确认 daemon 不直接依赖 UIA/COM Runtime。**
  - `lumen-uia-helper.exe`：`CoCreateInstance`/`CoInitializeEx` 各 2 命中（COM 生命周期）；`InvokePattern`/`uia-invoke` 0 命中。

---

## 10. 长稳与资源门禁

- **资源门禁（最终二进制）：** 600s 等待 + 60s×1s 正式采样全部达标（§6），无漂移、无残留、Helper 短命退出。
- **长稳项（NOT VERIFIED，环境/时间不可行，明确披露不伪造）：**
  - 10,000 次动画 soak：未执行（仅 10 周期 E2E 与单元测试；长期句柄/内存/GDI/USER 无单调增长未证明）。
  - 8 小时空闲 soak：未执行（仅 600s 等待；长期漂移未证明）。
  - Explorer 20 次重启 / 1000 周期：未执行（开发机禁止杀 Explorer；未实现 `TaskbarCreated` 自动重注入）。
  - 真实 ETW 定时器/磁盘轨迹：非管理员无法启动 ETW。
  - 多显示器/高 DPI/非 zh-CN/自动隐藏/顶部/侧边任务栏：当前 96 DPI 单屏 1920×1080 底部任务栏；相关布局未验证。

---

## 11. 最终 Release 二进制与 SHA256

| 二进制 | 大小 | SHA256 |
| :--- | ---: | :--- |
| `target/release/lumendockd.exe` | 466,944 | `57F67EA39DC3D86C1DFE21349D27C3F78978AD626B55FFB77C20B0DACC36751B` |
| `target/release/lumen-uia-helper.exe` | 235,008 | `4F9600BE1A92390CD8C841C2C8B4181883627BDADC198DBA43913EC3B91D3FE7` |
| `target/release/lumen_hook.dll` | 187,904 | `CD9F086B7D4A51C5AD421449316EC4B809C6F37FCB068BB73BFDFBF56340423A` |
| `target/release/lumen-test-app.exe` | 146,432 | `4AD834C144E39E8CE317D58BD46E43BEDC0F685CB44CE43BBD0068773D2211E2` |

最终源码最后修改 20:11:53；Release 构建 20:13:40–20:13:44；本轮 `cargo build --release --workspace` exit 0（up-to-date），确认二进制与最终源码一致。

---

## 12. NOT VERIFIED 项

| 项目 | 影响/风险 |
| :--- | :--- |
| 真实 UIA Provider 永久挂起 | 仅挂起替身验证 2s 进程级 Job 超时；真实 Provider 内阻塞未实测，依赖进程级终止兜底 |
| Explorer 重启自动重注入与 20 次重启 | 未实现 `TaskbarCreated` 自动重注入；依赖新事件/缓存失效 |
| 10,000 次动画 soak | 长期句柄/内存/GDI/USER 无单调增长未证明 |
| 8 小时空闲 soak | 长期内存/CPU 漂移未证明（仅 600s） |
| 真实 ETW 定时器/磁盘轨迹 | 非管理员无法启动 ETW |
| 多显示器/高 DPI/非 zh-CN/自动隐藏/顶部/侧边任务栏 | 当前 96 DPI 单屏底部任务栏；布局/坐标未验证 |
| 受限/嵌套 Job、受限令牌、Job 分配失败注入 | 仅验证正常 Job 与超时/强杀回收；assign 失败路径未实测（代码 fail-closed） |
| daemon 专用 GPU Engine 逐秒 0% | 未逐秒采集；仅模块与静态符号检查（架构无 GPU 设备） |
| Helper 逐实例模块并集完整性 | 短生命周期实例 `modules_union=[]`；daemon 无 UIA DLL 已独立确认 |
| CPU R0 渲染帧目标口径 | R0 稳态单帧 p95 不达 P0 写作的 R1/R2 目标；需产品决策是否接受为正式降级基线 |
| P2-B 残余风险 F-1/F-2 | stem 子串误命中、异步查询覆盖新缓存竞态；真实重复 AppId 的 Ambiguous 未在真机构造 |

---

## 13. 残余风险

- 渲染端到端延迟由捕获（21.5–31.7ms）、Hook 同步 `PrintWindow`（minimize 生效 28–46ms）、首帧 `DwmFlush`（7–9ms）与 350ms 动画时长主导；进一步降低需单独立项（捕获架构/DPI/异步捕获），非光栅常数微优化可解。
- 高负载下帧间隔尾延迟（历史单动画最大 49.49ms）为已披露风险。
- 历史证据瑕疵保留不修改：原 P0-3 证据 `logs/finalize_evidence.log` 自引用哈希、`resource_final.py` 尾部 `NameError`（数据已独立验证）、实现报告若干文字小瑕疵。

---

## 14. Git diff 与工作区状态

- 分支 `main`；HEAD `7b3fda92e8be88ec36ccdc1045186f5e2ea045be`；`origin/main` 同 SHA；0 ahead / 0 behind。
- `git status --short`：42 项（14 tracked 修改/删除 + 28 untracked）。
- `git diff --stat`：`14 files changed, 2984 insertions(+), 793 deletions(-)`。
- tracked diff（14）：`Cargo.lock`、`Cargo.toml`、`crates/daemon/Cargo.toml`、`crates/daemon/src/{capture,daemon,main,render,win}.rs`、`crates/daemon/src/uia.rs`（删除）、`crates/geometry/src/lib.rs`、`crates/hook/src/lib.rs`、`crates/protocol/src/lib.rs`、`crates/test-app/src/main.rs`、`scripts/e2e_test.py`。
- untracked（28）：`crates/daemon/src/uia_scheduler.rs`、`crates/uia-helper/`、`crates/uia-helper-protocol/`、`experiments/p2c0_2-uia-helper-spike/`、`experiments/p2c1-dcomp-spike/`、`scripts/check_uia_helper_layout.py`、各 `docs/*` 报告。
- 未 commit、未 push、未 reset/checkout/stash/clean；未启动其他 Agent；未进入 P0-4。

---

## 最终交付判定

**CONDITIONAL PASS**

- **通过：** 最终源码完成工作区漂移审查与收敛（`rust_refactor` 纯文档改进保留）；无 P0/P1 产品缺陷；P2-A/P2-B/P2-C CPU/UIA Helper 安全边界保持；fmt/clippy/check/全量测试/Release 构建全部通过；真实 `uia-test` 与动画 E2E 通过；**最终二进制 600s+60s 资源采样全部 P0 空闲预算达标，此前遗留的句柄 184>120 FAIL 经 Helper 隔离闭合为 109**；最终二进制与最终源码一致；证据 manifest 完整。
- **条件（不得视为完全 PASS）：** CPU R0 渲染帧目标口径需产品/审核方决策（是否接受为正式降级基线）；10,000 次动画 / 8h 空闲 / Explorer 20 次重启 / ETW / 多屏高 DPI 等长稳与环境项为 NOT VERIFIED；P2-B F-1/F-2 与高负载帧间隔尾延迟为已披露残余风险。上述项均如实保留，未伪造、未降低预算阈值。

**交付物：** 本报告 `docs/P2_C_FINAL_ACCEPTANCE_AND_DELIVERY_REPORT.md`；最终证据 `target/p2c_final_delivery_evidence/`（含 `manifest.json`、快照、日志、资源采样、性能 E2E、静态扫描）；最终 Release 二进制（§11）。历史报告与证据完整保留。

本轮结束：不提交、不推送、不进入新阶段。
