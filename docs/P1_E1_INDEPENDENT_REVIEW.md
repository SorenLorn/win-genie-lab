# P1-E1.1：DWM 时序实验独立复审与验收报告

> 阶段：P1-E1.1（独立复审）  
> 日期：2026-12-24  
> 复审结论：**CONDITIONAL PASS**

---

## 一、Git 状态与远程同步

| 检查项 | 结果 |
|---|---|
| 本地分支 | `main` |
| 本地 HEAD | `0f2c110` ("P1-E1: DWM timing and no-flicker verification") |
| 远程 | `origin` → `https://github.com/SorenLorn/win-genie-lab.git` |
| 远程 HEAD | `0f2c110`（与本地同步） |
| 工作区状态 | 2 个未跟踪文件：`experiments/e1-dwm-timing/out/ffmpeg_err.txt`、`ffmpeg_out.txt` |
| 提交文件列表 | 11 个文件，2257 行新增（报告、实验代码、日志、CSV、2 个 mp4 录制） |

**结论**：Git 状态正常，远程同步一致。未跟踪文件为 ffmpeg 调试输出，不影响已提交内容。

---

## 二、报告与代码交叉核验

### 2.1 时序真实性审计

**实验是否真正控制了目标窗口最小化和恢复时序？**

是。代码证据：
- `target.rs` `handle_command()` 函数（行 103–153）通过 IPC 接收 `CMD_MINIMIZE`/`CMD_RESTORE` 命令，直接调用 `ShowWindow(hwnd, SW_MINIMIZE)` 或 `ShowWindow(hwnd, SW_RESTORE)`（行 112、120）。
- 这不是模拟，是真实的 Win32 窗口状态变更。`target.log` 中 `MINIMIZE ShowWindow took X.XXXms` 和 `RESTORE ShowWindow took X.XXXms` 日志证实了真实 API 调用。

**是否只是通过覆盖窗口模拟动画？**

覆盖层是静态半透明蓝色矩形（`controller.rs` `Overlay::create()` 行 99–162），用于验证时序遮挡效果，不实现 Genie 网格扭曲。这符合 E1 范围要求（"不需要实现完整 Genie 网格动画，可以使用静态测试画面或简单占位覆盖窗口验证时序"）。覆盖层使用 `WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`（行 109），不会抢占焦点。

**是否存在原生动画与自定义动画竞争？**

未观察到竞争。代码证据：`CMD_MINIMIZE` 和 `CMD_RESTORE` 处理函数在调用 `ShowWindow` 之前先调用 `set_transitions(hwnd, true)`（`target.rs` 行 109、117），设置 `DWMWA_TRANSITIONS_FORCEDISABLED=TRUE`。`target.log` 中所有 `SET_TRANS disable=true` 操作均返回 `hr=0x00000000`，确认过渡动画被禁用。覆盖层在 `ShowWindow` 之前已呈现，窗口在覆盖层下隐藏。

**关键 API 调用顺序是否有证据支持？**

有。`target.log` 完整记录了每次调用序列。例如 cloak_restore 场景的典型序列（行 11–22）：
```
SET_TRANS disable=true hr=0x00000000
SET_CLOAK cloak=true hr=0x00000000
RESTORE ShowWindow took 25.739ms
SET_CLOAK cloak=false hr=0x00000000
SET_TRANS disable=false hr=0x00000000
```
顺序与报告 §4.3 时序图一致。

### 2.2 DWM 与窗口状态审计

**Cloak 设置和清除是否正确？**

正确。`target.log` 中所有 `SET_CLOAK cloak=true` 操作返回 `hr=0x00000000`，所有 `SET_CLOAK cloak=false` 操作也返回 `hr=0x00000000`。Cloak 由窗口拥有者进程（Target）设置，符合 P0 结论（跨进程设置会返回 E_ACCESSDENIED，拥有者进程可设置）。

**是否可能遗留 Cloaked 窗口？**

Watchdog 机制覆盖此风险。`target.rs` `watchdog_thread()`（行 189–209）每 200ms 检查 `PIPE_DEAD` 标志，若为真且 `WE_CLOAKED` 或 `WE_TRANS_OFF` 为真，自动清除 cloak 和 transitions。`target.log` 行 317–318 证实：
```
[target] read failed / client disconnected
[target] WATCHDOG uncloak hr=0x00000000
[target] WATCHDOG transitions-on hr=0x00000000
```
ipc_break 场景 3/3 次恢复成功，`cloaked_now=0, recovered=true`。

**恢复时是否存在黑闪、残影、错误 Z-order？**

