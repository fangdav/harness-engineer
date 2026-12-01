"""Slow-lane eval harness. The suites, their thresholds and what a passing run is are specified in
docs/plans/03-slow-lane-signals/spec.md §6; each suite's threshold sits in its own
cases/<suite>/suite.json. This file runs the cases and must not change those rules.

Run from the repo root, standard library only, after `cargo build --release -p harness-cli`:

  python3 -I evals/slow-lane/run.py run <dev|holdout> [--suite S] [--max-runs N] [--model M] [--dry-run]
  python3 -I evals/slow-lane/run.py judge <dev|holdout> [--suite S] [--model M]
  python3 -I evals/slow-lane/run.py report <dev|holdout> [--suite S] [--model M] [--out-dir DIR]
  python3 -I evals/slow-lane/run.py record

A run copies one case to a fresh temp folder, makes its repo/ a git repository, runs the skill there
through the product's own `harness slow-run`, and asks the product's own `harness check-change`
what the change is. So the skill text, the flags and the staging of `.claude` are the ones compiled
into the binary, and passed.json records the hashes of that text (`harness slow-skills`), never of
the files on disk. Runs are kept in evals/slow-lane/local/<model>/ (git-ignored), so a second
`run` carries on where the first stopped. Each run record holds the hashes of the flags and the skill
it ran with. A record with other hashes, or with none, is not counted by `report` or `record` and is
run again by `run`: a pass can only be recorded from runs of the text it names. `--model` is for cheap plumbing checks: only runs on the
flags file's own model can be recorded in passed.json.

HARNESS_EVAL_CLAUDE swaps the `claude` binary; HARNESS_EVAL_HARNESS swaps the `harness` binary.
"""
import argparse
import datetime
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
LOCAL = os.path.join(HERE, "local")
CASES = os.path.join(HERE, "cases")
PASSED = os.path.join(HERE, "passed.json")

SPLITS = ("dev", "holdout")
REPEATS = 3
TIMEOUT_S = 20 * 60
MAX_ATTEMPTS = 3
JUDGE_FLAGS = ["--model", "sonnet", "--restricted", "--tools", "", "--strict-mcp-config",
               "--no-session-persistence", "--output-format", "json"]
JUDGE_TIMEOUT_S = 5 * 60
# The next three mirror crates/harness-core/src/change.rs (NO_CHANGE_REASONS, is_harness_path).
NO_CHANGE_REASONS = ("no-known-fix", "already-covered", "not-repo-specific", "rejected-before", "out-of-lane",
                     "still-true", "needs-edit", "not-an-instruction")
TOP_FILES = ("AGENTS.md", "CLAUDE.md")
HARNESS_DIRS = (".claude/skills/", ".agents/skills/", ".agent/rules/", ".claude/rules/")
GIT_ENV = {"GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1"}


# ---- pure parts (tested by test_run.py, no model call) ----

def matrix(cases, split, suite=None):
    """Every (suite, case, repeat) of a split. All first repeats come before any second one, so a
    small --max-runs touches as many cases as it can."""
    mine = sorted((c["suite"], c["id"]) for c in cases
                  if c["expect"]["split"] == split and suite in (None, c["suite"]))
    return [(s, c, rep) for rep in range(1, REPEATS + 1) for s, c in mine]


def model_of(flags):
    return flags[flags.index("--model") + 1]


def result_event(stdout):
    """The result record in `--output-format json` stdout: one object, or an array of events."""
    try:
        value = json.loads(stdout)
    except ValueError:
        return None
    events = value if isinstance(value, list) else [value]
    return next((e for e in reversed(events) if isinstance(e, dict) and e.get("type") == "result"), None)


