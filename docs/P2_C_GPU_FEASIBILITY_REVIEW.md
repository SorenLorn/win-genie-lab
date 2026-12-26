# P2-C：GPU 渲染技术可行性复审

> 阶段：P2-C 技术可行性复审（**只读分析，未修改任何产品源码**）　|　日期：2026-12-25　|　提交状态：**未提交、未推送，等待人工审核**
>
> 基线：`main`，HEAD `7b3fda9`。P2-A（`crates/hook/src/lib.rs`、`docs/P2_A_MINIMIZE_LATENCY_REPORT.md`）、P2-B（`crates/daemon/src/uia.rs`、`crates/daemon/src/daemon.rs`、`docs/P2_B_TASKBAR_TARGETING_REPORT.md`）与 `docs/P2_C_GPU_RENDER_DIAGNOSIS.md` 均保持原样。本阶段**只新增本报告**；未修改源码、未运行 P2-A/P2-B E2E、未提交、未推送。

---

## 一、复审范围与对前序诊断的修正点

本报告基于现有 `docs/P2_C_GPU_RENDER_DIAGNOSIS.md`，进一步核对**真实窗口创建/呈现代码**与平台约束，回答：DirectComposition 能否与当前分层幽灵窗口共存、四条可行路径的具体差异、性能收益是否有可靠依据、最终技术决策。

复审发现前序诊断需要修正/细化的三点（不改写前序报告，以本报告为准）：

1. **方案 B 不能假定“仅替换 daemon 呈现调用、窗口创建不动”**：当前幽灵窗口使用 `WS_EX_LAYERED` + `UpdateLayeredWindow`。DirectComposition（DComp）的 HWND target/visual 与分层窗口的 layered surface 属于两套内容提交机制，不是文档支持的标准组合；DComp 路径需要**修改幽灵窗口的创建参数**（去掉 `WS_EX_LAYERED`，增加 `WS_EX_NOREDIRECTIONBITMAP`，保留其余扩展样式），并改为 composition swapchain 呈现。该修改只发生在 `render.rs` 内部，不影响 Hook、协议或目标窗口。
2. **前序诊断的 C1 缺少 DComp 兼容性 spike 与 `render_ms` 统计口径核查**：现有 `render_ms` 把首帧 `ShowWindow + DwmFlush + SetEvent` 与退化帧（耗时≈0）混入同一样本序列，p95 在 17–22 帧样本中实际取的是“最高 1–2 个样本”，首帧 `DwmFlush` 就可能主导 `render_p95/render_max`。因此现有数据**不足以证明**瓶颈在 CPU 光栅，更不足以证明 GPU 化收益。C1 必须先拆分测量。
3. **D2D 不是必需层**：当前渲染只用三角形网格 + 最近邻采样，没有任何 D2D 图元；直接 D3D11 顶点/像素着色器更贴近现有像素语义。前序报告把 B 写为“D3D11 + Direct2D + DirectComposition”，本报告将 D2D 降为可选（仅在后续确需 D2D 图元/文本/圆角遮罩时再引入）。

---

## 二、现有窗口与呈现架构的事实核查（代码证据）

### 2.1 幽灵窗口（ghost）的创建与样式

`crates/daemon/src/render.rs` L306–322：

```rust
CreateWindowExW(
    WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
    "STATIC",                      // 系统类，hInstance = null
    null title,
    WS_POPUP,
    canvas.left, canvas.top, cw, ch,
    hWndParent = null,             // 无 owner / 无父窗口
    hMenu = null, hInstance = null, lpParam = null,
)
```

| 属性 | 现状 | 作用 |
| :--- | :--- | :--- |
| 窗口类型 | 独立顶层 `WS_POPUP`，**无 owner**（`hWndParent = NULL`） | 与目标窗口无 z-order owner 耦合；不属于任何进程窗口树 |
| 层级 | `WS_EX_TOPMOST` | 保证盖在非 topmost 的目标窗口之上 |
| 点击穿透 | `WS_EX_TRANSPARENT` | 动画期间不拦截鼠标（不依赖是否 layered，对普通窗口同样生效） |
| 不抢焦点/不进任务栏 | `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` | 不激活目标、不出现在任务栏/Alt-Tab；Hook 资格检查显式拒绝 `WS_EX_TOOLWINDOW`（`crates/hook/src/lib.rs` L205–208），因此幽灵窗口不会被 Hook 再次拦截 |
| 内容提交 | `WS_EX_LAYERED` + 每帧 `UpdateLayeredWindow(..., ULW_ALPHA)`（L399–411） | 每帧整画布提交；`BLENDFUNCTION{AC_SRC_OVER, SourceConstantAlpha=255, AC_SRC_ALPHA}`，即逐像素 alpha |
| 创建/销毁时机 | 每次动画 `CreateWindowExW` 新建；动画收尾 `DestroyWindow`（L471） | 生命周期完全在 `render_genie` 内；worker 线程创建、使用、销毁，无跨线程共享 |
| 初始可见性 | 创建时不带 `WS_VISIBLE`；首帧 `UpdateLayeredWindow` 成功后才 `ShowWindow(SW_SHOWNOACTIVATE)`（L413–415） | 避免未渲染先显示 |
| 无重定向位图样式 | **未使用** `WS_EX_NOREDIRECTIONBITMAP` | 当前依赖 layered 表面 |
| 消息循环 | 幽灵窗口运行在 daemon worker 线程，该线程不跑消息循环（daemon 主线程跑消息循环，窗口为 `LumenDockDaemonWnd`，`daemon.rs` L552–565） | 现状 ULW/ShowWindow/DestroyWindow 无需消息泵；DComp/swapchain 同样不依赖窗口消息，但需在 C1 spike 确认 |

**仓库内不存在 `SetLayeredWindowAttributes` 调用**（`crates/` 全局检索无命中）；`WS_EX_LAYERED` 与 `UpdateLayeredWindow` 仅在 `render.rs` 使用。

