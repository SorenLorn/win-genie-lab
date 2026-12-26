# P2-C-CPU-3：Minimize 快照所有权转移与冗余复制消除报告

> 阶段：P2-C-CPU-3（Minimize 快照所有权分析；评估 `open_snapshot.to_vec()` 能否消除）　|　日期：2026-12-26　|　状态：**未提交、未推送、等待人工审核**
>
> 基线：`main`，HEAD `7b3fda9`。严格保留 P2-A、P2-B、C1-A、C1-B.1、B2、P2-C-CPU-1、P2-C-CPU-2 全部既有未提交改动、报告与 GPU Spike 历史证据。经所有权分析后结论为 **NO-GO（保留现有复制）**，**本阶段未修改任何正式源码**（`daemon.rs` / `render.rs` / `hook/lib.rs` 与本阶段开始时保存的基线拷贝 SHA-256 完全一致）；仅新增本报告与 `target/p2c_cpu3_evidence/` 验证证据。未修改 Hook、通信协议、`SnapshotHeader`、cloak 握手、UIA、GPU Spike、窗口状态机或 Restore 路径；未 commit/push/reset/checkout/stash/clean。

---

## 结论速览

| 项目 | 结论 |
| :--- | :--- |
| **分析对象** | Minimize 路径唯一的大块复制：`crates/daemon/src/daemon.rs` `open_snapshot()` L116 `std::slice::from_raw_parts(base.add(SNAPSHOT_HEADER_SIZE), len).to_vec()`，把 Hook 写入命名共享内存段的 BGRA 像素复制为 daemon 私有 `Vec<u8>`。 |
| **原始缓冲区归属** | 共享内存段 `Local\LumenDock.Snap.{pid}.{seq}` 由**目标进程 Hook** 创建（`CreateFileMappingW`）并写入（`capture_into` 将 `PrintWindow` 的 DIB 直接写入段内像素区，Hook 侧无中间 Vec）；Hook 写头+像素后 `UnmapViewOfFile` 自身视图，只保留 section handle 交给 cleanup 线程，`mapped_event` 后才 `CloseHandle(section)`。Hook 与 daemon 之间跨进程，共享内存**不是** daemon 堆上的 `Vec<u8>`。 |
| **`to_vec()` 的真实用途** | ① 将跨进程共享内存中的只读像素复制到 daemon 自有堆内存，获得合法、可独立生命周期管理的 `Vec<u8>`；② 复制后 `open_snapshot` 立即 `UnmapViewOfFile` + `CloseHandle(hmap)` 并发出 `mapped_event`，使 Hook cleanup 线程可按既有协议立即关闭 section，不依赖 daemon 动画期间继续持有跨进程映射。 |
| **能否安全移除复制** | **不能（在当前约束下 NO-GO，保留原实现）**。① Minimize 路径没有第二个冗余 Vec 或 clone：`open_snapshot` 的 Vec 是最终的 `FrameSource.pixels`，随后被直接所有权移动（`FrameSource { ..., pixels }`），`render_genie` 只借用 `&source.pixels`，不存在 CPU-2 式“先有 Vec 再 clone”的中间复制；消除 `to_vec()` 等于消除唯一一次共享内存→daemon 复制，而不是消除冗余复制。② 无法用安全 Rust `Vec` 所有权移动替代 OS 共享内存：`MapViewOfFile` 返回的内存不属于 Rust 全局分配器，构造 `Vec::from_raw_parts` 会触发对非 Rust 堆的非法释放/未定义行为（必须 unsafe+自定义 guard）。③ 零拷贝替代方案只能让 daemon 在动画全程持有 `MapViewOfFile` 视图/自定义映射 guard，这需要改变 `FrameSource.pixels: Vec<u8>` 结构与渲染 API/测试、引入不安全映射生命周期管理，并改变 `mapped_event` 语义（Hook 注释约定该事件表示 daemon 已打开、映射并**复制**完成）与延长大快照生命周期；均被本阶段“不重构 FrameSource/渲染、不新增不必要 unsafe、不改共享内存协议/握手、不延长大快照生命周期、不引入 Arc/Mutex”明确禁止。 |
| **修改前后复制/分配量** | **未修改源码，修改前后完全一致**。每次 Minimize：Hook 直接写共享段（0 次中间 Vec 分配）；daemon `open_snapshot.to_vec()` 分配 1 次 `Vec` 并复制 `966×673×4 = 2,600,472` 字节（实测测试窗口）；`FrameSource` 构造 0 分配/0 复制（移动）；`render_genie` 全程只读借用 0 复制；总 daemon 像素缓冲分配 1 次、总复制 2,600,472 字节。不存在可安全消除的冗余分配/复制。 |
| **孤立复制成本（仅作信息）** | 对 2,600,472 字节执行 `slice.to_vec()` 的独立 release 基准（40 reps，0 数据差异）：avg **0.8631ms** / p50 0.8632 / p95 1.0851 / max 1.1861，1 次分配/rep。这说明若未来放宽约束（协议/FrameSource/生命周期）零拷贝理论上有约 0.5–0.9ms/snapshot 空间，但本阶段**不能**安全取得该收益，不宣称收益。 |
| **首帧 / 稳态 / 内存峰值变化** | 因无代码改动，全部与基线相同：Minimize 真实 E2E（2 轮×10 周期，target_x=517，canvas=1126×965）：`first_frame_ms` avg 9.174 / `first_total_ms` 31.958 / `first_raster_ms` 13.878 / `steady_raster_p50` 6.874 / `steady_raster_p95` 14.209 / `steady_frame_p50` 8.053 / `steady_frame_p95` 15.564；内存探针 2 轮：`active_private_max` 9.383 / 9.156 MB、`active_ws_max` 27.812 / 27.789 MB、`handles_max` 189、`idle/post private` 2.727 / 2.504 MB。**前后变化均为 0**（源码 hash 一致）。 |
| **验证** | `cargo build --release` exit 0；`cargo test -p lumendockd`：**16 passed, 0 failed, 2 ignored**；`cargo test --workspace` 全部通过；真实 Minimize/Restore E2E 2 轮全部 SUMMARY true（0 render 错误 / 0 uncloak 超时）；失败回滚（restore `target_unresolved`）恢复 136.57ms；取消/打断测试通过（最终可见、非 iconic、cloak=0、app alive、0 错误）；崩溃看门狗超时测试 minimize 0.133s / restore 0.185s 均 ok；双窗口并发隔离（A `886×593` target_x=517，B `606×453` target_x=561）3 轮全部通过；首帧像素正确性由 CPU-1 逐字节 oracle 单测持续通过（含 minimize 序列第 0 帧）与路径未改共同保证。 |
| **最终结论** | **NO-GO（保留现有 `open_snapshot.to_vec()` 复制，不修改任何源码）**。理由：Minimize 路径不存在冗余二次复制；唯一复制是跨进程共享内存到 daemon 自有 `Vec` 的必要拷贝；安全消除需要被禁止的协议/FrameSource/渲染/unsafe/生命周期改动。保持原实现是唯一满足安全与范围约束的结论。 |