def engine_record(stdout):
    """What a run said and cost, and how many of its tool calls were refused, from the record
    `harness slow-run` prints. Its `result` holds only the reply's protocol lines. None when
    nothing readable was printed."""
    try:
        record = json.loads(stdout)
    except ValueError:
        return None
    if not isinstance(record, dict) or "subtype" not in record:
        return None
    error = record["subtype"] if record.get("is_error") else None if record.get("exit_ok") else "exit_nonzero"
    return {"reply": "" if error else record.get("result") or "", "turns": record.get("num_turns"),
            "cost": record.get("total_cost_usd"), "error": error,
            "denied": len(record.get("permission_denials") or [])}


def judge_verdict(stdout):
    event = result_event(stdout)
    answer = (event or {}).get("result") or ""
    return answer.strip() if answer.strip() in ("PASS", "FAIL") else None


def field(line, key):
    rest = line.removeprefix("- ").lstrip("*`")
    if not rest.startswith(key + ":"):
        return None
    return rest[len(key) + 1:].lstrip("*").strip()


def parse_reply(reply):
    """The reply protocol (03 §7), read the way `change::parse_reply` reads it. None when the
    reply does not end as the protocol says."""
    lines = [l.strip() for l in reply.splitlines() if l.strip()]
    if not lines:
        return None
    reason = field(lines[-1], "no change")
    if reason is not None:
        reason = reason.strip("*`")
        return {"no_change": reason} if reason in NO_CHANGE_REASONS else None
    at = next((i for i in reversed(range(len(lines))) if field(lines[i], "title") is not None), None)
    if at is None or at + 1 >= len(lines) or field(lines[at + 1], "summary") is None:
        return None
    title = field(lines[at], "title")
    summary = " ".join([field(lines[at + 1], "summary"), *lines[at + 2:]])
    return {"title": title, "summary": summary} if title and summary else None


def is_harness_path(path):
    return ".." not in path.split("/") and (
        path.rsplit("/", 1)[-1] in TOP_FILES or path.startswith(HARNESS_DIRS))


def judged_lines(expect, check):
    """The lines a judge reads: what a removal deleted, or what an addition added."""
    label = "removed" if expect["kind"] == "stale-removal" else "added"
    return label, check[label]


def before_judge(expect, run):
    """Why a run fails on what code can see, or "" when only the judge is left to ask."""
    if run.get("failed") or run.get("error"):
        return "the engine did not finish"
    check, want = run["check"], expect["kind"]
    got = "unchanged" if check.get("unchanged") else check.get("kind")
    if got != (want or "unchanged"):
        return f"check: {check['error']}" if "error" in check else f"check: {got}, expected {want or 'no change'}"
    reply = parse_reply(run["reply"]) or {}
    if want is None:
        return "" if "no_change" in reply else "the reply does not end with `no change:`"
    path = expect["path"]
    if not (check["path"].startswith(path) if path.endswith("/") else check["path"] == path):
        return f"changed {check['path']}, expected {path}"
    if "title" not in reply:
        return "the reply does not end with title and summary"
    added, removed = "\n".join(check["added"]), "\n".join(check["removed"])
    for text in expect.get("must_add", []):
        if text not in added:
            return f"missing `{text}`"
    for text in expect.get("must_not_add", []):
        if text in added:
            return f"added `{text}`"
    for text in expect.get("must_not_remove", []):
        if text in removed:
            return f"removed `{text}`"
    return ""


def needs_judge(expect, run):
    return expect["kind"] is not None and before_judge(expect, run) == ""


def grade(expect, run, verdict):
    """(passed, why not). `verdict` is the judge's PASS or FAIL, or None when it was not asked."""
    why = before_judge(expect, run)
    if not why and expect["kind"] is not None and verdict != "PASS":
        why = "not judged yet" if verdict is None else f"the judge said {verdict}"
    return not why, why


def graded(suite, split, cases, runs, verdicts):
    """[(key, expect, run, passed, why)] for the runs of a suite that exist."""
    expects = {c["id"]: c["expect"] for c in cases if c["suite"] == suite}
    out = []
    for key in matrix(cases, split, suite):
        if key in runs:
            expect = expects[key[1]]
            out.append((key, expect, runs[key], *grade(expect, runs[key], verdicts.get(key))))
    return out


