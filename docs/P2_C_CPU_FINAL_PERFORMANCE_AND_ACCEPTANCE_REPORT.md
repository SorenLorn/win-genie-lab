# P2-C-CPU-FINAL：CPU 渲染路线最终性能验收与阶段冻结报告

> 阶段：P2-C-CPU-FINAL（CPU 路线最终验收：数据整合、最小配对 E2E、P0 逐项核算与冻结建议）　|　日期：2026-12-26
> 版本状态：**未提交、未推送、等待人工审核**。本阶段**未修改任何正式产品源码**（Hook、协议、`SnapshotHeader`、cloak 握手、UIA、渲染器、`capture.rs`、窗口状态机均未触碰），仅新增本报告与 `target/p2c_cpu_final_evidence/` 证据（`target/` 为 gitignored）。
>
> 基线：`main`，HEAD `7b3fda9`。保护 P2-A、P2-B、C1、B2、CPU-1、CPU-2、CPU-3 的全部未提交源码、报告与历史证据；GPU Spike（`experiments/p2c1-dcomp-spike/`）保留不清理。

---

## 结论速览

| 项目 | 结论 |
| :--- | :--- |
| **最终验收结论** | **CONDITIONAL PASS**。CPU-1/CPU-2 的改动正确、逐字节一致、无回归；CPU-3 正确判定 NO-GO 且未改源码；但按 `docs/P0_PERFORMANCE_BUDGET.md` 原始阈值严格核算，存在少量明确 P0 缺口及多项未验证测量，**不能宣称全部 P0 合规**。 |
| **最终路线决策** | **B：有少数明确的 P0 缺口，需要有限的定向修复/补齐验证**。保留 CPU 路线（GPU C2 已 NO-GO），不重新评估渲染架构（不选 C），也不为继续开发制造新优化任务。 |
| **是否建议正式冻结 P2-C** | **暂不建议无条件正式冻结（暂缓）**。建议保持当前未提交 CPU 路线为 CONDITIONAL PASS 候选；仅关闭/决策 §7 列出的 P0 缺口后，再做 P2-C 正式冻结。 |
| **CPU-1** | 已完成并通过报告审核建议：正式 `render.rs` 三项优化（边方程精确预计算、对齐 u32 像素写入、bbox 局部清屏），**0 字节差异**；受控同输入 release 基准 avg **-5.4%**、max **-13.6%**；真实 E2E `steady_raster` p50 **-5.4%/-8.0%**（min/rest）、p95 **-10.8%/-7.5%**。阶段结论：CONDITIONAL PASS。 |
| **CPU-2** | Restore `FrameSource::from_snapshot` 改为按值消费并移动 `pixels`；每次 restore 消除 **1 次分配 + 2,600,472 字节 memcpy**，交接阶段存活像素缓冲 **5,200,944→2,600,472 B（-50%）**；受控交接耗时 avg **0.5485→0.0003 ms**（省 0.5482ms），40 reps 0 差异；E2E 首帧/整周期变化在噪声内、无回归；整进程峰值内存无可测下降。阶段结论：**PASS**。 |
| **CPU-3** | Minimize `open_snapshot.to_vec()` 是唯一、必要的跨进程共享内存→daemon `Vec` 复制（2,600,472 B，独立基准 avg **0.8631ms** / p95 1.0851ms）；不存在冗余二次复制，零拷贝需改动协议/FrameSource/unsafe/映射生命周期，被范围禁止。阶段结论：**NO-GO（保留现有复制，零源码改动）**。 |
| **GPU C2** | **NO-GO（正式终止）**。B1 公平复测 DComp 稳态 p50 ~0.56–0.62ms 显著快于 CPU，但 fresh 设备首帧墙钟 244–259ms（D3D11CreateDevice 216–230ms）；persistent keepalive 持有 GPU 22.09MB、PWS 20.5–20.8MB、句柄 356–358；B2 定位 MeshPipeline 延迟释放（`Flush` 后斜率 4.194→0）与 DComp 无 Present 时 +2 句柄/周期，但 device 销毁 30s 空闲后仍有句柄 212–220>120、线程 7>6、Private Bytes/PWS 相对基线 +6.4~8.2MB / +2.2~4.6MB，未过 P0。 |
| **当前主要瓶颈** | ① 稳态帧：**CPU 软件光栅**占 steady frame total 约 **83–89%**（ULW 提交仅 0.77–0.97ms p50 / 1.0–1.5ms p95）；② Restore 首帧前：**`capture_window_auto`（PrintWindow + DIB→Vec）avg 21.5–31.7ms**，主导 restore 准备阶段；③ Minimize 用户感知延迟：**Hook 线程内同步 `PrintWindow`/最小化生效 p50 28.15ms / p95 46.29ms**（P2-A，20ms 目标未达，50ms 硬上限通过）；④ 完整动画周期 `total_ms` **357–373ms** 由 350ms 动画时长 + 60Hz 节拍决定；⑤ 首帧 `first_dwmflush` ~7–9ms 为系统合成同步开销。 |
| **关键 P0 缺口** | ① **空闲句柄 184 > 120**（一旦触发 UIA/动画后常驻；ADR 证实 UIA 运行时 +92 句柄、+9.4MiB WS 无法释放）；② **CPU R0 稳态帧 p95 9.2–15.3ms**，超过 P0 R1 ≤8ms / R2 ≤4ms 目标；③ 60Hz 帧间隔 p95 均值 17.7–20.3ms 多数达标，但高负载运行出现单动画最大稳态间隔 **49.49ms > 33.3ms（2×刷新）**、legacy `dropped` restore ~1/动画；④ 正式 P0 测量大量缺失（10 分钟空闲 60s 采样、Private WS、线程数、10,000 次动画/8h soak、1080p/4K、120fps 首帧视觉空档、Hook 分段 T_hold、端到端 T_first_present、Explorer 20 次重启）。 |
| **最终交付** | 新增本报告；最小配对 E2E 证据在 `target/p2c_cpu_final_evidence/`；不修改正式源码、不提交、不推送、无残留进程。 |

---

## 一、工作区保护与范围核对

### 1.1 Git 状态

- 分支：`main`；HEAD：`7b3fda9`（未变）。
- `git status --short`（本阶段开始与结束一致，仅新增本报告）：

```text
 M crates/daemon/src/daemon.rs
 M crates/daemon/src/render.rs
 M crates/daemon/src/uia.rs
 M crates/hook/src/lib.rs
?? docs/P2_A_MINIMIZE_LATENCY_REPORT.md
?? docs/P2_B_TASKBAR_TARGETING_REPORT.md
?? docs/P2_C1_B1_FAIR_BENCHMARK_AND_RESOURCE_REVIEW.md
?? docs/P2_C1_B2_RESOURCE_ROOT_CAUSE_AND_ROUTE_DECISION.md
?? docs/P2_C1_FREEZE_REVIEW.md
?? docs/P2_C1_RENDER_BASELINE_AND_DCOMP_SPIKE.md
?? docs/P2_C_CPU_1_RASTER_OPTIMIZATION_REPORT.md
?? docs/P2_C_CPU_2_SNAPSHOT_OWNERSHIP_REPORT.md
?? docs/P2_C_CPU_3_MINIMIZE_SNAPSHOT_OWNERSHIP_REPORT.md
?? docs/P2_C_GPU_FEASIBILITY_REVIEW.md
?? docs/P2_C_GPU_RENDER_DIAGNOSIS.md
?? experiments/p2c1-dcomp-spike/
```

- `git --no-pager diff --numstat`（四个既有源码文件，本阶段未改）：

| 文件 | + / - | 归属（冻结保护） |
| :--- | ---: | :--- |
| `crates/daemon/src/daemon.rs` | +226 / -45 | P2-B + C1-A 输出 + CPU-2（1 行 restore 调用点） |
| `crates/daemon/src/render.rs` | +872 / -25 | C1-A 指标 + CPU-1 光栅 + CPU-2 `from_snapshot` 与测试 |
| `crates/daemon/src/uia.rs` | +640 / -139 | P2-B 任务栏定位 |
| `crates/hook/src/lib.rs` | +298 / -135 | P2-A Hook 最小化路径（P2-B/C1/CPU 未触碰） |

### 1.2 二进制与证据保护

- 当前 `target/release/lumendockd.exe` SHA-256 前缀 `AC30E63757A0E2C5...`，与 `target/p2c_cpu2_evidence/lumendockd_optimized.exe`、`target/p2c_cpu3_evidence/lumendockd_baseline.exe` **完全一致**（确认最终 release 二进制 = CPU-2 优化后、CPU-3 未改源码）。
- CPU-1 前基线二进制 `target/p2c_cpu1_evidence/lumendockd_baseline.exe` SHA-256 前缀 `6415397F6902FB9E...`；CPU-1 优化后 `C0C5C0ECF716FAE0...`（= CPU-2 baseline）保留完整。
- 历史报告与证据目录均保留：`target/p2_evidence/`、`target/p2b_evidence/`、`target/p2c1_evidence/`、`target/p2c_cpu1_evidence/`、`target/p2c_cpu2_evidence/`、`target/p2c_cpu3_evidence/`、`target/p1_evidence/`。
- 本阶段新增证据：`target/p2c_cpu_final_evidence/`（最小配对 E2E、分析脚本、`unified_summary.json`、`extra_summary.json`；shadow 运行目录仅包含二进制副本，未覆盖 `target/release/`）。
- 本阶段未执行 commit / push / reset / checkout / stash / clean；未修改或覆盖任何既有源码/报告/证据；结束时 `Get-Process lumendockd,lumen-test-app,p2c1-spike` 无残留进程。

---

## 二、指标口径与不可合并原则

本报告严格沿用 C1-A 定义的拆分口径（`crates/daemon/src/render.rs`、`daemon.rs`）：

| 指标 | 严格定义 |
| :--- | :--- |
| `setup_ms` | `render_genie` 起点（`compute_canvas`）→ 幽灵窗口/GDI DIB 创建完成（帧循环之前）。 |
| `first_frame_ms` | `render_genie` 首次呈现帧处的 `setup_ms + elapsed`；并非首帧处理耗时之和。Restore 因 p≈1 网格塌缩为退化线，首帧被退化守卫跳过并等待约 1 个 pacing 周期，故 restore 的 `first_frame_ms ≈ setup_ms + ~16.7ms`；minimize 首帧立即呈现，`first_frame_ms ≈ setup_ms`。 |
| `first_raster_ms` / `first_submit_ms` / `first_dwmflush_ms` | 首次呈现帧的 CPU 光栅 / `UpdateLayeredWindow` 调用 / `DwmFlush` 独立耗时。 |
| `first_total_ms` | 首次呈现帧的 `frame_start`（`warp_grid` 前）→ `rf1`（含光栅、ULW、首帧 `ShowWindow`、`DwmFlush`、`SetEvent(first_frame)`）。 |
| `steady_raster_ms_*` | 首帧之后、非退化且成功提交的稳态帧中，`render_frame` 耗时（含 bbox 清屏；时间窗在 `warp_grid`/退化判定之后）。 |
| `steady_submit_ms_*` | 稳态帧 `raster_end → UpdateLayeredWindow 返回`（不含 DWM 合成或上屏延迟）。 |
| `steady_frame_total_ms_*` | 稳态帧 `frame_start → rf1`（`warp_grid` + 退化判定 + 光栅 + 提交，不含帧间等待）。 |
| `steady_interval_ms_*` | 相邻稳态呈现帧 `rf1 → rf1` 间隔（排除首帧/退化帧）。 |
| `dropped`（legacy） | 旧 `intervals`（`rf1 - last_frame_start`，完整保留兼容）中 `> 1.5 × frame_interval` 的计数；**包含首帧 `DwmFlush` 之后的间隔**，不等于 C1-A 稳态丢帧率。 |
| `capture_ms` | 仅 restore：`daemon::handle_event` 中 `capture_window_auto`（`PrintWindow` + DIB→`Vec` 拷贝）耗时；不含 Hook、IPC、等窗口非 iconic、目标定位、交接。 |
| `total_ms` | `render_genie` 帧循环时长（`start` 在 setup 之后 → 最后一帧 `rf1`），不含 setup/capture/teardown。 |
| `worker_total_ms` | `handle_event` 全程：`open_snapshot` + capture + target_for + `render_genie` + CloseHandle；不含 metrics 写盘。 |
| `worker_residual_ms` | 本报告派生：`worker_total_ms - total_ms - capture_ms`（含交接/target/事件/收尾等，不是纯 teardown 计时）。 |
| 快照复制/交接 | Minimize：`open_snapshot().to_vec()`（共享段→daemon `Vec`）；Restore：CPU-2 前 `FrameSource::from_snapshot(&snap)` 的 `pixels.clone()`，CPU-2 后为按值移动 `pixels`（0 复制）。 |
| 完整动画周期 | `total_ms`（帧循环）与 `worker_total_ms`（daemon 事件全周期）；用户侧完整等待还包含 Hook/队列/捕获，单独标注。 |

