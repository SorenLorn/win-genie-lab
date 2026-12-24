# P0 风险登记册：Rust macOS Genie 窗口动画（Windows）

> 配套文档：[技术预研](P0_TECHNICAL_RESEARCH.md) · [架构建议](P0_ARCHITECTURE_PROPOSAL.md) · [性能预算](P0_PERFORMANCE_BUDGET.md)  
> **状态说明**：本表为 P0 只读审计结论，尚未运行原型；“已验证”指源码/官方文档依据，“待验证”指 P1 必须通过实验确认。严重程度：**Critical**（不可接受/阻断上线）、**High**（显著影响可用性/稳定性/安全）、**Medium**（可控但需设计/测试）、**Low**（轻微/可接受）。

## 1. 风险总览

| ID | 风险 | 严重程度 | 发生条件（简述） | 缓解方向 | 状态 |
|---|---|---|---|---|---|
| R-01 | 无法可靠在最小化前拦截所有窗口 | **Critical** | 不注入/全局 Hook 覆盖不足；高完整性、UWP、自定义标题栏、DirectComposition 路径 | 定向 Hook DLL + 多入口 Hook；高完整性/不支持窗口显式回退原生；降低产品承诺 | 部分验证（mod 源码） / 待 E2 |
| R-02 | 仅 WinEvent 监听时序太晚 | **High** | 使用 `SetWinEventHook` out-of-context 作为前置拦截/恢复防闪 | 仅用于状态跟踪；前置门控放入 Hook DLL 同步完成 | 已验证（官方文档） |
| R-03 | Hook 导致 Explorer 崩溃/卡死/重启循环 | **Critical** | Hook 线程执行 `PrintWindow`/UIA/阻塞等待；重入/死锁；卸载竞态；大量异常 | 最小 Hook；绝不在 Explorer 线程做重活；带超时 IPC；看门狗回滚；30s 重启检测进入安全模式；严格测试 | 待 E2 |
| R-04 | Hook DLL 生命周期/卸载不安全 | **High** | 目标进程存活时 `FreeLibrary`；worker 线程仍在 Hook 代码；`DllMain` 重活/loader lock | 不热卸载，逻辑禁用；目标退出自然释放；`DllMain` 最小化；`panic=abort`；x64/x86 分离 | 已验证风险（mod/Windhawk 实现） / 待 P1 |
| R-05 | Windows 11 版本/任务栏 UIA 差异 | **High** | 22H2/23H2/24H2/25H2 任务栏实现/UIA 树变化；Win10 经典任务栏不同 | 版本/任务栏类型检测；支持矩阵；不依赖私有 XAML；UIA 失败回退光标/中心/跳过 | 待 E4 |
| R-06 | 任务栏图标定位不可靠 | **High** | 同进程多窗口、任务栏合并/分组、固定图标、溢出、多屏、DPI 缩放、垂直任务栏、Explorer 卡顿 | 光标点击快速路径优先；改进 UIA 匹配/缓存版本；多窗口/合并场景明确限制并回退；异步不阻塞 | 源码已验证局限 / 待 E4 |
| R-07 | 多显示器与混合 DPI 坐标/画布错误 | **High** | 副屏负坐标、各屏不同 DPI/刷新率、每屏任务栏、跨屏窗口 | PerMonitorV2；按监视器任务栏枚举；虚拟屏幕并集/裁剪；DPI API；显示变更中止；矩阵测试 | 部分源码/官方验证 / 待 P1 |
| R-08 | 高完整性（管理员）窗口无法覆盖 | **High** | 用户最小化/恢复管理员权限应用、任务管理器等 | 检测进程完整性级别，显式跳过并回退原生；不绕过 UIPI；文档说明 | 已验证（UIPI） |
| R-09 | 全屏/游戏/反作弊/UWP/受保护进程异常 | **High** | 注入反作弊/游戏/受保护内容；独占全屏；UWP/WinUI CoreWindow；DRM 视频 | 排除名单 + 全屏检测 + 保护进程跳过；UWP 分类测试/降级；不注入关键系统进程 | 待 E1/E2 |
| R-10 | 原生动画与自定义动画竞争 | **High** | transitions 未在动作前禁用；动作后才收到 WinEvent；恢复时窗口先显示 | 动作前 `DWMWA_TRANSITIONS_FORCEDISABLED=TRUE`；先首帧再放行最小化 / 先 cloak 再恢复；完成后恢复 | 官方文档已验证；待 E1 |
| R-11 | 恢复时窗口闪烁/黑帧/空隙 | **High** | cloak 失败；幽灵销毁与 uncloak 顺序错；最终帧与真实窗口不一致；应用自身 cloak 被误取消 | 严格时序（先 uncloak 后销毁幽灵）；检查 `DWMWA_CLOAKED`；失败回退原生；屏幕录制验收 | 待 E1 |
| R-12 | `DWMWA_CLOAK` 在部分应用/flip-model/DirectComposition 失效 | **High** | 跨进程/部分 UWP/WinUI/Electron/WebView2；`WS_EX_LAYERED` 被剥离/样式被框架重写 | 读取 HRESULT + `DWMWA_CLOAKED` 校验；失败回退原生；不使用易闪的 layered 作为首选；E1 分类测试 | 官方文档支持 set；待 E1 |
| R-13 | 截图失败/黑图/半透明异常 | **High** | `PrintWindow(PW_RENDERFULLCONTENT)` 对 D3D/WebView2/UWP/Chromium 失效；Mica/acrylic 无法捕获；非主屏透明回退 | PrintWindow + WGC 候选；捕获超时；失败回退原生；静态快照限制文档化；P1 E3 矩阵 | 源码已验证局限 / 待 E3 |
| R-14 | 截图/渲染延迟造成可感卡顿 | **High** | PrintWindow 阻塞、D3D11 设备冷启动、UIA 查询、首帧等待 200ms | 目标 Hook 线程自捕获；异步 UIA；预建资源/降低首帧依赖；G1/G2 对比；超时回退；基准验收 | 待 E3/E5 |
| R-15 | Hook 线程死锁（daemon 调 PrintWindow vs 目标线程被阻塞） | **High** | Hook 阻塞目标 UI 线程时，daemon 调 `PrintWindow` 等目标处理 `WM_PRINT` | 快照在目标线程自捕获或改用 WGC；禁止跨进程 PrintWindow 阻塞；严格超时/看门狗 | 官方文档 PrintWindow 阻塞 + 合理推断 / 待 E3 |
| R-16 | 渲染器性能不达标（CPU/GPU/帧率） | **Medium-High** | R1 每帧整 DIB + UpdateLayeredWindow；1225 个几何对象分配；2×刷新率；大画布 | 复用网格/顶点缓冲；tile 自适应；1× VSync；紧致画布；R2 D3D11+DComp 对比；R1 fallback | 源码已验证部分 / 待 E5 |
| R-17 | 空闲 RAM/GPU 超出 5–15MB 预算 | **High** | 常驻 WebView2；D3D/DComp 设备保活；每最小化窗口全尺寸 DIB 缓存；每进程注入 D2D 工厂（Windhawk 方式） | 无 WebView 常驻；懒加载图形库；默认不缓存全尺寸快照（恢复重捕获/有界压缩）；释放设备；E5 实测 | 设计目标 / 待 E5 |
| R-18 | 快照缓存/状态无限增长导致长跑内存涨 | **High** | 大量最小化 4K 窗口；缓存未按 HWND 销毁清理；UIA 缓存/UIA 对象/COM 未释放 | 有界 LRU + TTL；WM_DESTROY/Explorer 重启清理；soak 测试；监控句柄/GDI/USER 对象 | 源码已验证 mod 风险 / 待 P1 |
| R-19 | AV/EDR 误报、游戏反作弊封禁/拦截注入 | **High** | 未签名 DLL 注入 + 内联 Hook；全进程注入；反作弊扫描 | 定向注入最小化；代码签名；开源/透明；排除游戏；用户显式同意；测试 Defender/常见 EDR；不尝试绕过 | 待 P1 环境验证 |
| R-20 | 自动启动时序/权限失败 | **Medium** | daemon 早于 Explorer 启动；启动项被禁用/策略限制；UAC；任务栏尚未就绪 | 等待 `Shell_TrayWnd`/TaskbarCreated；重试托盘；HKCU Run 用户级；设置界面提示策略限制；不强制提权 | 已分析 / 待 P1 |
| R-21 | 自动隐藏任务栏无法定位图标或强行唤出破坏焦点 | **Medium** | 任务栏 auto-hide 时图标隐藏；`SetForegroundWindow(hTray)` 受前台限制/改变焦点 | v1 跳过自动隐藏动画/目标改为边缘中心；不强行抢焦点；单独实验评估 | 源码已验证 mod hack / 待 P1 |
| R-22 | 应用自身 cloak/uncloak 状态误判 | **Medium** | WPF/WinUI 应用先 cloak 防白屏；恢复时误取消其 cloak 导致提前显示/白屏 | 用 `DWMWA_CLOAKED` 查 `DWM_CLOAKED_APP`；记录接管前状态；只撤销自己加的 cloak | 官方文档 + mod 注释 / 待 E1 |
| R-23 | daemon 崩溃导致窗口留在 cloaked/隐藏状态 | **Critical** | 动画中 daemon 被结束/崩溃；幽灵窗口消失但真实窗口仍 cloak | Hook DLL watchdog 监听 daemon 进程句柄并回滚所有 tracked HWND；超时回退 | 待 P1 注入验证 |
| R-24 | 配置/协议版本不匹配或 IPC 被滥用 | **Medium** | 旧 Hook DLL 与新 daemon；损坏配置；其他本地进程连接管道 | 版本握手 + 能力协商；安装目录权限；管道 ACL + 客户端 PID 校验；长度/边界校验；配置原子写/校验 | 设计阶段 |
| R-25 | 多窗口/并发动画排序与焦点异常 | **Medium** | 同时最小化多个窗口；动画中点击其他窗口/任务栏；焦点变化 | 全局并发上限（1–2）；每 HWND 状态机；焦点变化取消/完成；绝不激活幽灵窗口 | 设计阶段 / 待 E2 |
| R-26 | 系统设置（减少动效/关闭动画/电池）未尊重 | **Medium** | 用户关闭 Windows 动画或开启节能/电池模式；无障碍需求 | 读取 `SPI_GETCLIENTAREAANIMATION`/电源状态；尊重用户选择；设置项；电池模式可禁用或降级 | 设计阶段 |
| R-27 | 远程桌面/RDP/虚拟机/多 GPU/WARP 兼容 | **Medium** | RDP 会话、VirtualBox/VM、混合显卡、驱动重置、设备丢失 | 能力探测 + WARP/R1 fallback；设备丢失重建；排除不兼容环境；测试矩阵 | 待 E5 |
| R-28 | 安全桌面/锁屏/UAC/虚拟桌面边界 | **Medium** | 用户按 Win+L、UAC、切换虚拟桌面；cloaked 窗口在其他虚拟桌面 | 跳过安全桌面；检测虚拟桌面/`IsWindowOnCurrentVirtualDesktop` 类似逻辑；忽略非当前桌面窗口 | 部分官方/源码 / 待 P1 |
| R-29 | 系统更新改变 DWM/任务栏/UIA 行为 | **Medium** | Windows 累积更新改变任务栏 XAML/UIA 树、cloak/transition 行为 | 只依赖公开 API；版本检测 + 回归测试矩阵；失败回退原生；快速更新机制（可选） | 持续风险 |
| R-30 | 许可证/来源污染 | **High（法务）** | 直接复制 GPL 的 TranslucentTB/Windhawk 引擎代码；复制来源不明的 Potassiumuncher 代码 | clean-room 实现；只用 MIT mod 的思想/获许可代码并保留声明；建立第三方声明清单；法务复核 | 已识别（见技术报告第 8 节） |
| R-31 | 产品预期/范围膨胀（启动/关闭/Dock 扩展） | **Medium** | P0 未明确不做项，后续把实验性关闭动画/Dock 纳入 v1 | 明确 v1 只做最小化/恢复；启动/关闭动画与 Dock 后置；每个扩展走同样风险审计 | 架构建议已限定 |
| R-32 | 测试矩阵不足导致“本机可用、他机不可用” | **High** | 只测单一 Win11 build/单屏/100% DPI/单一应用 | 定义 Win11 多 build、多 DPI、多屏、多应用类型、电池/AC、iGPU/dGPU 矩阵；自动化 soak | 待 P1 |

