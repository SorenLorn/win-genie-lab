# P2-C1-B.2：DComp/GPU 资源增长根因定位与路线决策

> 阶段：P2-C1-B.2（根因定位 + 9 组对照实验 + 最小修复复测 + CPU 优化预研）　|　日期：2026-12-25　|　状态：**未提交、未推送、等待人工审核**
>
> 基线：`main`，HEAD `7b3fda9`。P2-A、P2-B、C1-A、C1-B.1 及既有报告全部保持原样。本阶段**仅修改/新增 `experiments/p2c1-dcomp-spike/` 内独立实验代码与 `target/p2c1_evidence/b2/` 证据**，未修改任何正式产品源码、Hook、协议、`SnapshotHeader`、cloak/uncloak 握手或正式渲染器，未进入 C2。依据 `docs/P2_C1_B1_FAIR_BENCHMARK_AND_RESOURCE_REVIEW.md`、`docs/P2_C1_FREEZE_REVIEW.md`、`docs/P0_PERFORMANCE_BUDGET.md`。

---

## 结论速览

| 项目 | 结论 |
| :--- | :--- |
| **资源增长是否复现** | **部分复现，形态与 B1 不同**。B1 的 fresh/full-persistent “每周期增长”在 B2 中分为三段：① 首次 D3D 初始化的 warm-up/工作集爬升（full-persistent warmup 3 周期后进入平台；10 个 measured 周期斜率仅 private +0.063MB/周期、Private WS +0.033MB/周期）；② 无 `Present`/`Flush` 的持久设备 + 反复创建/释放 MeshPipeline 路径确实稳定复现 **GPU local +4.194MB/周期、Private Bytes +4.324MB/周期**（与 1207×841×4≈4.06MB 纹理规模吻合）；③ 持久设备 + 无 `Present` 的 DComp 对象树每周期 **+2 句柄**，但进程内存/GPU 不变。 |
| **已定位根因** | ① **MeshPipeline 资源延迟释放**：`pipeline-persistent` 中 `drop(mp)` 前后 GPU local/Private Bytes 完全相同，直到 device 销毁才归零；最小修复 `core.context.Flush()` 后 GPU local 斜率 **4.194 → 0.000MB/周期**、Private Bytes **4.324 → 0.106MB/周期**，固定高水位 19.512MB local / 4.879MB nonlocal 不再累积。说明 D3D11 命令队列未提交/未 Flush 导致延迟销毁，**不是 COM 智能指针引用泄漏**（对象创建/销毁计数全部 13/13 平衡）。② **DComp/swapchain 句柄延迟释放**：`dcomp-tree-persistent` 每周期 +2 句柄（319→337），device 销毁后一次性释放（337→221）；带 Present 的 `full-persistent` 句柄 356→358 稳定，`pipeline-keep-submit` 247 帧提交全部指标平坦 → 渲染路径不累积。③ **固定 D3D 运行时残留**：任何 GPU 变体销毁 device 后 30s 空闲，GPU 仍为 0/0，但进程 Private Bytes 11.8–13.7MB、Private WS 6.4–8.8MB、总 WS 22.4–26.6MB、句柄 212–220、线程 7（D3D 前基线：private 5.43MB / PWS 4.2MB / WS 11.4MB / 句柄 96 / 线程 4；probe 后 122 句柄）。这部分是运行时/驱动全局残留，**不会随空闲继续回落**。 |
| **未定位根因** | `~10s` 空闲时 Private Bytes/WS 出现明显阶跃回落（例如 full-persistent private 43.9→13.6MB、PWS 13.8→8.8MB；pipeline-fresh private 69.8→12.9MB、PWS 24.3→8.1MB），但未确认是 Windows 工作集裁剪、CRT/堆分配器保留还是 D3D 驱动延迟清理；未做 ETW/堆分析/句柄类型细分。 |
| **是否存在真正泄漏** | **未发现渲染路径的不可回收/无界泄漏**：全部变体对象创建=销毁（13/13 或 1/1）；`pipeline-keep-submit` 247 帧、`full-persistent` 10 周期（Present 路径）GPU/WS/句柄/线程平坦；空程序同样采样与日志完全平坦。存在**路径依赖的延迟释放**（无 Present/Flush 的 pipeline/swapchain 资源）和**一次性运行时残留**（句柄 +~97、线程 +3、Private Bytes/WS 高于 D3D 前基线）。 |
| **生命周期路线** | A（每动画 fresh）：首次/每次首帧墙钟约 232–324ms（B1 数据），不可接受；30s 空闲后内存绝对量可回落但 relative T_release/句柄失败。B（持久设备+TTL）：保活期间持有 GPU 22.09MB + 进程 PWS 20.5–20.8MB / 句柄 356–358，违反 P0 空闲 GPU/内存/句柄；TTL 无真实间隔分布依据；drop 后仍有与 A 相同的运行时残留。C（放弃常驻 GPU，继续 CPU 优化）：CPU 路径符合 P0 空闲特征（private 5.46→5.49MB、句柄 99→101、GPU 0），且微基准显示 ~12–23% 光栅优化空间。**建议路线 C**。 |
| **P0 合规** | **FAIL（GPU 路线）**：即使 device 销毁 + 30s 空闲，句柄 212–220 > 120、线程 7 > 6、Private Bytes/WS 相对动画前基线 +6.4~8.2MB/+2.2~4.6MB（超过 T_release +2MB）；保活路径空闲 GPU 非 0 且 PWS 20.5–20.8 >15MB。绝对量 PWS 6.4–8.8MB、Private 11.8–13.7MB、WS 22.4–26.6MB 在 30s 空闲时低于 P0 绝对上限，但 10 分钟/10,000 周期未测。 |
| **最终决定** | **NO-GO：正式终止当前 C2 GPU 集成计划**；保留 Spike，不再开展同类 GPU 生命周期实验。**路线 C（CPU 优化）继续**，本阶段只做分析与可量化微基准，未改正式渲染器。 |

---

## 一、工作区保护、指标口径与执行记录

### 1.1 Git 与文件范围

- `HEAD 7b3fda9`、分支 `main`；`git status` 仅既有 P2-A/P2-B/C1-A 四个产品文件修改与既有/新增未跟踪报告，无本轮产品源码改动。
- 本阶段 `experiments/p2c1-dcomp-spike/` 内变更：
  - 修改：`Cargo.toml`（仅实验 crate 增加 `Win32_System_Diagnostics_ToolHelp` feature）、`src/util.rs`（`ProcMetrics` 改用 `PROCESS_MEMORY_COUNTERS_EX2`，新增 `private_ws_mb/shared_commit_mb/threads`；新增 `thread_count()`）、`src/main.rs`（`rootcause`、`cpu-micro` 模式与 `--warmup`）、`src/lifecycle.rs`（`run_frames` 改为 `pub(crate)`）。
  - 新增：`src/rootcause.rs`、`src/cpumicro.rs`、`run_b2.py`。