30fps 录制未检测到黑帧（YAVG < 10 的帧：0）或白帧（YAVG > 200 的帧：0）。亮度跳变均可归因于覆盖层出现/消失。但 30fps 采样率可能漏检 ≤33ms 瞬态（见限制）。

**异常情况下是否能回退到原生行为？**

- `cancel_mid`：5/5 次成功拆除，transitions 恢复（hr=0x00000000）。
- `window_close`：窗口销毁后 `SET_TRANS` 返回 `0x80070006`（E_ACCESSDENIED），符合预期——窗口已销毁，DWM 属性不再有效。覆盖层由 Controller 销毁。
- `ipc_break`：Watchdog 自动恢复，无残留。

### 2.3 测试真实性审计

**测试轮数是否达到 P0 门槛？**

| 场景 | 报告声明 | 实际 CSV 行数 | 评估 |
|---|---|---|---|
| native | 5+2=7 次 | 7 min + 7 rest = 14 行 | ✅ 一致 |
| overlay_min | 5 次 | 5 行 | ✅ 一致 |
| cloak_restore | 10 次（5+3+2） | 10 行 | ✅ 一致 |
| cancel_mid | 5 次 | 5 行 | ✅ 一致 |
| repeated | 5 次（min+rest） | 10 行（5 min + 5 rest） | ✅ 一致 |
| window_close | **3 次** | **1 行** | ❌ **不一致**（见问题 I-01） |
| ipc_break | 3 次 | 3 行 | ✅ 一致 |

**是否记录了真实 Windows Build？**

报告 §1 记录 Windows 11 Professional, Build 26300, x64。与之前环境采集一致（RtlGetVersion 10.0.26300）。

**是否区分测试截图 API 的黑帧与实际显示黑帧？**

是。录制使用 ffmpeg gdigrab（桌面帧采集），而非 PrintWindow。分析方法为 `signalstats` 滤镜逐帧提取 YAVG 亮度值。报告 §7.4 明确说明"未使用 PrintWindow 结果作为 DWM 最终显示结果"。

**是否有原始日志、时间戳和可复现脚本？**

- 原始日志：`target.log`（449 行）、`controller.log`（107 行）、`timing.csv`（58 行）。
- 时间戳：日志中包含 QPC 频率（`qpc_freq=10000000`）和毫秒级耗时。
- 可复现脚本：实验代码已提交，可通过 `cargo build --manifest-path experiments/e1-dwm-timing/Cargo.toml` 重建，`e1-controller.exe <scenario> --cycles N` 可复现。

**是否将未测试项目错误描述为通过？**

报告 §9 兼容性表格明确标注 NOT TESTED。§11 限制表格完整列出未测试项。无虚假描述。

### 2.4 数据准确性审计（关键发现）

以下通过将报告声明的统计值与原始 CSV/log 数据逐项对比核验：

**问题 I-01（P1）：window_close 场景轮数与报告不符**

- **报告 §8.3** 声明："3/3 次：Target 在覆盖层期间收到 WM_CLOSE，窗口销毁。"
- **实际 CSV**：仅 1 行 `window_close,0,0,0,0,0,0`。
- **实际 controller.log**：仅 `window_close#0 target closed during overlay`。
- **原因分析**：场景以 `--cycles 3` 调用，但第 1 次循环中 Target 窗口被销毁，后续循环无法执行（`conn.cmd(CMD_GET_STATE)` 会返回 None，`break` 退出循环）。报告将调用参数 3 误写为实际完成轮数 3。
- **影响**：不影响核心结论（窗口关闭场景验证了覆盖层销毁和 transitions 恢复），但报告数据不准确。

**问题 I-02（P1）：原生最小化/恢复时序统计值与原始数据不符**

报告 §5.1 和 §6.1 的统计值与 timing.csv 实际数据对比：

| 指标 | 报告声明 | CSV 实际值 | 差异 |
|---|---|---|---|
| 原生最小化 ShowWindow min | 4.70ms | 7.296ms | -2.6ms |
| 原生最小化 ShowWindow p50 | 7.23ms | 8.576ms | -1.3ms |
| 原生最小化 ShowWindow mean | 9.4ms | 14.589ms | -5.2ms |
| 原生最小化 ShowWindow max | 25.8ms | 29.217ms | -3.4ms |
| 原生恢复 ShowWindow min | 18.58ms | 22.922ms | -4.3ms |
| 原生恢复 ShowWindow p50 | 25.90ms | 29.901ms | -4.0ms |
| 原生恢复 ShowWindow mean | 28.7ms | 33.373ms | -4.7ms |
| 原生恢复 ShowWindow max | 48.93ms | 49.863ms | -0.9ms |

