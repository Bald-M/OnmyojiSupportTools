# 绘卷循环 Windows 验收记录（#40）

2026-12-12，[验收清单](https://github.com/Bald-M/OnmyojiSupportTools/issues/40#issuecomment-7645162834)尚未完成。以下分开记录构建、接手时的现场和已有缺陷证据，避免将不同版本的片段拼成一次成功运行。

## 构建基线

- main 提交 `a01947e0ce25a7c6991d74b94c227a77b9572c1e`。[CI 48926588979](https://github.com/Bald-M/OnmyojiSupportTools/actions/runs/48926588979) 的 Windows 2025 x64 质量检查、前端构建和原生安装包构建通过。
- 从该运行的 `OnmyojiSupportTools-0.1.0-windows-x64-nsis` 下载解包，`OnmyojiSupportTools_0.1.0_windows_x64_nsis-setup.exe` 的 SHA-256 为 `c2b8546da6a73c6e6443da86dba9b16177b47f78c0c2d7c057fba5387014236e`。尚未在远程主机覆盖安装。
- macOS 上 `pnpm frontend:build` 通过。嵌套工作树导致 ESLint 无法确定配置根目录，改用该提交的干净归档后，外部 ADB 又使 5 项内置 ADB 测试失败。仅从检查进程的 PATH 排除外部 ADB 后，`pnpm check` 通过（前端 61 项，Rust 179 项通过、1 项忽略）。

## Windows 现场与复测范围

2026-12-12 补充核验

- [主线 1aec565](https://github.com/Bald-M/OnmyojiSupportTools/actions/runs/48941351285) 已包含 #83、#86 和 #87，Windows x64 构建通过。远端回读的安装包 SHA-256 为 `325c01d9a51721a6f757c07bcf92256b2eb4500f53316f724d8647c983d07182`，与本地下载件一致。原安装目录中的主程序与该包内文件哈希不同，尚不能将现场结果归给这个提交。
- [旧现场的 30 条时间线记录](https://github.com/Bald-M/OnmyojiSupportTools/issues/40#issuecomment-7646086966)包含领取奖励、回章节内地图、点击目标、约 17.6 秒后重试一次，再等约 17.8 秒退出章节。处理弹窗后回到探索地图，因无法确定券数暂停。该片段未覆盖整章完成或突破返回。
- 对比同一会话两次诊断日志，新增 5 条记录均为退出流程，内置 ADB 服务关闭成功。没有对应的手动停止记录。仅凭服务关闭成功无法证明设备零输入。
- [#88](https://github.com/Bald-M/OnmyojiSupportTools/issues/88) 在本地模拟 ADB 的测试中复现了关闭后仍有一次延迟点击，Windows 实机需另测。

通过 UU 远程接手时，应用已暂停，无法核实已安装版本。鼠标滚动可用，尝试停止后仍显示暂停，无法确认远端收到了点击。未恢复任务、修改校准或启动新循环。下表中的历史记录来自关联缺陷和 PR。

| 场景 | 证据与缺口 |
| --- | --- |
| 校准与启动拒绝 | 章节弹窗券数校准待核实。缺少跳转、无挑战券门禁和分辨率不一致均未复测。 |
| 未满继续探索 | 接手时显示困难第 28 章探索，探索成功 2/30、突破成功 0、第 0 轮，暂停原因“无法确定挑战券张数：读数置信度不足”。未知实际券数，无法据此判断是否完成整章或重读后继续。 |
| 满额切换 | [#82](https://github.com/Bald-M/OnmyojiSupportTools/issues/82) 记录加载帧误触对手卡片。按 [PR #83](https://github.com/Bald-M/OnmyojiSupportTools/pull/83) 的实测记录，`5e1ac05` 仍复现，`20340cd` 当次进入九宫格未误点。 |
| 进攻与返回 | [#84](https://github.com/Bald-M/OnmyojiSupportTools/issues/84) 记录点击进攻后在详情淡出帧误暂停。[候选修复 ea5c27e](https://github.com/Bald-M/OnmyojiSupportTools/actions/runs/48934229068) 已通过 Windows CI，待实机复测。尚未验证成功累计、轮数递增与返回探索。 |
| 战斗和过场 | 首领、失败不计次、奖励结算、章节退出重进均待复测。还需确认进入战斗或结算转场时显示“等待过场”、不暂停且无输入（#73），战斗中误识别为探索地图时不返回、不读券（#80）。 |
| 暂停和零输入 | 资源不足、未知弹窗、模拟器断网、手动停止、单活动设备、切换设备或 ADB、配置变更、超时及关闭应用后的输入均缺少时间线证据。 |
| 绘卷碎片 | 未核实当前活动状态，无法验证碎片掉落。[#33](https://github.com/Bald-M/OnmyojiSupportTools/issues/33) 仍需游戏内实际掉落证据。 |
