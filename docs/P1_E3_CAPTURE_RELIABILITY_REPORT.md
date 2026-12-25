# P1-E3：窗口截图延迟与可靠性验证报告（E3.1 复验修订版）

> 修订说明：本报告替代首次 E3 报告（提交 `58b5864`）。首次 E3 存在测试窗口线程模型与 D3D11 初始化缺陷，其结果已作废，但原始数据保留未改动。本报告区分：**首次 E3 结果 → 首次 E3 测试缺陷 → 修复后复验结果 → 仍未验证项目**。

## 一、执行摘要

| 项目 | 首次 E3（`58b5864`，已作废） | E3.1 复验（最终） |
| :--- | :--- | :--- |
| **总体结论** | CONDITIONAL PASS（基于无效数据） | **CONDITIONAL PASS** |
| PrintWindow 有效率 | 83/83 "成功"（实为最小化窗口，内容未验证） | **70/83**；可捕获状态 60/60（100%），最小化 0/10，已关闭 0/3 |
| WGC 有效率 | 0/83（D3D11 参数错误） | **70/83**；可捕获状态 60/60（100%），最小化 0/10，已关闭 0/3 |
| Cloaked 状态 | 未实际验证（窗口被误最小化） | **BLOCKED** — 该 Windows Build 上 DWM cloak 未生效 |
| Electron / WinUI | BLOCKED（无测试程序） | **BLOCKED**（无测试程序） |
| 测试窗口尺寸 | 199×34（最小化矩形） | 800×600（正常窗口矩形） |

**最终结论：CONDITIONAL PASS**

- PrintWindow 在可捕获状态（visible_foreground / occluded / background / rapid）下 60/60 成功（100%），12/12 条带内容完整，延迟 p50=13.07ms、p99=24.11ms，满足 P0 延迟门槛，可作为 Genie 动画主截图方案。
- WGC 管线已修复并验证通过（D3D11 SDK 版本 7）：可捕获状态 60/60 成功，真实帧读回 786×593，12/12 条带完整；最小化窗口 500ms 内无帧。
- **最小化窗口两种方案均无法捕获内容**（PrintWindow 返回无效/空白图，WGC 无帧）→ 动画必须在最小化前完成快照。
- **DWM Cloaked 状态在本机 Build 26300 上无法产生**（`DwmSetWindowAttribute(DWMWA_CLOAK=1)` 返回 S_OK 但 `DWMWA_CLOAKED=0`、屏幕像素探针仍可见窗口、独立 WinForms 测试同样复现）→ cloaked 状态 BLOCKED。
- Electron/WinUI 测试 BLOCKED。

---

## 二、首次 E3 结果（历史，已作废）

首次 E3（提交 `58b5864`，原始数据保留于 [capture_results.csv](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e3-capture/out/capture_results.csv) 与 [e3-controller.log](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e3-capture/out/e3-controller.log)，未修改）：

| 方法 | 计划 | 执行 | "成功" | 延迟（旧口径） |
| :--- | :--- | :--- | :--- | :--- |
| PrintWindow | 83 | 83 | 83（旧判据：PrintWindow 返回 TRUE） | min 3.44 / p50 7.51 / p95 10.69 / p99 11.22 / max 11.22 ms |
| WGC | 83 | 83 | 0（`D3D11CreateDevice: E_INVALIDARG 0x80070057`） | 失败路径 35.9–74.1 ms |

全部 83 次 PrintWindow 捕获尺寸均为 **199×34**，与创建时的 800×600 不符。首次报告将其解释为"测试窗口布局问题"，该解释是**错误的**（见下节 D-01/D-04）。

---

## 三、首次 E3 测试缺陷（根因与修复）

### D-01（P1）测试窗口线程模型错误 + wnd_proc 通配符 bug → 窗口全程处于最小化

