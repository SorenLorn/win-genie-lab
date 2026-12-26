# P2-A：最小化生效延迟专项攻坚报告

> 阶段：P2-A（P2-A-1 + P2-A-2）　|　日期：2026-12-25　|　提交状态：**未提交、未推送，等待审核**
>
> **重要声明**：本阶段**不是完全异步捕获**。`PrintWindow` 仍在目标进程 Hook 线程同步执行，本阶段只移除了 Hook 线程上的 `mapped_event` / `first_frame_event` 等待，并把 DIB 像素直接写入共享段（去掉中间 `Vec` 与二次整幅拷贝）。Hook 分段耗时未插桩，除“最小化生效耗时”外均为**待测**。

---

## 一、执行环境

| 项目 | 值 |
| :--- | :--- |
| OS | Windows 11 24H2，Build 26300（`10.0.26300.0`） |
| GPU | NVIDIA GeForce RTX 3060 Laptop GPU |
| 显示 | 1920×1080，系统缩放 125%（单屏） |
| Rust | `rustc 1.100.1` / `cargo 1.100.1` |
| 仓库 / 分支 | `win-genie-lab` / `main` |
| HEAD | `7b3fda9`（P1-E4/E4.1） |
| 工作区 | 仅 `crates/hook/src/lib.rs` 被修改（`git status --short`：` M crates/hook/src/lib.rs`） |
| 测试窗口 | `lumen-test-app.exe`，980×680（`ext` 966×673，`left=107,top=100,right=1073,bottom=773`） |
| Daemon | `lumendockd.exe`，E2E/hold 默认 350 ms，延迟消费场景 2600 ms |
| 结论口径 | 本机观测值，非产品承诺；样本量与口径见各表 |

---

## 二、原始问题与根因（沿用 P1 已确认结论）

- P1 `hold_test.py`（6 轮）实测最小化生效耗时 `58.66–80.55 ms`，超过 P0 硬上限 50 ms（目标 20 ms）。
- 根因（P1 代码，`crates/hook/src/lib.rs` 旧实现）：`begin_animation` 在 `orig(hwnd, cmd)` **之前同步依次**执行：
  1. `capture_to_bgra`：`PrintWindow` + 逐像素裁剪（alpha 过半为 0 时跑第二遍）+ 中间 `Vec` 分配；
  2. 创建 5 个命名事件 + `CreateFileMappingW` + 把 `Vec` 再整幅 `copy_nonoverlapping` 进共享段；
  3. `PostMessageW` 后 `WaitForSingleObject(mapped_ev, 120)`；
  4. `WaitForSingleObject(ff_ev, 80)`（`GATE_MS = 80`，首帧门控）。
- 上沿 80.6 ms 与 `GATE_MS=80` 吻合：串行 worker 打开快照、定位、渲染初始化几乎必然超过 80 ms，hook 每次吃满门控。`mapped` 等待还受上一段动画时长影响（worker 单线程串行）。

---

## 三、修改文件与核心实现

### 3.1 修改文件清单

| 文件 | 变更 |
| :--- | :--- |
| `crates/hook/src/lib.rs` | 唯一改动文件（`+298 / -135`，依赖既有 `SharedSection` 改造） |
| `docs/P2_A_MINIMIZE_LATENCY_REPORT.md` | 本报告（新建） |

**未修改**：`crates/daemon/**`（`open_snapshot`、`mapped` 信号时机、worker 队列）、`crates/protocol/**`、事件命名规则、`SnapshotHeader` 布局、UIA/目标定位/渲染、Hook 的 eligibility / `in_flight` / `DWMWA_TRANSITIONS_FORCEDISABLED` / `DWMWA_CLOAK` 回滚契约、`start_cleanup` 的 9 处调用点（签名未变）。

### 3.2 核心实现摘要（函数级）

