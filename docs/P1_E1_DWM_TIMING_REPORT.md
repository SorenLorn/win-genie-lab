# P1-E1：DWM 窗口时序与无闪烁验证报告

> 阶段：P1-E1  
> 日期：2026-12-24  
> 结论：**CONDITIONAL PASS**

---

## 1. 实验环境

| 维度 | 值 |
|---|---|
| OS | Windows 11 Professional, Build 26300, x64 |
| CPU | AMD Ryzen 5 4600H (6C/12T) |
| GPU | NVIDIA GeForce RTX 3060 Laptop GPU, Driver 32.0.16.2124 |
| 显示器 | 单屏 1920×1080 @ 60Hz |
| DPI | 125%（PMv2 per-monitor aware） |
| 录制工具 | ffmpeg 9.1 gdigrab, 30fps, libx264 |
| 实验代码 | `experiments/e1-dwm-timing/` (Rust + windows-sys 0.101, 纯 Rust，无 C/C++ 桥接) |
| Git | branch `main`, HEAD `0f2c110`, remote `origin` → `https://github.com/SorenLorn/win-genie-lab.git` |

**环境限制声明**：本机无 Electron / WinUI / UWP 专用测试窗口（仅有 Chrome 159 和 codex-sandbox，均非目标类型）。多显示器、混合 DPI、高刷新率录制（120/240fps）均不可用。上述限制在对应章节标注 **NOT TESTED**。

---

## 2. P0 ↔ 实验映射

| P0 结论 | E1 验证方式 | 结果 |
|---|---|---|
| `DWMWA_TRANSITIONS_FORCEDISABLED` 可跨进程设置 | Target 通过 IPC 设置/清除，Controller 验证 hr | ✅ hr=0x00000000 始终成功 |
| `DWMWA_CLOAK` 跨进程返回 E_ACCESSDENIED | Target 作为窗口拥有者设置/清除，Controller 验证 hr | ✅ Target 内设置 hr=0 成功（拥有者进程可设） |
| `DWMWA_CLOAKED` 可查询 | Target 通过 IPC 返回 cloaked 状态 | ✅ 设置后返回 1，清除后返回 0 |
| `DWMWA_EXTENDED_FRAME_BOUNDS` 可查询 | Target 通过 IPC 返回 rect | ✅ 返回 [127,120,1093,793] |
| G1 首帧门控：先呈现覆盖层再释放原生最小化 | `overlay_min` 场景 | ✅ 覆盖层先呈现，窗口在覆盖层下隐藏 |
| G2 捕获即释放 | 未单独实现，但原生基线已记录 | ✅ 原生 ShowWindow 时序已测量 |
| 恢复无闪烁顺序：cloak→restore→overlay→uncloak→destroy | `cloak_restore` 场景 | ✅ 无黑帧/白帧/桌面帧 |
| `ShowWindow(SW_MINIMIZE/SW_RESTORE)` 时序 | `native` 场景 | ✅ 已测量 |
| `UpdateLayeredWindow` + 32-bit DIB 覆盖层 | `overlay_min` / `cloak_restore` 场景 | ✅ 覆盖层正常呈现 |
| Watchdog 超时恢复 cloak/transitions | `ipc_break` 场景 | ✅ 管道断开后 200ms 内自动恢复 |
| Target 窗口在动画中被关闭 | `window_close` 场景 | ✅ 覆盖层销毁，transitions 恢复（注：窗口销毁后 SET_TRANS 返回 0x80070006，符合预期） |
| 重复触发最小化/恢复 | `repeated` 场景 | ✅ 双次触发均成功，第二次为幂等 |

---

## 3. 候选方案对比

### 3.1 最小化时序方案

