# P2-C-CPU-2：Restore 快照复制消除的所有权优化报告

> 阶段：P2-C-CPU-2（Restore 快照复制消除的所有权优化）　|　日期：2026-12-26　|　状态：**未提交、未推送、等待人工审核**
>
> 基线：`main`，HEAD `7b3fda9`。严格保留 P2-A、P2-B、C1-A、C1-B.1、B2、P2-C-CPU-1 全部既有未提交改动、报告与 GPU Spike 历史证据。本阶段仅修改正式源码 `crates/daemon/src/daemon.rs`（1 行调用点）与 `crates/daemon/src/render.rs`（`FrameSource::from_snapshot` 所有权转移 + 测试），新增本报告；未修改 Hook、协议、`SnapshotHeader`、cloak 握手、UIA、`capture.rs`、minimize 路径、`FrameSource` 结构、渲染算法、窗口状态机或 GPU Spike。未 commit/push/reset/checkout/stash/clean。

---

## 结论速览

| 项目 | 结论 |
| :--- | :--- |
| **阶段范围** | 仅消除 Restore 路径中已确认冗余的 `FrameSource::from_snapshot` 像素克隆。`Snapshot` 由单 worker 线程在 restore 分支独占持有，改为按值消费并移动 `snap.pixels` 到 `FrameSource`；不改变 `FrameSource` 结构、不重构渲染器、不改 minimize 路径、不改 `capture_window` 的 DIB→Vec 必要拷贝。 |
| **所有权安全性** | 安全 Rust 所有权转移，无新增 `unsafe`、无引用/裸指针/共享状态。`Snapshot` 无 `Drop`；移动后其余字段直接析构；`FrameSource` 在 `handle_event` 内独占 `Vec`，同步传给 `render_genie(&source, &opts)` 借用，返回后随作用域销毁；成功、捕获失败、空快照、`target_for` 失败、render 失败/回滚路径均正常释放，无 UAF/重复释放/竞态/跨窗口串用；无异步跨线程持有。单测断言移动后 `pixels.as_ptr()` 与移动前完全一致（未重新分配/复制）。 |
| **复制量与分配变化** | 真实测试窗口 restore 快照为 `966×673×4 = 2,600,472` 字节。优化前每次 restore：capture 分配 out（2,600,472B）+ DIB→out 复制（2,600,472B）+ `from_snapshot` 克隆分配（2,600,472B）+ 克隆复制（2,600,472B），交接阶段同时存活 5,200,944B 像素缓冲、2 次像素缓冲分配；优化后：仅 capture out 一次分配 + DIB→out 一次复制，交接阶段存活 2,600,472B，**消除 1 次完整快照分配与 2,600,472 字节 memcpy（像素复制量 -50%，克隆分配 1→0）**。 |
| **Restore 交接耗时（受控同输入）** | 真实 restore 尺寸 `966×673×4`、40 reps、release、0 字节差异：旧克隆路径 avg **0.5485ms** / p50 0.5622 / p95 0.6627 / max 0.7442；新移动路径 avg **0.0003ms** / p50 0.0000 / p95 0.0001 / max 0.0119；平均节省 **0.5482ms**（p95 节省 0.6626ms）。 |
| **真实 E2E（公平 3 轮 baseline vs 3 轮 optimized）** | 同 `cycles=10 / dwell=0.8 / tiles=24 / duration=350ms`、同 `target_x=693`、同画布 `1136×965`、同窗口 `966×673`：全部 60 个周期状态检查通过（`all_iconic_min/all_not_iconic_rest/all_visible_rest/all_uncloaked_rest/app_alive/daemon_alive=true`），0 render 错误、0 uncloak 超时。Restore 指标（各动画跨样本均值）：`capture_ms` 26.480→27.484（+3.8% 噪声）、`first_frame_ms` 23.003→23.117（+0.5%）、`first_total_ms` 13.130→13.279（+1.1%）、`worker_total_ms` 409.975→411.120（+0.3%）、`worker_residual_ms` 14.780→14.607（-1.2%）。**约 0.55ms 的交接节省被 ~26ms 捕获、~23ms 首帧/渲染与系统抖动淹没，E2E 未见统计显著变化，也未回归**；渲染算法/输出未变（CPU-1 字节一致性单测继续通过）。 |
| **Private Bytes 峰值** | 公平内存探针（3 轮 baseline + 3 轮 optimized，6 个 measured restore 周期，1ms 采样，同 target 693/画布 1136×965）：整进程 `active_private_max` baseline 9.199 / 9.223 / 9.430 MB（中位 9.223），optimized 9.426 / 9.176 / 9.211 MB（中位 9.211）；`active_ws_max` 27.902 / 27.918 / 27.969 vs 27.961 / 27.863 / 27.902 MB；`handles_max` 189–190 vs 189。**整进程峰值无显著变化（-0.1%，噪声内）**，原因是峰值出现在 `render_genie` 阶段（画布 DIB 1136×965×4≈4.38MB + source 2.60MB + 进程/堆基线≈2.2MB ≈9.2MB），高于 restore 快照交接瞬时峰值；交接阶段瞬时像素缓冲峰值由 5,200,944B 降至 2,600,472B（-2.48MiB）。 |
| **失败回滚与超时** | ① Restore `target_unresolved` 回滚测试：seq 1/2 均走 `target_fail:target_unresolved`，从发送 restore 到窗口可见且未最小化且 `cloak=0` 实测 **73.24ms**（无 5s 看门狗卡顿），`render_errors=0`、`uncloak_timeout=0`；UIA 解析后正常 minimize/restore 动画各 1 次。② 崩溃看门狗超时测试：`crash_test.py` minimize `ok=true, recovered_at_s=0.136`，restore `ok=true, recovered_at_s=0.187`，app 存活。 |
| **多窗口并发隔离** | 两个独立 exe/标题/尺寸窗口（A `886×593`、target_x=693；B `606×453`、target_x=737）共用一个 daemon/worker，3 轮背靠背并发 minimize/restore：全部状态正确、`pair_ok=true`、`dims_disjoint=true`、A/B 各 min 3 次/restore 4 次（含 warmup restore）、`render_errors=0`；ANIM 日志 hwnd/pid/win 尺寸一一对应，无快照或目标串用。 |
| **编译与测试** | `cargo build --release` exit 0；`cargo test -p lumendockd`：**16 passed, 0 failed, 2 ignored**（2 个 ignored 均为 release 基准）；`cargo test --workspace`：全部通过（geometry 5、lumendockd 16+2 ignored、其余 0、doc-tests 0），exit 0。 |
| **最终结论** | **PASS**：所有权转移安全、代码更简单；确定性消除每次 restore 的 2,600,472 字节复制与 1 次快照分配，受控交接耗时稳定下降 0.55ms；渲染输出、动画行为、回滚/超时/多窗口隔离均无回归。限制：整进程 Private Bytes 峰值与 E2E 首帧指标被捕获/渲染阶段主导，未见可测变化（已在报告中如实记录，不宣称未测收益）。 |

