# P2-B：任务栏目标定位可靠性修复报告

> 阶段：P2-B　|　日期：2026-12-25　|　提交状态：**未提交、未推送，等待审核**
>
> 基线：`main`，HEAD `7b3fda9`。P2-A 的两项未提交改动（`crates/hook/src/lib.rs` 与 `docs/P2_A_MINIMIZE_LATENCY_REPORT.md`）保持原样、未回滚、未改动。本阶段仅修改 `crates/daemon/src/uia.rs`、`crates/daemon/src/daemon.rs`，新增本报告。

---

## 一、执行环境

| 项目 | 值 |
| :--- | :--- |
| OS | Windows 11 24H2，Build 26300（`10.0.26300.0`） |
| 显示 | 1920×1080，单显示器，任务栏 `Shell_TrayWnd` rect `0,1032..1920,1080`（底边、左对齐、非自动隐藏） |
| Rust | `rustc 1.100.1` / `cargo 1.100.1` |
| 测试应用 | 真实 `notepad.exe`（Win11 打包记事本）、`explorer.exe`（自建临时文件夹窗口）、`lumen-test-app.exe`（980×680） |
| 原始证据 | `target/p2b_evidence/` |

---

## 二、根因

驱动动画定位的 `crates/daemon/src/uia.rs` 仍是 P1 原型「标题/进程名打分版」，未采用 E4 已验证的 AppId-first 解析：

1. **本地化失配**：`score_name` 只有标题 / 进程 stem / 英文别名打分，不读取 `AutomationId`。Win11 记事本按钮名 `记事本 - 1 个运行窗口`、Appid `Microsoft.WindowsNotepad_8wekyb3d8bbwe!App`、进程 stem `notepad`、标题 `xxx - Notepad` → 得 0 分，`UIA_EMPTY`，该 HWND 永不入缓存。
2. **Explorer 并列 / 静默取首个**：Explorer 按钮名 `文件资源管理器 ...`（本地化），Appid `Microsoft.Windows.Explorer`，只靠标题词得 50 分；`score_name` 用 `score > best_score` 严格大于，**并列时取 UIA 枚举顺序第一个**，无唯一性裁决。枚举未过滤非应用按钮（Start `开始 StartButton`、`SystemTrayIcon` 等都参与打分；中文 bad 词无惩罚）。
3. **首次动画错误目标**：`daemon.rs::target_for` 在光标不在任务栏且缓存为空时异步查询并直接回退 `tb_rect.center_x()`（960）。P2-A E2E 原始日志已复现：`ANIM seq=1 ... target_x=960`，约 492 ms 后 `UIA_RESOLVED ... target_x=693`。
4. **缓存无失效**：`uia_cache` 为 `HashMap<isize, i32>`，无任务栏布局签名/TTL/容量上限，Explorer 重启或任务栏变化后可能返回过期 X。

---

## 三、修改文件与实现

| 文件 | 变更 |
| :--- | :--- |
| `crates/daemon/src/uia.rs` | 重写候选采集与解析（保留按需线程 + `ComGuard` 生命周期，未重做 UIA 架构） |
| `crates/daemon/src/daemon.rs` | 删除中点回退、布局/TTL/容量缓存、统一失败回滚 `rollback_event`、诊断输出同步、缓存单测 |
| `docs/P2_B_TASKBAR_TARGETING_REPORT.md` | 本报告（新建） |

**未改动**：`crates/hook/**`（P2-A 冻结）、`crates/protocol/**`、`capture.rs`、`render.rs`、IPC/事件命名/`SnapshotHeader`、动画与渲染。

### 3.1 `uia.rs`