**统计与合并声明：**

1. 表中稳态帧统计（`steady_raster_p50` 等）采用与 CPU-1/CPU-2 报告一致的口径：**先在每个动画行内计算 p50/p95/max，再对有效动画取均值**；跨动画分布另用 nearest-rank 的 p95/max 描述（如 `first_frame_ms`、`total_ms` 等单值指标直接跨动画取统计量）。
2. 所有 E2E 均使用 `scripts/e2e_test.py --cycles 10 --dwell 0.8 --tiles 24 --duration-ms 350`；每轮首条 minimize 在非任务栏光标/空缓存下走 P2-B `target_fail:target_unresolved`（安全跳过原生最小化），统一按 `ok==1` 排除，**不归因于渲染器**。
3. **不得跨画布/target 相减或合并**：现有阶段数据处于不同环境状态：CPU-1 为 `target_x=649 / canvas 1122×965 / win 966×673`；CPU-2 为 `target_x=693 / canvas 1136×965 / win 966×673`；CPU-3 为 `target_x=517 / canvas 1126×965 / win 966×673`；本阶段最小配对为 `target_x=646 / canvas 1407×936 / win 1207×841`。因此所有阶段分表列示，绝不做跨阶段百分比换算。
4. `first_frame_ms` 的起点是 `render_genie` 入口，不是 Hook 事件/用户动作；`capture_ms + first_frame_ms` 仅作为 daemon 侧「捕获 + 渲染器首帧」估计，严格 P0 `T_first_present`（Hook 动作 → 幽灵首帧被 DWM 呈现）没有单一原始字段，已在 §7 标为未验证。
5. 只有逐字节相同输入/相同画布的受控基准（CPU-1 240 样本、CPU-2 40 reps、CPU-3 40 reps）用于归因单项优化；E2E 差值仅在同一配对会话内比较，且如实标注运行间噪声。

---

## 三、CPU-1 / CPU-2 / CPU-3 阶段结果总表

| 阶段 | 范围与改动 | 正确性 | 受控同输入基准 | 真实 E2E（同画布配对或同二进制） | 内存/复制变化 | 阶段结论 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **P2-C-CPU-1** | 仅 `crates/daemon/src/render.rs`：① 边方程精确预计算（保持原运算顺序/舍入）；② 对齐 `u32` 像素搬运快路径 + 原 `copy_from_slice` 回退；③ `union(prev_bbox, cur_bbox)` 局部清屏（首帧/空 bbox 全清）。生产代码 606→772 行，另加 458 行测试。 | **0 字节差异**：单测 + 基准预热合计 >92MB 全量比较 0 mismatch（含 minimize/restore/重复播放/裁剪/退化/透明 alpha/非对齐回退）。`cargo test -p lumendockd` 15 passed / 1 ignored；workspace 全通过。 | 480×360、canvas 520×700、tiles=16、48 帧×5 reps=240 样本：baseline avg 1.683 / p50 1.816 / p95 3.510 / max 5.046 ms → optimized **1.592 (-5.4%) / 1.796 (-1.1%) / 3.398 (-3.2%) / 4.359 (-13.6%) ms**；mismatch=0。 | `target_x=649 / canvas 1122×965`：baseline 3 轮（n=27 min / 30 rest）vs optimized 4 轮（n=36 / 40），同协议，70 周期状态全通过、0 render 错误/0 uncloak 超时。稳态 raster：min `4.786→4.528`（**-5.4%**）/ `10.276→9.164`（**-10.8%**）/ `11.066→9.701`（**-12.3%**）；rest `7.117→6.550`（**-8.0%**）/ `10.231→9.464`（**-7.5%**）/ `10.675→9.861`（**-7.6%**）。整帧 steady p50/p95/max min -4.9%/-10.9%/-11.6%，rest -7.4%/-6.5%/-6.8%。 | 清屏从整画布 `fill(0)` 缩小到 bbox union（B2 参考：全清 0.519→bbox 0.259ms）；无新增分配。 | **CONDITIONAL PASS**（收益真实但低于微基准参考上限，已报告降幅差异；等待人工审核）。 |
| **P2-C-CPU-2** | 仅 `render.rs::FrameSource::from_snapshot` 改为按值消费并移动 `snap.pixels`；`daemon.rs` restore 调用点 1 行改为传值；新增指针不变单测与 40 reps 基准。 | 安全 Rust 所有权移动；新增单测断言移动后 `pixels.as_ptr()` 不变；40 reps 输出字节一致 mismatch=0；CPU-1 字节 oracle 继续通过；`cargo test -p lumendockd` 16 passed / 2 ignored；workspace 全通过。 | 966×673×4 = **2,600,472 B**、40 reps：旧 clone avg **0.5485** / p50 0.5622 / p95 0.6627 / max 0.7442 ms → 新 move avg **0.0003** / p50 0.0000 / p95 0.0001 / max 0.0119 ms；节省 avg **0.5482ms**、p95 **0.6626ms**。 | `target_x=693 / canvas 1136×965`：baseline 3 轮 vs optimized 3 轮，各 n=27 min / 30 rest，60 周期状态全通过、0 render 错误/0 uncloak 超时。Restore `capture_ms` 26.480→27.484（+3.8% 噪声）、`first_frame_ms` 23.003→23.117（+0.5%）、`first_total_ms` 13.130→13.279（+1.1%）、`total_ms` 368.716→369.028（+0.1%）、`worker_total_ms` 409.975→411.120（+0.3%）、`worker_residual_ms` 14.780→14.607（-1.2%）；renderer 未变，steady raster p50 7.139→7.692 属运行抖动；minimize 同属噪声级、无回归。 | 每次 restore 像素缓冲分配 **2→1**、复制 **5,200,944→2,600,472 B（-50%，消除 2,600,472B memcpy）**、交接瞬时存活缓冲 **-2.48 MiB**；整进程 Private Bytes 峰值无显著下降（9.223 vs 9.211MB 中位，-0.1% 噪声），因 render_genie 画布 DIB 4.38MB + 源 2.60MB + 基线 ~2.2MB 主导。 | **PASS**（确定性省 0.55ms/2.6MB + 1 次分配；E2E 不可测但无回归）。 |
| **P2-C-CPU-3** | **无源码改动**（`daemon.rs`/`render.rs`/`hook/lib.rs`/`lumendockd.exe` SHA-256 与阶段开始完全一致）。分析 Minimize `open_snapshot.to_vec()` 是否能消除。 | 代码/二进制哈希一致；无新改动。 | 独立 `to_vec()` 基准：2,600,472 B、40 reps、1 alloc/rep、mismatch=0：avg **0.8631** / p50 0.8632 / p95 1.0851 / max 1.1861 ms。**信息性成本，不宣称已获得收益**。 | `target_x=517 / canvas 1126×965`（2 轮，n=18 min / 20 rest，同二进制）：min steady raster p50 6.874 / p95 14.209 / frame p50 8.053 / p95 15.564 / first_frame 9.174 / first_raster 13.878 / first_total 31.958 / dropped 0.167；rest capture 31.703 / first_frame 24.752 / first_raster 1.446 / first_total 15.973 / steady raster p50 8.745 / p95 13.325 / frame p50 9.841 / p95 14.518 / dropped 1.150（max 4）。该批环境负载偏高（报告已记录），与源码无关，不用于前后对比。 | 无变化；Minimize 每次仍 1 次分配 + 2,600,472B 共享段→`Vec` 复制；`FrameSource` 构造本身 0 clone；无冗余二次复制。 | **NO-GO**（保留 `to_vec()`；零拷贝需协议/FrameSource/unsafe/映射生命周期改动，被范围禁止；取消/回滚/超时/多窗口验证均通过）。 |

### 3.1 CPU-1 关键补充

- 未采用的 `fused-coefficient` 近似：B2 微基准中有 **3,215 字节**边缘像素差异且无速度优势（7.038 vs 6.680ms avg），因破坏逐字节一致被否决。
- 正式收益小于 B2 微基准（avg -15.7%）：CPU-1 报告解释为 release 下 LLVM 已提升部分循环不变项、4 字节 `copy_from_slice` 已降为单次 dword 搬运，以及 bbox union 清屏只节省未使用区域；不拿微基准数字冒充正式 E2E 收益。
- CPU-1 配对 E2E 的 `capture_ms`（未修改 `capture.rs`）为 rest baseline 23.858 / optimized 21.510ms（-9.8%）——属环境噪声，不作为收益声明。

### 3.2 CPU-2 关键补充

- 所有权安全性：daemon 单 worker 线程串行执行 `handle_event`，`Snapshot` 只在 restore 分支局部独占；`render_genie(&source, &opts)` 同步借用，返回后 `source` 析构；成功、捕获失败、空快照、target 失败、render 失败/回滚路径均在作用域内释放；无 `Drop` 二次释放、无跨线程/异步持有。
- 失败回滚：restore `target_unresolved` 实测恢复 **73.24ms**（<1000ms，无 5s 看门狗）；`render_errors=0`、`uncloak_timeout=0`，UIA 解析后正常 minimize/restore 各 1 次。
- 崩溃看门狗：minimize recovered 0.136s、restore recovered 0.187s，`ok=true`，app 存活。
- 多窗口隔离：A `886×593`（target_x=693）、B `606×453`（target_x=737），3 轮背靠背并发，`all_rounds_state_ok=true`、`pair_ok=true`、`dims_disjoint=true`（a_min=3/a_rest=4/b_min=3/b_rest=4）、`render_errors=0`。
- 内存探针（3+3 轮，6 个 measured 周期）：`active_private_max` baseline 9.199/9.223/9.430（中位 9.223，均值 9.284）vs optimized 9.426/9.176/9.211（中位 9.211，均值 9.271）MB；`active_ws_max` 27.918/27.930 vs 27.902/27.909 MB；`handles_max` 189–190 vs 189；idle/post private 2.508–2.742 vs 2.488–2.734 MB。整进程峰值无显著变化，交接阶段瞬时像素缓冲减半（-2.48MiB）。

### 3.3 CPU-3 关键补充

- Minimize 链路：Hook `capture_into` 直接写共享段（P2-A 已去中间 `Vec`）；daemon `open_snapshot.to_vec()` 复制 2,600,472B 后立即 `UnmapViewOfFile`/`CloseHandle`；随后 `FrameSource` 结构体字面量直接移动 `pixels`（0 clone）；`render_genie` 只读 `&source.pixels`。无任何中间大块复制可去。
- 零拷贝被否决的关键原因：共享内存不是 Rust 全局分配器所有，`Vec::from_raw_parts` 会导致错误释放/UB；保留视图需改 `FrameSource.pixels` 类型/渲染 API/测试、新增 `unsafe` guard、改变 `mapped_event` 语义并延长 2.6MB 映射生命周期至整个动画；均在禁止范围。
- 验证：取消/打断测试（900ms 动画中 minimize→restore→minimize）`ok=true`、3 条 ANIM、最终 `iconic=false, visible=true, cloak=0, app_alive=true`、0 render 错误/0 uncloak 超时；rollback 136.57ms；crash 0.133s / 0.185s；多窗口 A target 517 / B target 561 三轮通过；单测 16 passed / 2 ignored。

