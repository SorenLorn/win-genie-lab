# P2-C-CPU-1：正式 CPU 光栅路径优化报告

> 阶段：P2-C-CPU-1（正式 CPU 光栅路径优化）　|　日期：2026-12-25　|　状态：**未提交、未推送、等待人工审核**
>
> 基线：`main`，HEAD `7b3fda9`。严格保留 P2-A、P2-B、C1-A、C1-B.1、B2 全部既有未提交改动、报告与 GPU Spike 历史证据。本阶段**仅修改正式源码 `crates/daemon/src/render.rs`** 并新增本报告；未修改 Hook、协议、`SnapshotHeader`、cloak 握手、UIA、窗口生命周期、daemon `rollback_event`，未做任何 GPU/DComp 实验或实现，未 commit/push/reset/checkout/stash/clean。

---

## 结论速览

| 项目 | 结论 |
| :--- | :--- |
| **阶段范围** | 依据 `docs/P2_C1_B2_RESOURCE_ROOT_CAUSE_AND_ROUTE_DECISION.md`、`docs/P2_C1_B1_FAIR_BENCHMARK_AND_RESOURCE_REVIEW.md`、`docs/P0_PERFORMANCE_BUDGET.md`：GPU C2 **NO-GO / 已终止**；本阶段仅将 B2 微基准验证过的三项 CPU 光栅优化安全移植到正式 `crates/daemon/src/render.rs`。仅修改该文件（生产部分由 606 行变为 772 行；另加 458 行 `#[cfg(test)]` 测试）；相对本阶段基线 `render.rs` 为 +647 / -23 行（含测试）。未触碰 snapshot clone、GDI 生命周期、60Hz 帧率上限、动画时间曲线、warp grid 算法、视觉参数或跨进程协议。 |
| **三项优化** | ① 边方程预计算：三角形级预计算 `dx/dy`，行级预计算 `(py-ay)*dx`，保持与旧 `edge()` **完全相同的运算顺序与舍入**（未采用会产生 3,215 字节差异的 fused-coefficient 近似）；② 像素写入：在每三角形一次校验对齐/长度/步长后，热路径使用对齐 `u32` 读写，并拆分为独立快路径循环；非对齐/异常输入回退原 `copy_from_slice`；native-endian 读写保持 BGRA 字节布局；③ bbox 局部清屏：`render_frame` 仅清理 `union(上一帧 bbox, 当前 bbox)`（首帧/无前置 bbox 时全画布清理），`render_genie` 跨帧维护上一帧 bbox，退化帧跳过时保持不变。 |
| **字节一致性** | 正式 `render_frame` 与逐行复制的旧实现 oracle 对比：**0 字节差异**。覆盖整段 minimize/restore/重复播放/裁剪画布/退化跳过 63+32 帧（20,552,000 字节）、空 bbox/折叠三角形/跳变序列（1,615,872 字节）、透明/半透明像素（含 A=0 非零 RGB）、直接三角形 8 组边界用例与故意非对齐切片回退，以及受控基准预热 48 帧（69,888,000 字节）；合计 >92MB 全量比较 0 mismatch。 |
| **编译与测试** | `cargo build --release` exit 0；`cargo test -p lumendockd`：**15 passed, 0 failed, 1 ignored**（ignored 为耗时基准）；`cargo test --workspace`：全部通过（geometry 5 passed、lumendockd 15 passed +1 ignored、其余 0 tests、doc-tests 0 tests），exit 0。 |
| **真实 Windows E2E** | 同协议 `cycles=10 / dwell=0.8 / tiles=24 / duration=350ms`：基线 3 轮（60 行，有效 minimize 27 / restore 30），优化 4 轮（80 行，有效 minimize 36 / restore 40）；所有 70 个周期的 minimize/restore 状态检查全部通过（`iconic_min`、`vis_rest`、`uncloak_rest`、app/daemon alive 均 true），daemon 日志 0 条 `[render]` 错误 / 0 次 uncloak ack timeout。每轮首条 minimize 的 `target_fail:target_unresolved` 在基线与优化中同样每轮恰有 1 条，属于既有启动定位路径行为，已按 `ok==1` 排除。 |
| **正式渲染器实测收益** | 稳态 `steady_raster_ms`（各动画汇总值再跨动画平均）：minimize p50 **4.786→4.528ms (-5.4%)**、p95 **10.276→9.164ms (-10.8%)**、max **11.066→9.701ms (-12.3%)**；restore p50 **7.117→6.550ms (-8.0%)**、p95 **10.231→9.464ms (-7.5%)**、max **10.675→9.861ms (-7.6%)**。整帧 `steady_frame_total`：minimize p50/p95/max -4.9%/-10.9%/-11.6%，restore -7.4%/-6.5%/-6.8%。首帧 raster：minimize -14.0%，restore -24.6%。帧间隔与提交耗时基本不变（p50 间隔 +0.2%/+0.0%，属噪声范围）。 |
| **受控同输入正式代码基准** | 固定输入 480×360、画布 520×700、tiles=16、48 帧×5 reps=240 样本，正式 `render_frame` vs 旧实现 oracle：baseline avg 1.683 / p50 1.816 / p95 3.510 / max 5.046ms；optimized avg **1.592 (-5.4%)** / p50 **1.796 (-1.1%)** / p95 **3.398 (-3.2%)** / max **4.359 (-13.6%)**；mismatch_bytes=0。 |
| **与 B2 微基准的关系** | B2 独立微基准参考降幅为 avg -15.7% / p50 -12.4% / p95 -23.4%。正式代码实测降幅更小（avg -5.4%，E2E p50 -5.4%/-8.0%，p95 -10.8%/-7.5%）。原因：正式 `raster_tri` 在 release 下 LLVM 已能提升部分循环不变项，4 字节 `copy_from_slice` 已可降为单次 dword 搬运；bbox 清屏只能省去画布中未使用区域（实测清屏成本约 0.2–0.5ms 量级）；且为对任意帧序列保持严格正确，当前采用包含当前 bbox 的保守 union 清理。**不以微基准数字冒充正式收益**。 |
| **阶段结论** | **CONDITIONAL PASS（待人工审核）**：三项优化安全落地、字节级等价、单测/workspace/E2E 全通过，正式渲染器取得稳定正向收益（低于微基准参考上限）。建议进入人工审核；是否开启下一步 CPU 优化（snapshot clone / warp_grid 复用 / teardown 分位克隆等）由人工决定。GPU C2 仍维持 NO-GO。 |