---

## 一、工作区保护与变更范围

### 1.1 Git 状态与保护

- 开始与结束时：`HEAD 7b3fda9`、分支 `main`。
- 既有未提交改动全部保留：`crates/daemon/src/daemon.rs`、`crates/daemon/src/render.rs`、`crates/daemon/src/uia.rs`、`crates/hook/src/lib.rs`；既有报告与 `experiments/p2c1-dcomp-spike/` 全部保留，未删除/覆盖。
- 本阶段开始前已保存：
  - `target/p2c_cpu2_evidence/daemon.rs.baseline`、`render.rs.baseline`（本阶段修改前源码）；
  - `target/p2c_cpu2_evidence/lumendockd_baseline.exe`（CPU-1 优化后的 release 基线二进制）；
  - 优化后二进制保存为 `target/p2c_cpu2_evidence/lumendockd_optimized.exe`。
- 本阶段正式源码 diff（相对本阶段基线拷贝）：
  - `crates/daemon/src/daemon.rs`：**1 insertion, 1 deletion**（仅 restore 分支调用点传值）；
  - `crates/daemon/src/render.rs`：**117 insertions, 2 deletions**（其中约 111 行为新增测试与基准；生产改动仅为 `from_snapshot` 签名/注释与 `pixels: snap.pixels` 移动，无渲染算法变化）。
- 未修改 `crates/daemon/src/capture.rs`、Hook、协议、`SnapshotHeader`、cloak 握手、UIA、窗口状态机；未 commit/push/reset/checkout/stash/clean；结束时无残留 `lumendockd` / `lumen-test-app*` / `p2c1-spike` 进程。

### 1.2 修改 diff

`crates/daemon/src/render.rs`：

```diff
 impl FrameSource {
-    pub fn from_snapshot(snap: &crate::capture::Snapshot) -> Self {
+    /// Consumes a restore-path captured snapshot, transferring ownership of its pixel buffer
+    /// without cloning or reallocating it (P2-C-CPU-2). The `Snapshot` is owned exclusively by
+    /// the single daemon worker thread on the restore path, so moving `pixels` is safe and
+    /// avoids a full-window allocation + memcpy; all snapshot metadata is copied by value.
+    pub fn from_snapshot(snap: crate::capture::Snapshot) -> Self {
         Self {
             width: snap.width,
             height: snap.height,
             stride: snap.stride,
-            pixels: snap.pixels.clone(),
+            pixels: snap.pixels,
             rect: snap.rect,
         }
     }
 }
```

