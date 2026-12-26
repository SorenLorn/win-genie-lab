# P2-C：GPU 渲染阶段前置诊断报告

> 阶段：P2-C（只读诊断，**未实施任何渲染改造**）　|　日期：2026-12-25　|　提交状态：**未提交、未推送，等待人工审核**
>
> 基线：`main`，HEAD `7b3fda9`。P2-A（`crates/hook/src/lib.rs`、`docs/P2_A_MINIMIZE_LATENCY_REPORT.md`）与 P2-B（`crates/daemon/src/uia.rs`、`crates/daemon/src/daemon.rs`、`docs/P2_B_TASKBAR_TARGETING_REPORT.md`）的未提交改动保持原样，未回滚、未格式化、未修改。本阶段**只新增本报告**，未修改任何产品源码、协议、Hook、UIA、任务栏定位、事件命名或 `SnapshotHeader`。

---

## 一、范围与证据来源

本报告为 P2-C 前置诊断，不重复运行 P1/P2-A/P2-B 测试。所有数值均引用已有原始证据；凡未实测的项明确标注为**未测量 / 假设**，不把理论估算当作测量结果。

| 证据/源码 | 用途 |
| :--- | :--- |
| `crates/daemon/src/render.rs`（498 行，全文） | 渲染主循环、光栅器、GDI/ULW、帧节奏、指标 |
| `crates/daemon/src/capture.rs`（182 行，全文） | restore 路径 `PrintWindow` 捕获与像素拷贝 |
| `crates/daemon/src/daemon.rs`（`open_snapshot` L81–、`handle_event` L343–） | 共享段打开/拷贝、`mapped_event` 信号、`FrameSource` 构造、`render_genie` 调用 |
| `crates/geometry/src/lib.rs`（`warp_grid` L88–） | 每帧网格分配 |
| `crates/daemon/src/win.rs`（`composition_refresh_hz` L263–） | 刷新率读取 |
| `target/p1_evidence/stress/summary.json`（n=100，50 minimize + 50 restore） | P1 压力渲染/帧时序基线（144Hz 屏，代码封顶 60Hz） |
| `target/p1_evidence/resources_fixed/resources.json`（303 采样） | 空闲/动画中/动画后 CPU、内存、句柄 |
| `target/p2_evidence/e2e/e2_metrics.csv`（20 次循环：10 minimize + 10 restore） | P2-A 后当前渲染数据（canvas ≈1139–1196×965） |
| `docs/P1_EXPERIMENTS.md`、`docs/P0_PERFORMANCE_BUDGET.md` | 既有结论、预算门槛、R1/R2 定义 |
| `docs/P2_A_MINIMIZE_LATENCY_REPORT.md`、`docs/P2_B_TASKBAR_TARGETING_REPORT.md` | 前序阶段冻结状态与 Hook/共享段生命周期 |

测试环境（沿用既有证据）：Windows 11 24H2 Build 26300，单显示器 1920×1080，**刷新率 144.01Hz**，系统缩放 125%（任务栏 DPI 120），NVIDIA RTX 3060 Laptop，`rustc/cargo 1.100.1`。

---

## 二、当前渲染到底由谁执行

**结论：当前是纯 CPU 软光栅 + GDI DIB + `UpdateLayeredWindow` 基线（P1 文档称 “R0”，既不是 P0 的 R1 D2D，也不是 R2 D3D11+DComp）。DWM 只做桌面最终合成，daemon 自身没有创建任何 GPU 设备。**

- **daemon（单 worker 线程，`daemon.rs` L525–528）**：串行消费事件，逐帧计算网格并在 CPU 上逐像素光栅化到 DIB，然后调用 `UpdateLayeredWindow` 把整块 DIB 提交给系统。
- **GDI / USER32**：提供内存 DC、32bpp 顶层 DIB，`UpdateLayeredWindow` 同步把位图交给 DWM 的 layered window 表面。
- **DWM**：对分层窗口表面做最终合成并送显示；但这是**系统合成器**的工作，**不是应用层 GPU 渲染**。`render.rs` 未调用任何 D3D11 / D2D / DXGI / DirectComposition API。
- **Hook**：仅负责最小化路径的窗口捕获与共享段写入（P2-A 已改为 `capture_into` 直接写共享段，见 `crates/hook/src/lib.rs`），不参与渲染。
- **捕获分工**：minimize 快照由 Hook 在目标进程内 `PrintWindow` 后写入共享段；restore 快照由 daemon 在 `handle_event` 内重新 `capture::capture_window_auto`（`daemon.rs` L371–393）。

---

## 三、当前完整渲染管线