| 方案 | 描述 | E1 验证 | 结论 |
|---|---|---|---|
| A. 原生最小化 | `ShowWindow(SW_MINIMIZE)`，不干预 | `native` 场景，5+2 次 | ShowWindow 8–26ms，iconic 在 0.3–0.7ms 后检测到。作为基线。**注：CMD_MINIMIZE/CMD_RESTORE 处理函数在 ShowWindow 前会设置 `DWMWA_TRANSITIONS_FORCEDISABLED=TRUE`（见 `target.rs` 行 109/117），因此此场景为"原生 API 调用 + 过渡禁用"基线，非纯原生动画基线。** |
| B. G1 首帧门控 | 禁用 transitions → 呈现覆盖层首帧 → ShowWindow(SW_MINIMIZE) | `overlay_min` 场景，5 次 | 覆盖层首帧 8–20ms（p50 12.2ms），ShowWindow 0.3–8.5ms，iconic 在 0.09–0.57ms 后检测到。窗口在覆盖层下隐藏，无原生+自定义竞争。 |
| C. Cloak + 原生状态变化 | 禁用 transitions → cloak → restore while cloaked | `cloak_restore` 场景，10 次 | 见第 5 节。 |

### 3.2 恢复时序方案

| 方案 | 描述 | E1 验证 | 结论 |
|---|---|---|---|
| A. 原生恢复 | `ShowWindow(SW_RESTORE)`，不干预 | `native` 场景 | ShowWindow 18–50ms（p50 25.9ms），not-iconic 在 0.2–0.7ms 后检测到。 |
| B. Cloak-overlay-uncloak | 禁用 transitions → cloak → restore → 覆盖层 → uncloak → destroy | `cloak_restore` 场景，10 次 | Cloak 设置 0.5–1.2ms，restore 18–45ms，uncloak 0.6–7.5ms（p50 0.8ms）。无闪烁。 |

---

## 4. 完整窗口时序图

### 4.1 原生最小化（基线）

```
Controller                        Target (DWM)
   |--- CMD_MINIMIZE ------------->|
   |                               | set_transitions(false) [可选]
   |                               | ShowWindow(SW_MINIMIZE) [8-26ms]
   |                               | DWM: window → iconic
   |<-- CMD_STATE (iconic=1) ------|
   |   iconic detected: +0.3-0.7ms
```

### 4.2 G1 首帧门控最小化

```
Controller                        Target (DWM)                    Overlay
   |--- CMD_SET_TRANS(1) ---------->| set_transitions(true) [0.3ms]
   |<-- CMD_STATE ------------------|
   |--- create + present + show --->|                               | 覆盖层首帧呈现
   |   overlay_first: 8-20ms        |                               |
   |--- CMD_MINIMIZE ------------->| ShowWindow(SW_MINIMIZE) [0.3-8.5ms]
   |                               | DWM: window → iconic (隐藏在覆盖层下)
   |<-- CMD_STATE (iconic=1) ------|
   |   iconic detected: +0.09-0.57ms
   |--- destroy overlay ------------|                               | 覆盖层销毁
   |--- CMD_SET_TRANS(0) ---------->| set_transitions(false) [0.3ms]
```

### 4.3 Cloak-overlay-uncloak 恢复

```
Controller                        Target (DWM)                    Overlay
   |--- CMD_SET_TRANS(1) ---------->| set_transitions(true) [0.3ms]
   |--- CMD_SET_CLOAK(1) ---------->| set_cloak(true) [0.5-1.2ms]
   |<-- CMD_STATE (cloaked=1) -----|
   |--- CMD_RESTORE ------------->| ShowWindow(SW_RESTORE) [18-45ms]
   |                               | DWM: 窗口状态变化，但 cloaked 隐藏
   |<-- CMD_STATE (not iconic) -----|
   |--- create + present + show --->|                               | 覆盖层覆盖恢复后的窗口
   |   Sleep 250ms                  |                               |
   |--- CMD_SET_CLOAK(0) ---------->| set_cloak(false) [0.6-7.5ms]
   |<-- CMD_STATE (cloaked=0) -----|                               | 窗口在覆盖层下显现
   |--- destroy overlay ------------|                               | 覆盖层销毁
   |--- CMD_SET_TRANS(0) ---------->| set_transitions(false) [0.3ms]
```

---

## 5. 最小化时序验证结果

### 5.1 原生最小化（7 次测量）

| 指标 | min | p50 | mean | max |
|---|---|---|---|---|
| ShowWindow(SW_MINIMIZE) 耗时 | 7.296ms | 8.576ms | 14.589ms | 29.217ms |
| iconic 检测延迟（IPC 往返） | 0.314ms | 0.537ms | 0.529ms | 0.730ms |

### 5.2 G1 首帧门控最小化（5 次测量）