### 2.2 透明度与每像素 Alpha 语义

- 协议注释：`SnapshotHeader` 像素为 **32-bit top-down BGRA、premultiplied alpha**（`crates/protocol/src/lib.rs` L35–46，`format = 0 = BGRA8 premultiplied`）。
- 捕获阶段对 alpha 的修补（Hook `capture_into` L396–489；daemon `capture.rs` L86–134）：保留源预乘 alpha；若透明像素（alpha=0）超过 50% 则强制 alpha=0xFF；未强制时 alpha=0 的像素 RGB 被清零；越界/未覆盖区域保持全 0（透明）。
- 光栅阶段（`render.rs` L232、L253）：`dst` 先整画布清零，三角形内逐像素把源 4 字节原样拷入 `dst`，**不做混合**——源像素的预乘 alpha 直接进入输出 DIB；未覆盖像素保持 (0,0,0,0)。
- 提交阶段：`UpdateLayeredWindow` 用 `AC_SRC_OVER + AC_SRC_ALPHA` 把该预乘 BGRA 位图叠加到桌面。
- 因此当前“输出格式”天然是**预乘 BGRA8**；DComp 的 composition swapchain 同样使用 `DXGI_FORMAT_B8G8R8A8_UNORM` + `DXGI_ALPHA_MODE_PREMULTIPLIED`，像素语义可直接对齐（清屏 (0,0,0,0)，源纹理原样采样，未覆盖区域透明），不需要格式转换或额外混合。

### 2.3 DWM cloak / transitions / 窗口生命周期

- **被 cloak 的是目标窗口，不是幽灵窗口**：
  - Hook 在 restore 拦截时对目标 hwnd 设置 `DWMWA_CLOAK=1`（`crates/hook/src/lib.rs` L777–782）；minimize 仅对目标 hwnd 设置 `DWMWA_TRANSITIONS_FORCEDISABLED=1`（L746）。
  - 幽灵窗口从未被设置 `DWMWA_CLOAK` 或 `DWMWA_TRANSITIONS_FORCEDISABLED`；daemon 的 `win::set_cloak` 在渲染路径中未被调用（仅在 rollback/恢复 transitions 使用目标 hwnd，`daemon.rs` L328–341）。
- **restore 无闪依赖幽灵窗口持续覆盖**：`render_genie` 收尾顺序（`render.rs` L455–481）：
  1. 若 `is_restore && we_cloaked`：`SetEvent(uncloak_event)` → 等 `uncloaked_event`（≤150ms）；
  2. Hook 的 cleanup 线程收到 uncloak 后由**窗口所属进程**清除目标窗口 `DWMWA_CLOAK=0`（`hook/src/lib.rs` L548–562），再 `SetEvent(uncloaked_event)`；
  3. daemon 收到 ack（或 150ms 超时）后 `DestroyWindow(ghost)`；
  4. 恢复目标窗口 transitions；
  5. 释放 GDI 资源；
  6. 最后 `SetEvent(done_event)`（L494–496），Hook cleanup 线程收尾（若 daemon 死亡则兜底清 cloak/transitions，L577–590）。
- **结论**：cloak/uncloak 协议完全作用在目标窗口与 Hook 之间；幽灵窗口只需在 uncloak ack 之前**持续可见、置顶、覆盖目标窗口**，其内容由 ULW 还是 DComp 提供并不影响 cloak 流程。但 DComp 路径必须保持同样的“先覆盖→ack→再移除呈现/销毁窗口→再 done”时序。
- **首帧事件**：`ShowWindow(SW_SHOWNOACTIVATE)` + `DwmFlush()` + `SetEvent(first_frame_event)` 发生在首帧提交成功后（L413–421）。P2-A 后 Hook 已不再等待 `first_frame_event`（`hook/src/lib.rs` L61–62 注释），但 daemon 仍按协议创建并置位该事件（`daemon.rs` L430、L445）；新呈现路径必须保持该事件语义（首帧已提交/合成后置位），避免破坏协议与现有测试。
- **Hook/daemon 其余生命周期**：共享段、`mapped_event`、`done_event`、uncloak 握手均在 `daemon.rs`/`hook/src/lib.rs` 中，与呈现方式无关；幽灵窗口只在 `render.rs` 内被引用，无其它模块持有其 HWND。

### 2.4 依赖与功能开关现状

`crates/daemon/Cargo.toml` L33–42：`windows = "0.101"` 当前仅启用 `Win32_Foundation`、`Win32_Graphics_Direct2D`、`Win32_Graphics_Direct2D_Common`、`Win32_Graphics_Dxgi_Common`、`Win32_System_Com`、`Win32_UI_Accessibility`、`Win32_System_Variant`、`Win32_System_Ole`；`windows-sys 0.101` 不含 D3D/DXGI/DComp 模块。

- 现有 feature 中 **没有** `Win32_Graphics_Direct3D11`、`Win32_Graphics_Dxgi`、`Win32_Graphics_DirectComposition`、`Win32_Graphics_Direct3D`（顶点/着色器类型可能还需 `Win32_Graphics_Direct3D_Common`/D3DCompiler 或预编译着色器字节码）。
- 因此任何 D3D11/DComp 路径都需**仅在 `crates/daemon/Cargo.toml` 增加 feature**（非协议、非 Hook 变更），并在实现阶段核实 `windows 0.101` 对应模块与 API 可用性；着色器可在构建时用 `fxc` 生成字节码内嵌，避免运行时 D3DCompiler 依赖（推荐，但需确认构建环境）。

### 2.5 DirectComposition 与现有窗口架构的兼容性结论

逐项回答用户关注点：

