# P2-C1：渲染性能基线修正与 DirectComposition 最小验证

> 阶段：P2-C1（C1-A 正式渲染器指标口径修正 + C1-B 独立 DirectComposition spike）　|　日期：2026-12-25　|　提交状态：**未提交、未推送，等待人工审核**
>
> 基线：`main`，HEAD `7b3fda9`。P2-A（`crates/hook/src/lib.rs`、`docs/P2_A_MINIMIZE_LATENCY_REPORT.md`）、P2-B（`crates/daemon/src/uia.rs`、`crates/daemon/src/daemon.rs`、`docs/P2_B_TASKBAR_TARGETING_REPORT.md`）、`docs/P2_C_GPU_RENDER_DIAGNOSIS.md`、`docs/P2_C_GPU_FEASIBILITY_REVIEW.md` 均保持原样。本阶段**未将 DComp 接入正式渲染器**，未修改 Hook/UIA/协议/`SnapshotHeader`/cloak 握手/动画算法/正式窗口创建参数，未提交、未推送、未进入 C2。

---

## 一、变更范围与保护基线

### 1.1 修改的既有文件（仅指标口径与输出）

| 文件 | 变更内容 | 边界确认 |
| :--- | :--- | :--- |
| `crates/daemon/src/render.rs` | 在 `RenderMetrics` 末尾追加 `steady_*` 与 `first_frame_*` 字段；按帧记录 `raster_ms`、`submit_ms`、首帧 `DwmFlush`、`frame_total_ms`、`interval_ms`；teardown 时原地排序统计；旧字段与旧 `render_ms` 窗口保持兼容 | 未改光栅算法、网格、动画曲线、窗口创建样式、ULW 调用、cloak/uncloak/事件顺序、帧率控制；未引入每帧分配或逐像素计时/日志 |
| `crates/daemon/src/daemon.rs` | 仅在现有 `ANIM` 日志与 metrics CSV 末尾追加新字段；原有列顺序与含义不变 | P2-B 已有改动保持原样；未改 IPC、事件名、`SnapshotHeader`、任务栏定位逻辑 |

### 1.2 新增文件

- `experiments/p2c1-dcomp-spike/Cargo.toml`、`Cargo.lock`
- `experiments/p2c1-dcomp-spike/src/main.rs`、`util.rs`、`cpu.rs`、`dcomp.rs`
- `experiments/p2c1-dcomp-spike/run.py`
- `docs/P2_C1_RENDER_BASELINE_AND_DCOMP_SPIKE.md`（本报告）

实验目录为独立 Cargo workspace（`[workspace]` 自包含），不修改根 `Cargo.toml`/`Cargo.lock`，不接入 `lumendockd` 构建。实验产物位于 `target/p2c1_evidence/`（gitignore）。

### 1.3 构建与基础验证

- `cargo build --release -p lumendockd`：通过（仅有既有 warning）。
- `cargo test --workspace`：通过（含既有 10 个 UIA 测试）。
- `cargo build --release --offline --manifest-path experiments/p2c1-dcomp-spike/Cargo.toml`：通过。
- `python experiments/p2c1-dcomp-spike/run.py --out target/p2c1_evidence/spike`：退出码 0，生成 `target/p2c1_evidence/spike/spike_results.json`（本报告 C1-B 数据全部取自该文件）。

---

## 二、C1-A：性能测量口径修正

### 2.1 原口径的问题

原 `render_ms` 统计窗口从 `rf0`（网格/退化判定之后）到 `rf1`，包含：

- 首帧的 `ShowWindow` + `DwmFlush` + `SetEvent(first_frame_event)`；
- 正常帧的 CPU 光栅 + `UpdateLayeredWindow`；
- 退化帧（耗时接近 0）。

在 17–22 帧的动画样本中，p95 实际只取最高 1–2 个样本，首帧 `DwmFlush`（约 5–11ms）与首帧较大绘制量会直接主导 `render_p95/render_max`；同时无法区分 CPU 光栅与提交耗时。因此原数据不能证明瓶颈位置。

### 2.2 新指标定义（`crates/daemon/src/render.rs`）