---

## 2. 核心风险详细说明

### R-01 / R-02 / R-10：时序与拦截可靠性（阻断级）

**发生条件**

- 不注入任何 DLL，仅用 `SetWinEventHook(EVENT_SYSTEM_MINIMIZESTART/END, WINEVENT_OUTOFCONTEXT)` 监听；
- Hook 只安装到 Explorer，未覆盖应用自身标题栏/快捷键最小化；
- 高完整性进程、受保护进程、部分 UWP/WinUI 3/DirectComposition 窗口的显示路径不经过被 Hook 的 user32 导出函数；
- 在原生最小化/恢复已经发生后才设置 `DWMWA_TRANSITIONS_FORCEDISABLED`。

**技术依据**

- `SetWinEventHook` 官方文档：`WINEVENT_OUTOFCONTEXT` 异步排队，不能阻止事件；`EVENT_SYSTEM_MINIMIZESTART` 仅语义为“即将”，回调可能晚于实际状态变更。【官方文档已验证】
- `SetWindowsHookEx`/`WH_CBT`：`HCBT_MINMAX` 同步前置且可返回 1 阻止，但需全局 DLL、同位数、受 UIPI 限制；全局 Hook 官方警告性能/冲突风险。【官方文档已验证】
- mod 源码通过 7 个 user32 Hook 覆盖多路径，仍保留大量 `BailOut`/回退；`@include *` 表示必须全进程注入。【源码已验证】
- UIPI 限制中完整性进程向高完整性进程注入/Hook。【官方文档/搜索结果验证】