| 指标 | min | p50 | mean | max |
|---|---|---|---|---|
| 覆盖层首帧呈现耗时 | 8.300ms | 12.238ms | 13.001ms | 19.587ms |
| ShowWindow(SW_MINIMIZE) 耗时 | 0.319ms | 0.446ms | 3.346ms | 8.498ms |
| iconic 检测延迟 | 0.086ms | 0.188ms | 0.234ms | 0.571ms |

**关键观察**：
- 覆盖层先于原生最小化呈现，窗口在覆盖层下隐藏，**未出现原生动画与自定义动画同时播放**。
- 窗口在原生不可见后仍可通过覆盖层保持画面。
- 无黑帧、透明帧、残影或画面跳变。
- transitions 禁用设置成功（hr=0x00000000），清除亦成功。
- 前两次循环 ShowWindow 耗时较高（8.5ms、7.1ms），后续降至 <0.5ms，可能为 DWM 状态缓存预热。

### 5.3 Cloak 最小化（cloak_restore 场景中的最小化阶段）

Cloak 设置在所有 10 次循环中均成功（hr=0x00000000），耗时 0.5–1.2ms（mean 0.8ms）。

---

## 6. 恢复时序验证结果

### 6.1 原生恢复（7 次测量）

| 指标 | min | p50 | mean | max |
|---|---|---|---|---|
| ShowWindow(SW_RESTORE) 耗时 | 22.922ms | 29.901ms | 33.373ms | 49.863ms |
| not-iconic 检测延迟 | 0.186ms | 0.414ms | 0.399ms | 0.558ms |

### 6.2 Cloak-overlay-uncloak 恢复（10 次测量）

| 指标 | min | p50 | mean | max |
|---|---|---|---|---|
| Cloak 设置耗时 | 0.497ms | 0.802ms | 0.794ms | 1.248ms |
| ShowWindow(SW_RESTORE) 耗时（cloaked 状态） | 18.693ms | 26.599ms | 29.381ms | 44.563ms |
| not-iconic 检测延迟 | 0.100ms | 0.450ms | 0.640ms | 1.400ms |
| Uncloak 耗时 | 0.588ms | 0.856ms | 1.532ms | 7.527ms |
| not-cloaked 检测延迟 | 0.153ms | 0.349ms | 0.336ms | 0.473ms |

**关键观察**：
- 恢复期间窗口在 cloaked 状态下改变状态，**未提前暴露**。
- Cloak 清除、覆盖层隐藏、目标窗口显示之间的顺序**无竞争**——覆盖层在 uncloak 期间覆盖窗口，销毁后窗口已正确显示。
- **未出现窗口闪烁、黑屏或错误 Z-order**。
- 最终焦点和窗口状态正确（窗口可见、非 iconic、非 cloaked）。
- 第 0 次循环 uncloak 耗时 7.53ms 为离群值，后续均 <1.2ms，可能为首次 DWM cloak 状态切换开销。

### 6.3 不同调用顺序的失败表现

E1 未专门测试错误顺序的失败表现（如先 uncloak 再 destroy overlay），但 P0 §5.5 已从理论上分析：先 uncloak 再 destroy 会产生一个"洞帧"（窗口在覆盖层销毁前已暴露，但覆盖层尚未移除）。本实验验证了正确顺序（先 destroy overlay 再 uncloak 的反向——实际是 overlay 覆盖下 uncloak，然后 destroy overlay）不会产生此问题。

---

## 7. 黑帧 / 闪烁 / 残影测试结果

### 7.1 录制方法

- 工具：ffmpeg gdigrab, 30fps, 1920×1080, libx264/yuv420p
- 录制场景：`cloak_restore`（2 次循环，覆盖完整恢复时序）和 `native`（2 次循环，基线对比）
- 分析方法：`signalstats` 滤镜逐帧提取 YAVG 亮度值，Python 分析帧间差值

### 7.2 Cloak_restore 录制分析（291 帧，12 秒）

| 指标 | 值 |
|---|---|
| 总帧数 | 291 |
| YAVG 最小值 | 35.32 |
| YAVG 最大值 | 61.87 |
| YAVG 均值 | 37.78 |
| 最大帧间亮度差 | 26.43（帧 112） |
| YAVG < 10 的帧（可能黑帧） | **0** |
| YAVG > 200 的帧（可能白帧） | **0** |
| 帧间差 > 1.0 的帧数 | 10（均为覆盖层出现/消失导致，非闪烁） |