| 指标 | 起止点 | 含义与边界 |
| :--- | :--- | :--- |
| `raster_ms` | `rf0`（`warp_grid` 与退化判定之后）→ `render_frame` 返回 | CPU 光栅耗时（含整画布清零与三角形逐像素拷贝）；退化帧不绘制，不计入 steady |
| `submit_ms` | `raster_end` → `UpdateLayeredWindow` 返回 | **仅 ULW 调用耗时**，不包含 DWM 合成、显示延迟或 VSync 等待 |
| `first_frame_raster_ms` | 首帧 `rf0` → `raster_end` | 首帧独立光栅耗时 |
| `first_frame_submit_ms` | 首帧 `raster_end` → `submit_end` | 首帧 ULW 调用耗时 |
| `first_frame_dwmflush_ms` | 首帧 `df0` → `df1`（仅包住 `DwmFlush`） | 首帧独立 `DwmFlush` 等待 |
| `first_frame_total_ms` | 首帧 `frame_start`（`warp_grid` 前）→ `rf1` | 首帧总耗时；包含 `ShowWindow`/`DwmFlush`/`SetEvent`，因此不等于上述三项简单相加 |
| `steady_frame_total_ms` | 正常呈现帧的 `frame_start` → `rf1` | 单帧总耗时（`warp_grid` + 光栅 + 提交），不含帧间等待 |
| `steady_interval_ms` | 上一正常呈现帧 `rf1` → 当前正常呈现帧 `rf1` | 相邻正常呈现帧间隔；首帧、退化帧不进入样本 |
| `steady_frames` | — | 进入 `steady_*` 统计的正常呈现帧数量（排除首帧与所有退化帧） |
| `degenerate_frames` | — | 原有退化帧计数（`max_x-min_x < 2` 或 `max_y-min_y < 2`），继续单独计数，不进入 steady 样本 |

实现细节：

- 全部使用 QPC 单调时钟；无逐像素计时、无每帧日志、无每帧堆分配。
- steady 样本容器预分配容量 512；teardown 时原地排序一次求 p50/p95/max（`summarize_in_place`），不额外克隆。
- 旧字段（`render_ms_p50/p95/max`、`interval_ms_*`、`render_times`、`intervals`、`dropped_frames`）保持原语义不变，确保既有报告/脚本兼容；旧 `render_times` 仍包含首帧 `DwmFlush` 与退化帧，新口径必须看 `steady_*` 字段。
- CSV 在 `note` 后追加列；`ANIM` 日志在 `canvas` 后追加字段，旧列位置不变。

### 2.3 正式 daemon 3 周期冒烟（非 P2-A/P2-B E2E 重跑）

命令：`python scripts/e2e_test.py --cycles 3 --out target/p2c1_evidence/metrics_smoke`，退出码 0；3 个动画周期全部 `ok=1`（另有 1 条预期的首次 `target_unresolved` 事件）。画布 1122×965。数据取自 `target/p2c1_evidence/metrics_smoke/e2_metrics.csv`（5 条 ok 动画记录：minimize 3 条，restore 2 条）。

| 指标（ms，除特别说明） | 全部 ok 样本均值 (n=5) | minimize (n=3) | restore (n=2) |
| :--- | ---: | ---: | ---: |
| `setup_ms` | 10.34 | 15.54 | 6.87 |
| `first_raster_ms` | 5.60 | 12.64 | 0.91 |
| `first_submit_ms` | 2.28 | 2.51 | 2.12 |
| `first_dwmflush_ms` | 7.26 | 7.96 | 6.79 |
| `first_total_ms` | 18.50 | 28.11 | 12.10 |
| `steady_raster_p50` | 8.09 | 6.77 | 8.97 |
| `steady_raster_p95` | 13.31 | 13.63 | 13.10 |
| `steady_submit_p50` | 0.98 | 1.02 | 0.95 |
| `steady_submit_p95` | 1.40 | 1.40 | 1.41 |
| `steady_frame_p50` | 9.21 | 7.98 | 10.04 |
| `steady_frame_p95` | 14.40 | 14.72 | 14.19 |
| `steady_int_p50` | 16.99 | 16.16 | 17.54 |
| `steady_int_p95` | 18.90 | 17.99 | 19.51 |
| `steady_int_max` | 20.60 | 20.87 | 20.42 |
| `dropped`（均值，帧） | 0.6 | 0.0 | 1.0 |
| `steady_n`（均值，帧） | 19.4 | 18.5 | 20.0 |

