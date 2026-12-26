# P2-C1-B.1：DComp 基准公平性修正与 GPU 资源生命周期审阅

> 阶段：P2-C1-B.1（C1-B.1 公平基准复测 + 多周期/分阶段 GPU 与进程资源观测 + 设备生命周期方案评估）　|　日期：2026-12-25　|　状态：**未提交、未推送、等待人工审核**
>
> 基线：`main`，HEAD `7b3fda9`。P2-A（`crates/hook/src/lib.rs`、`docs/P2_A_MINIMIZE_LATENCY_REPORT.md`）、P2-B（`crates/daemon/src/uia.rs`、`crates/daemon/src/daemon.rs` P2-B 部分、`docs/P2_B_TASKBAR_TARGETING_REPORT.md`）、C1-A（`crates/daemon/src/render.rs`、`crates/daemon/src/daemon.rs` C1-A 部分）与 C1 报告均保持原样。本阶段**仅修改/新增 `experiments/p2c1-dcomp-spike/` 内独立实验代码与 `target/p2c1_evidence/b1/` 证据**，未修改任何正式产品源码、Hook、协议、`SnapshotHeader`、cloak/uncloak 握手或正式渲染架构，未进入 C2。

---

## 结论速览

| 项目 | 结论 |
| :--- | :--- |
| **基准公平性修正** | **PASS（仅实验代码）**。`canvas_origin` 从固定 `[0,0]` 修正为实际画布原点 `[41,125]`；CPU 与 DComp 输出相同 `canvas_left/top/w/h`、`mesh_canvas_origin`、`input_hash`；`verify-mesh` 在 p=0/0.25/0.5/0.75/1.0 证明 CPU 与 GPU 处理同一区域。 |
| **公平基准复测数据** | **PASS（有边界）**。DComp 稳态帧耗时仍显著低于 CPU（frame p50 约 0.56–0.62ms vs CPU 7.48ms，p95 约 0.74–0.78ms vs 15.74ms）；但 **fresh device 首帧墙钟约 244–259ms（avg），远差于 CPU 约 29ms**；persistent device 将每动画初始化降至约 15ms、首帧墙钟约 24.6ms，但持续占用显存/进程内存。 |
| **资源释放/生命周期** | **NO-GO / 未通过**。fresh 路径 cleanup 后 DXGI `CurrentUsage` 虽为 0/0，但进程 Private Bytes 在 8 周期内仍增长（约 +12.1MB，~1.73MB/周期；persistent 路径 ~2.06MB/周期；pipeline-only 路径 ~5.03MB/周期并伴随 GPU local ~4.2MB/周期与句柄 +2/周期）；10s 空闲后 Private Bytes 回落到约 12.2–12.8MB，但仍比 D3D 前基线高约 6.3–6.8MB，总 Working Set 约 25MB、句柄约 226（基线 126）。**根因未定位，不能用 CurrentUsage 归零证明资源全部释放**。 |
| **设备生命周期方案** | fresh：首帧不可接受；persistent+TTL：性能收益明确（省去约 215–230ms 设备创建，首帧墙钟约 24.6ms），但须先解决进程内存增长、显存保活与 P0 预算冲突；**TTL 目前缺真实动画间隔分布，无法给出有数据支撑的数值**；long-lived：与 P0 空闲预算直接冲突，不推荐。 |
| **P0 预算合规** | **未达标**。所有 D3D/DComp 路径在退出渲染后 Private Bytes（PrivateUsage）约 21–27MB（10s idle 后约 12.2–12.8MB），超过 P0 `Private Bytes ≤ 20MB`；persistent/keepalive 总 Working Set 约 25–50MB，超过参考上限 40MB；保活期间 GPU local 约 22MB，违反空闲 GPU 0% 目标；句柄 214–226 / keepalive 357，普遍超过 ≤120 目标。`Private Working Set` 未直接采集（本实验 `private_mb` 为 `PROCESS_MEMORY_COUNTERS_EX.PrivateUsage`，不是任务管理器口径），但仅 Private Bytes 已足以判定不达标。 |
| **C2 放行** | **NO-GO（暂不进入 C2 正式渲染器改造）**。需先满足第七节列出的退出条件。 |

---

## 一、变更范围、保护基线与执行记录

### 1.1 文件范围

本阶段均在独立实验目录 `experiments/p2c1-dcomp-spike/`（未跟踪，不接入根 workspace）内变更：

- 修改：`src/util.rs`（`GpuMemProbe` 改为使用 D3D 设备同一适配器 `from_adapter(&IDXGIAdapter)`，输出 `adapter_luid/probe_luid`；新增 `unix_ms()`、`image_hash()` 供输入一致性校验）、`src/cpu.rs`（输出 `canvas_left/top`、`mesh_canvas_origin`、`input_hash`；`render_frame` 改为 `pub(crate)`）、`src/dcomp.rs`（`create_mesh_pipeline` 接收 `canvas_left/canvas_top` 并写入 `MeshParams.canvas_origin`；`shutdown_gpu_core` 顺序释放；新增 `create_gpu_core`/`create_gpu_core_reuse`/`shutdown_gpu_core` 实验入口、`run_verify_mesh` 回读对比）、`src/main.rs`（新增 `--variant`、`--cycles`、`--idle-ms`、`--final-idle-ms`、`verify-mesh` 与 `lifecycle` 模式）。
- 新增：`src/lifecycle.rs`、`run_b1.py`、`gpu_proc_mem_sampler.ps1`。
- 报告：`docs/P2_C1_B1_FAIR_BENCHMARK_AND_RESOURCE_REVIEW.md`（本文件）。
- 证据：`target/p2c1_evidence/b1/`（`b1_results.json`、`verify_mesh.json`、`bench_*.jsonl`、`lifecycle_*.jsonl`、`gpu_proc_mem_*.csv`、`lifecycle_*_idle10s.jsonl`）。

### 1.2 保护检查

- `git status --short`：仅既有 `M crates/daemon/src/daemon.rs`、`M crates/daemon/src/render.rs`、`M crates/daemon/src/uia.rs`、`M crates/hook/src/lib.rs`，以及既有/新增未跟踪 `docs/P2_*.md`、`experiments/p2c1-dcomp-spike/`；本轮未改产品文件。
- `git diff --stat`：`daemon.rs 269`、`render.rs 108`、`uia.rs 779`、`hook/src/lib.rs 433`，与 P2-A/P2-B/C1-A 既有范围一致。
- `Get-Process` 无 `p2c1-spike`/`lumendockd`/`lumen-test-app` 残留进程。
- 本阶段未 commit/push/reset/checkout/stash/clean。

### 1.3 执行命令与退出码