- **代码位置**：旧 `experiments/e3-capture/src/test_window.rs`（`create_test_window` / `wnd_proc`）、`controller.rs`。
- **缺陷 1**：`CreateWindowExW` 在调用线程（控制器线程）执行，消息循环却运行在另一个 `thread::spawn` 线程中。`GetMessageW` 只能获取调用线程自身的窗口消息，因此窗口消息从未被正确泵送；mpsc channel 命令也无法唤醒阻塞的 `GetMessageW`。
- **缺陷 2**：旧 `wnd_proc` 中 `WM_APP_MINIMIZE` / `WM_APP_RESTORE` 并未定义为常量（编译时出现 "unused variable: WM_APP_MINIMIZE" 与 "unreachable pattern" 警告），Rust 将其解析为**通配符绑定模式**。因此窗口收到的**每一条消息**（WM_CREATE/WM_SHOWWINDOW/WM_PAINT…）都会落入第一个分支执行 `ShowWindow(hwnd, SW_MINIMIZE)`；`WM_CLOSE`、`WM_DESTROY` 分支成为不可达代码。
- **后果**：测试窗口从创建起就一直是最小化状态。首次 E3 中所有状态（visible_foreground / occluded / background / cloaked / rapid）实际捕获的都是**最小化窗口**，从未测试过可见窗口。旧 `is_incomplete` 判据仅等于 `!PrintWindow返回值`，所以把 199×34 的非内容图像判为"成功"。
- **证据**：复验运行中 `[STATE] minimized/before` 记录的最小化窗口矩形正是 `199x34+-32000+-32000`；旧 CSV 中全部行 width/height 均为 199/34。旧编译警告（"unreachable pattern" at `test_window.rs:166/169/172/175`）已在上次会话中观察到。
- **修复**：单线程窗口模型 —— HWND 创建、`ShowWindow`、`UpdateWindow`、`GetMessageW` 循环、`DestroyWindow` 全部在同一专用 UI 线程；控制器通过 `PostMessageW(WM_APP_MINIMIZE/WM_APP_RESTORE/WM_APP_CLOSE)` 发命令；窗口创建经 channel 同步；常量显式定义为 `pub const WM_APP_MINIMIZE: u32 = WM_APP + 1` 等（见 [test_window.rs](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e3-capture/src/test_window.rs)）。

### D-02（P1）WGC D3D11CreateDevice 的 SDKVersion 传错 → E_INVALIDARG

- **代码位置**：旧 `experiments/e3-capture/src/capture.rs` `do_wgc_capture`。
- **缺陷**：`D3D11CreateDevice` 第 7 个参数 `SDKVersion` 传入了 `0` 或 `1`（甚至 `windows` crate 包装器调用时也传了 `0`）。`D3D11_SDK_VERSION` 正确值为 **7**，传 0/1 时 D3D11 必返回 `E_INVALIDARG (0x80070057)`。
- **错误结论**：首次报告将失败归因为"系统级 D3D11 驱动状态异常 / COM 环境限制"，这是**错误的**；D3D11 在该系统完全可用。
- **修复**：使用 `windows::Win32::Graphics::Direct3D11::D3D11CreateDevice`，参数为 `D3D11_DRIVER_TYPE_HARDWARE`、`D3D11_CREATE_DEVICE_BGRA_SUPPORT`、feature levels `[11_0, 10_1, 10_0]`、`SDKVersion = 7`（常量 `D3D11_SDK_VERSION`），并配对使用 `RoInitialize(RO_INIT_MULTITHREADED)` / `RoUninitialize()`（`RPC_E_CHANGED_MODE` 时不调用 RoUninitialize）。验证后 WGC 管线成功建立（见第五节）。

### D-03（P1）PrintWindow 图像质量检测不足

- **代码位置**：旧 `experiments/e3-capture/src/capture.rs`。
- **缺陷**：
  1. 将 `PrintWindow` 返回 TRUE 直接等同于图像完整成功（`success: ok`）；
  2. DIB 像素缓冲区未初始化，未渲染时可能是任意残留数据，无法区分"黑图"与"未写入"；
  3. `is_transparent` 依据 alpha 通道，但 `BI_RGB` 32bpp DIB 的 alpha 字节未定义，不能作为透明度依据；
  4. `is_incomplete` 仅等于 `!PrintWindow返回值`，没有内容检测依据；
  5. 未核对捕获尺寸与实际 `GetWindowRect`。