| 位置（当前行号） | 修改说明 |
| :--- | :--- |
| 常量区 L61–66 | 删除 `GATE_MS`；`MAPPED_WAIT_MS` 120 → **2000**（仅 cleanup 线程使用）；注释明确“超时不是 daemon 未打开的证明” |
| `close_handles()` L259 | 新增：对 `&[HANDLE]` 中每个非空句柄关闭一次，失败路径与正常路径共用 |
| `SharedSection` L267–330 | `create(pid, seq, header, pixel_bytes: usize)`：先建段并**保持视图映射**；新增 `pixels_ptr()` / `pixel_len()` / `into_handle()`（取消映射、移交句柄）；`close()` 同时取消映射并关句柄 |
| `capture_into()` L336 | 由 `capture_to_bgra() -> Option<(Vec<u8>, bool)>` 改为 `capture_into(hwnd, ext, raw, dst, dst_len) -> Option<bool>`：DIB 直接写入共享段；`checked_mul ×4` + `dst_len < need` 校验；`ext==raw` 快路径单次 `copy_nonoverlapping` + 单遍 alpha 统计；非快路径 `fill(0)` 后保留原逐像素裁剪；两条路径保留“零 alpha 过半则强制不透明 / 未强制时透明像素保持 0”的原语义；`MAX_SNAPSHOT_PIXELS`、`GdiFlush`、`SelectObject/DeleteObject/DeleteDC/ReleaseDC` 不变 |
| `DoneHandles` / `CleanupData` L498–518 | 各增加 `mapped`、`first_frame`、`section`（`DoneHandles.section` → `CleanupData.section_handle`） |
| `cleanup_impl(param, wait)` L543 | `cleanup_thread` 改为 `cleanup_impl(param, true)` 包装。`wait=true`：restore 且 `we_cloaked` 先等 `uncloak_event`（收到后解 cloak、置 `uncloaked_event`）；否则有界等 `mapped_event`（≤2000 ms）。随后**一次性**关闭 `section_handle`、`mapped_event`、`uncloak_event`、`uncloaked_event` → 等 `done_event`（≤5000 ms 或 daemon 退出）→ 回滚 `CLOAK`/`TRANSITIONS_FORCEDISABLED` → 最后关闭 `first_frame_event`、`done_event` → 移出 `in_flight`。`wait=false` 跳过全部等待 |
| `start_cleanup()` L602 | 参数签名不变；`CreateThread` 失败改调 `cleanup_impl(ptr, false)`（不在 Hook 线程等待） |
| 删除 `no_handles()` | `begin_animation` 改返回 `Option<DoneHandles>`，失败统一 `None` |
| `begin_animation()` L631 | 新顺序：校验尺寸并预填 `width/height/stride` → 创建 5 事件（数组 + `close_handles`）→ `SharedSection::create(...)` → `capture_into(section.pixels_ptr(), section.pixel_len())` → `PostMessageW` → 立即返回 `Some(DoneHandles{ …, section: section.into_handle() })`。**删除** `WaitForSingleObject(mapped_ev, 120)` 与 `WaitForSingleObject(ff_ev, GATE_MS)`；6 条失败分支均关闭已建 section / 事件 |
| `do_minimize_before_original()` / `finish_restore_event()` | 适配 `Option<DoneHandles>`；保留 `TRANSITIONS_FORCEDISABLED` / `CLOAK` 回滚与 `in_flight` 清理 |
| 9 处 `start_cleanup(...)` 调用 | 签名与调用均未改（L833/841/865/873/890/898/922/944/954） |
| `show_window_async_hook` 注释 L856 | 仅注释修正 `capture_to_bgra` → `capture_into` |

### 3.3 Diff 审查结果（对照本轮审查清单）