| 步骤 | 命令 | 退出码 | 结果摘要 |
| :--- | :--- | :--- | :--- |
| 构建 spike | `cargo build --release --offline --manifest-path experiments/p2c1-dcomp-spike/Cargo.toml` | **0** | 首次因 3 处 Rust 所有权/unsafe 编译错误退出 `101`；修复后通过（release 3.51s，30 warnings）。spike SHA256 `a96597da9bc68693a6a534c6ea08ce5a03177abbc703b4936ce6841656b31038`。 |
| 网格/坐标验证 | `experiments\p2c1-dcomp-spike\target\release\p2c1-spike.exe --mode verify-mesh --frames 20 --tiles 24 --src-w 1207 --src-h 841` | **0** | `ok=true`、`origin_ok=true`，详见第二节。 |
| 公平基准 + lifecycle 主运行 | `python experiments/p2c1-dcomp-spike/run_b1.py --out target/p2c1_evidence/b1` | **0** | 5 runs/mode × 4 模式 + 5 种 lifecycle；内部每个 spike 进程 `returncode=0`。首轮编排脚本存在汇总过滤 bug，修复后重跑；权威结果 `b1_results.json`（2026-12-25 20:33:58）来自重跑。 |
| 10s 空闲稳定观察 | `p2c1-spike.exe --mode lifecycle --variant full-fresh --cycles 2 --idle-ms 1000 --final-idle-ms 10000 --frames 20 --tiles 24 --src-w 1207 --src-h 841` | **0** | `FRESH_EXIT=0`，输出 `lifecycle_full-fresh_idle10s.jsonl`。 |
| 同上 persistent | `p2c1-spike.exe --mode lifecycle --variant full-persistent --cycles 2 --idle-ms 1000 --final-idle-ms 10000 --frames 20 --tiles 24 --src-w 1207 --src-h 841` | **0** | `PERSIST_EXIT=0`，输出 `lifecycle_full-persistent_idle10s.jsonl`。 |
| 脚本语法检查 | `python -m py_compile experiments/p2c1-dcomp-spike/run_b1.py` | **0** | 通过。 |

说明：按用户要求未重复运行 P2-A/P2-B/C1 完整测试矩阵；本阶段未重新编译正式 daemon。

---

## 二、基准公平性修正（坐标与输入一致性）

### 2.1 修正前/后差异

| 项目 | 修正前（C1-B，见 `docs/P2_C1_FREEZE_REVIEW.md` §3.2） | 修正后（P2-C1-B.1） |
| :--- | :--- | :--- |
| 画布 | `canvas_w=1393, canvas_h=936`，实际原点 `left=41, top=125` | 输出 `canvas_left=41, canvas_top=125, canvas_w=1393, canvas_h=936` |
| DComp `MeshParams.canvas_origin` | 固定 `[0.0, 0.0]`；VS 把屏幕坐标直接当窗口局部坐标，网格整体右下偏移 41/125px，底部约 125px 被裁掉，后段目标 `y=1020..1061` 落在 NDC 外 | `create_mesh_pipeline(..., canvas_left, canvas_top)` → `MeshParams.canvas_origin = [41.0, 125.0]`；VS `rel = i.pos - canvas_origin` 正确转换到画布局部坐标 |
| CPU 光栅坐标 | 已减去 `canvas.left/top`（`cpu.rs`） | 不变；输出 `canvas_left/top`、`mesh_canvas_origin`、`input_hash` |
| 输入/尺寸 | 基准 `src=1207×841`，tiles=24，frames=20 | 四组模式完全一致；输出 `input_hash=c598e98c25141094`，DComp 输出 `mesh_origin_ok=true` |
| 适配器绑定 | 未核对；可能用 `EnumAdapters1(0)` | `GpuMemProbe::from_adapter(&core.adapter)`；本次 `adapter_luid == probe_luid == luid_0x00000000_0x0000db44`（NVIDIA GeForce RTX 3060 Laptop GPU） |

### 2.2 `verify-mesh` 回读对比（CPU 参考 vs GPU backbuffer）

固定输入：`src=1207×841`、`tiles=24`、`canvas=1393×936` @ `(41,125)`，`input_hash=c598e98c25141094`，`mesh_canvas_origin=[41,125]`，`origin_ok=true`。GPU backbuffer 经 staging texture 回读后与 CPU 参考帧逐像素比较：

| p | `grid_screen_bbox` | coverage CPU / GPU | bbox CPU / GPU（画布像素） | mismatch px | mismatch ratio | max_abs_diff | mean_abs_diff |
| :--- | :--- | :--- | :--- | ---: | ---: | ---: | ---: |
| 0.00 | `[134,125,1341,966]` | 650791 / 650791 | `[213,84,1179,756]` / 相同 | 0 | 0 | 0 | 0 |
| 0.25 | `[134,125,1341,1011]` | 407126 / 407126 | `[219,88,1172,797]` / 相同 | 1004 | 0.00077 | 255 | 1.506 |
| 0.50 | `[213.81,380.71,1248.16,1020]` | 154509 / 154508 | `[319,320,1052,830]` / 相同 | 148 | 0.000114 | 255 | 2.7162 |
| 0.75 | `[545.23,700.36,862.62,1020]` | 21871 / 21871 | `[559,607,762,862]` / 相同 | 45 | 0.000035 | 1 | 1.0 |
| 1.00 | `[679,1020,707,1020]` | 0 / 0（退化线，bbox null） | null / null | 0 | 0 | 0 | 0 |

结论：

- 所有相位的覆盖 bbox 完全一致，说明网格落点、画布裁剪和采样区域一致；p=0 逐像素完全一致。
- p=0.25/0.50/0.75 的少量差异集中在三角形边缘/半像素光栅化规则（CPU 软件三角形规则 vs GPU 采样规则），符合预期；p=1.0 为退化帧，与基准里每 run `presented=19, degenerate=1` 一致。
- 限制：这是 CPU 参考 vs GPU 回读，不是屏幕捕获/DWM 合成后像素验证；C1-B 的 compat 探测已证明 DComp 内容可见。

### 2.3 基准坐标断言输出

`bench_cpu.jsonl`、`bench_dcomp_sync0.jsonl`、`bench_dcomp_sync1.jsonl`、`bench_dcomp_keepalive.jsonl` 中每行均包含：

- `canvas_left=41`、`canvas_top=125`、`canvas_w=1393`、`canvas_h=936`、`src_w=1207`、`src_h=841`、`tiles=24`、`frames=20`、`input_hash=c598e98c25141094`；
- DComp 行额外有 `mesh_canvas_origin=[41,125]`、`mesh_origin_ok=true`、`adapter_luid/probe_luid`（均匹配）。

---

## 三、公平 CPU / DComp 实测数据

条件：每组 5 个 run（同进程内顺序执行），每 run 20 帧（19 个呈现帧 + 1 个退化帧，steady 统计 n=18/run），60Hz 节奏，`interval_ms` 控制；同一输入 `c598e98c25141094`、同一画布 `(41,125) 1393×936`；NVIDIA GeForce RTX 3060 Laptop GPU，适配器 LUID 匹配。数据来自 `target/p2c1_evidence/b1/b1_results.json` → `bench.*.summary`（avg/min/max 为 5 个 run 的统计；稳态 p50/p95/max 是各 run 稳态帧统计后再汇总）。

### 3.1 初始化（每动画/每 run）与首帧