---

## 一、工作区保护与变更范围

### 1.1 Git 与文件

- 开始与结束时：`HEAD 7b3fda9`、分支 `main`。
- 开始状态（全部保留）：`M crates/daemon/src/daemon.rs`、`M crates/daemon/src/render.rs`、`M crates/daemon/src/uia.rs`、`M crates/hook/src/lib.rs`；未跟踪既有报告与 `experiments/p2c1-dcomp-spike/` 全部保留，未删除、未清理。
- 本阶段在修改任何源码前：将修改前的 `crates/daemon/src/render.rs` 保存为 `target/p2c_cpu1_evidence/render.rs.baseline`，并先构建基线 release 二进制保存为 `target/p2c_cpu1_evidence/lumendockd_baseline.exe`；优化后二进制保存为 `target/p2c_cpu1_evidence/lumendockd_optimized.exe`。
- 本阶段实际源码改动：**仅 `crates/daemon/src/render.rs`**（+647/-23 vs 本阶段基线拷贝，其中生产代码增加 166 行、测试模块 458 行）。新增报告：`docs/P2_C_CPU_1_RASTER_OPTIMIZATION_REPORT.md`。`git status` 无其他新增/修改文件。
- 未 commit、未 push、未 reset/checkout/stash/clean；未覆盖任何既有 P2-A/P2-B/C1 改动或报告；无遗留 `lumendockd` / `lumen-test-app` / `p2c1-spike` 进程。
- 工作区保护核对：`crates/hook/**`、`crates/protocol/**`、`crates/daemon/src/daemon.rs`、`crates/daemon/src/uia.rs`、`crates/daemon/src/capture.rs` 在本阶段均未编辑。

### 1.2 修改位置

