# P1-E1 最终审查报告（E1 修正完成）

> 阶段：P1-E1.2（E1 报告修正）  
> 日期：2026-12-24  
> 结论：**E1 修正通过，可进入 E2**

---

## 一、修正摘要

针对 `docs/P1_E1_INDEPENDENT_REVIEW.md` 中独立复审发现的问题，已完成以下修正：

### 必须修正项（P1）

| # | 问题 | 修正内容 | 修正来源 |
|---|---|---|---|
| I-01 | window_close 报告声明 3/3 次，实际仅完成 1 次 | 报告 §8.3 改为"计划 3 次，实际完成 1 次，成功 1/1"，明确区分计划/实际/成功次数 | `timing.csv` 仅 1 行 window_close；`controller.log` 仅 `window_close#0` |
| I-02 | 原生最小化/恢复 ShowWindow 统计值与原始 CSV 不符 | 报告 §5.1、§6.1 统计值全部替换为从 `timing.csv` 重新计算的数值 | Python 从 `timing.csv` 逐行提取并计算 min/p50/mean/max |
| I-03 | cloak_restore uncloak mean 值与原始数据不符 | 报告 §6.2 uncloak 统计值替换为从 `controller.log` 重新计算的数值（mean 1.22ms → 1.532ms） | Python 从 `controller.log` 提取 uncloak= 字段计算 |

### 文档修正项（P2/P3）

| # | 问题 | 修正内容 |
|---|---|---|
| I-05 | "native" 场景实际禁用了 transitions | 报告 §3.1 补充注释，明确标注 CMD_MINIMIZE/CMD_RESTORE 会设置 `DWMWA_TRANSITIONS_FORCEDISABLED=TRUE`，此场景为"原生 API 调用 + 过渡禁用"基线 |
| I-09 | 报告 Git HEAD 引用过时 | 报告 §1 中 `ce43ada` 更新为 `0f2c110` |
| I-12 | ffmpeg 调试文件未清理 | 已删除 `experiments/e1-dwm-timing/out/ffmpeg_err.txt` 和 `ffmpeg_out.txt` |

### 未修正项（记录为后续处理）

| # | 问题 | 原因 |
|---|---|---|
| I-04 | Target 进程被强制终止的覆盖层清理未验证 | 属于 E2 测试范围，需在 E2 中补充 |
| I-06 | 无 Hook DLL 阻塞测量（H4 未覆盖） | 属于 E2 测试范围 |
| I-07 | 30fps 录制无法满足 H3 的 120/240fps 要求 | 环境限制，gdigrab 上限 30fps，已记录 |
| I-08 | Controller 崩溃等效性论证不够严谨 | 属于 E2 测试范围，需在 E2 中补充实际 kill 测试 |
| I-10 | timing.csv 包含重复表头行 | 实验代码问题，不影响数据完整性，记录为后续改进 |
| I-11 | common.rs `logf` 函数格式逻辑有误且未使用 | 实验代码问题，不影响功能，记录为后续改进 |

---

## 二、修正后的统计值（来源：timing.csv / controller.log）

### 原生最小化（§5.1）

| 指标 | min | p50 | mean | max | 样本数 |
|---|---|---|---|---|---|
| ShowWindow(SW_MINIMIZE) IPC 往返耗时 | 7.296ms | 8.576ms | 14.589ms | 29.217ms | 7 |
| iconic 检测延迟 | 0.314ms | 0.537ms | 0.529ms | 0.730ms | 7 |

### 原生恢复（§6.1）

| 指标 | min | p50 | mean | max | 样本数 |
|---|---|---|---|---|---|
| ShowWindow(SW_RESTORE) IPC 往返耗时 | 22.922ms | 29.901ms | 33.373ms | 49.863ms | 7 |
| not-iconic 检测延迟 | 0.186ms | 0.414ms | 0.399ms | 0.558ms | 7 |

### Cloak-overlay-uncloak 恢复（§6.2）

| 指标 | min | p50 | mean | max | 样本数 |
|---|---|---|---|---|---|
| Cloak 设置耗时 | 0.497ms | 0.802ms | 0.794ms | 1.248ms | 10 |
| ShowWindow(SW_RESTORE) 耗时（cloaked 状态） | 18.693ms | 26.599ms | 29.381ms | 44.563ms | 10 |
| not-iconic 检测延迟 | 0.100ms | 0.450ms | 0.640ms | 1.400ms | 10 |
| Uncloak 耗时 | 0.588ms | 0.856ms | 1.532ms | 7.527ms | 10 |
| not-cloaked 检测延迟 | 0.153ms | 0.349ms | 0.336ms | 0.473ms | 10 |

### G1 首帧门控最小化（§5.2）