结论：

1. 正式 daemon 的 steady `UpdateLayeredWindow` 提交仅约 1ms（p95 约 1.4ms），不是稳态瓶颈。
2. 稳态主要成本是 CPU 光栅：`steady_raster_p95` 约 13ms，与 `steady_frame_p95`（约 14ms）几乎重合。
3. 首帧 `DwmFlush` 独立耗时约 7ms；旧 `render_p95` 混入首帧/退化帧后会把首帧等待误算为渲染开销。
4. 旧字段仍保留；后续性能结论应使用 `steady_*` 与 `first_frame_*`。

---

## 三、C1-B：DirectComposition 独立 spike

### 3.1 设计（不接入正式渲染器）

路径：`experiments/p2c1-dcomp-spike/`，独立二进制 `p2c1-spike.exe`，与产品 workspace 隔离。

统一测试条件：

- 画布计算复制自 `crates/daemon/src/render.rs` 的 `compute_canvas`；目标 rect `(679,1020)-(707,1061)`，源图 `1207×841`，画布 `1393×936`，24×24 网格，20 帧（19 帧正常呈现 + 1 帧退化，与正式动画一致的退化判定），60fps 节拍（高精度 waitable timer）。
- 测试图：确定性生成的预乘 BGRA8 图案（含不透明/半透明/透明区域），CPU 与 DComp 使用同一份图像与同一网格。
- CPU 基线（`--mode cpu`）：镜像 `render.rs` 的 `raster_tri`/`render_frame` 与 `WS_EX_LAYERED` + DIB + `UpdateLayeredWindow(ULW_ALPHA)` 幽灵窗口。
- DComp 路径（`--mode dcomp`）：
  - 幽灵窗口：`STATIC` 类，`WS_POPUP`，无 owner，扩展样式 `WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`（不含 `WS_EX_LAYERED`）。
  - D3D11 硬件设备（默认适配器，本机为 NVIDIA GeForce RTX 3060 Laptop GPU）；`CreateSwapChainForComposition`：`DXGI_FORMAT_B8G8R8A8_UNORM`、`DXGI_ALPHA_MODE_PREMULTIPLIED`、`DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL`、2 buffers；对 flip swapchain 的当前 back buffer `GetBuffer(0)` 创建单个 RTV（`GetBuffer(1)` 不合法）。
  - `DCompositionCreateDevice` → `CreateTargetForHwnd(ghost, true)` → `CreateVisual` → `SetContent(swapchain)` → `SetRoot` → `Commit`。
  - 着色器：顶点/像素着色器（网格最近邻采样 + 图案着色器），spike 中在运行时通过 `D3DCompile` 编译（仅实验用；正式实现应预编译）。
  - 每帧：更新顶点缓冲 → `OMSetRenderTargets` → `ClearRenderTargetView(0,0,0,0)` → `DrawIndexed` → `Present(sync, 0)`；visual 建立后不再每帧 `Commit`。
- 运行模式：
  - `dcomp`：每轮动画新建并释放 D3D11 设备/swapchain/DComp/管线（`--sync 0` 与 `--sync 1` 各 5 轮）；
  - `dcomp-keepalive`：进程内持久化 D3D11 设备，每轮动画仍新建/释放窗口、swapchain、DComp、管线（5 轮），用于量化“设备复用”与“每动画初始化”的差异；
  - `compat`：兼容性/像素/窗口语义/最小化恢复覆盖/清理与 5 轮泄漏检查；
  - `layered-probe`：探测 DComp visual 在保留 `WS_EX_LAYERED` 窗口上的行为（仅背景确认，不作为架构依赖）。

计时口径（与正式 C1-A 区分）：