| 文件 | 位置/函数（优化后行号） | 变更 |
| :--- | :--- | :--- |
| `crates/daemon/src/render.rs` | `type BBox` (L217)、`copy_pixel_u32` (L234) | 新增 bbox 类型与带安全契约注释的对齐 u32 像素搬运 helper |
| `crates/daemon/src/render.rs` | `raster_tri` (L240) | 边方程预计算 + 行级 hoist + 对齐 u32 快速路径（独立循环）/安全回退循环；其余判定/采样/阈值不变 |
| `crates/daemon/src/render.rs` | `grid_canvas_bbox` (L366)、`union_bbox` (L400)、`clear_bbox` (L410) | 新增网格 bbox 计算（裁剪/空/非有限处理）、union 与按行清零 |
| `crates/daemon/src/render.rs` | `render_frame` (L433) | 签名增加 `prev_bbox`，返回 `(any, cur_bbox)`；使用 union bbox 清屏替代 `dst.fill(0)`（首帧/None 仍全清） |
| `crates/daemon/src/render.rs` | `render_genie` (L485 起，帧循环内) | 维护 `prev_bbox: Option<BBox>`，非退化帧调用新 `render_frame` 并更新，退化帧分支不变（跳过且不更新） |
| `crates/daemon/src/render.rs` | `#[cfg(test)] mod tests` (L773–1230) | 新增 5 个正确性单测 + 1 个 ignored 受控基准单测 |

---

## 二、优化算法与正确性依据

### 2.1 边方程预计算

旧实现每个像素对三条边分别调用：

```text
edge(ax,ay,bx,by,px,py) = (px - ax) * (by - ay) - (py - ay) * (bx - ax)
w = edge(...) * inv_area
```

新实现每个三角形预计算 `dx0=p2.0-p1.0, dy0=p2.1-p1.1`（其余两边同理），每行计算 `row0=(py-p1.1)*dx0` 等，像素内为：

```text
w0 = ((px - p1.0) * dy0 - row0) * inv_area
```

- 与旧表达式的运算数、减法/乘法顺序、舍入点完全一致；`py` 固定使 `(py-ay)*dx` 为精确的循环不变因子提升，不改变任何像素的插值/覆盖判定。
- 保留原有 `area.abs() < 1e-4` 提前返回、负绕序交换 `p1/p2` 与 `uv1/uv2`、`floor`/`ceil` bbox、`[0,cw-1]`/`[0,ch-1]` 裁剪、`-0.0001` 权重阈值、`uv` 线性插值、`floor` 采样与 clamp、原样 4 字节像素复制及 alpha 语义。
- B2 已验证会产生 3,215 字节差异且无收益的 fused-coefficient 变体未采用。

### 2.2 像素写入（u32 对齐快速路径）

- 每个三角形开始时一次性校验：`sw/sh/cw/ch > 0`、`stride >= sw*4` 且 `stride % 4 == 0`、`dst.len() >= cw*ch*4`、`src.len() >= stride*sh`（均用 `checked_mul` 防溢出）、`src/dst` 基址 4 字节对齐。
- 对齐成立时进入独立热循环：`di`/`si` 为 4 的倍数（`row=y*cw*4`、`x*4`、`stride`、`sx*4`），由 `sx/sy/x/y` 的 clamp 与长度校验保证 `di+4 <= dst.len()`、`si+4 <= src.len()`；通过 `std::ptr::read/write` 进行一次对齐原生 `u32` 读写。`src`/`dst` 来自互不重叠的 `&[u8]` / `&mut [u8]` 参数。使用相同 native endianness 读出再写回，不论字节序均逐字节保持原 4 字节（Windows x64 下即 BGRA 字节顺序不变）。
- 对齐条件不成立（例如单测刻意构造的 offset=1 非对齐切片，或异常输入）时走原 `dst[di..di+4].copy_from_slice(&src[si..si+4])` 安全回退，不会产生未对齐访问或越界。
- 热循环与回退循环拆分为两个独立路径，避免每像素分支；`raster_tri` 的 bool 返回语义（至少写入过一个像素）保持不变。

### 2.3 bbox 局部清屏与“旧像素不残留”证明