- **修复**：
  1. DIB 写入前用哨兵字节 `0xA5` 全量填充（`std::ptr::write_bytes`），未渲染即可识别；
  2. 以测试窗口 12 条确定性彩色条带（`band_color(i)`）做内容验证：a) 偏移无关的"全图 12 色存在性"（`band_present_ratio`，12/12 才算完整）；b) 基于 client 偏移的 3×3 采样（`band_sample_match_ratio`）；`is_incomplete = band_present_ratio < 1.0`；
  3. `alpha_meaningful=false`（PrintWindow BI_RGB），`is_transparent=false`，另记录 `alpha_zero_ratio` 仅作信息；WGC（BGRA）`alpha_meaningful=true`；
  4. 记录 `window_rect_w/h` 与 `size_matches_rect`，核对捕获尺寸与 `GetWindowRect`；
  5. 增加 `non_black_ratio`、`distinct_colors`（4-bit 量化桶）作为有效像素与异常图像检测；
  6. `success = api_ok && !is_black && !is_incomplete`。

### D-04（P2）800×600 与 199×34 差异的解释

`199×34+-32000+-32000` 是 Windows 对 800×600 窗口处于**最小化**状态时 `GetWindowRect` 返回的经典最小化矩形。结合 D-01，首次 E3 的测试窗口从创建起即被误最小化，因此全部捕获尺寸为 199×34。修复线程模型与 wnd_proc 后，窗口正常显示为 `800x600+200+200`（`DWMWA_EXTENDED_FRAME_BOUNDS` = `786×593`，client = `784×561`），PrintWindow 捕获 800×600、WGC 捕获 786×593（见第五节）。

### D-05（P1）缺少窗口真实状态确认

- 旧 controller 仅凭 channel 发送成功 / 迭代计数记录，从不调用 `IsIconic` / `IsWindow` / `IsWindowVisible` / DWM cloak 查询确认状态。
- **修复**：新增 [state_checks.csv](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e3-capture/out/e3.1-reverify/state_checks.csv)（每状态执行前后各一行，记录 `IsWindow/IsIconic/IsWindowVisible/Cloaked/rect`）、[operations.csv](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e3-capture/out/e3.1-reverify/operations.csv)（minimize/restore/close 每次命令的 issued/confirmed/elapsed）与屏幕像素探针 `screen_band_probe`。`minimize()` 等到 `IsIconic=true`，`restore()` 等到 `!IsIconic && IsWindowVisible`，`close()` 等到 `!IsWindow`（超时 3000ms，超时则 `confirmed=false`），不再以"PostMessage 成功"等同于成功。

### D-06（P1）DWM Cloaked 状态无法在本系统产生

- 首次 E3 的 "cloaked" 测试实际是误最小化窗口；E3.1 初次复验发现 `DwmGetWindowAttribute(DWMWA_CLOAK=3)` 返回 `E_INVALIDARG (0x80070057)`；改用系统报告的 `DWMWA_CLOAKED(14)` 读回，仍为 0。
- 独立验证（PowerShell + WinForms，与实验程序无关）：对一个红色 WinForms 窗口调用 `DwmSetWindowAttribute(hwnd, DWMWA_CLOAK=3, 1)` 返回 `S_OK`，但 `DWMWA_CLOAKED` 持续为 0，且屏幕像素（`GetPixel`）仍为红色 `0x0000FF`（窗口未被隐藏）；窗口在前台/后台两种情况结果一致。
- 实验程序内也加入独立屏幕像素探针：设置 cloak 后 `screen_band_probe = 20/25` 条带像素仍在屏幕上可见 → 窗口未被 cloak。
- **结论**：该测试机（Windows 11 10.0.26300）上 `DWMWA_CLOAK` 设置被系统接受但未生效（可能为新 Build 行为变化或未满足的隐藏条件，原因未确认）。cloaked 状态标记为 **BLOCKED**；相关 10 次捕获记为 `cloaked_unachieved`，仅代表普通可见窗口，**不得**作为 cloaked 状态结果。

---

## 四、E3.1 复验环境与方法

| 项目 | 值 |
| :--- | :--- |
| 操作系统 | Microsoft Windows 11 专业版 10.0.26300（Build 26300，x64） |
| 硬件 | MECHREVO Jiaolong Series GM5NG0O |
| 实验项目 | `experiments/e3-capture/`（独立 Cargo 项目，debug 构建） |
| 依赖 | `windows-sys` 0.101, `windows` 0.61 |
| 测试窗口 | 自创建 Win32 窗口，800×600 @ (200,200)，client 784×561，12 条水平色带 + 标题文字 |
| 最终输出目录 | [out/e3.1-reverify/](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e3-capture/out/e3.1-reverify) |
| 原始 E3 数据 | `out/capture_results.csv`、`out/e3-controller.log`（保留未动） |
| 中间迭代记录 | [out/e3.1-reverify-history/](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e3-capture/out/e3.1-reverify-history)（run1/run2/run3 的日志与 CSV，BMP 已去重） |
| 独立图像验证脚本 | [verify_bmps.py](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e3-capture/verify_bmps.py) → [bmp_verification.txt](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e3-capture/out/e3.1-reverify/bmp_verification.txt) |