| 指标（avg，单位 ms） | CPU | DComp fresh sync0 | DComp fresh sync1 | DComp keepalive sync0 |
| :--- | ---: | ---: | ---: | ---: |
| `init_ms`（总初始化） | 4.339（3.587–5.428） | 249.956（220.894–315.112） | 233.854（211.898–282.414） | 14.949（12.274–18.598） |
| 其中窗口创建 | 4.215 | 4.411 | 3.306 | 3.396 |
| 其中 DIB/资源创建 | 0.124 | — | — | — |
| 其中 `D3D11CreateDevice` | — | 230.214（203.977–290.297） | 215.952（195.953–259.050） | 0（persistent device 复用；冷创建一次 279.538） |
| 其中 swapchain | — | 1.688 | 1.476 | 1.538 |
| 其中 DComp | — | 0.916 | 0.741 | 0.867 |
| 其中 shader 编译 | — | 5.353 | 5.069 | 4.957 |
| 其中 pipeline/texture 资源 | — | 7.344 | 7.297 | 4.165 |
| `first_total_ms`（首帧内部总耗时） | 24.584（22.326–26.644） | 9.129（7.892–10.748） | 10.240（7.932–11.143） | 9.604（8.088–10.701） |
| 首帧 raster / draw | 13.430 | 2.267（draw） | 1.951（draw） | 1.132（draw） |
| 首帧 submit | 2.275 | 2.267 | 1.951 | 1.132 |
| 首帧 `DwmFlush` | 6.931（4.825–8.917） | 3.694（2.519–5.553） | 4.727（2.787–5.401） | 5.047（4.291–6.353） |
| `first_frame_wall_ms`（含初始化+首帧） | **28.974**（26.737–30.398） | **259.120**（231.677–323.517） | **244.144**（222.702–293.533） | **24.589**（22.108–28.628） |

注：keepalive 的 `first_frame_wall_ms` 不含运行前一次性 cold device init（279.538ms）；因此守护进程首次动画若现建设备，预计需约 280+24.6≈304ms；fresh 的 `first_frame_wall_ms` 已包含每次设备创建。

### 3.2 稳态帧（排除首帧和退化帧；每 run n=18）

| 指标（avg of 5 runs，ms） | CPU | DComp fresh sync0 | DComp fresh sync1 | DComp keepalive sync0 |
| :--- | ---: | ---: | ---: | ---: |
| `steady_raster_ms` / `steady_draw_ms` p50 | 6.671 | 0.533 | 0.528 | 0.578 |
| p95 | 14.682 | 0.705 | 0.735 | 0.713 |
| max | 16.483 | 0.886 | 0.889 | 0.883 |
| `steady_submit_ms` p50 | 0.982 | 0.533 | 0.528 | 0.578 |
| p95 | 1.228 | 0.705 | 0.735 | 0.713 |
| max | 1.383 | 0.886 | 0.889 | 0.883 |
| `steady_frame_total_ms` p50 | **7.483**（6.309–8.582） | **0.569**（0.542–0.600） | **0.562**（0.539–0.597） | **0.615**（0.574–0.670） |
| p95 | **15.740**（14.167–18.855） | **0.743**（0.646–0.884） | **0.779**（0.721–0.855） | **0.754**（0.636–0.819） |
| max | 17.749 | 0.958 | 0.930 | 0.937 |
| `steady_interval_ms` p50 | 16.448 | 17.066 | 17.046 | 17.015 |
| p95 | 18.447 | 17.373 | 17.397 | 17.376 |

解读：

- 在相同画布/网格/输入下，DComp 稳态 frame total p50 约 0.56–0.62ms，为 CPU 7.48ms 的约 1/12–1/13；p95 约 0.74–0.78ms vs CPU 15.74ms。DComp 在 60Hz（约 16.7ms）内有充足余量；CPU 稳态 p95 已接近 16.7ms、max 达 17.75ms（单帧可能超过帧间隔导致抖动/掉帧风险）。
- sync0 与 sync1 稳态差异小于测量噪声（p50 0.569 vs 0.562ms）；`Present` 调用本身在本次计时中接近 0（`steady_present_ms` 0，`submit` 主要被 draw 包含；DWM 等待由节拍/DwmFlush 体现）。

### 3.3 CPU 占用、清理与资源（每 run 前后，同进程顺序 5 runs）

| 指标（avg of 5 runs） | CPU | DComp fresh sync0 | DComp fresh sync1 | DComp keepalive sync0 |
| :--- | ---: | ---: | ---: | ---: |
| `loop_cpu_one_core_pct`（仅帧循环，单核 %） | 44.022 | 12.540 | 10.628 | 6.760 |
| `total_cpu_one_core_pct`（含初始化/清理） | 44.692 | 49.850 | 48.584 | 10.938 |
| `cleanup_ms` | 4.571 | 31.541 | 31.812 | 4.735 |
| `private_mb` before → after（PrivateUsage/Private Bytes） | 5.463 → 5.485 | 31.205 → 39.659（首 run 5.945→30.648，末 run 43.926→48.504） | 30.575 → 38.870 | 67.815 → 73.405 |
| `ws_mb` before → after（Workingset，含共享页） | 12.788 → 17.921 | 30.248 → 34.697 | 30.155 → 34.700 | 47.778 → 49.845 |
| handles before → after | 99.2 → 101 | 202 → 223（首 run 122→223，后续 222→223） | 202 → 223 | 345.4 → 357（首 run 303→357，后续 356→357） |
| GPU local / nonlocal init（MB） | — | 11.05 / 4.61 | 11.05 / 4.61 | 23.234 / 4.844 |
| GPU peak local / nonlocal（MB） | — | 22.12 / 4.846 | 22.12 / 4.870 | 25.452 / 4.908 |
| GPU after cleanup local / nonlocal（MB） | — | **0 / 0** | **0 / 0** | **22.088 / 2.43**（最小 22.08/0.96，最大 22.09/2.88；设备保活） |
| `present_failures` | 0 | 0 | 0 | 0 |
| GDI / USER | 0 / 1 | 0 / 1 | 0 / 1 | 0 / 4 |

关键观察：

1. **初始化成本集中在 `D3D11CreateDevice`**（约 216–230ms，占 fresh 总初始化 93% 以上）；swapchain/DComp/shader/pipeline 合计约 15–20ms。
2. **fresh device 相对 CPU 的代价是首帧延迟**：首帧墙钟约 244–259ms vs CPU 约 29ms，即使稳态快 12 倍，首次最小化动画仍会出现明显卡顿；不能单独使用 fresh。
3. **keepalive（持久 device + 每动画重建 swapchain/DComp/pipeline）** 把每动画 init 降至约 15ms、首帧墙钟降至约 24.6ms（与 CPU 同量级，且不含冷启动 279.5ms），清理 4.7ms；代价是保活期间 GPU local 约 22MB、nonlocal 约 2.4MB，且进程 Private Bytes/句柄明显高于 CPU。
4. 注意同进程多 run 的 `private_mb` 呈现累计上升（fresh 首 run 5.945→30.648，后续每 run 约 +4–5MB），与 C1 冻结审核发现一致；这属于进程内资源累积问题，下一节展开。

---

## 四、多周期资源生命周期与内存归因

### 4.1 指标口径（严格区分）

| 报告字段 | 来源/口径 | 说明 |
| :--- | :--- | :--- |
| `private_mb` | `GetProcessMemoryInfo` → `PROCESS_MEMORY_COUNTERS_EX.PrivateUsage` | 进程私有提交（**Private Bytes/Commit**），不是任务管理器的 Private Working Set |
| `ws_mb` | 同上 `WorkingSetSize` | 总工作集（含共享 DLL 页），非 P0 的 Private Working Set |
| `handles` / `gdi` / `user` | `GetProcessHandleCount` / `GetGuiResources` | 句柄、GDI、USER 对象 |
| `gpu_local_mb` / `gpu_nonlocal_mb` | `IDXGIAdapter3::QueryVideoMemoryInfo(...).CurrentUsage`（绑定设备 adapter LUID） | DXGI 进程侧视频内存账户：local（专用预算段）/ nonlocal（共享系统内存段） |
| 外部采样 `Dedicated/Shared` | Windows 性能计数器 `\GPU Process Memory(*)\Dedicated Usage` / `Shared Usage`（每 PID 过滤，`gpu_proc_mem_sampler.ps1`） | 独立于 DXGI 的进程 GPU 内存交叉校验；受计数器采样延迟（实际约 1.3–1.8s/次）与偶发 invalid data 影响 |
| `gpu_peak_local/nonlocal_mb` | 生命周期循环内多次 `QueryVideoMemoryInfo` 取最大 | 仅运行中采样峰值，可能低于瞬时真实峰值 |