- DComp spike 的 `steady_cpu_work_ms` 仅指每帧 CPU 侧顶点更新；`steady_draw_ms` 实际包含 `Clear + DrawIndexed + Present`；`steady_present_ms` 在 spike 中未独立打点（`draw_end` 后直接取 `submit_end`，因此记录为 0），故 `steady_submit_ms = steady_draw_ms`。这比正式 `submit_ms` 口径更粗，报告时需注意。
- `first_frame_wall_ms` 从创建窗口前开始计时到首帧提交/`DwmFlush` 后，包含初始化；`first_total_ms` 为动画循环内首帧耗时。

### 3.2 兼容性实测（`compat`，`ok=true`）

环境：Windows 11 24H2，NVIDIA GeForce RTX 3060 Laptop GPU（单机单卡实测）。

| 检查项 | 实测结果 | 判定 |
| :--- | :--- | :--- |
| 窗口样式 | `layered=false`、`noredirectionbitmap=true`、`topmost=true`、`toolwindow=true`、`transparent=true`、`noactivate=true` | 符合预期 |
| 设备/管线/首帧 | `gpu_core_ok=true`、`present_ok=true`、`initial_step="present+show"` | 创建、首帧 Present、ShowWindow 成功 |
| 每帧更新 | `mode1_visible_without_commit=true`（不额外 `Commit` 即更新可见；测试在确认无需 Commit 后跳过 Commit，故 `mode1_visible_after_commit=false` 是该测试分支跳过所致） | visual 建立后仅 Present 即可更新内容 |
| 预乘 Alpha（背景纯蓝 BGRA `[255,0,0,255]`） | q1 不透明红 `[0,0,255,255]`；q2 50% 绿叠加蓝 `[128,127,0,255]`；q3 50% 蓝叠加蓝 `[255,0,0,255]`；q4 全透明显示蓝 `[255,0,0,255]`，`q1..q4_ok=true` | 与 ULW 预乘 BGRA 语义一致 |
| 窗口语义 | ghost 可见；前台窗口未改变（未激活）；`WindowFromPoint` 返回 `0x9810F6` 而非 ghost（点击穿透）；初始与恢复后 ghost 均在背景窗口之上 | 置顶/点击穿透/不抢焦点成立 |
| 目标最小化覆盖 | 目标 `IsIconic=true` 时 ghost 仍可见并覆盖；左半黄色 `[0,255,255,255]`，右半透明显示桌面 `[35,35,35,255]` | 覆盖成功 |
| 目标恢复覆盖 | 恢复后 `IsIconic=false`、ghost 可见、背景可见、ghost 覆盖恢复后的目标；左半黄色，右半透明显示背景红 `[255,0,0,255]` | 覆盖成功，透明区不遮挡背景 |
| 清理 | `cleanup_ms=37.732`；GPU 显存（local/non-local）`[0,0] -> [0,0]` MB | GPU 资源释放干净 |
| 进程资源（单次创建/销毁） | handles `120 -> 234`；GDI `0 -> 9`；USER `1 -> 2`；WS `10.26 -> 29.29` MB；private `2.03 -> 23.22` MB | 进程级一次性运行时保留，非每轮泄漏 |
| 5 轮创建/销毁泄漏检查 | 每轮后 handles 恒为 234、GDI 恒为 9、USER 恒为 2、GPU `[0,0]`；WS `30.66 -> 31.98` MB、private `23.70 -> 25.34` MB | 无每轮句柄/GDI/GPU 泄漏；进程提交内存有缓慢增长 |

`WS_EX_LAYERED` 探测（`layered-probe`，仅背景确认）：

- `ok=true`、`has_layered_style=true`、`target_created=true`、`present_ok=true`、`content_visible=true`、`q1..q4_ok=true`，GPU 显存 `[7.36, 0.75]` MB。
- 该结果说明在本机/本驱动上 DComp visual 可以在保留 `WS_EX_LAYERED` 的窗口上创建并显示，推翻了此前“必然不能共存”的保守假设。但本探测**未测试**同一 HWND 上 ULW 与 DComp 内容切换/回退共存，也不能推广到所有 Windows 版本/驱动；正式设计仍应优先使用文档化路径（`WS_EX_NOREDIRECTIONBITMAP`，去掉 `WS_EX_LAYERED`），不要把 layered 探测结果当作架构依赖。