1. **HWND 创建参数、扩展样式、层级**：见 §2.1。幽灵窗口是 daemon 自建、无 owner、topmost、toolwindow、click-through、no-activate 的独立 popup；与目标窗口、daemon 消息窗口均无父子/owner 关系。
2. **是否使用 `WS_EX_LAYERED` / `UpdateLayeredWindow` / `SetLayeredWindowAttributes`**：是，仅使用 `WS_EX_LAYERED` + `UpdateLayeredWindow(ULW_ALPHA)`；**未使用** `SetLayeredWindowAttributes`。
3. **是否依赖 DWM cloak/uncloak、透明度、每像素 Alpha、置顶、owner**：
   - cloak/uncloak 只作用于目标窗口，幽灵不参与；但幽灵必须持续置顶覆盖直到 uncloak ack；
   - 透明度/每像素 Alpha 依赖 `ULW_ALPHA + AC_SRC_ALPHA` 提交预乘 BGRA；
   - 置顶依赖 `WS_EX_TOPMOST`；无 owner 关系（刻意保持独立，避免 owner 最小化/层级联动）。
4. **DComp HWND target、Visual、SwapChain 与现有样式能否共存**：
   - DComp 的 HWND target（`IDCompositionDesktopDevice::CreateTargetForHwnd`）把 visual 树合成到窗口；per-pixel alpha 顶层窗口的文档化做法是：**非分层窗口 + `WS_EX_NOREDIRECTIONBITMAP` + composition swapchain（`CreateSwapChainForComposition`，`DXGI_ALPHA_MODE_PREMULTIPLIED`）+ DComp visual**。
   - `WS_EX_LAYERED`/`UpdateLayeredWindow` 的 layered surface 与 DComp visual 是两套互斥的内容来源；微软示例与文档不将二者叠加使用。本仓库没有在 `WS_EX_LAYERED` 窗口上叠加 DComp visual 的先例；该组合在本机 Win11 24H2 上究竟是 `CreateTargetForHwnd` 返回失败、还是视觉内容不显示/被 layered 表面覆盖，**未实测**，C1 必须用最小 spike 确认。
   - 工程结论：**不应假设二者可以共存**。DComp 路径按文档化方式实施：去掉 `WS_EX_LAYERED`，增加 `WS_EX_NOREDIRECTIONBITMAP`，保留 `WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE` 与 `WS_POPUP`、无 owner、类名可保持 `"STATIC"`（`WS_EX_NOREDIRECTIONBITMAP` 下不会走 GDI 背景绘制）。
5. **是否必须移除 `WS_EX_LAYERED` 或改变窗口创建方式**：
   - 对 DComp 路径（B / C-2）：**是**，必须修改幽灵窗口创建参数并替换 `UpdateLayeredWindow` 为 swapchain + DComp visual；这是 `render.rs` 内部的局部改动，窗口的 rect、顶层/置顶/点击穿透/不激活/工具窗口语义保持不变。
   - 对“保留 ULW 呈现”的路径（A / C-1 / D）：**否**，窗口创建与样式保持现状。
6. **是否影响 Hook、daemon、窗口生命周期及系统合成行为**：
   - Hook：不受影响。Hook 只拦截目标窗口，且资格检查排除 `WS_EX_TOOLWINDOW`；幽灵窗口仍保持 `WS_EX_TOOLWINDOW`，仍不会被拦截。
   - 协议/共享段/事件：不受影响（B/A/C-1/D 均不触碰 `SnapshotHeader`、共享段、事件名与握手顺序）。
   - daemon：仅 `render.rs` 的 setup/present/teardown 与 `daemon.rs` 的 `RenderOptions` 透传（如需选择呈现路径）可能变化；事件打开/关闭、rollback、worker 串行模型不变。
   - 系统合成：幽灵窗口从“GDI layered 表面 → DWM”变为“GPU swapchain → DComp visual → DWM”；DWM 仍是最终合成者；目标窗口 cloak/uncloak 不变。需保证 uncloak ack 前 visual/swapchain 仍呈现首帧/末帧覆盖目标；销毁顺序需改为“先确保覆盖结束 → 移除 visual/释放 swapchain/设备 → DestroyWindow（或先 DestroyWindow 再释放，顺序需与 DComp 生命周期匹配）→ 恢复 transitions → done”，并保持 150ms ack 超时行为。

**当前 layered ghost 与 DComp ghost 对照：**

| 项目 | 当前（ULW） | DComp 路径（B） |
| :--- | :--- | :--- |
| 窗口样式 | `WS_EX_LAYERED | TOOLWINDOW | TOPMOST | TRANSPARENT | NOACTIVATE`，`WS_POPUP`，无 owner | 去掉 `WS_EX_LAYERED`，加 `WS_EX_NOREDIRECTIONBITMAP`，其余不变 |
| 内容表面 | GDI DIB（CPU 写入） | DXGI composition swapchain（GPU 渲染） |
| 提交 | 每帧 `UpdateLayeredWindow(ULW_ALPHA)` | 每帧 `Present`（+ 必要时 DComp `Commit`）；visual 建立/变更时 `Commit` |
| 每像素 Alpha | `AC_SRC_ALPHA` + 预乘 BGRA | `DXGI_ALPHA_MODE_PREMULTIPLIED` + 预乘 BGRA8 |
| 首帧 | `ShowWindow(SW_SHOWNOACTIVATE)` + `DwmFlush` + `SetEvent(first_frame)` | 先 `Present`/`Commit` 首帧，再 `ShowWindow(SW_SHOWNOACTIVATE)` + `DwmFlush` + `SetEvent(first_frame)`（避免空窗闪烁） |
| 收尾 | uncloak ack → `DestroyWindow` → transitions → GDI 释放 → `done` | uncloak ack → 停止呈现/移除 visual → 释放 swapchain/设备 → `DestroyWindow` → transitions → `done` |
| 对 Hook/协议 | — | 无变化 |