**缓解方案**

1. 接受“定向注入”方案：Explorer + 前台/目标 GUI 进程；不追求 100% 覆盖。
2. 在 Hook 原始调用之前同步完成 DWM transitions 设置；最小化必须等快照/首帧（或捕获后放行）；恢复先 cloak 再调用原始恢复。
3. 对所有不支持/失败/高完整性/受保护窗口显式降级为系统原生动画；日志记录原因。
4. 产品范围与文档明确列出“不支持列表”，避免误导。

**残余风险/待验证**

- 定向注入在前台切换瞬间/后台最小化场景的覆盖率未验证（E2）。
- `HCBT_MINMAX` 是否能替代/补充 API Hook 需实验（不同框架/UWP 路径）。
- 部分应用（WinUI 3、UWP、Chromium 自定义标题栏）可能始终无法可靠拦截。

---

### R-03 / R-04 / R-23：Hook 稳定性、Explorer 与生命周期（Critical）

**发生条件**

- Hook 在 Explorer UI 线程执行 `PrintWindow`、UIA、长时间等待（如 mod 最多等 200ms 首帧，关闭动画等 3.5–4s）；
- Hook 中抛出 Rust panic/未捕获异常、死锁、重入；
- `DllMain` 中做分配/加载 DLL/创建线程等待；
- 在目标进程仍存活时 `FreeLibrary` 卸载 Hook DLL，而其他线程仍在 Hook 代码栈上或有 worker 线程；
- daemon 在动画中途崩溃，未清理 cloak/transitions；
- Explorer 反复崩溃导致注入/重启循环。