```text
[最小化路径]                                    [还原路径]
目标窗口 ShowWindow(SW_MINIMIZE)               目标窗口恢复（cloaked）
        │                                               │
Hook: 资格过滤 / cloak / transitions                   │
        │                                               │
Hook: PrintWindow -> DIB -> 共享段 BGRA         daemon handle_event
  (P2-A capture_into 直写, 无 Vec 中转)                 │ capture::capture_window_auto
        │                                               │   GetDC/CreateCompatibleDC/CreateDIBSection(raw)
        │ 写 SnapshotHeader + pixels                    │   PrintWindow(PW_RENDERFULLCONTENT) + GdiFlush
        │ SetEvent(event_ready)                          │   逐像素裁剪拷贝到 Vec<u8>（+ alpha 修补）
        ▼                                               ▼
daemon worker: open_snapshot(pid,seq)           Snapshot{pixels: Vec}
  MapViewOfFile -> to_vec()（整帧拷贝）                 │ FrameSource::from_snapshot（再 clone 一次）
  UnmapViewOfFile                                       │
  SetEvent(mapped_event)                                │
        │                                               │
        └───────────────────┬───────────────────────────┘
                            ▼
              daemon worker: FrameSource{width,height,stride,pixels,rect}
                            │
              render::render_genie(&source, &opts)   [render.rs L283–498]
                            │
   1) compute_canvas(source.rect, target_rect, mon_union)
      画布 = 源窗口 rect ∪ 目标 rect + sway 内边距，夹在显示器/虚拟屏内
   2) 一次性 setup：CreateWindowExW(ghost: WS_EX_LAYERED|TOOLWINDOW|TOPMOST|TRANSPARENT|NOACTIVATE, "STATIC")
       GetDC(NULL) + CreateCompatibleDC + CreateDIBSection(cw×ch, 32bpp top-down, BI_RGB) -> dst
   3) 每帧循环（refresh_hz = min(composition_refresh_hz, 60) -> 帧间隔 16.67ms）：
        warp_grid(src_geom, target_geom, p, tiles, tiles)  -> 新 Vec<PointF>（24×24 => 625 点）
        退化网格检查（包围盒 <2px 则跳过）
        render_frame():
          dst.fill(0)                                       （整画布清零）
          for each tile: 2 个三角形 -> raster_tri()
            逐像素边函数重心插值 -> 最近邻采样 floor(u),floor(v)
            dst[di..di+4] = src[si..si+4]                   （逐像素 4 字节拷贝，不混合）
        UpdateLayeredWindow(ghost, screen_dc, pt_dst, size, mem_dc, pt_src,
                            0, BLENDFUNCTION(AC_SRC_OVER, alpha=255, AC_SRC_ALPHA), ULW_ALPHA)
          -> 整块 cw×ch DIB 交给 DWM layered surface（每帧一次整画布上传/拷贝）
        首帧成功后：ShowWindow(ghost, SW_SHOWNOACTIVATE) + DwmFlush() + SetEvent(first_frame_event)
        记录 render_times / intervals；HiResTimer 休眠补足到 frame_interval_ms（无 GPU 同步对象）
        raw >= 1.0 退出（安全上限 500 帧）
   4) 收尾：
        restore && we_cloaked：SetEvent(uncloak_event) -> WaitForSingleObject(uncloaked_event, 150ms)
        DestroyWindow(ghost)
        restore_transitions：set_transitions_disabled(hwnd, false)
        SelectObject 还原 / DeleteObject(dib) / DeleteDC(mem_dc) / ReleaseDC(screen_dc)
        统计 percentile（多次 clone）-> SetEvent(done_event)
```

### 3.1 与渲染相关的资源/句柄生命周期（现状）

| 资源 | 创建 | 释放 | 说明 |
| :--- | :--- | :--- | :--- |
| 幽灵窗口 `ghost` | `render_genie` 每次动画 `CreateWindowExW` | `DestroyWindow`（收尾，uncloak ack 之后） | 每动画重建，非复用 |
| GDI DIB + mem_dc | 每次动画 setup（`CreateDIBSection`） | 收尾 `DeleteObject/DeleteDC` | `bits` 直接作为帧缓冲 `dst` |
| 快照 `FrameSource.pixels` | minimize：`open_snapshot` 的 `to_vec()`；restore：daemon 捕获 `Vec` | `handle_event` 结束随 `source` drop | 整帧常驻 CPU 内存，约 4.4–5.2MB |
| 事件 `first_frame/done/uncloak/uncloaked` | `handle_event` 打开 | `render_genie` 返回后 `CloseHandle`（`daemon.rs` L451–） | 跨进程握手，P2-A 未改协议 |
| GPU 设备 / 纹理 / DComp | **无** | — | daemon 当前无任何 GPU 资源，空闲与动画中 GPU 占用均为 0% |
| `warp_grid` 网格 Vec | 每帧新建（625 `PointF` ≈ 5KB） | 每帧 drop | 唯一每帧堆分配（除指标 Vec 增长外） |
| 指标 `render_times`/`intervals` | 每次动画 `Vec::new()` 增长 | 返回后 drop | 收尾 `clone` 若干次用于 percentile |

### 3.2 帧节奏

- `refresh_hz = win::composition_refresh_hz().min(60.0)`（`render.rs` L350），`frame_interval_ms = 1000 / max(refresh_hz, 30)` → **在 144Hz 显示器上仍被硬封顶为 60Hz**。
- 节奏用 `HiResTimer`（`CreateWaitableTimerExW` + `CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`）休眠 `frame_interval_ms - 本帧已耗时`；`wait_ms ≤ 0.05` 时 `yield_now()`；定时器创建失败回退 `std::thread::sleep`（毫秒取整，精度更差）。
- `DwmFlush()` 只在首帧调用一次，后续帧没有任何 DWM/GPU 同步；`UpdateLayeredWindow` 本身是同步调用，可能等待 DWM 处理。
- 丢帧判定：相邻帧起始间隔 `> 1.5 × frame_interval_ms` 计 1 次丢帧（`render.rs` L490–491）。

---

## 四、逐帧数据流与内存拷贝清单

典型画布：P1 stress `1391×936`（≈5.21MB/帧），P2-A e2e `1139–1196×965`（≈4.40–4.62MB/帧）；源快照大小随窗口而定（测试窗口 `1207×841` ≈4.06MB、Notepad `684×929` ≈2.54MB）。

### 4.1 每帧（动画循环内，约 16.7ms 一次）