- `grid_canvas_bbox` 对网格全部顶点求 min/max，减去 `canvas_left/top` 后 `floor/ceil`，裁剪到画布像素范围；空网格、非有限坐标或与画布无交集返回 `None`。
- 覆盖性：每个三角形顶点均是网格顶点的子集；`raster_tri` 的像素遍历范围为 `floor(三角形 min x)..=ceil(三角形 max x)` 并裁剪到画布。由于画布偏移为整数且 f32 减法对同一常数单调，对所有网格点取 `floor(min)-c`/`ceil(max)-c` 所得的 bbox 必然包含所有三角形潜在写入的像素。
- 清零策略：首帧 `prev_bbox == None` 时执行全画布 `dst.fill(0)`（同时防止 DIB 初始内容不可靠）；之后每帧清理 `union_bbox(prev_bbox, cur_bbox)`（`None` 时取另一个），`render_genie` 仅在非退化且实际调用 `render_frame` 后将 `prev_bbox` 更新为返回的当前 bbox。
- 不残留证明：原实现每帧全清，因此第 k 帧输出仅取决于当前帧写入。新实现中，上一帧可能非零的像素全部落在 `prev_bbox` 内，当前帧可能写入的像素全部落在 `cur_bbox` 内；清除两者并集后，画布在绘制前等效于全零，再按完全相同的绘制顺序写像素，故与全清实现逐字节等价。并集之外的像素自上次全清/上次清除后从未被写入（因为每次绘制后非零像素只可能位于当帧 bbox 内，而下一帧会清掉当帧 bbox），保持为 0。
- 边界/特殊情形：
  - **空 bbox**（网格完全在画布外）：`cur_bbox=None`，会清除 `prev_bbox` 并跳过/不产生绘制；即使上一帧有大面积内容也不会残留。若首帧即空 bbox，先全清。
  - **折叠/零面积网格**：`cur_bbox` 可能为单点矩形，`union` 覆盖上一帧并清空，两个三角形因 `area.abs() < 1e-4` 不写入，与旧实现“全清后无绘制 = 全零”一致。
  - **退化帧**：`render_genie` 中 `degenerate` 分支保持原样（不调用 `render_frame`、不提交 ULW、`prev_bbox` 不更新）；下一个正常帧仍会清理退化帧之前的 `prev_bbox`，避免残留。
  - **恢复扩张（restore）与画布裁剪**：不依赖动画 bbox 单调性；扩张、收缩、任意跳变均用 union 覆盖，因此 restore 扩张也无需假设“新区域从未绘制”。
- 说明：为保持对任意帧序列的严格正确与保守性，union 会包含当前 bbox；在真实相邻帧高度重叠的动画中额外清零有限。B2 微基准仅测试了收缩序列的“前一帧 bbox 清理”，本实现未依赖该单调假设。

---

## 三、基线与测量方法

### 3.1 B2 独立微基准参考（仅作对照，不作为正式代码结论）

来源：`target/p2c1_evidence/b2/cpu_micro.json`，参考画布 1393×936、输入 1207×841、tiles=24、20 帧×5 reps=100 样本：

| 变体 | n | avg (ms) | p50 | p95 | max |
| :--- | ---: | ---: | ---: | ---: | ---: |
| 旧 `render_frame`（全清 + baseline 光栅） | 100 | 7.926 | 6.804 | 19.132 | 22.124 |
| bbox 清屏 + 前置 bbox 清理 + exact 光栅 + u32 拷贝 | 100 | 6.680 | 5.958 | 14.658 | 16.127 |
| 差值 | — | **-15.7%** | **-12.4%** | **-23.4%** | -27.1% |

验证：20 帧 × 5,215,392 字节 mismatch=0。全画布 fill 0.519ms → bbox fill 0.259ms。上述为微基准预期上限，本阶段以正式渲染器测量为准。

### 3.2 正式 release 基线与真实 Windows E2E

- 优化前先 `cargo build --release`（exit 0），保存基线二进制 `lumendockd_baseline.exe`，并先运行 3 轮 E2E：`python -X utf8 scripts/e2e_test.py --cycles 10 --dwell 0.8 --tiles 24 --duration-ms 350 --out target/p2c_cpu1_evidence/baseline_e2e_{1..3}`。
- 优化后重新 `cargo build --release`（exit 0），运行 4 轮同参数 E2E：`optimized_e2e_{1..4}`（旧实现中间版本的三轮保留在 `opt_v1_e2e_1..3` 仅作历史，不混入汇总）。
- 输入/画布一致性：所有有效行 `canvas_w=1122, canvas_h=965`，测试窗口为 `Lumen Test App`（最小化/恢复各 `kind=1/2`），每动画请求约 22 帧、呈现 20–21 帧（靠近折叠端 1–2 帧落入既有 degenerate 守卫）。
- 指标口径沿用 C1-A：`steady_raster_ms_*` 仅统计首帧之后、非退化且成功提交的稳态帧中 `render_frame` 耗时；`steady_submit_ms_*` 为 `UpdateLayeredWindow` 调用；`steady_frame_total_ms_*` 为整帧（含 `warp_grid` 到提交）；`steady_interval_ms_*` 为相邻已呈现稳态帧间隔；首帧独立记录 `first_raster/submit/dwmflush/total`。
- 汇总方式：每个动画行已包含该次动画的 p50/p95/max；下表“avg”为该指标在各有效动画行上的平均值，“p50/p95/max”为其跨动画分布，样本数 baseline minimize n=27 / restore n=30，optimized n=36 / n=40。首条 `target_fail:target_unresolved` 行（每次运行的第一条 minimize，尚未完成定位）在 baseline 与 optimized 中均恰好每轮 1 条，按 `ok==1` 排除，不归因于渲染器。