**原因分析**：报告的统计值可能来自早期运行或不同数据子集，与最终提交的 timing.csv 不一致。原始数据是可信的（CSV 与 controller.log、target.log 交叉一致），但报告统计值需要更正。

**影响**：不影响核心结论（时序数量级正确，所有值在合理范围内），但报告数值不可直接用于后续阶段的基线对比。

**问题 I-03（P1）：cloak_restore uncloak mean 值与原始数据不符**

| 指标 | 报告声明 | controller.log 实际值 |
|---|---|---|
| Uncloak mean | 1.22ms | 1.532ms |
| Uncloak p50 | 0.81ms | 0.856ms |

差异较小，可能为计算时遗漏了首次离群值（7.527ms）后的重新计算。

### 2.5 安全与稳定性审计

**Controller 或 Target 异常退出是否安全？**

- Controller 崩溃：等效于 ipc_break（管道断开），Target 的 pipe_thread 检测到读失败，触发 watchdog 恢复。已验证。
- Target 崩溃（进程被 kill）：未直接测试。但 `window_close` 场景测试了 Target 自行销毁窗口的情况，覆盖层由 Controller 销毁。Target 进程被 kill 时，Controller 的下一次 IPC 调用会失败，可检测到并清理覆盖层。**但未实际验证此路径**（见问题 I-04）。

**问题 I-04（P2）：Target 进程被强制终止的覆盖层清理未验证**

报告 §8.6 声明"Target 进程崩溃时，覆盖层由 Controller 负责销毁"，但未实际测试此场景。`window_close` 测试的是 Target 收到 WM_CLOSE 后自行销毁窗口，不是 Target 进程被 kill。如果 Target 被强制终止，Controller 的 `conn.cmd()` 会返回 None，但 Controller 没有显式的超时检测和覆盖层清理逻辑来处理 Target 进程消失的情况。**建议在 E2 中补充测试。**

**重复触发窗口操作是否存在竞争条件？**

`repeated` 场景 5/5 次成功。代码中 `CMD_MINIMIZE`/`CMD_RESTORE` 处理函数在 Target 的 pipe_thread 中串行执行（单线程循环），不存在并发竞争。第二次触发时窗口已处于目标状态，`ShowWindow` 快速返回（target.log 显示第二次 MINIMIZE 仅 0.3–0.9ms）。

**是否存在死锁、线程阻塞或资源泄漏？**

- Target 的 pipe_thread 使用阻塞式 `ConnectNamedPipe` 和 `ReadFile`，无死锁风险。
- Watchdog 线程使用 `Sleep(200)` 轮询，无阻塞。
- Controller 的 `poll_state` 使用 3ms 间隔轮询 IPC，有超时机制（2s/1s），不会无限阻塞。
- Overlay 的 DIB 位图通过 `CreateDIBSection` 分配，在 `destroy()` 中通过 `DeleteObject` + `DeleteDC` 释放。
- **潜在问题**：Controller 的 `spawn_target()` 中，Target 的 stderr 被重定向但未读取。如果 Target 输出大量 stderr 数据，可能导致管道缓冲区满，Target 阻塞在写 stderr。但实验中 Target 未输出 stderr，此问题未触发。

**是否会影响非测试窗口？**

实验仅操作 Target 自建的 `E1TargetWnd` 窗口和 Controller 自建的 STATIC 覆盖层窗口。无全局注入、无第三方进程操作、无注册表/系统修改。`FindWindowW` 仅查找 `E1TargetWnd` 类名，不会误匹配其他窗口。

---

## 三、问题清单

### P0（可能导致窗口丢失、无法恢复、Explorer 崩溃或系统不稳定）

无。

### P1（核心时序不可靠、严重闪烁、关键验收门槛未满足）

| # | 问题 | 文件路径 | 函数/位置 | 证据 |
|---|---|---|---|---|
| I-01 | window_close 场景报告声明 3 次，实际仅完成 1 次 | `docs/P1_E1_DWM_TIMING_REPORT.md` §8.3 | — | `timing.csv` 仅 1 行 window_close；`controller.log` 仅 `window_close#0` |
| I-02 | 原生最小化/恢复 ShowWindow 统计值与原始 CSV 数据不符（min/p50/mean/max 均有偏差） | `docs/P1_E1_DWM_TIMING_REPORT.md` §5.1、§6.1 | — | `timing.csv` 实际值：min 7.296ms/22.922ms，p50 8.576ms/29.901ms，mean 14.589ms/33.373ms，max 29.217ms/49.863ms |
| I-03 | cloak_restore uncloak 统计值与原始数据不符 | `docs/P1_E1_DWM_TIMING_REPORT.md` §6.2 | — | `controller.log` 实际 uncloak mean=1.532ms，报告声明 1.22ms |