- 证据目录：`target/p2c1_evidence/b2/`（`b2_results.json`、`rootcause_*.jsonl`、`gpu_proc_mem_*.csv`、`cpu_micro.json`）。
- 未 commit/push/reset/checkout/stash/clean；无残留 spike/daemon 进程。

### 1.2 指标 API 与单位（严格区分，无法获取标记 unavailable/null）

| 字段 | API / 来源 | 定义与单位 |
| :--- | :--- | :--- |
| `private_mb` | `GetProcessMemoryInfo` + `PROCESS_MEMORY_COUNTERS_EX2.PrivateUsage` | 进程私有提交（**Private Bytes/Commit**），MiB；不是任务管理器“内存”口径 |
| `private_ws_mb` | 同上 `EX2.PrivateWorkingSetSize` | **Private Working Set（任务管理器“内存”口径）**，MiB；本次 EX2 有效（>0） |
| `ws_mb` | 同上 `WorkingSetSize` | 总 Working Set（含共享页），MiB |
| `shared_commit_mb` | 同上 `SharedCommitUsage` | 共享提交，MiB |
| `handles` | `GetProcessHandleCount` | 进程句柄数，个 |
| `gdi` / `user` | `GetGuiResources(GR_GDIOBJECTS / GR_USEROBJECTS)` | GDI/USER 对象数，个 |
| `threads` | `CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD)` + `Thread32First/Next` 按 owner PID 过滤 | 进程线程数，个（Toolhelp 采样本身约 0.1s/次） |
| `gpu_local_mb` / `gpu_nonlocal_mb` | `IDXGIAdapter3::QueryVideoMemoryInfo(CurrentUsage, LOCAL/NON_LOCAL)`，绑定设备适配器 LUID（NVIDIA GeForce RTX 3060 Laptop GPU，`luid_0x00000000_0x0000db44`） | DXGI 进程侧视频内存账户 CurrentUsage，MiB；`empty` 组不创建 GPU probe → `null`（unavailable） |
| 外部 `Dedicated/Shared` | PowerShell `Get-Counter '\GPU Process Memory(*)\Dedicated Usage' / 'Shared Usage'` 按 PID 过滤（`gpu_proc_mem_sampler.ps1`） | 独立进程 GPU 内存计数器；实际有效采样间隔中位数约 **1.29s**（非脚本设定 250ms，`Get-Counter` 调用本身约 1.2s）；偶发 invalid data 被跳过；`empty` 无匹配实例 → 无 CSV（unavailable） |
| 对象计数 | 实验 wrapper 在 create/destroy 调用点显式计数 | `devices/swapchains/rtvs/dcomp_devices/dcomp_targets/dcomp_visuals/ghosts/pipelines/core_trees` created/destroyed；`frame_submits`。`core_tree` = ghost+device+swapchain+RTV+DComp device/target/visual（fresh）或 ghost+swapchain+RTV+DComp device/target/visual（reuse）。 |

### 1.3 对照协议

- 每个变体独立进程；所有变体（除 `empty`）先记录 **baseline（D3D/DXGI 前）**，再创建 `GpuMemProbe` 记录 **after_probe**，再执行 **warmup 3 周期**、**measured 10 周期**（每周期采样 `after_create`、可选 `after_frames`、`after_destroy`/`after_round`），最后销毁全部资源并做 **30s 空闲观察**（t=1,2,5,10,15,20,25,30s）。
- `empty` 组执行完全相同的采样与日志循环（3 warmup + 10 measured），但不创建任何 D3D/DXGI 对象，用于校验采样器/日志/CSV 自身是否持续分配。
- 输入/画布与 B1 一致：`src=1207×841`、`tiles=24`、`frames=20`、`canvas=(41,125) 1393×936`；`full-persistent` 与 `pipeline-keep-submit` 用 `draw_mesh/frames` 20 帧（19 呈现 + 1 退化）。
- 变体定义：
  1. `empty`：仅采样/日志循环。
  2. `device-fresh`：每周期 `D3D11CreateDevice`+context，随后 drop。
  3. `dcomp-tree-fresh`：每周期 fresh device + ghost + swapchain + RTV + DComp device/target/visual + Commit，随后按逆序销毁。
  4. `dcomp-tree-persistent`：全程保留一个 device；每周期创建/销毁完整 DComp 对象树；结束时 drop device。
  5. `pipeline-fresh`：每周期 fresh device + 完整 DComp 树 + `create_mesh_pipeline`（编译 shader、上传 1207×841 纹理、创建 buffers），随后 drop pipeline + 销毁树/device（不渲染）。
  6. `pipeline-persistent`：保留 1 个 device + 1 个 DComp 树；**仅**每周期创建/销毁 `MeshPipeline`；结束时销毁全部。
  7. `pipeline-persistent-flush`（最小修复）：与 6 相同，但在 `drop(mp)` 后调用 `core.context.Flush()`。
  8. `pipeline-keep-submit`：保留 1 个 device+树+pipeline；warmup 3 + measured 10 轮，每轮调用 `run_frames` 20 帧并 Present（共 247 个呈现帧）；最后销毁全部。
  9. `full-persistent`：保留 1 个 device；每周期创建 DComp 树 + pipeline，渲染 20 帧/Present 后销毁树+pipeline；10 measured 共 190 个呈现帧；结束时 drop device。

### 1.4 命令与退出码

| 步骤 | 命令 | 退出码 | 结果 |
| :--- | :--- | :--- | :--- |
| 构建 spike（B2 首版） | `cargo build --release --offline --manifest-path experiments/p2c1-dcomp-spike/Cargo.toml` | 0 | 通过（新增 ToolHelp feature，37s） |
| 构建 spike（flush+微基准） | 同上 | 首次 **1**（9 处 E0596 `stat_json` 可变借用），修复后 **0** | 最终 `Finished release profile in 5.03s` |
| B2 主运行（8 组） | `python experiments/p2c1-dcomp-spike/run_b2.py --out target/p2c1_evidence/b2` | **0** | 4m56s；8 个变体进程均 `returncode=0`，bad_lines=0 |
| 最小修复复测 | `python experiments/p2c1-dcomp-spike/run_b2.py --variants pipeline-persistent-flush --merge --out target/p2c1_evidence/b2` | **0** | 变体进程 `returncode=0` |
| CPU 微基准 | `p2c1-spike.exe --mode cpu-micro --frames 20 --tiles 24 --src-w 1207 --src-h 841` | **0** | `target/p2c1_evidence/b2/cpu_micro.json` |
| 脚本语法 | `python -m py_compile experiments/p2c1-dcomp-spike/run_b2.py` | 0 | 通过 |
| 结果后处理 | 修正 `empty` measured 解析（`after_cycle`）并并入 `cpu_micro` 到 `b2_results.json` | 0 | 9 变体 + `cpu_micro` 均完整 |

---

## 二、静态代码审计（AddRef/Release、生命周期、采样器）