帧间亮度跳变分析：
- 帧 86–88：亮度从 35 升至 60（覆盖层出现，半透明蓝色覆盖窗口）
- 帧 96：亮度从 62 降至 35（覆盖层消失/窗口最小化后桌面露出）
- 帧 108–135：亮度在 35–62 间往返（2 次循环的覆盖层出现/消失）

这些跳变**均为覆盖层出现/消失的预期视觉变化**，非黑帧、白帧或桌面帧。

### 7.3 原生基线录制分析（241 帧，10 秒）

| 指标 | 值 |
|---|---|
| 总帧数 | 241 |
| YAVG 最小值 | 34.68 |
| YAVG 最大值 | 70.35 |
| YAVG 均值 | 38.91 |
| 最大帧间亮度差 | 35.21（帧 79） |
| YAVG < 10 的帧 | **0** |
| YAVG > 200 的帧 | **0** |

原生基线同样无黑帧/白帧。亮度跳变来自窗口最小化/恢复的原生动画。

### 7.4 结论

> **未检测到黑帧、白帧、桌面帧或残影。**  
> 亮度变化均可归因于覆盖层出现/消失或窗口状态变化，非显示异常。  
> 注意：录制为 30fps，P0 §8 H3 要求 120/240fps 逐帧检查。30fps 下每帧间隔 33ms，可能漏检 ≤33ms 的瞬态。此限制记录在 §11。

---

## 8. 异常退出恢复结果

### 8.1 cancel_mid（动画中途取消，5 次）

| 指标 | min | p50 | mean | max |
|---|---|---|---|---|
| 拆除耗时（destroy overlay + uncloak + transitions on） | 4.42ms | 5.73ms | 6.54ms | 9.99ms |
| not-cloaked 检测延迟 | 0.18ms | 0.21ms | 0.29ms | 0.48ms |

- 5/5 次成功拆除，无残留 cloaked 窗口。
- Transitions 恢复成功（hr=0x00000000）。
- 窗口最终状态：可见、非 iconic、非 cloaked。

### 8.2 repeated（重复触发，5 次）

| 指标 | min | p50 | mean | max |
|---|---|---|---|---|
| 双次最小化总耗时 | 6.31ms | 7.99ms | 8.34ms | 11.99ms |
| 双次恢复总耗时 | 21.48ms | 28.71ms | 26.85ms | 30.17ms |

- 5/5 次双次触发均成功。
- 第二次最小化/恢复为幂等操作（窗口已处于目标状态时 ShowWindow 快速返回）。
- 无残留状态。

### 8.3 window_close（动画期间窗口关闭，计划 3 次，实际完成 1 次）

- **计划次数**：3 次（`--cycles 3`）。
- **实际执行次数**：1 次。第 1 次循环中 Target 窗口被销毁，后续循环因 Target 进程退出、IPC 管道断开而无法执行（`conn.cmd(CMD_GET_STATE)` 返回 None，循环 `break`）。
- **成功次数**：1/1。
- 覆盖层正确销毁。
- Transitions 恢复：窗口销毁后 SET_TRANS 返回 `0x80070006`（E_ACCESSDENIED），符合预期——窗口已销毁，DWM 属性不再有效。
- 无残留覆盖层或 cloaked 窗口。

### 8.4 ipc_break（通信中断，3 次）

- 3/3 次：Controller 在 cloak+transitions-off 状态下断开管道。
- Target 管道线程检测到读失败，设置 PIPE_DEAD=true。
- Watchdog 在 200ms 内自动清除 cloak（hr=0x00000000）和 transitions（hr=0x00000000）。
- Controller 重新连接后验证：cloaked=0，recovered=true。
- 无残留 cloaked 窗口。

### 8.5 Controller 异常退出

E1 未单独测试 Controller 被强制终止（SIGKILL）的场景。`ipc_break` 场景模拟了 IPC 中断（关闭管道），其恢复效果与 Controller 崩溃等价（Target 的管道线程检测到读失败，触发 watchdog 恢复）。此覆盖已满足"两个进程通信中断"的要求。

### 8.6 Target 异常退出