| # | 位置 | 操作 | 数据量（典型） | 性质 |
| :--- | :--- | :--- | :--- | :--- |
| F1 | `render.rs` L371 → `geometry/src/lib.rs` L96 | `warp_grid` 新建 `Vec<PointF>`（`(tiles+1)²`，默认 tiles=24 → 625 点 ≈5KB） | 5KB | **每帧堆分配** |
| F2 | `render.rs` L253 `render_frame` | `dst.fill(0)` 整画布清零 | 4.4–5.2MB 写 | **整画布写**，与最终覆盖面积无关 |
| F3 | `render.rs` L180–238 `raster_tri` | 对每个三角形包围盒逐像素：边函数 + 重心插值 + 最近邻取源像素 + 4 字节 `copy_from_slice` 写入 `dst` | 最多约 4.4–5.2MB 写 + 同量随机读（通常覆盖大部分画布） | CPU 软光栅；无混合、无 SIMD、逐像素 `floor`/`clamp` |
| F4 | `render.rs` L399–411 `UpdateLayeredWindow` | 整块 `cw×ch` 32bpp DIB 交给系统，经 GDI layered window 路径进入 DWM 表面 | 4.4–5.2MB 读/上传（Windows 内部拷贝，具体实现不可见） | **每帧整画布提交**；同步 API |
| F5 | `render.rs` L430–433 | `render_times.push` / `intervals.push`（最多 500 元素） | <1KB | 可忽略 |
| F6 | 首帧 L413–421 | `ShowWindow` + `DwmFlush()` + `SetEvent(first_frame_event)` | — | 仅首帧一次（`DwmFlush` 可能阻塞到下一合成） |

### 4.2 每次动画（捕获/准备阶段，一次性）

| # | 位置 | 操作 | 数据量（典型） | 性质 |
| :--- | :--- | :--- | :--- | :--- |
| A1 | Hook（minimize，P2-A） | `PrintWindow` 到 DIB → `capture_into` 直写共享段 | 源快照 ≈2.5–4MB | 1 次写入，无 Vec 中转（P2-A 已优化） |
| A2 | `daemon.rs` L116 `open_snapshot` | `slice.to_vec()` 把共享段像素拷成 `Vec<u8>`，随即 `UnmapViewOfFile` | 源快照 ≈2.5–4MB | **整帧拷贝 1 次**（minimize 路径唯一一次） |
| A3 | `capture.rs` L79–111（restore） | `PrintWindow` 写入 DIB → **逐像素** `u32::from_le_bytes` + 裁剪 + `copy_from_slice` 到 `Vec<u8>`（可能第二遍 alpha 修补） | 源快照 ≈2.5–4MB | 逐像素循环拷贝（非按行 memcpy），与 `PrintWindow` 合并在 `capture_ms` 中 |
| A4 | `daemon.rs` L392 `FrameSource::from_snapshot`（restore） | `snap.pixels.clone()` | 源快照 ≈2.5–4MB | **整帧冗余拷贝 1 次**（`snap` 随后即丢弃，可直接 move） |
| A5 | 收尾 `render.rs` L483–489 | `intervals.clone()`、`percentile(render_times.clone(), …)` 等 | 几 KB | 每次动画一次，可忽略 |

### 4.3 每个动画的帧数（现有证据）

- P1 stress：minimize 平均请求 16.86 帧 / 呈现 15.42 帧 / 退化 1.44 帧；restore 18.18 / 17.18 / 1.00。
- P2-A e2e：minimize 20.10 / 18.50 / 1.60；restore 21.70 / 20.70 / 1.00。
- 因此每帧 F2+F3+F4 的整画布操作在每次动画中重复约 15–21 次。

---

## 五、五个明确问题的回答

### 5.1 当前渲染由谁执行？CPU、GDI、DWM、GPU 各自角色？

- **CPU（daemon worker 线程）**：网格计算、退化检查、逐像素三角形光栅化、最近邻采样、写 DIB、指标统计、休眠节奏。
- **GDI/USER32**：`CreateDIBSection` 内存位图、`CreateCompatibleDC`、`UpdateLayeredWindow` 提交。
- **DWM**：接收 layered window 表面并做桌面最终合成（GPU 合成），但这是系统合成器职责。
- **应用层 GPU**：**未使用**。daemon 未创建 D3D11/D2D/DXGI/DirectComposition 设备；P1 资源证据记录 GPU 占用 0%（“因为根本没用 GPU”）。
- **Hook**：只做窗口拦截、cloak/transitions 与最小化快照捕获，不渲染。

### 5.2 每帧存在哪些分配、整帧拷贝、格式转换、跨进程拷贝？

- **每帧堆分配**：`warp_grid` 的 `Vec<PointF>`（625 点）；指标 Vec 少量增长；无其它每帧分配（DIB 与幽灵窗口在动画级复用）。
- **每帧整帧内存操作**：`dst.fill(0)` 整画布清零；`raster_tri` 逐像素写 DIB（最多整画布）；`UpdateLayeredWindow` 整画布提交（系统内部整帧拷贝/上传到 DWM 表面）。**没有逐帧的格式转换**：源快照与 DIB 均为 32bpp top-down BGRA（`BI_RGB`），光栅器按字节原样复制，不做 alpha 混合、不做色彩空间/预乘转换。
- **跨进程拷贝**：**每次动画 1 次**（minimize：Hook 写共享段 → daemon `to_vec()`；restore：共享段 `pixel_bytes=0`，daemon 自己 `PrintWindow`）。**不存在每帧跨进程拷贝**。
- **非每帧但可消除的拷贝**：restore 的 `FrameSource::from_snapshot` 整帧 `clone`；restore 捕获的逐像素拷贝可改按行拷贝；`open_snapshot` 的 `to_vec` 是设计上必要的（打开→拷贝→立即关闭映射以释放句柄，且 P2-A 已依赖 `mapped_event` 语义），不属于每帧成本。

### 5.3 重复捕获/上传、同步等待、锁竞争、多余拷贝