`crates/daemon/src/daemon.rs`（restore 分支）：

```diff
-                source = FrameSource::from_snapshot(&snap);
+                source = FrameSource::from_snapshot(snap);
```

`crates/daemon/src/render.rs` 测试新增：

- `render::tests::from_snapshot_transfers_pixels_without_reallocation`：构造真实字段的 `Snapshot`，记录 `pixels.as_ptr()`，调用 `FrameSource::from_snapshot(snap)` 后断言指针完全相同、所有字段与像素内容一致。
- `render::tests::bench_snapshot_handoff_clone_vs_move`（ignored）：按真实 restore 尺寸 `966×673×4` 对比旧克隆构造与新的所有权移动，40 reps，校验字节一致并输出 avg/p50/p95/max。

---

## 二、完整快照所有权图与生命周期分析

### 2.1 Restore 路径（本阶段优化对象）

```text
[目标进程 Hook 线程 begin_animation(is_restore=true)]
  - header: width=0, height=0, stride=0; pixel_bytes=0（不写像素）
  - 创建命名 section（仅 header）、5 个事件；PostMessage(daemon, pid/seq)
  - 将 section/事件句柄交给 Hook cleanup 线程
  - 等待 mapped_event / done_event（超时看门狗）
        │  mpsc::Sender<(pid, seq)>（注册窗口消息回调）
        ▼
[daemon 单 worker 线程 lumen-anim-worker / handle_event(pid, seq)]
  1) open_snapshot(pid, seq)
     - OpenFileMappingW(FILE_MAP_READ) + MapViewOfFile
     - 读 header；因 restore 的 width/height=0，pixels 保持空 Vec（无 to_vec 分配/复制）
     - UnmapViewOfFile + CloseHandle；返回 (header, Vec::new(), HookEvent)
     - 发出 mapped_event → Hook cleanup 线程可关闭 section
  2) restore 分支
     - 等待窗口非 iconic（≤300ms）；用 GetExtendedFrameRect/GetWindowRect 更新 header
     - capture::capture_window_auto(hwnd)
         └─ capture_window(hwnd, ext, raw):
              GetDC/CreateCompatibleDC/CreateDIBSection(raw_w×raw_h×4)
              PrintWindow(PW_RENDERFULLCONTENT) → DIB 像素
              分配 out: Vec<u8> (w×h×4)；DIB → out 逐像素复制（必须：DIB 随函数返回释放）
              可选零 alpha 强制不透明第二遍
              SelectObject/DeleteObject/DeleteDC/ReleaseDC 释放 GDI
              返回 Snapshot { pixels: out, width, height, stride, rect, ... }（out 唯一所有者）
     - [旧] source = FrameSource::from_snapshot(&snap)
            └─ 借用 snap，snap.pixels.clone() → 新 Vec 分配 + 全量 memcpy
            └─ 离开 match 分支时 snap 析构，释放原 out；source 持有 clone（交接瞬间两份像素缓冲）
     - [新] source = FrameSource::from_snapshot(snap)
            └─ 按值消费 Snapshot，移动 snap.pixels 到 source（同一堆分配，指针不变）
            └─ 其余 Copy 字段按值复制；Snapshot 无 Drop，无额外清理；交接瞬间仅一份像素缓冲
  3) source 后续校验：!source.rect.is_valid() / width==0 / height==0 → rollback_event + return
  4) target_for(&header) 失败 → rollback_event + return
  5) 打开/渲染：
     render::render_genie(&source, &opts)
        └─ 同线程同步调用；仅借用 source.pixels 读取采样；函数内创建/销毁 ghost DIB 等
        └─ 返回 Result<RenderMetrics, String> 后才继续 handle_event
  6) 关闭 4 个事件句柄；按结果记录 ANIM/metrics 或 rollback_event；函数返回时 source 析构
     → 唯一 Vec 释放（成功/失败/回滚所有路径一致）
```

### 2.2 所有权角色表

