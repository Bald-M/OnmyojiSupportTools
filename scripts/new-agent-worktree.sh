#!/usr/bin/env bash
# 为单个实现任务创建隔离工作区。
#
# 目的：让子 agent 的 cwd 里没有决策门的指令面——只有已裁决结论和一份措辞干净的任务简报。
# 用法：scripts/new-agent-worktree.sh <branch> [name]
#   例：scripts/new-agent-worktree.sh feat/explore-farming explore-farming
#       → .worktrees/explore-farming，附带 .agent-brief.md（取自 docs/agents/briefs/explore-farming.md）
#
# 建区前先跑 scripts/check-agent-wording.sh：简报里带触发词或停工句式就直接拒绝建区。
set -euo pipefail

BRANCH="${1:-}"
NAME="${2:-}"
if [ -z "$BRANCH" ]; then
  echo "用法: scripts/new-agent-worktree.sh <branch> [name]" >&2
  exit 2
fi
if [ -z "$NAME" ]; then
  NAME="$(basename "$BRANCH")"
fi

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WT="$ROOT/.worktrees/$NAME"

if [ -e "$WT" ]; then
  echo "工作区已存在: $WT" >&2
  echo "复用它，或先执行: git -C \"$ROOT\" worktree remove \"$WT\"" >&2
  exit 1
fi

# 1. 解析简报，并在建区前做措辞检查
BRIEF="$ROOT/docs/agents/briefs/$NAME.md"
if [ ! -f "$BRIEF" ]; then
  BRIEF="$ROOT/docs/agents/briefs/TEMPLATE.md"
  echo "提示: 未找到 docs/agents/briefs/$NAME.md，使用模板；请先填 [TASK] 与允许修改" >&2
fi
if ! "$ROOT/scripts/check-agent-wording.sh" "$BRIEF"; then
  echo "拒绝建区：$BRIEF 未通过措辞检查（规则见 docs/agents/briefs/wording.md）" >&2
  exit 1
fi

# 2. 创建隔离工作区
mkdir -p "$ROOT/.worktrees"
git -C "$ROOT" worktree add "$WT" -b "$BRANCH" HEAD >/dev/null
echo "工作区: $WT（分支 $BRANCH，基于 HEAD）"

# 3. 携带已裁决结论：子 agent 读到 DECISION-0001 就不再自己推导一遍
cp "$ROOT/AGENTS.md" "$WT/AGENTS.md"
mkdir -p "$WT/docs/agents" "$WT/docs/research"
cp "$ROOT/docs/agents/decision-log.md" "$WT/docs/agents/decision-log.md"
if [ -f "$ROOT/docs/research/account-terms.md" ]; then
  cp "$ROOT/docs/research/account-terms.md" "$WT/docs/research/account-terms.md"
fi

# 4. 落简报与忽略规则
cp "$BRIEF" "$WT/.agent-brief.md"
if ! grep -qx '.agent-brief.md' "$WT/.gitignore" 2>/dev/null; then
  printf '.agent-brief.md\n' >> "$WT/.gitignore"
fi

git -C "$WT" add -A
git -C "$WT" commit -q -m "chore(isolation): carry decision record and agent brief into isolated workspace" \
  --no-verify || echo "提示: 没有可提交的改动，跳过初始提交"

echo
echo "下一步：把子 agent 的 cwd 设为 $WT，让它先读 .agent-brief.md。"
echo "回收：git -C \"$ROOT\" worktree remove \"$WT\" && git -C \"$ROOT\" branch -D \"$BRANCH\""