### 4.2 五种 lifecycle 变体定义

| 变体 | 每周期创建/销毁内容 | 周期/空闲 | 用途 |
| :--- | :--- | :--- | :--- |
| `device-only` | 只创建/销毁 D3D11 device+context（无窗口/swapchain/DComp/pipeline） | 10 周期，周期后 200ms，最终 1s | D3D 运行时加载与设备本身残留 |
| `core-only` | 每周期创建 ghost HWND + D3D11 device/context + swapchain + RTV + DComp target/visual，随后全部销毁 | 8 周期，200ms，最终 1s | 图形核心（不含 mesh pipeline/渲染） |
| `pipeline-only` | 全程保留一个 persistent device；每周期创建 ghost + swapchain/DComp/core（复用 device）+ mesh pipeline（shader/texture/buffers/RTV 绑定资源），**不渲染、不 Present**，随后销毁周期资源；结束时销毁 persistent device | 8 周期，200ms，最终 1s | 隔离“持久 device + 每动画重建资源”路径 |
| `full-fresh` | 每周期完整创建 ghost + device + swapchain + DComp + mesh pipeline，渲染 20 帧（19 呈现 + 1 退化，首帧 DwmFlush），然后全部销毁 | 8 周期，1s，最终 3s | 每次动画新建/释放（方案 A） |
| `full-persistent` | 全程保留一个 persistent device；每周期创建 ghost + swapchain/DComp（复用 device）+ mesh pipeline，渲染 20 帧后销毁周期资源；结束时销毁 persistent device | 8 周期，1s，最终 3s | 持久 device + 每动画重建（方案 B/C 的渲染路径） |
| `*_idle10s`（补充） | `full-fresh` / `full-persistent`，2 周期，周期后 1s，最终空闲 **10s** | 2 周期 | 观察设备销毁/TTL 后的空闲回落 |

### 4.3 基线、周期后与最终空闲汇总（Private Bytes / WS / handles / GPU）

| 变体 | 基线（D3D 前）priv/WS/h | persistent_init | c0 cleanup | c_last cleanup | priv 斜率 /周期 | WS 斜率 /周期 | cleanup 后 GPU local/nonlocal c0 → c_last（peak local/nonlocal） | handles c0 → c_last | after_device_drop | final_idle |
| :--- | :--- | :--- | :--- | :--- | ---: | ---: | :--- | :--- | :--- | :--- |
| `full-fresh`（8） | 5.957 / 14.469 / 122，GPU 0/0 | — | 28.895 / 29.926 / 222，GPU 0/0 | 41.020 / 39.730 / 222，GPU 0/0 | **1.732** | 1.401 | 0/0 → 0/0（22.12 / 4.85） | 222 → 222 | — | 3s：27.441 / 36.676 / 222，GPU 0/0 |
| `full-persistent`（8） | 5.938 / 14.449 / 122，GPU 0/0 | 54.734 / 39.914 / 303，GPU 6.85/0.72 | 64.617 / 49.145 / 356，GPU 22.08/0.96 | 79.008 / 50.547 / 358，GPU 22.09/2.93 | **2.056** | 0.200 | 22.08/0.96 → 22.09/2.93（26.28 / 4.93） | 356 → 358 | 39.473 / 31.375 / 222，GPU 0/0 | 3s：25.805 / 31.344 / 222，GPU 0/0 |
| `device-only`（10） | 5.945 / 14.449 / 122，GPU 0/0 | — | 20.895 / 22.934 / 214，GPU 0/0 | 23.055 / 27.137 / 214，GPU 0/0 | **0.240** | 0.467 | 0/0 → 0/0（6.85 / 0.72） | 214 → 214 | — | 1s：23.098 / 27.141 / 214，GPU 0/0 |
| `core-only`（8） | 5.949 / 14.461 / 122，GPU 0/0 | — | 22.453 / 24.086 / 221，GPU 0/0 | 24.008 / 27.625 / 221，GPU 0/0 | **0.222** | 0.506 | 0/0 → 0/0（6.85 / 0.72） | 221 → 221 | — | 1s：24.004 / 27.613 / 221，GPU 0/0 |
| `pipeline-only`（8） | 5.945 / 14.457 / 122，GPU 0/0 | 55.680 / 39.996 / 303，GPU 6.85/0.72 | 64.539 / 47.367 / 325，GPU 11.05/4.61 | 99.766 / 53.125 / 341，GPU 40.47/8.88 | **5.032** | 0.823 | 11.05/4.61 → 40.47/8.88（= 每周期值，无帧循环） | 325 → 341（+2/周期） | 64.910 / 34.371 / 221，GPU 0/0 | 1s：64.910 / 34.371 / 221，GPU 0/0 |

单位：MB；private_mb = Private Bytes/PrivateUsage，不是 Private Working Set；GPU = DXGI CurrentUsage。

逐周期 cleanup 后的 private_mb 序列（MB）：

- `full-fresh` c0–c7：`28.895, 34.676, 39.527, 41.043, 40.211, 40.871, 45.324, 41.020`；WS：`29.926, 34.395, 35.164, 36.793, 37.094, 37.750, 39.844, 39.730`；handles 恒 222；GPU local/nonlocal 恒 0/0（每周期 peak 22.12/4.85）。
- `full-persistent` c0–c7：`64.617, 69.555, 73.242, 77.969, 78.809, 74.594, 79.004, 79.008`；WS：`49.145, 49.871, 49.492, 49.988, 50.742, 50.828, 51.074, 50.547`；handles：`356, 356, 356, 358, 358, 358, 358, 358`；GPU local：`22.08, 22.09, 22.09, 22.09, 22.09, 22.09, 22.09, 22.09`；nonlocal：`0.96, 2.88, 2.88, 2.88, 2.55, 2.93, 2.93, 2.93`；GPU peak local/nonlocal：`22.12/4.85, 31.80/4.88, 31.78/4.88, 26.28/4.88, 31.78/5.05, 26.28/4.93, 26.28/4.93, 26.28/4.93`。
- `pipeline-only` c0–c7：`64.539, 73.289, 77.629, 82.164, 86.617, 90.812, 95.012, 99.766`；WS：`47.367, 51.969, 52.129, 52.402, 52.293, 52.617, 52.801, 53.125`；handles：`325, 329, 331, 333, 335, 337, 339, 341`；GPU local：`11.05, 15.25, 19.44, 23.66, 27.84, 32.03, 36.22, 40.47`；nonlocal：`4.61, 8.49, 8.63, 8.88, 8.88, 8.88, 8.88, 8.88`。
- `device-only` c0–c9：`20.895, 21.277, 22.703, 22.324, 22.820, 22.984, 22.812, 23.051, 23.219, 23.055`；handles 恒 214；GPU 0/0。
- `core-only` c0–c7：`22.453, 22.102, 22.148, 22.293, 22.934, 23.270, 23.176, 24.008`；handles 恒 221；GPU 0/0。

