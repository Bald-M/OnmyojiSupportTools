# OnmyojiSupportTools

OnmyojiSupportTools 是一个面向 Windows 的 Android 模拟器辅助桌面应用。目前的 `0.1.0` 尚未公开发布，首个里程碑专注于安全、可检查地完成 ADB 连接、截图取点与点击。

应用采用 Rust、Tauri 2 和 Vue 3。界面打包在桌面程序内，通过 Tauri IPC 与 Rust 通信；运行时不会启动 HTTP 服务，也不支持浏览器部署。

## 当前能力

- 默认使用安装包内置且经过哈希验证的开源 ADB，也可发现 MuMu 模拟器 12、雷电模拟器 9、系统 `PATH` 和上次配置中的外部 ADB。
- 内置与外部 ADB 都作为无控制台窗口的后台子进程运行，不会在刷新、截图、点击或预览时弹出黑色窗口。
- 验证并选择同一个 `adb.exe` 管理服务器、设备、截图与点击。
- 自动发现并连接本机正在运行、ADB 已启用的 MuMu 12 实例；活动设备列表优先显示 MuMu 多开器中的实例名称，并只保留在线可操作设备，避免已关闭实例留下的离线地址干扰选择。
- 通过 IP 地址和端口请求 `adb connect`。
- 手动获取 PNG 截图，在缩放或留白后的画面中准确换算坐标。模拟器刚启动、切到后台等情况下返回的近乎全黑截图会被拒绝并提示“截图画面全黑”，界面保留上一张有效截图。
- 单击选择坐标或四向拖拽框选区域；显式执行后由 Rust 在合法范围内随机延时、落点并模拟随机按压，等待期间可以取消。
- 在本机校准结界突破的八类页面、九个对手区域、刷新按钮和已知弹窗；仅保存不可还原视觉特征与坐标，不保存或分发原始截图、裁剪模板或游戏素材。
- 运行单活动设备的可暂停结界突破循环；目标为 1–30 次成功结算，胜利返回九宫格后计数，失败不计数并切换下一对手。
- 提供显式开始/停止的实时预览：安装包内置固定版本、经哈希校验的 scrcpy-server 在设备端持续编码 H.264，WebView2 WebCodecs 解码；画面保持设备原始分辨率，设计上旋转后自动更新坐标面（待 Windows 验收）。Windows x64 + MuMu 12 的帧率、延迟和资源实测完成前，静态截图仍是受支持的精确取点方式。

以下能力不属于 `0.1.0`：实时预览的性能与兼容性支持承诺、多设备并发、OCR、通用脚本编辑器、云同步、远程控制、自动更新和 macOS 发布。

## 系统要求

| 项目 | 支持范围 |
| --- | --- |
| Windows | Windows 10 22H2 / Windows 11 x64 |
| 模拟器 | MuMu 模拟器 12、雷电模拟器 9 |
| WebView | NSIS 安装包可按需调用微软 WebView2 引导程序 |
| ADB | Windows 安装包内置 AOSP ADB 37.0.1；也可改用模拟器或 Android SDK 提供的外部 ADB |

macOS 目前不提供原生应用或运行支持，但开发机可以交叉编译 Windows x64 NSIS 安装包；核心模块继续保留平台边界，待 Windows 版本稳定后再评估原生 macOS 适配。

### 构建目标

| 平台 | 架构 | Rust target | CI runner | 状态 |
| --- | --- | --- | --- | --- |
| Windows | x64 | `x86_64-pc-windows-msvc` | `windows-2025` | 主要支持目标 |

## 使用流程