> **需在 C1 spike 实测确认的平台细节**（本报告不臆造结果）：① `WS_EX_NOREDIRECTIONBITMAP` + `WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` 的 popup 在本机 Win11 24H2 上的实际置顶、点击穿透、无激活、无闪烁表现；② `CreateTargetForHwnd` 对 `WS_EX_LAYERED` 窗口的实际行为（仅作背景确认，不作为方案依赖）；③ 无消息泵的 worker 线程上 DComp/swapchain 的创建与销毁；④ 混合显卡（RTX 3060 Laptop + 核显）下适配器选择与跨适配器合成开销。

---

## 三、四条可行实现路径对比

定义：

- **A：D3D11 GPU 光栅化 + 现有 ULW 呈现** —— GPU 渲染到离屏纹理 → staging 纹理 `Map` 读回 CPU → 拷入 DIB → `UpdateLayeredWindow`。
- **B：D3D11 + DirectComposition（Visual + composition swapchain）** —— GPU 直接渲染到 swapchain 后台缓冲，DComp visual 呈现；幽灵窗口去 `WS_EX_LAYERED`、加 `WS_EX_NOREDIRECTIONBITMAP`。
- **C：D3D11 + Direct2D**：
  - **C-1**：D2D `DCRenderTarget` 绑定 DIB 的 DC（P0 的 R1 形态），继续 `UpdateLayeredWindow`；
  - **C-2**：D2D `ID2D1DeviceContext` 渲染到 swapchain 后台缓冲 + DComp（即 B 的呈现路径 + D2D 绘制层）。
- **D：继续优化 CPU 光栅器 + `UpdateLayeredWindow`** —— 不改呈现架构。

### 3.1 对比表

| 维度 | A：D3D11 + ULW（读回） | B：D3D11 + DComp | C-1：D2D DCRenderTarget + ULW | C-2：D2D + DComp | D：CPU 光栅 + ULW 优化 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| 保留现有 HWND（幽灵窗口） | 是（同一 HWND 与样式） | **否，需改创建参数**（去 `WS_EX_LAYERED`，加 `WS_EX_NOREDIRECTIONBITMAP`；rect/层级/无 owner/类名不变） | 是 | 同 B（需改创建参数） | 是 |
| 保留 `WS_EX_LAYERED` | 是 | **否** | 是 | **否** | 是 |
| 继续使用现有 cloak/uncloak 流程 | 是（幽灵本就不参与 cloak；覆盖时序不变） | 是（目标窗口 cloak/uncloak 不变；需保持 ack 前持续覆盖与收尾顺序） | 是 | 是（同 B 时序要求） | 是 |
| 是否改变窗口创建/销毁逻辑 | 否（仅增加设备创建/释放） | **是**（幽灵创建样式、首帧显示时机、visual/swapchain 销毁顺序） | 否 | **是**（同 B） | 否 |
| 是否修改协议/IPC/SnapshotHeader/事件 | 否 | 否 | 否 | 否 | 否 |
| 是否存在 GPU 读回 CPU 再提交 | **是（每帧整画布读回 + 拷 DIB + ULW 提交，三重整帧流量）** | 否（仅每动画一次 CPU 快照→GPU 纹理上传） | 取决于 D2D 硬件 DCRenderTarget 实现：目标表面是 DIB，GPU 绘制结果仍需写入 DIB（驱动内部读回/互操作，**未实测**） | 否（GPU 直接写 swapchain） | 无 GPU 读回 |
| 设备丢失 / GPU 不可用回退 | 回退 CPU 路径容易（同一窗口与 DIB 仍在，丢弃设备即可） | 需销毁 DComp ghost 并重建 CPU layered ghost（或动画中降级），需保证 uncloak/done 握手完成 | 回退容易（D2D 失败时用现有 CPU 路径） | 同 B | 无 GPU 依赖 |
| 每帧主要工作 | GPU 光栅 + 读回 + CPU 拷贝 + ULW | 更新少量顶点缓冲 + 1 次 draw（~1152 三角形）+ Present/DComp | D2D 绘制 +（可能）DIB 互操作 + ULW | 更新网格/绘制 + Present/DComp | CPU 逐像素光栅 + ULW |
| 对现有产品行为风险 | 中：读回路径性能很可能倒退；像素/采样需对齐 | 中：新呈现路径与窗口样式、首帧/收尾时序、设备丢失回退、DComp 与顶层样式需实测 | 中低：窗口/ULW 不变，但 D2D 抗锯齿/采样默认语义与当前最近邻不一致；ULW 整画布仍在 | 中：同 B + D2D 绘制语义差异 | 低：逐项可测、可回退 |
| 是否能消除已测的每帧 CPU 光栅与整画布 ULW | 消除 CPU 光栅，但引入读回与 DIB 拷贝，ULW 仍在 | **是**（两者都消除） | 部分（若 D2D 硬件加速有效则光栅移出 CPU，但 DIB 写入与 ULW 仍在） | **是** | 否（只降低常数，不消除架构成本） |
| 结论 | 不推荐（除非 C1 证明光栅占绝对主导且读回代价可接受） | **推荐（若 C1 证明 GPU 化值得）** | 不推荐作为主路径；仅可作为独立对照实验（P0 R1） | 与 B 相同但多一层 D2D，当前渲染器不需要 | 作为 C1 与回退基线；单独无法突破 ULW 与 144Hz 上限 |

### 3.2 各路径补充分析

**A（GPU 光栅 + 读回 + ULW）**
- 每帧新增：GPU 渲染 → `CopyResource` 到 staging → `Map(READ)`（隐式等待 GPU 完成）→ CPU 拷入 DIB → `UpdateLayeredWindow`（再整画布提交）。相比当前，CPU 少做光栅但多出**整画布 GPU→CPU 读回 + 整画布内存拷贝**，且 `Map` 可能引入 GPU 同步等待；在 4.4–5.2MB/帧、15–21 帧/动画的规模下，属于典型“GPU 读回 CPU 再提交”的性能倒退风险路径。
- 唯一适用场景：C1 实测显示 CPU 光栅占据绝对主导（例如 `raster_ms` 占 70%+）且 ULW 提交很便宜，同时 D3D11 光栅+读回总耗时显著低于当前 CPU 光栅——即便如此也应优先选择无读回的 B。该路径在数据出来前不推荐。