### 4.4 10s 空闲补充观察（每变体独立进程，2 周期，最终空闲 10s）

| 变体 | 阶段 | private_mb | ws_mb | handles | GPU local/nonlocal (MB) |
| :--- | :--- | ---: | ---: | ---: | :--- |
| `full-fresh_idle10s` | baseline | 5.957 | 14.453 | 126 | 0 / 0 |
| | cycle 0/1 cleanup | 30.078 / 34.715 | 29.844 / 34.375 | 226 / 226 | 0 / 0 |
| | **final_idle（10s）** | **12.766** | **25.348** | **226** | **0 / 0** |
| | 相对基线差值 | +6.809 | +10.895 | +100 | 0 |
| `full-persistent_idle10s` | baseline | 5.941 | 14.449 | 126 | 0 / 0 |
| | persistent_init | 54.070 | 39.992 | 307 | 6.85 / 0.72 |
| | cycle 0/1 cleanup | 63.973 / 68.895 | 49.430 / 50.051 | 360 / 360 | 22.08/0.96 → 22.09/2.88 |
| | after_device_drop | 33.434 | 30.145 | 226 | 0 / 0 |
| | **final_idle（10s）** | **12.215** | **25.195** | **226** | **0 / 0** |
| | 相对基线差值 | +6.274 | +10.746 | +100 | 0 |

观察：

- 10s 空闲后进程 Private Bytes 明显回落（34.7→12.8；33.4→12.2），说明相当一部分是已退役堆/页可回收或工作集裁剪效应，不能仅凭 8 周期斜率断言“永久泄漏”；但回落仍**高于 D3D 前基线约 6.3–6.8MB**，总 Working Set 仍约 25MB（基线约 14.5MB），句柄仍多约 100 个（226 vs 126），GPU CurrentUsage 为 0/0。P0 的 `T_release` 要求“动画后 10s 内 Private Bytes/WS 回到基线 +2MB 内”，当前数据不满足。
- 3s final_idle（8 周期）与 10s final_idle（2 周期）不能直接等价比较；周期数、空闲时长和进程历史均不同，只能共同说明存在时间/堆分配器相关的回落。

### 4.5 外部 GPU Process Memory 采样交叉校验

`gpu_proc_mem_*.csv`（`\GPU Process Memory(*)\Dedicated Usage` 与 `Shared Usage`，250ms sleep 但 `Get-Counter` 每次调用耗时使实际采样间隔约 1.3–1.8s，且偶发 `The data in one of the performance counter samples is not valid`）：

| 变体 | 有效采样数（dedicated/shared） | dedicated 序列（MB） | shared 序列（MB） | 与 DXGI 对照 |
| :--- | :--- | :--- | :--- | :--- |
| `full-fresh` | 11 / 11 | `1.176, 0, 0, 0, 0, 23.355, 0, 0, 0, 0, 0`（max 23.355） | `0.285, 0, 0, 0, 0, 4.848, 0, 0, 0, 0, 0`（max 4.848） | 峰值与 DXGI peak 22.12/4.85 一致；采样稀疏只抓到一次峰值，末值 0/0 |
| `full-persistent` | 10 / 10 | `23.316, 23.324, 23.320, 23.328, 23.332, 27.520, 27.520, 12.309, 0, 0`（max 27.52） | `2.883, 2.883, 2.883, 3.055, 4.805, 4.930, 4.930, 2.430, 0, 0`（max 4.93） | 与 DXGI 保活 22–26MB/2.9–4.9MB 一致；设备 drop 后回 0/0 |
| `pipeline-only` | 1 / 1 | `41.742` | `8.879` | 与 DXGI c0–c7 11.05→40.47 / 4.61→8.88 一致 |
| `device-only` | 3 / 3 | `0, 0, 0` | `0, 0, 0` | 与 DXGI 0/0 一致 |
| `core-only` | 3 / 3 | `1.176, 0, 0` | `0.285, 0, 0` | 首采样接近设备初始化瞬时值，后续 0 |

限制：外部采样只提供峰值/阶段点，不足以追踪每周期异步释放；`pipeline-only` 仅 1 个有效样本；不能替代完整 ETW/GPU 资源审计。

### 4.6 释放证据、未定位问题与代码生命周期审查

**可确认的释放证据：**

- `shutdown_gpu_core` 顺序：`target.SetRoot(None)` → `dcomp.Commit()` → `context.ClearState()` → drop `rtv` → `visual` → `target` → `dcomp` → `swapchain` → `context` → `device` → `adapter` → `DestroyWindow(ghost)`；`MeshPipeline` 先于 core 释放（`drop(mp)`，字段含 shader/layout/rasterizer/vbuf/ibuf/cbuffer/texture/srv）。
- `full-fresh` 8/8 周期 cleanup 后 DXGI `CurrentUsage` 0/0；`full-persistent`/`pipeline-only` 结束时 drop persistent device 后 GPU 0/0；GDI=0、USER=1；`present_failures=0`；`full-fresh` handles 在首周期后稳定 222（无每周期句柄增长），`device-only` 214、`core-only` 221 稳定。
- 所有阶段未调用人为 cache flush/`Flush`/`Clear` 来美化数据。

**未释放/未定位问题：**

1. **进程私有提交持续增长**：8 周期 `full-fresh` Private Bytes 28.9→41.0（+12.1MB，~1.73MB/周期）；`full-persistent` 64.6→79.0（+14.4MB，~2.06MB/周期）；`pipeline-only` 64.5→99.8（+35.2MB，~5.03MB/周期）。DXGI 账户归零与进程 Private Bytes 增长并存，证明“CurrentUsage 0/0”只代表 DXGI 进程视频内存记账归零，不代表进程堆、驱动保留、DWM/DComp 内部缓存或图形运行时资源全部释放。
2. **persistent-device 路径下的 GPU/句柄累积**：`pipeline-only` cleanup 后 GPU local 每周期 +约 4.2MB（11.05→40.47MB）、nonlocal 4.61→8.88MB、handles +2/周期（325→341）；`drop(pd)` 后 GPU 0/0、handles 回落到 221，但 Private Bytes 仍 64.9MB（1s 后不变）。注意此变体**不做渲染、不 Present/DwmFlush**。
3. **对照 `full-persistent`（有 Present）**：GPU local 在 c0 后稳定约 22.09MB（不再线性增长）、nonlocal 2.93MB、handles 356→358（仅 +2 总计），Private Bytes 仍 ~2.06MB/周期上升。因此不能把 `pipeline-only` 的线性 GPU/句柄增长直接等同于真实动画路径的每帧泄漏；它更可能是“持久 device + 无 Present 的 swapchain/DComp/资源销毁”路径下的保留/延迟释放现象；也可能与 mesh pipeline/swapchain 资源释放顺序或 DWM 持有有关。**根因未定位**（未用 D3D11 Debug Layer、ETW/GPU 分配追踪或堆分析进一步分离）。
4. **一次性运行时成本**：`device-only` 首周期后 Private Bytes 从 5.9 升至 ~21MB（+约 15MB）、handles 122→214（+92），GPU 0/0；后续 10 周期仅 +0.24MB/周期（Private Bytes）、WS +0.47MB/周期。说明首次加载 D3D11/DXGI/DComp 运行时并创建/销毁 device 会留下约 +15MB Private Bytes 与约 +92 句柄；`core-only`/`full-fresh` 后约 221–222 句柄、~21–24MB 基线；即使 10s 空闲后 full-fresh 仍 226 句柄 / 12.8MB Private Bytes / 25.3MB WS。
5. **可回收性**：10s 空闲将 Private Bytes 降至 ~12.2–12.8MB，说明部分增长是页可回收/分配器保留，不必然等于无界泄漏；但未做 10 分钟/10,000 周期 soak，不能证明长期稳定，也不能排除慢泄漏。