---

## 一、工作区保护与文件核对

- 开始与结束时：`HEAD 7b3fda9`、分支 `main`。
- `git status --short`（结束时）：
  - 既有修改保持原样：`M crates/daemon/src/daemon.rs`、`M crates/daemon/src/render.rs`、`M crates/daemon/src/uia.rs`、`M crates/hook/src/lib.rs`；
  - 既有未跟踪报告与 `experiments/p2c1-dcomp-spike/` 全部保留；新增本报告 `docs/P2_C_CPU_3_MINIMIZE_SNAPSHOT_OWNERSHIP_REPORT.md`。
- 本阶段开始时保存的基线拷贝（位于 `target/p2c_cpu3_evidence/`）与结束时文件 SHA-256 逐一比对：
  - `daemon.rs.baseline` == `crates/daemon/src/daemon.rs`（identical）；
  - `render.rs.baseline` == `crates/daemon/src/render.rs`（identical）；
  - `hook_lib.rs.baseline` == `crates/hook/src/lib.rs`（identical）；
  - `lumendockd_baseline.exe` == `target/release/lumendockd.exe`（identical）。
- 因此本阶段正式源码 diff 为空；所有“优化前/后”数据在数值上完全一致，报告中明确区分“基线实测/理论成本/不可安全消除原因”，不虚报前后收益。
- 未 commit/push，未 reset/checkout/stash/clean，结束时无残留 `lumendockd` / `lumen-test-app*` / `p2c1-spike` 进程。

---

## 二、Minimize 快照完整生命周期与所有权图

### 2.1 端到端所有权转移图