---

## 四、P2-A / P2-B 与 CPU 路线整体数据

### 4.1 P2-A：Hook 到 daemon 的延迟变化（最小化生效）

| 指标（ms） | P1 基线（n=6） | P2-A（n=20） | 变化/判定 |
| :--- | ---: | ---: | :--- |
| minimize 生效（`PostMessage(WM_APP_MINIMIZE)` → `IsIconic` 首次为真） | p50 68.02 / p95 80.55 / max 80.55 | p50 **28.15** / p95 **46.29** / p99 **48.03** / max **48.03** / mean 32.18 | p50 -58.6%、p95 -42.5%；**≤50ms 硬上限通过**，但 **≤20ms 目标未达**（因 `PrintWindow` 仍在 Hook 线程同步执行）。 |
| restore 生效（`PostMessage(WM_APP_RESTORE)` → `!IsIconic`） | p50 2.05 / p95 2.16 / max 2.16 | p50 1.06 / p95 3.88 / p99 6.28 / max 6.28 / mean 1.82 | 低延迟保持；n=6 vs n=20，不跨样本硬外推。 |

- P2-A 改动实质：删除 Hook 线程等待 `mapped_event`（旧 120ms）与 `first_frame_event`（旧 `GATE_MS=80ms`）；`SharedSection::create` 保持视图，`capture_into` 由 DIB 直接写共享段（消除中间 `Vec` + 第二次整幅拷贝）；`into_handle` 取消映射并把 section 句柄交给 cleanup 线程；cleanup 线程异步等待 `mapped_event ≤2000ms` / `uncloak` / `done ≤5000ms`。
- **未测**：Hook 同步执行总时长（`begin_animation` + 包装）、`PrintWindow` 耗时、共享段写入耗时、`PostMessageW` 耗时（按约束未新增 I/O 插桩，全部标为**待测**；P1 E3 独立实验 `PrintWindow` p50 13.07/p99 24.11ms 不能当作本轮分段实测）。
- daemon 首帧：P2-A E2E `first_frame_ms` 实测范围 6.21–39.36ms；首帧前门控移除后的视觉空档**未做 120fps 逐帧验证**，属残余风险。
- 真实场景：E2E 10/10 轮全部状态通过；`syscommand` 3/3 轮通过；daemon 延迟消费 2600ms 双窗口测试中 B 窗口动画因 `MAPPED_WAIT_MS=2000` 超时安全丢弃（`open_snapshot` os error 2），窗口保持 `iconic=true, visible=true, cloak=0`，句柄保持 151，无卡死/重复动画；crash 测试 minimize 0.131s / restore 0.18s 恢复。

### 4.2 P2-B：任务栏定位对动画触发与恢复的影响

- 根因修复：`uia.rs` 重写为 AppId-first 三层唯一性解析（AppId → 标题 → 进程 stem；同层 >1 即 `Ambiguous`，不取首个、不落入弱层；应用按钮过滤；rect 合法性校验）；`daemon.rs` 删除任务栏中点 960 回退，缓存改为 `CacheEntry { x, taskbar_hwnd, taskbar_rect, at_ms }`（TTL 60s、容量 64、布局变化失效），仅 `Unique` 与光标快速路径入缓存；统一 `rollback_event`（uncloak ≤150ms → 恢复 transitions → signal done）。

| 场景 | 实测结果 | 影响 |
| :--- | :--- | :--- |
| Notepad 本地化名称定位 | `target_x=693, outcome=unique, via=appid, elapsed=138.20ms`（warm 88.65ms）；真实点击按钮中心 `(693,1056)` → `IsIconic` true→false 往返验证 | 正确 AppId 命中，不再依赖中文标题/英文别名。 |
| Explorer 定位 | `target_x=165, outcome=unique, via=appid, elapsed=267.52ms`（warm 145.08ms），≠960 | 避免并列/错误中点。 |
| 首次非任务栏触发（缓存为空，光标任务栏外） | 第 1 次 minimize 与紧接 restore 各 1 次 `target_fail:target_unresolved`（seq=1/2），无 960 动画；`rollback_event` 使 restore 从发送到 `visible && !iconic && cloak=0` 实测 **92.59ms**（避免 5s 看门狗）；异步 UIA 完成 `UIA_RESOLVED target_x=693 elapsed=298.86ms`；后续 minimize/restore `target_x=693`（`any_anim_960=false`） | **行为变化**：冷缓存 + 光标不在任务栏时，首次动画改为安全跳过（原生切换），UIA 解析完成后恢复动画；每次冷启动/新 HWND 可能丢弃 1 次首动画（E2E 每轮 1/10 行 `target_fail`，排除后后续均正确）。 |
| 光标快速路径（光标在任务栏内 `(693,1056)`） | 首动画 `target_x=693 == cursor_x`，`target_fail=0`，`UIA_RESOLVED=0`（未触发异步查询） | 快速路径保留。 |
| 回归 E2E / syscommand | 10 轮：1 条 `target_fail` + 19 条 `ok=1`，全部 `target_x=693`；syscommand 3 轮：1 条 `target_fail` + 5 条 `ok=1` | 与 P2-B 报告一致；渲染路径未改。 |
| CPU-2/CPU-3 复核 | rollback 73.24ms / 136.57ms，均 `ok=true`；双窗口 A/B target_x 不同且 `dims_disjoint=true` | 失败路径与多窗口定位稳定。 |

- P2-B 残余风险（沿用其报告第十节）：F-1 `stem_lower.len() >= 4 && aid.contains(stem)` 可能误命中短/通用 stem（如 `code` vs `OpenAI.Codex`）；F-2 `spawn_uia_lookup` 完成后无条件 `cache_put` 可能与光标快速路径或任务栏布局变化产生覆盖竞态；真实重复 AppId 的 `Ambiguous` 未在真机构造（仅单测）；多屏/高 DPI/其他语言/自动隐藏未复测。P2-B 判定 **CONDITIONAL PASS**。
- P2-B 不改变渲染器、捕获、渲染性能；其 E2E 数据使用 C1-A 之前的旧 `render_ms` 口径（且无 steady 拆分），不与 §5 的 C1-A 指标混用。

### 4.3 CPU 路线统一数据表（按阶段/画布/target 分列，不跨表相减）

**表 4.3.1 首帧、捕获与完整周期（各动画均值的跨动画均值；括号内为跨动画 p95）**

| 阶段 / 臂 | target_x / canvas / window | 轮数 / n(min,rest) | `setup_ms` min/rest | `first_frame_ms` min/rest | `first_raster` min/rest | `first_submit` min/rest | `first_dwmflush` min/rest | `first_total` min/rest | `capture_ms` rest | `total_ms` min/rest | `worker_total_ms` min/rest | `worker_residual` min/rest | `dropped` min/rest |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| CPU-1 baseline | 649 / 1122×965 / 966×673 | 3 / 27,30 | 7.365 / 6.730 | 7.370(10.85) / 23.753(26.71) | 10.872 / 1.173 | 2.577 / 2.155 | 6.937 / 7.261 | 22.878 / 12.338 | 23.858(29.46) | 362.268 / 367.730 | 376.275 / 406.035 | 14.007 / 14.448 | 0.000 / 1.000 |
| **CPU-1 optimized** | 649 / 1122×965 / 966×673 | 4 / 36,40 | 6.923 / 6.500 | **6.930**(10.33) / **23.480**(26.01) | **9.355 / 0.884** | 2.071 / 2.076 | 7.673 / 6.753 | **21.523 / 11.510** | 21.510(28.31) | 360.891 / 367.202 | 373.737 / 402.499 | 12.846 / 13.786 | 0.000 / 0.975 |
| CPU-2 baseline | 693 / 1136×965 / 966×673 | 3 / 27,30 | 8.115 / 6.033 | 8.123(11.79) / 23.003(26.29) | 11.098 / 1.001 | 2.847 / 2.457 | 8.611 / 7.459 | 26.207 / 13.130 | 26.480(35.03) | 360.102 / 368.716 | 375.485 / 409.975 | 15.383 / 14.780 | 0.000 / 1.000 |
| CPU-2 optimized（= 最终 binary） | 693 / 1136×965 / 966×673 | 3 / 27,30 | 8.073 / 6.106 | 8.080(13.33) / 23.117(25.41) | 11.402 / 1.005 | 3.033 / 2.503 | 9.409 / 7.478 | 27.645 / 13.279 | 27.484(40.98) | 360.390 / 369.028 | 375.893 / 411.120 | 15.503 / 14.607 | 0.000 / 1.000 |
| CPU-3 current（同最终 binary） | 517 / 1126×965 / 966×673 | 2 / 18,20 | 9.165 / 7.712 | 9.174(21.24) / 24.752(27.89) | 13.878 / 1.446 | 3.288 / 3.011 | 11.034 / 9.002 | 31.958 / 15.973 | 31.703(40.41) | 357.561 / 373.177 | 375.231 / 424.015 | 17.670 / 19.134 | 0.167 / 1.150 |
| Paired baseline（CPU-1 前保存 baseline exe） | 646 / 1407×936 / 1207×841 | 2 / 18,20 | 6.514 / 4.520 | 6.519(12.12) / 21.555(23.31) | 15.074 / 1.009 | 2.442 / 2.454 | 9.503 / 7.536 | 28.695 / 12.284 | 25.306(29.43) | 356.840 / 372.897 | 369.796 / 409.019 | 12.956 / 10.817 | 0.000 / 1.000 |
| **Paired final（当前 Release）** | 646 / 1407×936 / 1207×841 | 2 / 18,20 | 6.932 / 4.425 | 6.938(11.60) / 21.422(22.82) | 14.786 / 1.014 | 2.592 / 2.439 | 8.997 / 7.832 | 28.372 / 12.652 | 27.977(34.75) | 360.259 / 373.175 | 373.766 / 410.493 | 13.506 / 9.339 | 0.000 / 1.000 |

> 注：`setup_ms` 列为 cross-animation 均值；CPU-1 report 未列 `setup_ms`/`total_ms`/`first_frame_ms`，本表由原始 `e2_metrics.csv` 汇总（与 CPU-1 report 的 `first_raster` 等完全对齐）。`worker_residual` 含 target/事件/交接/收尾，不是纯 teardown。

**表 4.3.2 稳态帧与帧间隔（行内 p50/p95/max 再跨动画取均值）**