---

## 五、三种设备生命周期方案评估

### 5.1 量化对比

| 维度 | 方案 A：每动画 fresh device | 方案 B：persistent device + idle TTL | 方案 C：长期 persistent device |
| :--- | :--- | :--- | :--- |
| 冷启动/首个动画成本 | 每次约 220–315ms（avg 234–250ms）；首帧墙钟 avg 244–259ms（232–324ms） | 冷仅一次约 279.5ms（若懒创建，首个动画约 280+24.6≈304ms）；之后每动画 init ≈15ms、首帧墙钟 ≈24.6ms（22.1–28.6ms） | 同 B（若启动即创建，启动晚约 280ms；若懒创建同 B） |
| 稳态帧（p50/p95） | 0.562–0.569 / 0.743–0.779ms | 0.615 / 0.754ms（keepalive，同一批数据） | 同 B |
| 帧循环 CPU（单核 %） | 10.6–12.5% | 6.76% | 6.76% |
| cleanup 耗时 | 31.5–31.8ms | 4.74ms（每动画销毁 swapchain/DComp/pipeline，保活 device） | 4.74ms 或更低（若全栈保活） |
| 保活期间 GPU（DXGI CurrentUsage） | cleanup 后 0/0（每动画 peak 22.12MB local + 4.85MB nonlocal） | after cleanup 约 22.09MB local + 2.43–2.88MB nonlocal；peak 25.45MB + 4.91MB | 同 B 或更高（全栈保活） |
| 保活期间进程内存/句柄 | 每次 fresh 后 Private Bytes 约 30.6–48.5MB、WS 30–37MB、句柄 223 | 5 runs 后 Private Bytes 73.4MB、WS 49.8MB、句柄 357；device drop 后可回落（3s：Private 39.5/WS 31.4/h 222；10s idle：12.2/25.2/h 226，2 周期数据） | 持续约 55–79MB Private Bytes、40–50MB WS、句柄 303–358 |
| 动画后回到基线能力 | DXGI 0/0，但 Private Bytes 8 周期仍增长；10s idle 后 Private Bytes +6.8MB、WS +10.9MB、句柄 +100（相对 D3D 前基线） | 同左；TTL 到期 drop device 后 10s idle Private Bytes 12.2MB、WS 25.2MB、句柄 226（仍高于基线） | 无释放，持续占用 |
| 首帧/延迟与 P0 冲突 | 延迟不达标（首帧 +215ms vs CPU） | 性能达标（首帧 ~24.6ms）；但保活期间违反空闲 GPU 0% 与 Private Bytes/WS 预算，需重定义或缩短 TTL 并先修复内存增长 | 持续违反 P0，除非重新定义预算 |
| 复测建议 | 不推荐作为主路径；可作为首次无保活时的冷路径或回退路径的参考 | **唯一有希望的 GPU 路径**：收益明确（每动画省 ~215–230ms、首帧墙钟从 ~244–259ms 降至 ~24.6ms），但需先解决 4.6 问题并给出预算决策 | 不推荐（与 P0 正面冲突） |

### 5.2 复用收益

- 设备复用（keepalive 相对 fresh）：
  - 每动画初始化：`249.956 → 14.949ms`（省约 235ms，约 94%）；sync1 `233.854 → 14.949ms`。
  - 首帧墙钟：`259.120/244.144 → 24.589ms`（省约 220–235ms；其中 keepalive 不含一次性冷启动 279.5ms）。
  - cleanup：`31.5 → 4.74ms`。
  - 稳态性能无实质下降（frame p50 0.569→0.615ms，p95 0.743→0.754ms；在噪声/不同批次范围内）。
- 代价：保活期间 GPU local 约 22MB（vs 0/0）；每动画仍要创建/销毁 swapchain + DComp + pipeline（约 15ms 中 shader 编译约 5ms、资源约 4.2–7.3ms、window 约 3.4ms、swapchain 1.5ms、DComp 0.87ms）。若未来同时保活 swapchain/pipeline，需额外测量释放语义与 Resize/设备丢失重建。

### 5.3 TTL 建议与缺失测量

**当前无法给出有数据支撑的 TTL 数值**，原因：本阶段只测了固定 1s/3s/10s 空闲与 5 个连续 run，没有真实用户最小化/恢复操作的时间间隔分布，也没有 TTL 到期后再次触发的命中率/冷启动代价统计；任意 TTL（如 5s/30s）都缺乏依据，且 TTL>0 期间必然持有 ~22MB GPU（违反当前 P0 空闲 GPU 0%）与更高的 Private Bytes/句柄。

可给出的仅是有条件的决策框架：

- 若 P0 的“后台空闲 GPU 0%、Private WS ≤15MB、Private Bytes ≤20MB、句柄 ≤120”不可放宽：TTL 应为 0（动画结束立即 drop device），即不接受保活；此时 GPU 路径只能用于“每次动画 fresh”或只在有明确首帧加速手段（如避免冷创建设备的预创建策略——但这又需预算豁免）时使用。
- 若产品允许“动画结束后短暂保活，空闲超过 TTL 后释放”并愿意重定义空闲采样窗口/预算：需要先测以下数据再定 TTL：
  1. 真实操作间隔分布（最小化/恢复事件间隔的 p50/p75/p90/p95/p99，以及连续操作 burst 长度）；
  2. 不同 TTL（候选 1s/3s/5s/10s/30s/60s）下的命中率、平均首帧延迟、冷启动触发比例；
  3. TTL 到期时的释放完整性（Private Bytes/WS/GPU/句柄在 1s/5s/10s/60s/10min 的回落与是否回到基线 +2MB）；
  4. TTL 到期后首个动画的实测冷启动（预计 ~280ms，是否可接受）；
  5. 10 分钟稳定空闲采样（P0 当前要求）与长跑 soak。
- 本阶段 10s 空闲仅证明“drop device 后约 10s Private Bytes 可回落到 ~12MB、GPU 0/0”，不证明已满足 P0 10 分钟稳定或 TTL 命中率。

---

## 六、P0 预算合规性

P0 目标（`docs/P0_PERFORMANCE_BUDGET.md`）：后台空闲稳定后 Private Working Set ≤15MB（目标 5–10MB，10 分钟稳定空闲 60s 平均）、Private Bytes ≤20MB、总 WS ≤40MB（参考）、句柄 ≤120、无动画 GPU 0%；动画结束 ≤1s 释放临时资源、10s 内 Private Bytes/WS 回到动画前基线 +2MB 内；10,000 次动画 Private Bytes 增长 <5MB、句柄/GDI/USER 无单调增长。

