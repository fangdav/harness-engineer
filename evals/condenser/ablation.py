"""Condenser ablation harness. The study is specified in
docs/plans/02-laptop-app-fast-lane/condenser-ablation.md; this file builds it and must not change
its arms, datasets, metrics or decision rule.

Run from the repo root, standard library only:

  python3 -I evals/condenser/ablation.py server
  python3 -I evals/condenser/ablation.py sizes
  python3 -I evals/condenser/ablation.py run <synthetic|dev|holdout> [--max-runs N] [--dry-run]
  python3 -I evals/condenser/ablation.py judge <dev|holdout>
  python3 -I evals/condenser/ablation.py spot-check <dev|holdout>
  python3 -I evals/condenser/ablation.py report [--out-dir DIR]

Everything about real sessions stays in evals/condenser/local/ (git-ignored). The report holds
per-arm numbers only.
"""
import argparse
import datetime
import json
import os
import random
import re
import secrets
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
LOCAL = os.path.join(HERE, "local")
CASES = os.path.join(HERE, "cases")
HARNESS = os.path.join(ROOT, "target", "release", "harness")
HARNESS_SERVER = os.path.join(ROOT, "target", "release", "harness-server")

ARMS = {
    "a0": [],
    "a1": ["--queue"],
    "a2": ["--thinking", "full"],
    "a3": ["--ok-output", "500"],
    "a4": ["--queue", "--thinking", "full", "--ok-output", "500"],
    "a5": ["--queue", "--thinking", "full", "--ok-output", "2000"],
}
SEED = 20261202
SERVER = "http://localhost:8787"
DB = "postgres://harness:harness@localhost:5433/harness"
USER = "ablation"
REPEATS = {"synthetic": 1, "dev": 2, "holdout": 1}
MAX_ATTEMPTS = 3
REPOS = ["prediction-market", "fight-model"]
PER_REPO = 8
MIN_PROMPTS = 3
MAX_A5_BYTES = 600_000
INVISIBLE_TO_A0 = ["L-queue", "L-think", "L-ok-near", "L-ok-far"]
GATE_RECALL = 0.8
# The fast-lane prompt files at most this many memories per session file (fast_lane_prompt.md).
SESSION_CAP = 5
RECALL_MARGIN = 0.05
PRECISION_MARGIN = 0.05
JUDGE_SCHEMA = {
    "type": "object",
    "properties": {"labels": {"type": "array", "items": {
        "type": "object",
        "properties": {"n": {"type": "integer"}, "useful": {"type": "boolean"}, "fact": {"type": "integer"}},
        "required": ["n", "useful", "fact"],
    }}},
    "required": ["labels"],
}


# ---- pure parts (tested by test_ablation.py, no model call) ----

def matrix(set_name, case_ids):
    """Every (arm, case, repeat) of a set, in the fixed shuffled order."""
    runs = [(arm, case, rep) for arm in ARMS for case in sorted(case_ids)
            for rep in range(1, REPEATS[set_name] + 1)]
    random.Random(SEED).shuffle(runs)
    return runs


def filed(memories):
    """The memories a run filed itself (a seed memory has source `import`)."""
    return [m for m in memories if m.get("source") == "engine"]


def found(token, memories):
    """Synthetic ground truth: a lesson is found when a filed memory contains its token."""
    pattern = re.compile(re.escape(token), re.IGNORECASE)
    return any(pattern.search(m.get(field) or "") for m in filed(memories)
               for field in ("name", "description", "body"))