**技术依据**

- `PrintWindow` 官方明确为同步阻塞函数，在 UI 线程调用可能导致应用无响应；目标线程需处理 `WM_PRINT`。
- mod 的 Hook 在调用线程执行 `PrintWindow`/UIA/等待；`Wh_ModBeforeUninit`/`Wh_ModUninit` 依赖 Windhawk 先禁用所有 Hook 再 join worker（`mod.cpp` 1578–1617 行、mod 3293–3334 行）。独立 DLL 若不遵循等价约束，卸载必崩。
- TranslucentTB 在 Explorer 内也只用 `SendMessageTimeout`（100ms）+ 主进程死亡监控恢复，而不是在 Explorer 中做重型计算。

**缓解方案**

1. Hook DLL 最小化：仅同步判断/DWM 设置/共享内存快照/发事件；渲染/UIA/日志/COM 放 daemon。
2. 禁止在 Explorer Hook 中做长阻塞；使用短超时与异步 daemon；任何等待可中断并回退。
3. `DllMain` 只保存 HINSTANCE/禁用线程通知；导出初始化函数在加载后执行；Rust `panic=abort` + 入口防御。
4. **不热卸载**：用户禁用/升级时逻辑禁用 Hook（回调直接 `Original`）；Explorer 重启自然卸载；更新 DLL 通过重启 Explorer/重新登录生效。
5. Hook 看门狗线程等待 daemon 进程句柄；daemon 退出/失联时回滚其跟踪窗口的 cloak/transitions；动画超时同样回滚。
6. Explorer 重启检测 + 30s 内多次重启进入安全模式（不注入、提示）。（参考 TranslucentTB `ResetState` 1467–1480 行）
7. 自动化压力测试：1000+ 次最小化/恢复、20+ 次杀 Explorer、随机杀 daemon、目标应用挂起/关闭，确认无崩溃/残留。

**残余风险**

- 即使最小化，注入的未经签名第三方 DLL 仍可能触发 EDR/AV 或应用自我保护（如 Chromium 沙箱）；无法保证所有第三方应用可注入。
- Explorer 在极低内存/高负载下的行为不可完全控制，必须有安全模式与关闭开关。

---

### R-05 / R-06 / R-21：任务栏定位与版本兼容（High）

**发生条件**