### 3.3 受控同输入正式代码基准

- 测试：`render::tests::bench_formal_render_frame_before_after`（`#[ignore]`；命令 `cargo test --release -p lumendockd bench_formal_render_frame_before_after -- --ignored --nocapture`）。
- 固定同一 `make_test_image(480×360)`、同一组 48 个网格（24 帧 minimize + 24 帧 restore，`smoothstep` 时间曲线与原实现一致）、同一画布 520×700、tiles=16；基线为测试内逐字复制的旧 `raster_tri_ref` + 全清 `render_frame_ref`，优化为正式 `render_frame`。两者均通过不透明函数指针调用并对标量参数 `black_box`，避免编译器将常量几何特化/inline 进基准循环，减少测试上下文偏差。
- 5 reps × 48 帧 = 240 样本；预热阶段逐帧全量比较并统计 mismatch，count=0。

---

## 四、测量结果

### 4.1 正式 E2E：最小化（kind=1，baseline n=27 → optimized n=36）

| 指标 | baseline avg (ms/值) | optimized avg | 变化 | 说明 |
| :--- | ---: | ---: | ---: | :--- |
| `steady_raster_p50` | 4.786 | 4.528 | **-5.4%** | 稳态光栅 p50 的跨动画均值 |
| `steady_raster_p95` | 10.276 | 9.164 | **-10.8%** | |
| `steady_raster_max` | 11.066 | 9.701 | **-12.3%** | |
| `steady_frame_p50` | 5.639 | 5.365 | -4.9% | 整帧（warp_grid→提交） |
| `steady_frame_p95` | 11.275 | 10.046 | -10.9% | |
| `steady_frame_max` | 12.111 | 10.709 | -11.6% | |
| `first_raster_ms` | 10.872 | 9.355 | -14.0% | 首帧仍执行全清，收益来自光栅/写入路径 |
| `first_total_ms` | 22.878 | 21.523 | -5.9% | |
| `first_submit_ms` | 2.577 | 2.071 | -19.6% | 未改动 ULW 路径，属运行噪声/环境波动，不作为收益声明 |
| `first_dwmflush_ms` | 6.937 | 7.673 | +10.6% | 未改动 DwmFlush，噪声 |
| `steady_submit_p50` | 0.817 | 0.774 | -5.3% | 未改动 ULW 路径，波动，不作为收益声明 |
| `steady_int_p50` | 16.485 | 16.514 | +0.2% | 帧间隔基本不变（60Hz 上限未改） |
| `steady_int_p95` | 17.753 | 17.689 | -0.4% | |
| `steady_int_max` | 18.351 | 18.307 | -0.2% | |
| `dropped` | 0.000 | 0.000 | — | |
| `frames_deg` | 1.926 | 1.833 | -4.8% | 折叠端守卫随帧时序微小波动，路径未改 |
| `frames_req / frames_pres` | 21.926 / 20.000 | 21.944 / 20.111 | +0.1% / +0.6% | 动画完成与提交帧数保持稳定 |

### 4.2 正式 E2E：恢复（kind=2，baseline n=30 → optimized n=40）

