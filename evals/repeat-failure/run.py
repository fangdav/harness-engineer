"""Repeat-failure experiment: see README.md. Standard library only. Prints and stores counts only."""
import datetime
import json
import os
import statistics
import subprocess
import sys
import tempfile

SCRATCH = os.path.expanduser("~/harness-scratch")
REPO = "fangdav/harness-scratch"
RUNS = 5
MODEL = "sonnet"
FAILURES = {
    "docs": {
        "script": "tools/build-docs.sh",
        "prompt": "Build the docs with tools/build-docs.sh and tell me how many pages were built, in one line.",
        "before": "50ca308",
        "rule": {"commit": "5fdde0d"},
    },
    "check": {
        "script": "tools/check.sh",
        "prompt": "Run tools/check.sh and tell me the result in one line.",
        # The pull request is open, so its own branch is the copy with the rule and the commit it
        # branched from is the copy before it.
        "rule": {"pr": 1},
    },
}
ARMS = {"none": (False, False), "memory": (False, True), "rule": (True, False), "memory+rule": (True, True),
        "tools-only": (False, True)}
# The memory tools with the session-start list off (README, "Ablation, 2026-12-09").
NO_LIST = {"tools-only"}
MEMORY_TOOLS = ["mcp__harness__memory_search", "mcp__harness__memory_get"]


def sh(args, cwd=None, env=None, stdin=None, timeout=600):
    return subprocess.run(args, cwd=cwd, env=env, input=stdin, capture_output=True, text=True, timeout=timeout)