- Windows 11 22H2/23H2/24H2+ 任务栏 XAML/UIA 结构差异；Windows 10 经典任务栏与 Win11 不同；
- 任务栏合并按钮/分组、固定应用、溢出区域、多窗口同进程（多浏览器 Profile）；
- 左对齐/居中、多显示器、每屏 DPI 不同、副屏任务栏、任务栏停靠左/上/右；
- 自动隐藏任务栏（图标不可见）；
- Explorer 繁忙/无响应导致 UIA 调用慢/失败。

**技术依据**

- mod `GetTaskbarButtonX` 依赖 UIA 名称打分，源码注释明确承认同进程多窗口无法区分；fallback 为光标点击 X / 进程缓存；`TaskbarAl` 注册表仅反映对齐；只求图标中心 X 且假设水平任务栏。
- TranslucentTB 用 `TaskbarType`（Classic/Mixed/XAML）区分 Win10 / Win11 22000 / 22621+，说明任务栏结构跨版本差异显著。
- 官方文档 `TaskbarCreated` 在 Win10 主屏 DPI 变化也会广播；DPI 变化可能影响 UIA 坐标。

**缓解方案**

1. **光标点击快速路径**：Hook 捕获事件瞬间 `GetCursorPos`，若在任务栏区域内直接用 X（对任务栏点击最准，无需 UIA）。
2. UIA 查询放独立线程 + 超时 + 缓存（带任务栏布局版本/TTL）；在动画首帧（恒等变换）之后异步更新目标，不阻塞首帧。
3. 扩展匹配：按钮 `AutomationId`/`ClassName`/`BoundingRectangle`/`IsOffscreen`、组内子项、任务栏对齐/停靠边、进程别名；多窗口同组时优先光标/最近活动窗口。
4. 垂直/侧边/自动隐藏任务栏：v1 可检测并回退（跳过动画或目标到任务栏边缘中点），不强行 `SetForegroundWindow`；P1 测试后再决定支持范围。
5. Win11 build 支持矩阵与回归测试；`TaskbarType` 风格的能力探测（不依赖私有 COM，只依赖 UIA + 窗口类名/位置）。
6. 明确已知限制：合并任务栏/多窗口同应用可能只能定位到组按钮或跳过。

**残余风险**

- UIA provider 在部分语言/自定义任务栏/Explorer 扩展下仍可能匹配错误；无法保证 100%。
- Windows 更新可能改变任务栏类名/UIA 树，需要持续维护。

---

### R-07 / R-08 / R-09 / R-27 / R-28：多屏、DPI、权限与环境边界（High）

**发生条件**

- 混合 DPI（100%+150%）、副屏在主屏左/上方（负坐标）、每屏任务栏/不同停靠边、不同刷新率；
- 最小化/恢复管理员权限应用、受保护进程、反作弊游戏、独占全屏、UWP/WinUI 3、锁屏/UAC 安全桌面、虚拟桌面、RDP/虚拟机/多 GPU。

**技术依据**

- 官方 High DPI 文档推荐 PerMonitorV2，Windows 不对 PMv2 应用位图拉伸，会发 `WM_DPICHANGED`；不 DPI 感知会被虚拟化。
- 官方 UIPI 说明低完整性不能向高完整性注入 Hook/发消息。
- mod `MacGenieAnimThread` 用 `Shcore.dll!GetDpiForMonitor`、`GetGenieMonitorUnion`/`ClampGenieCanvas`、`FindTaskbarForMonitor` 处理多屏，但 README 将多显示器支持标为 experimental 且默认关闭，并列出副屏首帧偏移、Mica 副屏透明等已知问题。
- 官方 `DWMWA_CLOAK`/`DWMWA_TRANSITIONS` 未承诺对 UWP/WinUI/DirectComposition 全部有效。

**缓解方案**

1. 清单 `PerMonitorV2`；所有几何用物理像素；`GetDpiForWindow`/`GetDpiForMonitor`；处理 `WM_DPICHANGED`、`WM_DISPLAYCHANGE`。
2. 枚举 `Shell_TrayWnd` + `Shell_SecondaryTrayWnd`；用任务栏窗口实际 rect / `SHAppBarMessage(ABM_GETTASKBARPOS)` 判断停靠边；画布 clamp 到监视器并集 + 虚拟屏幕；负坐标用 `i64`/正确有符号运算。
3. 进程完整性检测（`OpenProcessToken` + `TokenIntegrityLevel`）；高完整性/系统关键/受保护/游戏/不兼容环境跳过注入并回退原生；不尝试绕过 UIPI；不做 Windows 服务/Session 0。
4. 检测虚拟桌面（`IVirtualDesktopManager::IsWindowOnCurrentVirtualDesktop`；注意该 COM 接口为公开文档化？`CLSID_VirtualDesktopManager` 为公开 API）与安全桌面/锁屏；跳过不可见桌面窗口。
5. RDP/VM/多 GPU：能力探测 + R1/WARP 回退；D3D 设备丢失/重置重建；P1 矩阵测试。
6. 产品文档明确支持边界。