| 对象/阶段 | 创建者 | 所有者 | 借用者 | 销毁者 / 时机 |
| :--- | :--- | :--- | :--- | :--- |
| Hook restore section（仅 header） | Hook 目标进程 `begin_animation` | Hook（`SharedSection`/`DoneHandles`） | daemon `open_snapshot` 只读映射（读完立即解除映射） | Hook cleanup 线程在 `mapped_event`/`done_event` 后关闭；daemon 未持有 section |
| `Snapshot`（restore） | daemon worker `capture_window` | `handle_event` 的 `Ok(snap)` 局部绑定（单线程独占） | `snap.success`/字段读取；随后被 `from_snapshot` 按值消费 | 移动 `pixels` 后其余字段在绑定/调用点析构；`Vec` 所有权转入 `FrameSource` |
| `Snapshot.pixels`（out Vec） | `capture_window` `vec![0u8; w*h*4]` | 旧：`snap` 与 `FrameSource`（clone 后两份）；新：`FrameSource` 唯一 | `render_genie(&source, &opts)` 只读 `&[u8]` | 旧：`snap` 离开分支时释放原 Vec，`source` 返回时释放 clone；新：`source` 返回时释放唯一 Vec |
| `FrameSource`（restore） | `handle_event` 局部变量（line 370 声明，restore 分支赋值） | `handle_event` 栈帧（worker 线程独占） | `render_genie` 同步借用；`target_for`/日志仅读 `source.rect` | `handle_event` 返回（正常、`rollback_event`、`render_fail` 等所有路径）时析构 |
| 事件句柄（first_frame/done/uncloak/uncloaked） | Hook 创建；daemon `OpenEventW` | `handle_event` 局部 `HANDLE` | 传入 `RenderOptions`（仅同步 `render_genie` 使用） | `handle_event` 在 `render_genie` 返回后立即 `CloseHandle`（本阶段未改） |

### 2.3 跨线程 / 异步与失败路径约束

- **单 worker 串行**：`run_daemon` 仅启动一个 `lumen-anim-worker`，从 `mpsc::Receiver` 顺序取 `(pid, seq)` 并阻塞执行 `handle_event`；在 `handle_event` 返回前不会开始下一个事件。`FrameSource` 从不进入队列、不跨线程发送、不存入静态缓存/全局表，因此不存在多窗口并发同时持有/串用同一快照。
- **同步渲染借用**：`render_genie(&source, &opts)` 在当前线程同步运行，返回 `RenderMetrics`/`Err` 后不再保留对 `source` 的任何引用；不存在把 `&source` 或像素指针传给后台线程/异步任务的情况。
- **失败与回滚**：
  - `capture_window_auto` 返回 `Err`：`snap` 不存在，走 `rollback_event`；无快照所有权问题。
  - `snap.success=false`：仅打印日志，像素仍被移动进 `source`，渲染/后续行为与旧版一致（旧版也是克隆同一像素）。
  - 空快照 / `target_for` 失败：`source` 已拥有移动后的 Vec；`rollback_event(hwnd,pid,seq,we_cloaked)` 执行 uncloak→等待 ack ≤150ms→恢复 transitions→signal done；随后 `return`，`source` 正常析构释放 Vec，不会丢失或泄漏。
  - `render_genie` 返回 `Err`：同上，`rollback_event` 后 `source` 析构；若 render 内部已执行 teardown 也不影响像素所有权。
  - 无 `Drop` 实现导致的二次释放；移动后不再访问 `snap.pixels`；Rust 编译器保证部分移动后的字段访问合法（仅访问未移动的 Copy 字段）。
- **生命周期延长风险**：无。旧版 `source` 持有 clone 直到 `handle_event` 结束，新版持有原 Vec 到同一时点，生命周期长度相同；交接阶段反而少一份存活缓冲，内存峰值不增加。
- **Minimize 路径（未改）**：Hook 写共享段；`open_snapshot` 用 `to_vec()` 复制（共享段必须解除映射并让 Hook 关闭，跨进程无法移动所有权），随后直接 `FrameSource { ..., pixels }` 结构体字面量移动，本来就没有额外 clone；本阶段未触碰。

---

## 三、复制量、分配量与内存峰值

### 3.1 确定性复制/分配变化（实测窗口）

- 实测 restore 源窗口/快照：`win = (107,100)-(1073,773)`，`width=966, height=673, stride=3864`，`pixels = 966×673×4 = 2,600,472` 字节（所有 E2E 与内存探针日志一致）。
- 每次 restore 像素缓冲分配与复制：

| 项目 | 优化前 | 优化后 | 变化 |
| :--- | ---: | ---: | ---: |
| capture DIB→`out` Vec 分配 | 1 次 / 2,600,472 B | 1 次 / 2,600,472 B | 不变（必要：DIB 需释放） |
| capture DIB→`out` 复制字节 | 2,600,472 B | 2,600,472 B | 不变 |
| `FrameSource` 交接新增分配 | **1 次 / 2,600,472 B** | **0 次 / 0 B** | **-1 次分配** |
| `FrameSource` 交接复制字节 | **2,600,472 B** | **0 B** | **-2,600,472 B (-50% 总像素复制)** |
| 快照路径像素缓冲分配合计 | 2 次 | 1 次 | -1 次（-50%） |
| 像素复制合计（DIB→out + 交接） | 5,200,944 B | 2,600,472 B | **-2,600,472 B (-50%)** |
| 交接阶段同时存活像素缓冲峰值 | 5,200,944 B（out + clone） | 2,600,472 B（仅 out） | **-2,600,472 B（-2,539.5 KiB ≈ -2.48 MiB，-50%）** |