---

## 四、性能对比（同画布/同测试图/同 20 帧/各 5 轮）

数据来源：`target/p2c1_evidence/spike/spike_results.json`（最新完整运行）。表中给均值（范围）或中位数；所有数字为实测，未做百分比推算。DComp 的 `draw` 含 Clear+Draw+Present；`present` 未独立打点。CPU 的 `submit` 仅 ULW 调用。

### 4.1 初始化与首帧

| 指标（ms） | CPU layered 基线 | DComp 每动画新建（sync 0） | DComp 每动画新建（sync 1） | DComp 持久设备（keepalive） |
| :--- | ---: | ---: | ---: | ---: |
| 初始化总耗时 `init_ms` 均值（范围） | 4.705 (3.866–5.446) | 218.189 (206.810–240.087) | 244.787 (207.159–313.746) | 15.820 (11.360–23.241) |
| 其中：窗口创建 | 4.536 | 3.662 | 4.145 | 3.902 |
| 其中：D3D11 设备创建 | — | 201.270 (190.535–221.826) | 227.453 (191.957–294.395) | 0（进程首次冷启动 `cold_device_init_ms=234.609`） |
| 其中：swapchain | — | 1.356 | 1.383 | 1.418 |
| 其中：DComp 设备/visual | — | 1.011 | 0.797 | 0.875 |
| 其中：着色器编译（D3DCompile） | — | 4.796 | 4.890 | 4.875 |
| 其中：管线/纹理资源 | — | 6.080 | 6.105 | 4.735 |
| 首帧 CPU 光栅/顶点更新 | 13.779 | 0.162 | 0.107 | 0.027 |
| 首帧 draw/submit | 2.475 | 2.439 | 2.151 | 0.978 |
| 首帧 `DwmFlush` | 6.743 | 5.037 | 4.629 | 5.437 |
| 首帧总耗时 `first_total_ms` | 24.952 | 10.738 | 10.474 | 10.095 |
| 首帧墙钟 `first_frame_wall_ms`（含初始化） | 29.699 (23.427–35.362) | 228.958 (217.879–250.470) | 255.289 (216.321–325.584) | 25.945 (21.427–34.344) |

要点：

- 每动画新建 D3D11 设备是决定性问题：`D3D11CreateDevice` 约 190–294ms，使首帧墙钟达到约 216–326ms，对约 350ms 的动画不可接受。
- 持久设备把每动画初始化降到约 11–23ms，首帧墙钟约 21–34ms（与 CPU 基线的 23–35ms 同量级），但代价是设备常驻的 GPU/进程资源（见 4.3）。
- spike 的着色器在每动画初始化时重新编译（约 4–5ms）；正式实现应构建期预编译以消除该开销。

### 4.2 稳态帧耗时与 CPU 占用

