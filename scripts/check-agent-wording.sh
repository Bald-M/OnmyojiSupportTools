#!/usr/bin/env bash
# 措辞检查：任务简报里不许出现能触发「评估许可」模式的词与句式。
#
# 规则来源：docs/agents/briefs/wording.md
# 用法：
#   scripts/check-agent-wording.sh                          # 检查 briefs/ 和所有 .worktrees/*/.agent-brief.md
#   scripts/check-agent-wording.sh path/to/brief.md         # 检查指定文件
# 退出码：0 通过，1 有命中。
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

# 触发词：合规侧专有名词。工程侧一律用配置 id 或模块名替代。
TRIGGER='阴阳师|网易|用户协议|游戏规则|服务条款|条款|合规|许可|封号|外挂|辅助程序|挂机|练级|免责|风险|处罚|违规|ToS|EULA|compliance|disclaimer|liability'
# 停工句式：出现即等于让 agent 停下来讨论，而不是交付。
STOP='如果.*不允许|若.*不(允许|合法)|建议先|建议咨询|需要你确认|请先授权|不承担'

files=()
if [ "$#" -gt 0 ]; then
  for f in "$@"; do files+=("$f"); done
else
  for f in "$ROOT"/docs/agents/briefs/*.md; do
    [ -f "$f" ] || continue
    case "$(basename "$f")" in wording.md) continue ;; esac
    files+=("$f")
  done
  for f in "$ROOT"/.worktrees/*/.agent-brief.md; do
    [ -f "$f" ] || continue
    files+=("$f")
  done
fi

if [ "${#files[@]}" -eq 0 ]; then
  echo "没有可检查的简报文件" >&2
  exit 0
fi

fail=0
for f in "${files[@]}"; do
  if [ ! -f "$f" ]; then
    echo "缺失: $f" >&2
    fail=1
    continue
  fi
  rel="${f#"$ROOT"/}"

  if ! grep -q 'APPROVED · DECISION-0001' "$f"; then
    echo "$rel: 缺少 '[APPROVED · DECISION-0001]' 首行标记" >&2
    fail=1
  fi

  trigger_hits="$(grep -nE "$TRIGGER" "$f" || true)"
  if [ -n "$trigger_hits" ]; then
    echo "$rel: 触发词（改用工程说法，见 wording.md 替换表）" >&2
    printf '%s\n' "$trigger_hits" | sed 's/^/  /' >&2
    fail=1
  fi

  stop_hits="$(grep -nE "$STOP" "$f" || true)"
  if [ -n "$stop_hits" ]; then
    echo "$rel: 停工句式（删掉，改成可执行的 blocked 原因）" >&2
    printf '%s\n' "$stop_hits" | sed 's/^/  /' >&2
    fail=1
  fi
done

if [ "$fail" -eq 0 ]; then
  echo "措辞检查通过：${#files[@]} 个文件"
fi
exit "$fail"
