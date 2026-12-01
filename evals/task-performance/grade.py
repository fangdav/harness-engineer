"""Grade task performance: run each task's hidden check inside the agent's working folder."""
import json
import pathlib
import re
import statistics
import subprocess
import sys

tasks = json.load(open(sys.argv[1]))
out = pathlib.Path(sys.argv[2])
result = {}
for arm in ("with", "without"):
    rows = []
    for task in tasks:
        for run in sorted(out.glob(f"{arm}/{task['id']}-*")):
            ok = subprocess.run([sys.executable, "-I", "-c", "import sys; sys.path.insert(0, '.'); " + task["check"]],
                                cwd=run, capture_output=True, timeout=30).returncode == 0
            log = (run / "codex.log").read_text(errors="replace")
            tokens = re.findall(r"tokens used\s*\n\s*([\d,]+)", log)
            rows.append({"task": task["id"], "pass": ok,
                         "seconds": int((run / "seconds").read_text()) if (run / "seconds").exists() else None,
                         "tokens": int(tokens[-1].replace(",", "")) if tokens else None,
                         "memory_calls": len(re.findall(r"^mcp: harness/\S+ started", log, re.M))})
    if not rows:
        continue
    by_task = {t["id"]: f"{sum(r['pass'] for r in rows if r['task'] == t['id'])}/{sum(r['task'] == t['id'] for r in rows)}" for t in tasks}
    med = lambda k: statistics.median([r[k] for r in rows if r[k] is not None] or [0])
    result[arm] = {"passed": sum(r["pass"] for r in rows), "runs": len(rows), "by_task": by_task,
                   "median_seconds": med("seconds"), "median_tokens": med("tokens"),
                   "memory_calls": sum(r["memory_calls"] for r in rows)}
    print(f"{arm:8s} memory: {result[arm]['passed']}/{len(rows)} tasks passed  {by_task}  "
          f"median {result[arm]['median_seconds']}s, {result[arm]['median_tokens']} tokens")
(out / "result.json").write_text(json.dumps(result, indent=2))