**残余风险**

- 管理员窗口：若 Explorer 发起的任务栏恢复/最小化能被 Explorer Hook 拦截（Explorer 调用发生在到目标之前），可能实现部分动画；但应用自身最小化肯定无法 Hook。需实验确认，不能假设覆盖。
- 某些 UWP/WinUI 3/游戏窗口可能无法可靠捕获/ cloak；只能回退。

---

### R-11 / R-12 / R-13 / R-15：恢复闪烁、cloak 与截图（High）

**发生条件**

- `DWMWA_CLOAK` 调用失败/被目标应用/DirectComposition 忽略/应用自身已 cloak；
- 恢复时先销毁幽灵再 uncloak（桌面闪一帧）或先 uncloak 再等下一帧（窗口在幽灵未覆盖时出现）；
- 最小化时真实窗口先消失、幽灵首帧晚到（空隙）；
- 快照捕获失败（黑图/空白/半透明变灰）、耗时超预算、目标线程挂起导致 `PrintWindow` 阻塞；
- daemon 在 Hook 阻塞目标线程时调用 `PrintWindow` 导致死锁。

**技术依据**

- 官方 `PrintWindow`：同步阻塞，目标窗口处理 `WM_PRINT`；UI 线程调用可能无响应。
- 官方 `DWMWA_CLOAK`：cloak 后不可见但仍被 DWM 合成；`DWMWA_CLOAKED` 返回原因（APP/SHELL/INHERITED）。
- mod 源码：恢复时先 `MacGenieSetCloak(FALSE)` 再销毁幽灵；快照用 `PrintWindow(PW_RENDERFULLCONTENT)` 并处理 alpha 与非主屏透明；README 列出 acrylic/Mica 无法保留实时模糊、副屏透明回退、Chromium 关闭抓图问题。
- 官方 WGC：默认黄框；`IsBorderRequired=false` 仅 Win11+；最小化/cloaked 捕获行为未验证。

**缓解方案**

1. 严格时序：恢复在 `cloaked` 状态执行原始恢复；完成时先在幽灵覆盖下 `uncloak`（仅撤销本程序加的 cloak），再销毁幽灵，最后恢复 transitions；最小化先呈现幽灵首帧（设短超时）再放行，或接受/测量 1 帧空隙。
2. 每次 cloak 前读 `DWMWA_CLOAKED`，记录 `app_already_cloaked`；只撤销自己的 cloak。
3. 快照策略：目标 Hook 线程自捕获 + 共享内存（避免 daemon `PrintWindow` 死锁）；恢复在 cloaked 后 daemon 捕获（目标线程空闲）或使用最小化缓存；捕获设超时/降级（WGC）；任何失败回滚原生。
4. 不在每帧调用 `DwmFlush`；首帧同步一次。
5. 用高帧率屏幕录制/高速相机验证无闪帧；统计首帧延迟与空隙帧数。
6. 明确不支持/降级：`PrintWindow` 黑图且 WGC 黄框/延迟不可接受时直接回退原生。

**残余风险**

- 跨进程 cloak 对 WinUI 3/UWP/Electron 的可靠性未知（E1）。
- 视频/动态内容静态快照到实时画面的切换可能可见跳变；P1 记录，P2 可评估 WGC 实时纹理。

---

### R-14 / R-16 / R-17 / R-18：性能、内存与资源管理（High/Medium-High）

**发生条件**

- 常驻 WebView2、D2D/D3D/DComp 设备或每进程 D2D 工厂；
- 为每个最小化窗口保留全尺寸 DIB（4K 约 33MB/窗口）；
- R1 每帧整块 DIB `UpdateLayeredWindow`、每 tile 创建 PathGeometry、2×刷新率定时、高优先级线程；
- 每次动画创建/销毁 D3D 设备导致首帧延迟，或保活导致空闲显存/工作集超标；
- UIA/COM 对象/事件句柄/幽灵窗口忘记释放；长跑泄漏。

**技术依据**

