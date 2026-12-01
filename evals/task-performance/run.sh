#!/usr/bin/env bash
# Task performance: Codex does 4 small coding tasks whose correct result depends on a team convention that
# Claude Code filed earlier (evals/cross-agent-recall writes those facts). Arms: team memory on / off.
# Hidden checks (tasks.json "check") decide pass or fail; the agent never sees them.
# Usage: bash evals/task-performance/run.sh <out-dir> [project] [runs-per-task]
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out="${1:?out dir}"; project="${2:-acme-shop}"; runs="${3:-3}"
n=$(python3 -I -c 'import json,sys; print(len(json.load(open(sys.argv[1]))))' "$here/tasks.json")
field() { python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))[int(sys.argv[2])][sys.argv[3]], end="")' "$here/tasks.json" "$1" "$2"; }

one() {  # $1 = arm, $2 = task index, $3 = run
  local dir="$out/$1/$(field "$2" id)-$3" extra=()
  rm -rf "$dir"; mkdir -p "$dir"; cd "$dir" || return
  git init -q; mkdir .harness; printf 'project = "%s"\n' "$project" > .harness/config.toml
  field "$2" starter > "$(field "$2" file)"
  git add -A; git commit -q -m start
  [ "$1" = without ] && extra=(-c 'mcp_servers.harness.enabled=false')
  local start=$(date +%s)
  HARNESS_ENGINE=$([ "$1" = without ] && echo 1 || echo "") codex exec --dangerously-bypass-hook-trust \
    -s workspace-write -c 'approval_policy="never"' -o last.txt ${extra[@]+"${extra[@]}"} "$(field "$2" prompt)" > codex.log 2>&1
  echo $(( $(date +%s) - start )) > seconds
}
for arm in ${ARMS:-with without}; do
  for i in $(seq 0 $((n - 1))); do
    for r in $(seq 1 "$runs"); do one "$arm" "$i" "$r" & done
    wait
  done
done
python3 -I "$here/grade.py" "$here/tasks.json" "$out"