- **重复捕获**：没有。每次动画捕获 1 次（minimize 在 Hook，restore 在 daemon），动画期间不重捕。
- **重复上传**：`UpdateLayeredWindow` 每帧整画布上传一次。由于几何变形覆盖整个画布，内容每帧确实全变，**不是重复上传同一内容**；但“整画布”方式意味着即使部分区域透明/未覆盖也要提交整块，且走 GDI layered 路径，无法复用 GPU 纹理。
- **同步等待**：渲染循环内无 GPU fence/query/`DwmFlush`（仅首帧一次 `DwmFlush`）；`UpdateLayeredWindow` 是同步调用，其内部是否等待 DWM 无法从代码确认（未测量）；帧间等待用 `HiResTimer` 休眠。Hook 侧 P2-A 已移除 `mapped_event`/`first_frame_event` 等待；daemon 在拷贝完成后 `SetEvent(mapped_event)` 只是通知，不阻塞。
- **锁竞争**：daemon 单 worker 线程串行处理事件（`daemon.rs` L525–528），渲染路径无互斥锁、无共享可变状态；跨进程仅通过命名事件与共享段一次性交接。现有证据中未观察到锁竞争现象，代码层面也无可竞争的共享锁。
- **多余拷贝**：
  1. restore 路径 `FrameSource::from_snapshot` 整帧 `clone`（`daemon.rs` L392）——`snap` 为局部变量、之后不再使用，可直接 move（约 2.5–4MB/动画，非每帧）。
  2. restore 捕获 `capture.rs` L89–111 逐像素字节拼装（每像素多次 `u32` 转换与切片拷贝），可改按行 `copy_from_slice`（仍在 `capture_ms` 内，与 `PrintWindow` 共占 37–56ms，占比未测量）。
  3. `render_frame` 每帧 `dst.fill(0)` 整画布清零，而三角形通常覆盖大部分画布；若改为按包围盒/脏区域清除或双缓冲，可省一次整画布写（属优化假设，收益未测量）。
  4. `warp_grid` 每帧重新分配 Vec（625 点，5KB）——分配开销相对整帧光栅很小，属低风险微优化。
  5. 收尾指标 `clone`（几 KB/动画）——可忽略，不必优先处理。

### 5.4 真正的瓶颈 vs 推测

**已由现有证据确认（测量值）：**

| 事实 | 数值 | 来源 |
| :--- | :--- | :--- |
| 单帧渲染耗时（含光栅 + ULW 提交）p95 远超预算 | P1 stress：minimize 平均 render_p95 **25.40ms**（单次最高 39.99ms），restore **22.29ms**；P2-A e2e：minimize **22.85ms**（max 32.01ms），restore **16.67ms**（max 26.53ms） | `stress/summary.json`、`e2_metrics.csv` |
| 单帧 render 尖峰 | P1 stress render_max 单次最高 **70.46ms**（avg 30.22 / 24.22ms）；P2-A e2e max 53.51 / 27.85ms | 同上 |
| 丢帧 | P1 stress：minimize avg 0.52（max 2），restore avg 1.60（max 6）；P2-A e2e：0.70（max 3）/ 1.30（max 3） | 同上 |
| 帧间隔超标 | P1 stress interval_p95：minimize 22.56ms、restore 24.35ms（> 60Hz 预算 20.8ms）；interval_max 最高 70.51ms；P2-A e2e interval_p95 21.44 / 21.51ms | 同上 |
| 144Hz 屏上被硬封顶 60Hz | `render.rs` L350 `composition_refresh_hz().min(60.0)` | 源码 |
| 每帧整画布 ULW 提交 | 4.4–5.2MB/帧 × 15–21 帧/动画 ≈ 70–110MB/动画 | 源码 + 画布尺寸 |
| 动画期间 CPU 占用偏高 | 单核 **28.26%**（282.62 ms/s，P1 `resources_fixed`） | `resources_fixed/resources.json` |
| restore 捕获耗时 | P1 stress capture p50 36.86 / p95 43.83 / max 45.40ms；P2-A e2e avg 37.12 / max 56.13ms | `stress/summary.json`、`e2_metrics.csv` |
| 渲染未达 P0 R1/R2 门槛 | R1 `render_p95 ≤ 8ms`、R2 `≤ 4ms`；实测 16–25ms | `P1_EXPERIMENTS.md`、`P0_PERFORMANCE_BUDGET.md` |
| 空闲资源达标、GPU 未用 | idle WS 7.33MB / Private 1.25MB / 句柄 94 / CPU 0%；动画中 WS 峰值 30.25MB / Private 11.59MB；GPU 0%（未创建设备）；动画后 WS 16.16MB / Private 2.38MB（分配器保留 +8.83MB WS） | `resources_fixed/resources.json` |

**尚未测量 / 仅属推测（P2-C 需先补测）：**

1. **`render_ms` 内部拆分**：`rf0..rf1` 同时包住 `render_frame` 与 `UpdateLayeredWindow`（`render.rs` L384–429），现有证据无法区分光栅化与 ULW 提交各占多少。二者谁是主因**未证实**。
2. **DWM 合成/显示延迟**：无法从现有指标得到；未测量。首帧 `DwmFlush` 之后到真正上屏的延迟、后续帧的 present-to-display 延迟均未知。
3. **GPU 方案冷启动**：D3D11 设备 + D2D 工厂 + DirectComposition 创建与首帧呈现耗时未测量；是否挤压 `setup_ms`/`first_frame_ms`（当前 P2-A e2e setup avg 18.99ms / first_frame avg 18.99ms minimize、13.70 / 30.86ms restore）未知。
4. **GPU 方案实测收益**：R2 能否达到 `render_p95 ≤ 4ms`、R1 D2D 能否达到 `≤ 8ms`，本机（RTX 3060 Laptop，可能走混合显卡/节能核显路径）均未实测。
5. **每帧分配与清零的实际占比**：`warp_grid` Vec 分配、`dst.fill(0)` 相对整帧光栅的占比未测量（推测较小，但未证实）。
6. **restore `capture_ms` 拆分**：`PrintWindow` 与逐像素裁剪拷贝各自占比未测量。
7. **GPU 显存/共享内存占用与释放后基线**：当前无 GPU 资源，无动画期间 GPU 内存证据。
8. **144Hz 节奏收益**：解除 60Hz 封顶后 interval 分布、丢帧、CPU 成本未知（CPU 成本会随帧数线性上升，若仍为 CPU 光栅将更差）。