- 单元测试 `from_snapshot_transfers_pixels_without_reallocation` 断言移动前后 `Vec::as_ptr()` 相同，证明 0 次新分配/复制；受控基准对比 40 次输出像素内容 mismatch=0。

### 3.2 整进程 Private Bytes / Working Set 峰值（公平内存探针）

测量脚本 `target/p2c_cpu2_evidence/mem_probe.py`：真实 app + daemon/hook；先固定光标 `(400,300)` 并做一次 warmup（minimize→等待 UIA→restore）使基线/优化均解析到同一 `target_x=693`、同一画布 `1136×965`；随后 phase=active 下执行 6 个 measured minimize/restore 周期（dwell 0.75s，duration 350ms，tiles 24），每 ~1ms 采样 `GetProcessMemoryInfo`（PrivateUsage、PeakPagefileUsage、WorkingSetSize、PeakWorkingSetSize）与句柄数。3 轮独立进程 baseline（使用保存的 `lumendockd_baseline.exe`）与 3 轮 optimized（当前 release 二进制）：

| 指标（MB，除 handles） | baseline 1 / 2 / 3 | baseline 中位/均值 | optimized 1 / 2 / 3 | optimized 中位/均值 | 变化 |
| :--- | :--- | ---: | :--- | ---: | ---: |
| `active_private_max` | 9.199 / 9.223 / 9.430 | 9.223 / 9.284 | 9.426 / 9.176 / 9.211 | 9.211 / 9.271 | -0.1%（噪声内） |
| `active_ws_max` | 27.902 / 27.918 / 27.969 | 27.918 / 27.930 | 27.961 / 27.863 / 27.902 | 27.902 / 27.909 | -0.1%（噪声内） |
| `peak_pagefile_mb`（整进程高水位） | 9.199 / 9.223 / 9.430 | 9.223 / 9.284 | 9.426 / 9.176 / 9.211 | 9.211 / 9.271 | -0.1%（噪声内） |
| `idle_private_mb`（warmup 后） | 2.508 / 2.531 / 2.742 | 2.531 / 2.594 | 2.734 / 2.488 / 2.523 | 2.523 / 2.582 | 噪声内 |
| `post_private_mb` | 2.508 / 2.531 / 2.742 | 2.531 / 2.594 | 2.734 / 2.488 / 2.523 | 2.523 / 2.582 | 噪声内 |
| `handles_max` | 189 / 189 / 190 | 189 | 189 / 189 / 189 | 189 | 持平 |
| 每轮 restore 快照字节 | 2,600,472 × 7 | — | 2,600,472 × 7 | — | 一致 |

**结论与解释（如实）**：整进程 Private Bytes/Working Set 峰值**没有可测下降**。原因是 E2E 进程峰值出现在 `render_genie` 阶段：ghost 画布 DIB `1136×965×4 ≈ 4.38MB` + 源快照 `2.60MB` + 进程/堆基线/临时对象 `≈2.2MB`，合计约 9.2MB；而 restore 快照交接瞬时（旧 out+clone `≈4.96MiB`、新 out `≈2.48MiB`）加上基线仍低于渲染阶段峰值，被后者掩盖。优化确实将**快照交接阶段**的瞬时像素缓冲峰值减半（-2.48MiB），并消除对应分配/复制；但不宣称整进程峰值下降。

---

## 四、性能数据（Restore 交接与首帧）

### 4.1 受控同输入交接基准（精确测量被消除的工作）

命令：`cargo test --release -p lumendockd bench_snapshot_handoff_clone_vs_move -- --ignored --nocapture`；输出见 `target/p2c_cpu2_evidence/handoff_bench_raw.txt`：

```text
HANDOFF_JSON {"snapshot_bytes":2600472,"reps":40,"mismatches":0,
"clone":{"avg":0.5485,"p50":0.5622,"p95":0.6627,"max":0.7442},
"move":{"avg":0.0003,"p50":0.0000,"p95":0.0001,"max":0.0119}}
```

| 指标 (ms) | 旧路径：`pixels.clone()` + 构造 `FrameSource` | 新路径：按值移动 `from_snapshot` | 节省 |
| :--- | ---: | ---: | ---: |
| avg | 0.5485 | 0.0003 | **-0.5482** |
| p50 | 0.5622 | 0.0000 | -0.5622 |
| p95 | 0.6627 | 0.0001 | -0.6626 |
| max | 0.7442 | 0.0119 | -0.7323 |
| mismatch | — | — | 0（40 reps 全量字节比较） |

该耗时位于 restore 捕获之后、`render_genie` 之前，是触发 restore 到首帧呈现路径上的确定性开销；新旧像素内容完全一致（mismatch=0）。

### 4.2 真实 E2E：Restore 首帧与整体指标（公平基线 vs 优化）