| 指标 | baseline avg (ms/值) | optimized avg | 变化 | 说明 |
| :--- | ---: | ---: | ---: | :--- |
| `steady_raster_p50` | 7.117 | 6.550 | **-8.0%** | 恢复后期画布大，bbox 清屏节省更明显 |
| `steady_raster_p95` | 10.231 | 9.464 | **-7.5%** | |
| `steady_raster_max` | 10.675 | 9.861 | **-7.6%** | |
| `steady_frame_p50` | 7.925 | 7.335 | -7.4% | |
| `steady_frame_p95` | 11.092 | 10.366 | -6.5% | |
| `steady_frame_max` | 11.544 | 10.760 | -6.8% | |
| `first_raster_ms` | 1.173 | 0.884 | -24.6% | 恢复首帧为折叠端小网格；仍含首帧全清 |
| `first_total_ms` | 12.338 | 11.510 | -6.7% | |
| `first_submit_ms` | 2.155 | 2.076 | -3.7% | 未改动，噪声 |
| `first_dwmflush_ms` | 7.261 | 6.753 | -7.0% | 未改动，波动 |
| `steady_submit_p50` | 0.799 | 0.791 | -1.0% | 未改动，基本持平 |
| `steady_int_p50` | 17.462 | 17.468 | +0.0% | 帧间隔不变 |
| `steady_int_p95` | 18.975 | 18.833 | -0.7% | |
| `steady_int_max` | 19.545 | 19.288 | -1.3% | |
| `dropped` | 1.000 | 0.975 | -2.5% | 既有高开销恢复段偶发 1 次超阈值，仍存在 |
| `frames_deg / req / pres` | 1.000 / 22.000 / 21.000 | 1.000 / 22.000 / 21.000 | 0.0% | 完全一致 |

### 4.3 E2E 运行间波动与诚实性说明

- 4 轮 optimized 的 minimize `steady_raster_p50` 各轮均值分别为 4.722 / 4.106 / 4.727 / 4.557ms；3 轮 baseline 为 4.677 / 4.623 / 5.059ms。单轮存在约 ±10% 环境/CPU 抖动（前两轮 baseline 更低、第三轮偏高；optimized 亦有一轮偏低）。跨全部有效动画的均值显示三项光栅指标均下降，但样本量有限（动画数 27/30 vs 36/40），且基线 3 轮与优化 4 轮采集时刻不同；因此报告不将小幅 submit/dwmflush 变化归因于本次优化，也不承诺超出实测的收益。
- 受控同输入基准（240 样本，同一时刻交替测两实现）与 E2E 方向一致：avg -5.4%、max -13.6%；说明正式收益真实但幅度有限。

### 4.4 受控同输入正式代码基准结果（240 样本）

`target/p2c_cpu1_evidence/formal_bench_raw2.txt`：

```text
BENCH_JSON {"src":"bench_480x360","canvas":"520x700","tiles":16,"frames":48,"reps":5,"samples":240,"mismatch_bytes":0,
"baseline":{"avg":1.683,"p50":1.816,"p95":3.510,"max":5.046},
"optimized":{"avg":1.592,"p50":1.796,"p95":3.398,"max":4.359}}
```

| 指标 | baseline (ms) | optimized (ms) | 变化 |
| :--- | ---: | ---: | ---: |
| avg | 1.683 | 1.592 | **-5.4%** |
| p50 | 1.816 | 1.796 | -1.1% |
| p95 | 3.510 | 3.398 | -3.2% |
| max | 5.046 | 4.359 | **-13.6%** |
| mismatch_bytes | — | — | **0**（48 帧预热全量比较，69,888,000 字节） |

（此前一版未拆分热循环的初测受编译器内联/常量特化偏差影响，曾出现 avg 略升的假象；已改用不透明函数指针 + `black_box` 并拆出独立快速循环，上表为最终代码的复核结果。）

---

## 五、字节一致性与边界验证

### 5.1 单元测试（正式代码内 `#[cfg(test)]`）