- mod 源码：`g_SnapshotCache` 无上限（仅下次动画/WM_DESTROY 清理）；Modern 每帧每 tile `CreateQuadGeo`；2×刷新率；`_include *` 每进程 `D2D1CreateFactory`。
- 官方 `PrintWindow` 阻塞、D3D11/DComp 设备创建开销/资源管理需要实测；WGC 帧池/会话也需释放。
- 5–15MB 空闲预算与“保留 GPU 设备/全屏缓存/WebView”不兼容（合理推断，需 E5 实测）。

**缓解方案**

1. 空闲不加载 WebView2、不常驻 XAML；托盘/菜单用原生 Win32。
2. 图形 DLL/工厂/设备按需初始化；动画结束释放 swapchain/纹理/D2D 资源/幽灵窗口/DIB；是否短时保活 D3D 设备由 E5 数据决定（默认不保活或仅保活最小对象并计入预算）。
3. 快照缓存默认不保留全尺寸；恢复时重捕获；如必须保留，设总量上限（如 ≤8MB）+ 压缩/降采样，并在达标前不默认开启。
4. 网格优化：预生成/复用几何或顶点缓冲；tile 自适应；R1 减少对象分配；R2 单次 draw call。
5. 帧率：R2 `Present(1,0)`；R1 1×刷新率高精度 timer（实测微调）；禁止每帧 `DwmFlush`；线程优先级用 `ABOVE_NORMAL`/`HIGHEST` 并实测；不要 `TIME_CRITICAL` 忙等。
6. 有界缓存/LRU + TTL；窗口销毁/Explorer 重启清理；soak/压力测试监控私有工作集、句柄、GDI/USER 对象、GPU 内存。

**残余风险**

- 5–15MB 与“恢复首帧极快”存在矛盾；需要数据驱动选择（缓存/重捕获/保活设备）。
- 不同 GPU 驱动/WARP 的 R1/R2 表现差异大，需广泛硬件测试。

---

### R-19 / R-30：安全软件、签名与许可证（High）

**发生条件**

- 未签名/新签名 DLL 注入 Explorer 或第三方应用；内联 Hook 被 AV/EDR/反作弊识别为恶意行为；
- 复制 GPL-3.0 的 TranslucentTB/Windhawk 引擎代码或来源不明的 Potassiumuncher 代码进入闭源/非 GPL 项目；
- 复制 DLL 到 `%TEMP%` 等可写目录引入劫持面。

**技术依据**

- TranslucentTB 与 Windhawk 引擎均为 GPL-3.0；mod 文件头 MIT 但声明 Modern 引擎 “ported verbatim” 自仅含 GIF、无 LICENSE 的 Potassiumuncher 仓库。
- Windows DLL 注入 + inline hook 是 EDR 常见检测项；Explorer 注入尤其敏感。

**缓解方案**

1. **许可证**：不复制 GPL 代码；核心算法 clean-room 实现；如复用 MIT mod 片段，保留版权/许可声明并记录来源；Potassiumuncher 部分在获得书面许可前不复用；形成第三方声明文件。
2. **安全**：安装目录仅用户/管理员可写；绝对路径 + 安全 DLL 搜索；不复制到 `%TEMP%`；代码签名（Authenticode + EV 若可能）；公开卸载与安全模式；最小化注入范围；排除游戏/反作弊/受保护进程；不访问网络。
3. **验证**：在装有 Microsoft Defender 与常见 EDR 的干净环境测试；提交 AV 误报申诉流程；向用户明确说明 Hook 行为与数据边界。

**残余风险**

- 即使签名/最小注入，部分 AV/反作弊仍可能拦截或误报；无法保证所有环境可用，必须提供无注入降级/安全模式。
- 证书成本与 SmartScreen 信誉积累是产品运营成本。

---

### R-20 / R-24 / R-25 / R-26 / R-29 / R-31 / R-32：工程与运维（Medium–High）