1. 使用 NSIS `.exe` 安装应用，再启动受支持的模拟器并开启其 ADB 功能。
2. 打开应用后默认使用内置 ADB；如需兼容特定模拟器，也可选择自动发现或手动定位的外部 `adb.exe`。
3. 应用启动和刷新设备列表时，会自动连接本机正在运行且 ADB 端口可归因于 MuMu 进程的 MuMu 12 实例，并通过安装目录中的 `MuMuManager.exe info -v all` 取得实例名称与实际 ADB 端口。管理工具不可用时显示包含 ADB endpoint 的唯一回退名称；多个实例名称相同时会在名称后附上各自的 ADB 序列号。同一实例若同时以 `emulator-*` 和 `127.0.0.1:端口` 出现，列表只保留端口一项。只有一台在线设备时会自动选择，多台设备时保留仍在线的当前选择，离线及未授权条目不进入活动设备列表。
4. 未运行、尚未启用 ADB 或无法自动识别的设备不会被启动；如设备未出现，可填写模拟器提供的 IP 和端口进行手动连接。单个自动连接失败不会隐藏其他已经可用的设备。
5. 点击“刷新截图”，单击取点、拖拽框选区域或用键盘编辑 X/Y。
6. 检查目标和随机点击配置后点击“执行点击”；随机延时期间可取消。切换设备会清除旧截图和目标。
7. 自动挑战前，在“结界突破校准”中依次校准庭院探索入口、探索地图入口、九宫格、对手详情、战斗准备、战斗中、胜利奖励和失败结算；为九宫格按顺序框选九个对手区域并分别添加“可挑战”特征，再配置刷新按钮及“刷新可用”特征、3/6/9 奖励及“可领取”特征。在对手详情页至少添加目标详情与“消耗 1”两项进攻门禁。
8. 可按需配置“挑战券不足”等安全暂停条件和 1–9 的连续失败上限。保存配置后设置 1–30 次目标成功次数并开始任务。程序只尝试通过可挑战门禁的未尝试对手；没有可信目标且刷新可用时才刷新。胜利结算后计数，失败不计数。若两次成功结算之间同一点击反复出现（最近 15 次中达到 8 次），或两个点击来回乒乓（各达到 6 次），任务会在发送下一次点击前暂停，并显示“重复点击：<动作>/<动作>”。任务中截图全黑或尺寸/方向与活动配置不符时会有限重试，仍失败则暂停并写明具体原因，不会当作无法识别的页面，也不会点击。暂停后先“重新识别”，确认页面结果后再恢复；关闭应用不会恢复任务或继续点击。