| 指标 | CPU layered 基线 | DComp 新建 sync 0 | DComp 新建 sync 1 | DComp keepalive |
| :--- | ---: | ---: | ---: | ---: |
| `steady_cpu_work` p50 | — | 0.006 | 0.007 | 0.007 |
| `steady_raster` p50 / p95（ms） | 6.367 / 12.609 | — | — | — |
| `steady_draw`（含 Clear+Draw+Present）p50（范围） | — | 1.128 (0.622–1.841) | 1.233 (0.590–2.191) | 0.863 (0.653–1.165) |
| `steady_draw` p95（范围） | — | 3.395 (2.971–4.154) | 3.335 (2.528–3.980) | 3.014 (2.561–3.633) |
| `steady_submit` p50 / p95（ms） | 0.957 / 1.187 | 1.128 / 3.395 | 1.233 / 3.335 | 0.863 / 3.014 |
| `steady_present` | — | 0（未独立打点） | 0（未独立打点） | 0（未独立打点） |
| `steady_frame_total` p50（范围） | 7.305 (6.171–8.562) | 1.168 (0.673–1.878) | 1.265 (0.638–2.213) | 0.913 (0.696–1.224) |
| `steady_frame_total` p95（范围） | 13.653 (12.029–16.045) | 3.420 (3.000–4.178) | 3.362 (2.563–4.007) | 3.053 (2.592–3.670) |
| `steady_frame_total` max 均值 | 14.342 | 3.585 | 3.674 | 3.530 |
| `steady_interval` p50 / p95（ms） | 16.570 / 17.673 | 16.875 / 18.425 | 16.880 / 18.345 | 16.919 / 18.718 |
| 循环期间单核 CPU 均值 / 中位数（范围，%） | 41.366 / 42.08 (33.46–47.39) | 15.464 / 14.49 (9.64–24.12) | 15.454 / 14.46 (4.83–24.19) | 15.450 / 14.48 (9.63–29.00) |
| 全程单核 CPU 均值（含初始化，%） | 42.874 | 49.936 | 51.494 | 18.902（含首次 234.6ms 设备冷启动） |
| 清理耗时 `cleanup_ms` 均值（范围） | 5.132 (4.113–6.475) | 33.309 (31.206–36.760) | 31.515 (26.029–41.332) | 6.316 (3.974–8.567) |

要点：

- 稳态 DComp 帧耗时明显低于 CPU 基线：p50 约 0.7–1.9ms vs 6.2–8.6ms，p95 约 2.5–4.2ms vs 12.0–16.0ms；循环期间单核 CPU 约 5–29% vs 33–47%。
- DComp 稳态 `draw` 轮间波动明显（p50 0.59–2.19ms，p95 2.53–4.18ms），本轮数值高于此前一次探索性运行（p50 约 0.5ms、p95 约 0.7ms）；可能受 GPU 时钟/电源状态/系统调度影响，本轮未控制这些变量，因此不把单次最快值作为结论。
- `sync 0` 与 `sync 1` 结果接近：动画按 60fps 节拍等待，且短时 20 帧突发中 `Present` 调用本身接近立即返回（spike 中 present 未独立打点）；本结果不构成对 DWM 显示延迟或长期合成行为的结论。
- CPU 基线的 ULW 提交仅约 1ms，说明 ULW 调用不是稳态瓶颈；CPU 光栅才是。

### 4.3 GPU 显存与进程资源

| 指标 | CPU layered 基线 | DComp 新建 sync 0 / sync 1 | DComp keepalive |
| :--- | ---: | ---: | ---: |
| GPU local 显存：清理前/初始化后/峰值/清理后（MB） | 无 | 0 / 11.05 / 22.12 / 0（sync 0、sync 1 相同） | 每轮后 22.09（设备保留）；峰值均值 25.45（22.12–26.30）；最终 drop 设备后 0 |
| GPU non-local 显存：初始化后/峰值/清理后（MB） | 无 | 4.61 / 4.92（sync 0）、4.87（sync 1）/ 0 | 峰值均值 4.92（4.85–5.01）；每轮后 2.42（0.96–2.88）；最终 0 |
| handles 前→后（均值） | 99.2 -> 101 | 202 -> 223（首轮前 122，之后 222） | 运行期间 345.4 -> 357；最终 drop 后 222（GDI 0，USER 1） |
| WS MB 前→后（均值） | 12.619 -> 17.899 | 29.899 -> 34.535（sync 0）；29.644 -> 34.262（sync 1） | 47.492 -> 49.720；最终 30.58 |
| private MB 前→后（均值） | 5.469 -> 5.492 | 30.715 -> 38.245（sync 0）；30.890 -> 39.532（sync 1） | 68.934 -> 74.484（逐轮缓慢增长）；最终 47.82 |

要点：