```text
[A. 目标进程 Hook（最小化拦截，do_minimize_before_original → begin_animation(is_restore=false)）]
  - 计算 ext/raw rect；header.width/height/stride = ext 尺寸；pixel_bytes = w*h*4
  - SharedSection::create(pid, seq, header, pixel_bytes)
      CreateFileMappingW(-1, PAGE_READWRITE, name=Local\LumenDock.Snap.{pid}.{seq})
      MapViewOfFile(FILE_MAP_WRITE|FILE_MAP_READ) → base ptr（Hook 拥有的 mapped view）
      write_unaligned(base, SnapshotHeader)
  - capture_into(hwnd, ext, raw, section.pixels_ptr(), section.pixel_len())
      CreateDIBSection(raw_w×raw_h×4) + PrintWindow(PW_RENDERFULLCONTENT)
      直接把 DIB 像素写入共享段像素区（Hook 侧无中间 Vec）
      释放 DIB/DC；失败则 section.close() + 关闭事件 + 回退原生命周期
  - PostMessageW(daemon_hwnd, msg, seq, pid)
  - section.into_handle()：UnmapViewOfFile(Hook 视图)；仅把 section HANDLE 交给 cleanup 线程
  - Hook UI 线程立即返回；cleanup 线程等待 mapped_event（≤ MAPPED_WAIT_MS=2000ms）后
    close section_handle + mapped/uncloak 等事件；再等待 done_event（≤5000ms）；
    最后清理 transitions / in_flight / 事件句柄。
  - 契约（Hook 注释 L537-542, L627-629）：PostMessage 前写完并取消映射；PostMessage 后
    不再写该段；daemon 只有在打开、映射并复制后才 signal mapped；若等待超时，最坏是
    daemon 后续 OpenFileMappingW 失败/动画丢弃，不能产生撕裂读。
        │  PostMessageW → daemon 注册窗口消息
        ▼
[B. daemon UI 线程 daemon_wndproc]
  - 收到 hook_msg → 通过全局 EVENT_SENDER（Mutex 内 mpsc::Sender）发送 (pid, seq)
  - 不访问共享段；立即返回消息循环
        │  mpsc::Receiver（单 worker 串行消费）
        ▼
[C. daemon 单 worker 线程 lumen-anim-worker → handle_event(pid, seq)]
  1) open_snapshot(pid, seq):
       OpenFileMappingW(FILE_MAP_READ) → hmap
       MapViewOfFile(hmap, FILE_MAP_READ) → view（daemon 只读映射）
       读 SnapshotHeader（magic/version/stride/尺寸校验）
       pixels = slice::from_raw_parts(base + SNAPSHOT_HEADER_SIZE, stride*height).to_vec()
         └─ 分配 daemon 堆 Vec<u8>（2,600,472B），从共享内存复制全部像素  ← 唯一复制
       UnmapViewOfFile(view); CloseHandle(hmap)
       构造 HookEvent 返回 (header, pixels, ev)
       （失败路径：Unmap/Close 后返回 Err；handle_event 记录并返回，无动画）
  2) signal_named_event(mapped_event_name(pid, seq))
       → Hook cleanup 线程得知 daemon 已复制并解除映射，可关闭 section_handle
  3) 校验 hwnd 存在/有效；minimize 分支：
       source = FrameSource { width: header.width, height: header.height,
                              stride: header.stride, pixels, rect: header.rect }
       └─ 直接移动 pixels Vec（0 次 clone、0 次重新分配、0 次构造第二个 FrameSource）
  4) 校验 source.rect/width/height；空快照 → rollback_event + metrics + return（source 释放）
  5) target_for(&header)（若缓存未命中且光标不在任务栏 → 返回 target_unresolved）
       → rollback_event(hwnd, pid, seq, we_cloaked=false)：恢复 transitions、signal done；
         source 随作用域返回释放；Hook cleanup 线程完成收尾，窗口保持原原生最小化。
  6) 打开事件；mon_union 等；render_genie(&source, &opts)（同线程同步调用）
       render_genie 只读借用 &source.pixels：
         - 首帧：warp_grid + render_frame（全清后 raster_tri 采样 source.pixels）→
           CreateWindowExW ghost (LAYERED) + UpdateLayeredWindow；首帧 ShowWindow/DwmFlush
         - 后续稳态帧：继续只读采样 source.pixels；60Hz pacing；无 source 修改/复制
         - 动画结束：minimize 无需 uncloak；DestroyWindow(ghost)、恢复 transitions、
           释放 DIB/DC、计算 metrics、signal done_event，返回 Result<RenderMetrics, String>
  7) handle_event 关闭 4 个事件句柄；成功写 ANIM + metrics；Err → rollback_event；
     函数返回时 source 析构 → 唯一 pixels Vec 释放；Hook cleanup 收到 done 后完成清理。
```

### 2.2 所有权角色表（Minimize）