def grade_synthetic(runs, expected):
    """runs: result records. expected: {case: expected.json}. Per arm: recall per lesson kind,
    seeded L-talk filed again, failures, and the gate's count. The gate counts, per run, the
    lessons the arm can see, leaving out a seeded L-talk (filing it again is the duplicate the
    seed tests for) and never asking for more than the prompt's cap of 5 memories a session."""
    out = {}
    for arm in ARMS:
        mine = [r for r in runs if r["arm"] == arm]
        kinds, visible_found, visible_planted, refiled, seeded = {}, 0, 0, 0, 0
        for r in mine:
            case = expected[r["case"]]
            to_find = hits = 0
            for lesson in case["lessons"]:
                hit = found(lesson["token"], r["memories"])
                tally = kinds.setdefault(lesson["kind"], [0, 0])
                tally[0] += hit
                tally[1] += 1
                if case["seed"] and lesson["kind"] == "L-talk":
                    seeded += 1
                    refiled += hit
                elif arm in lesson["arms"]:
                    hits += hit
                    to_find += 1
            target = min(to_find, SESSION_CAP)
            visible_found += min(hits, target)
            visible_planted += target
        out[arm] = {
            "runs": len(mine),
            "failures": sum(1 for r in mine if r["failed"]),
            "recall_by_kind": {k: {"found": f, "planted": p} for k, (f, p) in sorted(kinds.items())},
            "visible_found": visible_found,
            "visible_planted": visible_planted,
            "seeded_runs": seeded,
            "seeded_talk_filed_again": refiled,
        }
    return out


def synthetic_gate(graded, runs_expected):
    """Decision rule step 1. Each arm must find at least 80% of the lessons it can see (as
    `grade_synthetic` counts them), and A0 must find none of the four kinds only other arms can
    see. An arm with missing runs fails."""
    verdict = {}
    for arm, g in graded.items():
        reasons = []
        if g["runs"] < runs_expected:
            reasons.append(f"{g['runs']} of {runs_expected} runs")
        if g["visible_planted"] == 0 or g["visible_found"] / g["visible_planted"] < GATE_RECALL:
            reasons.append(f"found {g['visible_found']} of {g['visible_planted']} visible lessons")
        if arm == "a0":
            leaked = sum(g["recall_by_kind"].get(k, {"found": 0})["found"] for k in INVISIBLE_TO_A0)
            if leaked:
                reasons.append(f"a0 found {leaked} lessons it cannot see")
        verdict[arm] = {"pass": not reasons, "reasons": reasons}
    return verdict


def mean(values):
    values = [v for v in values if v is not None]
    return sum(values) / len(values) if values else None


def run_scores(labels, arm, rep, gold):
    """One run's numbers from the judge's labels for its session."""
    mine = [l for l in labels if l["arm"] == arm and l["rep"] == rep]
    useful = [l for l in mine if l["useful"]]
    covered = {l["fact"] for l in useful} & gold
    return {
        "recall": len(covered) / len(gold) if gold else None,
        "precision": len(useful) / len(mine) if mine else None,
        "duplicates": len(mine) - len({l["fact"] for l in mine}),
        "filed": len(mine),
    }


def grade_real(set_name, labels_by_case):
    """labels_by_case: {case: [{arm, rep, useful, fact}]}. An arm's number is the mean over
    sessions; a session's number is the mean of its repeats. Sessions with no gold fact are left
    out of recall and counted. Also returns the noise band: the mean absolute recall difference
    between two repeats, over all arms and sessions."""
    reps = range(1, REPEATS[set_name] + 1)
    per_arm = {arm: {"recall": [], "precision": [], "duplicates": [], "filed": []} for arm in ARMS}
    gaps, no_gold = [], 0
    for case, labels in sorted(labels_by_case.items()):
        gold = {l["fact"] for l in labels if l["useful"]}
        no_gold += not gold
        for arm in ARMS:
            scores = [run_scores(labels, arm, rep, gold) for rep in reps]
            for key in per_arm[arm]:
                per_arm[arm][key].append(mean([s[key] for s in scores]))
            recalls = [s["recall"] for s in scores]
            if len(recalls) == 2 and None not in recalls:
                gaps.append(abs(recalls[0] - recalls[1]))
    return {
        "sessions": len(labels_by_case),
        "sessions_without_gold": no_gold,
        "noise_band": mean(gaps),
        "arms": {arm: {key: mean(values) for key, values in numbers.items()}
                 for arm, numbers in per_arm.items()},
    }