| 检查项 | CPU 路径（参考） | DComp fresh（full-fresh / bench） | DComp persistent+TTL（keepalive / full-persistent） | 结论 |
| :--- | :--- | :--- | :--- | :--- |
| Private Bytes（本实验 `private_mb`，`PrivateUsage`） | 约 5.48MB；cleanup 前后 5.463→5.485 | 基准前 5.95MB，cleanup 后 28.9–41.0MB（8 周期）；10s idle 后 12.77MB | 保活/动画后 49–73MB（基准 5 runs 后 73.4；full-persistent 64.6–79.0）；drop + 10s idle 后 12.22MB | **FAIL**：>20MB（保活/动画后严重超标；10s 空闲 12.2–12.8 低于 20 但高于基线 +2MB 要求） |
| Private Working Set | 未直接测（缺 `\Process(*)\Working Set - Private`）；`ws_mb` 总 WS 约 17.9MB | 未直接测；总 WS cleanup 后 29.9–39.7MB、10s idle 25.35MB | 未直接测；总 WS 49–50MB、drop + 10s idle 25.20MB | **无法正式验收（口径缺失）**；但总 WS 已 >40MB 参考上限（persistent/keepalive），且 Private Bytes 已超 20MB |
| 总 WS（参考 ≤40MB） | 17.92MB | 29.9–39.7MB（3s final_idle 36.7）；10s idle 25.35MB | keepalive before/after 47.8/49.8MB；full-persistent 49.1–50.5MB；drop 后 31.4/10s idle 25.2MB | 保活/动画后 **FAIL**（>40MB 参考）；10s idle 在参考内但高于基线 |
| 句柄（≤120） | cleanup 后 101 | cleanup 后 223；10s idle 226（基线 126） | 保活/动画后 356–358；drop 后 222；10s idle 226（基线 126） | **FAIL**：D3D 运行时/资源导致相对 D3D 前基线 +92–100，且未在 10s 内回到基线 |
| GDI / USER | 0 / 1 | 0 / 1 | 0 / 1（keepalive USER 4） | GDI/USER 未见增长（通过） |
| 空闲 GPU 0% | 0/0 | cleanup 后 0/0 | 保活期间 22.09MB local + 2.4–2.9MB nonlocal；drop 后 0/0 | **FAIL**：保活方案空闲 GPU 非 0；fresh/立即释放可在采样点回到 0/0，但仍有进程内存/句柄残留 |
| T_release：10s 内 Private Bytes/WS 回到动画前基线 +2MB | cleanup 4.57ms；private 5.463→5.485（+0.02MB） | 10s idle 后 Private Bytes 12.766 vs 5.957（+6.81MB）；WS 25.348 vs 14.453（+10.90MB） | drop + 10s idle：12.215 vs 5.941（+6.27MB）；WS 25.195 vs 14.449（+10.75MB） | **FAIL**（+2MB 阈值） |
| 首帧延迟 | 约 28.97ms（墙钟） | 约 244–259ms（avg；fresh） | 约 24.6ms（keepalive；首次冷启动约 304ms） | fresh 不满足延迟预期；persistent 有希望但首冷仍需策略 |
| 长跑 10,000 动画 Private Bytes 增长 <5MB | 未测（非本阶段范围） | 8 周期 +12.1MB（且未稳定）；10s idle 仍 +6.8MB | 8 周期 +14.4MB（full-persistent）/ +35.2MB（pipeline-only）；drop + 10s idle 仍 +6.3MB | **FAIL/未证明**：短周期已远超 5MB，需先定位是否为分配器保留或泄漏，再决定是否可达标 |

结论：按当前实测，**D3D/DComp 方案未满足 P0 空闲/T_release 预算**；fresh 方案还严重不满足首帧延迟预期，persistent 方案在保活期违反空闲 GPU/内存/句柄预算，drop 后 10s 也未能回到基线 +2MB。若产品希望采用 GPU 路径，必须重新评估/修订预算或实现更彻底的释放/设备生命周期策略，并补齐正式口径（Private Working Set）和长跑证据。

---

## 七、设备丢失 / Present 失败 / Resize / 重建 / CPU 回退设计（仅设计，未实现，不进入 C2）

> 本阶段仅做独立 spike 验证与设计；**未修改正式渲染器/Hook/daemon**。以下为 C2 前若通过 Gate 所需的实现边界与验证项。

### 7.1 所有权与状态机

- 单一渲染 worker 线程独占 D3D11 device/context、DXGI swapchain、DComp device/target/visual、mesh pipeline、纹理/缓冲区及 ghost HWND；主 daemon 线程只通过命令队列发送 Start/Stop/Resize/animation frame，不跨线程 Release COM 对象。
- 每个动画分配单调递增的 `generation`/epoch；worker 内只操作当前 generation 的资源。任何异步/超时/失败清理必须在该 worker 上执行，并幂等化（已释放句柄置空）。
- 动画结束、取消、失败都走统一释放路径（RAII/显式 shutdown）：停止提交 → `target.SetRoot(None)` + `dcomp.Commit()` → `context.ClearState()` → 释放 pipeline/swapchain/visual/target/dcomp/rtv →（按策略保留或释放 device/adapter）→ `DestroyWindow(ghost)`；随后发送既有 `done` / 恢复/取消 cloak 的信号（不改变 P2-A/P2-B 握手与 150ms ack 超时语义）。

### 7.2 失败检测与处理

| 故障 | 检测 | 处理 | 恢复/回退 |
| :--- | :--- | :--- | :--- |
| `Present` 返回失败 | 检查 HRESULT；`DXGI_ERROR_DEVICE_REMOVED`/`RESET`，或 `ID3D11Device::GetDeviceRemovedReason() != S_OK` | 立即停止提交；标记设备丢失；销毁当前 generation 的 per-anim 资源；记录错误码/原因 | 下一动画/当前动画按策略：先尝试 `rebuild_device`（一次性），失败或达到阈值则回退 CPU layered（ULW）路径；保证 uncloak/done/ack 不悬挂 |
| `D3D11CreateDevice` / `CreateSwapChainForComposition` / `DCompositionCreateDevice` / shader/pipeline 创建失败 | 函数返回错误 HRESULT | 释放已创建的部分资源（按逆序/RAII）；记录阶段 | 当前动画直接走 CPU 回退或取消动画并正确恢复窗口状态 |
| `Resize`/DPI/显示器变化 | 动画开始前比较新 `canvas` 尺寸/位置与缓存；或目标 rect 变化 | 不尝试在动画中改尺寸；重新创建 swapchain/RTV/visual（必要时重建 pipeline/core）或走 CPU 路径 | 重建成功后继续；重建失败回退 CPU；保持窗口层级/透明/owner 语义不变 |
| 设备丢失后的重建风暴 | 记录连续失败次数/时间窗 | 熔断（如连续失败 N 次后本会话禁用 GPU，直到显式重置/安全点） | 避免每帧重试卡死；CPU 回退保持动画可用 |
| 清理死锁/超时 | worker 内 watchdog（Present/Commit 不阻塞 UI/Hook；超时记录并强制走下一 generation） | 不阻塞 daemon 主线程；超时后释放/重建，确保 done/恢复信号按既有超时约束发出 | 记录延迟指标用于验收 |

### 7.3 CPU 回退路径

- 回退目标：现有 P2-A/P2-B 的 CPU layered/ULW ghost 路径（或取消本次动画并恢复目标窗口，按产品 UX 选择）；CPU 回退必须复用既有窗口创建/owner/cloak/uncloak 与 150ms ack 超时规则，不得卡住 Hook/Explorer 消息循环。
- 回退切换点：仅在动画开始前选择路径，或 GPU 失败后下一帧/下一动画切换；不支持同 HWND 上 ULW 与 DComp 混合叠加（C1 的 layered_probe 只验证了可见性，未验证混合切换，需单独 spike）。
- 若 GPU 失败发生在动画中：优先完成清理并 uncloak 目标窗口（禁止“永久 cloak”），可选从下一帧用 CPU 路径重建 ghost（需保证透明/位置一致）；具体行为需在 C2 前由 spike 验证并记录。