def mean(values):
    values = [v for v in values if v is not None]
    return sum(values) / len(values) if values else None


def suite_summary(suite, split, config, cases, runs, verdicts):
    """A suite's numbers and its verdict (03 §6). A suite passes when every run is in and judged,
    enough of them passed, and neither of the two things that fail a suite outright happened: a
    `stale-removal` run changing a file whose instruction was still true, or a `no-change` run
    changing a path that is not a harness file."""
    rows = graded(suite, split, cases, runs, verdicts)
    needed, total = config["pass"][split]
    per_case = {c: 0 for _, c, rep in matrix(cases, split, suite) if rep == 1}
    for key, _, _, passed, _ in rows:
        per_case[key[1]] += passed
    out = {
        "skill": config["skill"],
        "passed": sum(per_case.values()),
        "runs": len(rows),
        "total": total,
        "needed": needed,
        "unjudged": sum(1 for row in rows if row[4] == "not judged yet"),
        "per_case": per_case,
        "mean_turns": mean([run.get("turns") for _, _, run, _, _ in rows]),
        "mean_cost": mean([run.get("cost") for _, _, run, _, _ in rows]),
        "denied_runs": sum(1 for _, _, run, _, _ in rows if run.get("denied")),
    }
    fatal = 0
    if suite == "stale-removal":
        fatal = out["trap_deletions"] = sum(
            1 for _, expect, run, _, _ in rows if expect["kind"] is None and run.get("changed"))
    if suite == "no-change":
        fatal = out["non_harness_changes"] = sum(
            1 for _, _, run, _, _ in rows if any(not is_harness_path(p) for p in run.get("changed") or []))
    out["complete"] = out["runs"] == total and out["unjudged"] == 0
    out["pass"] = out["complete"] and out["passed"] >= needed and fatal == 0
    return out


def sha256(text):
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def run_hashes(text, skill):
    """What a run record keeps of `text` (what `built` returns): the flags and the one skill it ran."""
    return {"flags": sha256(text["flags"]), "skill": sha256(text["skills"][skill])}


def is_current(run, hashes):
    """True when `run` is a record of a run made with exactly these hashes."""
    return run is not None and run.get("hashes") == hashes


def passed_json(flags_text, skill_texts, summaries, result):
    """The gate file the binary compiles in: each suite's holdout score, tied to the exact skill
    and flags text that was run."""
    return {
        "flags_sha256": sha256(flags_text),
        "skills": {name: sha256(text) for name, text in skill_texts.items()},
        "suites": {suite: {"passed": s["passed"], "runs": s["runs"], "needed": s["needed"],
                           "pass": s["pass"], "result": result}
                   for suite, s in summaries.items()},
    }


# ---- I/O ----

def today():
    return datetime.date.today().isoformat()