def decide(recall, precision, median_size, noise_band):
    """Decision rule steps 4 and 5. An arm qualifies if its gold recall is within 5% (relative)
    of the best arm, or within the noise band of it, whichever is wider, and its precision is no
    more than 5 points below A0's. The default is the qualifying arm with the smallest median
    condensed size. Returns (qualifying arms, chosen arm or None)."""
    scored = {arm: r for arm, r in recall.items() if r is not None}
    if not scored:
        return [], None
    best = max(scored.values())
    floor = best - max(best * RECALL_MARGIN, noise_band or 0.0)
    base = precision.get("a0")
    qualifying = sorted(
        arm for arm, r in scored.items()
        if r >= floor - 1e-12
        and (base is None or (precision.get(arm) is not None and precision[arm] >= base - PRECISION_MARGIN - 1e-12))
    )
    if not qualifying:
        return [], None
    return qualifying, min(qualifying, key=lambda arm: (median_size[arm], arm))


def select_sessions(candidates):
    """The selection rule. candidates: per repo, newest first, [{path, user_prompts, a5_bytes}].
    Keeps sessions with at least 3 prompts and an A5 size of at most 600,000 bytes, takes the
    first 8 per repo, and alternates dev, holdout within each repo."""
    chosen = []
    for repo in REPOS:
        kept = [c for c in candidates.get(repo, [])
                if c["user_prompts"] >= MIN_PROMPTS and c["a5_bytes"] <= MAX_A5_BYTES][:PER_REPO]
        for i, c in enumerate(kept):
            chosen.append({"id": f"{repo[0]}{i + 1:02d}", "repo": repo, "path": c["path"],
                           "split": "dev" if i % 2 == 0 else "holdout"})
    return chosen


def percentile(values, q):
    ordered = sorted(values)
    return ordered[min(len(ordered) - 1, int(q * len(ordered)))] if ordered else None


# ---- I/O ----

def sh(args, env=None, cwd=ROOT, check=True, timeout=1800):
    done = subprocess.run(args, env=env, cwd=cwd, capture_output=True, text=True, timeout=timeout)
    if check and done.returncode != 0:
        raise RuntimeError(f"{os.path.basename(args[0])} {args[1] if len(args) > 1 else ''} failed: {done.stderr.strip()[-400:]}")
    return done


def admin(*args, check=True):
    return sh([HARNESS_SERVER, "admin", *args], env={**os.environ, "DATABASE_URL": DB}, check=check)


def local(*parts):
    return os.path.join(LOCAL, *parts)


def read_json(path, default=None):
    try:
        with open(path, encoding="utf-8") as f:
            return json.load(f)
    except FileNotFoundError:
        return default


def write_private(path, text):
    """Everything under local/ may describe real sessions: folders 0700, files 0600."""
    os.makedirs(os.path.dirname(path), mode=0o700, exist_ok=True)
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        f.write(text)


def write_json(path, value):
    write_private(path, json.dumps(value, indent=1))


def key():
    try:
        with open(local("key"), encoding="utf-8") as f:
            return f.read().strip()
    except FileNotFoundError:
        sys.exit("no local key: run `ablation.py server` first")


def healthy():
    try:
        return urllib.request.urlopen(f"{SERVER}/healthz", timeout=2).status == 200
    except (urllib.error.URLError, OSError):
        return False


def condense(path, arm, out=None):
    """Sizes of one transcript under an arm, through the product's own condenser."""
    args = [HARNESS, "condense", path, *ARMS[arm]] + (["--out", out] if out else [])
    return json.loads(sh(args).stdout)


def cases_for(set_name):
    """{case id: {path, seed}} for a set."""
    if set_name == "synthetic":
        seeds = {c["slug"]: c["seed"] for c in read_json(os.path.join(HERE, "cases.json"))}
        return {slug: {"path": os.path.join(CASES, slug, "transcript.jsonl"), "seed": seeds[slug]}
                for slug in sorted(os.listdir(CASES))}
    sessions = read_json(local("sessions.json"))
    if sessions is None:
        sys.exit("no session list: run `ablation.py sizes` first")
    return {s["id"]: {"path": s["path"], "seed": None} for s in sessions if s["split"] == set_name}


def result_path(set_name, arm, case, rep):
    return local("runs", set_name, arm, case, f"{rep}.json")


def load_runs(set_name):
    runs = []
    for arm, case, rep in matrix(set_name, cases_for(set_name)):
        record = read_json(result_path(set_name, arm, case, rep))
        if record is not None:
            runs.append(record)
    return runs