**输出文件**（`out/e3.1-reverify/`）：
- `printwindow_results.csv`（83 行）、`wgc_results.csv`（83 行）— 分别记录原始结果
- `state_checks.csv`（16 行）— 每状态前后真实窗口状态
- `operations.csv`（9 行）— minimize×4 / restore×4 / close×1
- `e3-controller.log` — 运行日志
- `bmp/*.bmp`（11 个）— 代表性截图
- `bmp_verification.txt` — 独立脚本验证结果

**捕获延迟口径**：`capture_ms` 仅统计 API 捕获阶段（几何查询 + DIB 创建 + `PrintWindow` + 像素拷贝；WGC 为 D3D11 设备/WinRT 设备/FramePool/Session 创建 + 首帧等待（≤500ms）+ staging 读回）；像素质量分析耗时记录在 `analysis_ms`（debug 构建下 p50 约 22–32ms，不计入 `capture_ms`）。

---

## 五、E3.1 复验结果

### 5.1 窗口操作测试（独立验证，`operations.csv`）

| 操作 | 次数 | issued=true | confirmed=true | 确认依据 | 耗时范围 (ms) |
| :--- | :--- | :--- | :--- | :--- | :--- |
| minimize | 4（3 次循环 + 进入 minimized 状态） | 4/4 | **4/4** | `IsIconic=true` | 5.13 – 7.63 |
| restore | 4（3 次循环 + 离开 minimized 状态） | 4/4 | **4/4** | `IsIconic=false && IsWindowVisible=true` | 5.37 – 14.01 |
| close | 1 | 1/1 | **1/1** | `IsWindow=false` | 34.27 |

全部命令均为 `PostMessageW(WM_APP_*)` 发送后轮询真实状态确认，非"发送成功即成功"。

### 5.2 状态核验（`state_checks.csv`）

| 状态 | 阶段 | IsWindow | IsIconic | Visible | Cloaked | rect | 说明 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| visible_foreground | before / after | true | false | true | false | 800x600+200+200 | 正常 |
| occluded | before / after | true | false | true | false | 800x600+200+200 | 遮挡窗口 hwnd=0xC80864 置顶同位置 |
| background | before / after | true | false | true | false | 800x600+200+200 | `GetForegroundWindow` 非测试窗口（is_foreground=false） |
| minimized | before / after | true | **true** | true | false | 199x34+-32000+-32000 | 确认为最小化 |
| restored | after_restore | true | false | true | false | 800x600+200+200 | 恢复成功 |
| cloaked_unachieved | before / after | true | false | true | **false** | 800x600+200+200 | `DWMWA_CLOAKED=0`，屏幕探针 20/25 可见 → 未生效 |
| rapid | before / after | true | false | true | false | 800x600+200+200（前后一致） | 30 次后无状态残留 |
| closed | before / after capture | **false** | false | false | false | - | 确认窗口已销毁 |

### 5.3 PrintWindow 结果（`printwindow_results.csv`，83 次）

| 状态 | 计划 | 执行 | api_ok | success | is_incomplete | capture_ms min | p50 | p95 | p99 | max | mean |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| visible_foreground | 10 | 10 | 10 | **10** | 0 | 11.13 | 16.62 | 23.02 | 23.02 | 23.02 | 15.68 |
| occluded | 10 | 10 | 10 | **10** | 0 | 12.54 | 16.11 | 22.22 | 22.22 | 22.22 | 16.46 |
| background | 10 | 10 | 10 | **10** | 0 | 10.19 | 12.32 | 19.37 | 19.37 | 19.37 | 14.11 |
| minimized | 10 | 10 | 10 | **0** | **10** | 5.33 | 10.02 | 33.53 | 33.53 | 33.53 | 13.86 |
| cloaked_unachieved | 10 | 10 | 10 | 10（状态未达成） | 0 | 11.23 | 12.45 | 16.62 | 16.62 | 16.62 | 13.13 |
| rapid | 30 | 30 | 30 | **30** | 0 | 9.77 | 12.71 | 18.46 | 24.11 | 24.11 | 13.35 |
| closed | 3 | 3 | 0 | **0** | 3 | 0.00 | 0.00 | 0.01 | 0.01 | 0.01 | 0.00 |
| **合计** | **83** | **83** | **80** | **70** | **13** | 0.00 | 12.84 | 20.50 | 33.53 | 33.53 | 13.65 |