1. **`cleanup_impl(param, false)` 是否可能在 daemon 打开前关闭最后一个 section 句柄**：会；语义是**安全的动画丢弃**。daemon 未打开时对象随最后一个句柄消失，之后的 `OpenFileMappingW` 失败并直接返回（不 signal mapped / done）；若 daemon 已打开，其自身句柄使对象存活，Hook 未写共享段且已 `UnmapViewOfFile`，不存在撕裂读。实测见 §6.4。
2. **等待顺序**：restore + `we_cloaked` 先 `uncloak`（该握手发生在 daemon 打开快照、抓帧、呈现首帧之后，收到即蕴含共享段已消费）；app-cloaked restore 与 minimize 走有界 `mapped` 等待；随后统一等 `done`。两条路径与旧实现等价，只是不在 Hook 线程等待。
3. **六类资源**：`section / mapped / uncloak / uncloaked / first_frame / done` 均只在 `DoneHandles → CleanupData → cleanup_impl` 中关闭一次；`first_frame`/`done` 最后关闭（daemon 在 `mapped` 之后才打开它们）；`begin_animation` 失败分支用 `close_handles(&events)` + `section.close()`。
4. **`in_flight`**：正常路径在 `done` 等待结束后移除；`done` 超时或 daemon 退出也会移除。`wait=false`（`CreateThread` 失败）立即移除，此时存在极短并发窗口（见 §8）。
5. **`CreateThread` 失败竞争**：无 thread 时同步清理，不阻塞 Hook；daemon 尚未打开则丢弃动画；极端情况下 daemon 恰好已打开并开始渲染，窗口已在本地解 cloak/复位 transitions，属于短暂多余动画的画面瑕疵，非崩溃/泄漏（该路径未能在真机触发，仅代码审查）。
6. **`capture_into` 语义**：尺寸/像素上限/stride/`dst_len`/空指针校验保留；快路径 alpha 规则与旧代码逐像素结果等价（全非零 → 原样；零 alpha 过半 → 仅置 alpha=0xFF；否则透明像素 RGB 清零、alpha 保持 0）；非快路径完全保留原裁剪 + 二次强制不透明逻辑；GDI 释放顺序未变。
7. **`begin_animation` 失败路径**：`get_ext_rect` 失败、尺寸/像素数超限（在创建任何资源前 `return None`）、部分事件创建失败、`SharedSection::create` 失败、`capture_into` 失败、`PostMessageW` 失败，均已关闭已建资源；上层 `do_minimize_before_original` / `finish_restore_event` 回滚 transitions/cloak 并移出 `in_flight`。

---

## 四、共享段所有权与超时处理结论

- **daemon 侧时序（未改）**：`handle_event` → `open_snapshot`（`OpenFileMappingW` → `MapViewOfFile` → 校验 header → `to_vec()` 拷出像素 → `UnmapViewOfFile` → `CloseHandle`）→ **仅在返回 Ok 后** `signal_named_event(mapped_event)`。`open_snapshot` 失败时直接 `return`，既不 signal `mapped` 也不 signal `done`。
- **所有权**：`SharedSection::create` 保留视图；`capture_into` 写完像素；`into_handle()` 取消本地映射并把 section 句柄交给 `cleanup_impl`。Hook 在 `PostMessageW` 之后不再触碰该段。
- **超时语义（明确）**：`MAPPED_WAIT_MS = 2000` 只限制 cleanup 线程保留自身句柄的时间。**超时不代表 daemon 未打开共享段**：
  - 未打开 → daemon 之后 `OpenFileMappingW` 失败（实测 os error 2），动画丢弃，窗口状态不受影响；
  - 已打开 → daemon 的句柄/视图让对象继续存活，daemon 正常读取；Hook 已取消映射且不再写，无并发写读。
- **实测验证（delayed_multi）**：worker 被 2600 ms 动画占用，第二个窗口 B 的 minimize 事件在 ~100 ms 后入队；B 的 cleanup 在 2000 ms 超时并关闭句柄；daemon 在 ~2.6 s 后 `open_snapshot(32096,1) failed: OpenFileMappingW(Local\LumenDock.Snap.32096.1) failed: 系统找不到指定的文件。 (os error 2)`，B 首次最小化动画被丢弃。窗口 B 仍正常保持最小化（iconic=true, visible=true, cloak=0），进程存活，句柄数保持 151；约 7 s（2 s + 5 s）后 `in_flight` 清理完成，后续 restore/minimize 动画恢复正常（seq=2/3/4 均 `ANIM` 成功，最终 `cloak=0`）。**未出现共享段失效导致的崩溃、重复动画或 `in_flight` 卡死。**

---

## 五、Hook 同步路径变化与分段耗时