- 新建设备路径在清理后 GPU 显存回到 `[0,0]`；keepalive 在设备存活期间保留约 22MB local + 约 2.4–2.9MB non-local 显存，最终释放设备后回到 `[0,0]`。
- 进程级一次性保留：D3D11/DComp 运行时在进程内保留约 100+ handles、9 GDI、约 20–30MB WS/private（standalone 进程基线，非 daemon）；keepalive 的 private 随多轮运行缓慢增长（55→83MB 区间），最终仍高于初始（47.82MB vs 5MB 基线）。无每轮句柄/GDI/GPU 泄漏，但进程内存基线抬升需要作为 C2 的预算/验证项。
- GPU 利用率（`\GPU Engine(*)\Utilization Percentage`）采样不可用：`Get-Counter` 报 “The data in one of the performance counter samples is not valid”，且 DComp 组返回 0 值；因此本报告**不提供 GPU 利用率数字**，只报告可靠的 GPU 显存（DXGI `QueryVideoMemoryInfo`）与进程 CPU/资源数据。

---

## 五、已确认问题与未验证风险

### 5.1 已确认

1. **每动画创建 D3D11 设备不可行**：`D3D11CreateDevice` 约 190–294ms，直接主导首帧墙钟（216–326ms），对当前约 350ms 动画不可接受。
2. **持久设备有明确资源成本**：设备存活期间约 22MB local + 2.4–2.9MB non-local GPU 显存，以及进程 handles/private 内存抬升；与 P0 的“空闲低占用/GPU 0%”目标存在潜在冲突，必须由产品预算决定生命周期策略。
3. **CPU 基线瓶颈确认**：正式 daemon 冒烟与 spike 均显示稳态 ULW 提交约 1ms，CPU 光栅 p95 约 13ms 是主要稳态成本；首帧 `DwmFlush` 独立约 5–8ms。
4. **DComp 兼容性在本机通过**：预乘 Alpha 像素、置顶、点击穿透、不激活、目标最小化/恢复覆盖、visual 建立后无需每帧 Commit、清理释放 GPU 显存、无每轮句柄/GDI/GPU 泄漏均实测通过。
5. **`WS_EX_LAYERED` 上 DComp visual 在本机可用**（`layered-probe` 全通过），但未验证 ULW/DComp 共存与回退切换。

### 5.2 未验证风险

1. **GPU 利用率未测**：性能计数器采样失败，无法给出 GPU 3D 引擎占用百分比。
2. **DWM 合成/显示延迟未测**：正式 `submit_ms` 仅 ULW 调用；spike 的 `draw` 含 Clear+Draw+Present，且 Present 未独立打点；未测真实屏幕呈现延迟、帧丢失、VSync 行为。
3. **spike 是合成基准，不是端到端动画**：未接入 Hook/共享段/捕获/真实目标窗口/cloak-uncloak 握手；20 帧循环与真实动画的捕获/最小化/恢复时序不同。
4. **回退与共存未验证**：DComp 失败/设备丢失时回退 CPU layered 的切换路径未实现也未测试；同 HWND 上 ULW 与 DComp 内容切换未测；`WS_EX_LAYERED` 探测结果不能替代回退测试。
5. **设备丢失/创建失败/适配器切换未注入**：spike 仅记录 `present_failures=0`、`first_present_hr=S_OK`、`device_removed_reason=S_OK`，未做故障注入、混合显卡/多适配器、驱动重置测试。
6. **轮间波动未受控**：DComp 稳态 p50/p95 轮间范围约 0.59–2.19ms / 2.53–4.18ms，未控制 GPU 时钟/电源/后台负载；单机单卡（RTX 3060 Laptop）结果不能直接外推所有硬件。
7. **进程级内存保留**：standalone 进程的 handles/GDI/WS/private 在 D3D11/DComp 初始化后抬升，且 keepalive 多轮 private 缓慢增长；daemon 实际基线需在 C2 实测。
8. **运行时着色器编译**：spike 每轮 `D3DCompile` 约 4–5ms，正式实现应预编译；spike 未验证预编译字节码路径。
9. **窗口重建/尺寸变化**：仅固定画布测试；若 visual 树/swapchain 需重建，Commit 时机与资源生命周期未覆盖。

---

## 六、C2 Go/No-Go 建议

**结论：Conditional GO（有条件进入 C2 实现），前提是先确定设备生命周期与空闲资源预算；不满足则保持 CPU 基线。**

理由：