**成功样本（success=true，n=70）**：min 9.77 / p50 **13.07** / p95 **20.50** / p99 **24.11** / max 24.11 / mean 14.20 ms。

关键观察：
- 可捕获状态（visible_foreground / occluded / background / rapid）：60/60 成功，12/12 条带，100%。
- **minimized**：`PrintWindow` 仍返回 TRUE（api_ok=10/10），但图像是 199×34 的最小化矩形，`band_present_ratio=0.00`、`band_sample_match_ratio=0.00`、`is_incomplete=true`、`success=false` → PrintWindow **不能**捕获最小化窗口内容。旧版会误报成功，现已正确检出。
- **closed**：`GetWindowRect` 失败，快速返回失败，无崩溃（0.01ms）。
- 所有非最小化、非关闭捕获：`size_matches_rect=true`（800×600 == GetWindowRect）、`non_black_ratio≈0.968`（其余 3.2% 为标题栏黑色区域）、`distinct_colors=17–23`。

### 5.4 WGC 结果（`wgc_results.csv`，83 次）

| 状态 | 计划 | 执行 | api_ok | success | is_incomplete | capture_ms min | p50 | p95 | p99 | max | mean |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| visible_foreground | 10 | 10 | 10 | **10** | 0 | 465.64 | 591.56 | 743.16 | 743.16 | 743.16 | 601.07 |
| occluded | 10 | 10 | 10 | **10** | 0 | 539.72 | 673.97 | 924.42 | 924.42 | 924.42 | 707.58 |
| background | 10 | 10 | 10 | **10** | 0 | 453.77 | 547.11 | 687.86 | 687.86 | 687.86 | 554.05 |
| minimized | 10 | 10 | **0** | **0** | 10 | 850.40 | 973.03 | 1201.92 | 1201.92 | 1201.92 | 995.42 |
| cloaked_unachieved | 10 | 10 | 10 | 10（状态未达成） | 0 | 350.59 | 388.25 | 590.10 | 590.10 | 590.10 | 437.12 |
| rapid | 30 | 30 | 30 | **30** | 0 | 338.68 | 464.40 | 669.41 | 784.12 | 784.12 | 479.17 |
| closed | 3 | 3 | 0 | **0** | 3 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 |
| **合计** | **83** | **83** | **70** | **70** | **13** | 0.00 | 539.72 | 999.67 | 1201.92 | 1201.92 | 570.21 |

**成功样本（success=true，n=70）**：min 338.68 / p50 **502.86** / p95 **743.16** / p99 **924.42** / max 924.42 / mean 533.90 ms。

关键观察：
- WGC 管线**已成功工作**：D3D11 设备创建成功，`GraphicsCaptureItem`、`Direct3D11CaptureFramePool::CreateFreeThreaded`、`GraphicsCaptureSession`、真实帧获取、`IDirect3DDxgiInterfaceAccess → ID3D11Texture2D → staging texture → Map` 像素读回全部成功。
- 捕获尺寸 **786×593** = `DWMWA_EXTENDED_FRAME_BOUNDS`（207,200,993,793），即 DWM 可见窗口框（不含 GetWindowRect 包含的约 7px 不可见缩放边框）；`size_matches_rect=false` 属于尺寸口径差异，内容完整（12/12 条带）。
- **minimized**：`TryGetNextFrame` 500ms 内无有效帧（10/10 失败，`api_ok=false`，错误 "no frame available within 500ms"；总耗时 ~973ms 含设备创建）。WGC **不能**捕获最小化窗口。
- **closed**：`GetWindowRect` 失败，0/3，无崩溃。
- **延迟口径**：`capture_ms` 是**每次调用完整新建管线**（D3D11 设备 + WinRT 设备 + FramePool + Session + 首帧等待 + 读回）的总时间，不是持久会话的逐帧延迟；本次实验**未测**持久会话下的首帧/后续帧延迟。
- 透明度：`alpha_meaningful=true`（BGRA），`alpha_zero_ratio=0.000`、`is_transparent=false`，无透明区域。
- 系统捕获边框/光标：调用了 `SetIsCursorCaptureEnabled(false)`、`SetIsBorderRequired(false)`（best-effort，失败忽略）；帧内未观察到边框（条带计数与 PrintWindow 完全一致）。