### 2.1 COM / D3D11 / DComp 所有权

- Spike 使用 `windows` crate 的 COM 智能指针（`ID3D11Device`/`Context`/`Texture2D`/`Buffer`/`IDXGISwapChain1`/`IDCompositionDevice`/`Target`/`Visual` 等），所有接口均以 `Option<T>` 接收后转为拥有所有权的智能指针；无手写 `AddRef`/`Release`，无裸 COM 指针跨函数转交。
- `MeshPipeline` 字段全部为 COM 智能指针（shader/layout/rasterizer/vbuf/ibuf/cbuffer/texture/srv）；`drop(mp)` 时按字段逐个 Release；`create_mesh_pipeline` 每条 `?` 失败路径的局部资源自动 Drop；`update_mesh_vertices` 的 `Map` 后无提前返回，`Unmap` 必然执行；`bind_mesh_state` 中的 `vbuf/cbuffer/srv.clone()` 仅为调用参数临时，调用结束即 Drop；`render_mesh` 的 `rtv.clone()` 同理。
- `shutdown_gpu_core` 显式顺序：`target.SetRoot(None)` → `dcomp.Commit()` → `context.ClearState()` → drop `rtv` → `visual` → `target` → `dcomp` → `swapchain` → `context` → `device` → `adapter` → `DestroyWindow(ghost)`；与 B1 一致，未发现提前/重复关闭。`create_noredir_ghost` 使用系统 `STATIC` 类，无每周期 `RegisterClass`/`UnregisterClass`；无自建事件对象。
- 对象计数全部平衡：`device-fresh` 13/13、`dcomp-tree-fresh` 各对象 13/13、`pipeline-fresh` 各对象+pipeline 13/13、`pipeline-persistent` device/core 1/1 + pipeline 13/13、`pipeline-persistent-flush` 同、`pipeline-keep-submit` 各对象 1/1、`full-persistent` device 1/1 + 树/pipeline 13/13。**未发现 wrapper/对象创建销毁计数不平衡**。

### 2.2 采样器 / 日志 / 缓冲区是否自身增长

`empty` 组使用相同每周期采样（含 `GetProcessMemoryInfo EX2`、`GetProcessHandleCount`、`GetGuiResources`、Toolhelp 线程枚举）与 JSONL 输出，结果完全平坦：

- baseline：private 5.426MB / PWS 4.219MB / WS 11.379MB / 句柄 96 / 线程 4；
- 10 个 measured 周期（每周期 sleep 30ms + 采样）：private 5.426、PWS 4.219、WS 11.512、句柄 96 全程不变，斜率 0；
- 30s 空闲：private 5.348、PWS 4.184、WS 11.477、句柄 96（线程从 4 降 1，说明启动期 3 个系统/运行时线程退出）。

因此实验程序的采样器、格式化日志、JSONL 输出和进程内缓存不是增长来源；外部 PowerShell 采样器运行在独立进程，也不占目标进程资源。

### 2.3 驱动延迟释放 / 缓存 vs 真正泄漏的判别

关键判据来自对照组：
- `pipeline-persistent` 中 `after_create` 与 `after_destroy` 数值**完全相同**（GPU local 与 Private Bytes 均如此），说明对象 Release 后资源未即时回收；`Flush()` 后不再线性增长 → 属于 D3D11 命令队列/延迟销毁路径，而非引用未释放。
- `dcomp-tree-persistent` 中每周期句柄 +2，`drop(device)` 后一次性全释放；带 Present 的 `full-persistent` 句柄平坦 → 属于 DComp/DXGI per-swapchain 句柄延迟到 Present/设备销毁才释放。
- 多数组在停止后出现 **~10s 阶跃回落**（private 与 WS 同步下降，GPU 早已 0/0）→ 说明运行期增长中相当部分是可回收工作集/堆/驱动延迟内存，而非永久泄漏。
- 但也有不可回收的一次性残留：任何 D3D 变体销毁 device + 30s 空闲后仍保留约 100 个句柄、3 个额外线程与高于 D3D 前基线的 Private Bytes/WS。

---

## 三、九组对照实验原始数据

### 3.1 内存 / Private WS / 句柄 / 线程汇总

单位：MB（private/PWS/WS），句柄与线程为个。`first/last` 为 10 个 measured 周期结束状态的首次/末次；`slope` 为 (last-first)/(n-1)。`baseline` 为 D3D/DXGI 前；`after_probe` 为创建 `GpuMemProbe` 后（`empty` 无 probe，`null`）；`persistent_init` 为持久 device+core 建立后；`idle30` 为最终销毁后 30s。

| 变体 | baseline priv/PWS/WS/h/thr | after_probe priv/PWS/WS/h | persistent_init | measured first → last（priv / PWS / WS / h / thr） | slope（priv/PWS/WS/h/thr 每周期） | idle30 priv/PWS/WS/h/thr |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| `empty` | 5.426 / 4.219 / 11.379 / 96 / 4 | — | — | 5.426 / 4.219 / 11.512 / 96 / 4（10 周期恒定） | 0 / 0 / 0 / 0 / 0 | 5.348 / 4.184 / 11.477 / 96 / 1 |
| `device-fresh` | 5.438 / 4.234 / 11.395 / 96 / 4 | 5.938 / 4.441 / 13.809 / 122 | — | 23.113 / 9.375 / 24.500 / 214 / 5 → 26.355 / 9.406 / 24.574 / 214 / 6 | +0.360 / +0.003 / +0.008 / 0 / +0.111 | 12.945 / 7.262 / 22.434 / 212 / 7 |
| `dcomp-tree-fresh` | 5.434 / 4.211 / 11.371 / 96 / 4 | 5.941 / 4.418 / 13.785 / 122 | — | 23.016 / 9.551 / 25.672 / 221 / 5 → 26.844 / 10.844 / 26.996 / 221 / 6 | +0.425 / +0.144 / +0.147 / 0 / +0.111 | 12.980 / 7.070 / 23.227 / 219 / 7 |
| `dcomp-tree-persistent` | 5.438 / 4.254 / 11.414 / 96 / 4 | 5.949 / 4.465 / 13.832 / 122 | 54.832 / 12.949 / 39.312 / 303 / 14 | 55.109 / 13.102 / 40.562 / 319 / 14 → 55.176 / 13.184 / 40.645 / 337 / 14 | +0.007 / +0.009 / +0.009 / **+2.000** / 0 | 11.910 / 6.445 / 22.555 / 219 / 7 |
| `pipeline-fresh` | 5.430 / 4.203 / 11.363 / 96 / 4 | 5.938 / 4.414 / 13.781 / 122 | — | 43.699 / 16.918 / 34.535 / 221 / 5 → 69.824 / 24.301 / 41.953 / 221 / 6 | +2.903 / **+0.820** / +0.824 / 0 / +0.111 | 12.906 / 8.074 / 25.730 / 219 / 7 |
| `pipeline-persistent` | 5.426 / 4.191 / 11.352 / 96 / 4 | 5.938 / 4.406 / 13.773 / 122 | 55.621 / 12.887 / 40.211 / 317 / 14 | 81.875 / 23.086 / 52.332 / 329 / 18 → 120.789 / 24.066 / 53.312 / 329 / 18 | **+4.324** / +0.109 / +0.109 / 0 / 0 | 12.609 / 7.766 / 25.367 / 219 / 7 |
| `pipeline-persistent-flush`（最小修复） | 5.441 / 4.223 / 11.391 / 96 / 4 | 5.953 / 4.438 / 13.789 / 122 | 54.621 / 12.988 / 40.301 / 317 / 14 | 72.152 / 18.480 / 47.777 / 336 / 19 → 73.102 / 19.293 / 48.590 / 336 / 19 | **+0.106** / +0.090 / +0.090 / 0 / 0 | 12.227 / 7.359 / 24.957 / 219 / 7 |
| `pipeline-keep-submit` | 5.422 / 4.203 / 11.363 / 96 / 4 | 5.930 / 4.418 / 13.785 / 122 | setup：64.141 / 18.281 / 47.535 / 329 / 18 | 64.816 / 19.117 / 49.195 / 356 / 24 → 64.805 / 19.168 / 49.250 / 358 / 25 | −0.001 / +0.006 / +0.006 / +0.222 / +0.111 | 12.211 / 7.328 / 25.094 / 220 / 7 |
| `full-persistent` | 5.430 / 4.211 / 11.371 / 96 / 4 | 5.941 / 4.426 / 13.793 / 122 | 54.656 / 12.809 / 39.172 / 303 / 14 | 78.449 / 20.469 / 50.680 / 356 / 24 → 79.012 / 20.770 / 50.992 / 358 / 25 | +0.063 / +0.033 / +0.035 / +0.222 / +0.111 | 13.660 / 8.844 / 26.625 / 220 / 7 |