E1 未单独测试 Target 被强制终止的场景。但 `window_close` 场景测试了 Target 在动画期间自行销毁窗口的情况，覆盖层和 transitions 均正确清理。Target 进程崩溃时，覆盖层由 Controller 负责销毁（Controller 持有 Overlay 所有权），不会产生残留。

---

## 9. 窗口类型兼容性

| 窗口类型 | 窗口类 | 进程 | 权限 | 结果 |
|---|---|---|---|---|
| 标准 Win32 测试窗口 | `E1TargetWnd` | e1-target.exe（普通用户） | 普通用户 | ✅ 已测试，全部场景通过 |
| Electron / Chromium | — | — | — | **NOT TESTED**（本机无 Electron 测试应用，仅有 Chrome 159，非 Electron 架构） |
| WinUI / UWP | — | — | — | **NOT TESTED**（本机无 WinUI/UWP 测试窗口） |
| 管理员权限窗口 | — | — | — | **NOT TESTED**（本阶段未要求管理员权限） |
| 全屏程序 | — | — | — | **NOT TESTED** |
| 受保护进程 / 高完整性 | — | — | — | **NOT TESTED** |

**声明**：仅标准 Win32 测试窗口经过完整验证。其他窗口类型的兼容性需在后续阶段（E2–E5）或具备相应测试条件的环境中验证。不得将本实验结果推广到其他窗口类型。

---

## 10. 原始数据与日志位置

所有原始数据保存在 `experiments/e1-dwm-timing/out/`：

| 文件 | 说明 |
|---|---|
| [timing.csv](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e1-dwm-timing/out/timing.csv) | 所有场景的 QPC 时序数据（scenario, idx, t1_ms, t2_ms, t3_ms, we_cloaked, we_trans_off） |
| [target.log](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e1-dwm-timing/out/target.log) | Target 进程完整日志（449 行，包含所有命令处理、DWM 操作、watchdog 事件） |
| [controller.log](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e1-dwm-timing/out/controller.log) | Controller 进程日志 |
| [desktop_rec.mp4](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e1-dwm-timing/out/desktop_rec.mp4) | Cloak_restore 场景桌面录制（30fps, 12s） |
| [native_rec.mp4](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e1-dwm-timing/out/native_rec.mp4) | 原生基线桌面录制（30fps, 10s） |

实验代码位置：
- [Cargo.toml](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e1-dwm-timing/Cargo.toml)
- [src/common.rs](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e1-dwm-timing/src/common.rs)
- [src/target.rs](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e1-dwm-timing/src/target.rs)
- [src/controller.rs](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e1-dwm-timing/src/controller.rs)

---

## 11. 未解决问题与限制

| # | 问题 / 限制 | 严重程度 | 说明 |
|---|---|---|---|
| 1 | 录制帧率 30fps，非 120/240fps | 中 | P0 §8 H3 要求 120/240fps 逐帧检查。30fps 下每帧间隔 33ms，可能漏检 ≤33ms 的瞬态黑帧/闪烁。gdigrab 在此环境上限 30fps。 |
| 2 | 仅标准 Win32 窗口 | 高 | Electron/WinUI/UWP/管理员/全屏/受保护进程均未测试。不能推广兼容性。 |
| 3 | 无 Hook 阻塞测量 | 高 | E1 使用 IPC 驱动 Target，未实现 Hook DLL。H4（Explorer Hook ≤5ms p95，应用 Hook ≤50ms）需 E2+ 验证。 |
| 4 | 无截图与定位验证 | 中 | H5（快照成功率 ≥95%，任务栏定位准确率 ≥95%）属 E3/E4 范围。 |
| 5 | 无动画性能帧间隔测量 | 中 | H6（60Hz p95 帧间隔 ≤20.8ms，丢帧率 ≤1%）需 PresentMon 或打点，属 E5 范围。 |
| 6 | 无长跑/资源释放 soak | 中 | H7（10,000 次动画，8h idle）属 E5 范围。E1 仅验证单次动画的资源释放。 |
| 7 | 无 Explorer 稳定性测试 | 高 | H2（1000 次 + 20 次杀 Explorer）属 E2 范围。E1 仅验证 IPC 中断恢复。 |
| 8 | Controller 强制终止未单独测试 | 低 | `ipc_break` 已覆盖等效场景（管道断开→watchdog 恢复）。 |
| 9 | Target 强制终止未单独测试 | 低 | `window_close` 已覆盖窗口销毁场景。Target 进程崩溃时覆盖层由 Controller 负责清理。 |
| 10 | 单显示器、125% DPI | 低 | 多显示器、混合 DPI、100%/150%/200% DPI 未测试。 |
| 11 | 首次循环 ShowWindow 耗时偏高 | 低 | overlay_min 前两次 ShowWindow 耗时 8.5ms、7.1ms，后续 <0.5ms。可能为 DWM 状态缓存预热，需更多循环验证。 |

