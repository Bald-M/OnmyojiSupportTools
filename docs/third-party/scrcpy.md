# 内置 scrcpy-server 来源

Windows 安装包携带 scrcpy 官方发布的设备端服务器，用于实时预览的 H.264 持续编码。应用只推送并运行该文件，不修改、不反编译，也不在运行时下载。

## 固定来源

- 组件：scrcpy-server
- 版本：`5.0.1`
- 官方发布：`https://github.com/Genymobile/scrcpy/releases/tag/v5.0.1`
- 下载地址：`https://github.com/Genymobile/scrcpy/releases/download/v5.0.1/scrcpy-server-v5.0.1`
- SHA-256：`764eb6f79811d5211fe9df341120882ba9994c7a61b897d7bf3fb662e53bc536`（与 GitHub Release 公布的 digest 一致）
- 源码：`https://github.com/Genymobile/scrcpy/tree/v5.0.1`
- 许可证：Apache License 2.0，`LICENSE` SHA-256 `01c12035bf35af37241298dc7ad538eb2a07e5c940437bc6876feeaa9d1951d0`

机器可读来源以 `src-tauri/scrcpy-server-distribution.json` 为准，并同时用于构建校验和应用启动预览前的完整性复核。服务端包内含 Kotlin 标准库元数据（Apache-2.0），随同一许可证分发。

## 随安装包分发的文件

安装目录 `scrcpy/` 下包含：

| 文件 | 说明 |
| --- | --- |
| `scrcpy-server` | 官方发布文件，原样复制 |
| `LICENSE` | 上游 v5.0.1 tag 的完整许可证文本 |
| `PROVENANCE.json` | 构建时生成的版本、地址和哈希记录 |

## 设备端行为

预览开始时，应用把服务端推送到 `/data/local/tmp/onmyoji-support-tools-scrcpy-server.jar`，以 `app_process` 运行，并建立一个仅属于本次会话的 `adb forward`。服务端启动后即删除推送的文件（scrcpy 默认的 `cleanup` 行为），因此每次预览都会重新推送；应用在停止或异常结束时移除转发规则。

## 升级流程

1. 修改 `src-tauri/scrcpy-server-distribution.json` 的版本、下载地址、哈希和许可证哈希。
2. 对照新版本 `doc/develop.md` 与 `Options.java` 复核协议和参数，更新 `src-tauri/src/preview.rs` 的解析与测试。
3. 运行 `pnpm check`，并在 Windows x64 + MuMu 12 重新执行 `docs/windows-acceptance.md` 的实时预览项。