- 平台可行性已验证：DComp + D3D11 在本机满足预乘 Alpha、置顶、点击穿透、不抢焦点、目标最小化/恢复覆盖、无每帧 Commit、GPU 显存清理、无每轮句柄/GDI/GPU 泄漏。
- 稳态收益明确：DComp 稳态帧耗时与 CPU 占用显著低于 CPU 光栅基线（p50 约 0.7–1.9ms vs 6.2–8.6ms；p95 约 2.5–4.2ms vs 12.0–16.0ms；循环单核 CPU 约 5–29% vs 33–47%）。
- 但不能直接替换正式渲染器：每动画新建设备（190–294ms）不可接受；持久设备持有约 22MB+ GPU 显存及进程资源，需要明确 P0 空闲预算与 TTL/释放策略。

进入 C2 前必须落实的设计门槛：

1. **设备生命周期（必须决策）**：禁止每动画 `D3D11CreateDevice`。可选方案：
   - 短生命周期持久设备 + 空闲 TTL 释放（例如最后一次动画后 N 秒/分钟释放到 GPU 0 显存），并接受空闲期显存占用或首动画冷启动延迟之间的取舍；
   - 或异步预热/懒创建，但必须量化首动画延迟与 P0 空闲 GPU/内存预算。
   - 需要产品侧明确 P0 “空闲 GPU 0%/低内存”是否允许常驻约 22MB 显存，或要求 TTL 释放；若要求空闲严格 0 显存，则必须接受释放后首次动画的冷启动延迟或采用预热策略。
2. **窗口与回退策略**：DComp 路径按文档化方案使用 `WS_EX_NOREDIRECTIONBITMAP`（移除 `WS_EX_LAYERED`）；保留 CPU layered 回退。虽然本机 `WS_EX_LAYERED` 探测通过，但不要在未验证 ULW/DComp 共存切换前依赖它。设备/创建/Present 失败必须安全回退 CPU 路径或丢弃动画，不得破坏目标窗口状态。
3. **保持协议与生命周期不变**：不修改 Hook、IPC、事件名、`SnapshotHeader`、动画算法、cloak/uncloak 握手；保留首帧 `ShowWindow(SW_SHOWNOACTIVATE)` + `DwmFlush` + `SetEvent(first_frame_event)` 语义；uncloak ack 前 visual/swapchain 持续呈现，ack 后再拆除呈现并销毁窗口，保持 150ms 超时行为。
4. **预编译着色器**：构建期生成字节码内嵌，消除运行时 `D3DCompile`（约 4–5ms/次）和 D3DCompiler 依赖；验证预编译路径。
5. **C2 必须补齐的验证**：
   - 端到端真实 Hook/daemon/真实目标窗口动画（minimize 与 restore）；
   - 回退切换、设备丢失/重建、Present 失败、混合显卡/多适配器；
   - 空闲 TTL 释放后 GPU 显存归零与进程资源回落；
   - 正式 daemon 的 GPU 显存、CPU、handles/GDI/private 预算与 P0 目标对比；
   - 分指标（init/device/first/steady draw/present）与真实显示延迟测量；GPU 利用率可用其他可靠方式补充，不能沿用失效计数器。
6. **不需要 D2D**：当前网格 + 最近邻采样直接 D3D11 着色器即可；仅在后续需要 D2D 图元/文本时再评估。

若无法接受持久设备的空闲显存/进程内存成本，或无法解决首次动画冷启动延迟，则 No-Go：保持现有 CPU layered 基线，不进入 C2 渲染替换。

---

## 七、证据路径

- 正式指标冒烟：`target/p2c1_evidence/metrics_smoke/e2_metrics.csv`、`daemon.log`、`e2_results.json`
- C1-B 完整结果：`target/p2c1_evidence/spike/spike_results.json`（含 CPU 基线、DComp sync0/sync1、keepalive、compat、layered_probe、GPU 利用率失败记录）
- 复现脚本：`experiments/p2c1-dcomp-spike/run.py`
- 实验构建：`cargo build --release --offline --manifest-path experiments/p2c1-dcomp-spike/Cargo.toml`（二进制 `experiments/p2c1-dcomp-spike/target/release/p2c1-spike.exe`）