> `idle30` 中 `device-fresh`/`dcomp-tree-fresh`/`pipeline-fresh` 相对 pre-probe baseline 的句柄增量为 +116~+123；相对 `after_probe`（122）为 +90~+98。GDI 全组 0，USER 空闲 1（持久 core 活跃时 2–6，销毁后回 1）。

### 3.2 GPU 内存与对象计数汇总

| 变体 | measured 期间 GPU local/nonlocal（MB） | GPU slope /cycle | 外部 sampler Dedicated/Shared max（MB） | 对象创建/销毁计数（最终） | frame_submits |
| :--- | :--- | :--- | :--- | :--- | ---: |
| `empty` | unavailable（null） | — | unavailable（无实例/无 CSV） | 0/0 | 0 |
| `device-fresh` | after_create 6.852/0.723；after_destroy 0/0 | 0 / 0 | 8.055 / 0.723（27 样本，首个峰值后 0） | devices 13/13 | 0 |
| `dcomp-tree-fresh` | after_create 6.852/0.723；after_destroy 0/0 | 0 / 0 | 1.176 / 0.285（28 样本，稀疏） | devices/swapchains/RTVs/dcomp_dev/target/visual/ghosts/core 13/13 | 0 |
| `dcomp-tree-persistent` | persistent/cleanup 6.852/0.723；最终 drop 后 0/0 | 0 / 0 | 8.055 / 0.723（24 样本，仅抓到初始化瞬时） | devices 1/1；其余各 13/13 | 0 |
| `pipeline-fresh` | after_create 11.047/4.613；after_destroy 0/0 | 0 / 0 | 12.270 / 4.613（27 样本） | 全部 13/13（含 pipelines） | 0 |
| `pipeline-persistent` | after_create=after_destroy：c0 23.656/8.879 → c9 61.406/8.879 | **+4.194** / 0 | 45.918 / 8.879（24 样本，稀疏） | devices/core 1/1；pipelines 13/13 | 0 |
| `pipeline-persistent-flush` | after_create=after_destroy：全部恒定 19.512/4.879 | **0 / 0** | 20.746 / 4.879（25 样本） | devices/core 1/1；pipelines 13/13 | 0 |
| `pipeline-keep-submit` | setup 11.047/4.613；每轮 22.078/1.102 恒定 | 0 / 0 | 23.301 / 1.102（27 样本） | 全部 1/1 | 247 |
| `full-persistent` | after_create 26.277/4.848–4.973；after_frames/after_destroy 22.090/2.473–2.848 | 0 / 0 | 23.328 / 4.348（28 样本） | device 1/1；树/pipelines 各 13/13 | 190 |

逐周期关键序列（measured c0→c9）：

- `pipeline-persistent` after_destroy GPU local：`23.656, 27.844, 32.031, 36.219, 40.469, 44.656, 48.844, 53.031, 57.219, 61.406`；nonlocal 恒 8.879；Private Bytes：`81.875 → 120.789`；after_create 与 after_destroy 每个周期完全相同（如 c1 两者均 86.070/27.844）。
- `pipeline-persistent-flush` after_destroy GPU local：10 周期全部 `19.512`；nonlocal 全部 `4.879`；Private Bytes `72.152 → 73.102`；after_create 与 after_destroy 每周期亦相同（`Flush` 后不再累积，保持固定高水位）。
- `dcomp-tree-persistent` after_destroy 句柄：`319, 321, 323, 325, 327, 329, 331, 333, 335, 337`（每周期 +2）；最终 drop device 后 `after_cleanup` 句柄 221、GPU 0/0、private 21.363/PWS 7.270。
- `pipeline-fresh` after_destroy（private/PWS）：c0 43.699/16.918 → c9 69.824/24.301；GPU 每次 after_destroy 均 0/0；after_create GPU 恒 11.047/4.613。
- `full-persistent` warmup after_destroy private：64.520 → 69.203 → 73.988（爬升）；measured after_destroy：78.449, 82.523, 83.043, 83.242, 79.051, 79.336, 79.602, 79.605, 79.531, 79.012（进入平台）。GPU after_destroy：22.078/0.957 → 22.090/2.848，全程平台。

### 3.3 30 秒空闲回收（每次最终销毁/device drop 后）

所有非空变体在最终销毁后 GPU CurrentUsage 立即为 0/0；进程内存在 t=1–5s 仍维持较高，t=10s 出现阶跃回落，之后至 30s 基本稳定。下表为 `private / PWS / WS / 句柄`（MB / 个）：