| 对象/阶段 | 创建者 | 所有者 | 借用/访问者 | 销毁者 / 时机 |
| :--- | :--- | :--- | :--- | :--- |
| 命名共享段 `Local\LumenDock.Snap.{pid}.{seq}` | 目标进程 Hook `SharedSection::create` | Hook 进程（内核 section 对象；Hook 持有 HANDLE） | Hook 写入视图（写完后 `into_handle` 取消映射）；daemon `open_snapshot` 以只读 `MapViewOfFile` 访问（复制完立即解除映射） | Hook cleanup 线程在 `mapped_event`（或 2s 超时）后 `CloseHandle(section)`；若 daemon 仍持有映射则 section 对象因映射引用仍存活，但本实现复制后立即解除映射，无跨动画共享映射 |
| 共享段像素区（`width×height×4`） | Hook `capture_into` 直接写入 | 同上，OS 共享内存 | Hook 写入一次；daemon `to_vec` 只读一次 | 随 section 关闭/视图解除释放 |
| `pixels: Vec<u8>`（Minimize 快照） | daemon worker `open_snapshot` `.to_vec()`（1 次分配+复制） | `handle_event` 局部绑定 `pixels` → 立即所有权移动给 `FrameSource.pixels` | `open_snapshot` 构造；`FrameSource` 移动；`render_genie` 只读 `&[u8]` | `handle_event` 返回（成功、`empty_snapshot`、`target_fail`、`render_fail`、rollback 所有路径）时由 `source` Drop 释放 |
| `FrameSource` | `handle_event` minimize 分支结构体字面量 | `handle_event` 栈帧（worker 单线程独占） | `render_genie(&source, &opts)` 同步借用 | `handle_event` 返回时析构 |
| 事件句柄（mapped/first_frame/done/uncloak/uncloaked） | Hook `create_event`；daemon `OpenEventW` | Hook cleanup 线程持有创建句柄；daemon 局部 `HANDLE` | daemon 通过 `SetEvent/WaitForSingleObject` | daemon 在 `render_genie` 返回后 `CloseHandle`；Hook cleanup 在收尾阶段关闭 |
| 各阶段中间缓冲 | Hook：无（DIB 直接写共享段）；daemon：`open_snapshot` 的 Vec 即最终像素缓冲 | — | — | 不存在额外大块中间 Vec |

### 2.3 多窗口并发、超时与失败路径

- **多窗口并发**：每个 Hook 事件有唯一 `(pid, seq)` → 唯一 section 名与事件名；daemon 只有单 worker 串行从 mpsc 取事件，`handle_event` 返回并释放 `source` 后才处理下一事件；无快照缓存/全局表，`FrameSource` 不跨线程、不入队，因此两个窗口的快照不会共享或被同时消费。若前一个动画阻塞队列超过 Hook `MAPPED_WAIT_MS=2000ms`，Hook cleanup 关闭 section，后续窗口 `open_snapshot` 失败、动画丢弃，该窗口保持原生最小化且 `rollback_event`/Hook watchdog 保证不滞留 cloak（P2-A 已测，本阶段复测多窗口与回滚均通过）。
- **超时**：Hook cleanup 线程等待 `mapped_event` 有界超时并关闭 section；daemon 若在 section 关闭后 `OpenFileMappingW/MapViewOfFile` 失败则返回 Err；不会读取已释放段（复制发生在 daemon 仍持有 view 且 Hook 尚未关闭 section 的窗口内；Hook 关闭自身 handle 也不使 daemon 已持 view 失效，但本实现复制后立即解除 view）。
- **取消/打断**：同一窗口 Hook `in_flight` 去重；daemon 单 worker 串行；`render_genie` 结束/失败均按路径释放 source；取消/打断测试（见 5.2）验证无卡死/cloak 残留。
- **失败回滚/窗口 uncloak**：minimize 的 `we_cloaked=false`，`rollback_event` 仅恢复 transitions 并 signal done（不发送 uncloak）；restore 的 uncloak 握手未改。Minimize 失败/成功都不会让窗口滞留 cloak；本次实测全周期通过。

---

## 三、为什么 `open_snapshot.to_vec()` 存在、能否安全移除

### 3.1 真实用途