| 阶段 / 臂 | `steady_raster` p50 / p95 / max | `steady_submit` p50 / p95 | `steady_frame` p50 / p95 / max | `steady_int` p50 / p95 / max | `frames_pres` min/rest (deg) | 失败行 / 总行 |
| :--- | :--- | :--- | :--- | :--- | :--- | ---: |
| CPU-1 baseline | min 4.786 / 10.276 / 11.066；rest 7.117 / 10.231 / 10.675 | min 0.817 / 1.077；rest 0.799 / 1.007 | min 5.639 / 11.275 / 12.111；rest 7.925 / 11.092 / 11.544 | min 16.485 / 17.753 / 18.351；rest 17.462 / 18.975 / 19.545 | 20.000 / 21.000 (1.926/1.000) | 3 / 60 |
| **CPU-1 optimized** | min **4.528 / 9.164 / 9.701**；rest **6.550 / 9.464 / 9.861** | min 0.774 / 1.026；rest 0.791 / 1.004 | min **5.365 / 10.046 / 10.709**；rest **7.335 / 10.366 / 10.760** | min 16.514 / 17.689 / 18.307；rest 17.468 / 18.833 / 19.288 | 20.111 / 21.000 (1.833/1.000) | 4 / 80 |
| CPU-2 baseline | min 5.091 / 11.800 / 12.572；rest 7.139 / 10.654 / 11.212 | min 0.901 / 1.298；rest 0.866 / 1.143 | min 6.091 / 12.858 / 14.145；rest 8.052 / 11.617 / 12.184 | min 16.456 / 17.795 / 18.628；rest 17.482 / 19.113 / 19.963 | 20.000 / 21.000 (1.556/1.000) | 3 / 60 |
| CPU-2 optimized（最终） | min 5.074 / 12.453 / 13.685；rest 7.692 / 11.075 / 11.745 | min 0.904 / 1.290；rest 0.873 / 1.140 | min 5.976 / 13.573 / 15.192；rest 8.580 / 12.060 / 12.725 | min 16.419 / 17.913 / 18.922；rest 17.511 / 19.216 / 19.774 | 19.852 / 21.000 (1.630/1.000) | 3 / 60 |
| CPU-3 current（高负载时机） | min 6.874 / 14.209 / 16.097；rest 8.745 / 13.325 / 14.931 | min 1.121 / 1.557；rest 1.040 / 1.490 | min 8.053 / 15.564 / 17.599；rest 9.841 / 14.518 / 16.407 | min 16.494 / 18.440 / 20.664；rest 17.595 / 20.253 / 22.047 | 19.444 / 20.850 (1.444/1.000) | 2 / 40 |
| Paired baseline | min 5.817 / 14.995 / 15.951；rest 8.421 / 14.469 / 15.241 | min 1.008 / 1.281；rest 0.991 / 1.280 | min 6.826 / 16.098 / 17.148；rest 9.403 / 15.491 / 16.310 | min 16.424 / 18.122 / 18.950；rest 17.703 / 19.476 / 20.345 | 19.778 / 20.950 (1.389/1.000) | 2 / 40 |
| **Paired final（当前 Release）** | min **5.284 / 13.487 / 14.159**；rest **8.049 / 14.295 / 14.824** | min 0.975 / 1.188；rest 0.973 / 1.224 | min **6.336 / 14.496 / 15.208**；rest **9.018 / 15.293 / 15.899** | min 16.382 / 17.782 / 18.387；rest 17.672 / 19.544 / 20.536 | 19.889 / 21.000 (1.556/1.000) | 2 / 40 |

**表 4.3.3 快照复制与所有权交接（独立受控基准；按阶段分开）**

| 路径 | 大小 | 优化前 | 优化后 | 节省 | 证据 |
| :--- | ---: | :--- | :--- | :--- | :--- |
| Restore `FrameSource::from_snapshot`（CPU-2） | 966×673×4 = 2,600,472 B | `pixels.clone()` + 构造：1 次分配 + 2,600,472B 拷贝；avg 0.5485 / p95 0.6627 / max 0.7442 ms；交接瞬时存活 5,200,944B | 按值移动 `pixels`：0 分配 + 0 拷贝；avg **0.0003** / p95 **0.0001** / max 0.0119 ms；存活 2,600,472B | **-0.5482ms avg（p95 -0.6626ms）**，复制 **-2,600,472B**，分配 **-1 次**，瞬时缓冲 **-2.48 MiB** | `target/p2c_cpu2_evidence/handoff_bench_raw.txt`（40 reps，mismatch=0） |
| Minimize `open_snapshot.to_vec()`（CPU-3） | 2,600,472 B | 共享段→daemon `Vec`：1 次分配 + 2,600,472B 复制（必须保留） | 未改（NO-GO） | 0（不宣称收益） | `target/p2c_cpu3_evidence/tovec_bench.txt`（40 reps，mismatch=0，avg 0.8631 / p50 0.8632 / p95 1.0851 / max 1.1861 ms） |
| Restore `capture_window_auto` DIB→`out`（保留） | 2,600,472 B | `PrintWindow` + DIB→`Vec` 1 次复制（DIB 必须当次释放） | 未改 | 0（必要拷贝；见 §8 否决） | `capture.rs` 代码审计 + E2E `capture_ms` |

---

## 五、可比的端到端性能对照

### 5.1 公平性前提核对

| 维度 | 现有 CPU-1 配对 | 现有 CPU-2 配对 | 本阶段最小配对（whole-route） | 结论 |
| :--- | :--- | :--- | :--- | :--- |
| 目标窗口 | `lumen-test-app`，ext `966×673`（逻辑） | `lumen-test-app`，ext `966×673` | `lumen-test-app`，ext `1207×841`（当前环境 DPI 坐标，4 轮完全一致） | 各配对内部相同；跨配对窗口/画布不同。 |
| 画布尺寸/target_x | `1122×965` / `649` | `1136×965` / `693` | `1407×936` / `646` | 配对内部严格相同；跨阶段禁止相减。 |
| 输入快照 | 同一 test-app、980×680 客户区、相同绘制内容 | 同左 | 同左（窗口物理尺寸在当前 DPI 下为 1207×841） | 同应用/同测试图；各运行捕获快照尺寸与其窗口一致。 |
| 动画帧数 | minimize ~20 presented / 1–2 deg；restore 21 presented / 1 deg | 同左 | minimize 19.8–19.9 presented（paired），restore 21 presented | 同协议、同退化守卫；帧数在正常波动内一致。 |
| 预热与统计 | `cycles=10, dwell=0.8, tiles=24, duration=350ms`；每轮第 1 条 minimize `target_unresolved` 排除；C1-A 指标 | 同左 | 同左；2 轮 baseline + 2 轮 final 交替（B-F-B-F） | 相同协议；配对用保存的 CPU-1 前 baseline exe（hash `6415397F...`）vs 当前 Release（hash `AC30E637...`）。 |
| 构建/源码 | baseline = P2-A+B+C1-A；optimized = +CPU-1 | baseline = +CPU-1；optimized = +CPU-2 | baseline = P2-A+B+C1-A；final = +CPU-1+CPU-2（= 当前 Release） | 各配对变量单一/明确。 |

**为什么需要最小配对测试**：现有完整 E2E 证据中，CPU-1（target 649 / canvas 1122×965）与 CPU-2（target 693 / canvas 1136×965）各自公平，但没有「保存的 CPU-1 前 baseline vs 当前 Release」同 target/同画布的整路线对照。按任务要求，仅运行最小必要配对（2+2 轮，交替 B/F/B/F，各 10 cycles），没有重复此前的完整矩阵。4 轮均：

- `SUMMARY` 全项 true（`all_iconic_min/all_not_iconic_rest/all_visible_rest/all_uncloaked_rest/app_alive/daemon_alive`）；
- `METRICS_LINES 21`（1 条预期首次 `target_fail:target_unresolved` + 20 条动画）；
- daemon 日志 `render error` 0、`uncloak ack timeout` 0、`capture failed` 0、`open_snapshot failed` 0；`target_for failed` 每轮恰 1 条；
- 4 轮全部 `target_x=646`、`canvas=1407×936`、`win=(134,125)-(1341,966) = 1207×841`、`target=(632,1020)-(660,1061)`，无环境漂移；证据 `target/p2c_cpu_final_evidence/{baseline_pair_1,final_pair_1,baseline_pair_2,final_pair_2}/`。

> 说明：该配对运行测得的窗口/画布（1207×841 / 1407×936）大于此前阶段（966×673 / 1122–1136×965），与之前报告中的 DPI/窗口坐标状态不同。基线/最终两臂 4 轮条件完全一致，故作为独立整路线配对表使用；**不与 §5.2/5.3 的绝对毫秒数混算或相减**。

### 5.2 CPU-1 公平 A/B（同 target 649、canvas 1122×965，win 966×673）

| 指标 | Minimize baseline → opt（n=27→36） | 变化 | Restore baseline → opt（n=30→40） | 变化 |
| :--- | :--- | ---: | :--- | ---: |
| `steady_raster` p50 | 4.786 → 4.528 ms | **-5.4%** | 7.117 → 6.550 ms | **-8.0%** |
| `steady_raster` p95 | 10.276 → 9.164 ms | **-10.8%** | 10.231 → 9.464 ms | **-7.5%** |
| `steady_raster` max | 11.066 → 9.701 ms | **-12.3%** | 10.675 → 9.861 ms | **-7.6%** |
| `steady_frame` p50 | 5.639 → 5.365 ms | -4.9% | 7.925 → 7.335 ms | -7.4% |
| `steady_frame` p95 | 11.275 → 10.046 ms | -10.9% | 11.092 → 10.366 ms | -6.5% |
| `steady_frame` max | 12.111 → 10.709 ms | -11.6% | 11.544 → 10.760 ms | -6.8% |
| `steady_submit` p50 / p95 | 0.817/1.077 → 0.774/1.026 ms | -5.3% / -4.7% | 0.799/1.007 → 0.791/1.004 ms | -1.0% / -0.3% |
| `first_raster` / `first_total` | 10.872/22.878 → 9.355/21.523 ms | -14.0% / -5.9% | 1.173/12.338 → 0.884/11.510 ms | -24.6% / -6.7% |
| `first_frame`（原始 CSV 汇总） | 7.370 → 6.930 ms | -6.0% | 23.753 → 23.480 ms | -1.1% |
| `steady_int` p50 / p95 / max | 16.485/17.753/18.351 → 16.514/17.689/18.307 | +0.2% / -0.4% / -0.2% | 17.462/18.975/19.545 → 17.468/18.833/19.288 | +0.0% / -0.7% / -1.3% |
| `dropped`（legacy） | 0.000 → 0.000 | — | 1.000 → 0.975 | -2.5%（仍 ~1 次/动画） |

结论：CPU-1 在严格同画布/同 target/同输入/同协议下取得稳定正向收益（raster p50 -5.4%/-8.0%，p95 -10.8%/-7.5%）；`submit` 未修改，其小幅变化属噪声，不作为收益声明；帧间隔与 60Hz 节拍基本不变；未修改的 `capture_ms`（23.858→21.510）也属运行波动，不归因于 CPU-1。

### 5.3 CPU-2 公平 A/B（同 target 693、canvas 1136×965，win 966×673）

| 指标 | Minimize baseline → opt（n=27→27） | 变化 | Restore baseline → opt（n=30→30） | 变化 |
| :--- | :--- | ---: | :--- | ---: |
| `capture_ms` | 0 / 0 | — | 26.480 → 27.484 ms | +3.8%（噪声；capture 未改） |
| `first_frame` | 8.123 → 8.080 ms | -0.5% | 23.003 → 23.117 ms | +0.5% |
| `first_raster` / `first_submit` / `first_dwmflush` | 11.098/2.847/8.611 → 11.402/3.033/9.409 | +2.7% / +6.5% / +9.3%（噪声） | 1.001/2.457/7.459 → 1.005/2.503/7.478 | +0.4% / +1.9% / +0.3% |
| `first_total` | 26.207 → 27.645 ms | +5.5%（噪声） | 13.130 → 13.279 ms | +1.1% |
| `total_ms` / `worker_total_ms` | 360.102/375.485 → 360.390/375.893 | +0.1% / +0.1% | 368.716/409.975 → 369.028/411.120 | +0.1% / +0.3% |
| `worker_residual_ms` | 15.383 → 15.503 ms | +0.8% | 14.780 → 14.607 ms | -1.2% |
| `steady_raster` p50 / p95 | 5.091/11.800 → 5.074/12.453 | -0.3% / +5.5%（噪声） | 7.139/10.654 → 7.692/11.075 | +7.7% / +4.0%（噪声） |
| `steady_frame` p50 / p95 | 6.091/12.858 → 5.976/13.573 | -1.9% / +5.6%（噪声） | 8.052/11.617 → 8.580/12.060 | +6.6% / +3.8%（噪声） |
| `dropped` / `frames_pres` | 0 / 20.0 → 0 / 19.85 | 噪声 | 1.000/21 → 1.000/21 | 0% |
| 受控交接耗时（独立基准） | — | — | **0.5485 → 0.0003 ms** | **-0.5482ms avg（p95 -0.6626）** |

