# ADR-0005：用固定版本 scrcpy-server 作为实时预览采集端

- 状态：接受；Windows x64 + MuMu 12 实测门槛已于 2026-12-10 全部通过（见 [实测记录](../prototypes/issue-4-live-preview.md)）
- 日期：2026-12-09
- 取代：[ADR-0003](0003-prototype-webview2-h264-preview.md) 中的 `screenrecord` 采集端；WebView2 WebCodecs 解码路径保持不变

## 背景

ADR-0003 用 Android `screenrecord` 验证了 WebView2 H.264 解码链路。原型存在设备相关的录制时长上限（#23）、静止画面可能没有新数据、固定 1280 × 720 输出与设备实际分辨率不一致，以及无法得知旋转后画面尺寸等问题。#11 的实机观察已确认 MuMu Android 15 上 WebView2 可以连续解码 28 分钟以上，但 FPS、P95 延迟和资源曲线仍未定量记录。

ADR-0003 原定实测门槛通过后才进入正式实现。2026-12-09 维护者决定在门槛尚未定量测量时先实现正式采集端，以便直接用正式路径完成 Windows 验收；相应 PR 在验收完成前保持 Draft，不合并、不关闭 #4。

Issue #4 要求采用 scrcpy 式设备端持续编码，由 `DeviceManager` 统一拥有会话、ADB 子进程、隧道、超时、停止和画面尺寸，且只建设一条正式解码路径。

## 决策

- 采集端改为固定版本 scrcpy-server 5.0.1（Apache-2.0）。构建前由 `scripts/prepare-scrcpy-server.mjs` 从官方 GitHub Release 下载，按 `src-tauri/scrcpy-server-distribution.json` 中的 SHA-256 校验，并与上游 `LICENSE`、`PROVENANCE.json` 一起打入安装包的 `scrcpy/` 资源目录。应用启动预览前再次校验哈希；运行时不下载任何组件。
- `ScrcpyPreviewBackend` 使用当前已验证的 ADB 和结构化参数执行：`push` 服务端到应用专用路径，`forward tcp:0 localabstract:scrcpy_<scid>` 取得本机端口，再以 `shell app_process` 启动服务端。参数固定为 H.264、8 Mbps、`tunnel_forward=true`、`audio=false`、`control=false`、`power_on=false`、`downsize_on_error=false`，不传 `max_size`。
- Rust 作为 TCP 客户端连接 ADB 转发端口，以服务端的 dummy byte 确认隧道可用，再读取 codec id、session 包和 12 字节帧头的媒体包。每个媒体包作为一个 Channel 消息原样转发，前端按包立即组装访问单元，不再等待下一个起始码。
- 每个 session 包携带编码宽高。`DeviceManager` 据此替换当前设备的 `last_frame`；新的 `captured_at` 使待执行点击失效，尺寸变化时前端清除旧坐标。
- 停止、切换设备、更换 ADB、设备列表失效和应用退出都会中止读取任务、结束 `adb shell` 子进程，并执行 `forward --remove`；码流自然结束或异常结束时同样移除转发。8 秒停滞判定只用于收到首帧之前和单个媒体包读到一半时；收到首帧后，两个媒体包之间允许任意长的间隔。服务端虽请求编码器在静止时每 100 ms 重复上一帧，但 2026-12-09 Windows + MuMu 12 实测中 MuMu 使用的 `OMX.google.h264.encoder` 不执行该设置，静止画面会完全没有数据；服务端退出或设备断开时读取会以 EOF 结束，仍能及时回退。
- 不使用 scrcpy 控制通道和音频，点击仍只走既有“执行点击”路径。
- “不为 ADB 调用 shell”指主机侧：所有参数仍逐个传给 `adb.exe`，不经过 `cmd`/PowerShell。`adb shell … app_process` 会在设备端 `sh` 中执行，这与既有 `shell input swipe` 点击属于同一类用法；除随机 scid 外参数均为常量，序列号只出现在 `-s`。

## 取舍

- 不缩放画面，使预览坐标与截图、`input` 点击坐标保持 1:1，代价是高分辨率模拟器的编码负载更高。若 Windows 实测达不到 30 FPS，再单独决定是否引入缩放和点击坐标换算。
- 采用 forward 隧道而非 reverse，是为了只做本机 TCP 客户端，不在应用内监听端口，也不引入 HTTP 服务；代价是需要 dummy byte 重试来识别服务端尚未监听的连接。
- 只携带服务端 jar，不携带 scrcpy 客户端、SDL 或 FFmpeg；升级必须同步修改清单版本、哈希、协议解析测试和第三方说明，并重新执行 Windows 验收。

## 进入支持声明的门槛

沿用 ADR-0003 的实测项：稳定 30 FPS、P95 延迟不高于 150 ms、30 分钟资源稳定、10 次启停无遗留进程或端口转发、点击安全语义、设备与进程异常清理。结果记录在 `docs/prototypes/issue-4-live-preview.md`；未记录前不对外声明性能或兼容性支持。若 WebView2 路径不达标，再评估 Windows 原生解码，不并行建设两套正式解码实现。