### 5.1 路径对比

```text
修改前（Hook 线程，orig 之前）：
  in_flight/eligible → PrintWindow+逐像素→Vec → 5 events → CreateFileMapping+Memcpy(Vec)
  → PostMessageW → Wait mapped(≤120ms) → Wait first_frame(≤80ms GATE_MS) → orig()

修改后（Hook 线程，orig 之前）：
  in_flight/eligible → 5 events → SharedSection::create → capture_into(PrintWindow+直接写入共享段)
  → PostMessageW → 返回 → orig()
```

- Hook 线程内**不再等待** `mapped_event` 或 `first_frame_event`。
- 中间 `Vec` 与第二次整幅 `memcpy` 已消除；DIB 像素仅一次写入（快路径 `copy_nonoverlapping`；带边框内缩走逐像素到目标缓冲）。
- **仍同步**：`PrintWindow` 仍在 Hook 线程（未移到后台线程，未做预捕获缓存，未延后 `orig`）。
- `first_frame_event` 与 `done_event` 仍创建并交由 cleanup 线程最后关闭；daemon 的 `signal_named_event(mapped/first_frame/done)` 行为未变；minimize 仍带 `FLAG_GATE_FIRST_FRAME`。

### 5.2 分段耗时（按报告要求分列）

| 指标 | 结果 |
| :--- | :--- |
| Hook 同步执行时间（`begin_animation` + 钩子包装） | **待测**（本轮按指令未新增 `LUMEN_HOOK_TRACE` 或任何文件 I/O 埋点） |
| PrintWindow 耗时（Hook 线程内） | **待测**（同上；P1 E3 独立实验的参考值 p50=13.07 / p99=24.11 ms 不能当作本轮 Hook 分段实测） |
| 共享段写入耗时 | **待测**（同上） |
| `PostMessageW` 耗时 | **待测**（同上） |
| 最小化生效耗时（`PostMessage(WM_APP_MINIMIZE)` → `IsIconic` 首次为真，`hold_test.py`） | **实测**，见 §6.3 |

---

## 六、编译与测试真实结果

### 6.1 编译

| 命令 | 结果 |
| :--- | :--- |
| `cargo build -p lumen-hook -p lumendockd`（debug） | 成功（`Finished dev profile`，32.92 s；`lumendockd` 原有 10 条 unused/mut 警告，非本次引入） |
| `cargo build --release -p lumen-hook -p lumendockd -p lumen-test-app` | **EXIT=0**，`Compiling lumen-hook v0.1.0` → `Finished release profile in 2.03s` |

> 备注：首次命令误写为 `-p lumen-daemon`（实际包名 `lumendockd`），cargo 报包不存在；改用正确包名后通过。

### 6.2 单元测试

`cargo test --workspace` EXIT=0：
- `lumen-geometry`：5 passed，0 failed
- `lumen-hook` / `lumen-protocol` / `lumen-test-app` / `lumendockd`：各 0 tests，0 failed

### 6.3 最小化生效耗时（真实测量，`hold_test.py`）

方法：`PostMessageW(hwnd, WM_APP_MINIMIZE)` 后每 0.5 ms 轮询 `IsIconic`；restore 同理。同一脚本、同一开发机；P1 基线为 6 轮，本轮 20 轮。分位数采用 nearest-rank（`ceil(p*n)-1`）。

| 样本集 | n | min | p50 | p95 | p99 | max | mean |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| P1 基线（`target/p1_evidence/hold/hold_results.json`）minimize | 6 | 58.66 | 68.02 | 80.55 | 80.55 | 80.55 | 68.85 |
| **本轮（`target/p2_evidence/hold/hold_results.json`）minimize** | 20 | **23.55** | **28.15** | **46.29** | **48.03** | **48.03** | **32.18** |
| P1 基线 restore | 6 | 1.88 | 2.05 | 2.16 | 2.16 | 2.16 | 2.04 |
| 本轮 restore | 20 | 0.96 | 1.06 | 3.88 | 6.28 | 6.28 | 1.82 |