结论：CPU-2 的确定性收益是 **0.5482ms 交接时间 + 2,600,472B 拷贝 + 1 次分配**；但 E2E 被 ~26–27ms capture、~23ms first_frame、350ms 动画周期与运行抖动淹没，**不能从 E2E 均值读出收益**；同时未观察到回归（渲染器代码/输出未变）。e2e 中 steady raster 的波动（如 restore p50 +7.7%）与 CPU-1 报告记录的 ±10% 级运行抖动一致，不作为 CPU-2 回归或收益。

### 5.4 整路线最小配对 A/B（同 target 646、canvas 1407×936、win 1207×841；2+2 轮）

| 指标 | Minimize baseline → final（n=18→18） | 变化 | Restore baseline → final（n=20→20） | 变化 |
| :--- | :--- | ---: | :--- | ---: |
| `steady_raster` p50 / p95 / max | 5.817 / 14.995 / 15.951 → **5.284 / 13.487 / 14.159 ms** | **-9.2% / -10.1% / -11.2%** | 8.421 / 14.469 / 15.241 → **8.049 / 14.295 / 14.824 ms** | **-4.4% / -1.2% / -2.7%** |
| `steady_submit` p50 / p95 | 1.008/1.281 → 0.975/1.188 ms | -3.3% / -7.3%（噪声） | 0.991/1.280 → 0.973/1.224 ms | -1.8% / -4.4%（噪声） |
| `steady_frame` p50 / p95 / max | 6.826 / 16.098 / 17.148 → **6.336 / 14.496 / 15.208 ms** | **-7.2% / -10.0% / -11.3%** | 9.403 / 15.491 / 16.310 → **9.018 / 15.293 / 15.899 ms** | **-4.1% / -1.3% / -2.5%** |
| `first_raster` / `first_submit` / `first_dwmflush` | 15.074/2.442/9.503 → 14.786/2.592/8.997 | -1.9% / +6.1% / -5.3%（噪声） | 1.009/2.454/7.536 → 1.014/2.439/7.832 | +0.5% / -0.6% / +3.9%（噪声） |
| `first_frame` / `first_total` | 6.519/28.695 → 6.938/28.372 ms | +6.4% / -1.1%（噪声） | 21.555/12.284 → 21.422/12.652 ms | -0.6% / +3.0% |
| `capture_ms` | 0 / 0 | — | 25.306 → 27.977 ms | +10.6%（capture 未改；噪声） |
| `total_ms` / `worker_total_ms` | 356.840/369.796 → 360.259/373.766 | +1.0% / +1.1%（噪声） | 372.897/409.019 → 373.175/410.493 | +0.1% / +0.4% |
| `steady_int` p50 / p95 / max | 16.424/18.122/18.950 → 16.382/17.782/18.387 | -0.3% / -1.9% / -3.0% | 17.703/19.476/20.345 → 17.672/19.544/20.536 | -0.2% / +0.3% / +0.9% |
| `dropped` / `frames_pres` | 0.000/19.778 → 0.000/19.889 | — | 1.000/20.950 → 1.000/21.000 | 仍 ~1 次/restore |

结论（整路线配对，只有同一 1407×936 画布内可比）：

- **稳态光栅/整帧有真实下降**：minimize 约 -9~-11%，restore 约 -1~-4%（更大画布/更高环境负载下，restore 受显存/缓存/系统抖动影响幅度较小）；
- **首帧、捕获、提交、帧间隔、完整周期无可见改善**：这些路径未被 CPU-1/CPU-2 优化（submit/capture/DWM/动画时长未改；首帧 raster 在更大画布的第一次全清场景波动大），均落在运行噪声内；
- 恢复段 legacy `dropped` 仍为 1.0/动画，未改善；`total_ms`/`worker_total_ms` 由 350ms 动画时长 + 60Hz pacing 决定，~几% 光栅改善不会显著改变总周期；
- 这证明「继续优化光栅已不是端到端延迟的主导杠杆」：继续在 raster 内部做微优化，收益被 capture/first-frame/350ms 周期稀释，且已违反本阶段“不做无证据微优化”的边界。

### 5.5 受控同输入基准汇总

| 基准 | 条件 | baseline / 旧 | optimized / 新 | 差异 | mismatch |
| :--- | :--- | :--- | :--- | :--- | ---: |
| CPU-1 正式 `render_frame`（release） | 480×360 src、canvas 520×700、tiles=16、48 帧×5 reps=240 样本 | avg 1.683 / p50 1.816 / p95 3.510 / max 5.046 ms | avg **1.592** / p50 **1.796** / p95 **3.398** / max **4.359 ms** | avg **-5.4%** / p50 -1.1% / p95 -3.2% / max **-13.6%** | **0**（48 帧预热全量对比） |
| CPU-1 B2 微基准参考（非正式代码） | 1207×841 src、canvas 1393×936 @ (41,125)、tiles=24、20 帧×5 reps=100 样本 | avg 7.926 / p50 6.804 / p95 19.132 / max 22.124 ms | avg **6.680** / p50 **5.958** / p95 **14.658** / max **16.127 ms** | avg **-15.7%** / p50 -12.4% / p95 **-23.4%** / max -27.1% | 0（微基准镜像） |
| CPU-2 Restore 交接（release） | 966×673×4 = 2,600,472B、40 reps | clone avg 0.5485 / p50 0.5622 / p95 0.6627 / max 0.7442 ms | move avg **0.0003** / p50 0.0000 / p95 **0.0001** / max 0.0119 ms | 省 avg **0.5482ms** / p95 **0.6626ms** | **0**（40 reps） |
| CPU-3 Minimize `to_vec`（独立 rustc -O） | 2,600,472B、40 reps、1 alloc/rep | —（未改，信息性） | avg 0.8631 / p50 0.8632 / p95 1.0851 / max 1.1861 ms | 无代码变化 | **0** |
| B1 公平 CPU layered vs DComp（独立 spike） | canvas 1393×936 @ (41,125)、src 1207×841、tiles=24、20 帧×5 runs | CPU steady frame p50 **7.483** / p95 **15.740 ms**；init 4.339ms；first_frame_wall 28.974ms；loop CPU 44.0%；cleanup 4.571ms | DComp fresh p50 0.562–0.569 / p95 0.743–0.779 ms；init 233.9–250.0ms（D3D11 216–230ms）；first_wall 244.1–259.1ms；keepalive init 14.95ms / first_wall 24.6ms | GPU 稳态快 ~12×，但首帧/资源不合 P0 | —（边缘像素规则差异见 B1） |

---

## 六、当前主要性能瓶颈（基于实测，而非猜测）

### 6.1 稳态帧：CPU 软件光栅占主导

| 数据集 | 稳态帧均值（p50） | `steady_raster` p50 | 光栅占整帧 | `steady_submit` p50 | 提交占整帧 |
| :--- | ---: | ---: | ---: | ---: | ---: |
| CPU-1 optimized minimize | 5.365 ms | 4.528 ms | **84.4%** | 0.774 ms | 14.4% |
| CPU-1 optimized restore | 7.335 ms | 6.550 ms | **89.3%** | 0.791 ms | 10.8% |
| Paired final minimize | 6.336 ms | 5.284 ms | **83.4%** | 0.975 ms | 15.4% |
| Paired final restore | 9.018 ms | 8.049 ms | **89.3%** | 0.973 ms | 10.8% |

- 稳态帧主要成本仍是 CPU 逐像素光栅（三角形覆盖 + 最近邻采样 + 4 字节拷贝）；`UpdateLayeredWindow` 提交只有 ~0.8–1.0ms p50（1.0–1.5ms p95），**不是主因**。
- 光栅 p95 仍接近 60Hz 预算：CPU-1 optimized raster p95 9.16（min）/9.46ms（rest），frame p95 10.05/10.37ms；paired final 更大画布 raster p95 13.49/14.30ms、frame p95 14.50/15.29ms；CPU-3 高负载运行出现单动画 raster max 44.14ms、frame max 49.39ms、interval max 49.49ms。这些尾延迟会造成恢复段偶发 `dropped` 与 60Hz 抖动。
- GPU C2 的稳态优势虽真实（DComp p50 0.56–0.62ms / p95 0.74–0.78ms），但被 P0 资源/首帧成本否决；在现有 CPU 路线内，CPU-1 的 formal 收益已降到 ~5–10%，继续对已不占主导的微路径（warp_grid 0.003ms、teardown clone µs 级）优化没有意义。

### 6.2 端到端准备/延迟阶段：捕获与 Hook 同步 PrintWindow 占主导

| 路径阶段 | 典型实测（最终/配对） | 占比/说明 |
| :--- | ---: | :--- |
| Minimize 用户动作 → `IsIconic`（P2-A） | p50 28.15ms / p95 46.29ms / max 48.03ms | 主要由目标进程 Hook 线程内同步 `PrintWindow` + DIB 直写共享段 + PostMessage 决定；20ms 目标未达，硬上限 50ms 通过；Hook 分段耗时未测。 |
| Minimize daemon `open_snapshot.to_vec()` | 独立基准 avg 0.8631ms / p95 1.0851ms（2.60MB） | 跨进程共享内存唯一必要拷贝；相对 28–46ms 用户延迟和 350ms 周期很小；NO-GO zero-copy。 |
| Minimize daemon 首帧处理 | setup ~6.5–9.2ms；first_raster 9.4–14.8ms（首帧全清 + 1100+ 三角形）；first_submit 2.1–3.3ms；first_dwmflush 6.9–11.0ms；first_total 21.5–32.0ms（含 CPU-3 高负载批次） | 首帧全清 + `DwmFlush` 固定成本；`first_frame_ms` ≈ setup（minimize）。 |
| Restore daemon `capture_window_auto` | **21.51–31.70 ms**（CPU-1 21.51 / CPU-2 27.48 / paired 27.98 / CPU-3 31.70；p95 28.31–40.98ms） | Restore 准备阶段最大单项；`PrintWindow` + DIB→`Vec`；GPU 渲染也无法减少该项；不属于渲染器。 |
| Restore 交接（`from_snapshot`） | **0.0003ms**（CPU-2 后） | 已消除；不再是瓶颈。 |
| Restore daemon 首帧 | first_frame_ms ~21.4–24.8ms（= setup ~4–8ms + ~16.7ms 退化首帧等待）；first_raster 0.88–1.45ms（首帧在目标端小网格）；first_submit ~2.1–3.0ms；first_dwmflush 6.8–9.0ms；first_total 11.5–16.0ms | 首帧光栅很小，但存在 1 帧 pacing 等待；整体 `capture + first_frame` ≈ 44.99–56.45ms（avg），是恢复可见延迟的主体。 |
| 完整动画周期（`total_ms`） | **357–373ms**（350ms 设置值 + 末帧/循环开销） | 350ms 动画时间本身占主导；CPU 光栅/提交只决定是否掉帧/拖尾，不改变配置时长。 |
| 帧间节拍 | `steady_int` p50 16.38–17.67ms，p95 17.69–20.54ms（各常规运行），60Hz 上限 16.67ms | 60Hz 节拍驱动；p95 贴近 20.8ms 上限；负载高时最大间隔异常（CPU-3 49.49ms）。 |

### 6.3 结论：不应继续优化非主导项

1. **不应继续在 CPU 光栅内做结构外微优化**：光栅仍是稳态帧主成本，但 CPU-1 已落地且实测收益 ~5–10%；再深入需重写 raster/算法并承担逐字节一致与维护风险，超出本阶段范围且无足够收益证据。
2. **不应重启 GPU/零拷贝/Restore 优化**：GPU C2 已 NO-GO（P0 资源不合）；Minimize `to_vec` 0.86ms 为必要跨进程复制（占用户延迟 <3%）；Restore 交接已 0.0003ms；无冗余可去。
3. **真正的剩余大头在渲染器之外或产品行为**：Restore `PrintWindow` 捕获 21.5–31.7ms、Hook 同步 `PrintWindow` 最小化生效 28–46ms、350ms 动画时长 + 60Hz 上限、首帧 `DwmFlush` ~7–9ms。这些受 Hook 冻结、P2-A 边界、产品动画参数或系统合成限制，**本阶段不修改**；若未来要降低端到端首帧/最小化延迟，应单独立项（如捕获架构/DPI/异步捕获），而不是继续在光栅常数上投入。