| 变体 | t=1s | t=2s | t=5s | t=10s | t=30s | 30s 线程 |
| :--- | :--- | :--- | :--- | :--- | :--- | ---: |
| `empty` | 5.426/4.219/11.512/96 | 5.426/4.219/11.512/96 | 5.426/4.219/11.512/96 | 5.445/4.238/11.531/96 | 5.348/4.184/11.477/96 | 1 |
| `device-fresh` | 26.328/9.035/24.203/214 | 26.160/9.035/24.203/214 | 25.910/9.035/24.203/214 | 12.875/7.242/22.410/214 | 12.945/7.262/22.434/212 | 7 |
| `dcomp-tree-fresh` | 26.793/10.793/26.945/221 | 26.723/10.723/26.875/221 | 26.672/9.633/25.785/221 | 12.812/7.051/23.203/221 | 12.980/7.070/23.227/219 | 7 |
| `dcomp-tree-persistent` | 21.363/7.270/23.371/221 | 21.363/7.270/23.371/221 | 21.395/7.289/23.395/221 | 11.824/6.426/22.531/221 | 11.910/6.445/22.555/219 | 7 |
| `pipeline-fresh` | 65.633/24.301/41.953/221 | 52.941/23.949/41.602/221 | 27.535/20.430/38.082/221 | 12.879/8.055/25.707/221 | 12.906/8.074/25.730/219 | 7 |
| `pipeline-persistent` | 85.578/16.734/34.328/221 | 85.613/16.754/34.352/221 | 31.066/16.754/34.352/221 | 12.473/7.746/25.344/221 | 12.609/7.766/25.367/219 | 7 |
| `pipeline-persistent-flush` | 37.809/12.176/29.766/221 | 37.809/12.176/29.766/221 | 25.281/12.223/29.816/221 | 12.062/7.340/24.934/221 | 12.227/7.359/24.957/219 | 7 |
| `pipeline-keep-submit` | 29.742/12.156/29.918/222 | 26.086/8.500/26.262/222 | 21.887/8.500/26.262/222 | 12.047/7.309/25.070/222 | 12.211/7.328/25.094/220 | 7 |
| `full-persistent` | 39.668/13.828/31.605/222 | 35.473/13.828/31.605/222 | 25.996/13.797/31.574/222 | 13.562/8.824/26.602/222 | 13.660/8.844/26.625/220 | 7 |

> 30s 空闲稳定残留相对 D3D 前 baseline：Private Bytes +6.4~8.2MB、PWS +2.2~4.6MB、WS +11.1~15.3MB、句柄 +116~124（相对 after_probe 句柄 +90~98）、线程 +3；GPU 0/0。10s 内没有回到动画前基线 +2MB 内。`t=10s` 阶跃在未执行任何 D3D 操作的 `empty` 组不出现，说明与 D3D/驱动/堆内存有关，但具体机制未定位。

---

## 四、根因定位结论

### 4.1 已定位：MeshPipeline 延迟释放（可被 Flush 消除）

- **最小复现**：`pipeline-persistent`（持久 device + 持久 core 树，仅每周期 `create_mesh_pipeline`/`drop`，不绑定、不渲染、不 Present）稳定复现 GPU local +4.194MB/周期、Private Bytes +4.324MB/周期、nonlocal 固定 8.879MB。单周期资源约等于源纹理 `1207×841×4 = 4,060,348 bytes = 4.06MB` + 少量 shader/buffer；`drop(mp)` 前后 GPU local 与 Private Bytes 完全相同（如 c1：after_create 86.070/27.844，after_destroy 86.070/27.844），说明 COM 释放已执行但 D3D11 驱动/运行时未回收分配。
- **最小修复**：`pipeline-persistent-flush` 在 `drop(mp)` 后调用 `core.context.Flush()`：
  - GPU local 从 +4.194MB/周期变为 **0.000MB/周期**（10 周期恒定 19.512MB）；nonlocal 恒定 4.879MB；
  - Private Bytes 从 +4.324 变为 **+0.106MB/周期**（72.152→73.102，噪声范围）；PWS 从 +0.109 变为 +0.090MB/周期；
  - 句柄 0 增长、线程 0 增长；GPU 仍存在固定高水位（19.512 local / 4.879 nonlocal），高于 core-only 的 6.852/0.723，说明释放后的内存进入 D3D 驱动的可复用池/高水位而非完全归还 DXGI 账户；但**不再累积**。
- **判定**：`pipeline-persistent` 的增长是“新创建的纹理/缓冲区提交在 D3D11 命令队列中，Release 后需等队列 Flush 才完成延迟销毁”导致的路径依赖现象，**不是 COM 引用泄漏或每动画永久泄漏**。真实渲染路径每帧 Present 等价于持续提交；对照实验证实 `pipeline-keep-submit`（247 帧 Present）与 `full-persistent`（190 帧 Present）GPU local 稳定在 22.078–22.090MB 平台、进程内存/句柄/线程全部平坦。

### 4.2 已定位：持久设备下 DComp 对象树句柄 +2/周期（带 Present 不累积）

- `dcomp-tree-persistent`（持久 device、每周期 ghost+swapchain+RTV+DComp device/target/visual+Commit+逆序销毁，不 Present）句柄 319→337（+2/周期），而 Private Bytes/PWS/WS/GPU local 全平坦；最终 `drop(pd)` 后句柄 337→221（一次性释放）。
- `dcomp-tree-fresh`（每周期同时销毁 device）句柄恒 221，无累积；`full-persistent`（每周期 Present）句柄 356→358（10 周期仅 +2，属于噪声/单个延迟项）；`pipeline-keep-submit` 247 帧句柄 356→358。
- **判定**：该 +2 句柄来自无 Present 的 swapchain/DComp 组合路径，释放依赖设备销毁或后续 Present 替换；不是每周期永久句柄泄漏。真实动画路径每周期 Present，不呈现线性句柄增长。

### 4.3 未定位：运行期主机内存增长与 ~10s 空闲回落

- `pipeline-fresh` 在每周期 fresh device + pipeline（不渲染、device 每周期销毁、GPU cleanup 0/0）下，Private Bytes 43.7→69.8MB、PWS 16.9→24.3MB（+0.82MB/周期）；`dcomp-tree-fresh` PWS +0.144MB/周期；`device-fresh` PWS +0.003MB/周期（噪声）。说明 pipeline 资源的创建/销毁会在活动期间留下主机侧工作集/提交增长，直至约 10s 空闲才大幅回落（pipeline-fresh PWS 24.3→8.07MB；private 69.8→12.9MB）。
- `full-persistent` warmup 3 周期 private 64.5→74.0MB，之后 measured 10 周期进入 78–83MB 平台，斜率仅 +0.063MB/周期；说明 B1 观察到的 64.6→79.0MB（8 周期无 warmup）主要是初始爬升/堆与驱动页面增驻，而非持续线性泄漏。
- 10s 阶跃在 `empty` 不出现；在全部 D3D 变体出现且幅度随运行期峰值大小变化，符合 Windows 工作集裁剪/堆保留/驱动延迟回收特征，但本实验未用 ETW、堆快照或 D3D Debug Layer 分离，标记为**未定位机制**。未执行人为 cache flush 来美化数据（Flush 仅用于最小修复对照）。

### 4.4 不存在“全清零”：一次性运行时残留

