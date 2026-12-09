# Issue #4：实时预览实测记录

## 要回答的问题

Windows x64 的 WebView2 能否持续低延迟解码并显示 MuMu 12 经当前已验证 ADB 传输的 H.264 画面，同时维持安全取点与显式点击语义？

本文件记录实测，而不是支持声明。门槛未全部通过前，不对外承诺实时预览的性能或兼容性。

## 当前结构

采集端已按 [ADR-0005](../adr/0005-scrcpy-server-live-preview-capture.md) 从 `screenrecord` 原型换成固定版本 scrcpy-server 5.0.1；解码端仍是 [ADR-0003](../adr/0003-prototype-webview2-h264-preview.md) 验证的 WebView2 WebCodecs。

- `DeviceManager` 用结构化参数依次执行 `push`、`forward tcp:0 localabstract:scrcpy_<scid>` 和 `shell app_process … com.genymobile.scrcpy.Server 5.0.1 …`，不经过主机 shell；开始后 8 秒内没有首帧、或单个媒体包读到一半中断 8 秒会终止会话，首帧之后的静止画面不受此限制。
- Rust 作为 TCP 客户端连接转发端口，校验 dummy byte 与 H.264 codec id，解析 session 包（编码宽高）和带 12 字节帧头的媒体包。
- Tauri `Channel` 每条消息传输一个完整媒体包，不使用 Base64，也不启动 HTTP 服务；前端逐包组装 access unit 并立即解码。
- 解码队列超过两帧时清空积压并等待下一关键帧，优先恢复到最新画面。
- 画面保持设备原始分辨率；每个 session 包都会替换当前截图帧，尺寸变化时清除旧坐标。单击只选择坐标，只有“执行点击”才发送 ADB 点击。
- 停止、切换活动设备、设备列表失效、更换 ADB、应用退出及码流结束都会结束 `adb shell` 子进程并执行 `forward --remove`。

#11 曾在 MuMu Android 15 上观察到旧原型连续解码 28 分钟以上（见 [Issue #11 验收记录](../qa/issue-11/README.md)），但没有 FPS、延迟和资源曲线，不能替代下表。

## Windows x64 + MuMu 12 实测记录

2026-12-09 通过远程桌面在一台 Windows x64 + MuMu 12 目标机上做了第一轮实测：应用为 commit `45ceec2` 的 CI 安装包（SHA-256 `b124f59f…ae9780`），使用内置 ADB 37.0.1，MuMu 以默认 1920 × 1080 横屏运行。远程桌面自身有延迟，因此本轮不测端到端延迟；Windows、WebView2、MuMu 精确版本和 CPU/GPU 未记录。仍标“待验证”或“部分通过”的项目需在目标机本地补测。

| 项目 | 门槛 | 测量方法 | 结果 |
| --- | --- | --- | --- |
| 连续显示 | MuMu 默认分辨率（记录实际宽高）、稳定 30 FPS | 运行带逐帧计数动画，记录 5 分钟平均/P95/最低 FPS | 部分通过：1920 × 1080；静止桌面连续 6 分钟不中断，累计平均 26.5 FPS（8873 帧）。未用逐帧动画，没有 P95/最低 FPS，30 FPS 门槛未证明 |
| 端到端延迟 | P95 ≤ 150 ms | 模拟器与应用同屏拍摄毫秒计时器，抽取至少 30 组差值 | 待验证（远程桌面无法测量） |
| 资源稳定性 | 30 分钟无持续增长 | 每分钟记录主进程、WebView2、ADB 的工作集/私有字节/句柄 | 部分通过：6 分钟内主进程工作集 34.5 → 35.3 MB，CPU 时间约 8 秒（约单核 2%）。未跑满 30 分钟，未记录 WebView2 与句柄 |
| 会话清理 | 10 次重启无遗留 | 每轮停止后检查进程树、`adb forward --list` 和设备端 `app_process` | 通过：运行中有 1 条 `scrcpy_<scid>` 转发、设备端 `app_process` 和 1 个 `adb shell` 子进程，服务端 jar 已自删；首次停止及连续 10 次开始/停止后，转发、设备端进程、jar 和子进程均无遗留，只剩隔离 ADB 服务 |
| 方向变化 | 旋转后坐标面与点击正确 | 旋转模拟器后核对画面尺寸、旧坐标清除并在四角执行点击 | 待验证（本轮未旋转） |
| 安全点击 | 选点不点击，确认后才点击 | 画面中心和四角各执行一次 | 部分通过：预览中单击图标只得到坐标 (1446, 209)，设备无操作，坐标落在该图标上；未执行“执行点击”，未测四角 |
| 异常终止 | 旧会话立即结束 | 依次切设备、离线、关模拟器、退出应用 | 部分通过：预览中退出应用后隔离 ADB 服务随之退出，设备端无 `app_process` 和 jar；预览中断开设备后会话立即结束，转发移除，状态栏显示“实时预览进程异常退出（退出码 255）”。切设备、关模拟器未测 |

另：安装目录 `scrcpy/scrcpy-server` 的 SHA-256 与 `src-tauri/scrcpy-server-distribution.json` 一致；在文件末尾追加一个字节后启动预览，状态栏提示“内置 scrcpy-server 校验失败”并建议重新安装，恢复原文件后哈希复原。

记录应用 commit、Windows 版本、WebView2 Runtime 版本、MuMu 12 精确版本、ADB 来源与版本、CPU/GPU 和执行日期。提交前对设备序列号、用户名路径和 IP 脱敏。

## 已知风险与下一决策

- WebCodecs 与 H.264 hardware acceleration 的实际可用性取决于目标 WebView2 Runtime、GPU 驱动与系统媒体组件。
- 原生分辨率编码在 1080p 以上模拟器上负载更高；若达不到 30 FPS，需另行决定缩放与点击坐标换算。
- 方向变化依赖 scrcpy session 包，尚需在目标模拟器上验证旋转后坐标与点击。
- 码流自然结束、服务端非零退出、读取失败、协议无法识别或首帧前 8 秒码流停滞会触发带稳定原因码、退出码、首末数据时间和截断 stderr 的结束事件并自动回退；仍需在目标设备记录诊断结果。
- Tauri Channel 保序传输媒体包；只有解码队列积压后才在 access-unit 边界丢帧，Windows 实测需确认 IPC 不会成为延迟瓶颈。
- 只携带官方发布的 scrcpy-server 文件，来源、哈希和许可证见 [scrcpy-server 来源](../third-party/scrcpy.md)。