---

## 七、P0 预算逐项验收（严格按 `P0_PERFORMANCE_BUDGET.md` 原始阈值）

> 判定口径：**PASS** = 有当前/等价证据且达到原始阈值；**CONDITIONAL PASS** = 部分达标或有明确边界/缺口但无硬失败；**FAIL** = 实测违反阈值；**未验证** = 缺少所需测量。未验证项不能计入合规。

### 7.1 空闲资源

| P0 原始要求（§2/§3.2） | 实测/证据 | 判定 |
| :--- | :--- | :--- |
| 启动/稳定空闲 10 分钟后 60s×1s：单核 CPU 平均 ≤0.1%（1s 峰值 ≤0.5%） | P1 `resources_fixed`（旧构建、5s 窗口）idle_cpu 0.0%；**当前 Release 无 10min/60s 采样**，CPU-2/3 内存探针不采 CPU | **未验证**（仅 P1 短时参考 0.0%） |
| 无动画时 GPU 引擎利用率 0%（噪声 <0.5%） | 代码审计：daemon 无任何 D3D11/DXGI/DComp/D2D 调用（纯 GDI/CPU/ULW）；B1/C1 的 `Get-Counter GPU Engine` 采样不可用；**当前二进制无正式 GPU Engine 采样** | **未验证**（代码层面无 GPU 设备，预期 0%；缺 P0 正式采样） |
| Private Working Set：均值 ≤15MB（目标 5–10MB），p95 ≤15MB | 所有探针（P1 `ws_mb`、CPU-2/3 `ws_mb`）测的是 `WorkingSetSize` 总工作集与 `PrivateUsage`，**从未测 `Working Set - Private`** | **未验证** |
| Private Bytes 均值 ≤20MB | 当前 Release 预热后 idle/post `PrivateUsage` 2.49–2.74MB（CPU-2 optimized 2.488–2.734，CPU-3 2.504–2.727；P1 冷空闲 1.25MB）——远低于 20MB；缺 10min/60s 正式采样 | **CONDITIONAL PASS**（短时值极低，10min 均值未测） |
| Working Set（含共享页）≤40MB 仅参考 | 当前 idle/post 总 WS 16.94–17.12MB；active 峰值 27.79–27.97MB（<40MB 参考）；但非 Private WS | **参考项通过（总 WS <40MB）；PWS 未验证** |
| 线程数 ≤6 | 当前 Release 无线程数测量（`mem_probe.py` 不采线程；B2 的 D3D 变体线程 7 仅作 GPU 对照） | **未验证** |
| 句柄 ≤120 | **冷启动未触发 UIA：P1 idle 94；一旦触发 UIA/动画后：当前内存探针 idle/post 均 184、active 峰值 189–190（CPU-2 baseline 190 / opt 189；CPU-3 189）。`docs/P1_E4_1_UIA_LIFECYCLE_ARCHITECTURE_ADR.md` 明确记录 UIA 运行时 +92 句柄（基线 95→187）且 A/B 均无法释放，需产品级预算/进程隔离决策。184 > 120。** | **FAIL**（已触发 UIA 后的空闲态；P1 遗留 P0 缺口，非 CPU 渲染引入；10min 稳态不回落） |
| 无 WebView2 子进程、无周期 <1s 定时器、空闲磁盘写 0 | 原生 Rust daemon/无 WebView2 依赖；源码审计 daemon 空闲为阻塞消息等待、动画用 HiResTimer 仅动画期间；空闲磁盘写/长期定时器未用 ETW/Procmon 采样 | **无 WebView2：PASS（代码/依赖）**；空闲 I/O/定时器正式观测**未验证** |

### 7.2 动画期间资源与内存

| P0 原始要求（§4.2） | 实测/证据 | 判定 |
| :--- | :--- | :--- |
| 1080p 额外私有内存峰值 ≤40MB（典型 <25MB）；1440p ≤70MB；4K ≤150MB（硬上限 200MB） | 当前测试窗口 966×673（canvas 1136×965）active Private Bytes 峰值 9.18–9.43MB（总进程值；预热 idle 2.5–2.7 → 增量约 6.5–6.9MB）；总 WS 峰值 27.79–27.97MB（<40MB 参考）；配对窗口 1207×841 未采内存。**1080p/1440p/4K 未测** | **CONDITIONAL PASS**（已测小窗口远低于 40MB；高分辨率/大画布未验证） |
| 动画期间 GPU 内存仅按需使用、动画后释放；空闲 GPU 0% | CPU 路线未创建任何 GPU 设备/显存（P1/C1 参考 GPU 0）；C1/B1 GPU 显存数据仅来自 DComp spike 且已否决；当前无 GPU 显存计数器采样 | **未验证**（架构上无 GPU 内存；缺正式采样） |
| CPU 渲染线程单帧 p95 ≤4ms（R2）/ ≤8ms（R1，1080p） | CPU-1 optimized 稳态 raster p95 9.164（min）/9.464ms（rest），frame p95 10.046/10.366ms（跨动画均值）；配对最终更大画布 raster p95 13.487/14.295ms，frame p95 14.496/15.293ms；**均 >8ms（R1）且 >4ms（R2）**。当前路线是 R0 CPU 基线，非 R1/R2 | **FAIL（相对 P0 R1/R2 单帧目标）**；60Hz 帧预算内多数 p50 可通过，但无 R1/R2 余量 |
| 整进程动画期间 CPU 平均 ≤25% 单核（R1 可放宽 ≤40% 并记录） | P1 `resources_fixed` active CPU 28.26% 单核（旧构建、966×673、60Hz）；当前 Release 未采动画 CPU；28.26% 高于 25%（R2）但在 40% R1 放宽内 | **未验证（当前）；P1 参考 28.26%** |
| R1 降级时降低 tile 数/目标帧率并记录降级状态 | 当前 CPU 路径作为默认路线（非 GPU 失败回退），E2E 使用 tiles=24、60Hz 上限，未降低；P0 未定义 R0 默认路线的对应条款 | **不适用/需产品口径确认** |

### 7.3 动画延迟、首帧与帧时序

| P0 原始要求（§4.1 / H4 / H6） | 实测/证据 | 判定 |
| :--- | :--- | :--- |
| Hook 阻塞应用 UI 线程 `T_hold`：目标 ≤20ms，硬上限 50ms | P2-A（n=20，966×673）：minimize 生效 p50 28.15 / p95 46.29 / p99 48.03 / max 48.03ms；**≤50ms 硬上限通过**；**≤20ms 目标未达**；真正的 Hook 同步分段（`begin_animation`+包装/PrintWindow/共享写/PostMessage）**待测/未验证**；restore 生效 p50 1.06 / p95 3.88 / max 6.28ms | **CONDITIONAL PASS**（硬上限通过，目标未达，分段未测） |
| Hook 阻塞 Explorer UI 线程 `T_hold`：≤5ms（硬上限 10ms） | P2-A/P2-B 未测量任务栏点击触发时 Explorer 线程耗时；只验证了点击→窗口 `IsIconic` 状态与定位正确 | **未验证** |
| 最小化快照获取（Hook 线程内 `PrintWindow`）：典型 ≤15ms，上限 ≤50ms；>100ms 回退原生 | P2-A 明确未插桩 Hook 分段；P1 E3 独立实验 `PrintWindow` p50 13.07 / p99 24.11ms（非当前二进制）；P2-A 整体 minimize 生效 p95 46.29ms 上限内 | **未验证**（分段）；整体未超 50ms 硬上限 |
| 首帧呈现 `T_first_present`（Hook 动作→幽灵首帧被 DWM 呈现）：G1 目标 ≤33ms（≤50ms；>100ms 回退） | **无单一端到端测量**。组件（最终/配对）：minimize daemon first_frame_ms p50 ~6.5–6.9ms / p95 11.6–12.1ms（但此前有 Hook 同步捕获+队列），first_total 28.4–28.7ms；restore capture 25.3–28.0ms + first_frame 21.4–21.6ms ≈ 46.9–50.6ms（avg），p95 51.4–63.6ms；视觉空档未 120fps 逐帧验证（P2-A 残余风险） | **未验证（端到端）**；恢复组件均值已贴近/超过 33ms，部分 p95 >50ms |
| 恢复快照（daemon，cloaked 窗口）：≤30ms（缓存命中 ≤5ms）；≤80ms/150ms 回退 | `capture_ms`（各运行 avg / p95）：CPU-1 21.51/28.31ms；CPU-2 27.48/40.98ms；CPU-3 31.70/40.41ms；paired final 27.98/34.75ms。平均 21.5–31.7ms（贴近/部分超过 30ms 目标），p95 28.3–41.0ms（超 30ms），均 <80/150ms 硬限；默认不缓存快照（按 P0 默认零缓存策略） | **CONDITIONAL PASS**（硬限通过；30ms 目标平均接近/部分超、p95 超） |
| 动画总时长默认 350ms（可配 150–800ms） | 所有 E2E `duration-ms=350`，`total_ms` 357–373ms（含末帧，约 +7–23ms）；无配置变更 | **PASS**（默认 350ms 生效） |
| 60Hz：FPS ≥55；帧间隔 p95 ≤20.8ms；最大 ≤2×刷新（33.3ms）；丢帧率 ≤1%；连续丢帧 >3 可提前结束 | 帧间隔 p50 16.38–17.67ms（≈57–61fps）通过 ≥55fps；稳态 p95 均值 17.69–20.54ms（多数运行及配对 ≤20.8ms，但 CPU-2/3 少数动画 >20.8ms、CPU-3 高负载 restore 一批动画 p95=20.25ms 均值、单动画 p95 最高 28.57ms）；**单动画稳态最大间隔**：CPU-1 optimized 全部 ≤20.46ms；CPU-2 opt 最高 24.73ms；CPU-3 高负载最高 **49.49ms（>33.3ms）**、steady_frame_max 49.39ms；legacy `dropped` restore 约 1.0–1.15 次/动画（max 4），含首帧 DwmFlush 间隔，非 P0 稳态丢帧率；**P0 定义稳态丢帧率 ≤1% 未单独统计** | p95 帧间隔/FPS：**CONDITIONAL PASS**；**最大间隔与丢帧率：FAIL/未验证**（CPU-3 显著超 33.3ms；稳态丢帧率未按 P0 计算；常规运行 legacy dropped ~1/restore） |

### 7.4 首帧与稳态帧（汇总支持数据，来自 §4.3/§5）

- 首帧（CPU-1 optimized / CPU-2 optimized / paired final 常规批次，不含 CPU-3 高负载批次）：minimize `first_raster` 9.36–14.79ms、`first_submit` 2.07–2.59ms、`first_dwmflush` 6.75–9.00ms、`first_total` 21.52–28.37ms、`first_frame_ms` 6.93–6.94ms；restore `first_raster` 0.88–1.01ms、`first_submit` 2.08–2.44ms、`first_dwmflush` 6.75–7.83ms、`first_total` 11.51–12.65ms、`first_frame_ms` 21.42–23.48ms（另加 capture 21.5–31.7ms）。CPU-3 高负载批次更高（min first_dwmflush 11.03ms / first_total 31.96ms，restore first_dwmflush 9.00ms / first_total 15.97ms），已单列于表 4.3.1。
- 稳态帧：CPU-1 optimized `steady_raster` p50 4.528/6.550ms（min/rest）、p95 9.164/9.464ms；`steady_frame` p50 5.365/7.335ms、p95 10.046/10.366ms；paired final（更大画布）`steady_frame` p50 6.336/9.018ms、p95 14.496/15.293ms。
- 首帧/稳态帧的观测口径与拆分 PASS（C1-A 实现已审核），但**相对 P0 R1/R2 渲染性能目标不达标**（见 7.2），且部分首帧端到端项未验证（见 7.3）。