def cmd_server(_args):
    os.makedirs(LOCAL, mode=0o700, exist_ok=True)
    admin("migrate")
    admin("add-user", USER, check=False)
    if not os.path.exists(local("key")):
        write_private(local("key"), admin("add-key", USER, "--label", "condenser-ablation").stdout.strip())
    if healthy():
        print(f"a server already answers at {SERVER}")
        return
    env = {k: v for k, v in os.environ.items() if k != "VOYAGE_API_KEY"}
    env.update(DATABASE_URL=DB, PORT="8787")
    with open(local("server.log"), "a") as log:
        server = subprocess.Popen([HARNESS_SERVER, "serve"], env=env, stdout=log, stderr=log, start_new_session=True)
    write_private(local("server.pid"), str(server.pid))
    for _ in range(100):
        if healthy():
            print(f"harness-server is up at {SERVER} (pid {server.pid}, keyword search only: no VOYAGE_API_KEY)")
            print("stop it with: kill $(cat evals/condenser/local/server.pid)")
            return
        time.sleep(0.2)
    sys.exit("the server did not come up: see evals/condenser/local/server.log")


def cmd_sizes(args):
    projects = os.path.expanduser(args.projects_dir)
    candidates = {}
    for repo in REPOS:
        paths = []
        for folder in os.listdir(projects):
            # A folder naming both repos counts for the first one listed.
            if repo in folder and not any(r in folder for r in REPOS[:REPOS.index(repo)]):
                full = os.path.join(projects, folder)
                paths += [os.path.join(full, f) for f in os.listdir(full) if f.endswith(".jsonl")]
        paths.sort(key=os.path.getmtime, reverse=True)
        # Newest first, measured only until the rule has its 8: older sessions cannot be chosen.
        candidates[repo] = []
        for path in paths:
            if len(select_sessions({repo: candidates[repo]})) == PER_REPO:
                break
            size = condense(path, "a5")
            candidates[repo].append({"path": path, "user_prompts": size["user_prompts"], "a5_bytes": size["condensed_bytes"]})
    sessions = select_sessions(candidates)
    for s in sessions:
        by_arm = {arm: condense(s["path"], arm) for arm in ARMS}
        s["raw_bytes"] = by_arm["a0"]["raw_bytes"]
        s["sizes"] = {arm: size["condensed_bytes"] for arm, size in by_arm.items()}
    write_json(local("sessions.json"), sessions)
    print(json.dumps(size_table(sessions), indent=1))
    print(f"{len(sessions)} sessions selected (the study is registered for {PER_REPO * len(REPOS)})")