**B（D3D11 + DComp）**
- 具体构成：按需创建 `ID3D11Device`/`ID3D11DeviceContext`（硬件）；源快照每动画一次性上传到 `DXGI_FORMAT_B8G8R8A8_UNORM` 纹理（`UpdateSubresource`/staging 或 `Map` 动态纹理）；每帧 CPU 计算 `warp_grid`（625 顶点，复用顶点缓冲，不新分配）→ 更新顶点缓冲（约 5KB）→ 一次 `Draw`（2×tiles² = 1152 个三角形）→ 像素着色器用 nearest 采样（`Load` 或 `Sample` + `D3D11_FILTER_MIN_MAG_MIP_POINT`，地址 clamp）输出预乘 BGRA → `Present`。
- 呈现：`IDXGIFactory2::CreateSwapChainForComposition`（`B8G8R8A8_UNORM`、`DXGI_ALPHA_MODE_PREMULTIPLIED`、`DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL` 或 `FLIP_DISCARD`、`BufferCount = 2`、`DXGI_USAGE_RENDER_TARGET_OUTPUT`）→ `DCompositionCreateDevice(dxgiDevice)` → `CreateTargetForHwnd(ghost, TRUE)` → `CreateVisual` → `visual.SetContent(swapchain)`（或 `CreateCompositionSurfaceForSwapChain`）→ `target.SetRoot` → `Commit`。
- 首帧：渲染第一帧到后台缓冲 → `Present` →（`Commit`）→ `ShowWindow(SW_SHOWNOACTIVATE)` → `DwmFlush` → `SetEvent(first_frame_event)`。
- 节奏：可继续用现有 `HiResTimer` + `Present(0,0)`/`Present(1,0)`，或使用 `DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT` + `SetMaximumFrameLatency(1)` 的 waitable handle 对齐合成；**`Present(1,0)` 会阻塞到下一垂直同步，可能引入新的同步等待**，需在 C2 实测后决定，不能直接套用现有 60Hz 定时休眠。
- 回退：设备创建失败（无硬件适配器/远程会话/驱动错误）→ 在动画开始前直接走现有 CPU layered ghost 路径；动画中途设备丢失（`DEVICE_REMOVED/HUNG`）→ 释放 DComp 资源、销毁 DComp ghost、重建 CPU layered ghost 继续剩余帧（或至少安全结束动画并完成 uncloak/done 握手），不得让目标窗口长期 cloak。
- 风险：窗口样式变化与 DComp 兼容性（C1 spike）；首帧初始化耗时（C1 M2）；DComp/swapchain 与 `DestroyWindow` 的销毁顺序；`WS_EX_TRANSPARENT` 点击穿透与 `WS_EX_NOREDIRECTIONBITMAP` 组合；混合显卡适配器选择；每帧 Present 同步行为；像素一致性（最近邻采样、预乘 alpha、clamp、边缘规则与现有 `raster_tri` 的半像素/包含边界差异）。

**C（D3D11 + D2D）**
- **C-1（D2D `DCRenderTarget` + DIB + ULW）**：保持窗口/样式/ULW 不变，用 D2D 绘制到 DIB 的 DC。硬件加速的 `DCRenderTarget` 最终仍需把结果写入 DIB（GDI 互操作/驱动路径），是否产生隐式 GPU→CPU 拷贝、实际加速效果如何，**未测量**；同时 D2D 网格/几何默认带抗锯齿与不同采样语义，与当前最近邻逐像素结果不一致；ULW 整画布提交依然存在。它可作为 P0 R1 的独立对照实验，但不适合作为 P2-C 终态。
- **C-2（D2D DeviceContext + swapchain + DComp）**：呈现路径与 B 完全相同，只是绘制用 D2D（`ID2D1Mesh`/几何 + `ID2D1DeviceContext`）或 D2D 与 D3D11 混合。当前渲染器没有圆角矩形/文本/矢量图元（`geometry::rounded_rect_polyline` 注释明确“not used for D2D mask here”），引入 D2D 只会增加一层 API、额外语义差异与初始化成本；若未来需要 D2D 图元，可在 B 的 D3D11 设备上再接 D2D DeviceContext，不必现在纳入。

**D（CPU 光栅 + ULW 优化）**
- 可做且低风险：复用 `warp_grid` 缓冲（避免每帧 Vec 分配）；去掉 restore `FrameSource::from_snapshot` 整帧 clone；`capture.rs` 裁剪拷贝改按行；`render_frame` 避免整画布 `dst.fill(0)`（按三角形包围盒/未覆盖区域清除，或利用上一帧）；`raster_tri` 优化（增量边函数、行扫描、定点/整数、SIMD）；把退化帧/首帧计时从 `render_ms` 统计中拆出（测量口径修正）。
- 局限：`UpdateLayeredWindow` 没有局部脏矩形参数，只要保留 ULW 就必须整画布提交；CPU 逐像素光栅的稳态 p50（现有 7–12ms）在 60Hz 下仅勉强够用，要稳定跑 144Hz（每帧 ≤6.9ms）几乎不可能；因此 D 是必要的基线与回退，但无法作为流畅度终态（如果 C1 证明 p95 尖峰来自首帧 `DwmFlush` 而非稳态光栅，D 的收益评估也需相应修正）。

### 3.3 “DirectComposition 与现有分层窗口冲突”的替代方案

如果 C1 spike 或评审结论要求**保留现有分层窗口架构（`WS_EX_LAYERED` + ULW）不变**，则 DComp 路径（B/C-2）不可用，替代顺序为：

