# P2-C1 冻结审核报告（只读）

> 阶段：P2-C1 冻结审核（**只读审核，不修改产品源码、不重跑完整测试、不提交、不推送**）　|　日期：2026-12-25　|　等待人工审核
>
> 审核对象：C1-A 指标口径修正（`crates/daemon/src/render.rs`、`crates/daemon/src/daemon.rs`）与 C1-B DirectComposition 最小验证（`experiments/p2c1-dcomp-spike/`、`docs/P2_C1_RENDER_BASELINE_AND_DCOMP_SPIKE.md`）。
>
> 参考：用户提到的 `docs/P2_C_GPU_DIAGNOSIS.md` 实际文件为 [docs/P2_C_GPU_RENDER_DIAGNOSIS.md](file:///G:/Github-Warehouse/Lumen%20Dock/docs/P2_C_GPU_RENDER_DIAGNOSIS.md)，另有 [docs/P2_C_GPU_FEASIBILITY_REVIEW.md](file:///G:/Github-Warehouse/Lumen%20Dock/docs/P2_C_GPU_FEASIBILITY_REVIEW.md)。

## 结论速览

| 项目 | 结论 |
| :--- | :--- |
| **C1-A** | **CONDITIONAL PASS**。指标实现与证据成立；C1 报告 §2.3 分组样本数标签反了（实际 minimize n=2、restore n=3），需修正报告标签；CSV 失败行缺新列、旧 CSV 复用头不更新为低/中风险兼容项。 |
| **C1-B** | **CONDITIONAL PASS**。兼容性、创建/释放顺序、设备创建/首帧成本、显存计数器行为均有实测证据；但 **DComp 基准 mesh 的 `canvas_origin` 未按 `canvas.left/top` 平移，导致 CPU 与 DComp 并非同画布/同网格/同渲染负载**，稳态性能对比不能作为 C2 Go 依据；GPU 计数器归零不能证明全部 GPU 资源释放；设备丢失/回退/Resize 未实现或未测试。 |
| **P2-C1 总体** | **CONDITIONAL PASS（可冻结，但 C1-B 性能对比数据需修复并复测，C2 放行前必须满足附加条件）**。 |
| **C2 放行** | 暂不放行。必须先修复 C1-B 基准 `canvas_origin` 并复测稳态对比、澄清显存/进程资源释放结论、完成设备生命周期与 P0 空闲预算决策、补充设备丢失/回退/Resize/真实端到端验证。 |

---

## 一、Git 与改动保护

### 1.1 工作区核对

| 检查项 | 结果 |
| :--- | :--- |
| HEAD / 分支 | `7b3fda9` / `main`，未变 |
| `git status --short` | `M crates/daemon/src/daemon.rs`、`M crates/daemon/src/render.rs`、`M crates/daemon/src/uia.rs`、`M crates/hook/src/lib.rs`；未跟踪 `docs/P2_A_MINIMIZE_LATENCY_REPORT.md`、`docs/P2_B_TASKBAR_TARGETING_REPORT.md`、`docs/P2_C1_RENDER_BASELINE_AND_DCOMP_SPIKE.md`、`docs/P2_C_GPU_RENDER_DIAGNOSIS.md`、`docs/P2_C_GPU_FEASIBILITY_REVIEW.md`、`experiments/p2c1-dcomp-spike/` |
| P2-A | `crates/hook/src/lib.rs` 与 `docs/P2_A_MINIMIZE_LATENCY_REPORT.md` 保留，未被本次审核覆盖或回滚 |
| P2-B | `crates/daemon/src/uia.rs`、`crates/daemon/src/daemon.rs`（P2-B 部分）与 `docs/P2_B_TASKBAR_TARGETING_REPORT.md` 保留 |
| C1 新增 | `crates/daemon/src/render.rs`（C1-A 指标）、`crates/daemon/src/daemon.rs`（C1-A 输出追加）、`experiments/p2c1-dcomp-spike/`、`docs/P2_C1_RENDER_BASELINE_AND_DCOMP_SPIKE.md` |
| 实验进程 | `Get-Process` 未发现 `p2c1-spike`、`lumendockd`、`lumen-test-app` 残留进程 |
| 本次操作 | 无 commit / push / reset / checkout / clean；未覆盖或回滚已有改动 |

### 1.2 证据目录与混用风险

`target/p2c1_evidence/` 存在多轮产物，其中只有 **`spike/spike_results.json`（19:49:53）是最新完整运行**，其余辅助文件来自更早的手工/首轮运行，数值与最新结果不一致：

| 文件 | 时间 | 说明 |
| :--- | :--- | :--- |
| `spike/spike_results.json` | 19:49:53 | **权威当前结果**：含 cpu、dcomp sync0/sync1、dcomp-keepalive、compat、layered_probe、gpu_utilization |
| `run_summary.log` | 19:42:05 | 首轮 `run.py` 输出，缺少 keepalive 汇总；CPU/DComp 数值与最新结果不同 |
| `compat_check.json` | 19:41:21 | 首轮 compat，与最新 compat 资源计数不同（如 handles 124->238 vs 120->234） |
| `dcomp_check.jsonl` | 19:40:23 | 早期手工 dcomp 行，稳态 draw 数值低于最新运行 |
| `keepalive_check.jsonl` | 19:43:42 | 手工 keepalive 行，稳态 draw 数值低于最新运行 |
| `spike_build.log` | 19:43:39 | spike 构建日志 |

`run.py` 每次覆盖 `spike_results.json`，不写哈希/时间戳/命令清单；辅助文件未被重生成或清理。**这是证据卫生问题**：早期结果可能被误当作当前结果。

---

## 二、C1-A 指标实现审查

### 2.1 正确性结论

审查 [render.rs](file:///G:/Github-Warehouse/Lumen%20Dock/crates/daemon/src/render.rs) 与 [daemon.rs](file:///G:/Github-Warehouse/Lumen%20Dock/crates/daemon/src/daemon.rs) 后，指标拆分正确：

- **raster_ms**：`rf0`（`warp_grid` 与退化判定之后，render.rs:439）→ `raster_end`（`render_frame` 返回后，render.rs:448）。退化帧 `raster_end = rf0`，不计入 steady。
- **submit_ms**：`raster_end` → `submit_end`（`UpdateLayeredWindow` 返回后，render.rs:472）。只含 ULW 调用，不含 DWM 合成/显示延迟；与注释和报告定义一致。
- **first_frame_*_ms**：首帧 `raster_end/submit_end/df0-df1` 分别拆出光栅、ULW、`DwmFlush`（render.rs:475–484）；`first_frame_total_ms = frame_total_ms`，起点为 `frame_start`（`warp_grid` 前，render.rs:418），终点 `rf1` 在首帧 `ShowWindow + DwmFlush + SetEvent` 之后，因此包含首帧额外阶段，报告定义已如实说明。
- **frame_total_ms**：`frame_start`（`warp_grid` 前）→ `rf1`，包含 `warp_grid`、退化判定、光栅、提交；稳态帧不包含帧间等待，正确。
- **interval_ms**：使用 QPC 单调时钟，`rf1 - prev_frame_end`（render.rs:520），`prev_frame_end` 仅在稳定样本中使用；首帧、退化帧不产生 steady interval。
- **首帧/稳态/退化区分**：`presented_this_frame && !first_this_frame` 才进入 steady（render.rs:513）；退化帧仅 `degenerate_frames += 1`（render.rs:495），绝不 push 到 steady 样本。
- **旧字段兼容**：`render_times`/`intervals`/`render_ms_*`/`interval_ms_*`/`dropped_frames` 算法未变，旧窗口 `rf0..rf1` 仍包含首帧 `DwmFlush` 与退化帧，新结论必须使用 `steady_*`/`first_frame_*`。
- **无逐像素计时/日志**：`raster_tri` 未改动，无逐像素打点或日志。
- **无额外锁/同步**：未引入新锁、`Mutex`、线程或同步原语；新增每帧约 7 次 QPC 读，属可忽略开销。
- **无行为变化**：动画曲线、网格、退化判定、ULW、`ShowWindow`/`DwmFlush`/`SetEvent`、收尾 uncloak/transitions/`done` 顺序均未改。

实测核验：

- 3 周期 smoke：`python scripts/e2e_test.py --cycles 3 --out target/p2c1_evidence/metrics_smoke`，退出码 0，3 个 E2E 周期全部通过；`e2_results.json` 3 条窗口状态全真；`daemon.log` 仅含预期 `target_unresolved` 与 `UIA_RESOLVED`，无 render/uncloak 错误或超时。
- CSV 新列 40 列，数据行 40 列；旧消费者 [scripts/summarize_metrics.py](file:///G:/Github-Warehouse/Lumen%20Dock/scripts/summarize_metrics.py) 以旧键 DictReader 运行退出码 0，旧字段仍可解析；[scripts/e2e_test.py](file:///G:/Github-Warehouse/Lumen%20Dock/scripts/e2e_test.py) 运行前删除 CSV，避免旧头复用问题。

### 2.2 发现的问题

| 编号 | 问题 | 位置 | 等级 | 说明 |
| :--- | :--- | :--- | :--- | :--- |
| C1A-1 | C1 报告样本数标签反了 | `docs/P2_C1_RENDER_BASELINE_AND_DCOMP_SPIKE.md` §2.3（第 72、74 行） | 中 | 报告写“minimize 3 条，restore 2 条”。实际 `e2_metrics.csv` 为 **minimize n=2（seq 3、5），restore n=3（seq 2、4、6）**。各分组数值按正确分组计算正确，仅样本数标签需改。修正后：minimize n=2、restore n=3。 |
| C1A-2 | CSV 失败行缺少新增尾列 | `daemon.rs:353、363、397、417、425、542` 的失败/异常行仅输出旧 23 列，而表头已扩为 40 列 | 低/中 | 旧 DictReader 消费者不受影响，但按列位置解析或读取新增字段的脚本会遇到缺失值。建议失败行补全新列或明确约定“失败行不写新列”。 |
| C1A-3 | 旧 CSV 文件复用时不更新表头 | `daemon.rs:310–323` 仅在文件不存在时写表头 | 低 | 若用户复用旧版 metrics CSV，新行 40 列会与旧 23 列表头不匹配；`e2e_test.py` 会删除文件，实际测试不受影响。建议增加表头版本字段或校验。 |

除上述报告/CSV 元数据问题外，C1-A 实现审查通过。

---

## 三、C1-B DComp 实验审查

### 3.1 创建与释放顺序（基本正确）

审查 [dcomp.rs](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/p2c1-dcomp-spike/src/dcomp.rs)：

- `create_gpu_core`：`D3D11CreateDevice`（dcomp.rs:186–197）→ `IDXGIDevice.cast` → adapter → `CreateSwapChainForComposition`（dcomp.rs:236–238）→ `GetBuffer(0)` + 单 RTV（dcomp.rs:240–248）→ `DCompositionCreateDevice` → `CreateTargetForHwnd(ghost, true)` → `CreateVisual` → `SetContent(swapchain)` → `SetRoot(visual)` → `Commit`（dcomp.rs:251–267）。创建顺序合理。
- `shutdown_gpu_core`：`target.SetRoot(None)` + `dcomp.Commit()` → drop `rtv/visual/target/dcomp/swapchain` → `context.ClearState()` → drop `context/device` → `DestroyWindow(ghost)`（dcomp.rs:409–440）。`run_dcomp`/`run_compat`/`leak_cycle`/`run_layered_probe` 均先 `drop(pipeline)` 再 `shutdown_gpu_core`。未发现明显 COM 引用循环；Rust `windows` 对象 RAII 降引用覆盖错误路径。
- `PersistentDevice` 模式：每动画 `device/context.clone()`，收尾只 drop clone，保留原设备；`main.rs:107–118` 在循环结束后 `drop(pd)`，最终 GPU 计数归零。合理。
- Present/Commit：visual 建立后每帧仅 `Clear + DrawIndexed + Present`，不需要每帧 `Commit`；compat 实测 `mode1_visible_without_commit=true`，证据有效。`sync 0/1` 差异很小，因动画受 60fps 节拍等待且 Present 调用本身未单独打点。

### 3.2 关键问题：DComp 基准 mesh 未按 canvas 原点平移（高）

这是本次冻结审核最重要的 C1-B 发现，直接破坏“CPU 与 DComp 同画布/同网格/同负载”的前提：

- 基准输入：`src_rect = (134,125)-(1341,966)`，`target_rect = (679,1020)-(707,1061)`（`main.rs:71–73`）。
- `compute_canvas` 与证据 `canvas_w=1393, canvas_h=936` 反推，canvas 应为 **left=41、top=125**（`util.rs:264–290`）。
- CPU 基线正确：`cpu.rs:124–127` 把 grid 屏幕坐标减去 `canvas.left/top` 再光栅化。
- DComp 基准未做该平移：`dcomp.rs:582–585` 将 `MeshParams.canvas_origin` 固定为 `[0.0, 0.0]`，顶点着色器 `VS_MESH`（dcomp.rs:70–74）只执行 `rel = i.pos - canvas_origin`。因此 DComp 把屏幕坐标直接当作窗口局部坐标：网格整体右移 41px、下移 125px，底部被裁掉约 125px；动画后段目标 y=1020..1061 在 NDC 中约 -1.18..-1.27，**完全落在画布/窗口之外**，被裁剪掉。
- 后果：DComp 稳态测量的渲染负载与 CPU 基线不同（后段甚至接近空绘）；不能把“DComp p50 约 0.7–1.9ms vs CPU p50 约 6.2–8.6ms”当作严格同负载对比。兼容性测试使用全屏 pattern shader，不受该问题影响，仍有效。
- **修复建议**：将 `canvas.left/top` 传入 `create_mesh_pipeline`，把 `MeshParams.canvas_origin` 设为 `[canvas.left as f32, canvas.top as f32]`；或在 `update_mesh_vertices` 写入顶点时减去 `canvas.left/top`。修复后需重跑 CPU/DComp 基准并复测。

### 3.3 显存计数归零不能证明全部 GPU 资源释放（高）

`GpuMemProbe`（`util.rs:141–181`）使用独立 DXGI factory 的 `EnumAdapters1(0)` 和 `IDXGIAdapter3::QueryVideoMemoryInfo(..., CurrentUsage)`。该计数器返回的是 **DXGI 进程侧视频内存账户的 `CurrentUsage`**，不是驱动/GPU 资源审计：

- DXGI 计数为 0 只说明该进程在采样时刻的 DXGI 视频内存使用记账为 0，不能证明驱动内部分配、运行时缓存、系统内存映射、DWM 相关资源全部释放。
- 采样在 `shutdown_gpu_core` 后立即进行，可能错过异步回收。
- 适配器选择为 `EnumAdapters1(0)`，未用设备 adapter 的 LUID 匹配；混合显卡上可能采样到错误 adapter。
- **进程级证据与计数器矛盾**：fresh device 每轮 `private_mb` 在 GPU 计数归零后仍持续增长（sync0：5.9→30.1→34.4→39.0→43.9→44.1 MB，约 4.5MB/轮；sync1 同样约 4.5MB/轮）；keepalive 每轮 private 约 4–5MB/轮（55.4→83.2MB）；compat 5 轮 private 23.7→25.3MB。句柄在 fresh device 首轮 122→223 后稳定 223，GDI/USER/GPU 计数稳定，但进程 private 有单调增长。因此不能把“GPU 计数 0/0”直接表述为“所有 GPU 资源已释放干净”；应表述为“DXGI 进程视频内存账户归零，但存在进程级运行时/驱动保留与每轮 private 增长，需 C2 在 daemon 中实测并定位”。

### 3.4 设备丢失、Resize、回退（中/未实现）

- `run_dcomp` 在 Present 失败时仅 `present_failures += 1` 并 `break 'outer`（dcomp.rs:979–986）；运行结束后查询 `GetDeviceRemovedReason`（dcomp.rs:1033–1036）。**没有设备丢失检测、重建、动画中降级或 CPU 回退**。
- 没有 Resize 处理：画布固定，`set_viewport` 仅初始化一次；正式 C2 若使用长生命 swapchain/visual，需实现尺寸变化后的重建或整窗重建。
- 回退路径未实现：`create_gpu_core`/Present/swapchain/DComp 失败后只有错误字符串，未验证回退 CPU layered ghost。
- `WS_EX_LAYERED` 探测（`run_layered_probe`）在本机 `target_created=true/content_visible=true/q1..q4_ok=true`，是真实屏幕捕获证据；但未测试同 HWND 上 ULW 与 DComp 内容切换、回退共存，不能替代回退验证。

### 3.5 预乘 Alpha 与窗口语义（通过，但注意测试边界）

- 交换链为 `B8G8R8A8_UNORM + DXGI_ALPHA_MODE_PREMULTIPLIED`（dcomp.rs:223–235），像素着色器输出预乘 RGBA；与现有 BGRA8 预乘语义对齐。compat 的 q1..q4 像素值（`[0,0,255,255]`、`[128,127,0,255]`、`[255,0,0,255]`、透明显示蓝）与预期一致。
- 窗口样式经 `GetWindowLongPtrW` 实测为 `WS_EX_NOREDIRECTIONBITMAP | TOOLWINDOW | TOPMOST | TRANSPARENT | NOACTIVATE`；前台未变、`WindowFromPoint` 不返回 ghost（点击穿透）、z-order 置顶、目标最小化/恢复覆盖均有屏幕像素与 `IsIconic` 证据。
- 限制：compat 使用自建模拟背景窗口（`BgWindow`，`dcomp.rs:1171–1268`），不是真实 Hook/目标窗口；`run_compat` 在目标恢复后显式重设 ghost topmost（dcomp.rs:1456–1464），因为模拟背景也是 topmost。证据真实但不等于产品目标窗口集成。

### 3.6 资源多轮验证

- compat 5 轮创建/销毁：handles 恒 234、GDI 恒 9、USER 恒 2、DXGI GPU `[0,0]`；WS/private 有缓慢增长（30.66→31.98 / 23.70→25.34 MB）。
- 10,000 次动画/8h 长稳态未测；P0 预算要求长稳态私有内存增长 <5MB/10k 动画，当前 5 轮不能支持“无内存泄漏”结论。

### 3.7 实验编排与报告问题

| 编号 | 问题 | 位置 | 等级 | 说明 |
| :--- | :--- | :--- | :--- | :--- |
| C1B-1 | DComp 基准 canvas 原点未平移 | `dcomp.rs:582–585` 与 `main.rs:71–73`/`util.rs:264–290` | 高 | 见 §3.2，CPU 与 DComp 负载不同，稳态对比失效。 |
| C1B-2 | GPU 计数 0 被当作资源完全释放 | `util.rs:141–181` + 报告表述 | 高 | 见 §3.3。 |
| C1B-3 | 设备丢失/Present 失败/Resize/回退未实现或未测试 | `dcomp.rs:979–986、1033–1036` | 中 | 见 §3.4。 |
| C1B-4 | DComp `steady_draw` 含 Clear+Draw+Present，Present 未独立打点 | `dcomp.rs:702–715` | 中 | 稳态数值是 CPU 提交耗时，不是 GPU 完成/上屏延迟；不能当作端到端帧耗时。 |
| C1B-5 | GPU 利用率采样不可用 | `run_results.json` 的 `gpu_utilization` | 中 | `Get-Counter` 报样本无效，DComp 组返回 0；无 GPU 占用证据，不得虚构。 |
| C1B-6 | compat `ok` 判定覆盖不全；`mode1_visible_after_commit` 易误读；layered 失败返回 `ok:true` | `dcomp.rs:1504、1428–1438、1638–1647` | 低 | 当前字段均 true/成功，但 `ok` 不包含前台不变、z-order、ghost 可见等字段；`mode1_visible_after_commit=false` 是分支跳过所致，非失败。 |
| C1B-7 | 证据混用、`run.py` 只过滤 `ok`，不要求 `present_failures==0/presented==19`；`spike_results.json` 覆盖无清单 | `run.py:155–216、266–267`；`target/p2c1_evidence/` | 中 | 当前最新所有行 `presented=19, fail=0, S_OK`，但编排脚本抗失败能力弱。 |
| C1B-8 | 运行时 `D3DCompile` 每次动画约 4–5ms | `dcomp.rs:485–486` | 低 | 正式实现应构建期预编译。 |
| C1B-9 | 多帧后 swapchain backbuffer/RTV 内容未逐帧像素验证 | `dcomp.rs:240–248、702–715` | 低/中 | 兼容性仅验证首帧与一次更新；19 帧连续 Present 的像素一致性未验证。 |
| C1B-10 | 单机单卡、5 轮、合成 20 帧循环 | spike 整体 | 中 | 不能外推多显示器、混合显卡、真实动画时序、端到端 Hook/capture。 |

---

## 四、设备生命周期决策

基于 `target/p2c1_evidence/spike/spike_results.json` 最新运行（5 轮/模式）与 [P0_PERFORMANCE_BUDGET.md](file:///G:/Github-Warehouse/Lumen%20Dock/docs/P0_PERFORMANCE_BUDGET.md)（§2、§3、§4、§5）逐项比较。

### 4.1 三方案对比

| 维度 | A：每次动画创建并释放设备 | B：持久设备 + 空闲 TTL | C：长期持久设备 |
| :--- | :--- | :--- | :--- |
| 短动画初始化延迟 | **不可接受**：`D3D11CreateDevice` 约 190–294ms，初始化总 207–314ms，首帧墙钟 216–326ms（CPU 基线 23–35ms）。 | 冷启动一次约 234.6ms；TTL 内每次动画约 11–23ms，首帧墙钟 21–34ms，与 CPU 基线同量级；TTL 过期后再次冷启动。 | 同 B，冷启动仅首次。 |
| 空闲 GPU/显存 | DXGI 计数清理后 0/0，但进程句柄/private 保留高，且每轮 private 约 +4.5MB。 | 存活期间约 22.09MB local + 0.96–2.88MB non-local（峰值 26.28MB local + ~5MB non-local）；TTL 释放后 DXGI 归 0，但进程 WS/private/handles 仍高于基线。 | 空闲仍约 22–26MB local + 数 MB non-local，进程 private/WS 高；**不满足 P0 空闲 GPU 0%/低内存**，除非明确放宽预算。 |
| 动画频繁触发 | 每次动画重复 200ms+ 冷启动，且内存增长。 | TTL 内复用，避免重复冷启动；TTL 边界处可能冷启动。 | 复用最好。 |
| 设备丢失与重建 | 天然隔离，下轮新建；但当前代码无失败重建/回退。 | 需在 worker 内检测 `DEVICE_REMOVED`/Present 失败，drop 设备、下次重建，失败回退 CPU。 | 同 B，且需更严格长时间保活稳定性。 |
| TTL 与并发动画竞态 | 无 TTL 竞态。 | TTL 定时器不得在动画使用中直接释放设备；需 worker 拥有/队列化释放。 | 无 TTL，但需要设备失效处理。 |
| P0 合规风险 | 空闲 GPU 可归 0，但冷启动超首帧预算；进程内存增长不达标。 | 若 TTL 后进程内存/句柄不能回到 P0 基线，仍不达标；需要实测并可能重定义预算。 | 高：常驻 D3D/DComp 与 P0 “空闲 GPU 0%、5–15MB private”直接冲突。 |

### 4.2 推荐策略：持久设备 + 空闲 TTL（worker 单线程拥有生命周期）

推荐 **方案 B**，但必须按以下可验证策略实现，不能凭直觉写死 TTL：

1. **设备只在动画需要时创建，空闲不常驻**。冷启动首次动画仍支付一次约 200–235ms 设备创建，这是必须接受或通过预热决策解决的成本。
2. **短时保活 + 空闲 TTL 释放**：每次动画结束启动空闲计时；TTL 内再次动画则复用设备；TTL 到期且无动画在使用/排队时释放设备，使空闲 GPU 计数归零。TTL **作为可配置参数**，由 C2 实测决定，不直接写死。
3. **TTL 选择依据（可验证）**：C2 采集真实动画间隔分布（`inter_animation_gap_ms` 的 p50/p95/p99、动画开始时间、TTL 过期次数、冷启动次数、复用命中次数、idle 期间 GPU 显存/进程私有/句柄）。用 TTL 扫描（例如覆盖实测间隔分布的候选值）评估“冷启动率”与“空闲资源达标率”，取满足 P0 预算且冷启动率可接受的最小/合适值。不要只凭直觉选择 TTL。
4. **生命周期单线程拥有**：daemon 现有动画 worker 串行处理事件；D3D/DComp 设备、上下文、动画资源只由渲染 worker 创建/使用/释放。TTL 定时器只投递“可释放”事件到 worker，实际释放必须等当前动画结束、无排队动画、无设备使用引用后执行；用代次（generation/epoch）或状态机防止过期定时器误释放。禁止定时器线程直接 drop 设备或调用 D3D API。
5. **设备丢失/创建失败**：在动画开始前检测设备可用；动画中 `Present` 返回 `DEVICE_REMOVED/HUNG` 或 `GetDeviceRemovedReason() != S_OK` 时，安全结束当前动画（必要时先完成 uncloak/done 握手），释放本动画资源，标记设备失效；下次动画重建设备；重建失败回退 CPU layered 路径。需要故障注入验证。
6. **预编译着色器**：消除每动画约 4–5ms 的运行时 `D3DCompile` 与依赖。
7. **保留 CPU 回退**：D3D/DComp 创建失败、设备丢失、预算不达标时，使用现有 CPU layered ghost；不得让目标窗口长期 cloak。
8. **C2 必须验证预算**：TTL 释放后 10s/10min 的 DXGI GPU 显存、进程 private/working set、handles、GDI、USER、CPU 是否回到 P0 基线。若 D3D/DComp 运行时加载后无法回到 P0 的 5–15MB private/≤120 handles/0 GPU，则方案 B 仍需重定义预算或保持 CPU 路径。

**方案 C（长期持久设备）仅在产品明确同意放宽 P0 空闲 GPU/内存预算后考虑；否则不推荐。** 当前 P0 预算明确将常驻 D3D/DComp 设备列为破坏预算项。

---

## 五、验证状态核对

| 项目 | 命令/证据 | 退出码/结果 | 说明 |
| :--- | :--- | :--- | :--- |
| 正式 daemon release build | 首次 `cargo build --release -p lumendockd 2>&1 \| Select-Object -Last 30` 报告工具退出 1，但输出含 `Finished release profile in 5.03s`；随后显式重跑 `cargo build --release -p lumendockd; Write-Output "EXIT=$LASTEXITCODE"; Get-Item target/release/lumendockd.exe` | **最终退出码 0，`EXIT=0`**；二进制时间戳 19:28:54、402432 字节 | 首次工具退出 1 是 PowerShell 管道/警告输出伪影，不是编译失败；已用显式 `$LASTEXITCODE` 确认。 |
| workspace test | `cargo test --workspace 2>&1 \| Select-Object -Last 25; Write-Output "EXIT=$LASTEXITCODE"; Get-Process p2c1-spike ...` | 输出末行 `EXIT=0`，工具层退出 1 由尾部 `Get-Process p2c1-spike` 无匹配导致（正是“无残留进程”的预期） | 最新可见结果：10 个 daemon/uia 测试通过、doc-tests 0；仓库单元测试总数 15（5 geometry + 10 daemon/uia，`git grep -n "#\[test\]"`）。最终输出被 `Select-Object -Last 25` 截断，geometry 5 条未显示，但几何测试未被 C1-A 改动，前次完整运行 5 passed。 |
| 3-cycle metrics smoke | `python scripts/e2e_test.py --cycles 3 --out target/p2c1_evidence/metrics_smoke` | 退出码 0；`METRICS_LINES 7` | 3 个 E2E 周期全通过；5 条动画 `ok=1`，1 条预期 `target_unresolved`；`daemon.log` 无渲染/超时错误。 |
| spike 构建 | `cargo build --release --offline --manifest-path experiments/p2c1-dcomp-spike/Cargo.toml` | `BUILD_EXIT=0` | 二进制生成。 |
| spike 完整套件（最新） | `python experiments/p2c1-dcomp-spike/run.py --out target/p2c1_evidence/spike`（19:49 完成） | **退出码 0**，耗时约 42s | `spike_results.json` 含 cpu/dcomp sync0/sync1/keepalive/compat/layered_probe/gpu_utilization；全部 benchmark 行 `presented=19, degenerate=1, present_failures=0, first_present_hr=S_OK, device_removed_reason=S_OK`；compat/layered_probe `ok=true`。 |
| 失败/重试与覆盖 | 开发期间存在编译错误修复、compat 测试台 z-order 修复、GPU 计数器失败、首轮 spike 后在 `run.py` 加入 keepalive 并再次覆盖 `spike_results.json` | 最终成功命令与证据如上 | 早期辅助文件（`run_summary.log`、`compat_check.json`、`dcomp_check.jsonl`、`keepalive_check.jsonl`）仍存在且数值与最新结果不一致，需区分使用。 |

---

## 六、问题分级汇总

### 高（进入 C2 前必须解决或明确处理）

1. **C1B-1**：DComp 基准 mesh `canvas_origin=[0,0]`，未按 `canvas.left=41/top=125` 平移，CPU/DComp 渲染负载不同，稳态性能对比无效。修复并复测后才能作为 C2 Go 依据。
2. **C1B-2**：DXGI `CurrentUsage` 归零不等于全部 GPU 资源释放；fresh device 每轮 private 约 +4.5MB、keepalive 每轮约 +4–5MB，进程资源未回到基线。C2 必须实测 daemon 空闲释放与内存定位。
3. **C2 前置**：设备生命周期策略未定。每动画创建设备 190–294ms 不可接受；持久设备常驻约 22MB+ GPU 与 P0 空闲 0 GPU 冲突。必须按 §4.2 方案 B 做 TTL 实测与预算决策，否则不进入 C2。

### 中

1. **C1A-1**：C1 报告 §2.3 分组样本数标签反了（实际 minimize n=2、restore n=3），需修正报告。
2. **C1B-3**：设备丢失/Present 失败/Resize/回退未实现或未测试。
3. **C1B-4**：DComp 稳态数值是 CPU 提交耗时，Present 未独立打点，未测 GPU 完成/上屏延迟。
4. **C1B-5**：GPU 利用率计数器不可用，GPU 占用证据缺失。
5. **C1B-7**：证据混用、`run.py` 抗失败/覆盖机制不足。
6. **C1A-2/3**：CSV 失败行缺新列、旧 CSV 复用表头不更新。

### 低

1. **C1B-6**：compat `ok` 判定覆盖不全、`mode1_visible_after_commit` 语义易误读、layered 失败返回 `ok:true`。
2. **C1B-8**：运行时 `D3DCompile` 约 4–5ms，应预编译。
3. **C1B-9**：多帧 backbuffer/RTV 内容未逐帧像素验证。
4. **C1B-10**：单机单卡、5 轮、合成 20 帧循环，外推有限。

---

## 七、最终结论与 C2 放行条件

### 7.1 冻结结论

- **C1-A：CONDITIONAL PASS**。实现正确、证据有效、旧消费者兼容；C1 报告样本数标签与 CSV 元数据需修正，不改变指标结论。
- **C1-B：CONDITIONAL PASS**。兼容性、创建/释放顺序、设备冷启动、显存计数行为有实测证据；但基准 `canvas_origin` 缺陷使性能对比不可直接采信，资源释放结论被高估，设备丢失/回退/Resize 缺失。
- **P2-C1 总体：CONDITIONAL PASS**。可冻结为“C1-A 指标基线 + C1-B 兼容性基线”，但 **C1-B 的 CPU/DComp 稳态性能对比数据不得直接作为 C2 Go 依据**；C2 放行前必须满足下述条件。

### 7.2 C2 放行条件（全部满足才可进入 C2）

1. **修复并复测 C1-B 基准**：将 `canvas_origin` 改为 `[canvas.left, canvas.top]`（或顶点写入时减去 canvas 原点），重跑 CPU 基线与 DComp 基准，确认同画布/同网格/同渲染负载；只保留修复后的对比数据。
2. **修正 C1 报告**：minimize n=2、restore n=3；CSV 失败行/旧表头策略明确或补全。
3. **设备生命周期决策落地**：采用“持久设备 + 空闲 TTL + worker 单线程拥有 + 预编译着色器 + 设备丢失重建 + CPU 回退”；TTL 由实测间隔分布与 P0 预算决定，不凭直觉写死；完成 TTL 扫描与空态预算验证。
4. **资源释放验证**：在 daemon 中验证动画结束/TTL 释放后 GPU 显存、DXGI 计数、进程 private/WS/handles/GDI/USER 是否回到 P0 基线；定位并消除或明确记录 private 增长。
5. **设备与回退**：实现并故障注入验证 `DEVICE_REMOVED/HUNG`、Present 失败、Resize、创建失败；动画中安全结束并完成 uncloak/done，回退 CPU layered。
6. **真实端到端**：真实 Hook/daemon/真实目标窗口的 minimize/restore 端到端；验证首帧事件、uncloak 握手、150ms 超时、覆盖时序不变。
7. **性能证据补全**：可靠测量 GPU 利用率（弃用失效的 `Get-Counter`）；测量 DComp GPU 完成/上屏延迟或明确记录未测；区分 CPU 提交耗时与端到端帧耗时。
8. **稳定性/长稳态**：至少覆盖 P0 长稳态要求所需的动画次数/时长，验证无单调内存/句柄增长。
9. **保护边界**：Hook、IPC、事件名、`SnapshotHeader`、cloak 握手、动画算法不变；CPU 回退保留；正式窗口创建参数仅按 C2 设计调整（DComp 用 `WS_EX_NOREDIRECTIONBITMAP`，CPU 回退保留 `WS_EX_LAYERED`）。

---

## 八、工作区改动清单

### 修改的已有文件

| 文件 | 本次阶段涉及改动 | 备注 |
| :--- | :--- | :--- |
| `crates/daemon/src/render.rs` | C1-A 指标字段、逐帧拆分、teardown 统计 | 未改光栅/窗口/事件/收尾行为 |
| `crates/daemon/src/daemon.rs` | C1-A CSV 列与 `ANIM` 日志追加 | 同时含 P2-B 既有改动，均未动 |
| `crates/daemon/src/uia.rs` | 无 C1 改动，保留 P2-B | 冻结保护 |
| `crates/hook/src/lib.rs` | 无 C1 改动，保留 P2-A | 冻结保护 |

### 新增/未跟踪

- `docs/P2_A_MINIMIZE_LATENCY_REPORT.md`（P2-A）
- `docs/P2_B_TASKBAR_TARGETING_REPORT.md`（P2-B）
- `docs/P2_C_GPU_RENDER_DIAGNOSIS.md`（P2-C 诊断）
- `docs/P2_C_GPU_FEASIBILITY_REVIEW.md`（P2-C 可行性）
- `docs/P2_C1_RENDER_BASELINE_AND_DCOMP_SPIKE.md`（C1 报告）
- `experiments/p2c1-dcomp-spike/`：`Cargo.toml`、`Cargo.lock`、`run.py`、`src/main.rs`、`src/util.rs`、`src/cpu.rs`、`src/dcomp.rs`
- `docs/P2_C1_FREEZE_REVIEW.md`（本报告）

### 证据（未纳入 Git）

- `target/p2c1_evidence/metrics_smoke/`：`e2_metrics.csv`、`daemon.log`、`e2_results.json`、`testapp.log`
- `target/p2c1_evidence/spike/spike_results.json`（最新权威）
- `target/p2c1_evidence/`：`spike_build.log`、`run_summary.log`、`compat_check.json`、`dcomp_check.jsonl`、`keepalive_check.jsonl`（多为早期/辅助，注意与最新结果混用）

本次审核未提交、未推送、未重置、未清理、未修改产品源码。