### 5.5 是否已使用 DWM/GPU 合成？是否把 DWM 合成误当应用 GPU 渲染？

- **DWM 合成本身一直在用**：Windows 桌面上所有窗口（包括 `WS_EX_LAYERED` 幽灵窗口）最终都由 DWM 合成；`UpdateLayeredWindow` 把位图交给 DWM 表面。
- **但应用层没有 GPU 渲染**：位图由 CPU 软光栅生成、经 GDI 路径提交，daemon 未创建 GPU 设备、未使用着色器/纹理/交换链/DirectComposition。二者不能混为一谈：当前“DWM 合成”不等于“应用 GPU 渲染”。

---

## 六、现有性能证据汇总

### 6.1 P1 压力基线（`target/p1_evidence/stress/summary.json`，n=100：50 minimize + 50 restore；144Hz 屏，60Hz 封顶；canvas 1391×936）

| 指标 | minimize（avg / 单次最差值） | restore（avg / 单次最差值） |
| :--- | :--- | :--- |
| capture_ms | 0.00（Hook 路径不计入） | p50 36.86 / p95 43.83 / max 45.40 |
| setup_ms | p50 6.27 / p95 10.24 / max 11.95 | p50 8.17 / p95 13.27 / max 15.27 |
| first_frame_ms | p50 6.27 / p95 10.24 / max 11.95 | p50 25.07 / p95 30.64 / max 32.58 |
| render_p50 | 7.46（单次 p95 8.96，max 12.97） | 12.02（单次 p95 14.93，max 15.38） |
| render_p95 | 25.40（单次 p95 35.22，max 39.99） | 22.29（单次 p95 28.43，max 32.61） |
| render_max | 36.22（最高 70.46） | 24.22（最高 46.94） |
| interval_p50 | 16.63（单次 p95 17.19） | 19.09（单次 p95 20.52） |
| interval_p95 | 22.56（单次 p95 28.37，max 29.99） | 24.35（单次 p95 33.05，max 41.06） |
| interval_max | 26.84（最高 70.51） | 35.85（最高 47.08） |
| dropped_frames | avg 0.52 / p95 2 / max 2 | avg 1.60 / p95 4 / max 6 |
| frames req / pres / deg | 16.86 / 15.42 / 1.44 | 18.18 / 17.18 / 1.00 |
| total_ms | avg 309.13 / p95 316.40 | avg 334.15 / p95 349.52 |

### 6.2 P2-A 后当前代码 e2e（`target/p2_evidence/e2e/e2_metrics.csv`，10 minimize + 10 restore；canvas 1138–1196×965）

| 指标 | minimize（10 次均值 / 最大值） | restore（10 次均值 / 最大值） |
| :--- | :--- | :--- |
| capture_ms | 0.00 / 0.00 | 37.12 / 56.13 |
| setup_ms | 18.99 / 39.36 | 13.70 / 20.82 |
| first_frame_ms | 18.99 / 39.36 | 30.86 / 38.03 |
| render_p50 | 7.81 / 10.74 | 11.03 / 15.10 |
| render_p95 | 22.85 / 32.01 | 16.67 / 26.53 |
| render_max | 36.67 / 53.51 | 18.41 / 27.85 |
| interval_p50 | 16.56 / 17.49 | 17.98 / 19.34 |
| interval_p95 | 21.44 / 31.20 | 21.51 / 27.99 |
| interval_max | 24.23 / 32.26 | 33.64 / 37.05 |
| dropped | 0.70 / 3 | 1.30 / 3 |
| frames req / pres / deg | 20.10 / 18.50 / 1.60 | 21.70 / 20.70 / 1.00 |
| total_ms | 360.24 / 366.91 | 375.84 / 387.77 |

> 注：P2-A e2e 的 `setup_ms` 与 `first_frame_ms` 高于 P1 stress，主要因每次循环重开 daemon/窗口/事件、样本量小且为真实应用周期；两批数据均未采样 CPU/GPU 计数器。P2-A 的目标是最小化延迟（Hook 路径），未改动 `render.rs`，因此渲染指标与 P1 stress 属同一实现水平。

### 6.3 资源（`target/p1_evidence/resources_fixed/resources.json`，303 采样）

| 阶段 | WS | Private | 句柄 | CPU（单核） |
| :--- | :--- | :--- | :--- | :--- |
| 空闲 | avg 7.33MB | avg 1.25MB | max 94 | 0.0%（5s 窗口 0ms） |
| 动画中 | avg 23.26 / max 30.25MB | avg 7.47 / max 11.59MB | max 201（含 UIA 查询） | 28.26%（282.62 ms/s） |
| 动画后 | avg 16.16MB（+8.83MB 相对空闲） | avg 2.38MB（+1.13MB） | max 184 | 0.0%（4.92s 窗口 0ms） |

P0 预算对照：空闲 WS 5–15MB、Private ≤20MB、句柄 ≤120、GPU 0%；动画中 CPU R1 ≤40% / R2 ≤25%，动画 WS/Private ≤40MB（1080p）；GPU 设备仅动画时按需创建、动画后释放（`P0_PERFORMANCE_BUDGET.md` §4）。当前 CPU 28.26% 已接近 R2 门槛（≤25%）且是在 60Hz 封顶下测得。

---

## 七、方案对比：A / B / C