### 7.4 独立 spike 验证计划（后续，不在本阶段）

1. 注入 `Present` 失败 / `RemoveDevice`（若 API 可用）→ 验证错误码捕获、资源释放、uncloak/done 信号与 CPU 回退可见性；记录资源是否回到基线。
2. Resize/多显示器/DPI 改变 → 验证 swapchain/pipeline/core 重建或 CPU 回退无残影、无句柄/GPU 增长。
3. 回退与正常路径交替多周期 → 验证无双重释放、无残留设备/窗口、无长时间 cloak。
4. 在正式 daemon 中的 Hook→daemon→渲染→uncloak E2E 延迟/资源验收（C2 Gate）。

---

## 八、限制与缺失测量

1. **口径限制**：`private_mb` 是 `PrivateUsage`（Private Bytes/Commit），`ws_mb` 是总 Working Set（含共享页），**不是 P0 的 Private Working Set**；需用 `\Process(...)\Working Set - Private`（或等价计数）补充正式验收。当前仅 Private Bytes 超 20MB 已足以判定 P0 未达标，但正式数字仍需补测。
2. **样本规模**：基准每组 5 runs × 20 帧（每 run 19 呈现 + 1 退化，steady n=18）；lifecycle 每变体 8–10 周期；只有单机（NVIDIA GeForce RTX 3060 Laptop GPU，LUID `0x00000000_0x0000db44`）、单一分辨率/画布、60Hz 节拍；不代表所有 GPU/驱动/刷新率/多显示器/混合显卡。
3. **时间跨度**：仅 1s/3s/10s 空闲观察；未做 10 分钟稳定空闲、8 小时 idle soak、10,000 次动画长跑；不能断言 Private Bytes 增长是完全无界泄漏还是可回收分配器/驱动保留；10s 回落至 ~12MB 说明部分可回收，但仍高于基线。
4. **采样精度**：外部 `Get-Counter` 实际间隔约 1.3–1.8s（不是脚本设的 250ms），偶发 invalid data，`pipeline-only` 仅 1 个有效样本；DXGI `QueryVideoMemoryInfo` 是进程 DXGI 记账，不覆盖驱动内部/DWM/系统内存映射；无 ETW、无 D3D11 Debug Layer、无逐资源 COM 引用计数审计。
5. **变体混杂**：`pipeline-only` 不含 Present/DwmFlush，且与 `full-persistent` 的资源销毁差异不仅 pipeline 一项；无法把 GPU/句柄线性增长唯一归因给 mesh pipeline 或 swapchain/DComp；根因未定位。
6. **基准统计**：每 run steady 只有 18 帧，p95 实际由少数样本决定；未统计丢帧率/帧间隔超 1.5× 刷新率比例；未测屏幕到光子/DWM 合成延迟；`Present` 不计入 submit（`steady_present_ms`≈0）。
7. **功能边界**：设备丢失、Present 失败注入、Resize、重建、CPU 回退、真正 daemon/Hook E2E 均未实现/未测试；DComp 与 `WS_EX_LAYERED` 同 HWND 切换未验证；`verify-mesh` 是 CPU 参考 vs GPU 回读，不是屏幕捕获。
8. **未测真实操作间隔**：无真实最小化/恢复事件间隔分布，无法确定 TTL；10s 数据不能代替 TTL 决策。

---

## 九、最终结论与 C2 放行条件

**显式结论：**

- **基准公平性修正：PASS。** `canvas_origin` 已按实际画布 `(41,125)` 修正；CPU/DComp 同画布、同输入 hash、同帧数/网格；`verify-mesh` 在同区域覆盖/bbox 一致，仅存在预期光栅化边缘差异。
- **公平性能：DComp 稳态显著优于 CPU，但 fresh 首帧不可接受。** 稳态 frame p50 约 0.56–0.62ms vs CPU 7.48ms（p95 约 0.74–0.78ms vs 15.74ms）；fresh 首帧墙钟约 244–259ms（D3D11CreateDevice 约 216–230ms）vs CPU 约 29ms。
- **资源生命周期：NO-GO。** DXGI CurrentUsage 0/0 不代表进程资源释放干净；8 周期 Private Bytes 增长约 1.7–5.0MB/周期（视变体），10s 空闲后仍比 D3D 前基线多约 6.3–6.8MB、WS 约 +10.7–10.9MB、句柄 +100；persistent-device 路径 `pipeline-only` 出现 GPU local ~4.2MB/周期与 +2 句柄/周期，根因未定位；P0 `T_release` 与空闲预算均未达标。
- **设备生命周期：** 方案 A（fresh）首帧延迟不可接受；方案 C（long-lived）与 P0 冲突；方案 B（persistent + TTL）有明确复用的性能收益，但必须先解决内存/显存/句柄生命周期问题并由产品确认预算/TTL，当前**不能选数值 TTL**。
- **C2 放行：NO-GO。** 不进入正式渲染器改造，不接入 DComp 到 daemon；本阶段 P2-C1-B.1 工作完成，等待人工审核。

**满足以下条件后可重新评审 C2 GO：**

1. 定位并修复每周期 Private Bytes 增长（以及 `pipeline-only` 的 GPU local/句柄增长），给出 10,000 次动画与 10 分钟稳定空闲证据：Private Bytes/WS/句柄/GDI/USER 无单调增长，满足 P0 或经批准的修订预算；10s 内回到基线 +2MB（或明确记录并批准偏差）。
2. 用正确口径测量 Private Working Set（`\Process(...)\Working Set - Private`）与完整 GPU Process Memory/驱动审计证据，不再仅依赖 DXGI CurrentUsage 推断释放。
3. 基于真实操作间隔分布选择 TTL，并量化命中率、冷启动代价、TTL 到期释放后的资源；或产品正式决策“空闲 GPU 保活”预算豁免。
4. 实现并在独立 spike 验证设备丢失、Present 失败、Resize/DPI、重建与 CPU 回退（含 uncloak/done/150ms 超时不悬挂、无混合叠加异常）。
5. 在正式 daemon/Hook E2E 中复测首帧延迟（含首次冷启动 vs warm 命中）与稳态帧间隔，达到产品体验目标后再进入 C2 正式改造。

---

### 证据索引

- `target/p2c1_evidence/b1/b1_results.json`：本轮权威汇总（含 verify_mesh、4 组 bench summary+raw、5 组 lifecycle 及 sampler 统计）
- `target/p2c1_evidence/b1/verify_mesh.json`：CPU vs GPU mesh 回读逐相位结果
- `target/p2c1_evidence/b1/bench_{cpu,dcomp_sync0,dcomp_sync1,dcomp_keepalive}.jsonl`：逐 run 原始行
- `target/p2c1_evidence/b1/lifecycle_{full-fresh,full-persistent,device-only,core-only,pipeline-only}.jsonl`：多周期逐阶段样本
- `target/p2c1_evidence/b1/lifecycle_{full-fresh,full-persistent}_idle10s.jsonl`：10s 空闲观察
- `target/p2c1_evidence/b1/gpu_proc_mem_*.csv`：外部 GPU Process Memory 计数器原始采样