1. **D（CPU 光栅 + ULW 优化）**：唯一无读回、无窗口改动的稳健路径；先做完 C1 的测量与低风险优化，拿到真实拆分数据。
2. **C-1（D2D DCRenderTarget + DIB + ULW）**：仅在独立 spike 中实测确认硬件 DCRenderTarget 写入 DIB 的净收益后再考虑；需处理采样/抗锯齿语义差异。
3. **A（D3D11 读回 + DIB + ULW）**：仅在 C1 证明 CPU 光栅占绝对主导、且实测读回总耗时低于当前 CPU 光栅时才考虑；风险是性能倒退。

如果允许修改幽灵窗口的创建参数（仅 `render.rs`，不影响 Hook/协议/目标窗口），则推荐 **B**。

---

## 四、性能收益是否有可靠依据

### 4.1 GPU 化（方案 B）实际能消除的 CPU 工作

- 每帧 `dst.fill(0)` 整画布清零（4.4–5.2MB 写）。
- 每帧 `raster_tri` 逐像素边函数/重心插值/最近邻采样/4 字节拷贝（CPU 标量循环）。
- 每帧 `UpdateLayeredWindow` 整画布 DIB → DWM 表面的 GDI layered 路径提交（含系统内部整帧拷贝）。
- 每动画 15–21 次整画布提交被替换为：**每动画 1 次**源快照上传到 GPU 纹理 + 每帧少量顶点更新（625 点 ≈5KB）+ 1 次 GPU draw（1152 三角形）+ Present。

### 4.2 仍然存在的成本

- **捕获**：restore `capture_ms` 37–56ms（`PrintWindow` + 逐像素拷贝），minimize 在 Hook 内 `PrintWindow`；GPU 渲染不减少这些。
- **共享段与快照交接**：`open_snapshot` 的 `to_vec()`（每次动画 1 次，2.5–4MB）、restore 额外 clone（C1 可去）、事件打开/关闭。
- **动画准备**：`compute_canvas`、窗口创建、目标解析（UIA/缓存）、`setup_ms`（现有 6–19ms）。
- **每帧仍由 CPU 完成**：`warp_grid`（625 顶点，占比预计很小但未测）、退化检查、顶点缓冲写入/映射、指标统计、节奏等待；GPU 驱动提交与 DWM 合成；`Present`/`Commit` 的同步等待。
- **动画收尾**：uncloak 握手（≤150ms 超时）、窗口/资源销毁、transitions 恢复、`done_event`。
- **GPU 首帧初始化**：设备、swapchain、DComp visual、着色器/管线状态、源纹理上传——这部分会进入 `setup_ms`/`first_frame_ms`（或首帧 `render_ms`），短动画（350ms，17–21 帧）下可能抵消部分收益。

### 4.3 GPU 提交可能引入的同步等待

- `Present(syncInterval=1, 0)` 在 flip 模型下会等待垂直同步（节流/阻塞），与现有“高精度定时器休眠 + ULW”节奏模型不同；`Present(0, 0)` 不等待但可能堆积帧/增加延迟，需要配合 `DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT`（`SetMaximumFrameLatency(1)`）或 `DwmFlush` 控制。
- DComp `Commit` 本身异步，但建立 visual/修改属性后的首次合成有延迟；首帧 `DwmFlush` 会阻塞到下一合成（现有路径同样如此，但当前被计入首帧 `render_ms`）。
- 设备创建、着色器/PSO 创建、纹理上传、`Map`/staging 拷贝、设备丢失检测都可能产生一次性或每帧同步等待；现有 ULW 同样是同步调用（内部是否等待 DWM 未测），所以净变化**不能预先断言**。

### 4.4 首帧设备初始化是否抵消短动画收益

- 动画时长固定约 350ms（`duration_ms`），实际请求 17–21 帧（60Hz）。若 GPU 首帧初始化（设备+DComp+管线+纹理上传）比当前 GDI setup 多出数毫秒到数十毫秒（**未测**），会推迟首帧显示与 `first_frame_ms`，并在总时长不变时减少可用于平滑动画的帧；对 minimize，P2-A 后 Hook 不再等待首帧，因此不影响 Hook 线程/原生最小化返回，但影响幽灵动画出现时机；对 restore，首帧更晚意味着目标窗口保持 cloak 更久（直到幽灵覆盖后才 uncloak）。
- 缓解只能在测得冷启动代价后决定：按需创建但动画前预初始化、或保持 CPU 首帧再切 GPU（可能闪烁）、或缩短动画前 setup 的其它部分；这些均需数据支撑，本报告不假设结论。

### 4.5 目前数据不足以证明 GPU 化值得

1. **`render_ms` 口径混杂**：`rf0..rf1` 同时包含 `render_frame`、`UpdateLayeredWindow`，首帧还包含 `ShowWindow + DwmFlush + SetEvent`（`render.rs` L384–429）；退化帧（每动画 1–2 帧）耗时≈0 也被 push 进 `render_times`（L427–430）。因此 `render_p95`（n≈17–22 时取最高 1–2 个样本）很可能由首帧 `DwmFlush` 或偶发尖峰主导，**不能直接解读为“每帧 CPU 光栅耗时 16–25ms”**。
2. **光栅 vs ULW 提交拆分未知**：无法判断应优先 GPU 光栅（B/C-2）、还是呈现路径（DComp）、还是先降低 ULW 成本。
3. **DWM 合成/上屏延迟未知**：无 PresentMon/DWM 时序数据，无法量化当前 ULW 的 present 延迟与 GPU 方案差异。
4. **GPU 冷启动与首帧耗时未知**：无设备创建/管线创建/纹理上传耗时数据；无法判断是否挤压 `setup_ms`/`first_frame_ms`。
5. **R1/R2 实际收益未知**：本机（RTX 3060 Laptop + 混合显卡、144Hz 屏、125% 缩放）上 D3D11/DComp 的 `render_p50/p95`、丢帧、CPU/GPU 占用、GPU 内存峰值与动画后释放基线均未测量。
6. **144Hz 节奏收益未知**：解除 60Hz 封顶后的 CPU 成本、GPU 提交节奏、丢帧与功耗均无数据。
7. **每帧分配/清零/拷贝占比未知**：`warp_grid` 分配、`dst.fill(0)`、restore clone 的占比未测，D 路径优化收益无法定量。
8. **restore `capture_ms` 拆分未知**：`PrintWindow` 与逐像素拷贝各自占比未测。
9. **DComp 与幽灵窗口样式兼容性未实测**：`WS_EX_NOREDIRECTIONBITMAP` 组合、无消息泵 worker 线程、混合显卡适配器行为均需 C1 spike。