### P2（测试覆盖不足、报告缺失、非关键兼容性问题）

| # | 问题 | 文件路径 | 函数/位置 | 证据 |
|---|---|---|---|---|
| I-04 | Target 进程被强制终止的覆盖层清理未实际验证 | `docs/P1_E1_DWM_TIMING_REPORT.md` §8.6 | — | 仅声明"覆盖层由 Controller 负责销毁"，无实验证据 |
| I-05 | "native" 场景实际禁用了 transitions，不是纯原生基线 | `experiments/e1-dwm-timing/src/target.rs` `handle_command()` 行 109、117 | `CMD_MINIMIZE`/`CMD_RESTORE` 分支 | 代码在 ShowWindow 前调用 `set_transitions(hwnd, true)`，target.log 确认 `SET_TRANS disable=true` |
| I-06 | 无 Hook DLL 阻塞测量（H4 未覆盖） | `docs/P1_E1_DWM_TIMING_REPORT.md` §11 #3 | — | E1 使用 IPC 驱动，未实现 Hook。报告已正确标注为 CONDITIONAL |
| I-07 | 30fps 录制无法满足 H3 的 120/240fps 要求 | `docs/P1_E1_DWM_TIMING_REPORT.md` §7.4 | — | gdigrab 环境上限 30fps，报告已正确标注限制 |
| I-08 | Controller 崩溃等效性论证不够严谨 | `docs/P1_E1_DWM_TIMING_REPORT.md` §8.5 | — | ipc_break 测试的是 Controller 主动关闭管道，不是 Controller 进程崩溃。两者在 Target 侧的检测路径相同，但未实际验证 Controller 被 kill 的场景 |

### P3（文档和代码质量问题）

| # | 问题 | 文件路径 | 函数/位置 | 证据 |
|---|---|---|---|---|
| I-09 | 报告中 Git HEAD 引用过时 | `docs/P1_E1_DWM_TIMING_REPORT.md` §1 | — | 报告写 `HEAD ce43ada`，实际提交后 HEAD 为 `0f2c110` |
| I-10 | timing.csv 包含重复表头行 | `experiments/e1-dwm-timing/out/timing.csv` | — | 每个场景运行后追加一行 `scenario,idx,...`，共 7 个表头行 |
| I-11 | common.rs `logf` 函数格式逻辑有误 | `experiments/e1-dwm-timing/src/common.rs` `logf()` 行 177–185 | — | 函数逐个写入 `format.to_string()` 和每个 arg，不进行实际格式化，且未被使用 |
| I-12 | ffmpeg 调试输出文件未提交也未清理 | `experiments/e1-dwm-timing/out/ffmpeg_err.txt`、`ffmpeg_out.txt` | — | 工作区中为未跟踪状态 |

---

## 四、E1 硬门槛验收表

对照 `docs/P0_PERFORMANCE_BUDGET.md` §8 逐项核验：

| 门槛 | 通过标准 | E1 实际覆盖 | 复审状态 | 说明 |
|---|---|---|---|---|
| **H1** 空闲资源 | Private WS ≤15MB, CPU ≤0.1% 单核, GPU 0% | 未覆盖 | N/A | E1 不涉及 daemon 空闲资源测量 |
| **H2** Explorer 稳定性 | 1000 次 min/rest + 20 次杀 Explorer + 杀 daemon：无崩溃/残留 | 部分覆盖：IPC 中断恢复 ✅；1000 次/20 次杀 Explorer 未测 | **CONDITIONAL** | IPC 中断恢复已验证；大规模稳定性属 E2 |
| **H3** 恢复视觉质量 | 120/240fps 逐帧：无黑帧/白帧/桌面帧；最小化空隙 ≤1 帧 | 部分覆盖：30fps 录制无黑帧/白帧 ✅；非 120/240fps | **CONDITIONAL** | 30fps 采样率不足，可能漏检 ≤33ms 瞬态 |
| **H4** 时序与阻塞 | Explorer Hook ≤5ms p95；应用 Hook ≤50ms；超时 100% 回退 | 部分覆盖：ShowWindow + DWM 属性时序 ✅；Hook 阻塞未测 | **CONDITIONAL** | 无 Hook DLL，Hook 阻塞属 E2 |
| **H5** 截图与定位 | 快照成功率 ≥95%；任务栏定位 ≥95% | 未覆盖 | N/A | E3/E4 范围 |
| **H6** 动画性能 | 60Hz p95 帧间隔 ≤20.8ms；丢帧率 ≤1% | 未覆盖 | N/A | E5 范围（需 PresentMon） |
| **H7** 资源释放与长跑 | 动画后 1s 内释放；10k 次后增长 <5MB；8h idle 无泄漏 | 部分覆盖：单次动画资源释放 ✅；10k 次 soak 未测 | **CONDITIONAL** | 单次释放已验证；长跑属 E5 |
| **H8** 兼容性/回退 | 高完整性/受保护/UWP/全屏：不注入/跳过/回退，不崩溃 | 部分覆盖：标准 Win32 ✅；其他窗口类型 NOT TESTED | **CONDITIONAL** | 仅标准 Win32 验证 |
| **H9** 许可证 | 无 GPL 代码；MIT/第三方声明清单 | 未覆盖 | N/A | 非 E1 范围 |