def size_table(sessions):
    if not sessions:
        return {"sessions": 0}
    table = {"sessions": len(sessions), "tokens": {}}
    for arm in ARMS:
        tokens = [s["sizes"][arm] // 4 for s in sessions]
        table["tokens"][arm] = {"median": int(statistics.median(tokens)), "p90": percentile(tokens, 0.9), "max": max(tokens)}
    table["a0_condensed_to_raw_median"] = statistics.median(
        s["sizes"]["a0"] / s["raw_bytes"] for s in sessions if s["raw_bytes"])
    return table


def import_seed(project, seed):
    body = json.dumps({"project": project, "memories": [{**seed, "type": "project"}]}).encode()
    request = urllib.request.Request(f"{SERVER}/v1/import", data=body, headers={
        "Authorization": f"Bearer {key()}", "Content-Type": "application/json"})
    report = json.load(urllib.request.urlopen(request, timeout=30))
    if seed["name"] not in report["imported"]:
        raise RuntimeError("the seed memory was not imported")


def project_memories(project):
    sql = (
        "select coalesce(json_agg(json_build_object('name', m.name, 'description', m.description, "
        "'body', m.body, 'source', m.source, 'superseded', m.superseded_at is not null, "
        "'archived', m.archived_at is not null) order by m.name), '[]') "
        "from harness.memories m join harness.projects p on p.id = m.project_id "
        f"where p.slug = '{project}'"
    )
    out = sh(["docker", "compose", "exec", "-T", "db", "psql", "-U", "harness", "-d", "harness", "-At", "-c", sql])
    return json.loads(out.stdout)


def one_run(set_name, arm, case_id, rep, case, attempt):
    # The random tail keeps a retry, or a re-run after local/runs was deleted, from landing in a
    # project that already holds an earlier attempt's memories.
    project = f"abl-{set_name}-{arm}-{case_id}-r{rep}-{secrets.token_hex(3)}"
    admin("add-project", project)
    admin("add-member", project, USER)
    if case["seed"]:
        import_seed(project, case["seed"])
    args = [HARNESS, "engine-run", "--server", SERVER, "--project", project, *ARMS[arm]]
    if os.environ.get("HARNESS_ABLATION_CLAUDE"):
        args += ["--claude-path", os.environ["HARNESS_ABLATION_CLAUDE"]]
    done = sh(args + [case["path"]], env={**os.environ, "HARNESS_API_KEY": key()}, check=False)
    lines = done.stdout.strip().splitlines()
    report = json.loads(lines[-1]) if lines else None
    return {"arm": arm, "case": case_id, "rep": rep, "project": project, "attempt": attempt,
            "failed": done.returncode != 0 or report is None, "report": report,
            "memories": project_memories(project)}


def cmd_run(args):
    set_name = args.set
    cases = cases_for(set_name)
    todo = matrix(set_name, cases)
    attempts = read_json(local("attempts.json"), {})
    pending = [r for r in todo if not os.path.exists(result_path(set_name, *r))]
    if args.dry_run:
        for arm, case, rep in todo:
            state = "pending" if (arm, case, rep) in pending else "done"
            print(f"{arm} {case} r{rep} {state}  {' '.join(ARMS[arm]) or '(base)'}")
        print(f"{set_name}: {len(todo)} runs, {len(todo) - len(pending)} done, {len(pending)} pending (seed {SEED}); no model was called")
        return
    if pending and not healthy():
        sys.exit(f"no server at {SERVER}: run `ablation.py server` first")
    limit = len(pending) if args.max_runs is None else args.max_runs
    for arm, case_id, rep in pending[:limit]:
        name = f"{set_name}/{arm}/{case_id}/{rep}"
        attempt = attempts.get(name, 0) + 1
        try:
            record = one_run(set_name, arm, case_id, rep, cases[case_id], attempt)
        except (RuntimeError, OSError, ValueError, subprocess.TimeoutExpired) as e:
            print(f"{name}: attempt {attempt} did not finish: {e}", file=sys.stderr)
            record = {"arm": arm, "case": case_id, "rep": rep, "project": None, "attempt": attempt,
                      "failed": True, "report": None, "memories": []}
        if record["failed"]:
            attempts[name] = attempt
            write_json(local("attempts.json"), attempts)
        if not record["failed"] or attempt >= MAX_ATTEMPTS:
            write_json(result_path(set_name, arm, case_id, rep), record)
        print(f"{name}: {'failed' if record['failed'] else 'ok'} (attempt {attempt}), {len(filed(record['memories']))} memories filed")
    left = [r for r in todo if not os.path.exists(result_path(set_name, *r))]
    print(f"{set_name}: complete" if not left else f"{set_name}: {len(left)} runs left")


JUDGE = "opus"


def judge_path(set_name, case_id, model=JUDGE):
    """The decision rule reads the `opus` labels. Any other judge is a second opinion beside them."""
    return local("judge" if model == JUDGE else f"judge-{model}", set_name, f"{case_id}.json")


def judge_agreement(set_name, sessions, second):
    """How many memories the two judges give the same `useful` label, over sessions both judged."""
    both = agree = 0
    for s in sessions:
        if s["split"] != set_name:
            continue
        a, b = read_json(judge_path(set_name, s["id"])), read_json(judge_path(set_name, s["id"], second))
        if not a or not b or len(a["labels"]) != len(b["labels"]):
            continue
        both += len(a["labels"])
        agree += sum(x["useful"] == y["useful"] for x, y in zip(a["labels"], b["labels"]))
    return {"second_judge": second, "memories": both, "same_useful_label": agree}


def cmd_judge(args):
    set_name = args.set
    with open(os.path.join(HERE, "judge_prompt.md"), encoding="utf-8") as f:
        rubric = f.read()
    runs = load_runs(set_name)
    claude = os.environ.get("HARNESS_ABLATION_CLAUDE", "claude")
    for case_id, case in cases_for(set_name).items():
        if os.path.exists(judge_path(set_name, case_id, args.model)):
            continue
        union = [{"arm": r["arm"], "rep": r["rep"], **m} for r in runs if r["case"] == case_id for m in filed(r["memories"])]
        # The judge must not be able to tell which arm filed a memory.
        random.Random(f"{SEED}-{case_id}").shuffle(union)
        labels = []
        if union:
            folder = tempfile.mkdtemp(prefix="harness-judge-")
            try:
                condense(case["path"], "a5", out=os.path.join(folder, "session.md"))
                write_json(os.path.join(folder, "memories.json"), [
                    {"n": n, "name": m["name"], "description": m["description"], "body": m["body"]}
                    for n, m in enumerate(union, start=1)])
                done = sh([claude, "-p", rubric, "--model", args.model, "--restricted", "--tools", "Read",
                           "--no-session-persistence", "--permission-prompts", "none", "--output-format", "json",
                           "--json-schema", json.dumps(JUDGE_SCHEMA)],
                          env={**os.environ, "HARNESS_ENGINE": "1"}, cwd=folder)
                by_n = {l["n"]: l for l in judge_labels(done.stdout)}
            finally:
                shutil.rmtree(folder, ignore_errors=True)
            if set(by_n) != set(range(1, len(union) + 1)):
                print(f"{case_id}: the judge labelled {len(by_n)} of {len(union)} memories; not saved, run judge again", file=sys.stderr)
                continue
            labels = [{"arm": m["arm"], "rep": m["rep"], "name": m["name"],
                       "useful": by_n[n]["useful"], "fact": by_n[n]["fact"]} for n, m in enumerate(union, start=1)]
        write_json(judge_path(set_name, case_id, args.model), {"labels": labels})
        print(f"{case_id}: {len(labels)} memories labelled")


def judge_labels(stdout):
    """The judge's labels from `--output-format json` stdout (one record, or an array of events)."""
    value = json.loads(stdout)
    events = value if isinstance(value, list) else [value]
    record = next(e for e in reversed(events) if e.get("type") == "result")
    answer = record.get("structured_output") or json.loads(record["result"])
    return answer["labels"]


def cmd_spot_check(args):
    set_name = args.set
    memories = {(r["case"], r["arm"], r["rep"], m["name"]): m for r in load_runs(set_name) for m in filed(r["memories"])}
    labelled = [(case_id, l) for case_id in cases_for(set_name)
                for l in (read_json(judge_path(set_name, case_id)) or {"labels": []})["labels"]]
    random.Random(SEED).shuffle(labelled)
    for case_id, label in labelled[:20]:
        m = memories[(case_id, label["arm"], label["rep"], label["name"])]
        print(f"--- useful={label['useful']} fact={label['fact']}\n{m['name']}: {m['description']}\n{m['body']}\n")
    print(f"{min(20, len(labelled))} of {len(labelled)} labels shown; nothing was written. Agree with at least 16 of 20, or fix the rubric and re-run judge.")


def cost(runs):
    """Per arm: median condensed size in tokens, mean turns and mean reported cost."""
    out = {}
    for arm in ARMS:
        reports = [r["report"] for r in runs if r["arm"] == arm and r["report"]]
        out[arm] = {
            "median_condensed_tokens": int(statistics.median(r["condensed_bytes"] for r in reports)) // 4 if reports else None,
            "mean_turns": mean([r["num_turns"] for r in reports]),
            "mean_cost_usd": mean([r["total_cost_usd"] for r in reports]),
            "failures": sum(1 for r in runs if r["arm"] == arm and r["failed"]),
        }
    return out


def real_section(set_name, sessions):
    """Numbers only: no memory names, no session ids."""
    cases = {s["id"] for s in sessions if s["split"] == set_name}
    runs = [r for r in load_runs(set_name)] if cases else []
    labels = {c: read_json(judge_path(set_name, c)) for c in cases}
    expected_runs = len(cases) * len(ARMS) * REPEATS[set_name]
    section = {"runs_done": len(runs), "runs_expected": expected_runs,
               "sessions_judged": sum(1 for v in labels.values() if v is not None), "cost": cost(runs)}
    section["complete"] = bool(cases) and len(runs) == expected_runs and section["sessions_judged"] == len(cases)
    if section["complete"]:
        section.update(grade_real(set_name, {c: v["labels"] for c, v in labels.items()}))
    return section


def cmd_report(args):
    sessions = read_json(local("sessions.json"), [])
    expected = {slug: read_json(os.path.join(CASES, slug, "expected.json")) for slug in sorted(os.listdir(CASES))}
    synthetic_runs = load_runs("synthetic")
    graded = grade_synthetic(synthetic_runs, expected)
    gate = synthetic_gate(graded, len(expected))
    dev, holdout = real_section("dev", sessions), real_section("holdout", sessions)
    result = {
        "date": datetime.date.today().isoformat(),
        "seed": SEED,
        "claude_version": sh([os.environ.get("HARNESS_ABLATION_CLAUDE", "claude"), "--version"], check=False).stdout.strip(),
        "arms": {arm: " ".join(flags) or "(base)" for arm, flags in ARMS.items()},
        "sizes": size_table(sessions),
        "synthetic": {"graded": graded, "gate": gate, "cost": cost(synthetic_runs)},
        "dev": dev,
        "holdout": holdout,
        "judge_agreement": {name: judge_agreement(name, sessions, "sonnet") for name in ("dev", "holdout")},
        "decision": {"chosen": None, "qualifying": [], "why_not": None,
                     # The 2026-12-07 amendment: a failed gate is reported and no longer blocks the rule.
                     "gate_set_aside": not all(v["pass"] for v in gate.values())},
    }
    decision = result["decision"]
    if not (dev["complete"] and holdout["complete"]):
        decision["why_not"] = "dev or holdout is not complete"
    else:
        median_size = {arm: statistics.median(s["sizes"][arm] for s in sessions) for arm in ARMS}
        arms = holdout["arms"]
        decision["qualifying"], decision["chosen"] = decide(
            {a: v["recall"] for a, v in arms.items()}, {a: v["precision"] for a, v in arms.items()},
            median_size, dev["noise_band"])
        if decision["chosen"] is None:
            decision["why_not"] = "no arm qualified"
    out_dir = args.out_dir or os.path.join(ROOT, "evals", "results")
    os.makedirs(out_dir, exist_ok=True)
    base = os.path.join(out_dir, f"{result['date']}-condenser-ablation")
    with open(base + ".json", "w", encoding="utf-8") as f:
        json.dump(result, f, indent=1)
    with open(base + ".md", "w", encoding="utf-8") as f:
        f.write(markdown(result))
    print(f"wrote {base}.md and .json")
    print("decision:", decision["chosen"] or f"none ({decision['why_not']})")


def fmt(value):
    if value is None:
        return "n/a"
    return f"{value:.3f}" if isinstance(value, float) else str(value)


def markdown(r):
    lines = [f"# Condenser ablation result ({r['date']})", "",
             "Specified in `docs/plans/02-laptop-app-fast-lane/condenser-ablation.md`. Written by `evals/condenser/ablation.py report`.",
             "", f"- Shuffle seed: {r['seed']}", f"- Claude Code: {r['claude_version'] or 'unknown'}",
             f"- Sessions selected: {r['sizes']['sessions']}", ""]
    registered = PER_REPO * len(REPOS)
    if r["sizes"]["sessions"] < registered:
        lines += [f"**Weak evidence: the real-session result rests on {r['sizes']['sessions']} sessions, "
                  f"not the {registered} the study registered (dev and holdout share them).**", ""]
    chosen = r["decision"]["chosen"]
    lines += ["## Decision", "",
              f"**Default arm: {chosen} (`{r['arms'][chosen]}`).** Qualifying arms: {', '.join(r['decision']['qualifying'])}."
              if chosen else f"**Not decided: {r['decision']['why_not']}.**", ""]
    if r["decision"]["gate_set_aside"]:
        lines += ["The synthetic gate failed. By the 2026-12-07 amendment it is reported and does not block this rule.", ""]
    for name, a in r["judge_agreement"].items():
        if a["memories"]:
            lines += [f"Second judge ({a['second_judge']}) on {name}: the same `useful` label on "
                      f"{a['same_useful_label']} of {a['memories']} memories.", ""]
    if r["sizes"]["sessions"]:
        lines += ["## Sizes (tokens = condensed bytes / 4)", "", "| Arm | Flags | Median | p90 | Max |", "|---|---|---|---|---|"]
        lines += [f"| {arm} | `{r['arms'][arm]}` | {t['median']} | {t['p90']} | {t['max']} |" for arm, t in r["sizes"]["tokens"].items()]
        lines += ["", f"Median condensed-to-raw ratio for a0: {fmt(r['sizes']['a0_condensed_to_raw_median'])}", ""]
    kinds = ["L-talk", "L-error", "L-queue", "L-think", "L-ok-near", "L-ok-far"]
    lines += ["## Synthetic set (planted recall, found / planted)", "",
              "| Arm | Runs | Failures | " + " | ".join(kinds) + " | Seeded L-talk filed again | Gate count | Gate |",
              "|---|---|---|" + "---|" * len(kinds) + "---|---|---|"]
    for arm, g in r["synthetic"]["graded"].items():
        cells = [f"{g['recall_by_kind'][k]['found']}/{g['recall_by_kind'][k]['planted']}" if k in g["recall_by_kind"] else "n/a" for k in kinds]
        gate = r["synthetic"]["gate"][arm]
        verdict = "pass" if gate["pass"] else "FAIL: " + "; ".join(gate["reasons"])
        lines.append(f"| {arm} | {g['runs']} | {g['failures']} | " + " | ".join(cells)
                     + f" | {g['seeded_talk_filed_again']}/{g['seeded_runs']} | {g['visible_found']}/{g['visible_planted']} | {verdict} |")
    lines += ["", f"Gate count: lessons found of lessons the arm can see, per session leaving out a seeded L-talk and capped at {SESSION_CAP} (the prompt's limit)."]
    for name in ("dev", "holdout"):
        s = r[name]
        lines += ["", f"## {name.capitalize()} (real sessions, numbers only)", "",
                  f"Runs {s['runs_done']} of {s['runs_expected']}; sessions judged {s['sessions_judged']}."]
        if not s["complete"]:
            lines.append("Not complete, so no metrics.")
            continue
        lines += [f"Sessions with no gold fact (left out of recall): {s['sessions_without_gold']}. Noise band: {fmt(s['noise_band'])}.", "",
                  "| Arm | Gold recall | Precision | Duplicates | Filed | Median tokens | Mean turns | Mean cost USD | Failures |",
                  "|---|---|---|---|---|---|---|---|---|"]
        for arm, a in s["arms"].items():
            c = s["cost"][arm]
            lines.append(f"| {arm} | {fmt(a['recall'])} | {fmt(a['precision'])} | {fmt(a['duplicates'])} | {fmt(a['filed'])} | "
                         f"{fmt(c['median_condensed_tokens'])} | {fmt(c['mean_turns'])} | {fmt(c['mean_cost_usd'])} | {c['failures']} |")
    return "\n".join(lines) + "\n"


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = parser.add_subparsers(dest="cmd", required=True)
    sub.add_parser("server").set_defaults(run=cmd_server)
    sizes = sub.add_parser("sizes")
    sizes.add_argument("--projects-dir", default="~/.claude/projects")
    sizes.set_defaults(run=cmd_sizes)
    run = sub.add_parser("run")
    run.add_argument("set", choices=list(REPEATS))
    run.add_argument("--max-runs", type=int)
    run.add_argument("--dry-run", action="store_true", help="print the run matrix and call no model")
    run.set_defaults(run=cmd_run)
    for name, handler in (("judge", cmd_judge), ("spot-check", cmd_spot_check)):
        p = sub.add_parser(name)
        p.add_argument("set", choices=["dev", "holdout"])
        p.add_argument("--model", default=JUDGE)
        p.set_defaults(run=handler)
    report = sub.add_parser("report")
    report.add_argument("--out-dir")
    report.set_defaults(run=cmd_report)
    args = parser.parse_args(argv)
    args.run(args)


if __name__ == "__main__":
    main()