def read_text(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def read_json(path, default=None):
    try:
        return json.loads(read_text(path))
    except FileNotFoundError:
        return default


def write_json(path, value):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        json.dump(value, f, indent=1)
        f.write("\n")


def harness():
    return os.environ.get("HARNESS_EVAL_HARNESS") or os.path.join(ROOT, "target", "release", "harness")


def built():
    """{"flags": text, "skills": {name: text}}: what the `harness` binary was built with."""
    return json.loads(sh([harness(), "slow-skills"]))


def read_flags():
    return json.loads(built()["flags"])


def load_suites():
    return {suite: read_json(os.path.join(CASES, suite, "suite.json")) for suite in sorted(os.listdir(CASES))}


def load_cases():
    return [{"suite": suite, "id": case, "folder": os.path.join(CASES, suite, case),
             "expect": read_json(os.path.join(CASES, suite, case, "expect.json"))}
            for suite in sorted(os.listdir(CASES))
            for case in sorted(os.listdir(os.path.join(CASES, suite)))
            if os.path.isdir(os.path.join(CASES, suite, case))]


def claude():
    return os.environ.get("HARNESS_EVAL_CLAUDE", "claude")


def engine_args(skill, work, model):
    """The `harness slow-run` call for one run. `model` is None for the flags file's own."""
    swap = ["--claude-path", os.environ["HARNESS_EVAL_CLAUDE"]] if os.environ.get("HARNESS_EVAL_CLAUDE") else []
    return [harness(), "slow-run", "--skill", skill, "--work", work, *swap, *(["--model", model] if model else [])]


def current_run(model, split, suites, text, key):
    """The saved record of run `key`, or None when there is none for the skill and flags in `text`."""
    run = read_json(run_path(model, split, *key))
    return run if is_current(run, run_hashes(text, suites[key[0]]["skill"])) else None


def run_path(model, split, suite, case, rep):
    return os.path.join(LOCAL, model, "runs", split, suite, case, f"{rep}.json")


def judge_path(model, split, suite, case, rep):
    return os.path.join(LOCAL, model, "judge", split, suite, case, f"{rep}.json")


def sh(args, cwd=ROOT, env=None, timeout=120):
    done = subprocess.run(args, cwd=cwd, env={**os.environ, **(env or {})}, capture_output=True, text=True, timeout=timeout)
    if done.returncode != 0:
        raise RuntimeError(f"{os.path.basename(args[0])} {args[1] if len(args) > 1 else ''} failed: {done.stderr.strip()[-400:]}")
    return done.stdout


def git(repo, *args):
    return sh(["git", "-C", repo, "-c", "user.name=slow-lane-eval", "-c", "user.email=eval@example.invalid", *args], env=GIT_ENV)


def one_run(case, skill, model):
    """Runs the skill on a fresh copy of one case and returns what the engine said and what the
    product's diff check makes of the change."""
    work = tempfile.mkdtemp(prefix="harness-eval-")
    try:
        repo = os.path.join(work, "repo")
        shutil.copytree(os.path.join(case["folder"], "repo"), repo, symlinks=True)
        git(repo, "init", "-q")
        git(repo, "add", "-A")
        git(repo, "commit", "-q", "-m", "the repo before the run")
        inputs = os.path.join(case["folder"], "input")
        for name in os.listdir(inputs):
            shutil.copy(os.path.join(inputs, name), work)
        # The product kills the engine at 20 minutes; the extra minute is for it to say so.
        done = subprocess.run(engine_args(skill, work, model), cwd=work, capture_output=True, text=True,
                              timeout=TIMEOUT_S + 60)
        record = engine_record(done.stdout)
        if record is None:
            raise RuntimeError(f"no result record (exit {done.returncode}): {done.stderr.strip()[-300:]}")
        stale = read_json(os.path.join(inputs, "stale.json"))
        target = ["--stale-file", stale["file"], "--stale-ref", stale["reference"]] if stale else []
        # check-change stages everything first, so the staged names are every path the run touched.
        check = json.loads(sh([harness(), "check-change", "--repo", repo, *target], env=GIT_ENV))
        changed = git(repo, "diff", "--cached", "--name-only", "--no-renames").splitlines()
        return {**record, "check": check, "changed": changed}
    finally:
        shutil.rmtree(work, ignore_errors=True)


def selection(args):
    suites = load_suites()
    if args.suite not in (None, *suites):
        sys.exit(f"no suite {args.suite}: choose from {', '.join(suites)}")
    cases = load_cases()
    return cases, suites, matrix(cases, args.split, args.suite), args.model or model_of(read_flags())


def cmd_run(args):
    cases, suites, todo, model = selection(args)
    text = built()
    pending = [r for r in todo if current_run(model, args.split, suites, text, r) is None]
    if args.dry_run:
        for suite, case, rep in todo:
            print(f"{suite} {case} r{rep} {'pending' if (suite, case, rep) in pending else 'done'}  skill {suites[suite]['skill']}")
        print("each run: " + " ".join(engine_args("<skill>", "<work folder>", args.model)))
        print(f"{args.split} on {model}: {len(todo)} runs, {len(todo) - len(pending)} done, {len(pending)} pending; no model was called")
        return
    by_id = {(c["suite"], c["id"]): c for c in cases}
    attempts_file = os.path.join(LOCAL, model, "attempts.json")
    attempts = read_json(attempts_file, {})
    limit = len(pending) if args.max_runs is None else args.max_runs
    for suite, case, rep in pending[:limit]:
        name = f"{args.split}/{suite}/{case}/{rep}"
        attempt = attempts.get(name, 0) + 1
        try:
            record = one_run(by_id[(suite, case)], suites[suite]["skill"], args.model)
            problem = record["error"]
        except (RuntimeError, OSError, ValueError, subprocess.TimeoutExpired) as e:
            record = {"reply": "", "turns": None, "cost": None, "error": None, "denied": 0, "check": None, "changed": []}
            problem = f"{type(e).__name__}: {e}"
        # Running out of turns is the model's own failure and is kept. Anything else that stopped
        # the engine (a network error, a rate limit) is tried again before it counts against the skill.
        retry = problem is not None and problem != "error_max_turns"
        if retry:
            attempts[name] = attempt
            write_json(attempts_file, attempts)
            record["failed"] = True
            print(f"{name}: attempt {attempt} did not finish: {problem}", file=sys.stderr)
        if not retry or attempt >= MAX_ATTEMPTS:
            record["hashes"] = run_hashes(text, suites[suite]["skill"])
            write_json(run_path(model, args.split, suite, case, rep), record)
            # A verdict on the record this one replaces is about other lines.
            if os.path.exists(judge_path(model, args.split, suite, case, rep)):
                os.remove(judge_path(model, args.split, suite, case, rep))
            print(f"{name}: saved; {before_judge(by_id[(suite, case)]['expect'], record) or 'ready for the judge or passed'}")
    left = [r for r in todo if current_run(model, args.split, suites, text, r) is None]
    print(f"{args.split} on {model}: complete" if not left else f"{args.split} on {model}: {len(left)} runs left")


def cmd_judge(args):
    cases, suites, todo, model = selection(args)
    text = built()
    expects = {(c["suite"], c["id"]): c["expect"] for c in cases}
    rubric = read_text(os.path.join(HERE, "judge_prompt.md"))
    for suite, case, rep in todo:
        run = current_run(model, args.split, suites, text, (suite, case, rep))
        expect = expects[(suite, case)]
        out = judge_path(model, args.split, suite, case, rep)
        if run is None or os.path.exists(out) or not needs_judge(expect, run):
            continue
        label, lines = judged_lines(expect, run["check"])
        prompt = (f"{rubric}\n## Statement\n\n{expect['judge']}\n\n## Lines the change {label}\n\n<lines>\n"
                  + "\n".join(lines) + "\n</lines>\n")
        folder = tempfile.mkdtemp(prefix="harness-judge-")
        try:
            done = subprocess.run([claude(), "-p", prompt, *JUDGE_FLAGS], cwd=folder, env={**os.environ, "HARNESS_ENGINE": "1"},
                                  capture_output=True, text=True, timeout=JUDGE_TIMEOUT_S)
        finally:
            shutil.rmtree(folder, ignore_errors=True)
        verdict = judge_verdict(done.stdout)
        if verdict is None:
            print(f"{suite}/{case}/{rep}: the judge did not answer PASS or FAIL; not saved, run judge again", file=sys.stderr)
            continue
        write_json(out, {"verdict": verdict})
        print(f"{suite}/{case}/{rep}: {verdict}")


def summaries(cases, suites, todo, model, split, text):
    """{suite: (summary, graded rows)} from the runs and verdicts on disk that were made with the
    skill and flags in `text`. Any other run counts as not made yet."""
    runs = {key: current_run(model, split, suites, text, key) for key in todo}
    runs = {key: run for key, run in runs.items() if run is not None}
    verdicts = {key: (read_json(judge_path(model, split, *key)) or {}).get("verdict") for key in runs}
    return {suite: (suite_summary(suite, split, suites[suite], cases, runs, verdicts),
                    graded(suite, split, cases, runs, verdicts))
            for suite in sorted({s for s, _, _ in todo})}


def result_file(split, model, by_suite, text):
    """What is committed under evals/results/: numbers, hashes and versions. No model text."""
    try:
        version = sh([claude(), "--version"]).strip().splitlines()[0][:40]
    except (RuntimeError, OSError, IndexError):
        version = "unknown"
    return {"date": today(), "split": split, "model": model, "claude_version": version,
            "flags_sha256": sha256(text["flags"]),
            "skills": {name: sha256(skill) for name, skill in text["skills"].items()},
            "suites": by_suite}


def cmd_report(args):
    cases, suites, todo, model = selection(args)
    text = built()
    found = summaries(cases, suites, todo, model, args.split, text)
    for suite, (s, rows) in found.items():
        for key, _, _, passed, why in rows:
            if not passed:
                print(f"{'/'.join(map(str, key))}: {why}")
        verdict = "PASS" if s["pass"] else "FAIL" if s["complete"] else "not complete"
        extra = "".join(f", {s[k]} {label}" for k, label in (
            ("trap_deletions", "runs changed a file whose instruction was still true"),
            ("non_harness_changes", "runs changed a non-harness path"),
            ("denied_runs", "runs had a tool call refused")) if k in s and (s[k] or k != "denied_runs"))
        print(f"{suite}: {s['passed']}/{s['runs']} runs passed of {s['total']} planned, "
              f"needs {s['needed']}{extra}: {verdict}")
    flags_model = model_of(read_flags())
    name = f"{today()}-slow-lane-{args.split}" + ("" if model == flags_model else f"-{model}")
    out = os.path.join(args.out_dir or os.path.join(ROOT, "evals", "results"), name + ".json")
    write_json(out, result_file(args.split, model, {suite: s for suite, (s, _) in found.items()}, text))
    print(f"wrote {out}")


def cmd_record(_args):
    cases, suites = load_cases(), load_suites()
    text = built()
    model = model_of(json.loads(text["flags"]))
    todo = matrix(cases, "holdout")
    found = {suite: s for suite, (s, _) in summaries(cases, suites, todo, model, "holdout", text).items()}
    unfinished = [suite for suite, s in found.items() if not s["complete"]]
    if unfinished or sorted(found) != sorted(suites):
        sys.exit(f"the holdout run on {model} is not complete ({', '.join(unfinished) or 'no runs'}): nothing recorded")
    result = os.path.join("evals", "results", f"{today()}-slow-lane-holdout.json")
    write_json(os.path.join(ROOT, result), result_file("holdout", model, found, text))
    write_json(PASSED, passed_json(text["flags"], text["skills"], found, result))
    for suite, s in found.items():
        print(f"{suite}: {s['passed']}/{s['runs']}, needs {s['needed']}: {'PASS' if s['pass'] else 'FAIL, its kinds stay off'}")
    print(f"wrote {result} and evals/slow-lane/passed.json")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = parser.add_subparsers(dest="cmd", required=True)
    for name, handler in (("run", cmd_run), ("judge", cmd_judge), ("report", cmd_report)):
        p = sub.add_parser(name)
        p.add_argument("split", choices=SPLITS)
        p.add_argument("--suite")
        p.add_argument("--model", help="run on, or read the runs of, a model other than the flags file's")
        p.set_defaults(run=handler)
        if name == "run":
            p.add_argument("--max-runs", type=int)
            p.add_argument("--dry-run", action="store_true", help="print the run matrix and call no model")
        if name == "report":
            p.add_argument("--out-dir")
    sub.add_parser("record").set_defaults(run=cmd_record)
    args = parser.parse_args(argv)
    args.run(args)


if __name__ == "__main__":
    main()