### 5.5 独立 BMP 图像验证（`verify_bmps.py` → `bmp_verification.txt`）

独立脚本不依赖实验程序的质量判断，直接解析 11 个 BMP：

| BMP | 尺寸 | 黑图比例 | 非黑比例 | 条带存在 | 颜色桶 | 条带质心 y（band0→11） |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| printwindow_visible_foreground | 800×600 | 0.0322 | 0.9678 | **12/12** | 23 | 54,100,147,194,240,287,334,381,428,474,521,568 |
| printwindow_occluded | 800×600 | 0.0322 | 0.9678 | **12/12** | 23 | 同上 |
| printwindow_background | 800×600 | 0.0322 | 0.9678 | **12/12** | 23 | 同上 |
| printwindow_rapid | 800×600 | 0.0322 | 0.9678 | **12/12** | 23 | 同上 |
| printwindow_cloaked_unachieved | 800×600 | 0.0322 | 0.9678 | **12/12** | 23 | 同上 |
| printwindow_minimized | 199×34 | 0.0882 | 0.9118 | **0/12** | 8 | 无 |
| wgc_visible_foreground | 786×593 | 0.0003 | 0.9997 | **12/12** | 23 | 54,100,147,194,240,287,334,381,428,474,521,568 |
| wgc_occluded | 786×593 | 0.0003 | 0.9997 | **12/12** | 23 | 同上 |
| wgc_background | 786×593 | 0.0003 | 0.9997 | **12/12** | 23 | 同上 |
| wgc_rapid | 786×593 | 0.0003 | 0.9997 | **12/12** | 23 | 同上 |
| wgc_cloaked_unachieved | 786×593 | 0.0003 | 0.9997 | **12/12** | 23 | 同上 |

- 条带像素计数在 PrintWindow 与 WGC 间完全一致（如 band1–3 各 36848 像素），仅整体水平偏移 7px（`cx≈400` vs `cx≈392`），对应两种方案捕获范围差（800 vs 786）。
- 配对像素差异（阈值：通道最大差 >10）：
  - PrintWindow visible vs occluded / background：371 px（0.077%），差异全部位于 `y∈[10,22]` 标题栏文字/按钮区（活动/非活动标题栏样式），客户区完全一致；
  - PrintWindow visible vs rapid：0 px；
  - PrintWindow visible vs cloaked_unachieved：0 px；
  - PrintWindow visible vs minimized：尺寸不同（800×600 vs 199×34），内容完全不同；
  - WGC 各状态间差异与 PrintWindow 同模式（visible vs occluded/background 371 px，visible vs rapid = 0）。
- 全部 PrintWindow（BI_RGB）图像的 `alpha_zero_ratio=0.000`（alpha 字节均为 0 或无效值），证实 alpha 不能作为 BI_RGB 透明度依据；WGC 帧 alpha 全为 0xFF（`alpha_zero_ratio=0.000`），无透明。

---

## 六、P0 门槛核验

| P0 条款 | 要求 | 复验结果 | 判定 |
| :--- | :--- | :--- | :--- |
| 4.1 快照获取（最小化，标准 Win32 窗口，PrintWindow） | 典型 ≤15ms；上限 ≤50ms；>100ms 或失败 → 回退原生 | 成功样本 n=70：p50 **13.07ms** ✅；p95 20.50ms / p99 24.11ms ≤50ms ✅；max 24.11 <100ms ✅（800×600，debug 构建） | **达标** |
| 4.1 恢复快照（daemon，cloaked 窗口） | ≤30ms 目标；≤80ms 可接受；>150ms 回退 | cloaked 状态在本机不可达（BLOCKED），**未验证** | **未验证** |
| H5 快照成功率 | 标准应用 ≥95% | PrintWindow 可捕获状态 60/60 = **100%**；minimized 0/10；closed 0/3；cloaked BLOCKED；Electron/WinUI BLOCKED | 可捕获状态**达标**；最小化/关闭本身不可捕获（预期） |
| H5 任务栏定位 / UIA | ≥95% / 不阻塞 >20ms | 不在 E3 范围 | N/A |