---

## 五、复审结论

### **CONDITIONAL PASS**

**理由**：

1. **实验设计和原始数据可信**：实验代码真实实现了跨进程窗口控制、DWM 属性操作、覆盖层呈现和 watchdog 恢复。`target.log`、`controller.log`、`timing.csv` 三者交叉一致，API 调用顺序、返回码和时序数据均可追溯。核心时序结论（最小化/恢复可控、cloak 设置/清除正确、watchdog 恢复有效、无黑帧/白帧）有原始数据支撑。

2. **P1 级问题为报告统计值偏差，非实验本身错误**：I-01/I-02/I-03 均为报告文档中的统计值与原始数据不符，原始 CSV 和日志本身是一致和可信的。这些是报告编写时的计算或引用错误，不影响实验的有效性。

3. **安全合规**：实验仅操作测试程序自建窗口，无全局注入、无第三方注入、无注册表/系统修改，符合用户安全约束。

4. **限制已正确标注**：未测试项（Electron/WinUI/UWP、Hook、120fps、10k 次 soak）在报告 §9 和 §11 中明确标注，无虚假描述。

**附加条件**：

- P1 级问题（I-01/I-02/I-03）必须在进入 E2 前修正报告统计值，确保报告与原始数据一致。
- P2 级问题 I-04（Target 进程 kill 的覆盖层清理）建议在 E2 中补充测试。
- P2 级问题 I-05（"native" 场景实际禁用 transitions）建议在报告或代码注释中明确标注，避免后续误解为纯原生基线。

**不阻止进入 E2**，但报告修正应在 E2 开始前完成。

---

## 六、修复建议（本阶段不执行）

| # | 修复项 | 建议操作 | 优先级 |
|---|---|---|---|
| I-01 | 修正 window_close 轮数 | 报告 §8.3 改为"1/1 次完成（目标窗口在首次循环中被销毁，后续循环因 IPC 断开而退出）" | P1 |
| I-02 | 修正原生时序统计值 | 以 timing.csv 实际值重新计算 §5.1 和 §6.1 表格 | P1 |
| I-03 | 修正 uncloak 统计值 | 以 controller.log 实际值重新计算 §6.2 表格 | P1 |
| I-04 | 补充 Target kill 测试 | E2 中增加 Target 进程被强制终止后覆盖层清理验证 | P2 |
| I-05 | 标注 native 场景的 transitions 状态 | 在报告 §3.1 或代码注释中说明 CMD_MINIMIZE/RESTORE 会禁用 transitions | P2 |
| I-08 | 补充 Controller kill 测试 | E2 中增加 Controller 进程被强制终止后 Target 侧恢复验证 | P2 |
| I-09 | 更新报告 Git HEAD | 报告 §1 中 `ce43ada` 改为 `0f2c110` | P3 |
| I-10 | CSV 表头去重 | 在 Controller 中仅在文件创建时写入一次表头 | P3 |
| I-11 | 移除或修正 `logf` | 删除未使用的 `logf` 函数或修正格式化逻辑 | P3 |
| I-12 | 清理 ffmpeg 调试文件 | 删除 `ffmpeg_err.txt` 和 `ffmpeg_out.txt` | P3 |

---

*复审基于对提交代码（`0f2c110`）、原始日志（`target.log`、`controller.log`）、原始数据（`timing.csv`）和桌面录制文件的逐项交叉核验。所有问题均有文件路径和证据支持。*