- 任何 D3D 变体（即使每周期 fresh device、最终销毁并在 30s 空闲后）相对 D3D 前 baseline 仍保留：
  - 句柄：device-fresh 212、tree 219、pipeline 219、persistent 219–220（pre-probe 96；after_probe 122）；
  - 线程：7（baseline 4）；
  - Private Bytes：11.8–13.7MB（baseline 5.43）；Private WS：6.4–8.8MB（baseline 4.2）；总 WS：22.4–26.6MB（baseline 11.4）；
  - GPU：0/0（device 已销毁）。
- GDI=0、USER=1 全程稳定，无 GDI/USER 泄漏；对象计数全平衡。
- 这些残留与运行时 DLL/驱动/系统线程池初始化一致（首次 device 创建后出现，destroy 不卸载 DLL，线程/句柄不随空闲减少），无法通过应用层 COM 释放消除；它们导致 P0 的句柄、线程与 T_release 相对基线阈值不达标。

---

## 五、生命周期路线比较与最终决策

| 维度 | A：每次动画 fresh device | B：持久设备 + 空闲 TTL | C：放弃常驻 GPU，CPU 路线 |
| :--- | :--- | :--- | :--- |
| 首次/冷启动 | 每次 `D3D11CreateDevice` 220–315ms；首帧墙钟 232–324ms（B1） | 首次冷启动约 279.5+24.6≈304ms；之后每动画 init 约 15ms、首帧墙钟 24.6ms（B1 keepalive） | CPU 无设备冷启动；首帧墙钟约 29ms（B1） |
| 稳态性能 | GPU 帧 p50 0.56–0.62ms / p95 0.74–0.78ms（B1） | 同左 | CPU 帧 p50 7.48ms / p95 15.74ms；微基准光栅可优化约 12–23% |
| 资源占用（活跃） | 每周期峰值 GPU 22MB；cleanup 后 GPU 0/0，但主机 PWS/commit 累积直到空闲 ~10s | 保活 GPU 22.09MB local + 2.85MB nonlocal；进程 PWS 20.5–20.8MB、Private 79MB、句柄 356–358、线程 24–25 | 无 GPU；private 5.46→5.49MB、句柄 99→101、线程稳定 |
| 销毁后 30s 空闲 | GPU 0/0；PWS 7.1–8.1、Private 12.9、WS 23.2–25.7、句柄 219、线程 7 | drop 后同 A：PWS 6.4–8.8、Private 11.8–13.7、WS 22.5–26.6、句柄 219、线程 7；TTL 期间保持 GPU/PWS/句柄高位 | GPU 0；private 5.5MB、PWS ~4.2MB、句柄 101、线程基线 |
| P0 合规 | 绝对 30s 内存值低于上限，但句柄/线程/T_release 失败；首帧延迟不可接受 | **保活期间直接违反空闲 GPU 0%、PWS≤15MB、Private≤20MB、句柄≤120**；drop 后仍 T_release 失败；TTL 无真实间隔数据 | **符合 P0 空闲特征**；仅需继续优化 CPU（无设备/显存/句柄/GDI 泄漏） |
| 决定 | 否 | 否 | **推荐路线 C**；正式终止当前 C2 GPU 集成计划，保留 Spike，不再开展同类 GPU 生命周期实验 |

**TTL 说明**：无真实最小化/恢复间隔分布、TTL 命中率、TTL 到期后再触发冷启动实测；且任何 TTL>0 在保活窗口内都持有 ~22MB GPU 与高 PWS/句柄，违反现行 P0 空闲 GPU 0%/内存预算，故不选 B、不凭主观给 TTL 数值。

---

## 六、P0 合规性核对

P0 空闲目标：稳定空闲 60s 平均 **Private Working Set ≤15MB（目标 5–10MB）**、**Private Bytes ≤20MB**、总 WS ≤40MB（参考）、**线程 ≤6**、**句柄 ≤120**、无动画 **GPU 0%**；T_release：动画结束 ≤1s 释放资源，**10s 内 Private Bytes/WS 回到动画前基线 +2MB 内**；10,000 次动画 Private Bytes 增长 <5MB、句柄/GDI/USER 无单调增长、线程稳定、无 GPU 泄漏。

| 检查项 | 实测（30s 空闲，device 已销毁） | 判定 |
| :--- | :--- | :--- |
| Private Working Set | 6.45–8.84MB（相对 baseline 4.2MB +2.19~4.63MB） | 绝对值 ≤15MB 且多数在 5–10MB 目标内；但 T_release 相对基线 +2MB **FAIL**；仅测 30s 非 10 分钟 60s 均值 |
| Private Bytes | 11.81–13.66MB（相对 baseline 5.43MB +6.38~8.23MB） | 绝对值 ≤20MB；T_release 相对 +2MB **FAIL** |
| Working Set（参考 ≤40MB） | 22.43–26.63MB（相对 baseline 11.4MB +11~15MB） | 绝对参考值通过；T_release 相对基线 **FAIL** |
| 句柄（≤120） | 212–220（相对 baseline 96 增加 +116~124；相对 after_probe 122 增加 +90~98） | **FAIL**；空闲 30s 不回收，推测为 DLL/驱动永久句柄 |
| 线程（≤6） | 7（baseline 4；30s 空闲不回落） | **FAIL**（+3 运行时线程） |
| GDI / USER | 0 / 1 | PASS |
| 空闲 GPU 0% | device drop 后 0/0；**B 方案保活期 22.09MB local + 2.85MB nonlocal** | A/C drop 后 PASS；B 保活 **FAIL** |
| T_release 10s 内回到基线 +2MB | t=10s：private 11.8–13.6（+6.4~8.2）、PWS 6.4–8.8（+2.2~4.6）、WS 22.5–26.6（+11~15）、句柄 212–222（+116~126） | **FAIL**（4 项均超阈值） |
| 动画中保活状态（B） | PWS 20.5–20.8 >15MB、Private 79MB >20MB、句柄 356–358、线程 24–25、GPU 22.09MB | **FAIL** |
| 长跑 10,000 周期 / 10 分钟空闲 | 未测；measured 10 周期（warmup 后）full-persistent 接近平坦（private +0.063/PWS +0.033/handles +0.222 per cycle），不足以证明 10k 无漂移 | 未验证 |

**P0 结论**：GPU 路线**未通过 P0**：即使 30s 空闲后绝对内存低于上限，句柄、线程、T_release 相对基线仍失败；B 方案保活期还直接违背空闲 GPU/内存/句柄预算。按用户退出条件：**本轮仍无法证明 GPU 资源能在空闲期回到 P0 预算 → 正式终止当前 C2 GPU 集成计划**。

---

## 七、CPU 路线优化预研（只读分析 + 独立微基准，未改正式渲染器）

### 7.1 现状基线（来自 C1-A/B1，CPU 路径）

