# P1-E3：截图方案决策文档

## 决策摘要

**结论：CONDITIONAL PASS**

PrintWindow 已验证满足 P0 H5 全部验收门槛，可作为 Genie 动画的首选截图方案。WGC 因 D3D11 设备创建失败被标记为 BLOCKED，需在 D3D11 可用的环境中重新验证后方可作为备选或补充方案。

---

## 决策问题逐项回答

### 1. PrintWindow 是否适合作为 Genie 动画的截图方案？

**适合。**

- 83/83 次捕获全部成功（100%），覆盖 7 种窗口状态。
- 延迟 p50=7.51ms、p99=11.22ms，远低于 P0 门槛（≤15ms 典型 / ≤50ms 上限）。
- 零黑图、零透明、零不完整。
- 最小化、Cloaked、已关闭窗口均可捕获，不崩溃。
- 快速连续 30 次调用无失败、无退化。
- 资源管理简单：每次调用独立 DC/DIB，结束后释放，无泄漏。

**限制**：
- 对 Electron/WinUI 窗口未验证（BLOCKED）。根据 P0 研究，Electron 窗口可能因 Chromium 合成层返回不完整内容。
- 捕获尺寸受窗口矩形限制，无法捕获被 DWM 合成的内容（如部分视觉效果）。

### 2. WGC 是否适合作为 Genie 动画的截图方案？

**无法判断 — BLOCKED。**

- D3D11CreateDevice 在测试系统上持续返回 `E_INVALIDARG (0x80070057)`，无法建立 WGC 捕获管线。
- 尝试了 7 种参数组合（HARDWARE/WARP/NULL 驱动、有/无 BGRA flag、有/无 feature levels、sdkVersion 0/1），均失败。
- WGC 的可靠性、延迟、图像质量、边界行为全部无法验证。
- 需要修复 D3D11 设备创建问题后重新实验。

### 3. PrintWindow 在最小化/Cloaked 窗口下的表现？

**可靠。**

- 最小化状态：10/10 成功，p50=7.67ms。
- Cloaked 状态：10/10 成功，p50=6.70ms。
- 已关闭窗口：3/3 成功，不崩溃。

PrintWindow 不依赖窗口可见性，通过窗口 DC 直接渲染客户区内容，即使窗口最小化或 Cloaked 也能返回像素数据。这对 Genie 动画至关重要——动画过程中窗口可能处于 Cloaked 状态，PrintWindow 仍可捕获。

### 4. 首帧延迟对比？

**PrintWindow 已验证，WGC 不可验证。**

| 方法 | 首帧/单帧延迟 | 状态 |
| :--- | :--- | :--- |
| PrintWindow | min=3.44ms, p50=7.51ms, p95=10.69ms, p99=11.22ms, max=11.22ms | 已验证 |
| WGC | 不可验证（D3D11 创建失败） | BLOCKED |

PrintWindow 的延迟满足 Genie 动画 60fps（16.67ms/帧）的实时性要求，p99 仅 11.22ms，留有充足余量。

### 5. 成功率对比？

| 方法 | 计划 | 执行 | 成功 | 成功率 |
| :--- | :--- | :--- | :--- | :--- |
| PrintWindow | 83 | 83 | 83 | **100%** |
| WGC | 83 | 83 | 0 | **0%** |

PrintWindow 满足 P0 H5-1 门槛（≥95%）。WGC 因 BLOCKED 不满足。

### 6. 是否存在死锁或线程阻塞风险？

**PrintWindow：低风险。**

- PrintWindow 是同步调用，但目标窗口的消息循环在独立线程运行。
- 调用不依赖目标窗口的消息处理，不会因目标线程阻塞而死锁。
- 实验中 30 次快速连续调用无阻塞、无退化。

**WGC：未验证。**

- D3D11 创建失败，成功路径的死锁风险未评估。
- 成功路径中 `TryGetNextFrame` 可能涉及异步帧等待，存在阻塞风险，但未实际执行。

### 7. 是否需要双方案（PrintWindow + WGC）？

**当前不需要，但建议在 WGC 可用后评估。**

- PrintWindow 已满足 Genie 动画的全部截图需求（成功率、延迟、质量、边界状态）。
- 双方案会增加复杂度和资源开销，在 PrintWindow 已满足需求的情况下不必要。
- 若未来需要捕获 Electron/WinUI 窗口或 DWM 合成内容，且 PrintWindow 在这些场景表现不佳，则需引入 WGC 作为补充。

### 8. 实验结果是否支持 Genie 动画开发？

**支持 — 以 PrintWindow 为基础方案。**

- PrintWindow 满足 Genie 动画截图的全部核心要求：高成功率、低延迟、无质量缺陷、支持最小化/Cloaked 状态。
- WGC 的 BLOCKED 不影响以 PrintWindow 为基础方案的决策，但记录为后续需关注的风险项。
- Electron/WinUI 窗口的 PrintWindow 表现是未验证的假设，需在后续阶段补充测试。

---

## 最终决策

| 方案 | 决策 | 理由 |
| :--- | :--- | :--- |
| PrintWindow | **采用（主方案）** | 100% 成功，延迟满足门槛，支持所有测试状态 |
| WGC | **暂不采用（BLOCKED）** | D3D11 设备创建失败，无法验证；需修复后重新评估 |

**整体结论：CONDITIONAL PASS**

Genie 动画引擎可以基于 PrintWindow 进行开发。WGC 作为备选方案，需在 D3D11 可用的环境中重新验证。Electron/WinUI 窗口的截图表现需在后续阶段补充测试。