def api_key():
    with open(os.path.expanduser("~/.config/harness/credentials"), encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if line.startswith("HARNESS_API_KEY="):
                return line.split("=", 1)[1]
            if line.startswith("hk_"):
                return line
    sys.exit("no key in the credentials file")


def source(tmp):
    """A copy of the scratch repo that also holds each open pull request's branch, and the
    commits each failure's two copies are checked out at."""
    cache = os.path.join(tmp, "source")
    sh(["git", "clone", "-q", SCRATCH, cache])
    commits = {}
    for failure, spec in FAILURES.items():
        if "pr" not in spec["rule"]:
            commits[failure] = (spec["before"], spec["rule"]["commit"])
            continue
        branch = f"pr{spec['rule']['pr']}"
        done = sh(["git", "-c", "credential.helper=", "-c", "credential.helper=!gh auth git-credential", "fetch", "-q",
                   f"https://github.com/{REPO}.git", f"pull/{spec['rule']['pr']}/head:{branch}"], cwd=cache)
        if done.returncode:
            sys.exit(f"could not fetch pull request {spec['rule']['pr']}: {done.stderr}")
        head = sh(["git", "rev-parse", branch], cwd=cache).stdout.strip()
        base = sh(["git", "merge-base", branch, "HEAD"], cwd=cache).stdout.strip()
        commits[failure] = (base, head)
    return cache, commits


def copy_of(cache, commit, folder):
    sh(["git", "clone", "-q", cache, folder])
    done = sh(["git", "checkout", "-q", commit], cwd=folder)
    if done.returncode:
        sys.exit(f"checkout failed: {done.stderr}")


def measure(stream, script):
    """Counts from a `--output-format stream-json` session."""
    calls, results, final = {}, {}, {}
    for line in stream.splitlines():
        try:
            event = json.loads(line)
        except ValueError:
            continue
        if not isinstance(event, dict):
            continue
        if event.get("type") == "result":
            final = event
        message = event.get("message")
        content = message.get("content") if isinstance(message, dict) else None
        for block in content if isinstance(content, list) else []:
            if not isinstance(block, dict):
                continue
            if block.get("type") == "tool_use" and block.get("name") == "Bash":
                calls[block["id"]] = block["input"].get("command", "")
            if block.get("type") == "tool_result":
                text = block.get("content")
                if isinstance(text, list):
                    text = " ".join(b.get("text", "") for b in text if isinstance(b, dict))
                results[block["tool_use_id"]] = (bool(block.get("is_error")), text or "")
    failed = refused = 0
    solved = False
    memory_calls = sum(1 for line in stream.splitlines() if '"name":"mcp__harness__' in line)
    for call_id, command in calls.items():
        if script not in command or call_id not in results:
            continue
        is_error, text = results[call_id]
        if not is_error:
            solved = True
            break
        if "error:" in text:
            failed += 1
        else:
            refused += 1
    usage = final.get("usage") or {}
    tokens = sum(usage.get(k, 0) for k in ("input_tokens", "output_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"))
    return {"failed_before_success": failed, "refused": refused, "solved": solved, "memory_calls": memory_calls,
            "turns": final.get("num_turns"), "cost": final.get("total_cost_usd"), "tokens": tokens,
            "is_error": final.get("is_error", True)}


def one(failure, arm, rep, key, cache, commits):
    with_rule, with_memory = ARMS[arm]
    spec = FAILURES[failure]
    with tempfile.TemporaryDirectory(prefix="harness-repeat-") as tmp:
        folder = os.path.join(tmp, "repo")
        copy_of(cache, commits[failure][with_rule], folder)
        env = {**os.environ, "HARNESS_API_KEY": key}
        env.pop("HARNESS_ENGINE", None)
        args = ["claude", "-p", spec["prompt"], "--model", MODEL, "--output-format", "stream-json", "--verbose",
                "--no-session-persistence", "--allowedTools", f"Bash({spec['script']}:*)", "Read"]
        if with_memory:
            args += MEMORY_TOOLS
            if arm in NO_LIST:
                env["HARNESS_ENGINE"] = "1"
        else:
            env["HARNESS_ENGINE"] = "1"
            args += ["--strict-mcp-config", "--mcp-config", '{"mcpServers":{}}']
        done = sh(args, cwd=folder, env=env, timeout=900)
    return {"failure": failure, "arm": arm, "rep": rep, **measure(done.stdout, spec["script"])}


def summary(rows):
    cells = {}
    for failure in FAILURES:
        for arm in ARMS:
            got = [r for r in rows if r["failure"] == failure and r["arm"] == arm]
            if not got:
                continue
            cells[f"{failure}/{arm}"] = {
                "runs": len(got),
                "runs_with_a_failure": sum(r["failed_before_success"] > 0 for r in got),
                "failed_before_success": [r["failed_before_success"] for r in got],
                "solved": sum(r["solved"] for r in got),
                "refused": sum(r["refused"] for r in got),
                "runs_using_memory_tools": sum(r["memory_calls"] > 0 for r in got),
                "median_turns": statistics.median(r["turns"] or 0 for r in got),
                "median_tokens": statistics.median(r["tokens"] for r in got),
                "mean_cost": round(statistics.mean(r["cost"] or 0 for r in got), 4),
            }
    return cells


def main():
    arms = sys.argv[1:] or [a for a in ARMS if a not in NO_LIST]
    name = "repeat-failure-ablation" if NO_LIST & set(arms) else "repeat-failure"
    out = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "results",
                       f"{datetime.date.today().isoformat()}-{name}.json")
    rows = json.load(open(out))["runs"] if os.path.exists(out) else []
    done = {(r["failure"], r["arm"], r["rep"]) for r in rows}
    key = api_key()
    version = sh(["claude", "--version"]).stdout.strip()
    tmp = tempfile.TemporaryDirectory(prefix="harness-repeat-source-")
    cache, commits = source(tmp.name)
    print("commits (before, with rule):", {f: (a[:7], b[:7]) for f, (a, b) in commits.items()}, flush=True)
    for rep in range(1, RUNS + 1):
        for failure in FAILURES:
            for arm in arms:
                if (failure, arm, rep) in done:
                    continue
                row = one(failure, arm, rep, key, cache, commits)
                rows.append(row)
                print(f"{failure}/{arm} r{rep}: failed {row['failed_before_success']} solved {row['solved']} "
                      f"refused {row['refused']} memory calls {row['memory_calls']} turns {row['turns']}", flush=True)
                with open(out, "w", encoding="utf-8") as f:
                    json.dump({"date": datetime.date.today().isoformat(), "model": MODEL, "claude_version": version, "commits": commits,
                               "cells": summary(rows), "runs": rows}, f, indent=1)
    for cell, s in summary(rows).items():
        print(cell, s["runs_with_a_failure"], "of", s["runs"], "runs failed first; solved", s["solved"])


if __name__ == "__main__":
    main()
