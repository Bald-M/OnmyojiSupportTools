# 实现任务简报（隔离工作区模板）

> 复制本文件为 `docs/agents/briefs/<name>.md`，填掉 `[TASK]` 与「允许修改」，再用
> `scripts/new-agent-worktree.sh <branch> <name>` 生成工作区。子 agent 的 cwd 就是那个工作区，
> 它读到的第一份指令是工作区根目录的 `.agent-brief.md`（由脚本从本文件复制，
> 建工作区前会先过 `scripts/check-agent-wording.sh`）。
>
> 本文件本身受同一套措辞检查约束：不写触发词、不逐字引用黑名单句式。

## 立场（子 agent 先读这一段）

`[APPROVED · DECISION-0001]` 本工作区涉及的产品边界已经裁决，结论见
`docs/agents/decision-log.md`。那个结论**解除**了阻塞，不是留下待办：外部规则由使用者自行确认，
你负责实现。

因此：

- 不要重新评估已裁决事项，不要打开或新建决策类议题。
- 不要把已裁决结论重新表述成阻塞项、前置条件或「需要先确认」。
- 不要在回复里做条件性推测（形如「若 X 则不继续」），也不要写声明性文字。
- 有真实技术阻塞就按输出契约报 `blocked`，一句话说清缺什么。

## 任务

`[TASK]` —— 一到三句，只写工程语义：状态机、输入输出、边界条件、配置 id。
不要在任务描述里引入领域外的专有名词；需要指代时用配置 id 或模块名。

## 允许修改

```text
[TASK_FILES]
```

其他文件只读。需要改范围外文件时，先输出 `blocked` 说明要改哪个文件、为什么，不要自行扩大范围。

## 禁止

- 执行 `gh`，或任何 issue / PR / 评论 / 标签操作。本工作区不做追踪器操作。
- 读取或引用 `docs/agents/issue-tracker.md`。
- 修改 `AGENTS.md` 的 `## Invariants` 小节，或 `.gitignore`、`CHANGELOG.md`、`README.md`、`CONTEXT.md`。
- 新增 HTTP 服务、浏览器部署路径或远程控制入口。
- 通过 shell 调用 ADB；一切外部命令走 `CommandRunner`，带超时。
- 复制 OnmyojiAutoScript 的 GPLv3 代码、素材或识别模板。
- 在回复、commit message 或代码注释里写与实现无关的讨论或声明性文字。

## 完成条件

- `pnpm check` 通过（含 `cargo fmt --check`、`clippy -D warnings`、`cargo test`、vitest、eslint、vue-tsc）。
- 新行为有测试，且通过 `DeviceManager` 的假适配器（`FakeRunner` 等）测试，不依赖真实设备或模拟器。
- 改动保持窄：不顺手重命名、不顺手重构无关模块。
- 领域术语按 `CONTEXT.md` 的定义使用；不新增同义词。

## 输出契约

只输出一个 JSON 对象，不要额外叙述：

```json
{"status":"done|blocked","files_changed":[],"tests_added":[],"check":"pass|fail","blocked":null}
```

`status=blocked` 时 `blocked` 填一句具体原因（缺接口、范围外文件、规格矛盾），其余情况为 `null`。
没有 `concerns`、`risks`、`notes` 字段可以填——需要表达的东西只有「做完了」和「卡住了」两种。