| 维度 | A：保留 GDI/CPU + 内存/绘制优化 | B：D3D11 + Direct2D/DirectComposition | C：D3D11 纹理跨进程共享（Hook 侧 GPU 捕获） |
| :--- | :--- | :--- | :--- |
| 核心做法 | 复用 `warp_grid` 缓冲；按脏区/三角形包围盒清除替代整画布 `dst.fill(0)`；去 restore 整帧 `clone`；捕获按行 memcpy；优化光栅循环（行扫描/定点/SIMD 可选）；保持 DIB + `UpdateLayeredWindow` | daemon 在动画期间按需创建 D3D11 设备 + D2D/DComp；源快照一次性上传为 GPU 纹理；每帧更新顶点/索引缓冲，GPU 绘制变形网格；通过 DirectComposition visual（挂在幽灵 HWND 或 composition 目标）提交，DWM 合成；动画结束释放设备/纹理；失败或设备丢失回退当前 CPU 路径 | Hook 在目标进程内创建 D3D11 设备/纹理，用 `PrintWindow` 或 DWM 缩略图/共享表面捕获到共享纹理（`D3D11_RESOURCE_MISC_SHARED`/`SHARED_NT_HANDLE`），daemon `OpenSharedResource` 直接读取；可再叠加 GPU 渲染 |
| 改动范围 | 仅 `render.rs`（+ `capture.rs` 小改、`daemon.rs` 去掉一次 clone）；最小 | 仅 daemon：`render.rs` 重写呈现路径 + `daemon.rs` 少量适配；Hook/协议/UIA 不动；可能需在 `Cargo.toml` 启用 windows Direct3D11/Direct2D/DirectComposition/DXGI feature（P1 记录部分 feature 已声明但未使用，需核实） | 大：Hook（注入每个目标进程）+ 协议/共享段语义 + daemon + 构建依赖；触及 P2-A 冻结文件与跨进程句柄生命周期 |
| 是否需改协议/IPC/事件/SnapshotHeader | **否** | **否**（共享段仍为 CPU BGRA 快照；daemon 侧一次性上传纹理） | **是**（需传递共享纹理句柄或新的跨进程 GPU 资源约定/同步原语，改变现有 IPC 契约） |
| 跨进程同步/生命周期复杂度 | 不变（低） | 不变：捕获仍走现有共享段/事件；仅 daemon 内部新增 GPU 资源生命周期 | 高：共享句柄所有权、跨进程 fence 同步、双进程设备丢失、Hook 退出/崩溃时的句柄回收、每目标进程创建 GPU 设备 |
| 兼容性 / 设备丢失 | 最高（纯 GDI，现有验证覆盖） | 中：需处理 D3D11 设备创建失败、`DXGI_ERROR_DEVICE_REMOVED/HUNG`、混合显卡/远程桌面/无硬件加速回退；DComp 在 Win10 1803+ 可用 | 低：注入进程内创建 D3D 设备风险大（与 P0 “不在每进程创建 D2D 工厂/不常驻 GPU”冲突），跨进程共享纹理在不同 WDDM/驱动/远程会话下行为差异大 |
| CPU / GPU 成本 | CPU 仍为逐像素软光栅 + 整画布 ULW；可降低分配/清零/拷贝开销，但量级不变；GPU 仍 0% | CPU 降至顶点缓冲更新 + 提交（每帧几百 KB 级以内）；GPU 占用动画期间上升（单张纹理 + 网格绘制，预计很低，但**未测量**）；空闲仍 0% | CPU 捕获仍主要靠 `PrintWindow`（GPU 无法加速 PrintWindow 的 CPU 读回），渲染可上 GPU；GPU 占用分散到目标进程 |
| 对现有动画链风险 | 低：不改握手、幽灵窗口、呈现方式；可逐项合入 | 中：呈现路径从 `UpdateLayeredWindow` 换为 DComp；首帧/退场时序（`DwmFlush`、uncloak ack 前幽灵必须持续覆盖、`DestroyWindow` 与 visual 移除顺序）需重新验证；保留 CPU 回退可降低风险 | 高：触及 Hook 冻结代码、共享段生命周期、协议；回归面覆盖 P2-A 最小化延迟与 P2-B 目标定位 |
| 是否真正解决已测瓶颈 | 部分：能改善 render 尖峰与部分 p50（分配/清零/拷贝），但核心的 CPU 逐像素光栅与整画布 ULW 仍在，**很可能仍达不到 R1 8ms / R2 4ms**；解除 60Hz 封顶后 CPU 成本会更高 | **是**：将每帧逐像素光栅与整画布上传从 CPU/GDI 路径移走，目标直指 render_p95 16–25ms → ≤4ms、丢帧 0、并具备 144Hz 节奏能力；restore 捕获 37–56ms 不在其范围（需另行处理） | **否（投入产出不成比例）**：已测瓶颈是 daemon 每帧 CPU 渲染（15–21 帧 × 整画布），而跨进程拷贝只在每次动画发生 1 次（≈2.5–4MB，非每帧），消除它收益远小于每帧渲染；且 PrintWindow 捕获本身无法靠共享纹理消除 |
| 结论 | 适合作为低风险中间步 / CPU 回退路径，不单独作为 P2-C 终态 | **推荐方案**（分阶段、按需设备、保留 CPU 回退） | 现阶段**不采用** |

### 7.1 推荐结论与理由

**推荐方案 B（D3D11 + Direct2D/DirectComposition，动画期间按需创建设备，结束后释放，保留现有 CPU 路径作为回退），前提是先完成第七节 C1 的最小测量。**

理由：