- 资源：cleanup 后 private 5.463→5.485MB、句柄 99.2→101、GDI 0、GPU 无；cleanup 4.571ms；帧循环单核 CPU 平均 44.0%。
- 稳态：raster p50 6.671 / p95 14.682 / max 16.483ms；submit (ULW) p50 0.982 / p95 1.228ms；frame total p50 7.483 / p95 15.740ms；interval p50 16.448ms；刷新节拍 60Hz（`composition_refresh_hz().min(60.0)`，`render.rs:393`）。
- 首帧：`first_raster` 13.43ms、`first_dwmflush` 6.93ms、`first_total` 24.58ms、首帧墙钟 28.97ms。
- 注意：CPU 路径符合 P0 空闲预算，是路线 C 的基础；以下优化仅降低延迟/CPU，不影响窗口/cloak/协议语义。

### 7.2 微基准结果（`target/p2c1_evidence/b2/cpu_micro.json`）

条件：独立 spike `cpu-micro` 模式，镜像 `crates/daemon/src/render.rs` 逻辑，画布 `1393×936 @ (41,125)`、`src=1207×841`、`tiles=24`、`frames=20`（p=0→1 smoothstep）、5 次重复 → n=100 帧样本；QPC 计时，单位 ms/帧。输出逐字节对比基准（20 帧 × 5,215,392 字节）。

| 项目 | avg | p50 | p95 | max | 精确性（对比基准） |
| :--- | ---: | ---: | ---: | ---: | :--- |
| `warp_grid` 每帧新建 Vec | 0.023 | 0.017 | 0.041 | 0.111 | 参考 |
| `warp_grid` 复用预分配 Vec（同 `lamp_vertex` 循环） | 0.020 | 0.017 | 0.028 | 0.054 | 等价输出；仅省 ~0.003ms/帧（~0.04% 帧） |
| `dst.fill(0)` 全画布清零（5.215MB） | 0.519 | 0.498 | 0.755 | 0.807 | 参考 |
| 仅清上一帧 grid bbox（首帧仍全清） | 0.259 | 0.262 | 0.675 | 0.898 | 0 字节差异（20 帧） |
| 快照 `pixels.clone()`（4.06MB，restore 路径） | 1.060 | 1.062 | 1.354 | 1.543 | 参考（改为 move 可消除） |
| 基准 `render_frame`（全清 + 原 `raster_tri`） | 7.926 | 6.804 | 19.132 | 22.124 | 参考 |
| 仅基准光栅（无清零） | 7.392 | 6.532 | 16.760 | 19.276 | — |
| bbox 清零 + 原 `raster_tri` | 7.327 | 6.549 | 17.909 | 22.807 | 0 字节差异（20 帧） |
| **bbox 清零 + 精确预计算行边（u32 复制）** | **6.680** | **5.958** | **14.658** | **16.127** | **0 字节差异（20 帧）** |
| bbox 清零 + 系数融合近似（`a*px+b*py+c`） | 7.038 | 6.224 | 15.848 | 17.602 | **3,215 字节差异**（边缘像素），且无速度优势 → 不采用 |
| 合并对比：基准 → 精确优化 | 7.926 → 6.680（**−15.7%**） | 6.804 → 5.958（−12.4%） | 19.132 → 14.658（**−23.4%**） | — | 0 字节差异 |

微基准为独立镜像实现，非正式 daemon；p95 受 CPU 频率/调度抖动影响较大；合入前需正式 A/B 与完整回归。

### 7.3 CPU 优化候选项清单与预期收益

| 优先级 | 候选项 | 代码位置 | 现状/微基准 | 预期收益 | 风险/前置条件 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **P1** | 光栅内循环预计算行边项 + u32 像素复制（保持与原 `edge()` 完全相同的运算顺序） | `crates/daemon/src/render.rs:223-280`（`raster_tri`） | 微基准单独 −0.647ms avg（bbox 基准 7.327→6.680，−8.8%；p50 −9.0%；p95 −18.2%）；与 bbox 清零合计 avg −15.7%、p95 −23.4% | 稳态 raster p50 6.67→约 5.96ms（−0.7ms），p95 14.68→约 10.7–12ms；未计 ULW ~1ms；为 60/120Hz 留出裕量 | 需保持逐字节一致：预计算 `(py-p1.y)*dx` 与原式运算顺序一致；微基准已验证 0 差异；正式改动后跑像素对比与 C1-A 指标回归 |
| **P1** | 仅清上一帧绘制 bbox（首帧全清），替换每帧 `dst.fill(0)` 全画布 5.2MB 清零 | `render.rs:296` / `render_frame` | 全清 avg 0.519ms → bbox 清 0.259ms（−0.260ms，约 −3–4% 帧）；20 帧 0 字节差异 | 每帧省 ~0.25ms 内存带宽；与 P1 光栅优化叠加 | 需维护上一帧实际绘制/网格 bbox；若未来动画路径非单调（如乱序重绘），需清“上一次非零区域”或并集；必须保证透明区域不残留 |
| **P2** | Restore 路径消除快照 `pixels.clone()`：`FrameSource::from_snapshot` 改为消费 `Snapshot` 并 move `pixels` | `crates/daemon/src/render.rs:36-42`；`daemon.rs:392` | 4.06MB clone avg 1.060ms（p50 1.062/p95 1.354） | 每次 restore 首帧前省 ~1.06ms 与 ~4MB 峰值内存/一次拷贝 | 只影响 restore 路径；检查 `snap` 后续是否还被使用（当前仅用于构造 source，可移动） |
| **P2** | `capture_window` 像素搬运优化（row/offset=0 直接行复制；用 u32 扫描 alpha 替代逐像素 `from_le_bytes` + `to_le_bytes`） | `crates/daemon/src/capture.rs:82-131` | 未单独微基准；当前每像素边界判断+alpha+拷贝构造 `out`（raw DIB + out + FrameSource clone 共 3 份/3 次写） | 预期降低 restore 捕获耗时与峰值内存；需实测 | 必须保持 alpha 强制不透明回退、边界裁剪与输出像素完全一致；高 DPI 偏移需覆盖测试 |
| **P3** | `warp_grid` 复用缓冲（新增 `warp_grid_into` 或本地复用） | `render.rs:423`；`crates/geometry/src/lib.rs` | 0.023 → 0.020ms avg（−13%，仅 −0.003ms/帧，约 0.04%） | 收益可忽略；主要减少每帧小分配 | 会改 geometry API 或复制 `lamp_vertex` 循环；不建议优先做 |
| **P3** | 移除 teardown 的 5 次小数组合 clone（`percentile` 传 `&mut`/已排序复用） | `render.rs:574-579` | 每动画仅一次、元素 ~20 个，可忽略 | 极小 | 低风险清理，非性能重点 |
| **P3** | GDI DIB/窗口生命周期 | `render.rs:380, 566` | B1 `init_dib_ms` avg 0.124ms、`init_window_ms` 4.215ms（每动画）；DIB 销毁在 teardown | 缓存 DIB 只能省 ~0.12ms 但增加 ~5.2MB 常驻内存（违背 P0 默认零缓存策略）；复用 ghost 窗口可省 ~4ms setup 但改变窗口/cloak 生命周期语义 | 不推荐缓存 DIB；窗口复用需单独设计/验证 cloak/owner/多显示器，不与本轮混改 |
| **P3** | 帧率/刷新节奏与高刷 | `render.rs:393`（`min(60.0)`）、`render.rs:533`（`spent` 从 `rf0` 起算） | 当前上限 60Hz，120Hz P0 ≥100fps 未满足；`spent` 未计 `warp_grid`/退化扫描时间 | 解除 60 限制可支持 120Hz，但渲染帧数约翻倍；`spent` 改从 `frame_start` 或 `rf1` 计可使节拍更准 | 属行为/节奏变更，需产品确认刷新策略与 CPU 预算；不能与像素优化混为“无行为变更” |
| **P3** | `src_geom` 未使用重复构造 | `render.rs:410-412` | 每动画一次 `GeometryF::from_rect` | 微秒级，仅代码清理 | 无风险 |