协议：`scripts/e2e_test.py --cycles 10 --dwell 0.8 --tiles 24 --duration-ms 350`；baseline 3 轮（`baseline_e2e_fair_1..3`，使用保存的 `lumendockd_baseline.exe`）与 optimized 3 轮（`optimized_e2e_1..3`）。所有运行 `target_x=693`、`canvas=1136x965`、源窗口 `966×673`；每轮首条 minimize 的既有 `target_fail:target_unresolved` 均被排除（baseline/optimized 各 3/60 行）；有效样本 minimize 27/27、restore 30/30。

Restore（kind=2）跨动画均值：

| 指标 | baseline avg (n=30) | optimized avg (n=30) | 变化 | 说明 |
| :--- | ---: | ---: | ---: | :--- |
| `capture_ms` | 26.480 | 27.484 | +3.8% | `capture_window_auto` 本身未改；运行抖动 |
| `first_frame_ms` | 23.003 | 23.117 | +0.5% | `render_genie` 内部首帧指标，起点在克隆之后，按预期不受本优化影响 |
| `first_total_ms` | 13.130 | 13.279 | +1.1% | 同上 |
| `first_raster_ms` | 1.001 | 1.005 | +0.4% | 渲染算法未改 |
| `first_submit_ms` | 2.457 | 2.503 | +1.9% | ULW 未改，噪声 |
| `first_dwmflush_ms` | 7.459 | 7.478 | +0.3% | 未改 |
| `total_ms` | 368.716 | 369.028 | +0.1% | 动画时长稳定 ~369ms |
| `worker_total_ms` | 409.975 | 411.120 | +0.3% | 含 capture + 交接 + 动画 + 收尾；被 ~369ms 动画主导 |
| `worker_residual_ms` (`worker_total - total - capture`) | 14.780 | 14.607 | -1.2% | 含交接 + target/事件/日志开销；0.55ms 节省被数 ms 抖动掩盖 |
| `steady_raster_p50` | 7.139 | 7.692 | +7.7% | 渲染路径未改，属 E2E 运行间抖动（CPU-1 报告已记录 ±10% 级抖动） |
| `steady_raster_p95` | 10.654 | 11.075 | +4.0% | 同上 |
| `dropped` | 1.000 | 1.000 | 0.0% | 恢复段仍偶发 1 次 |
| `frames_pres` | 21.000 | 21.000 | 0.0% | 动画完成行为一致 |

Minimize（kind=1，本阶段未改）样本同样全部通过；各项首帧/稳态指标差异为噪声级（如 `worker_total_ms` 375.485→375.893，+0.1%；`total_ms` 360.102→360.390，+0.1%），无回归。

**诚实结论**：受控交接基准稳定显示每次 restore 在渲染开始前节省约 0.55ms（p95 0.66ms）；但在真实 E2E 中，触发到首帧路径被约 26ms 捕获、约 23ms 首帧/渲染以及系统调度抖动主导，0.55ms 收益落在噪声内，**无法从 E2E 首帧均值中稳定读出**；同时确认没有行为变化或性能回归。`render_genie` 首帧指标起点位于交接之后，本就不应因本次优化变化。

### 4.3 渲染输出与动画行为不变

- 渲染算法（`raster_tri`、`render_frame`、`render_genie` 帧循环、60Hz 上限、时间曲线、warp grid、视觉参数、窗口/cloak 流程）本阶段均未编辑；CPU-1 的字节一致性单测（`render_sequences_byte_identical_to_full_clear_reference`、`raster_edge_precompute_matches_reference_all_cases`、`empty_and_degenerate_bbox_reset_handles_stale_pixels`、`transparent_alpha_bytes_are_preserved_exactly`）全部继续通过，0 字节差异。
- 新增 `from_snapshot_transfers_pixels_without_reallocation` 证明所有权移动后像素内容/字段不变且未重新分配。
- E2E 所有周期窗口状态、帧数、首帧/稳态流程与基线一致（除正常运行抖动）。

---

## 五、E2E、回滚、超时与多窗口隔离验证

### 5.1 常规 Restore / Minimize 真实 E2E

- baseline 3 轮 + optimized 3 轮，每轮 10 cycles；6 轮 `e2_results.json` 全部 `all_iconic_min/all_not_iconic_rest/all_visible_rest/all_uncloaked_rest/app_alive/daemon_alive = true`。
- 优化 3 轮 daemon 日志：`[worker] render error` 0 条、`uncloak ack timeout` 0 条；`failed_rows` 仅每轮首条既有 `target_fail:target_unresolved`（baseline/optimized 各 3 条，属 P2-B 既有启动定位行为，不计入动画指标）。

### 5.2 Restore 失败回滚（`target_unresolved`）

脚本：`target/p2c_cpu2_evidence/rollback_test.py`，结果 `target/p2c_cpu2_evidence/rollback/results.json`：