- 原始 minimize 20 个样本（ms）：`46.29, 36.26, 27.44, 33.35, 24.95, 25.82, 24.65, 30.25, 23.55, 25.8, 27.11, 27.21, 24.18, 41.92, 35.86, 41.83, 43.96, 26.24, 48.03, 28.86`。
- 结论：在本机 1920×1080@125%、966×673 测试窗口、20 轮样本下，**minimize p95 = 46.29 ms ≤ 50 ms 硬上限，max = 48.03 ms**；**20 ms 目标未达成**（p50 = 28.15 ms），因为 `PrintWindow` 仍在 Hook 线程。基线 n=6，其 p95/p99 等于最大值 80.55，样本量差异需注意。

### 6.4 真实 E2E 与关键场景

| 场景 | 命令 / 脚本 | 结果 | 证据 |
| :--- | :--- | :--- | :--- |
| 正常最小化/恢复（应用消息路径 `ShowWindow`） | `python scripts\e2e_test.py --cycles 10` | **10/10 轮**：最小化后 `iconic=true`，恢复后 `iconic=false, visible=true, cloak=0`，app/daemon 存活；metrics 20 行（10 minimize + 10 restore）全部 `ok=1`，daemon 日志无失败行 | `target/p2_evidence/e2e/`（`e2_results.json`, `e2_metrics.csv`, `daemon.log`） |
| 正常最小化/恢复（`WM_SYSCOMMAND` / `DefWindowProcW` 路径） | `python scripts\e2e_test.py --trigger syscommand --cycles 3` | **3/3 轮**全部通过，6 次动画 `ok=1` | `target/p2_evidence/e2e_syscommand/` |
| daemon 延迟消费（同窗口突发 6 次操作，daemon 动画 1500 ms） | scratch `p2a_extra_tests.py` scenario A | 全部操作由 `in_flight` 去重保护，仅首个动画执行（`ANIM` 3 行 = 突发 1 + 恢复 2）；14 s 后窗口可见/未最小化/cloak=0；目标进程句柄 **151 → 151 → 151**；恢复周期正常 | `target/p2_evidence/extra/extra_results.json` |
| **daemon 延迟消费超时（双窗口共享单 worker，动画 2600 ms）** | scratch `p2a_delayed_multi.py` | A 最小化动画成功（seq=1）；B 的 minimize 事件等待超时 → `open_snapshot(32096,1) failed ... os error 2`（动画丢弃），B 保持 iconic/visible/cloak=0；句柄 A/B 均 **151 → 151 → 151**；~9 s 后恢复：B restore/minimize/restore（seq=2/3/4）均成功，最终 `cloak=0`；无重复动画/`in_flight` 卡死 | `target/p2_evidence/delayed_multi/`（`results.json`, `daemon.log`, `metrics.csv`） |
| 捕获/资格失败边界（30×30 小窗口） | scratch `p2a_extra_tests.py` scenario B-1 | 窗口不满足 eligibility，`anim_added=0`，原生 minimize/restore 正常（iconic true → false），app 存活 | `target/p2_evidence/extra/extra_results.json` |
| Hook 失败回退（杀死 daemon 后立即 minimize，`PostMessageW` 失败路径） | scratch `p2a_extra_tests.py` scenario B-2 | `stale_min_iconic_ms=25.1`，窗口正常最小化/恢复，无卡死，句柄 **151 → 151** | `target/p2_evidence/extra/extra_results.json` |
| daemon 崩溃回滚（minimize / restore） | `python scripts\crash_test.py --mode minimize|restore` | 两模式 `ok=true`；minimize `recovered_at_s=0.131`；restore `recovered_at_s=0.18`（cloak 1→0），最终 restore 可见未 cloaked | `target/p2_evidence/crash/`（`crash_minimize.json`, `crash_restore.json`） |

**未在真机触发**：`CreateThread` 失败路径、`capture_into` 返回 `None` 的 GDI/缓冲校验失败（正常测试窗口捕获均成功；仅代码审查）。`begin_animation` 的 `PostMessageW` 失败与尺寸拒绝路径已由上述场景覆盖。

---

## 七、首帧门控移除的视觉空档