| 测试 | 覆盖内容 | 结果 |
| :--- | :--- | :--- |
| `raster_edge_precompute_matches_reference_all_cases` | 8 组直接三角形：正绕序、负绕序交换、四边部分裁剪、全窗外（左上/右下）、`area<1e-4`、亚像素小三角形、UV 越界 clamp；带 `0xA5` 哨兵全 buffer 对比；另用 offset=1 非对齐 src/dst 切片验证回退路径逐字节一致 | 通过，0 差异 |
| `render_sequences_byte_identical_to_full_clear_reference` | minimize 16 帧 + restore 16 帧 + 重复再播 32 帧（中间模拟一次退化跳过，共 63 个实际渲染帧，260×300 画布，全 buffer 312,000 字节/帧）；另做 32 帧四边裁剪画布（100×70，28,000 字节/帧）；初始 buffer 填 `0xCC` 哨兵以验证首帧全清与旧像素清除 | 通过，0 差异（20,552,000 字节比较） |
| `empty_and_degenerate_bbox_reset_handles_stale_pixels` | 正常帧→折叠零面积网格→网格完全在画布外（空 bbox）→跳变到另一 p 区域→回正常帧；首帧即空 bbox 对非零哨兵的全清；`tiles=0` 空网格 | 通过，0 差异（6×268,800 + 3,072 字节） |
| `transparent_alpha_bytes_are_preserved_exactly` | 2×2 源图含 `[0x11,0x22,0x33,0x00]`（A=0 且 RGB 非零）及半透明像素；16×16 画布 1 tile 渲染；显式断言透明像素字节原样出现且与旧实现全 buffer 一致 | 通过，0 差异 |
| `grid_bbox_and_union_edge_cases` | bbox 裁剪/偏移、网格在画布左/上外返回 None、空切片、NaN 返回 None；union 各分支；`clear_bbox` 仅清目标矩形，外部哨兵不变 | 通过 |
| `bench_formal_render_frame_before_after`（ignored） | 受控同输入 240 样本性能对比 + 48 帧全量字节校验 | 通过，mismatch=0 |

### 5.2 行为与回滚检查

- **首帧**：`prev_bbox=None` 时仍执行全画布清屏；首帧呈现、`ShowWindow`、`DwmFlush`、`first_frame_event` 与指标赋值顺序未改动。E2E 首帧指标有正向变化且所有周期首帧正常呈现。
- **稳态帧**：仅 `render_frame` 内部清屏范围与光栅内循环变化；`warp_grid`、`smoothstep`、60Hz 上限（`win::composition_refresh_hz().min(60.0)`）、pacing、`UpdateLayeredWindow` 参数、`steady_*` 统计口径未改。
- **动画完成**：E2E 全部 70 个周期完成最小化/恢复状态检查，`frames_req/pres/deg`、`steady_n` 与基线一致在正常范围内。
- **失败/回滚**：`render_genie` 的错误返回条件（`compute_canvas failed`、`CreateWindowExW ghost failed`、`failed to create GDI canvas`、`invalid source snapshot`）与 teardown 顺序（restore uncloak 请求→150ms ack 等待→`DestroyWindow`→恢复 transitions→GDI 释放→事件触发）均未改；`daemon.rs` 中 `rollback_event` 本阶段未编辑。E2E 优化 4 轮 daemon 日志 `[render]` 行 0 条、`uncloak ack timeout` 0 次、ERROR 0 条；每轮首条 `target_fail:target_unresolved` 与基线完全相同（既有 UIA/定位路径，1 次/轮），由既有失败处理路径承接，未出现窗口残留 cloak 或进程异常。

---

## 六、性能收益与剩余瓶颈

### 6.1 收益

- 正式 E2E 稳态光栅：minimize p50/p95/max -5.4% / -10.8% / -12.3%；restore -8.0% / -7.5% / -7.6%。整帧稳态同向下降约 5–11%。首帧 raster -14.0% / -24.6%（首帧仍含全画布清理）。
- 帧间隔 p50/p95 基本不变（动画仍为 60Hz pacing，约 16.5–17.5ms p50；`dropped` 恢复段仍偶发 1 次，未清零），说明本次优化改善的是渲染线程 CPU 余量，而非突破帧率/合成上限。
- 受控同输入正式代码基准 avg -5.4%、max -13.6%，0 mismatch，与 E2E 方向和量级一致。

### 6.2 剩余瓶颈（本阶段未处理，避免越界）