- 启动新 app/daemon，光标移到任务栏外 `(400,300)`（缓存空），连续发送 `WM_APP_MINIMIZE` 后 50ms 内发送 `WM_APP_RESTORE`；
- 两条事件均命中 `target_for failed: target_unresolved`（metrics `target_fail_seqs=["1","2"]`），走 `rollback_event`（uncloak→等待 ack→transitions→done）；
- 从发送 restore 到窗口满足 `visible && !iconic && cloak=0` 实测 **73.24ms**（<1000ms 阈值，未触发 Hook 5s 看门狗等待）；
- 等待 UIA 解析（`UIA_RESOLVED`）后，再执行 minimize/restore 各 1 次均成功产生 `ANIM`（`anim_kinds=["minimize","restore"]`），最终窗口可见、未最小化、未 cloaked；
- `render_errors=0`、`uncloak_timeout=0`，app 存活。证明 restore 失败路径下移动后的快照/窗口资源正常释放、窗口不会滞留 cloaked。

### 5.3 超时 / 崩溃看门狗回滚

命令与结果（`target/p2c_cpu2_evidence/crash/`）：

- `python scripts/crash_test.py --mode minimize --out target/p2c_cpu2_evidence/crash`：`ok=true`、`recovered_at_s=0.136`、`app_alive=true`；
- `python scripts/crash_test.py --mode restore --out target/p2c_cpu2_evidence/crash`：`ok=true`、`recovered_at_s=0.187`、`app_alive=true`。

两项均在动画进行中（kill-delay 0.12s）强杀 daemon，Hook 看门狗在超时路径内清除 cloak/transitions，目标窗口恢复可用；本阶段未改 Hook/看门狗/状态机。

### 5.4 多窗口并发隔离

脚本：`target/p2c_cpu2_evidence/multiwindow_test.py`，结果 `target/p2c_cpu2_evidence/multiwindow/results.json`：

- 两个独立可执行副本（`lumen-test-app-a.exe` / `lumen-test-app-b.exe`，标题 "Lumen Multi A"/"Lumen Multi B"），经 `MoveWindow` 设为不同尺寸：A `886×593`、B `606×453`；daemon 同时注入两个 PID；光标在任务栏外，UIA 分别解析出不同目标：A `target_x=693`、B `target_x=737`；
- 预热缓存后执行 3 轮背靠背并发事件（同一时刻先后 PostMessage A/B minimize，等待 1.2s 后再背靠背 restore A/B）；
- 结果：3 轮 `all_rounds_state_ok=true`（每轮 A/B min 后均 iconic/visible/cloak=0，restore 后均 !iconic/visible/cloak=0，双 app 存活）；`pair_ok=true`（每条 ANIM 的 hwnd/pid 配对与启动一致，无未知 hwnd）；`dims_disjoint=true`（A 的 ANIM `win` 全为 `886×593`，B 全为 `606×453`，无交叉）；计数 `a_min=3, a_rest=4, b_min=3, b_rest=4`（各含 1 次 warmup restore）；`render_errors=0`。
- 结合单 worker 串行架构（上一事件 `handle_event` 返回并释放 `source` 后才处理下一事件），证明快照所有权移动不会造成多窗口快照/目标串用。

### 5.5 编译与测试

| 步骤 | 命令 | 退出码 | 结果 |
| :--- | :--- | ---: | :--- |
| Release 构建 | `cargo build --release` | 0 | `Finished release profile`，生成 `target/release/lumendockd.exe` |
| Daemon 单测 | `cargo test -p lumendockd` | 0 | **16 passed; 0 failed; 2 ignored**（ignored：CPU-1 渲染基准、本阶段交接基准） |
| Workspace 单测 | `cargo test --workspace` | 0 | 全部通过：geometry 5 passed；lumendockd 16 passed + 2 ignored；hook/protocol/test-app 0 passed；doc-tests 0 passed |
| 受控交接基准 | `cargo test --release -p lumendockd bench_snapshot_handoff_clone_vs_move -- --ignored --nocapture` | 0 | 40 reps，mismatch=0，数据见 4.1 |
| 基线 E2E ×3 | `python -X utf8 scripts/e2e_test.py --cycles 10 --dwell 0.8 --tiles 24 --duration-ms 350 --out target/p2c_cpu2_evidence/baseline_e2e_fair_N`（使用保存的 baseline exe） | 0 | 全部 SUMMARY true |
| 优化 E2E ×3 | 同上，输出 `optimized_e2e_N` | 0 | 全部 SUMMARY true |
| 失败回滚 | `python -X utf8 target/p2c_cpu2_evidence/rollback_test.py --out target/p2c_cpu2_evidence/rollback` | 0 | `ok=true`, recovered 73.24ms |
| 崩溃/超时回滚 | `python scripts/crash_test.py --mode minimize|restore --out target/p2c_cpu2_evidence/crash` | 0 / 0 | 两模式 `ok=true`（0.136s / 0.187s） |
| 多窗口隔离 | `python -X utf8 target/p2c_cpu2_evidence/multiwindow_test.py --out target/p2c_cpu2_evidence/multiwindow` | 0 | 3 轮全部通过，pair/dims 隔离成立 |
| 内存探针 | `python -X utf8 target/p2c_cpu2_evidence/mem_probe.py --out target/p2c_cpu2_evidence/{baseline,optimized}_mem2_N --cycles 6` | 0 | 见 3.2（baseline/optimized 各 3 轮，同 target/canvas） |