- 候选新增 `automation_id`、`class_name`、`is_app_button`；`UiaLookup` 新增 `outcome`（`unique|ambiguous|unresolved|error`）与 `via`（`appid|title|process_stem`）；`Candidate` 移除 `score`；`UiaInvokeResult` 同步新增 `outcome`、`via`。
- 应用按钮过滤：`class_name` 小写含 `tasklistbuttonautomationpeer` 或 `automation_id` 小写以 `appid:` 开头。
- 三层唯一性优先解析 `resolve_target(buttons, WindowInfo, monitor_right)`：
  1. **AppId**（复用 E4 规则，不扩展宽松匹配）：`AutomationId` 去 `Appid:`、trim、小写后，等于 exe 完整路径 / 等于或 `\` 结尾等于 exe basename / stem 长度 ≥4 且包含 stem；
  2. **标题**：按钮 `name` 小写包含窗口标题（非空）；
  3. **进程 stem**：按钮 `name` 小写包含 exe stem（长度 ≥4）。
  - 每层恰 1 个 → `Unique`；>1 个 → `Ambiguous`（立即返回，不落入下一层、不取首个）；0 个 → 下一层；全无 → `Unresolved`。
  - `Unique` 后校验 rect：`right > left && left < monitor_right - 50`，否则按 `Unresolved("matched_button_rect_invalid")`（不回退下层）。
  - `Resolution::target_x()` 对 `Ambiguous` / `Unresolved` 恒为 `None`。
- `lookup_taskbar_button` 与 `invoke_taskbar_button` 共用 `enumerate_taskbar_buttons`（读取 `CurrentName / CurrentBoundingRectangle / CurrentControlType / CurrentAutomationId / CurrentClassName`）与 `resolve_target`；两者均先检查 `win::is_window(app_hwnd)`（销毁→`Unresolved("target_hwnd_destroyed")`）。
- `cmd_uia_test` / `cmd_uia_invoke` 输出更新：打印 `outcome`、`via`，候选打印 `auto_id`、`class`、`rect`、`center_x`；`UIA_EMPTY` 日志同步带 `outcome/via/err`。

### 3.2 `daemon.rs`

- **删除中点回退**：`target_for` 光标不在任务栏且缓存无有效项 → `spawn_uia_lookup(...)` 后返回 `Err("target_unresolved")`；`handle_event` 现有 `target_for` 失败分支走安全失败（写 `target_fail:target_unresolved` 指标，`ok=0`，不渲染、不出错位动画）。
- **缓存**：`CacheEntry { x, taskbar_hwnd, taskbar_rect, at_ms }`；命中需 `taskbar_hwnd` 与 `taskbar_rect` 匹配且 `now - at_ms <= 60_000 ms`；容量上限 64，满时淘汰 `at_ms` 最旧项；布局/TTL 不匹配即删除。仅 `Unique` 结果（`res.target_x = Some(x)`）写入缓存；`Ambiguous`/`Unresolved` 不缓存，仅打印 `UIA_EMPTY` 日志。光标快速路径（光标在任务栏 rect 内）保留：`target_x = cursor_x` 并带当前布局写入缓存。
- **失败回滚**：新增 `rollback_event(hwnd, pid, seq, we_cloaked)` 并替换 `handle_event` 中 4 处失败路径（restore 捕获失败、空快照、`target_for` 失败、渲染失败）：`we_cloaked` 时先 `SetEvent(uncloak_event)` 请求窗口所属进程清理 `DWMWA_CLOAK`（跨进程 `DwmSetWindowAttribute` 不可用），等待 `uncloaked_event` ≤150 ms；随后 `set_transitions_disabled(false)` 并 `signal done_event`。这样 `target_unresolved` 的 restore 不会让 Hook 清理线程等待 5 s 超时、窗口不会滞留 cloaked。
- 新增 2 个缓存单测（`cache_entry_valid_checks_layout_and_ttl`、`cache_put_is_bounded_and_cache_get_invalidates`）。

---

## 四、真实解析结果（Unique / Ambiguous / Unresolved）

### 4.1 单元测试（`cargo test -p lumendockd`，10 passed / 0 failed）

| 测试 | 覆盖 | 结果 |
| :--- | :--- | :--- |
| `notepad_localized_name_matches_via_appid` | `记事本 - 1 个运行窗口` + `Appid: Microsoft.WindowsNotepad_8wekyb3d8bbwe!App` + 标题 `使用说明.txt - Notepad` → `Unique(index=1, via="appid", center_x=561)` | PASS |
| `explorer_appid_unique_even_with_decoy_title_word` | Explorer 本地化名 + 另一同标题词假按钮 → `Unique(via="appid", center_x=165)`，不被标题并列干扰 | PASS |
| `ambiguous_appid_never_returns_target` | 两个应用按钮同一 AppId → `Ambiguous(via="appid")`，`target_x=None` | PASS |
| `ambiguous_title_never_returns_target` | 无 AppId 匹配、两个按钮名含窗口标题 → `Ambiguous(via="title")`，`target_x=None` | PASS |
| `stem_unique_and_ambiguous` | 进程 stem 唯一 → `Unique(via="process_stem", center_x=693)`；两处含 stem → `Ambiguous`，`target_x=None` | PASS |
| `non_app_buttons_are_filtered_out` | Start / ToolbarButton / SystemTrayIcon 名称命中也不入选 → `Unresolved`，`target_x=None` | PASS |
| `unresolved_and_invalid_rect_never_return_target` | 无匹配、零宽 rect、越界 rect → 均 `Unresolved`，`target_x=None` | PASS |
| `ambiguous_and_unresolved_never_produce_target_x_across_cases` | 全部 Ambiguous/Unresolved 变体 `target_x()==None` 断言 | PASS |
| `cache_entry_valid_checks_layout_and_ttl` | 60 s 边界有效、+1 ms 过期、任务栏 HWND 变化、任务栏 rect 变化均失效 | PASS |
| `cache_put_is_bounded_and_cache_get_invalidates` | 74 项写入后 len ≤ 64、最旧淘汰；布局不匹配/TTL 过期失效 | PASS |

### 4.2 真实桌面 `uia-test`

| 目标 | TARGET 窗口 | `UIA` 结果 | 匹配按钮（独立候选 dump） | 证据 |
| :--- | :--- | :--- | :--- | :--- |
| 记事本 | `hwnd=0xA06EC class=Notepad title="p2b_note_sample.txt - Notepad" pid=36616` | `target_x=Some(693) outcome=unique via=Some("appid") elapsed_ms=138.20 candidates=24`；warm `88.65 ms` | `name="记事本 - 1 个运行窗口"` `auto_id="Appid: Microsoft.WindowsNotepad_8wekyb3d8bbwe!App"` rect `671,1032..715,1080` `center_x=693` | `target/p2b_evidence/uia_test_notepad.txt` |
| Explorer | `hwnd=0x1120EF4 class=CabinetWClass title="p2b_exp_folder - 文件资源管理器" pid=32504` | `target_x=Some(165) outcome=unique via=Some("appid") elapsed_ms=267.52 candidates=23`；warm `145.08 ms` | `name="文件资源管理器 - 2 个运行窗口 已固定"` `auto_id="Appid: Microsoft.Windows.Explorer"` rect `143,1032..187,1080` `center_x=165`（≠960） | `target/p2b_evidence/uia_test_explorer.txt` |

记事本真实点击验证（仅自建记事本窗口）：点击前 `WindowFromPoint` 根窗口=`Shell_TrayWnd`；点击按钮中心 `(693,1056)` → `IsIconic=true`；再次点击 → `IsIconic=false`（证明按钮 ↔ HWND 真实对应）。

---

## 五、定向 E2E 结果

证据：`target/p2b_evidence/p2b_results.json`、`first_anim/`、`fastpath/`、`e2e/`、`e2e_syscommand/`。

### 5.1 首次非任务栏触发 / 后续动画 / restore 回滚（`first_anim`）

环境：`lumen-test-app.exe`（`hwnd=0x3F0F04`），光标移至任务栏外 `(400,300)`，缓存为空。

1. 第一次 `WM_APP_MINIMIZE`：`[worker] target_for failed: target_unresolved`；metrics 行 `seq=1,kind=1,ok=0,note=target_fail:target_unresolved`；**无 ANIM、无 960 中点动画**；窗口正常 `iconic=true, visible=true, cloak=0`。
2. 立即 `WM_APP_RESTORE`（UIA 尚未完成）：同样 `target_unresolved`（`seq=2`）；经 `rollback_event` 通知 Hook 解 cloak，**从发送 restore 到 `visible && cloak=0 && !iconic` 实测 92.59 ms**（若非该回滚路径，Hook 清理线程会等 uncloak 5 s 超时）；窗口状态正常。
3. 异步查询完成：`UIA_RESOLVED hwnd=0x3F0F04 target_x=693 outcome=unique via=Some("appid") elapsed_ms=298.86`。
4. 后续 minimize / restore：`ANIM seq=3 kind=minimize target_x=693`、`ANIM seq=4 kind=restore target_x=693`；`any_anim_960=false`；全流程窗口状态 `iconic=true`（min 后）/`iconic=false, visible=true, cloak=0`（rest 后）。

### 5.2 任务栏光标快速路径（`fastpath`）

新 `lumen-test-app.exe`（`hwnd=0x480618`），无缓存；光标置任务栏内 `(693,1056)`（实测 `inside=true`）。第一次 `WM_APP_MINIMIZE` → `ANIM seq=1 kind=minimize target_x=693 == cursor_x`；`target_for failed` 0 次、`UIA_RESOLVED` 0 次（未触发异步查询）；min/rest 状态正常。快速路径保留。

### 5.3 回归

| 场景 | 结果 | 证据 |
| :--- | :--- | :--- |
| `scripts\e2e_test.py --cycles 10`（`ShowWindow` 路径） | 10/10 轮状态全通过（app/daemon 存活）；metrics 20 行：**1 条 `target_fail:target_unresolved`**（首轮 minimize 安全跳过动画）+ 19 条动画 `ok=1`，所有 `ANIM target_x=693`；`UIA_RESOLVED ... target_x=693 outcome=unique via=Some("appid") elapsed_ms=218.13` | `target/p2b_evidence/e2e/` |
| `scripts\e2e_test.py --trigger syscommand --cycles 3` | 3/3 轮状态全通过；metrics 6 行：1 条 `target_fail` + 5 条动画 `ok=1`，全部 `target_x=693` | `target/p2b_evidence/e2e_syscommand/` |
| `cargo test --workspace` | EXIT=0；`lumen-geometry` 5 passed，`lumendockd` 10 passed，其余 0 tests，共 15 passed / 0 failed | — |
| `cargo build --release -p lumendockd` | EXIT=0（5.27 s） | — |

---

## 六、首次动画安全跳过的行为变化

- 旧行为：缓存为空且光标不在任务栏时，首帧动画直接指向任务栏中点 `960`（错误目标），随后 UIA 才在后台解析。
- 新行为：不再猜测中点；该次事件返回 `target_unresolved`，由现有安全失败路径原生完成最小化/恢复（restore 通过 `rollback_event` 快速解 cloak 并 signal `done`，实测 92.59 ms），并写一条 `target_fail` 指标；同时后台 UIA 查询完成后写入 `Unique` 缓存，下一次动画起使用正确按钮中心（实测 UIA 138–299 ms 后解析出 693，后续全部 `target_x=693`）。
- 任务栏点击/光标在任务栏内：首帧仍走光标快速路径，不跳过。
- 代价：非任务栏触发的**首次**动画（每 HWND 缓存为空时）由“指到中点的动画”变为“跳过动画、原生切换”；这是从“错误目标”改为“安全失败”的预期取舍。

---

## 七、缓存失效策略

- `CacheEntry { x, taskbar_hwnd, taskbar_rect, at_ms }`，键为目标窗口 `hwnd`。
- 命中条件：`taskbar_hwnd` 相同、`taskbar_rect` 完全相同、`now - at_ms <= 60_000 ms`；任一不满足即删除该项并视为未命中（`target_for` 返回 `target_unresolved` 并重新异步查询）。
- 容量上限 `UIA_CACHE_MAX = 64`，新增键且已满时淘汰 `at_ms` 最小的项。
- 只有 `Unique` 结果（含光标快速路径）写入；`Ambiguous` / `Unresolved` 不写缓存（不会被当作负缓存复用，下次事件会重新查询）。
- 覆盖场景：Explorer 重启（任务栏 HWND 变化）、分辨率/对齐/停靠变化（任务栏 rect 变化）、TTL 过期。

---

## 八、未验证风险

1. **Ambiguous 仅在单元测试覆盖**：真实 Win11 默认合并模式下同 AppId 只会产生一个分组按钮，未修改任务栏合并设置去构造真实重复按钮；`multiple_candidates_ambiguous` 属纯函数逻辑验证（复用真实按钮行 + 合成重复项），与 E4 的合成做法一致。
2. **UIA 延迟波动**：本轮实测 `uia-test` 首次查询 138.20 ms（记事本）/ 267.52 ms（Explorer），某次探索运行中 Explorer 首查曾达 1126.89 ms（warm 724.90 ms）；首次非任务栏触发在解析完成前会跳过动画，耗时越长，跳过窗口越长。本轮未测超时/失败时长时间行为。
3. **仅本机单屏、100% DPI、底部左对齐、非自动隐藏、简体中文环境验证**：多屏、高 DPI、自动隐藏隐藏态（UIA 0 元素）、其他语言任务栏名称未在本轮复测（沿用 E4/E4.1 BLOCKED 说明）；AppId 规则按 E4 已测样例（Notepad/Explorer/自建 exe）复用，未遍历其他 UWP/打包应用。
4. **短 stem（<4 字符）**：按 E4 规则不参与 `contains(stem)`，只能靠完整 exe 路径/basename 的 AppId 或标题匹配；未实测短名 exe。
5. **`rollback_event` 的 `uncloaked` 等待为 150 ms**：若目标进程清理线程异常慢，最多等 150 ms 后仍继续 signal done（Hook 侧原生 cloak 回滚兜底）；未在极端负载下测。
6. **`invoke_taskbar_button` 仅诊断 CLI**：已改为共用同一解析器，但未重新验证 UIA Invoke 对 Win11 任务栏的行为（E4 已知 InvokePattern 无效，非本阶段范围）。
7. **P2-A 的既有风险不变**：Hook 分段耗时待测、首帧空档未逐帧验证、千级压力/长稳未测。

---

## 九、交付状态

- `git status --short`：` M crates/daemon/src/daemon.rs`、` M crates/daemon/src/uia.rs`、` M crates/hook/src/lib.rs`（P2-A 原变更，未动）、`?? docs/P2_A_MINIMIZE_LATENCY_REPORT.md`（P2-A 报告，未动）、`?? docs/P2_B_TASKBAR_TARGETING_REPORT.md`（本报告）。
- `git --no-pager diff --stat`（P2-A + P2-B 合计）：`crates/daemon/src/daemon.rs | 225 +++---`、`crates/daemon/src/uia.rs | 779 +++---`、`crates/hook/src/lib.rs | 433 +++---`。
- 未提交、未推送；未进入 P2-C；等待审核。

---

## 十、P2-B 冻结复审（只读审查记录，2026-12-25）

> 本节由只读复审追加；未修改任何源码，未重新运行 E2E，未提交/推送。

### 10.1 工作区与边界核对

- 分支 `main`，HEAD `7b3fda92e8be88ec36ccdc1045186f5e2ea045be`。
- `git status --short`：` M crates/daemon/src/daemon.rs`、` M crates/daemon/src/uia.rs`、` M crates/hook/src/lib.rs`、`?? docs/P2_A_MINIMIZE_LATENCY_REPORT.md`、`?? docs/P2_B_TASKBAR_TARGETING_REPORT.md`。
- `git --no-pager diff --numstat`：`daemon.rs 186/39`、`uia.rs 640/139`、`hook/src/lib.rs 298/135`。
- **P2-A 保护确认**：`crates/hook/src/lib.rs` 为 `+298 / -135`，与《P2_A_MINIMIZE_LATENCY_REPORT》记录的冻结状态一致，P2-B 未触碰；`docs/P2_A_MINIMIZE_LATENCY_REPORT.md` 未改动。
- **范围确认**：P2-B 仅改 `crates/daemon/src/uia.rs` 与 `crates/daemon/src/daemon.rs`；`crates/protocol/**`、`SnapshotHeader`、`capture.rs`、`render.rs`、IPC/事件命名未改；UIA 仍为按需线程 + `ComGuard`。`rollback_event` 属于 `target_unresolved` 安全失败路径的一部分（restore 解 cloak/transitions/done），不属范围外行为。

### 10.2 代码审查结论

**`rollback_event`（`daemon.rs:328-341`，调用点 L396/L416/L424/L507）——通过**

- 顺序：`we_cloaked` → `SetEvent(uncloak_event)` → `OpenEvent(uncloaked_event)+WaitForSingleObject(≤150ms)` → `set_transitions_disabled(false)` → `SetEvent(done_event)`。与 `render.rs` 正常 teardown 顺序一致。
- **150 ms ack 超时不会导致窗口长期 cloak**：`uncloak_event` 在等待前已置位且保持置位直到 Hook 清理线程关闭；即使 daemon 在 150 ms 后放弃等待并 signal `done`，Hook 清理线程随后进入 `wait_event_or_daemon(uncloak_event)` 仍会立即成功、执行 `DWMWA_CLOAK=0` 并 `SetEvent(uncloaked)`；若 Hook 清理线程本身未启动（`CreateThread` 失败），Hook 侧 `cleanup_impl(ptr,false)` 已自行清 cloak。实测 restore target_fail 回滚 0.09 s（见 §5.1）。
- 4 个失败分支（restore 捕获失败、空快照、`target_for` 失败、渲染失败）均只调用一次；渲染失败路径 `render_genie` 仅在 teardown 前返回 `Err`（`render.rs` L295/L324/L343），不会与 `rollback_event` 重复 signal uncloak；成功路径完全未变。
- 未发现重复 signal、遗漏 signal、重复清理、死锁或竞态。

**UIA 唯一性解析（`uia.rs`）——通过（附 F-1/F-3 风险）**

- `resolve_target` / `decide_tier`（L167-253）：每层 `0 → 下一层`、`1 → Unique`、`>1 → Ambiguous`（`decide_tier` 的 `_` 分支直接返回 `Ambiguous`，**绝不取首个**）；`Resolution::target_x()` 仅 `Unique` 返回 `Some`，单测对全部 Ambiguous/Unresolved 变体断言 `None`。
- 应用按钮过滤（L133-138）：`class_name` 含 `tasklistbuttonautomationpeer` 或 `automation_id` 以 `appid:` 开头；实测 taskbar dump 中应用按钮均满足，Start(`ToggleButton`/`StartButton`)、`SystemTrayIcon` 等均被排除（单测 `non_app_buttons_are_filtered_out`）。
- rect 校验（L177-191）：唯一命中后校验 `right > left && left < monitor_right - 50`，非法 → `Unresolved("matched_button_rect_invalid")`（不落入弱层）；失效 HWND 在 `lookup`/`invoke` 中先检查 `win::is_window` → `Unresolved("target_hwnd_destroyed")`。
- `lookup_taskbar_button`（L337）与 `invoke_taskbar_button`（L414）均调用同一 `enumerate_taskbar_buttons` + `resolve_target` + `resolution_error`；`invoke` 对 `buttons` 与 `ordered_raw` 使用同一 `sort_by_key`（稳定排序、同初始序、同 key），索引一一对应。

**缓存（`daemon.rs:162-256`）——通过（附 F-2 竞态）**

- TTL：`now - at_ms <= 60_000`（边界包含）；`cache_get` 同时校验 `taskbar_hwnd` 与 `taskbar_rect`（`RectI32` 全字段相等），不匹配即删除并返回 `None`。
- 容量：`UIA_CACHE_MAX=64`；仅在新增键且 `len >= 64` 时淘汰 `at_ms` 最小项；更新已有键不触发淘汰。单测覆盖 74 项写入后 `≤64`、最旧被淘汰、布局/TTL 失效。
- 仅 `Unique` 写入：`spawn_uia_lookup` 中 `if let Some(x) = res.target_x`（仅 `Resolution::Unique` 产生 Some）才 `cache_put`；`Ambiguous/Unresolved` 走 `UIA_EMPTY` 日志不写缓存。光标快速路径（L270-273）仍写缓存并记录当前布局。

### 10.3 发现的问题与最小修复建议（本轮不修改代码）

| 编号 | 严重度 | 位置 | 原因 | 最小修复建议 |
| :--- | :--- | :--- | :--- | :--- |
| F-1 | 中低（沿用 E4 规则） | `crates/daemon/src/uia.rs:161` | `stem_lower.len() >= 4 && aid.contains(&stem_lower)` 子串匹配可能误命中短/通用 stem：如 `code.exe` 的 stem `code` 同时命中 `Appid: OpenAI.Codex_...`；正常存在自身按钮时会变成 `Ambiguous`（安全失败），但若任务栏按钮处于重建/部分枚举阶段（自身按钮尚未出现）可能唯一命中无关按钮。 | 后续收紧为 AppId 词边界/分隔符 token 匹配，或对 len<5 的 stem 仅接受 exe 完整路径/basename；补充 `code` vs `OpenAI.Codex` 单测。本轮按要求复用 E4 规则未改。 |
| F-2 | 低（竞态） | `crates/daemon/src/daemon.rs:230-256`、`L272` | `spawn_uia_lookup` 完成后无条件 `cache_put`：若查询期间用户先走光标快速路径写入新值，异步结果可能覆盖该更新值；若查询期间任务栏布局变化，完成时用 `win::get_window_rect(tray)` 取到的“新 rect”会被当作结果对应布局写入。 | 查询开始前记录 `tb_rect_before`；完成时若 `tb_rect_before != 当前 tb_rect` 或已有缓存项 `at_ms > lookup_start` 则放弃写入（或加 generation 计数）。实测窗口极短且均仍为 Unique 有效值，未触发错误目标。 |
| F-3 | 低-信息（沿用 E4 规则） | `crates/daemon/src/uia.rs:220-230`、`L178` | 标题层为大小写不敏感子串匹配，极短/通用标题在 AppId 未命中时可能唯一匹配无关按钮；rect 校验只覆盖水平方向（`right>left && left<monitor_right-50`），未校验 top/bottom/right 上界。 | 后续可为标题层加最小长度/词边界，并为 rect 增加纵向与右边界校验；仅影响弱回退层，当前测试未触发。 |
| F-4 | 信息（既有 P1 路径） | `crates/daemon/src/daemon.rs:349-365` | `open_snapshot` 失败与 `invalid_hwnd` 两个早退分支未调用 `rollback_event`；若 restore 且 `we_cloaked` 时快照不可读或 HWND 已销毁，Hook 清理线程仍等 `uncloak_event` 至 5 s 超时后才本地回滚（P1 既有行为，非 P2-B 引入）。 | 若后续处理可在 `invalid_hwnd` 分支在已知 `we_cloaked` 时补 `rollback_event`；`open_snapshot` 失败时无事件头，需协议侧或 Hook 兜底，暂不扩大范围。 |
| F-5 | 信息（健壮性） | `crates/daemon/src/daemon.rs:230-256` | `uia_inflight` 的插入/移除非 RAII；若查询线程 panic 则该 hwnd 永不再触发异步查询（只影响该窗口首次跳过动画）。 | 用 guard 结构体 Drop 移除 key 即可；当前 `lookup_taskbar_button` 无已知 panic 点。 |

### 10.4 测试证据核对（仅核对已有产物，未重跑）

| 项目 | 核对结果 | 证据 |
| :--- | :--- | :--- |
| Notepad 真实定位 | `unique via=appid target_x=693 elapsed=138.20ms`；候选 `记事本 - 1 个运行窗口` / `Appid: Microsoft.WindowsNotepad_8wekyb3d8bbwe!App` center 693；真实点击 → iconic true→false | `target/p2b_evidence/uia_test_notepad.txt`、`p2b_results.json` |
| Explorer 真实定位 | `unique via=appid target_x=165 elapsed=267.52ms`；候选 `文件资源管理器 - 2 个运行窗口 已固定` / `Appid: Microsoft.Windows.Explorer` center 165（≠960） | `target/p2b_evidence/uia_test_explorer.txt`、`p2b_results.json` |
| 首次非任务栏触发 / 后续动画 | 首 minimize 与紧接 restore 各 1 次 `target_for failed: target_unresolved`（metrics seq1/2 `target_fail`，无 960 动画）；restore 回滚 `visible && cloak=0 && !iconic` 92.59 ms；`UIA_RESOLVED target_x=693 unique appid 298.86ms`；`ANIM seq3 minimize / seq4 restore target_x=693`；`any_anim_960=false` | `target/p2b_evidence/first_anim/`、`p2b_results.json` |
| 光标快速路径 | 光标 `(693,1056)` 在任务栏内；首 minimize `ANIM target_x=693 == cursor_x`；`target_fail=0`、`UIA_RESOLVED=0` | `target/p2b_evidence/fastpath/`、`p2b_results.json` |
| minimize/restore 回归 | 10/10 轮状态全通过；metrics 20 行：1 `target_fail` + 19 `ok=1`，全部 19 个 `ANIM target_x=693`；`UIA_RESOLVED 693 unique appid 218.13ms` | `target/p2b_evidence/e2e/` |
| syscommand 回归 | 3/3 轮状态全通过；metrics 6 行：1 `target_fail` + 5 `ok=1`，全部 5 个 `ANIM target_x=693` | `target/p2b_evidence/e2e_syscommand/` |
| `cargo test --workspace` | EXIT=0；`lumen-geometry` 5 passed、`lumendockd` 10 passed、其余 0 tests；共 15 passed / 0 failed | 本轮 P2-B 实施时实际执行输出；未重跑 |
| 未确认项 | 真实重复 AppId 按钮的 Ambiguous（仅纯函数单测）；高 DPI/多屏/其他语言/自动隐藏；极端负载下 150ms ack | 沿用报告 §8 标记，未补造 |

### 10.5 P2-B 最终判定：**CONDITIONAL PASS**

- **核心目标已达成并真机验证**：记事本本地化名称经 `Appid: Microsoft.WindowsNotepad_...` 唯一命中正确按钮（693，真实点击往返验证）；Explorer 经 `Appid: Microsoft.Windows.Explorer` 唯一命中正确按钮（165，非 960）；三层唯一性解析保证 `Ambiguous/Unresolved` 不输出 `target_x`、不取首个；`target_for` 删除 960 中点回退，首次非任务栏触发走安全失败并在 UIA 完成后使用正确目标；restore 回滚 92.59 ms；光标快速路径保留；minimize/restore/syscommand 回归通过；单测 15/15 通过。
- **判定为 CONDITIONAL 而非 PASS 的依据**：发现 F-1（AppId stem 子串匹配在按钮列表不完整时的潜在误命中风险）与 F-2（异步查询结果覆盖较新缓存/布局变化期间写入竞态）两项未在真机触发的残余风险；真实 Ambiguous 未在真机构造（仅单测）；多显示器/高 DPI/其他语言/自动隐藏未在本轮复测。无阻断性缺陷，建议在 P2-C 或后续修复 F-1/F-2 并补相应单测后再转 PASS。
- 本轮复审未修改任何源码、未提交、未推送、未进入后续阶段。