1. **直击已测瓶颈**：当前唯一被证据确认、且直接决定流畅度（丢帧、interval_p95、render_p95）的瓶颈是 daemon 每帧的 CPU 逐像素光栅 + 整画布 `UpdateLayeredWindow`。方案 B 正是把这两项从 CPU/GDI 路径移走；方案 A 只能削减外围开销；方案 C 消除的是每次动画 1 次、非每帧的跨进程拷贝，收益量级不匹配。
2. **不改协议、不动 Hook**：B 完全落在 daemon 内部（`render.rs` + `daemon.rs` 适配），共享段仍传 CPU BGRA 快照（每动画上传纹理一次，约 4.4–5.2MB，远小于当前每帧 4.4–5.2MB × 15–21 次）；P2-A 冻结的 Hook 与 P2-B 的 UIA/目标定位不受影响。
3. **符合 P0 资源约束**：按需创建、动画结束释放，空闲 GPU 0%、不常驻设备；GPU 占用仅在动画期间存在，P0 明确允许“动画进行中按需使用 GPU”。但设备冷启动耗时与 GPU 内存峰值必须实测（当前未知），若冷启动破坏首帧预算，则需要在 B 内评估“设备短时保活”或“首帧走 CPU/回退”的取舍，并重新确认预算。
4. **不是因技术先进而选**：R1（D2D `DCRenderTarget` + DIB + ULW）可视为 A 与 B 之间的中间形态；如果 C1 实测显示 ULW 提交占 `render_ms` 大头、光栅占比不大，则单纯 D2D/GPU 光栅收益有限，需要优先解决呈现路径（B 的 DComp 正是为此）；反之若光栅占大头，B 的 GPU 绘制直接生效。C1 的拆分测量就是用来在 R1/R2 间做基于证据的取舍，而不是先验拍板。
5. **方案 C 否决理由**：需改协议/IPC，在注入的目标进程内创建 D3D 设备与共享纹理，跨进程 fence/句柄生命周期/设备丢失复杂且与 P0 “不在每进程创建图形设备”的取向冲突；而它要消除的跨进程拷贝并非每帧瓶颈，无法解释 16–25ms 的 render_p95 与 0–6 丢帧。

### 7.2 方案 B 不能解决的问题（避免范围误判）

- **restore 捕获 37–56ms**（`capture_ms`）：`PrintWindow` 在目标窗口恢复后捕获，属捕获路径；GPU 渲染不减少该耗时（C1 中可顺手改按行拷贝、去冗余 clone，收益需测）。
- **首帧/总时延**：`setup_ms`/`first_frame_ms`/UIA 异步解析延迟不因渲染 GPU 化自动下降；B 的冷启动若处理不好反而会增加 `setup_ms`。
- **最小化路径延迟**：P2-A 已完成，B 不触碰 Hook。

---

## 八、最小验证计划（P2-C 基线测量，避免大规模压测）

所有测试使用真实环境、小样本（每种场景 N=10 次循环即可），复用现有 `run_test`/`e2_metrics` 采集方式，新增最小打点。

| 编号 | 测量项 | 方法 | 样本 | 产出 / 判定 |
| :--- | :--- | :--- | :--- | :--- |
| M1 | `render_ms` 拆分（光栅 vs ULW 提交） | 在 `render.rs` 临时将 `rf0..rf1` 拆为 `raster_ms`（`render_frame`）与 `submit_ms`（`UpdateLayeredWindow`），输出到指标或日志 | `lumen-test-app`（980×680）与 `notepad`，各 N=10（min+restore） | 确认主因；若 `submit_ms` 占大头则 R2/DComp 呈现优先，若 `raster_ms` 占大头则 GPU 光栅优先 |
| M2 | GPU 冷启动成本 | 最小 spike 或 C2 原型中计时：`D3D11CreateDevice` + D2D/DComp 创建 + 首次上传/呈现，与当前 `setup_ms` 对比 | N=10 | 评估是否挤压首帧预算（当前 minimize `setup_ms` p50 6.27 / P2-A e2e avg 18.99ms） |
| M3 | R2 与当前 R0（及可选 R1 D2D）对比 | 同一 `run_test` 小样本，采集 `render_p50/p95/max`、`interval_p50/p95/max`、`dropped`、`setup_ms`、`first_frame_ms`、`total_ms`、CPU 单核 %、GPU Engine %、WS/Private/GPU 内存峰值、动画后 10s 资源与句柄 | 每方案 N=10（min+restore） | 对照 P0 预算：R1 `render_p95 ≤8ms` / R2 `≤4ms`；60Hz interval p95 ≤20.8ms、max ≤2×、无连续丢帧；CPU ≤40%/25%；空闲 WS 5–15MB、GPU 0%；动画后 Private/WS 回到基线 +2MB 内 |
| M4 | 144Hz 节奏 | 仅在 M3 显示 `render_p95` 远小于 8.3ms 后，解除 60Hz 封顶并按 `composition_refresh_hz` 对齐，测 interval 分布与丢帧 | N=10 | 验证能否稳定 144Hz 且不引入新丢帧；若不能则维持 60Hz 并记录原因 |

**无法直接测量的项（明确声明）**：DWM 合成/上屏延迟（`DwmFlush`/PresentMon 只能近似，现有工具链未接入）；`UpdateLayeredWindow` 内部拷贝的具体耗时（只能从 `submit_ms` 间接推断）；GPU 内存的真实峰值（需专用计数器，P0 已提示任务管理器口径不完整）。

---

## 九、P2-C 实施边界与风险

### 9.1 边界（后续实施阶段必须遵守）

- **不改**：`crates/hook/**`（P2-A 冻结）、`crates/protocol/**`、IPC/事件命名/`SnapshotHeader`、UIA/任务栏定位（P2-B）、P1 已验证的目标定位与动画时序语义。
- **不改变**：restore 的 cloak/uncloak 握手顺序（`uncloak_event` → 等 `uncloaked_event` ≤150ms → 销毁幽灵 → 恢复 transitions → `done_event`）、`first_frame_event` 语义（首帧呈现后置位）、`mapped_event` 语义、minimize/restore 的动画曲线与 canvas 计算。
- **GPU 使用约束**：空闲不创建设备、GPU 0%；动画期间按需创建，动画结束释放（或按重新评估的预算短时保活，须先记录决策）；必须有 CPU 回退路径且行为等价。
- **不引入** WebView/XAML、不常驻 GPU 设备、不缓存全尺寸快照、不扩大改动到无关模块。
- 每个阶段独立验证、独立报告，不提交不推送直至人工审核。

