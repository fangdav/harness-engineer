"""Size of the problem (proposal experiment 2), measured on this laptop. Counts only: no prompt,
command or fingerprint text is printed or stored (rule 2).

Part 1 runs the product's own detector (`harness signals`) over the laptop's Claude Code
transcripts, one call per repository (worktrees of a repo are grouped with it; temp folders and
scratch repos are left out). Part 2 reads the fast lane's run log.

Usage: python3 -I evals/problem-size/run.py   # writes evals/results/<date>-problem-size.json
"""
import collections
import datetime
import glob
import json
import os
import re
import statistics
import subprocess

ROOT = os.path.expanduser("~/.claude/projects")
RUNS = os.path.expanduser("~/.harness/logs/runs.jsonl")
LEFT_OUT = r"private-tmp|-tmp-|^-tmp|scratch|harness-demo|-var-folders"


def signals():
    groups = collections.defaultdict(list)
    left_out = 0
    for folder in glob.glob(f"{ROOT}/*"):
        name = os.path.basename(folder)
        files = [f for f in glob.glob(f"{folder}/*.jsonl") if os.path.getsize(f) > 0]
        if re.search(LEFT_OUT, name):
            left_out += len(files)
            continue
        groups[re.split(r"--claude-worktrees|--worktrees|-worktrees-", name)[0]] += files
    groups = {k: v for k, v in groups.items() if v}
    files = [f for v in groups.values() for f in v]
    days = sorted(datetime.date.fromtimestamp(os.path.getmtime(f)).isoformat() for f in files)
    sizes = [os.path.getsize(f) for f in files]
    kinds = collections.defaultdict(collections.Counter)
    per_repo = []
    for fs in groups.values():
        done = subprocess.run(["harness", "signals", *fs], capture_output=True, text=True, cwd="/tmp", timeout=900, check=True)
        counts = json.loads(done.stdout)
        per_repo.append({"sessions": counts["sessions"], "candidates": counts["candidates"]})
        for kind, fields in counts["by_kind"].items():
            kinds[kind].update(fields)
    per_repo.sort(key=lambda r: -r["sessions"])
    return {
        "repositories": len(groups),
        "sessions": len(files),
        "left_out_temp_or_scratch_sessions": left_out,
        "oldest": days[0],
        "newest": days[-1],
        "raw_bytes_total": sum(sizes),
        "raw_bytes_median": int(statistics.median(sizes)),
        "by_kind": {k: dict(v) for k, v in kinds.items()},
        # A candidate here is a fingerprint seen in 2 or more sessions of one repository at any
        # time, with a rediscovered fact or a user correction among them (no 14-day window).
        "candidates": sum(r["candidates"] for r in per_repo),
        "per_repository": per_repo,
    }


def fast_lane():
    rows = [json.loads(line) for line in open(RUNS, encoding="utf-8") if line.strip()]
    keys = sorted({k for r in rows for k in r})
    return {"runs": len(rows), "fields": keys, "rows": rows}


def main():
    out = {"date": datetime.date.today().isoformat(), "signals": signals()}
    lane = fast_lane()
    print("run log fields:", lane["fields"])
    out["fast_lane_runs"] = lane["runs"]
    path = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "results",
                        f"{out['date']}-problem-size.json")
    json.dump(out, open(path, "w", encoding="utf-8"), indent=1)
    print(json.dumps(out["signals"], indent=1))


if __name__ == "__main__":
    main()