---

## 六、结论与限制

### 6.1 最终结论：**PASS**

- **安全性**：安全 Rust 所有权转移，未新增 `unsafe`；单 worker 串行 + 同步渲染借用保证唯一所有权；失败/回滚/超时/多窗口测试全部通过；指针等价单测证明移动未重新分配。
- **收益确定性**：每次 restore 消除 1 次 2,600,472 字节堆分配与 2,600,472 字节 memcpy（交接阶段像素缓冲峰值 5,200,944→2,600,472 字节，-50%）；受控基准稳定显示交接耗时 0.5485→0.0003ms（avg，p95 0.6627→0.0001ms），40 reps 输出字节一致。
- **无回归**：渲染输出/算法不变（CPU-1 字节一致性单测通过）；E2E 全部周期状态/动画完成一致；回滚与看门狗测试通过；所有权生命周期未延长，反而减少交接期瞬时内存。

### 6.2 限制与未测项（如实记录）

1. **整进程 Private Bytes/Working Set 峰值无显著下降**：实测约 9.2MB 峰值由 `render_genie` 画布 DIB + 源快照 + 进程基线决定，高于交接瞬时；本优化只降低交接阶段瞬时像素缓冲（-2.48MiB）和分配/复制，不宣称整进程峰值下降。
2. **E2E 首帧均值无可测改善**：0.55ms 交接节省被 ~26ms capture、~23ms 首帧/渲染及系统抖动淹没；`render_genie` 内部 `first_frame_ms`/`first_total_ms` 起点在交接之后，按设计不受影响。受控交接基准是更直接的收益证据。
3. **`capture_window` 的 DIB→out 复制保留**：DIB 必须在 capture 返回前释放，避免持有 GDI 资源跨动画；若未来要进一步消除该复制需重新设计 GDI 生命周期（不在本阶段范围）。
4. **未直接故障注入 `capture_fail`/`render_fail` 分支**：通过共享的 `rollback_event` 路径（`target_unresolved` 两次 + daemon 崩溃看门狗）验证回滚；`capture_fail`/`render_fail` 代码未改且错误返回同样在 `source` 作用域内释放。
5. **样本与噪声**：E2E 基线/优化各 3 轮×10 周期；期间发现 Windows 任务栏按钮位置会随环境从 649 漂移到 693（画布 1122→1136），已通过重跑 `baseline_e2e_fair_1..3` 使两者同 `target_x=693`/同画布 `1136×965`；早期 `baseline_e2e_1..3` 与 `baseline_mem_1..3/optimized_mem_1..3` 因目标/光标条件不一致仅保留为历史，不参与结论。

---

## 七、证据清单

均在 `target/p2c_cpu2_evidence/`：

- 基线源码/二进制：`daemon.rs.baseline`、`render.rs.baseline`、`lumendockd_baseline.exe`、`lumendockd_optimized.exe`。
- 受控交接基准：`handoff_bench_raw.txt`（`HANDOFF_JSON`）。
- E2E 公平对比：`baseline_e2e_fair_{1..3}/`、`optimized_e2e_{1..3}/`、`e2e_comparison.json`、`analyze_cpu2_e2e.py`（历史：`baseline_e2e_{1..3}/`）。
- 内存探针：`baseline_mem2_{1..3}/`、`optimized_mem2_{1..3}/`（`memory.json`、`samples.csv`、`daemon.log`）、`mem_probe.py`、`summarize_mem.py`（历史无效条件：`baseline_mem_{1..3}/`、`optimized_mem_{1..3}/`）。
- 回滚/超时/隔离：`rollback/results.json`、`crash/crash_minimize.json`、`crash/crash_restore.json`、`multiwindow/results.json`、`rollback_test.py`、`multiwindow_test.py`。
- 测试日志：`daemon_tests_final.txt`、`workspace_tests_final.txt`。

最终范围核对：本阶段仅 `crates/daemon/src/daemon.rs`（1 行）、`crates/daemon/src/render.rs`（`from_snapshot` + 测试）与本报告；无 commit/push，无残留进程，等待人工审核。