### 9.2 风险清单

| 风险 | 说明 | 缓解 |
| :--- | :--- | :--- |
| 设备创建失败 / 混合显卡 / 远程桌面 | 目标机器或会话无可用 D3D11 硬件加速 | 创建失败即回退当前 CPU/GDI 路径；启动时不做探测性设备创建（保持空闲 0 GPU） |
| 设备丢失（`DEVICE_REMOVED/HUNG`） | 动画中途驱动重置 | 检测 HRESULT，立即切换到 CPU 路径并重建幽灵呈现，保证收尾握手仍完成 |
| 冷启动抬高首帧延迟 | 设备 + D2D + DComp 创建耗时未知 | M2 先测；必要时预创建仅限动画开始前极短窗口，或首帧用 CPU 路径、后续帧切 GPU（需评估闪烁） |
| DComp 与幽灵窗口生命周期错序 | visual 未移除就销毁 HWND，或 uncloak ack 前幽灵已不可见 | 保持“先 uncloak ack → 再移除 visual/销毁窗口”顺序；在收尾统一按 RAII 逆序释放 |
| 像素语义偏差 | 当前 ULW 用 `AC_SRC_OVER` + `AC_SRC_ALPHA`，源快照为预乘/非预乘混合（restore 捕获保留 alpha、必要时强制不透明） | GPU 纹理与混合状态严格对齐现有语义；对 alpha 修补样本做截图比对 |
| 采样/几何一致性 | 当前最近邻采样 + 退化网格跳过 | 着色器使用 nearest 采样，保持 tile 网格与退化判定一致；逐帧截图/像素差异回归 |
| 60Hz 封顶解除后成本反弹 | 若 GPU 化不彻底，144Hz 使 CPU 成本约 ×2.4 | M4 仅在 render_p95 达标后启用；保留 60Hz 回退阈值 |
| 依赖/feature 变更 | 需启用 windows D3D11/D2D/DComp/DXGI feature | 仅在 Cargo.toml 最小启用；确认不影响 release 体积与启动加载 |
| 环境覆盖有限 | 仅单显示器、125% 缩放、RTX 3060 Laptop | 记录为残余风险；保留 CPU 回退覆盖未测环境 |
| 资源释放回归 | GPU 纹理/设备/visual 泄漏会破坏空闲预算 | 动画后 10s 资源与句柄采样；连续 N 次循环检查单调增长 |

### 9.3 阶段划分（建议 3 个小阶段）

1. **C1：测量与低风险基线优化**（不改渲染架构、不改协议）
   - 拆分 `raster_ms` / `submit_ms` 计时（M1）；restore 路径去掉 `FrameSource::from_snapshot` 多余整帧 clone；`capture.rs` 裁剪拷贝改按行；`warp_grid` 复用缓冲、减少无效清零（可选项，逐项测量）；复测 render/interval/CPU/捕获，形成 R0 基线报告。
2. **C2：R2 GPU 渲染（D3D11 + Direct2D + DirectComposition）**
   - 动画按需创建设备，源快照一次性上传纹理；GPU 网格绘制 + DComp 呈现；CPU 回退路径；保持幽灵窗口/握手/收尾顺序；M2/M3 验证预算（render_p95、丢帧、CPU、GPU 内存、首帧、释放后资源）；与 C1 基线对比出报告。
3. **C3：帧率对齐与收尾**
   - 在 C2 达标前提下解除 60Hz 硬封顶、按 `composition_refresh_hz` 对齐节奏（144Hz，M4）；完善设备丢失/回退/释放与重复循环稳定性；更新最终 P2-C 报告并冻结。

---

## 十、最终明确结论

1. **是否值得 GPU 化？** —— **有条件地值得**。现状是纯 CPU 软光栅 + GDI + 整画布 `UpdateLayeredWindow`，已测 `render_p95` 16–25ms（尖峰 32–70ms）、每次动画丢 0–6 帧、144Hz 屏被硬封顶 60Hz、动画 CPU 28.26% 单核，明确未达 P0 的 R1（≤8ms）/R2（≤4ms）预算。但要先通过 C1 拆分测量确认瓶颈在光栅还是 ULW 提交，并测量 GPU 冷启动与首帧成本，再决定 R1 还是 R2，不能仅凭“GPU 更快”直接上。
2. **推荐方案** —— **方案 B（D3D11 + Direct2D/DirectComposition，按需设备、动画后释放、保留 CPU 回退）**；方案 A 作为 C1 的低风险基线优化与回退路径；**不采用方案 C**（跨进程纹理共享需改协议、触及 Hook/注入进程 GPU 设备、生命周期与兼容性风险高，且消除的跨进程拷贝并非每帧瓶颈，无法解释已测 render 瓶颈）。
3. **是否需要修改协议/IPC？** —— 方案 A、B **均不需要**（`SnapshotHeader`、共享段、事件命名、Hook 均不变）；方案 C 需要，因此现阶段否决。
4. **P2-C 分几个小阶段？** —— **3 个**：C1（测量 + 低风险基线优化）、C2（R2 GPU 渲染 + 回退 + 预算验证）、C3（刷新率节奏对齐 + 资源释放/稳定性收尾）。
5. **当前状态** —— 本阶段仅完成只读诊断并新增本报告；未修改任何源码，未提交、未推送，等待人工审核后再决定是否进入 C1。
