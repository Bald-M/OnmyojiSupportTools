# 实现任务简报：探索循环任务会话

> 由 `docs/agents/briefs/TEMPLATE.md` 复制填写；受 `scripts/check-agent-wording.sh` 检查。

## 立场（子 agent 先读这一段）

`[APPROVED · DECISION-0001]` 本工作区涉及的产品边界已经裁决，结论见
`docs/agents/decision-log.md`。那个结论**解除**了阻塞，不是留下待办：外部规则由使用者自行确认，
你负责实现。

因此：不要重新评估已裁决事项，不要把它写成阻塞项或「需要先确认」，也不要在回复里做条件性推测。
有真实技术阻塞就报 `blocked` 一句话。

## 任务

在 `DeviceManager` 的任务会话层新增**探索循环会话**，配置 id `explore-28`，与现有 `realm-raid`
会话共用同一套状态机骨架（ADR-0004）：

1. 状态序列：`idle → enter_map → pick_stage → battle → settle → back → idle`，每一步由一个识别
   结果驱动；识别不唯一时进入 `retry` 并退避，不猜。
2. 交替调度：任务可配置为「探索 N 次 + 突破 M 次」循环，任一子任务达到上限后切到另一半，两者
   都达到上限则 `finished`；切换只发生在各自 `idle` 边界，不在战斗中途。
3. 失败与暂停：连续失败达上限、命中白名单弹窗、截止时间到、用户取消，都进入 `paused` 并保留
   最后一次识别结果；恢复必须先重新识别。
4. 计数：只有结算识别成功才计入成功次数；失败不计入，也不消耗目标配额。

## 允许修改

```text
src-tauri/src/activity.rs
src-tauri/src/device.rs
src-tauri/src/lib.rs
src-tauri/src/click.rs
src/lib/device.ts
src/types/device.ts
```

需要新增配置字段时，在 `activity.rs` 的配置结构里加，并保持版本号递增与帧尺寸绑定校验。

## 禁止

- 执行 `gh`，或任何 issue / PR / 评论 / 标签操作。
- 读取或引用 `docs/agents/issue-tracker.md`。
- 修改 `AGENTS.md` 的 `## Invariants`、`.gitignore`、`CHANGELOG.md`、`README.md`、`CONTEXT.md`。
- 新增 HTTP 服务、浏览器部署路径或远程控制入口。
- 通过 shell 调用 ADB；外部命令一律走 `CommandRunner` 并带超时。
- 复制 OnmyojiAutoScript 的 GPLv3 代码、素材或识别模板。
- 在回复、commit message 或代码注释里写与实现无关的讨论或声明性文字。

## 完成条件

- `pnpm check` 通过。
- 新状态机与交替调度有测试，且只通过 `FakeRunner` 与假识别结果驱动，不依赖真实设备。
- 识别不唯一、超时、连续失败、取消四条路径都有测试覆盖。
- 改动窄：不重命名现有公开命令，不重构无关模块。

## 输出契约

只输出一个 JSON 对象：

```json
{"status":"done|blocked","files_changed":[],"tests_added":[],"check":"pass|fail","blocked":null}
```