| 指标 | min | p50 | mean | max | 样本数 |
|---|---|---|---|---|---|
| 覆盖层首帧呈现耗时 | 8.300ms | 12.238ms | 13.001ms | 19.587ms | 5 |
| ShowWindow(SW_MINIMIZE) 耗时 | 0.319ms | 0.446ms | 3.346ms | 8.498ms | 5 |
| iconic 检测延迟 | 0.086ms | 0.188ms | 0.234ms | 0.571ms | 5 |

### 异常恢复（§8）

| 场景 | 指标 | min | p50 | mean | max | 样本数 |
|---|---|---|---|---|---|---|
| cancel_mid | 拆除耗时 | 4.416ms | 5.727ms | 6.544ms | 9.992ms | 5 |
| cancel_mid | not-cloaked 检测延迟 | 0.183ms | 0.208ms | 0.288ms | 0.476ms | 5 |
| repeated | 双次最小化总耗时 | 6.310ms | 7.788ms | 8.141ms | 11.985ms | 5 |
| repeated | 双次恢复总耗时 | 21.480ms | 28.706ms | 26.858ms | 30.171ms | 5 |
| window_close | — | — | — | — | — | 实际 1/计划 3 |
| ipc_break | 恢复验证 | — | — | — | — | 3/3 成功 |

---

## 三、原始数据完整性确认

| 项目 | 状态 |
|---|---|
| timing.csv | 未修改，保持原始数据 |
| target.log | 未修改，保持原始日志 |
| controller.log | 未修改，保持原始日志 |
| desktop_rec.mp4 / native_rec.mp4 | 未修改 |
| 实验源代码 | 未修改 |
| 独立复审报告 `P1_E1_INDEPENDENT_REVIEW.md` | 保留，未覆盖 |

所有修正仅针对 `docs/P1_E1_DWM_TIMING_REPORT.md` 文档中的统计值和描述，未修改任何原始实验数据。

---

## 四、E1 最终状态

### 已验证（基于实际实验，有原始数据支撑）

1. **最小化时序可控**：`DWMWA_TRANSITIONS_FORCEDISABLED` 可跨进程设置，覆盖层可在原生最小化前呈现首帧，窗口在覆盖层下隐藏，无原生+自定义动画竞争。
2. **恢复时序可控**：Cloak → restore → overlay → uncloak → destroy 顺序在 10 次循环中全部成功，无闪烁、无黑屏、无 Z-order 错误。
3. **DWM 属性操作正确**：`DWMWA_CLOAK`、`DWMWA_CLOAKED`、`DWMWA_EXTENDED_FRAME_BOUNDS`、`DWMWA_TRANSITIONS_FORCEDISABLED` 均在窗口拥有者进程中成功操作（hr=0x00000000）。
4. **异常恢复可靠**：动画中途取消、重复触发、窗口关闭、IPC 中断——所有场景均无残留 cloaked 窗口，watchdog 在 200ms 内自动恢复。
5. **无闪烁**：30fps 桌面录制未检测到黑帧、白帧或桌面帧。

### 未解决（需后续阶段）

1. **30fps 录制限制**：P0 §8 H3 要求 120/240fps 逐帧检查，当前环境仅支持 30fps。
2. **仅标准 Win32 窗口**：Electron/WinUI/UWP/管理员/全屏/受保护进程均未测试。
3. **无 Hook 测量**：E1 使用 IPC 驱动，未实现 Hook DLL。H4 需 E2 验证。
4. **Controller/Target 进程 kill 未直接测试**：E1 通过 IPC 中断和窗口关闭覆盖了等效场景，但未直接 kill 进程验证。
5. **单显示器、125% DPI**：多显示器、混合 DPI 未测试。

### 硬门槛映射（修正后）

| 门槛 | 状态 | 说明 |
|---|---|---|
| H1 | N/A | E1 不涉及 |
| H2 | CONDITIONAL | IPC 中断恢复 ✅；1000 次/20 次杀 Explorer 属 E2 |
| H3 | CONDITIONAL | 30fps 无黑帧/白帧 ✅；非 120/240fps |
| H4 | CONDITIONAL | ShowWindow + DWM 时序 ✅；Hook 阻塞属 E2 |
| H5 | N/A | E3/E4 范围 |
| H6 | N/A | E5 范围 |
| H7 | CONDITIONAL | 单次资源释放 ✅；10k 次 soak 属 E5 |
| H8 | CONDITIONAL | 标准 Win32 ✅；其他窗口类型 NOT TESTED |
| H9 | N/A | 非 E1 范围 |

---

## 五、E1 最终结论

**E1 修正通过。**

- 所有 P1 级问题（I-01/I-02/I-03）已修正，统计值直接来源于原始数据。
- 可安全修正的 P2/P3 文档问题（I-05/I-09/I-12）已处理。
- 原始实验数据完整未修改。
- 独立复审报告保留未覆盖。
- 未解决项已明确记录，需在 E2/E3/E5 中验证。

**E1 可以进入 E2。**
