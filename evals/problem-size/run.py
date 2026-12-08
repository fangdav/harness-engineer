"""Size of the problem (proposal experiment 2), measured on this laptop. Counts only: no prompt,
command or fingerprint text is printed or stored (rule 2).

Part 1 runs the product's own detector (`harness signals`) over the laptop's Claude Code
transcripts, one call per repository (worktrees of a repo are grouped with it; temp folders and
scratch repos are left out). Part 2 reads the fast lane's run log.

Usage: python3 -I evals/problem-size/run.py   # writes evals/results/<date>-problem-size.json
       python3 -I evals/problem-size/run.py --runs 2026-12-01 2026-12-02
                                              # writes evals/results/<date>-fast-lane-runs.json
"""
import collections
import datetime
import glob
import json
import os
import re
import statistics
import subprocess
import sys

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


def runs_summary(rows, days):
    """What the report says about the fast lane's runs on `days`. Numbers and project slugs only."""
    rows = [r for r in rows if r["at"][:10] in days]
    share = [100 * r["condensed_bytes"] / r["raw_bytes"] for r in rows]
    cost = [r.get("total_cost_usd") or 0 for r in rows]
    dearest = max(rows, key=lambda r: r.get("total_cost_usd") or 0)
    return {
        "days": days,
        "runs": len(rows),
        "runs_by_project": dict(collections.Counter(r["project"] for r in rows)),
        "condensed_percent_of_raw": {"median": round(statistics.median(share), 2),
                                     "min": round(min(share), 2), "max": round(max(share), 2)},
        "duration_seconds_median": round(statistics.median(r["duration_ms"] for r in rows) / 1000, 1),
        "turns_median": statistics.median(r["num_turns"] for r in rows),
        "cost_usd": {"median": round(statistics.median(cost), 3), "total": round(sum(cost), 2),
                     "dearest_run": round(max(cost), 2), "dearest_run_raw_bytes": dearest["raw_bytes"]},
        "memories_filed": sum(line.startswith("filed:") for r in rows
                              for line in (r.get("result") or "").split("\n")),
    }


def write(name, out):
    path = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "results",
                        f"{out['date']}-{name}.json")
    json.dump(out, open(path, "w", encoding="utf-8"), indent=1)


def main():
    today = datetime.date.today().isoformat()
    if sys.argv[1:2] == ["--runs"]:
        out = {"date": today, **runs_summary(fast_lane()["rows"], sys.argv[2:])}
        write("fast-lane-runs", out)
        print(json.dumps(out, indent=1))
        return
    out = {"date": today, "signals": signals()}
    lane = fast_lane()
    print("run log fields:", lane["fields"])
    out["fast_lane_runs"] = lane["runs"]
    write("problem-size", out)
    print(json.dumps(out["signals"], indent=1))


if __name__ == "__main__":
    main()