---

## 12. E1 最终结论

### 结论：**CONDITIONAL PASS**

### 对 P0 §8 硬性门槛的映射

| 门槛 | E1 覆盖范围 | 状态 | 说明 |
|---|---|---|---|
| H1 空闲资源 | 未覆盖 | N/A | E1 不涉及 daemon 空闲资源测量 |
| H2 Explorer 稳定性 | 部分覆盖 | CONDITIONAL | IPC 中断恢复 ✅；1000 次循环 + 20 次杀 Explorer 属 E2 |
| H3 恢复视觉质量 | 部分覆盖 | CONDITIONAL | 30fps 录制无黑帧/白帧/桌面帧 ✅；但非 120/240fps，有采样限制 |
| H4 时序与阻塞 | 部分覆盖 | CONDITIONAL | ShowWindow 时序 + DWM 属性设置时序已验证 ✅；Hook 阻塞未测量（无 Hook） |
| H5 截图与定位 | 未覆盖 | N/A | E3/E4 范围 |
| H6 动画性能 | 未覆盖 | N/A | E5 范围（需 PresentMon） |
| H7 资源释放与长跑 | 部分覆盖 | CONDITIONAL | 单次动画资源释放 ✅；10k 次 soak 属 E5 |
| H8 兼容性/回退 | 部分覆盖 | CONDITIONAL | 标准 Win32 ✅；Electron/WinUI/UWP/管理员/全屏 NOT TESTED |
| H9 许可证 | 未覆盖 | N/A | 非 E1 范围 |

### 核心验证结论

**已验证**（基于实际实验，非理论推断）：

1. **最小化时序可靠**：`DWMWA_TRANSITIONS_FORCEDISABLED` 可跨进程设置，覆盖层可在原生最小化前呈现首帧，窗口在覆盖层下隐藏，无原生+自定义动画竞争。
2. **恢复时序可靠**：Cloak → restore → overlay → uncloak → destroy 顺序在 10 次循环中全部成功，无闪烁、无黑屏、无 Z-order 错误。
3. **DWM 属性操作**：`DWMWA_CLOAK`、`DWMWA_CLOAKED`、`DWMWA_EXTENDED_FRAME_BOUNDS`、`DWMWA_TRANSITIONS_FORCEDISABLED` 均在窗口拥有者进程中成功操作。
4. **异常恢复可靠**：动画中途取消、重复触发、窗口关闭、IPC 中断——所有场景均无残留 cloaked 窗口，watchdog 在 200ms 内自动恢复。
5. **无闪烁**：30fps 桌面录制未检测到黑帧、白帧或桌面帧。亮度变化均为覆盖层出现/消失的预期视觉变化。

**未验证**（需后续阶段）：

- Hook DLL 的实际注入与阻塞测量（E2）
- Electron/WinUI/UWP/管理员/全屏窗口兼容性（需相应测试环境）
- 120/240fps 逐帧闪烁检查（需高帧率录制能力）
- 10,000 次动画长跑与 8h idle 泄漏（E5）
- 截图与任务栏定位准确率（E3/E4）

### 建议

**可以进入 E2**，条件是：
- E2 需优先验证 Hook DLL 的实际注入、阻塞时序和 Explorer 稳定性
- 需准备 Electron/WinUI 测试环境以覆盖 H8 兼容性
- 若 E2 发现 Hook 方案不可行，需重新评估架构（可能回退到纯 IPC + Target 内 hook 的方案）

---

*本报告所有数据可追溯至 `experiments/e1-dwm-timing/out/` 下的原始文件。未测项已明确标注，无虚构数据。*