> 本报告不提供任何未经测量的性能提升百分比；所有“预计/可能”均只用于说明机制，不作为决策依据。

---

## 五、最终决策

### 5.1 推荐的具体技术路径（不是笼统 DirectX）

**决策门（C1 先测，后决定是否进入 C2）：**

- **C1（必做，不改渲染架构）**：
  1. 修正测量口径：把每帧拆为 `raster_ms`（`render_frame`）、`submit_ms`（`UpdateLayeredWindow`）、`first_frame_dwmflush_ms`；退化帧单独计数、不混入 p50/p95；同时输出真实帧 p50/p95 与首帧耗时。
  2. 最小 DComp 兼容性 spike（独立临时程序，不进产品）：在 Win11 24H2 上验证 `WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE` 的 `WS_POPUP` 窗口 + `CreateSwapChainForComposition`（BGRA8 预乘）+ DComp visual 的显示、置顶、点击穿透、无激活、无闪烁、无消息泵线程创建/销毁与 `DestroyWindow` 顺序；并记录 `WS_EX_LAYERED` 窗口上调用 `CreateTargetForHwnd` 的实际结果（仅确认冲突）。
  3. 低风险 CPU 优化与基线复测：去掉 restore `FrameSource::from_snapshot` 整帧 clone、`capture.rs` 裁剪拷贝按行、复用 `warp_grid` 缓冲；复测 `raster_ms`/`submit_ms`/CPU/丢帧/捕获。
  4. **Go/No-Go 判据**：若 `submit_ms` 占 `render_ms` 主导 → 必须用 DComp（B）替换呈现路径才能解决；若 `raster_ms` 主导且 CPU 优化后仍显著超预算 → B 的 GPU 光栅直接收益；若首帧 `DwmFlush` 主导尖峰而稳态 `raster+submit` 已满足 60Hz → GPU 化收益有限，可只做 D + 节奏/首帧优化并记录证据。无论哪种结论，都先出 C1 报告再进入 C2。

- **若 C1 判定进入 GPU（C2 推荐路径 B-具体化）**：
  - 设备：`ID3D11Device`（硬件 `D3D_DRIVER_TYPE_HARDWARE`，动画期间按需创建，结束后释放；空闲不创建，保持 GPU 0%）。
  - 绘制：CPU 侧继续用 `lumen_geometry::warp_grid` 计算 625 顶点（复用顶点缓冲，不每帧分配）；顶点/索引缓冲每帧上传；一次 `Draw`（2×tiles² 三角形，默认 1152 个三角形）；像素着色器最近邻采样（`D3D11_FILTER_MIN_MAG_MIP_POINT` + clamp，半像素/边界规则对齐现有 `raster_tri` 的 `floor(u)`/`floor(v)` 与 `>= -0.0001` 包含规则）；源快照每动画一次上传为 `DXGI_FORMAT_B8G8R8A8_UNORM` 纹理；输出预乘 BGRA，未覆盖区域透明（清屏 (0,0,0,0)）。
  - 呈现：`CreateSwapChainForComposition`（`B8G8R8A8_UNORM`、`DXGI_ALPHA_MODE_PREMULTIPLIED`、`FLIP_SEQUENTIAL` 或 `FLIP_DISCARD`、2 缓冲）→ `DCompositionCreateDevice` → `CreateTargetForHwnd(ghost, TRUE)` → visual `SetContent(swapchain)` → `target.SetRoot` → `Commit`。
  - 窗口：幽灵窗口改为 `WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`、`WS_POPUP`、无 owner、类名 `"STATIC"`、位置尺寸同 canvas；**不使用 `WS_EX_LAYERED`/`UpdateLayeredWindow`**。
  - 首帧/收尾：首帧 `Present`+`Commit` 后 `ShowWindow(SW_SHOWNOACTIVATE)` + `DwmFlush` + `SetEvent(first_frame_event)`；restore 收尾保持“uncloak ack（≤150ms）→ 停止呈现/移除 visual → 释放 swapchain/设备 → `DestroyWindow` → 恢复 transitions → `done_event`”。
  - 回退：设备/swapchain/DComp 创建失败 → 直接走现有 CPU layered ghost 路径；动画中途 `DEVICE_REMOVED/HUNG` → 销毁 DComp 资源与窗口，重建 CPU layered ghost 续播或安全结束并完成 uncloak/done 握手；保留 CPU 路径作为默认回退。
  - 不引入 D2D（C-2 的 D2D 层留待确有图元需求时再在 D3D11 设备上追加）；不改 `Cargo.toml` 以外的构建配置，仅增加 `windows` crate 的 D3D11/DXGI/DirectComposition features。

- **若 C1 spike 显示 DComp 与目标窗口/环境存在无法接受的问题，或评审要求保持分层窗口不变**：按 §3.3 替代方案执行：主路径改为 **D（CPU 光栅 + ULW 优化 + 测量口径修正）**；A/C-1 仅作对照实验，不默认采用。

### 5.2 是否需要改变当前窗口呈现架构