### 7.4 CPU 优化预期路线

- 优先实现 **P1 光栅精确优化 + P1 bbox 清零**：微基准合计 raster avg 7.926→6.680ms（−15.7%）、p95 19.132→14.658ms（−23.4%），且 20 帧逐字节一致；若在正式 render.rs 复现，稳态 `steady_raster_ms` p50 预计由 6.67ms 降至约 5.9ms、p95 由 14.68ms 降至约 11–12ms，配合 ULW ~1ms 后帧总耗时 p50 约 6.9ms、p95 显著低于 16.7ms 帧间隔，可明显降低 60Hz 下的偶发超时/掉帧风险。
- 其次做 **P2 restore 路径去 clone**（省 ~1.06ms/次、~4MB 峰值）；`capture_window` 搬运需先加微基准再改。
- 低优先项（warp_grid 复用、percentile clone、GDI DIB）收益微小或与 P0 冲突，不投入。
- 高刷新（解除 60Hz 上限）与帧节拍修正需产品决策后单独评估。
- 本阶段未改正式 render.rs、Hook、协议或动画行为；以上均为候选清单与量化依据。

---

## 八、限制与缺失测量

1. 样本为单机（NVIDIA GeForce RTX 3060 Laptop GPU、60Hz 节拍、单一画布/分辨率/DPR），未覆盖 Intel/AMD/混合显卡/多显示器/高刷。
2. 每变体 10 个 measured 周期 + 30s 空闲，不是 10,000 周期/10 分钟/8 小时 soak；未执行长跑漂移验收。
3. `~10s` 空闲回落机制未用 ETW/堆快照/D3D11 Debug Layer 拆分；未获取句柄类型分布（`NtQueryObject`），无法确认保留句柄具体属于哪些 DLL/驱动对象；运行时残留归因为 DLL/驱动全局状态属推断（与“无操作 empty 不出现、首次 device 后出现、drop 后不回收”一致）。
4. 外部 GPU Process Memory 采样实际间隔约 1.29s，只抓到部分峰值/平台（`pipeline-persistent` 仅首个峰值 45.9MB，后续 0 是因为设备/资源已释放或采样错开）；不能替代连续 GPU 审计。
5. 微基准为独立镜像代码，基线/优化函数复制自 `render.rs`/`cpu.rs` 语义，非正式产品运行；p95 受系统调度与 CPU 频率噪声影响；正式合入前必须做 A/B 与像素/指标回归。
6. `triangle fused` 近似因 3,215 字节边缘像素差异且无速度优势被否决；若未来考虑浮点近似，需要产品接受边缘像素差异并额外验证。
7. 设备丢失/Present 失败/Resize/CPU 回退仍仅停留在设计，本阶段未实现或验证（且按退出条件 GPU 路线已终止，不再开展同类 GPU 生命周期实验）。
8. 采样本身（Toolhelp 线程枚举约 0.1s/次）拉长了检查周期间隔，但 `empty` 对照证明不引入内存/句柄增长。

---

## 九、最终 GO / CONDITIONAL GO / NO-GO

- **C2 GPU 集成：NO-GO（正式终止）**。
  - 已定位：MeshPipeline 在无提交/无 Present 的持久设备路径下延迟释放（`Flush` 最小修复使 GPU/私有提交斜率归零）；无 Present 的 DComp 树 +2 句柄延迟释放（device drop 或 Present 后不累积）；渲染路径（`pipeline-keep-submit` 247 帧、`full-persistent` warm-up 后 10 周期）未发现持续 GPU/内存/句柄泄漏。
  - 无法通过 P0：即使销毁 device + 30s 空闲，句柄 212–220 >120、线程 7 >6、Private Bytes/WS 相对动画前基线 +6.4~8.2MB/+2.2~4.6MB（T_release +2MB 失败）；持久设备+TTL 保活期间 GPU 22.09MB / PWS 20.5–20.8MB / 句柄 356–358，直接违反空闲 GPU 0%、PWS ≤15MB、句柄 ≤120；TTL 无真实间隔数据且冷启动/保活存在不可接受权衡。
  - 按明确的退出条件：**本轮仍无法证明 GPU 资源能在空闲期回到 P0 预算 → 正式终止当前 C2 GPU 集成计划，保留 Spike（`experiments/p2c1-dcomp-spike/`）作为已归档实验，不再反复开展同类 GPU 生命周期实验**。
- **路线 C（CPU 优化）：CONDITIONAL GO**（需人工审核批准后再实施正式渲染器改动）。
  - CPU 路径维持 P0 友好的资源特征（无 GPU/显存/高句柄残留）；微基准已给出可复现、逐字节一致的优化候选：精确光栅重构 + bbox 清屏合计 avg −15.7%、p95 −23.4%，加上 restore clone 消除 ~1.06ms/次。
  - 本阶段仅预研与独立微基准，**未修改正式渲染器**；下一步是否进入 CPU 优化实现、优先项与验收阈值等待人工决定。
- **交付状态**：工作区保持未提交/未推送，等待人工审核。下一步不再做 GPU 生命周期复测；若审核同意，进入路线 C 的 P1/P2 优化实现与正式 A/B 验收。

---

### 证据索引

- `target/p2c1_evidence/b2/b2_results.json`：9 个变体 + `cpu_micro` 汇总（含原始 rows、slopes、idle 曲线、sampler 统计）
- `target/p2c1_evidence/b2/rootcause_{empty,device-fresh,dcomp-tree-fresh,dcomp-tree-persistent,pipeline-fresh,pipeline-persistent,pipeline-persistent-flush,pipeline-keep-submit,full-persistent}.jsonl`：逐周期/逐阶段原始行
- `target/p2c1_evidence/b2/gpu_proc_mem_*.csv`：外部 GPU Process Memory 原始采样（`empty` 无实例）
- `target/p2c1_evidence/b2/cpu_micro.json`：CPU 微基准原始结果与逐字节校验