- **R-20 自动启动时序**：HKCU Run 启动时 Explorer 可能尚未就绪 → 等待 `Shell_TrayWnd`/`TaskbarCreated` 再注入；托盘图标重试；不阻塞登录；策略禁用启动时提示用户。
- **R-24 配置/IPC**：版本握手；损坏配置回退默认/旧值；管道 ACL 当前用户 + PID 校验；消息长度/边界校验；共享内存头 magic/version/尺寸校验；原子写配置。
- **R-25 并发/焦点**：全局并发上限 1–2；每 HWND 单动画；动画中焦点切换/点击其他窗口时优先完成当前帧并 teardown；幽灵窗口 `WS_EX_NOACTIVATE` + `SW_SHOWNOACTIVATE`；绝不抢焦点。
- **R-26 减少动效/电池**：读取 `SPI_GETCLIENTAREAANIMATION`（系统关闭动画时禁用自定义动画）；读取电源状态/电池模式可配置禁用；提供总开关/排除应用。
- **R-29 系统更新**：只依赖公开 API；对 Win11 各 build 做回归；任务栏 UIA 探测失败自动回退；版本兼容表；必要时禁用特定 build 的 Hook。
- **R-31 范围膨胀**：v1 仅最小化/恢复；关闭/启动动画与 Dock 后置；任何扩展重新走 P0 式风险审计（关闭动画涉及吞 `WM_CLOSE`、保存提示、长阻塞，不建议纳入近期）。
- **R-32 测试矩阵**：至少 Win11 22H2/23H2/24H2（在可获取的机器/VM）、100%/150%/200% DPI、单/双屏、左/居中、AC/电池、iGPU/dGPU、Notepad/Explorer/Edge/VS Code/Calculator/Terminal/WinUI 示例；自动化 soak 与录制验收；记录硬件/OS build/驱动/电源计划。

---

## 3. 尚未解决的问题（P1 前必须澄清或实验）

1. **Explorer 任务栏点击最小化/恢复的真实调用链**（Win11 22H2/23H2/24H2）：是 `ShowWindowAsync`、`SetWindowPlacement`、`PostMessage(WM_SYSCOMMAND)` 还是直接内部调用？目标进程 Hook 能否可靠捕获？决定 Explorer Hook 是否需要抓图/等待。
2. **`DWMWA_CLOAK` 跨进程与 DirectComposition/UWP/WinUI 3 的可靠性**：是否所有主流应用都能在 cloak 下完成恢复且不破坏自身 cloak 状态？失败时的无闪回退是否可能？
3. **`PrintWindow(PW_RENDERFULLCONTENT)` 与 WGC 的真实能力边界**：黑图/半透明/最小化/cloaked/黄框/首帧延迟；是否有必要引入 WGC（及 Win11 版本限制）。
4. **任务栏按钮与窗口的可靠映射**：能否在合并任务栏/多窗口同应用下通过 UIA 更准确区分？若不能，是否接受仅光标点击路径 + 其他路径回退（或要求用户设置“从不合并”）？
5. **定向注入的覆盖率与时机**：前台切换后注入是否来得及？是否需要在窗口创建时预注入（扩大注入面）？后台应用自行最小化时的回退体验是否可接受？
6. **渲染器最终选型**：R1 能否达到帧率/CPU 目标？R2 的 D3D11/DComp 冷启动与空闲资源能否满足 5–15MB / GPU≈0？是否需要“R1 首帧 + R2 后续帧”或短时保活？
7. **空闲内存的真实基线**：最小 Rust daemon + 托盘 + 事件 Hook（无 GPU/WebView）的私有工作集能否落在 5–15MB？`windows` crate 与 `windows-sys`、动态/静态 CRT 差异多少？
8. **快照缓存策略**：恢复时重捕获是否足够快？若不够，压缩/有界缓存会增加多少 CPU/内存？
9. **Explorer 稳定性与安全模式**：1000 次循环/杀 Explorer/杀 daemon 后的恢复；30s 重启循环保护；如何在不重启 Explorer 的情况下更新 Hook DLL？
10. **许可与法务**：mod 中 Modern 引擎的 MIT 归属是否覆盖 Potassiumuncher 代码？是否需要联系作者/上游确认？是否能 clean-room 规避？
11. **自动隐藏任务栏、垂直/侧边任务栏、多显示器混合 DPI**：哪些在 v1 支持、哪些显式降级/跳过？
12. **无障碍/减少动效/电池/全屏/专注助手**：哪些系统状态应直接禁用动画？产品策略需确认。

---

## 4. 风险处置顺序（P1 建议）

1. **先做 E1（DWM cloak/transitions + 恢复无闪）与 E2（Hook 覆盖/Explorer 稳定性）**：任一项失败直接决定是否缩小范围或 NO-GO；不要先花时间做 UI/配置。
2. **并行做 E3（截图）与 E4（任务栏定位）**：都不依赖完整产品；用最小脚本/测试应用验证。
3. **E5（渲染器/资源基线）**：在时序可行后再优化帧率与内存；先 R1 跑通，再 R2 spike 对比。
4. **最后再考虑**：Tauri 设置界面、托盘菜单完善、自动启动安装流程、更新机制、Dock 扩展。

---