- 旧实现由 Hook 在 `orig()` 前等待 `first_frame_event`（最多 80 ms）以尽量避免“窗口已消失、动画首帧未出”的空档。
- 新实现立即执行原生最小化；daemon 侧首帧延迟即空档窗口。本轮 `e2e` 10 次 minimize 实测 daemon `first_frame_ms`（daemon 收到消息到首帧呈现）为 **6.21–39.36 ms**（`target/p2_evidence/e2e/e2e_metrics.csv`，另含 `open_snapshot` 与 `target_for` 开销）。
- 该空档**未做 120 fps 逐帧/录屏验证**，视觉可感知程度未实测，列为残余风险。restore 路径的首帧门控原本就是关闭的（`gate_first_frame=false`），本次行为不变。

---

## 八、未验证性能指标与残余风险

1. **待测指标**：Hook 同步执行总时长、`PrintWindow` 耗时、共享段写入耗时、`PostMessageW` 耗时（未插桩，禁止新增文件 I/O 埋点）；Hook 在慢应用/大窗口/复杂窗口类型（Electron/WinUI）上的 `PrintWindow` 阻塞未测。
2. **20 ms 目标未达**：实测 p50 28.15 ms、p95 46.29 ms；延迟仍由 Hook 线程同步 `PrintWindow` 主导。本阶段不能称为“完全异步捕获”。
3. **`MAPPED_WAIT_MS=2000` 的代价**：worker 串行排队超过 2 s 时必然丢弃后续动画（实测 2600 ms 场景 1 次丢弃），且该路径下 `in_flight`/`TRANSITIONS_FORCEDISABLED` 最坏约 2 s + 5 s 后才复位；如后续产品要求不丢动画需重新评估队列或超时策略。
4. **超时语义**：2 s 超时不是“daemon 未打开共享段”的证明；安全性依赖“Hook 在 PostMessage 前写完并取消映射 + 命名对象引用计数”。若未来在 PostMessage 后再次写该段将破坏此前提。
5. **`CreateThread` 失败降级**：未真机触发。若 daemon 恰好已打开共享段，restore 窗口会立即解 cloak，daemon 可能继续渲染一段多余动画直到自身超时；minimize 则丢动画。不导致崩溃或泄漏，但与正常路径视觉不一致。
6. **首帧空档**：§7，未逐帧验证。
7. **样本局限**：延迟数据来自单机、单分辨率/缩放、单一 980×680 Win32 测试窗口；基线 n=6 vs 本轮 n=20。p95/p99 不能外推到产品承诺。
8. **既有 P1 未解项**：UIA 本地化匹配、CPU 软光栅渲染、多屏/混合 DPI、Electron/WinUI、120 fps 逐帧、Explorer 重启、8 小时长稳均不在本阶段范围内，未测。
9. **既有行为保留**：daemon 重启后 `SEQ` 复位为 1，若上一代同名 section 仍存活可能使 `CreateFileMappingW` 命中旧对象并失败（`MapViewOfFile` 失败 → `begin_animation` 返回 `None` → 原生最小化）；安全回落但丢动画，P1 既有行为未改。

---

## 九、结论

- **P2-A 实施完成，结论：CONDITIONAL PASS**（针对最小化生效延迟）。
- 满足项：本机 20 样 min p95 = 46.29 ms ≤ 50 ms 硬上限（max 48.03 ms）；Hook 线程不再等待 `mapped_event` / `first_frame_event`；E2E 与 crash 回归无错选窗口、无陈旧帧、无死锁、句柄稳定（目标进程 151→151）；共享段/事件失败路径闭合；restore/cloak/`in_flight`/eligibility/transitions 回滚语义保留。
- 未满足 / 待测项：20 ms 目标未达（p50 28.15 ms）；Hook 分段耗时待测；`CreateThread` 失败与 `capture_into` GDI 失败未真机触发；首帧空档未逐帧验证；产品化前需在更多窗口类型/窗口尺寸下复测。
- 本阶段自包含于 `crates/hook/src/lib.rs`；无 IPC/协议改动；未提交、未推送，等待审核。