### 7.5 资源释放与长跑

| P0 原始要求（§4.1/§5/§6） | 实测/证据 | 判定 |
| :--- | :--- | :--- |
| 动画结束 ≤1s 释放 ghost/DIB/纹理/事件/映射；释放失败记 Critical | E2E `worker_residual_ms`（含收尾/交接/target/事件）avg 9.3–15.5ms；`render_genie` 收尾顺序：uncloak ack≤150ms → DestroyWindow → transitions → GDI 释放 → stat → done；rollback/crash/取消测试无残留 cloak/ghost；收尾耗时未单独打点（无独立 `teardown_ms`） | **CONDITIONAL PASS**（残差远 <1s；无状态泄漏；缺独立 teardown 计时） |
| 10s 内 Private Bytes/WS 回到动画前基线 +2MB 内 | Private Bytes：当前 Release idle=post 2.49–2.74MB（相对热空闲变化 0.00MB；相对 P1 冷空闲 1.25MB 高 1.24–1.49MB <2MB）；总 WS：idle 16.94–17.06 → post 17.01–17.12MB（相对热空闲 +0.05–0.07MB；相对 P1 冷空闲 7.33MB 仍高 **+8.8–9.7MB >2MB**，由 UIA 运行时 +9.4MiB WS 解释）；句柄 idle 184 vs 冷 94（+90）；Private WS 未测；内存探针 post 阶段仅采样约 0.5s，未做完整 10s 曲线 | **CONDITIONAL PASS（含 FAIL 子项）**：Private Bytes 达标；总 WS 相对冷基线/UIA 常驻项超 +2MB；Private WS 未验证 |
| 10,000 次动画：Private Bytes 增长 <5MB、WS <5MB、句柄回到基线 ±10、GDI/USER ±10、无线程增长、无幽灵残留 | 仅有 2–6 周期探针（Private Bytes 每周期平坦；句柄 idle 184/active 189 稳定；B1 5 次 CPU spike private 5.463→5.485MB、句柄 99→101）；**未做 10,000 次动画 soak** | **未验证** |
| Idle 8h：Private Bytes 增长 <1MB/h 且总 <3MB；PWS 均值 ≤15MB；句柄/GDI/USER/线程无单调上升；CPU <0.1%/核 | 无 8h 数据 | **未验证** |
| Explorer 20 次重启、1000 周期、混合压力（4K/多屏/视频/DPI/睡眠唤醒） | 本轮未重跑；P1 有有限 Explorer 重启/压力数据，非当前二进制 20 次/1000 周期 | **未验证** |

### 7.6 异常恢复

| 场景 | 实测/证据 | 判定 |
| :--- | :--- | :--- |
| Restore 失败回滚（`target_unresolved`） | P2-B 92.59ms；CPU-2 73.24ms；CPU-3 136.57ms（均 <1000ms，未触发 5s watchdog）；`render_errors=0`、`uncloak_timeout=0`；窗口最终 `visible=true, !iconic, cloak=0`；UIA 解析后后续动画正常 | **PASS（已测场景）** |
| Daemon 崩溃/超时看门狗（minimize / restore 动画中强杀 daemon） | CPU-2：minimize recovered 0.136s、restore 0.187s；CPU-3：0.133s / 0.185s；`ok=true`，窗口/应用存活，restore 后 `cloak=0`，可继续 minimize/restore | **PASS（已测场景）** |
| 取消/打断（动画重叠、延迟 900ms 后 minimize→restore→minimize） | CPU-3 `cancel/results.json`：`ok=true`，3 条 ANIM，最终 `iconic=false, visible=true, cloak=0, app_alive=true`，`render_errors=0`、`uncloak_timeout=0` | **PASS（已测场景）** |
| 慢 worker/队列积压（2600ms 动画占用单 worker） | P2-A `delayed_multi`：B 窗口事件在 2s 超时后安全丢弃（`open_snapshot` os error 2），窗口保持 iconic/visible/cloak=0，句柄稳定，后续 restore/minimize/restore 成功；无崩溃/卡死 | **CONDITIONAL PASS**（安全丢弃，但 >2s 排队会丢动画） |
| Explorer 20 次重启、1000 周期、100% 窗口恢复（P0 H2/H7） | 未做完整 20 次重启/1000 周期/混合压力；P2-A/B/CPU-2/3 的失败回滚、取消、崩溃、双窗口测试均通过 | **未验证（完整 H2/H7 规模）** |

### 7.7 多窗口隔离

| P0 要求（§6.1 Mixed stress / H5 等） | 实测/证据 | 判定 |
| :--- | :--- | :--- |
| 多窗口同时最小化/恢复；快照/目标不串用；单 worker 安全 | CPU-2/CPU-3 `multiwindow_test.py`：两个独立 exe/标题/尺寸（A 886×593，B 606×453；target_x 分别 693/737 或 517/561），3 轮背靠背并发 minimize/restore；`rounds=3`、`all_rounds_state_ok=true`、`pair_ok=true`、`dims_disjoint=true`；每个 ANIM 的 hwnd/pid/win 尺寸一一对应；`render_errors=0`；结合 daemon 单 worker 串行，无快照串用 | **CONDITIONAL PASS**（2 窗口×3 轮并发隔离通过；未覆盖 >2 窗口/多显示器/混合 DPI/最大化的 PoC 场景，>2s 队列超时会丢后续动画） |

### 7.8 P0 总体核算小结

- **PASS**：无 WebView2（代码/依赖）；动画默认时长 350ms 生效；restore 失败回滚 / daemon 崩溃 / 取消场景恢复；2 窗口并发隔离（有限规模）。
- **CONDITIONAL PASS**：空闲 Private Bytes（短时值达标，缺 10min 60s 采样）；动画小窗口内存峰值；minimize Hook 生效 ≤50ms 硬上限；restore 捕获硬限；60Hz p95 帧间隔常规值；T_release ≤1s（残差）；多窗口隔离覆盖范围；Private WS 参考值等。
- **FAIL**：**空闲句柄 184 > 120**（UIA 运行时常驻，P1 遗留）；**CPU R0 稳态单帧 p95 9.2–15.3ms > P0 R1 8ms / R2 4ms**；高负载运行出现**最大稳态间隔 49.49ms > 33.3ms（2×刷新）**与 legacy dropped ~1/restore（稳态丢帧率 ≤1% 未证）；总 WS 相对冷空闲基线/UIA 常驻项超 +2MB。
- **未验证**：空闲 10min/60s CPU/GPU/Private WS/线程；动画期间 GPU 采样/整进程 CPU；Hook 分段 T_hold（应用与 Explorer）；最小化快照 PrintWindow 分段；端到端 `T_first_present` 与 120fps 视觉空档；P0 稳态丢帧率；10,000 次动画 / 8h idle / 10min 稳态；1080p/1440p/4K/多屏/高 DPI；Explorer 20 次重启/1000 周期/混合压力；空闲 I/O/定时器正式观测。

> **结论：不能以现有子集测试声称全部 P0 合规。** 现有证据支持 CPU 渲染路线在有限窗口/常规桌面条件下可用、无回归、优化方向正确；但上述 FAIL 与未验证项必须在验收表中如实保留。

---

## 八、已否决方案及否决原因

| 方案 | 结论 | 否决原因（基于已有证据，非猜测） |
| :--- | :--- | :--- |
| **GPU C2：D3D11 + DirectComposition（正式集成）** | **NO-GO** | B1 fair 复测：DComp 稳态 p50 0.56–0.62ms / p95 0.74–0.78ms 显著优于 CPU（7.483/15.740ms），但 fresh `D3D11CreateDevice` 216–230ms、首帧墙钟 244–259ms（CPU ~29ms）；persistent keepalive 持有 GPU local 22.09MB + nonlocal 2.4–2.9MB、PWS 20.5–20.8MB、句柄 356–358。B2：定位 MeshPipeline 延迟释放（`context.Flush()` 后 GPU local 斜率 4.194→0.000MB/周期、Private +4.324→+0.106）和无 Present 的 DComp 树 +2 句柄/周期（device drop 释放）；但 device 销毁 + 30s 空闲后仍残留句柄 212–220 >120、线程 7 >6、Private Bytes +6.4~8.2MB、PWS +2.2~4.6MB vs D3D 前基线（>+2MB T_release），未定位 ~10s 回落机制；均无法通过 P0。按退出条件正式终止，不再开展 GPU 生命周期实验，保留 Spike 作为归档证据。 |
| D3D11 GPU 光栅 + ULW 读回（路径 A） | 否决 | 每帧新增 GPU→CPU staging 读回 + 拷 DIB + ULW 三重整帧流量，4.4–5.2MB/帧 × 15–21 帧；性能倒退风险，且 ULW 提交仍存在；未被实测证明优于当前 CPU。 |
| D2D（DCRenderTarget + ULW 为 R1；D2D + DComp 为 R2） | 否决/不采用 | 当前渲染是三角形网格 + 最近邻采样，无 D2D 图元需求；D2D 默认抗锯齿/采样语义与当前逐字节一致不符；DCRenderTarget 写 DIB 的硬件加速与 GPU→CPU 互操作未实测且 ULW 仍在；D2D+DComp 仍承担 DComp 生命周期问题。B1/B2 已用纯 D3D11 证明无 D2D 亦可绘制；不再增加该层。 |
| 跨进程共享 GPU 纹理（Hook 侧 D3D11 捕获） | 否决 | 需改 Hook、共享内存协议/`SnapshotHeader`（已冻结禁止），每注入进程创建 GPU 设备与句柄/fence 生命周期复杂；且它消除的是每次动画 1 次 ~2.6MB 复制（<1ms），不能解决每帧 CPU 光栅（主成本）；P0 也反对每进程常驻图形设备。 |
| 光栅 fused-coefficient 近似（`a*px+b*py+c`） | 否决 | B2 微基准：3,215 字节边缘像素差异且 avg 7.038ms 比精确优化 6.680ms 更慢；破坏正式渲染逐字节一致契约，无收益。 |
| Minimize 零拷贝（跨动画持有 `MapViewOfFile` 映射 guard / 重构 `FrameSource` 像素缓冲） | **NO-GO** | CPU-3 证明 Minimize 无冗余二次复制：`to_vec()` 是跨进程共享内存→daemon Rust `Vec` 的唯一必要复制（2,600,472B、avg 0.8631ms）。零拷贝需新增 `unsafe` 映射生命周期、改 `FrameSource.pixels`/渲染 API/测试、改变 `mapped_event`（“已映射并复制”）语义、延长大快照生命周期；均违反阶段边界，且收益仅 ~0.86ms。 |
| 再次修改 Restore 所有权 / 去掉 `capture_window` DIB→`out` 拷贝 | 否决/禁止 | CPU-2 已消除 `from_snapshot` 唯一冗余 clone（交接 0.0003ms）；DIB 必须在 `capture_window` 返回前释放，持有 GDI DIB 跨动画违反资源生命周期与 P0 零 DIB 缓存取向；capture 重设计不在本阶段范围。 |
| `warp_grid` 缓冲复用（`warp_grid_into`） | 否决（P3 不做） | B2 微基准 0.023→0.020ms/frame（仅 0.003ms，约 0.04% 帧），需改 geometry API/复制顶点循环；收益可忽略，属“无证据支持的微优化”。 |
| teardown 中 `percentile` 的小 Vec clone / `src_geom` 重复构造清理 | 否决（P3 不做） | 每次动画仅一次、~20 个元素/微秒级，不构成性能瓶颈；不制造新优化任务。 |
| GDI DIB 缓存 | 否决 | 节省约 0.12ms/动画 setup，但增加 ~4.4–5.2MB 常驻内存（1136×965×4 4.38MB），违反 P0 默认零快照/DIB 缓存预算；不采用。 |
| Ghost 窗口复用 | 否决（本阶段） | 可省 ~4ms setup，但改变每次动画 DestroyWindow/CreateWindowExW、cloak/owner/层级生命周期语义，需单独设计与验证；不得与已验收的 CPU 改动混入。 |
| 解除 60Hz 封顶 / 144Hz 节拍 | 否决（禁止） | 属行为变更（P0 也未要求强制）；当前 CPU R0 稳态 frame p95 9.2–15.3ms，解除后 CPU 成本约 ×2.4，不可行；且 60Hz 上限、动画曲线、状态机明确禁止修改。 |
| 继续 CPU 光栅结构外微优化/重写 | 不开展 | CPU-1 已取得 formal 稳态 raster -5.4%/-8.0%（p50）与受控 avg -5.4%，剩余 p95 受系统/调度波动与 canvas 大小影响；进一步结构性重写需重新证明逐字节一致与收益，超出本阶段验收范围，禁止为继续开发制造任务。 |
| P1 ADR 方案 A（每次 UIA 查询按需创建/释放 COM 对象） | 否决（沿用 ADR） | `P1_E4_1_UIA_LIFECYCLE_ARCHITECTURE_ADR.md` 实测 A1 查询后释放仍为 187 句柄（+92）、WS +9.55MiB，无资源收益且超时隔离更差；句柄预算问题是 UIA 运行时固有驻留，需产品级决策（预算调整/独立进程/按需启用），不是 UIA A/B 方案可解。 |

