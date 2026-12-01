#!/usr/bin/env bash
# Cross-agent recall: Claude Code files 12 synthetic facts; fresh Codex sessions answer paraphrased questions
# with team memory on and off. Needs HARNESS_API_KEY and a project the caller belongs to (default acme-shop).
# Usage: bash evals/cross-agent-recall/run.sh <out-dir> [project]
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out="${1:?out dir}"; project="${2:-acme-shop}"
mkdir -p "$out/with" "$out/without" "$out/repo"
cd "$out/repo"
[ -d .git ] || { git init -q; harness init --project "$project" > /dev/null; git add .harness; git commit -q -m "harness project"; }

if [ ! -f "$out/written" ]; then
  facts=$(python3 -I "$here/facts.py" "$here/cases.json")
  [ -n "$facts" ] || { echo "no facts to write" >&2; exit 1; }
  claude -p "File each of these as its own team memory with memory_write (project \"$project\", type \"project\", the given name, a one-sentence description, and the fact as the body). Do not search first. Reply DONE when all are written.
$facts" --allowedTools "mcp__harness__memory_write" --output-format text > "$out/write.log" 2>&1 && grep -q DONE "$out/write.log" && touch "$out/written"
fi

ask() {  # $1 = arm, $2 = index, $3 = question
  local extra=()
  [ "$1" = without ] && extra=(-c 'mcp_servers.harness.enabled=false')
  HARNESS_ENGINE=$([ "$1" = without ] && echo 1 || echo "") codex exec --dangerously-bypass-hook-trust -c 'approval_policy="never"' -o "$out/$1/$2.txt" ${extra[@]+"${extra[@]}"} \
    "Answer in one short sentence. If you cannot know, say UNKNOWN. Question about this repo's team conventions: $3" > "$out/$1/$2.log" 2>&1
}
n=$(python3 -I -c 'import json,sys; print(len(json.load(open(sys.argv[1]))))' "$here/cases.json")
for arm in ${ARMS:-with without}; do
  for i in $(seq 0 $((n - 1))); do
    q=$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))[int(sys.argv[2])]["question"])' "$here/cases.json" "$i")
    ask "$arm" "$i" "$q" &
    (( (i + 1) % 4 == 0 )) && wait
  done
  wait
done
python3 -I "$here/grade.py" "$here/cases.json" "$out"