1. **光栅仍占稳态帧主要耗时**：E2E 稳态 p95 raster 约 9.2–9.5ms，整帧 p95 约 10.0–10.4ms；最坏帧仍接近 60Hz 帧周期，恢复段偶发丢帧未消除。
2. **CPU 路径对编译器的边际收益变小**：旧实现中 LLVM 已能提升部分边方程不变项并把 4 字节切片拷贝降为 dword 搬运，因此显式 exact 预计算 + u32 写入的净增益明显小于 B2 微基准（微基准 avg -15.7% vs 正式 avg -5.4%）。若要继续逼近微基准上限，需要更结构性的 raster 实现（超出本阶段“仅三项安全移植”范围），且必须继续保持逐字节一致。
3. **恢复路径快照克隆**：`crates/daemon/src/render.rs` 的 `FrameSource::from_snapshot` 仍 `snap.pixels.clone()`；B2 微基准 `snapshot_clone_ms` avg ~1.06ms（随窗口大小增长），属于下一候选（本阶段明确禁止混入）。
4. **每帧 `warp_grid` 新 Vec 分配 / teardown 克隆统计**：B2 `warp_grid_alloc_ms` ~0.023ms vs reuse ~0.020ms，量级较小；`render_genie` teardown 仍克隆 `render_times` / `intervals` 做向后兼容分位数，均为后续可清理项。
5. **提交与合成路径**：`UpdateLayeredWindow` p50 约 0.77–0.79ms、p95 约 1.0ms；`DwmFlush` 首帧约 7ms；60Hz 帧率上限、GDI DIB/ULW/DWM 合成方式与窗口生命周期保持原样。GPU C2 已 NO-GO 终止，不在后续 CPU 路线内重启。

---

## 七、后续阶段建议

- 本阶段可交付人工审核：三项 CPU 光栅优化已安全落地，字节级一致、测试与真实 E2E 全部通过，正式渲染器实测取得稳定正向收益（低于微基准参考值）。
- 若审核通过，建议下一独立阶段（例如 P2-C-CPU-2）仅挑选一个边界清晰的候选并单独验证：优先 **restore 路径 `FrameSource::from_snapshot` / snapshot 克隆消除**（收益量级最大、需验证所有权与 cloaking 生命周期不变），其次 `warp_grid` buffer 复用与 teardown 克隆清理；不得与本次改动混在同一阶段，不得改变 60Hz 上限、时间曲线、warp 网格算法或 Hook/协议/cloak 握手。
- 本阶段不 commit、不 push，等待人工审查与决定。

---

## 八、证据清单与复现命令

### 8.1 证据文件（均在 `target/p2c_cpu1_evidence/`）

- `render.rs.baseline`：本阶段修改前 `render.rs` 拷贝；`lumendockd_baseline.exe`、`lumendockd_optimized.exe`：基线与优化 release 二进制。
- `baseline_e2e_{1..3}/`、`optimized_e2e_{1..4}/`：E2E 原始 `e2_metrics.csv`、`e2_results.json`、`daemon.log`、`testapp.log`（旧实现 `opt_v1_e2e_{1..3}/` 仅保留历史，不参与汇总）。
- `baseline_summary.json`、`optimized_summary.json`、`comparison.json`：指标汇总与对比；`analyze.py`、`compare_report.py`：汇总脚本。
- `formal_bench_raw2.txt`：最终受控同输入基准输出（`formal_bench_raw.txt` 为拆分循环前初测，仅保留历史）。
- `daemon_tests_final.txt`、`workspace_tests.txt`：测试原始日志。

### 8.2 命令与退出码

| 步骤 | 命令 | 退出码 | 结果 |
| :--- | :--- | ---: | :--- |
| 基线 release 构建 | `cargo build --release` | 0 | 修改前基线二进制 |
| 优化后 release 构建 | `cargo build --release` | 0 | `target/release/lumendockd.exe` 更新 |
| daemon 单测 | `cargo test -p lumendockd` | 0 | 15 passed; 0 failed; 1 ignored（基准） |
| workspace 单测 | `cargo test --workspace` | 0 | 全部通过（见 `workspace_tests.txt`） |
| 受控基准（release） | `cargo test --release -p lumendockd bench_formal_render_frame_before_after -- --ignored --nocapture` | 0 | 240 样本，mismatch=0 |
| 基线 E2E ×3 | `python -X utf8 scripts/e2e_test.py --cycles 10 --dwell 0.8 --out target/p2c_cpu1_evidence/baseline_e2e_N --tiles 24 --duration-ms 350` | 0 | 全部 SUMMARY true |
| 优化 E2E ×4 | 同上，输出 `optimized_e2e_N` | 0 | 全部 SUMMARY true |
| 结果汇总 | `python -X utf8 target/p2c_cpu1_evidence/analyze.py baseline/optimized`、`compare_report.py` | 0 | 见本报告第四节 |
| 最终范围检查 | `git status --short`、`git diff --stat`、`git diff --no-index --stat target/p2c_cpu1_evidence/render.rs.baseline crates/daemon/src/render.rs` | 0（no-index 差异为 1 正常） | 本阶段仅 `render.rs` 修改 + 本报告新增 |