- **选择 B（GPU 路径）时：需要改变，但仅限幽灵窗口（`render.rs` 私有）**：去掉 `WS_EX_LAYERED`/`UpdateLayeredWindow`，改为 `WS_EX_NOREDIRECTIONBITMAP` + composition swapchain + DComp visual。目标窗口、Hook、daemon 消息窗口、cloak/uncloak 流程、事件握手均不变。
- **选择 D 时：不需要改变**（保留现有窗口与 ULW）。
- **选择 A/C-1 时：不需要改变窗口**，但存在读回/互操作代价，不作为推荐。

### 5.3 Hook、协议、SnapshotHeader 是否可以完全不变

- **可以，且必须保持完全不变**。方案 B、D、A、C-1 的改动都限制在 `crates/daemon/src/render.rs`（B 另需 `crates/daemon/Cargo.toml` 增加 windows features，`daemon.rs` 至多透传呈现模式选项）；`crates/hook/**`、`crates/protocol/**`、`SnapshotHeader` 布局、共享段、事件名（`mapped/first_frame/done/uncloak/uncloaked`）、IPC 与 P2-A/P2-B 冻结逻辑均无需改动。方案 C（跨进程共享纹理）会破坏这一边界，已否决。

### 5.4 C1 / C2 / C3 是否需要调整

**需要调整，仍保持 3 个阶段：**

| 阶段 | 原计划 | 复审后调整 |
| :--- | :--- | :--- |
| **C1：测量与低风险基线优化** | 拆分 `raster_ms`/`submit_ms`；去 restore clone；按行拷贝；复用网格；复测 | **扩展**：① 增加 `first_frame_dwmflush_ms` 并把退化帧与首帧从 p50/p95 口径中分离/单独报告；② 增加最小 DComp 窗口兼容性 spike（§5.1 C1-2，临时程序，不入产品）；③ 增加 GPU 冷启动微测（设备+DComp+swapchain+首帧提交，N=10）；④ 输出 Go/No-Go 判据与明确结论；其余低风险 CPU 优化保留 |
| **C2：GPU 渲染** | D3D11 + Direct2D + DirectComposition，按需设备、CPU 回退、预算验证 | **收敛**：改为 **D3D11 + composition swapchain + DirectComposition visual（不加 D2D）**；幽灵窗口按 §5.1 改样式；保留 CPU layered 回退路径；增加像素一致性回归（最近邻、预乘 alpha、透明边缘、退化网格）、设备丢失回退演练、`setup_ms`/`first_frame_ms` 冷启动预算验证；仅改 `render.rs`、`daemon.rs` 透传与 daemon `Cargo.toml` features |
| **C3：帧率与收尾** | 解除 60Hz 封顶、144Hz 对齐、释放/稳定性收尾 | **调整**：先用 `DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT`（`SetMaximumFrameLatency(1)`）或 `DwmFlush` 验证 Present 节奏模型，再决定是否解除 60Hz 封顶；144Hz 仅在稳态 `render_p95` 远低于 8.3ms 且丢帧为 0 时启用；补充 GPU 设备/纹理/visual 释放后 10s 资源与句柄回归、连续循环无单调增长；最终冻结报告 |

---

## 六、最终明确结论（摘要）

1. **DirectComposition 兼容性**：当前幽灵窗口是 `WS_EX_LAYERED` + `UpdateLayeredWindow` 的独立 topmost popup，不参与 DWM cloak（cloak 只作用于目标窗口），无 owner 关系，依赖逐像素预乘 alpha 与置顶覆盖。DComp 的 HWND target/visual 与 `WS_EX_LAYERED`/ULW 不是受支持的标准组合；DComp 路径**必须修改幽灵窗口创建参数**（去 `WS_EX_LAYERED`，加 `WS_EX_NOREDIRECTIONBITMAP`，保留 `TOOLWINDOW | TOPMOST | TRANSPARENT | NOACTIVATE` 与 `WS_POPUP`），并改用 composition swapchain（`B8G8R8A8_UNORM` + `DXGI_ALPHA_MODE_PREMULTIPLIED`）。该改动仅限 `render.rs`，不影响 Hook、协议、SnapshotHeader、cloak/uncloak 握手与 daemon 生命周期；具体组合行为需 C1 最小 spike 在本机 Win11 24H2 确认。
2. **推荐路径**：先做 C1（测量口径修正 + DComp 兼容性 spike + GPU 冷启动微测 + 低风险 CPU 优化）；若 C1 数据支持 GPU 化，推荐 **B 的具体形态：D3D11 硬件设备 + composition swapchain + DirectComposition visual，CPU 计算 `warp_grid`、GPU 最近邻绘制，按需创建/动画后释放，保留现有 CPU layered ghost 作为回退**；不引入 D2D（非必需），不采用 A（GPU 读回 + ULW，性能倒退风险）与 C（D2D 路径不解决核心问题或引入多余层）。
3. **若不能改窗口呈现架构**：主路径退回 **D（CPU 光栅 + ULW 优化）**；A/C-1 仅在实测证明净收益后作为对照，不作默认。
4. **性能收益依据**：现有 `render_ms` 混杂光栅、ULW 提交、首帧 `DwmFlush` 与退化帧，p95 取最高 1–2 个样本，**不能证明** GPU 化必然带来收益；光栅/提交拆分、DWM 合成延迟、GPU 冷启动、R1/R2 实测、GPU 内存与 144Hz 成本均缺失，必须在 C1/C2 测量后再下结论；本报告不给出任何未经测量的提升百分比。
5. **Hook / 协议 / SnapshotHeader**：可且必须保持完全不变。
6. **阶段数**：仍为 3 个（C1 测量+spike+低风险优化；C2 D3D11+DComp 呈现与回退；C3 节奏/144Hz/释放收尾），但 C1 与 C2 内容按 §5.4 调整。
7. **当前状态**：仅新增本报告；未修改源码，未运行 E2E，未提交/推送；等待人工审核决定是否进入 C1。