1. **跨进程映射 → 私有所有权**：像素由目标进程 Hook 写入 pagefile-backed 命名 section；daemon 通过 `MapViewOfFile` 得到的只是只读虚拟地址区间，其背后内存不是 Rust 全局分配器分配的堆块。`FrameSource` 需要拥有 `Vec<u8>` 供 `render_genie` 在整个动画期间（约 360–370ms、20–22 帧）安全读取；`to_vec()` 是将其复制为合法 daemon 堆 `Vec<u8>` 的最小、安全操作。
2. **释放共享映射并履行 `mapped_event` 契约**：复制后 `open_snapshot` 立即 `UnmapViewOfFile`/`CloseHandle(hmap)`，随后 `handle_event` 发出 `mapped_event`；Hook cleanup 线程按约定（注释 L307-309、L537-542、L627-629）在 `mapped_event` 后关闭 section handle。当前实现下 daemon 不跨帧持有映射或 section，Hook 可及时回收共享对象（避免占用共享提交/句柄/生命周期）。
3. **无额外冗余**：Minimize 分支 `FrameSource { width, height, stride, pixels, rect }` 直接移动 `pixels`；没有 `from_snapshot` 式 clone，没有中间 Vec，没有再构造第二个 `FrameSource`；`render_genie` 只以 `&[u8]` 读取。因此 `to_vec()` 是 Minimize 路径**唯一**的快照像素复制，而不是可删除的冗余复制。

### 3.2 可否消除？逐方案排除

| 方案 | 可行性结论 |
| :--- | :--- |
| **A. 直接移动原缓冲区所有权（安全 Rust `Vec` 转移）** | **不可行**：原始像素位于另一进程创建的 OS 共享段，daemon 并不拥有可按 Rust `Vec` 规则释放的分配。`Vec::from_raw_parts` 构造的 Vec 在 Drop 时会调用全局分配器释放共享映射地址 → UB/崩溃；若 `mem::forget` 则泄漏且仍需手工 Unmap/Close。不存在可安全移动的 `Vec<u8>` 所有者。 |
| **B. 保存 `MapViewOfFile` 视图/自定义 MappedSnapshot guard，动画期间直接读取映射（零拷贝）** | 技术上需重写 `open_snapshot` 返回自有 guard、把 `FrameSource.pixels: Vec<u8>` 改为自定义像素缓冲/生命周期类型，并修改渲染 API/测试以借用该 guard；必须使用 unsafe 管理 `MapViewOfFile`/`UnmapViewOfFile`/`CloseHandle` 生命周期；还需改变 `mapped_event` 语义（当前约定为“已打开、映射并复制”，零拷贝将变为“已映射但未复制”），让大快照映射/section 生命周期延长到整个动画（约 370ms+），与 HOOK cleanup/超时/动画失败回滚耦合更复杂。**违反本阶段严格约束**：不重构 FrameSource/渲染、不新增不必要 unsafe、不改共享内存协议/握手、不延长大快照生命周期、不引入额外共享所有权/锁。 |
| **C. 在 Hook/协议侧让 daemon 提供缓冲区或传输句柄** | **禁止**：需要修改 Hook、共享内存协议、`SnapshotHeader` 或跨进程握手；本阶段明确禁止，且 P2-A 已冻结。 |
| **D. 仅把 `to_vec()` 改成其他拷贝写法（如 `Vec::with_capacity + extend_from_slice`/`clone_from_slice`）** | 仍是一次分配+一次完整复制，无实质收益，且会无谓改动已验证路径；不采用。 |
| **E. 保留现有复制** | **采用（NO-GO）**：唯一一次跨进程拷贝必要；不引入 unsafe/协议/生命周期风险；与 Hook 已冻结契约完全一致。 |

### 3.3 复制成本（信息性量化，不计入收益）

- 真实 Minimize 快照尺寸（E2E 日志 `win=(107,100)-(1073,773)`）：`966 × 673 × 4 = 2,600,472` 字节（约 2.48 MiB）。
- 独立 `slice.to_vec()` release 基准（`target/p2c_cpu3_evidence/bench_tovec.rs` / `tovec_bench.txt`，40 reps，数据 mismatch=0）：avg **0.8631ms**、p50 0.8632ms、p95 1.0851ms、max 1.1861ms；1 次堆分配/rep。
- 该成本是跨进程传递 2.48MiB 快照的固有拷贝代价上限量级（实际 daemon 中在 `open_snapshot` 内一次完成，与验证/构造 HookEvent 合计），若未来在放宽约束的新阶段采用映射 guard 才可能消除；本阶段**不宣称获得此收益**。
- **不重复计入 CPU-2 Restore 收益**：CPU-2 已消除的是 Restore 路径 `FrameSource::from_snapshot` 的第二次 clone（out→clone 2,600,472B + 1 次分配）；本报告仅分析 Minimize 路径的 `open_snapshot.to_vec()`（共享段→Vec 2,600,472B + 1 次分配）。两条路径互不相同，本阶段未修改 Restore，也未获得额外复制减少。

---

## 四、分配量、复制字节数、首帧/稳态与内存峰值

### 4.1 优化前后对比（无代码改动 → 完全一致）

