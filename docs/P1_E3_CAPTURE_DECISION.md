# P1-E3：截图方案决策文档（E3.1 复验修订版）

> 本文件依据 E3.1 复验结果修订（首次 E3 报告基于无效数据，已作废；详见 [P1_E3_CAPTURE_RELIABILITY_REPORT.md](file:///G:/Github-Warehouse/Lumen%20Dock/docs/P1_E3_CAPTURE_RELIABILITY_REPORT.md)）。

## 决策摘要

**最终结论：CONDITIONAL PASS**

| 方案 | 决策 | 依据 |
| :--- | :--- | :--- |
| **PrintWindow（PW_RENDERFULLCONTENT）** | **采用（主方案）** | 可捕获状态 60/60 成功（100%），12/12 条带完整，p50 13.07ms / p99 24.11ms 满足 P0 延迟门槛；遮挡/后台/快速连续均稳定 |
| **Windows Graphics Capture (WGC)** | **保留为备选 / 后续评估** | D3D11 SDK 版本修正后管线工作正常，可捕获状态 70/70 成功（12/12 条带，786×593）；但每次新建管线 ~500ms，持久会话延迟未测；最小化无帧 |
| 最小化窗口截图 | **不可行（两种方案均失败）** | 必须**先快照、后最小化**；最小化后不能捕获内容 |
| DWM Cloaked 窗口截图 | **BLOCKED（未验证）** | 本机 Build 26300 上 DWMWA_CLOAK 设置不生效（S_OK 但 DWMWA_CLOAKED=0、屏幕仍可见） |
| Electron / WinUI 窗口 | **BLOCKED（未验证）** | 无测试程序 |

---

## 对首次 E3 决策问题的复核回答（基于 E3.1 复验数据）

### 1. PrintWindow 是否适合作为 Genie 动画的截图方案？

**适合 — 在可捕获窗口状态下。**

- visible_foreground / occluded / background / rapid 共 60/60 成功（100%）；独立 BMP 验证 12/12 彩色条带完整、尺寸与 GetWindowRect 一致（800×600）。
- 成功样本延迟：min 9.77 / p50 **13.07** / p95 20.50 / p99 **24.11** / max 24.11 ms（debug 构建，800×600 窗口；不含像素质量分析耗时）。
- 对 P0 4.1 门槛（典型 ≤15ms、上限 ≤50ms、>100ms 回退）：p50 13.07ms ≤15ms，p99 24.11ms ≤50ms，**达标**；但 p50 余量仅 ~2ms，正式引擎需在 release 构建与真实窗口尺寸下复测。
- 遮挡/后台窗口不依赖屏幕可见性，直接渲染窗口自身内容（与前景窗口客户区像素一致，仅标题栏活动/非活动样式差异 371 像素）。
- **最小化窗口不能捕获**（返回 199×34 最小化矩形，0/12 条带，已正确判为 incomplete）。因此动画必须先快照、再最小化。
- 限制：Electron/WinUI 窗口未验证（BLOCKED）；Cloaked 状态未验证（BLOCKED）。

### 2. WGC 是否适合作为 Genie 动画的截图方案？

**管线可用，但当前数据不足决定其作为主方案。**

- 修复 D3D11 SDKVersion=7 后，WGC 成功创建 D3D11 Device，完成 `GraphicsCaptureItem → FramePool::CreateFreeThreaded → CaptureSession → TryGetNextFrame → ID3D11Texture2D staging → Map` 全流程。
- 可捕获状态 70/70 成功（100%），帧 786×593（= DWMWA_EXTENDED_FRAME_BOUNDS，可见窗口框），12/12 条带完整，无透明（alpha 全 0xFF）。
- **性能数据不具可比性**：每次调用新建完整管线，耗时 p50 502.86ms、p99 924.42ms；持久会话下的首帧/逐帧延迟**未测**，不能据此判断能否满足逐帧预算。
- **最小化窗口 500ms 内无帧**（10/10 失败）。
- 若未来需要捕获 Electron/WinUI 或 DWM 合成内容，需先在持久会话模式下补测延迟与稳定性。

### 3. PrintWindow 在最小化 / Cloaked 窗口下的表现？

- **最小化**：**不能捕获有效内容**。`PrintWindow` 仍返回 TRUE，但得到 199×34 的最小化矩形图像（`band_present_ratio=0.00`，独立脚本验证 0/12 条带）→ 判定 `incomplete`、`success=false`。旧版会误报为成功。
- **Cloaked**：**BLOCKED，无法验证**。本机 Build 26300 上 `DwmSetWindowAttribute(DWMWA_CLOAK=1)` 返回 S_OK 但窗口未被 cloak（`DWMWA_CLOAKED=0`，屏幕像素探针 20/25 条带可见；独立 WinForms 测试同样复现）。E3.1 中标记为 `cloaked_unachieved` 的 10 次捕获是普通可见窗口，不代表 cloaked 行为。

### 4. 首帧延迟对比？

| 方法 | 本次实测口径 | 值 | 可比性说明 |
| :--- | :--- | :--- | :--- |
| PrintWindow | 单次捕获（几何+DIB+PrintWindow+拷贝） | min 9.77 / p50 **13.07** / p95 20.50 / p99 **24.11** / max 24.11 ms（success n=70） | 与 P0 快照门槛可比 |
| WGC | 每次新建完整管线 + 首帧等待（≤500ms）+ 读回 | min 338.68 / p50 **502.86** / p95 743.16 / p99 **924.42** / max 924.42 ms（success n=70） | **不是**持久会话首帧延迟；未与 P0 门槛直接比较 |
| WGC 持久会话逐帧 | 未测 | — | 未验证 |

> 首次 E3 报告的 7.51ms 是在 199×34 最小化窗口上的无效测量，已作废。

### 5. 成功率对比？

| 方法 | 计划 | 执行 | success | 可捕获状态（visible/occluded/background/rapid） | minimized | closed |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| PrintWindow | 83 | 83 | **70**（84.3%） | **60/60 (100%)** | 0/10 | 0/3 |
| WGC | 83 | 83 | **70**（84.3%） | **60/60 (100%)** | 0/10 | 0/3 |

- 另有 10 次 `cloaked_unachieved`（状态未达成）两者均 10/10 捕获到普通可见窗口内容，不计入 cloaked 状态结论。
- 可捕获状态满足 H5 ≥95% 门槛；minimized/closed 本身不可捕获（预期失败，`closed` 返回快速错误无崩溃）。

### 6. 是否存在死锁或线程阻塞风险？

- **PrintWindow**：同步调用，目标窗口消息循环在独立线程（E3.1 已修正为单线程窗口模型）；30 次快速连续调用全部成功无退化；无死锁、无挂起。**未测**目标窗口线程挂起时的 PrintWindow 行为（P0 要求引擎侧仍需超时/回退设计）。
- **WGC**：管线每次调用正常创建/释放（frame/session/pool 均 Close）；`TryGetNextFrame` 有 500ms 上限；无挂起。未测目标窗口无响应时的行为。

### 7. 是否需要双方案（PrintWindow + WGC）？

**当前以 PrintWindow 单方案为主即可；WGC 作为后续备选评估。**

- PrintWindow 在可捕获状态 100% 成功、内容完整、延迟达标。
- WGC 本次验证了管线可用，但无持久会话延迟数据、无 cloaked 数据、且需要 D3D11 设备；暂不必要在首版启用。
- 若后续需支持 Electron/WinUI 或判定 PrintWindow 在这些窗口不完整，再评估引入 WGC（并先补测持久会话性能）。

### 8. 实验结果是否支持 Genie 动画开发？

**支持 — 以 PrintWindow + "先快照后最小化" 为基线。**

- 正常窗口（可见/遮挡/后台）快照可靠、内容完整、延迟在 P0 门槛内（p50 13.07ms、p99 24.11ms）。
- 最小化窗口不可捕获 → 动画流程必须在最小化前完成快照（与 P0 5.2 默认策略一致；但其"恢复时在 cloaked 窗口重新捕获"的分支**因 cloaked 未验证而无法确认**）。
- Cloaked 状态与 Electron/WinUI 仍是未验证风险，需在后续阶段补测。

---

## 最终验收问题逐项回答（E3.1 要求）

| # | 问题 | 回答 | 证据 |
| :--- | :--- | :--- | :--- |
| 1 | 窗口最小化、恢复、关闭是否真正执行？ | **是** | `operations.csv`：minimize 4/4（`IsIconic=true`，5.13–7.63ms）、restore 4/4（`IsIconic=false && IsWindowVisible=true`，5.37–14.01ms）、close 1/1（`IsWindow=false`，34.27ms）；`state_checks.csv` 前后核验 |
| 2 | PrintWindow 是否获得完整且正确的图像？ | **是（可捕获状态）** | `printwindow_results.csv` 60/60 success，12/12 条带；`bmp_verification.txt` 800×600、12/12 条带、非黑 96.8%、条带质心一致；最小化状态 0/10（人生成 199×34 无效图，正确检出） |
| 3 | WGC 是否能够成功创建 D3D11 Device？ | **是** | `D3D11CreateDevice(..., D3D11_SDK_VERSION=7, BGRA_SUPPORT, [11_0,10_1,10_0])` 成功（旧代码传 0/1 导致 E_INVALIDARG）；70 次成功管线均经过设备创建 |
| 4 | WGC 是否真正获得可用帧？ | **是（可捕获状态）** | 70/70 `api_ok=true`，帧 786×593、12/12 条带、`bmp_verification.txt` 独立验证；最小化 0/10（500ms 无帧） |
| 5 | 两种方案在最小化和 Cloaked 状态下的实际表现？ | **最小化：均无法捕获内容**（PW 返回无效图 0/12 条带；WGC 无帧）。**Cloaked：BLOCKED**（本机 cloak 未生效，无法验证） | 见 5.3/5.4/5.5 节 |
| 6 | 是否有足够证据支持 PrintWindow 作为主方案？ | **是**（附带条件：cloaked、Electron/WinUI 未验证；p50 余量小） | 可捕获状态 100% 成功、内容独立验证、延迟满足 P0 4.1 门槛 |

---

## 最终决策

**CONDITIONAL PASS**

- **PrintWindow 作为主截图方案**：在正常可见/遮挡/后台/快速连续状态经过独立验证，证据充分；延迟满足 P0 4.1 快照门槛（p50 13.07ms ≤15ms，p99 24.11ms ≤50ms）。
- **WGC**：管线修复后功能验证通过，作为备选保留；持久会话性能未测，暂不作为主方案。
- **未解决/未验证项**：Cloaked 窗口行为（BLOCKED，本机 DWM cloak 不生效）、Electron/WinUI 窗口（BLOCKED，无测试程序）、WGC 持久会话逐帧/首帧延迟、最小化窗口内容（两种方案均失败，需"先快照后最小化"）。
