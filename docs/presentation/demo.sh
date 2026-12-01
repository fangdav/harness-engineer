#!/usr/bin/env bash
# Live demo for the final presentation (about 1 minute). Run:  bash ~/Downloads/harness-demo.sh
# Press Enter between steps. DEMO_AUTO=1 runs straight through (used to record the backup).
set -uo pipefail
repo="$HOME/harness-demo"
if [ ! -f "$repo/.harness/config.toml" ]; then
  mkdir -p "$repo" && cd "$repo" && git init -q && harness init --project fight-stack > /dev/null
  git add .harness && git commit -q -m "harness project"
fi
cd "$repo"
[ -n "${HARNESS_API_KEY:-}" ] || { echo "open a new terminal first (HARNESS_API_KEY is not set)"; exit 1; }
name="demo-refund-window-$(date +%H%M%S)"
step() { printf '\n\033[1;36m▶ %s\033[0m\n' "$1"; [ -n "${DEMO_AUTO:-}" ] || read -r _; }

step "1. Claude Code learns a fact and files it in team memory"
claude -p "Save this to team memory with memory_write, project \"fight-stack\", name \"$name\", type \"project\": customers can get their money back for 14 days after a purchase, and after that only store credit. Write a one-sentence description. Then reply with one line: SAVED <name>." \
  --allowedTools "mcp__harness__memory_write,mcp__harness__memory_search" --output-format text | grep -m1 SAVED

step "2. A different agent, Codex, in a brand-new session, is asked in different words"
codex exec --dangerously-bypass-hook-trust -c 'approval_policy="never"' \
  "Search team memory (project \"fight-stack\") to answer in one sentence, and name the memory you used: a buyer wants a refund three weeks after paying. What can we offer?" 2>&1 \
  | grep -E '^mcp: harness.*completed|store credit' | grep -v '^Search team memory' | awk '!seen[$0]++' | tail -3

step "3. The same search from the terminal"
harness search "buyer wants a refund three weeks after paying" --project fight-stack | grep -m1 "$name"