| 项目（每个 Minimize 事件） | 本阶段基线 | 本阶段“修改后” | 变化 |
| :--- | ---: | ---: | ---: |
| Hook 侧像素缓冲中间 Vec 分配 | 0 | 0 | 0（`capture_into` 直接写共享段） |
| daemon 共享内存→`Vec` 分配 | **1 次 / 2,600,472 B** | 1 次 / 2,600,472 B | 0（保留） |
| daemon 共享内存→`Vec` 复制字节 | **2,600,472 B** | 2,600,472 B | 0（保留） |
| `FrameSource` 构造额外分配/复制 | 0 / 0 B（移动） | 0 / 0 B | 0 |
| 渲染采样额外 source 复制 | 0 | 0 | 0 |
| Minimize 路径总像素缓冲分配/复制 | 1 次 / 2,600,472 B | 1 次 / 2,600,472 B | **0（无可安全移除的冗余复制）** |

> 说明：本阶段源码 hash 与基线与结束时一致，故前后实测数值相同；不存在的“after 优化”数据不予编造。CPU-2 Restore 的 2,600,472B 节省属于 Restore 路径，不计入本表。

### 4.2 真实 E2E（Minimize / Restore，2 轮×10 周期，基线即最终状态）

协议：`scripts/e2e_test.py --cycles 10 --dwell 0.8 --tiles 24 --duration-ms 350`，输出 `target/p2c_cpu3_evidence/e2e_1`、`e2e_2`。两轮 `target_x=517`、`canvas=1126x965`、源窗口 `966×673`；`e2_results.json` 两轮全部 `all_iconic_min/all_not_iconic_rest/all_visible_rest/all_uncloaked_rest/app_alive/daemon_alive = true`；`failed_rows=2/40` 均为每轮首条既有 `target_fail:target_unresolved`（P2-B 既有启动定位行为），有效样本 minimize 18、restore 20；daemon 日志 `[render]`/render error 0 条、uncloak timeout 0 次。

Minimize（kind=1，n=18）跨样本指标：

| 指标 | avg | p50 | p95 | max |
| :--- | ---: | ---: | ---: | ---: |
| `setup_ms` | 9.165 | 8.480 | 12.010 | 21.230 |
| `first_frame_ms` | 9.174 | 8.490 | 12.020 | 21.240 |
| `first_raster_ms` | 13.878 | 12.200 | 18.260 | 20.790 |
| `first_submit_ms` | 3.288 | 3.170 | 4.270 | 4.320 |
| `first_dwmflush_ms` | 11.034 | 9.810 | 16.860 | 25.270 |
| `first_total_ms` | 31.958 | 30.600 | 40.980 | 41.660 |
| `total_ms` | 357.561 | 357.340 | 364.260 | 366.200 |
| `worker_total_ms`（含共享段复制+动画+收尾） | 375.231 | 376.350 | 385.330 | 386.540 |
| `worker_residual_ms`（不含 total） | 17.670 | — | — | 29.420 |
| `steady_raster_p50` | 6.874 | 6.150 | 9.630 | 12.010 |
| `steady_raster_p95` | 14.209 | 13.720 | 17.850 | 18.680 |
| `steady_frame_p50` | 8.053 | 7.570 | 10.910 | 13.500 |
| `steady_frame_p95` | 15.564 | 15.070 | 18.930 | 20.220 |
| `steady_submit_p50` | 1.121 | 1.090 | 1.450 | 1.510 |
| `dropped`（每次动画） | 0.167 | 0.000 | 1.000 | 2.000 |
| `frames_pres` | 19.444 | 19.000 | 20.000 | 20.000 |
| `steady_n` | 18.444 | 18.000 | 19.000 | 19.000 |

Restore（kind=2，n=20）同期对照：`capture_ms` avg 31.703、`first_frame_ms` 24.752、`first_total_ms` 15.973、`worker_total_ms` 424.015、`steady_raster_p50` 8.745、`steady_raster_p95` 13.325、`dropped` 1.150；与 CPU-2 背景一致（Restore 布局未改，不重复计入 CPU-2 收益）。

> 本次 E2E 运行时机系统负载偏高，稳态/首帧数值较 CPU-2 记录偏高（例如 minimize steady_raster p50 6.874 vs 5.091），但本阶段无任何源码变化，前后 hash 一致，该差异仅反映环境运行波动，不作为优化或回归依据。

### 4.3 内存峰值（2 轮探针）

脚本 `target/p2c_cpu3_evidence/mem_probe.py`（warmup 后 6 个 measured minimize/restore 周期，~1ms 采样；两轮 `target_x=517`、`canvas=1126x965`、每轮 restore snapshot 2,600,472B、handles 189）：