---

## 七、仍未验证 / BLOCKED 项目

1. **DWM Cloaked 窗口截图（BLOCKED）**：本机 Build 26300 上 `DwmSetWindowAttribute(DWMWA_CLOAK=1)` 返回 S_OK 但未生效（`DWMWA_CLOAKED=0`、屏幕像素仍可见，独立 WinForms 复现）。PrintWindow 与 WGC 在真正 cloaked 窗口下的行为**均未验证**。
2. **Electron / WinUI 窗口（BLOCKED）**：环境无对应测试程序，未验证。
3. **WGC 持久会话性能（未测）**：本次 WGC 每次调用新建完整管线（~500ms）；未测持久 `GraphicsCaptureSession` 下的首帧延迟与逐帧延迟。
4. **WGC 捕获边框/光标的视觉效果**：仅 best-effort 关闭，未逐项验证（帧内容完整、无边框痕迹，但未做像素级边框断言）。
5. **最小化窗口内容捕获**：两种方案均失败（PrintWindow 返回 0/12 条带无效图，WGC 500ms 无帧）。P0 的 5.2 恢复快照策略依赖"恢复时在目标 cloaked/恢复后重新捕获"，其可行性仍受 cloaked 状态 BLOCKED 影响。
6. **挂起/无响应目标窗口、多显示器/混合 DPI、4K、长跑泄漏**：未测。
7. **多窗口/不同 DPI 缩放下 PrintWindow p50 是否仍 ≤15ms**：仅单窗口 800×600 单次运行。

---

## 八、问题与限制

| 编号 | 级别 | 说明 |
| :--- | :--- | :--- |
| R-01 | P2 | DWM cloak 在 Build 26300 无法生效，导致 cloaked 状态 BLOCKED（见 D-06）。 |
| R-02 | P2 | Electron/WinUI 窗口测试 BLOCKED。 |
| R-03 | P2 | WGC 仅测了"每次新建管线"模式，~500ms/次；持久会话延迟未测，不能据此判断 WGC 是否满足逐帧/首帧延迟预算。 |
| R-04 | P3 | 实验为 debug 构建；PrintWindow p50 13.07ms 对 15ms 门槛余量较小，release 构建与真实引擎（可能更大窗口/更多逻辑）需复测。 |
| R-05 | P3 | 本次最终数据由清理未使用字段前一个等价构建产生（清理仅删除未读字段/变量，无行为差异）。 |

---

## 九、原始数据与复现

- 复验源文件：[capture.rs](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e3-capture/src/capture.rs)、[test_window.rs](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e3-capture/src/test_window.rs)、[controller.rs](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e3-capture/src/controller.rs)、[verify_bmps.py](file:///G:/Github-Warehouse/Lumen%20Dock/experiments/e3-capture/verify_bmps.py)
- 复验命令：`cd experiments/e3-capture && cargo run`（输出至 `out/e3.1-reverify/`）；`python verify_bmps.py`
- 首次 E3 数据（未改动）：`out/capture_results.csv`（167 行）、`out/e3-controller.log`
- 中间迭代：`out/e3.1-reverify-history/run1`（cloak 读回属性错误）、`run2`（cloak 读回=0，未标记未达成）、`run3`（未拆分 analysis 耗时）
- 所有统计均由原始 CSV 计算，未删除失败样本。

---

## 十、结论

**CONDITIONAL PASS**

1. 窗口最小化、恢复、关闭操作**真实执行并逐次状态确认**（minimize 4/4、restore 4/4、close 1/1）。
2. PrintWindow 在正常可见/遮挡/后台/快速连续状态下获得**完整且正确的图像**（12/12 条带，尺寸与 GetWindowRect 一致，独立 BMP 验证通过）；在最小化状态**不能**获得内容（正确检出为 incomplete）。
3. WGC 已成功创建 D3D11 Device（SDKVersion=7 修复后）。
4. WGC 能真正获得可用帧（12/12 条带，786×593 = extended frame bounds）。
5. 最小化状态下两种方案均失败；Cloaked 状态因 DWM cloak 未生效而 BLOCKED。
6. PrintWindow 作为主方案有充分证据支持（可捕获状态 100% 成功、内容完整、延迟满足 P0 目标）；但 cloaked 恢复快照与 Electron/WinUI 场景仍未验证。