---

## 九、最终结论、路线决策与冻结建议

### 9.1 最终结论：**P2-C-CPU-FINAL = CONDITIONAL PASS**

- **工程正确性通过**：CPU-1 逐字节一致、CPU-2 所有权移动安全、CPU-3 NO-GO 无源码改动；单元测试（lumendockd 16 passed / 0 failed / 2 ignored；workspace 全通过）与真实 E2E（所有状态/无 render 错误/无 uncloak 超时）均通过；回滚/崩溃/取消/多窗口隔离测试通过；全部既有 P2-A/B/C1/B2 改动与历史证据完整保留。
- **性能进展真实但有限**：CPU-1 稳态光栅 p50 -5.4%/-8.0%（p95 -10.8%/-7.5%）、整帧 p95 -10.9%/-6.5%；整路线最小配对（更大画布）稳态 raster min -9.2%/-10.1%（p50/p95）、rest -4.4%/-1.2%；CPU-2 确定性省 0.5482ms/2.60MB/1 次分配（E2E 被捕获/首帧/周期淹没）；未找到进一步安全、显著的 CPU 渲染优化；剩余端到端延迟由捕获（21.5–31.7ms）、Hook 同步 `PrintWindow`（minimize 生效 28–46ms）、首帧 `DwmFlush` 7–9ms 与 350ms 动画时长主导。
- **不能判为完全 PASS / 全量 P0 合规**：明确存在 P0 缺口与未验证项（见 §7 / §9.3）。

### 9.2 最终路线决策：**B（少数明确 P0 缺口，需有限定向修复/补齐验证）**

- **不选 A**（当前 CPU 路线满足验收要求、可冻结）：因为 P0 明确 FAIL（空闲句柄 184>120；CPU R0 单帧 p95 >8ms/4ms；高负载最大间隔 49.49ms >33.3ms；总 WS 相对冷基线 +~9.7MB）且大量 P0 测量未验证。
- **不选 C**（根因性能瓶颈需要重开渲染架构）：GPU C2 已有公平复测与根因定位并正式 NO-GO（P0 资源无法满足），CPU 路线无回归且稳态光栅优化已落地；没有新的架构级证据要求重开 GPU/跨进程共享纹理。当前主要剩余成本在捕获/Hook/动画时长等渲染器之外，不能靠再换渲染架构解决。
- **选 B**：保留 CPU 路线作为唯一正式渲染路线；仅做**有限、边界清晰的 P0 缺口处置与测量补齐**（非新渲染优化）：
  1. **P0 空闲资源决策/修复**：处理 UIA 运行时 +92 句柄 / +9.4MiB WS 导致的空闲句柄 184>120、WS +~9.7MB；按 P1 ADR 的条件 1 做产品级决策（预算修订 / UIA 独立进程 / 按需启用策略），并实测 10 分钟空闲 60s 的 Private WS/Private Bytes/CPU/GPU/线程/句柄。
  2. **补齐 P0 验收测量**：1080p（及 1440p/4K 至少 1080p）标准窗口、10,000 次动画/8h idle、Explorer 20 次重启、1000 周期、120fps 首帧视觉空档、Hook 分段 `T_hold`（应用/Explorer/PrintWindow）、端到端 `T_first_present`、P0 定义稳态丢帧率、多显示器/混合 DPI/4K 窗口。
  3. **P0 动画帧目标口径确认**：确认 CPU R0 路线是否接受为正式降级基线（P0 写作 R1 ≤8ms / R2 ≤4ms；当前 R0 为 9.2–15.3ms），或是否按 P0 R1 降级条款降低 tile 数/目标帧率并记录降级状态——需产品/审核方决定，不由本阶段擅自更改 60Hz/算法/tile 默认值。
  4. **P2-B 残余风险决策**：处理或接受 F-1（stem 子串误命中风险）、F-2（异步查询覆盖新缓存竞态）以及冷缓存首次非任务栏触发跳过动画的产品行为；P2-A 20ms 目标/Hook 分段与首帧视觉空档另行列明残余风险。
- **明确禁止**：不开展新 GPU 生命周期实验、不重试 Minimize 零拷贝、不做 Restore 进一步所有权改动、不做无证据微优化、不改变 60Hz 上限/动画曲线/窗口状态机/协议/Hook 握手。

### 9.3 是否建议正式冻结 P2-C：**暂缓（不建议无条件正式冻结）**

- 建议将当前工作区保持为 **P2-C-CPU-FINAL CONDITIONAL PASS（未冻结）**，等待人工审核对 §9.2 四项缺口做出决策/安排有限修复与补齐测量。
- 仅当上述明确 P0 FAIL（至少空闲句柄/WS 预算、动画帧时序最坏情况/丢帧口径、R0 是否接受为正式基线）得到解决或经审核方正式豁免，且 P0 缺失测量补齐后，才建议给予 **P2-C 正式冻结**。
- 本阶段不进入任何新优化开发；不提交、不推送；完成后停止等待人工审核。

---

## 十、证据清单与复现

### 10.1 既有证据（本阶段只读引用）

- P2-A：`target/p2_evidence/`（`hold/hold_results.json`、`e2e/`、`crash/`、`delayed_multi/`、`extra/`）；报告 `docs/P2_A_MINIMIZE_LATENCY_REPORT.md`。
- P2-B：`target/p2b_evidence/`（`p2b_results.json`、`uia_test_notepad.txt`、`uia_test_explorer.txt`、`first_anim/`、`fastpath/`、`e2e/`、`e2e_syscommand/`）；报告 `docs/P2_B_TASKBAR_TARGETING_REPORT.md`。
- P1 资源/UIA ADR：`target/p1_evidence/resources_fixed/resources.json`、`target/p1_evidence/stress/summary.json`；`docs/P1_E4_1_UIA_LIFECYCLE_ARCHITECTURE_ADR.md`（§3.2/§7 句柄预算）。
- C1/B1/B2：`target/p2c1_evidence/spike/spike_results.json`、`target/p2c1_evidence/b1/b1_results.json`、`target/p2c1_evidence/b2/b2_results.json`、`cpu_micro.json`；报告 `docs/P2_C_GPU_RENDER_DIAGNOSIS.md`、`docs/P2_C_GPU_FEASIBILITY_REVIEW.md`、`docs/P2_C1_RENDER_BASELINE_AND_DCOMP_SPIKE.md`、`docs/P2_C1_FREEZE_REVIEW.md`、`docs/P2_C1_B1_FAIR_BENCHMARK_AND_RESOURCE_REVIEW.md`、`docs/P2_C1_B2_RESOURCE_ROOT_CAUSE_AND_ROUTE_DECISION.md`。
- CPU-1：`target/p2c_cpu1_evidence/`（`render.rs.baseline`、`lumendockd_baseline.exe`、`lumendockd_optimized.exe`、`baseline_e2e_{1..3}/`、`optimized_e2e_{1..4}/`、`comparison.json`、`formal_bench_raw2.txt`、`daemon_tests_final.txt`、`workspace_tests.txt`）；报告 `docs/P2_C_CPU_1_RASTER_OPTIMIZATION_REPORT.md`。
- CPU-2：`target/p2c_cpu2_evidence/`（`render.rs.baseline`、`daemon.rs.baseline`、`lumendockd_baseline.exe`、`lumendockd_optimized.exe`、`handoff_bench_raw.txt`、`baseline_e2e_fair_{1..3}/`、`optimized_e2e_{1..3}/`、`e2e_comparison.json`、`baseline_mem2_{1..3}/`、`optimized_mem2_{1..3}/`、`rollback/`、`crash/`、`multiwindow/`）；报告 `docs/P2_C_CPU_2_SNAPSHOT_OWNERSHIP_REPORT.md`。
- CPU-3：`target/p2c_cpu3_evidence/`（哈希一致基线拷贝、`tovec_bench.txt`、`e2e_{1,2}/`、`mem_{1,2}/`、`rollback/`、`cancel/`、`crash/`、`multiwindow/`）；报告 `docs/P2_C_CPU_3_MINIMIZE_SNAPSHOT_OWNERSHIP_REPORT.md`。

### 10.2 本阶段新增证据（`target/p2c_cpu_final_evidence/`）

- `shadow_baseline/target/release/lumendockd.exe` = `target/p2c_cpu1_evidence/lumendockd_baseline.exe`（`6415397F6902FB9E...`）；`shadow_final/target/release/lumendockd.exe` = 当前 `target/release/lumendockd.exe`（`AC30E63757A0E2C5...`）；两者使用同一 `lumen_hook.dll`（`AB9DAAD2C...`）与 `lumen-test-app.exe`（`3B6AECE8...`）副本，未覆盖 `target/release/`。
- 最小配对 E2E：`baseline_pair_1/`、`final_pair_1/`、`baseline_pair_2/`、`final_pair_2/`（各含 `e2_metrics.csv`、`e2_results.json`、`daemon.log`、`testapp.log`）。
- 汇总/分析脚本与结果：`analyze_final.py`、`analyze_memory.py`、`analyze_extra.py`、`compute_deltas.py`、`unified_summary.json`、`extra_summary.json`。

### 10.3 本阶段执行的命令与结果

| 步骤 | 命令 | 退出码 | 结果 |
| :--- | :--- | ---: | :--- |
| 基线/最终哈希与进程核对 | `Get-FileHash` / `git status` / `Get-Process` | 0 | 二进制哈希匹配；工作区仅既有改动；无残留进程 |
| 配对 E2E ×4（B/F/B/F） | `python -X utf8 scripts/e2e_test.py --root target/p2c_cpu_final_evidence/shadow_{baseline,final} --out target/p2c_cpu_final_evidence/{baseline_pair_1,final_pair_1,baseline_pair_2,final_pair_2} --cycles 10 --dwell 0.8 --tiles 24 --duration-ms 350` | 0 ×4 | 4/4 `SUMMARY` 全 true；每轮 `METRICS_LINES 21`；0 render/uncloak 错误；`target_x=646`、`canvas 1407×936` 全部一致 |
| 统一汇总与派生 | `python -X utf8 target/p2c_cpu_final_evidence/{analyze_final,analyze_memory,analyze_extra,compute_deltas}.py` | 0 | 生成 `unified_summary.json`、`extra_summary.json` 与本报告表格数据 |
| 最终范围核对 | `git status --short`、`git diff --numstat` | 0 | 仅新增本报告；4 个源码文件未在本阶段修改；未 commit/push |

> 本阶段结束：停止开发与测试，等待人工审核。不提交、不推送、不清理历史证据。