| 指标 | run 1 | run 2 | 说明 |
| :--- | ---: | ---: | :--- |
| `active_private_max_mb` | 9.383 | 9.156 | 由 render_genie 画布 DIB（1126×965×4≈4.35MB）+ Minimize 快照 Vec 2.60MB + 进程/堆基线决定 |
| `active_ws_max_mb` | 27.812 | 27.789 | 同上 |
| `peak_pagefile_mb` | 9.383 | 9.156 | 整进程高水位 |
| `idle_private_mb` / `post_private_mb` | 2.727 / 2.727 | 2.504 / 2.504 | 周期结束后不变 |
| `handles_max` | 189 | 189 | 无句柄增长 |
| `restore_count` / 快照字节 | 7 / 2,600,472 | 7 / 2,600,472 | warmup + 6 cycles |

因源码未改，内存峰值相对基线变化为 0；Minimize `to_vec()` 的 2.60MB 分配属于动画期间快照持有的一部分，且低于渲染阶段总峰值；本阶段不将其错误归因于可消除的峰值问题（若未来采用映射 guard，也需重新测量共享提交/工作集/峰值及生命周期，不能仅看 Private Bytes）。

---

## 五、验证记录（超时、取消、失败回滚、多窗口、首帧像素）

### 5.1 编译与测试

| 步骤 | 命令 | 退出码 | 结果 |
| :--- | :--- | ---: | :--- |
| Release 构建 | `cargo build --release` | 0 | `Finished release profile`；二进制 baseline==current |
| Daemon 单测 | `cargo test -p lumendockd` | 0 | **16 passed; 0 failed; 2 ignored**（ignored：CPU-1 渲染基准、CPU-2 交接基准） |
| Workspace 单测 | `cargo test --workspace` | 0 | 全部通过：geometry 5 passed；lumendockd 16 passed + 2 ignored；hook/protocol/test-app 0；doc-tests 0 |
| `to_vec` 成本基准 | `rustc -O target/p2c_cpu3_evidence/bench_tovec.rs ... && bench_tovec.exe` | 0 | 2,600,472B ×40 reps：1 alloc/rep、mismatch=0、avg 0.8631ms/p95 1.0851ms |
| Minimize/Restore E2E | `python -X utf8 scripts/e2e_test.py --cycles 10 --dwell 0.8 --tiles 24 --duration-ms 350 --out target/p2c_cpu3_evidence/e2e_{1,2}` | 0 / 0 | 两轮 SUMMARY 全 true，METRICS_LINES 21 |
| 内存探针 | `python -X utf8 target/p2c_cpu3_evidence/mem_probe.py --out target/p2c_cpu3_evidence/mem_{1,2} --cycles 6` | 0 / 0 | 见 4.3 |

### 5.2 超时、取消与失败回滚

- **失败回滚（Restore `target_unresolved`）**：`target/p2c_cpu3_evidence/rollback_test.py` → `rollback/results.json`：`ok=true`，`target_fail_seqs=["1","2"]`（minimize+restore 均走 `target_for failed` → `rollback_event`），从发送 restore 到 `visible && !iconic && cloak=0` 实测 **136.57ms**（<1000ms，无 5s 看门狗卡顿）；随后 UIA 解析，正常 minimize/restore 各产生 1 条 ANIM（`anim_lines=2`，`anim_kinds=["minimize","restore"]`）；`render_errors=0`、`uncloak_timeout=0`。
- **取消/打断（900ms 长动画期间 minimize→restore→minimize 重叠）**：`target/p2c_cpu3_evidence/cancel_test.py` → `cancel/results.json`：`ok=true`，`anim_lines=3`，`render_errors=0`、`uncloak_timeout=0`；中途状态 `iconic=true, visible=true, cloak=0, app_alive=true`，最终 `iconic=false, visible=true, cloak=0, app_alive=true`，窗口保持可用、无残留 cloak/transitions 锁死。
- **崩溃/超时看门狗**：`python scripts/crash_test.py --mode minimize|restore --out target/p2c_cpu3_evidence/crash`：minimize `ok=true, recovered_at_s=0.133, app_alive=true`；restore `ok=true, recovered_at_s=0.185, app_alive=true`。强杀 daemon 后 Hook 看门狗清除 cloak/transitions，窗口恢复可用。
- 说明：本阶段未修改 `rollback_event`、Hook 看门狗、状态机或计时器；以上测试用于确认 NO-GO 下现有实现行为完整。

### 5.3 双窗口并发隔离

`target/p2c_cpu3_evidence/multiwindow_test.py` → `multiwindow/results.json`：