也可点击“实时预览”查看连续画面。应用通过当前选择的 ADB 把内置 scrcpy-server 5.0.1 推送到设备并建立仅属于本次会话的 `adb forward` 隧道，读取设备端持续编码的 H.264 码流，由 WebView2 WebCodecs 逐包解码。按设计，该路径没有 `screenrecord` 的录制时长上限，画面静止时允许长时间没有新数据；画面以设备原始分辨率显示，坐标与截图和点击一致；设备旋转或分辨率变化时采用新尺寸并清除旧坐标。以上行为尚待 Windows x64 + MuMu 12 实机验收。预览中单击只选择坐标，仍需按“执行点击”才操作设备。停止后可立即重新开始；停止、切换设备、设备失效、更换 ADB 或退出应用都会结束服务端进程并移除转发。预览时显示实际绘制帧数及从首帧开始计算的累计平均 FPS。开始后 8 秒内没有收到首帧、读取失败、码流格式无法识别、自然结束或进程异常退出会分别显示诊断信息，并回到“刷新截图”。Windows 实测方法与结果表见 [Issue #4 实时预览](docs/prototypes/issue-4-live-preview.md)，第三方来源见 [scrcpy-server 来源](docs/third-party/scrcpy.md)。

### 诊断日志

应用启动后默认在程序可执行文件所在目录的 `log/` 下写入 `diagnostics.jsonl`。窗口右上角可打开该目录或将当前轮转文件导出为一个 `.jsonl` 文件；导出前会提醒检查内容，取消导出不会改动日志。若程序目录不可写，界面会提示诊断日志不可用，设备操作仍可继续。

每条记录包含运行会话和单次操作的关联 ID、步骤及结果；关键步骤记录耗时，失败时附稳定错误码和固定恢复建议。ADB 记录命令类别、超时、退出码和经过保守脱敏及截断的文本摘要；不会写入完整设备序列号、IP、用户目录、ADB 路径、配置、截图或视频字节。活动任务运行期间的高频轮询只记录失败，避免挤掉较早的记录。单个日志文件最多 1 MiB，最多保留 3 个文件。

活动任务暂停或失败时，应用把本次任务会话最近 30 步的时间线写入同一目录的 `activity-timeline.jsonl`（只保留最近一次暂停或失败）：每步记录时间、识别状态与前三个候选评分、执行的安全动作类别、重试次数、错误码及暂停原因。暂停原因只保留应用自身的固定文字，冒号后的设备报错和用户填写的名称会被去掉；不保存截图。导出诊断日志时会一并附上该文件；写入失败只在诊断日志中记一条失败，不影响设备和任务。分享导出文件前仍请自行检查并删除不愿公开的信息；应用不会自动上传日志。

## 本地开发

通用开发环境需要 Node.js 22.12 或更高版本、pnpm 11.19 和 Rust stable。Windows 原生打包需要 Visual Studio C++ Build Tools 和 WebView2 开发环境。

```shell
pnpm install --frozen-lockfile
pnpm dev
```

常用检查命令：

```shell
pnpm lint
pnpm typecheck
pnpm test
pnpm check
pnpm frontend:build
pnpm build                 # 默认：Windows x64
pnpm build:windows         # Windows x64
pnpm build:windows:x64     # Windows x64
```

构建入口会根据宿主系统选择工具链：Windows 使用原生 MSVC，macOS 使用 `cargo-xwin` 交叉编译 Windows MSVC 目标。首次在 macOS 构建前安装依赖：

```shell
brew install llvm nsis
cargo install --locked cargo-xwin
```

脚本会自动发现 Homebrew 的 LLVM 路径，无需修改 `~/.zshrc`。构建会先取得固定的官方 Platform-Tools 37.0.1 归档，校验归档和安装文件的 SHA-256 后再打包；应用运行时不会下载 ADB。Windows 原生构建与 macOS 交叉构建都会校验 PE 架构并生成集成 ADB 的 NSIS 安装包。这只生成 Windows 应用，不代表支持在 macOS 上运行该应用。

`pnpm check` 会执行构建调度器测试、前端 lint、类型检查和测试，以及 Rust 格式、Clippy 和测试。构建脚本会安装 x64 Rust target、调用 Tauri、检查最终 PE Header，并在完成后清空 `dist/`，只保留带版本、平台和架构的安装包：

```text
dist/
  OnmyojiSupportTools_0.1.0_windows_x64_nsis-setup.exe
```

CI 在原生 x64 Windows runner 上构建并上传同一个 NSIS 安装包；安装后可通过 Windows“已安装的应用”卸载。CI 不会自动创建 GitHub Release、签名或启用自动更新。

## 架构

```text
src/                    Vue 3 桌面界面与坐标换算
src-tauri/src/device.rs DeviceManager：ADB、设备、截图、点击、识别调度与任务会话
src-tauri/src/activity.rs 活动配置、不可逆特征识别与任务状态转换
src-tauri/src/click.rs   单点/矩形随机落点策略
src-tauri/src/lib.rs    受控 Tauri IPC 命令
src-tauri/src/diagnostics.rs 本地结构化诊断日志与轮转
src-tauri/src/timeline.rs 任务会话最近步骤时间线与暂停/失败时落盘
docs/adr/               架构决策记录
docs/agents/            代理约定与已裁决事项（decision-log.md）
.github/                CI、Issue Form 与 PR 模板
```

`DeviceManager` 是设备域的唯一入口。Vue 只通过 `src-tauri/src/lib.rs` 注册的 Tauri 命令校准和控制；页面识别、重试、截止时间、任务计数、随机点击及取消均由 Rust 决定。截图与原型视频块均以二进制 IPC 传输，不做 Base64。

领域术语见 [CONTEXT.md](CONTEXT.md)，桌面架构见 [ADR-0001](docs/adr/0001-rust-tauri-desktop.md)，内置 ADB 的来源、隔离和升级取舍见 [ADR-0002](docs/adr/0002-bundle-auditable-adb.md)，实时预览解码原型见 [ADR-0003](docs/adr/0003-prototype-webview2-h264-preview.md)，活动任务所有权见 [ADR-0004](docs/adr/0004-device-manager-owns-activity-runtime.md)，scrcpy-server 采集端见 [ADR-0005](docs/adr/0005-scrcpy-server-live-preview-capture.md)，诊断日志边界见 [ADR-0006](docs/adr/0006-local-diagnostics.md)，任务时间线与截图取舍见 [ADR-0007](docs/adr/0007-activity-timeline-without-screenshots.md)。

## 安全边界

- 外部命令始终以程序路径和结构化参数启动，不经过 shell。
- 每次 ADB 调用都有超时，超时后终止子进程。
- 内置 ADB 使用独立的本机 server 端口 `5038`；由 Rust 直接读取 smart-socket 的 `server-status`，无副作用地核对服务端版本和程序路径，只回收同版本、同安装目录的遗留实例，拒绝接管其他 ADB，并在退出前再次核对身份。
- 启动内置 ADB 前会根据编译进应用的固定清单复核安装目录内各分发文件的 SHA-256 和 ADB 版本；失败时可改选外部 ADB。
- IP、端口、设备状态、PNG 头和点击边界均在 Rust 侧校验。
- MuMu 自动发现通过 Windows TCP 监听表取得端口及所属 PID，从已验证的 MuMu 进程安装目录定位官方 `MuMuManager.exe`，以结构化参数和超时执行只读的 `info -v all` 查询实例名称与端口；只连接本机 MuMu/Nemu 可执行文件持有的端口，并在连接后读取 Android 设备型号，不调用 shell、`netstat` 或进行全端口扫描。
- 配置保存已验证的 ADB 路径、设备端点、随机点击参数和本机活动特征；活动特征是 4×4 量化色彩统计，不保存原始截图或裁剪像素。
- 构建阶段只接收并校验固定版本的官方 ADB；应用运行时不下载 ADB，不启动 HTTP 服务，也不提供远程控制。
- Issue 和 PR 中的截图、设备序列号、用户名路径及日志必须脱敏。
- 《网易游戏使用许可及服务协议》第十一条第 2 款、第十九条禁止使用「模拟用户操作」「自动完成任务」等未经许可的第三方程序，违者可能被冻结玩法或封停账号；本工具的自动点击落在这些表述范围内。使用者需自行确认其账号适用的用户协议、游戏专门规则与官方公告，并自行承担使用后果。本项目不提供规避检测、多账号托管或对外接口能力；相关结论与依据见 [决策记录 DECISION-0001](docs/agents/decision-log.md)。

## 与 OnmyojiAutoScript 的关系

项目参考 [OnmyojiAutoScript](https://github.com/runhey/OnmyojiAutoScript) 的模块化思路，但所有代码、界面与资产均独立实现。不得复制其 GPLv3 代码、游戏素材、识别模板或其他受许可约束的内容；本仓库继续使用 MIT 许可证。

## 路线图

Windows 基础链路稳定后，计划依次评估任务模型、图像识别/OCR、任务调度和可扩展执行模块。macOS 支持属于更后期工作，届时需补充平台发现、打包、签名和完整验收矩阵。

贡献前请阅读 [CONTRIBUTING.md](CONTRIBUTING.md)。
发布候选的手工验证项见 [Windows 验收矩阵](docs/windows-acceptance.md)。

## 许可证

应用代码使用 [MIT](LICENSE)。Windows 安装包中的 ADB 及第三方声明见 [ADB 来源与许可证记录](docs/third-party/adb.md)，完整 `NOTICE.txt` 随安装包分发。

### 鼠标编辑点击与校准区域

获取截图后，选择“创建区域”，在画面内向任意方向拖拽框选；选区实时显示原始像素尺寸。拖动区域内部或中心十字手柄移动，拖动八个边角手柄调整大小。小选区的编辑手柄在外围分开显示，不改变设备像素区域。指针离开画面后释放也会结束编辑，区域始终限制在画面内且宽高至少 1 像素。

Left / Top / Width / Height 与鼠标编辑同步，可用于精调。从当前点创建的 40 × 40 区域只是初始大小。“选择单点”可清除矩形并返回取点模式。框选、移动和缩放只编辑目标；手动操作设备仍需按“执行点击”。区域可用于随机点击、识别特征、动作区域及弹窗校准。刷新截图、停止预览或切换设备会清除选区和拖拽状态。