- 两个独立 exe 副本/标题/窗口尺寸：A `886×593`（target_x=517）、B `606×453`（target_x=561）；同一 daemon 注入两个 PID；
- warmup 后 3 轮背靠背并发 minimize/restore：`rounds=3`、`all_rounds_state_ok=true`、`pair_ok=true`、`dims_disjoint=true`；ANIM 计数 A min 3 / restore 4（含 warmup）、B min 3 / restore 4；`render_errors=0`；
- 所有事件由单 worker 串行处理，每个 hwnd/pid 的 `win` 尺寸互不交叉，证明 Minimize 共享段按 `(pid,seq)` 隔离、无跨窗口快照串用或覆盖。

### 5.4 首帧像素数据正确性

- Minimize 源码路径（`open_snapshot` 共享内存读取/复制、`FrameSource` 构造、`render_genie` 渲染）本阶段未修改；共享段布局（`SnapshotHeader` + 紧随其后的 BGRA8，stride=width*4）未改。
- `cargo test -p lumendockd` 中 CPU-1 逐字节 oracle 测试全部通过：`render::tests::render_sequences_byte_identical_to_full_clear_reference`（包含 minimize 动画第 0 帧首帧渲染，与旧全清实现全 buffer 对比 0 字节差异）、`raster_edge_precompute_matches_reference_all_cases`、`empty_and_degenerate_bbox_reset_handles_stale_pixels`、`transparent_alpha_bytes_are_preserved_exactly`，以及 CPU-2 `from_snapshot_transfers_pixels_without_reallocation`。
- 真实 E2E 两轮所有周期的首帧正常呈现、窗口状态与帧数一致，无渲染错误；复制逻辑未改，因此首帧像素数据与基线完全一致（0 变化）。

---

## 六、结论与建议

### 最终结论：**NO-GO（保留 Minimize `open_snapshot.to_vec()`，不修改源码）**

- **不可安全消除**：Minimize 路径不存在冗余二次复制；`to_vec()` 是跨进程共享内存→daemon 自有 `Vec<u8>` 的唯一必要复制，同时用于在动画前解除映射并履行 `mapped_event` 契约。安全 Rust `Vec` 所有权移动无法接管 Hook/OS 映射内存；零拷贝需引入自有映射 guard/unsafe、重构 `FrameSource`/渲染缓冲类型、改变 `mapped_event` 协议语义并延长大快照生命周期，均超出本阶段明确禁止的边界。
- **未实施修改**：`daemon.rs` / `render.rs` / `hook/lib.rs` 与本阶段基线 SHA-256 完全一致；不存在 before→after 收益，报告中如实记录基线数据与孤立 `to_vec()` 成本（avg 0.8631ms / 2,600,472B / 1 alloc），不将其虚报为已获得收益，也不重复计入 CPU-2 Restore 收益。
- **验证覆盖**：Release build、daemon/workspace 单测、Minimize/Restore 真实 E2E、失败回滚、取消/打断、崩溃看门狗超时、双窗口并发隔离、首帧像素 oracle 一致性全部通过；无残留进程；既有 P2-A/P2-B/C1/B2/CPU-1/CPU-2 未提交改动与历史证据完整保留。
- **后续建议**：若未来产品确实需要消除 Minimize 的共享内存读取代价，应单独立项评估“跨动画持有只读映射并抽象像素缓冲类型”的协议、生命周期、共享内存/私有内存预算与失败回滚影响；在此之前保留现有安全实现。本阶段不进入下一阶段，等待人工审核，不 commit、不 push。

---

## 七、证据清单（均在 `target/p2c_cpu3_evidence/`）

- 基线核对：`daemon.rs.baseline`、`render.rs.baseline`、`hook_lib.rs.baseline`、`lumendockd_baseline.exe`（SHA-256 均与结束时当前文件一致）。
- Minimize 复制成本：`bench_tovec.rs`、`bench_tovec.exe`、`tovec_bench.txt`（`TOLVEC_JSON`）。
- E2E：`e2e_1/`、`e2e_2/`（`e2_metrics.csv`、`e2_results.json`、`daemon.log`、`testapp.log`）、`analyze_e2e.py`。
- 内存探针：`mem_1/`、`mem_2/`（`memory.json`、`samples.csv`、`daemon.log`）、`mem_probe.py`、`summarize.py`。
- 回滚/取消/超时/隔离：`rollback/results.json`、`cancel/results.json`、`crash/crash_minimize.json`、`crash/crash_restore.json`、`multiwindow/results.json`、`rollback_test.py`、`cancel_test.py`、`multiwindow_test.py`。
- 单测日志：`daemon_tests.txt`、`workspace_tests.txt`。
