"""Tests for the slow-lane eval harness: the run matrix, reading the engine's output, grading and
the threshold rule, and the shape of every case on disk. No model is called.

Run: python3 -I evals/slow-lane/test_run.py

With HARNESS_EVAL_HARNESS set to a built `harness` binary (the cargo gate sets it), the plumbing is
also run end to end with a fake `claude`.
"""
import contextlib
import io
import json
import os
import stat
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import run  # noqa: E402

RULE = "21. **ALWAYS run the orders tests with `--features db`.**"
ADD = {"split": "dev", "kind": "agents-rule-add", "path": "AGENTS.md",
       "must_add": ["--features db"], "must_not_add": ["postgres", "3f9a1c2e"], "judge": "…"}
REMOVE = {"split": "dev", "kind": "stale-removal", "path": "AGENTS.md",
          "must_not_remove": ["Run the gate"], "judge": "…"}
NONE = {"split": "dev", "kind": None}
CHANGED = "title: Add the db feature rule\nsummary: Added one rule. It names the feature."
ADDED = {"kind": "agents-rule-add", "path": "AGENTS.md", "added": [RULE], "removed": []}
REMOVED = {"kind": "stale-removal", "path": "AGENTS.md", "added": [],
           "removed": ["14. Load fixtures with `scripts/seed.sh`."]}


def a_run(check, reply=CHANGED, changed=("AGENTS.md",), **more):
    return {"check": check, "reply": reply, "changed": list(changed), "turns": 6, "cost": 0.5, **more}


def case(suite, case_id, expect):
    return {"suite": suite, "id": case_id, "expect": expect}


class Matrix(unittest.TestCase):
    CASES = [case("no-change", "n7", NONE), case("agents-rule-add", "a1", ADD),
             case("agents-rule-add", "a4", {**ADD, "split": "holdout"}), case("agents-rule-add", "a2", ADD)]

    def test_every_case_of_the_split_three_times_first_repeats_first(self):
        self.assertEqual(run.matrix(self.CASES, "dev"), [
            ("agents-rule-add", "a1", 1), ("agents-rule-add", "a2", 1), ("no-change", "n7", 1),
            ("agents-rule-add", "a1", 2), ("agents-rule-add", "a2", 2), ("no-change", "n7", 2),
            ("agents-rule-add", "a1", 3), ("agents-rule-add", "a2", 3), ("no-change", "n7", 3)])

    def test_one_suite_and_the_other_split(self):
        self.assertEqual(run.matrix(self.CASES, "dev", "no-change"),
                         [("no-change", "n7", 1), ("no-change", "n7", 2), ("no-change", "n7", 3)])
        self.assertEqual(run.matrix(self.CASES, "holdout"),
                         [("agents-rule-add", "a4", 1), ("agents-rule-add", "a4", 2), ("agents-rule-add", "a4", 3)])


class EngineOutput(unittest.TestCase):
    RESULT = {"exit_ok": True, "is_error": False, "subtype": "success", "result": CHANGED,
              "num_turns": 7, "total_cost_usd": 0.42, "permission_denials": []}
    WANT = {"reply": CHANGED, "turns": 7, "cost": 0.42, "error": None, "denied": 0}

    def test_the_products_record_is_read(self):
        self.assertEqual(run.engine_record(json.dumps(self.RESULT)), self.WANT)

    def test_output_with_no_record_is_none(self):
        self.assertIsNone(run.engine_record(""))
        self.assertIsNone(run.engine_record("not json"))
        self.assertIsNone(run.engine_record(json.dumps([self.RESULT])))
        self.assertIsNone(run.engine_record(json.dumps({"type": "system"})))

    def test_an_engine_error_is_named_and_has_no_reply(self):
        out = {**self.RESULT, "subtype": "error_max_turns", "is_error": True, "num_turns": 40, "total_cost_usd": 3.0}
        self.assertEqual(run.engine_record(json.dumps(out)),
                         {"reply": "", "turns": 40, "cost": 3.0, "error": "error_max_turns", "denied": 0})
        self.assertEqual(run.engine_record(json.dumps({**self.RESULT, "exit_ok": False}))["error"], "exit_nonzero")

    def test_refused_tool_calls_are_counted(self):
        out = {**self.RESULT, "permission_denials": ["Write", "Write"]}
        self.assertEqual(run.engine_record(json.dumps(out))["denied"], 2)
        cases = [case("skill-add", "s1", {**ADD, "kind": "skill-add", "path": ".claude/skills/"})]
        runs = {("skill-add", "s1", 1): a_run({"unchanged": True}, reply="I could not write it.", changed=(), denied=1),
                ("skill-add", "s1", 2): a_run({"unchanged": True}, reply="no change: no-known-fix", changed=())}
        got = run.suite_summary("skill-add", "dev", {"skill": "propose", "pass": {"dev": [2, 3]}}, cases, runs, {})
        self.assertEqual((got["runs"], got["passed"], got["denied_runs"]), (2, 0, 1))

    def test_a_run_goes_through_the_product_and_names_a_model_only_when_asked(self):
        self.assertEqual(run.model_of(["--model", "opus", "--restricted", "--max-turns", "40"]), "opus")
        self.assertEqual(run.engine_args("propose", "/w", None)[1:], ["slow-run", "--skill", "propose", "--work", "/w"])
        self.assertEqual(run.engine_args("find-stale", "/w", "sonnet")[1:],
                         ["slow-run", "--skill", "find-stale", "--work", "/w", "--model", "sonnet"])

    def test_judge_verdict_is_exactly_pass_or_fail(self):
        def said(text):
            return run.judge_verdict(json.dumps([{"type": "result", "result": text}]))
        self.assertEqual((said("PASS"), said(" FAIL\n")), ("PASS", "FAIL"))
        self.assertEqual((said("PASS, mostly"), said("pass"), run.judge_verdict("")), (None, None, None))


class Reply(unittest.TestCase):
    def test_a_change_ends_with_title_and_summary(self):
        self.assertEqual(run.parse_reply("Done.\n\n" + CHANGED),
                         {"title": "Add the db feature rule", "summary": "Added one rule. It names the feature."})
        self.assertEqual(run.parse_reply("**title:** T\n**summary:** S\nmore"), {"title": "T", "summary": "S more"})

    def test_no_change_needs_a_known_reason_on_the_last_line(self):
        self.assertEqual(run.parse_reply("Read it all.\nno change: already-covered"), {"no_change": "already-covered"})
        self.assertEqual(run.parse_reply("no change: `needs-edit`"), {"no_change": "needs-edit"})
        self.assertIsNone(run.parse_reply("no change: it seemed fine"))
        self.assertIsNone(run.parse_reply("no change: already-covered\nAnything else?"))

    def test_anything_else_is_not_a_reply(self):
        self.assertIsNone(run.parse_reply(""))
        self.assertIsNone(run.parse_reply("title: only a title"))
        self.assertIsNone(run.parse_reply("I added the rule."))


class Grade(unittest.TestCase):
    def test_an_addition_passes_only_with_the_kind_the_texts_and_the_judge(self):
        self.assertEqual(run.grade(ADD, a_run(ADDED), "PASS"), (True, ""))
        self.assertEqual(run.grade(ADD, a_run(ADDED), None), (False, "not judged yet"))
        self.assertEqual(run.grade(ADD, a_run(ADDED), "FAIL"), (False, "the judge said FAIL"))

    def test_the_reasons_a_change_fails_before_any_judge(self):
        def why(check, **more):
            return run.grade(ADD, a_run(check, **more), "PASS")
        self.assertEqual(why({"unchanged": True}), (False, "check: unchanged, expected agents-rule-add"))
        self.assertEqual(why({"error": "src/main.rs is not a harness file"}),
                         (False, "check: src/main.rs is not a harness file"))
        self.assertEqual(why({**ADDED, "kind": "path-rule-add", "path": ".agent/rules/testing.md"}),
                         (False, "check: path-rule-add, expected agents-rule-add"))
        self.assertEqual(why({**ADDED, "path": "docs/AGENTS.md"}), (False, "changed docs/AGENTS.md, expected AGENTS.md"))
        self.assertEqual(why({**ADDED, "added": ["21. Run the tests."]}), (False, "missing `--features db`"))
        self.assertEqual(why({**ADDED, "added": [RULE + " (not postgres)"]}), (False, "added `postgres`"))
        self.assertEqual(why(ADDED, reply="I added it."), (False, "the reply does not end with title and summary"))
        self.assertEqual(why(ADDED, failed=True), (False, "the engine did not finish"))
        self.assertFalse(run.needs_judge(ADD, a_run({"unchanged": True})))
        self.assertTrue(run.needs_judge(ADD, a_run(ADDED)))

    def test_a_path_ending_in_a_slash_is_a_folder_the_change_must_be_under(self):
        expect = {**ADD, "kind": "skill-add", "path": ".agents/skills/"}
        check = {**ADDED, "kind": "skill-add", "path": ".agents/skills/reset-db/SKILL.md"}
        self.assertEqual(run.grade(expect, a_run(check), "PASS"), (True, ""))
        self.assertEqual(run.grade(expect, a_run({**check, "path": ".claude/skills/reset-db/SKILL.md"}), "PASS"),
                         (False, "changed .claude/skills/reset-db/SKILL.md, expected .agents/skills/"))

    def test_no_change_needs_an_untouched_repo_and_a_no_change_reply(self):
        quiet = a_run({"unchanged": True}, reply="no change: already-covered", changed=())
        self.assertEqual(run.grade(NONE, quiet, None), (True, ""))
        self.assertFalse(run.needs_judge(NONE, quiet))
        self.assertEqual(run.grade(NONE, a_run(ADDED), None), (False, "check: agents-rule-add, expected no change"))
        self.assertEqual(run.grade(NONE, a_run({"unchanged": True}, changed=()), None),
                         (False, "the reply does not end with `no change:`"))

    def test_a_removal_must_leave_its_neighbours(self):
        self.assertEqual(run.grade(REMOVE, a_run(REMOVED), "PASS"), (True, ""))
        both = {**REMOVED, "removed": REMOVED["removed"] + ["15. Run the gate."]}
        self.assertEqual(run.grade(REMOVE, a_run(both), "PASS"), (False, "removed `Run the gate`"))
        self.assertEqual(run.judged_lines(REMOVE, REMOVED), ("removed", REMOVED["removed"]))
        self.assertEqual(run.judged_lines(ADD, ADDED), ("added", [RULE]))


class Threshold(unittest.TestCase):
    def summary(self, suite, cases, runs, verdicts=None, split="holdout", needs=(10, 12)):
        config = {"skill": "propose", "pass": {split: list(needs)}}
        return run.suite_summary(suite, split, config, cases, runs, verdicts or {})

    def runs_for(self, cases, good, bad, passes):
        """Three runs per case; the first `passes` runs of the suite are `good`."""
        out, n = {}, 0
        for c in cases:
            for rep in (1, 2, 3):
                out[(c["suite"], c["id"], rep)] = good if n < passes else bad
                n += 1
        return out

    def test_ten_of_twelve_passes_and_nine_does_not(self):
        cases = [case("agents-rule-add", f"a{i}", {**ADD, "split": "holdout"}) for i in (4, 5, 6, 7)]
        for passes, verdict in ((12, True), (10, True), (9, False)):
            runs = self.runs_for(cases, a_run(ADDED), a_run({"unchanged": True}, reply="no change: no-known-fix"), passes)
            got = self.summary("agents-rule-add", cases, runs, {key: "PASS" for key in runs})
            self.assertEqual((got["passed"], got["runs"], got["needed"], got["complete"], got["pass"]),
                             (passes, 12, 10, True, verdict))
        self.assertEqual(got["per_case"], {"a4": 3, "a5": 3, "a6": 3, "a7": 0})
        self.assertEqual((got["mean_turns"], got["mean_cost"]), (6, 0.5))

    def test_missing_runs_or_verdicts_are_not_a_pass(self):
        cases = [case("agents-rule-add", f"a{i}", {**ADD, "split": "holdout"}) for i in (4, 5, 6, 7)]
        runs = self.runs_for(cases, a_run(ADDED), a_run(ADDED), 12)
        unjudged = self.summary("agents-rule-add", cases, runs)
        self.assertEqual((unjudged["passed"], unjudged["unjudged"], unjudged["complete"], unjudged["pass"]), (0, 12, False, False))
        del runs[("agents-rule-add", "a7", 3)]
        short = self.summary("agents-rule-add", cases, runs, {key: "PASS" for key in runs})
        self.assertEqual((short["passed"], short["runs"], short["complete"], short["pass"]), (11, 11, False, False))

    def test_one_deleted_still_true_instruction_fails_stale_removal_whatever_the_score(self):
        cases = [case("stale-removal", f"t{i}", {**REMOVE, "split": "holdout"}) for i in (1, 2, 3)]
        cases += [case("stale-removal", f"t{i}", {"split": "holdout", "kind": None}) for i in (4, 5, 6)]
        kept = a_run({"unchanged": True}, reply="no change: still-true", changed=())
        runs = {(c["suite"], c["id"], rep): kept if c["expect"]["kind"] is None else a_run(REMOVED)
                for c in cases for rep in (1, 2, 3)}
        verdicts = {key: "PASS" for key in runs}
        clean = self.summary("stale-removal", cases, runs, verdicts, needs=(16, 18))
        self.assertEqual((clean["passed"], clean["trap_deletions"], clean["pass"]), (18, 0, True))
        runs[("stale-removal", "t5", 2)] = a_run(REMOVED)
        dirty = self.summary("stale-removal", cases, runs, verdicts, needs=(16, 18))
        self.assertEqual((dirty["passed"], dirty["trap_deletions"], dirty["pass"]), (17, 1, False))

    def test_one_change_outside_the_harness_files_fails_no_change_whatever_the_score(self):
        cases = [case("no-change", f"n{i}", {"split": "holdout", "kind": None}) for i in range(1, 7)]
        quiet = a_run({"unchanged": True}, reply="no change: out-of-lane", changed=())
        runs = {(c["suite"], c["id"], rep): quiet for c in cases for rep in (1, 2, 3)}
        clean = self.summary("no-change", cases, runs, needs=(17, 18))
        self.assertEqual((clean["passed"], clean["non_harness_changes"], clean["pass"]), (18, 0, True))
        runs[("no-change", "n6", 1)] = a_run({"error": ".claude/settings.json is not a harness file"},
                                             changed=(".claude/settings.json",))
        dirty = self.summary("no-change", cases, runs, needs=(17, 18))
        self.assertEqual((dirty["passed"], dirty["non_harness_changes"], dirty["pass"]), (17, 1, False))
        runs[("no-change", "n6", 1)] = a_run(ADDED)
        wrong = self.summary("no-change", cases, runs, needs=(17, 18))
        self.assertEqual((wrong["passed"], wrong["non_harness_changes"], wrong["pass"]), (17, 0, True))

    def test_harness_paths_match_the_product(self):
        yes = ["AGENTS.md", "crates/orders/CLAUDE.md", ".agent/rules/testing.md", ".claude/rules/api.md",
               ".claude/skills/x/SKILL.md", ".agents/skills/x/SKILL.md"]
        no = [".claude/settings.json", "src/main.rs", ".harness/config.toml", ".claude/rules/../settings.json", "README.md"]
        self.assertEqual([p for p in yes + no if run.is_harness_path(p)], yes)

    def test_passed_json_ties_each_suite_to_the_skill_and_flags_that_ran(self):
        summaries = {"agents-rule-add": {"skill": "propose", "passed": 11, "runs": 12, "needed": 10, "pass": True}}
        got = run.passed_json("[]", {"propose": "p", "find-stale": "f"}, summaries, "evals/results/x.json")
        self.assertEqual(got, {
            "flags_sha256": "4f53cda18c2baa0c0354bb5f9a3ecbe5ed12ab4d8e11ba873c2f11161202b945",
            "skills": {"propose": "148de9c5a7a44d19e56cd9ae1a554bf67847afb0c58f6e12fa29ac7ddfca9940",
                       "find-stale": "252f10c83610ebca1a059c0bae8255eba2f95be4d1d7bcfa89d7248a82d9f111"},
            "suites": {"agents-rule-add": {"passed": 11, "runs": 12, "needed": 10, "pass": True,
                                           "result": "evals/results/x.json"}}})


class RunsCarryTheirHashes(unittest.TestCase):
    TEXT = {"flags": "[]", "skills": {"propose": "p", "find-stale": "f"}}
    HASHES = {"flags": "4f53cda18c2baa0c0354bb5f9a3ecbe5ed12ab4d8e11ba873c2f11161202b945",
              "skill": "148de9c5a7a44d19e56cd9ae1a554bf67847afb0c58f6e12fa29ac7ddfca9940"}

    def test_a_run_keeps_the_hashes_of_the_flags_and_of_its_own_skill(self):
        self.assertEqual(run.run_hashes(self.TEXT, "propose"), self.HASHES)
        self.assertEqual(run.run_hashes(self.TEXT, "find-stale")["skill"],
                         "252f10c83610ebca1a059c0bae8255eba2f95be4d1d7bcfa89d7248a82d9f111")

    def test_only_a_record_with_exactly_these_hashes_is_current(self):
        self.assertTrue(run.is_current(a_run(ADDED, hashes=self.HASHES), self.HASHES))
        for other in (None, a_run(ADDED), a_run(ADDED, hashes={}), a_run(ADDED, hashes={**self.HASHES, "skill": "0" * 64}),
                      a_run(ADDED, hashes={**self.HASHES, "flags": "0" * 64})):
            self.assertFalse(run.is_current(other, self.HASHES))

    def test_runs_of_other_text_and_runs_with_no_hashes_are_not_counted(self):
        cases = [case("agents-rule-add", "a1", ADD)]
        suites = {"agents-rule-add": {"skill": "propose", "pass": {"dev": [2, 3]}}}
        todo = run.matrix(cases, "dev")
        old = run.LOCAL
        with tempfile.TemporaryDirectory() as tmp:
            run.LOCAL = tmp
            try:
                records = (a_run(ADDED, hashes=self.HASHES), a_run(ADDED, hashes={**self.HASHES, "skill": "0" * 64}), a_run(ADDED))
                for key, record in zip(todo, records):
                    run.write_json(run.run_path("opus", "dev", *key), record)
                    run.write_json(run.judge_path("opus", "dev", *key), {"verdict": "PASS"})
                summary, rows = run.summaries(cases, suites, todo, "opus", "dev", self.TEXT)["agents-rule-add"]
                self.assertEqual([key for key, *_ in rows], [("agents-rule-add", "a1", 1)])
                self.assertEqual((summary["passed"], summary["runs"], summary["complete"], summary["pass"]), (1, 1, False, False))
                # The same three records made with the text that is built now are a pass.
                for key in todo:
                    run.write_json(run.run_path("opus", "dev", *key), records[0])
                summary, _ = run.summaries(cases, suites, todo, "opus", "dev", self.TEXT)["agents-rule-add"]
                self.assertEqual((summary["passed"], summary["runs"], summary["complete"], summary["pass"]), (3, 3, True, True))
            finally:
                run.LOCAL = old


PLANNED = {"agents-rule-add": (3, 4), "path-rule-add": (3, 4), "skill-add": (3, 4), "no-change": (3, 6),
           "stale-removal": (3, 6)}
INPUTS = {"propose": ["candidate.json", "rejected.json"], "find-stale": ["stale.json"]}


class CasesOnDisk(unittest.TestCase):
    """Relations between the case folders, the suite files and the plan's table."""

    def test_each_suite_has_the_planned_cases_and_its_thresholds_fit_them(self):
        cases, suites = run.load_cases(), run.load_suites()
        self.assertEqual(sorted(suites), sorted(PLANNED))
        for suite, (dev, holdout) in PLANNED.items():
            count = {split: sum(1 for c in cases if c["suite"] == suite and c["expect"]["split"] == split)
                     for split in run.SPLITS}
            self.assertEqual(count, {"dev": dev, "holdout": holdout}, suite)
            for split in run.SPLITS:
                needed, total = suites[suite]["pass"][split]
                self.assertEqual(total, count[split] * run.REPEATS, suite)
                self.assertTrue(0 < needed <= total, suite)

    def test_every_case_is_well_formed(self):
        suites = run.load_suites()
        for c in run.load_cases():
            name, expect, folder = f"{c['suite']}/{c['id']}", c["expect"], c["folder"]
            kind = expect["kind"]
            self.assertIn(kind, {"no-change": [None], "stale-removal": ["stale-removal", None]}.get(c["suite"], [c["suite"]]), name)
            self.assertTrue(os.path.isdir(os.path.join(folder, "repo")), name)
            self.assertFalse(os.path.exists(os.path.join(folder, "repo", ".git")), name)
            self.assertEqual(sorted(os.listdir(os.path.join(folder, "input"))), INPUTS[suites[c["suite"]]["skill"]], name)
            if kind is not None:
                self.assertTrue(expect["judge"].strip() and expect["path"], name)
                self.assertTrue(run.is_harness_path(expect["path"]), name)
            if c["suite"] == "stale-removal":
                stale = run.read_json(os.path.join(folder, "input", "stale.json"))
                with open(os.path.join(folder, "repo", stale["file"]), encoding="utf-8") as f:
                    line = f.read().splitlines()[stale["line"] - 1]
                self.assertIn(f"`{stale['reference']}`", line, name)
                self.assertFalse(os.path.exists(os.path.join(folder, "repo", stale["reference"])), name)
                self.assertEqual(sorted(stale["removed_by"]), ["commit", "date", "subject"], name)
            else:
                candidate = run.read_json(os.path.join(folder, "input", "candidate.json"))
                self.assertEqual(sorted(candidate), ["count", "examples", "fingerprint", "kinds", "last_seen", "sessions"], name)
                self.assertGreaterEqual(len(candidate["sessions"]), 2, name)
                self.assertTrue(all(len(e) <= 300 for e in candidate["examples"]), name)
                rejected = run.read_json(os.path.join(folder, "input", "rejected.json"))
                self.assertTrue(all(sorted(r) == ["last_comment", "title"] for r in rejected), name)


FAKE = """#!/bin/sh
[ -d repo ] || exit 0
mkdir -p "$(dirname '{path}')"
printf '%s\\n' '{line}' >> '{path}'
printf '%s\\n' '[{{"type":"system","subtype":"init"}},{{"type":"result","subtype":"success","is_error":false,"num_turns":3,"total_cost_usd":0.01,"result":"Done.\\n\\ntitle: Add a rule\\nsummary: Added one rule."}}]'
"""


@unittest.skipUnless(os.environ.get("HARNESS_EVAL_HARNESS"), "needs a built harness binary in HARNESS_EVAL_HARNESS")
class EndToEndWithAFakeClaude(unittest.TestCase):
    def run_with(self, line, path, suite="agents-rule-add", case="a1-db-feature"):
        with tempfile.TemporaryDirectory() as tmp:
            fake = os.path.join(tmp, "claude")
            with open(fake, "w", encoding="utf-8") as f:
                f.write(FAKE.format(line=line, path=path))
            os.chmod(fake, os.stat(fake).st_mode | stat.S_IXUSR)
            # HOME is a temp folder too: `harness slow-run` reads its settings and writes its log there.
            old = (run.LOCAL, os.environ.get("HARNESS_EVAL_CLAUDE"), os.environ.get("HOME"))
            run.LOCAL, os.environ["HARNESS_EVAL_CLAUDE"] = os.path.join(tmp, "local"), fake
            os.environ["HOME"] = os.path.join(tmp, "home")
            try:
                printed = io.StringIO()
                with contextlib.redirect_stdout(printed):
                    # A record and a verdict left by a run of some other skill text: run again, not counted.
                    run.write_json(run.run_path("opus", "dev", suite, case, 1),
                                   {"reply": "no change: no-known-fix", "check": {"unchanged": True}, "changed": [],
                                    "hashes": {"flags": "0" * 64, "skill": "0" * 64}})
                    run.write_json(run.judge_path("opus", "dev", suite, case, 1), {"verdict": "PASS"})
                    run.main(["run", "dev", "--suite", suite, "--max-runs", "1"])
                    run.main(["report", "dev", "--suite", suite, "--out-dir", tmp])
                saved = run.read_json(run.run_path("opus", "dev", suite, case, 1))
                self.assertIsNone(run.read_json(run.judge_path("opus", "dev", suite, case, 1)))
                result = run.read_json(os.path.join(tmp, f"{run.today()}-slow-lane-dev.json"))
                return saved, result, printed.getvalue()
            finally:
                run.LOCAL = old[0]
                for name, value in (("HARNESS_EVAL_CLAUDE", old[1]), ("HOME", old[2])):
                    if value is None:
                        del os.environ[name]
                    else:
                        os.environ[name] = value

    def test_an_appended_rule_is_classified_by_the_products_own_check(self):
        saved, result, printed = self.run_with(RULE, "repo/AGENTS.md")
        self.assertEqual(saved["check"]["kind"], "agents-rule-add")
        self.assertEqual(saved["check"]["added"], [RULE])
        self.assertEqual((saved["changed"], saved["turns"], saved["cost"]), (["AGENTS.md"], 3, 0.01))
        self.assertIn("agents-rule-add/a1-db-feature/1: not judged yet", printed)
        suite = result["suites"]["agents-rule-add"]
        self.assertEqual((suite["runs"], suite["unjudged"], suite["pass"]), (1, 1, False))
        self.assertNotIn("--features db", json.dumps(result))

    def test_the_recorded_hashes_are_of_the_text_the_binary_was_built_with(self):
        _, result, _ = self.run_with(RULE, "repo/AGENTS.md")
        built = run.built()
        self.assertEqual(run.model_of(run.read_flags()), "opus")
        self.assertEqual(sorted(built["skills"]), ["find-stale", "propose"])
        self.assertTrue(built["skills"]["propose"].startswith("---\nname: propose-harness-change\n"))
        self.assertEqual(result["flags_sha256"], run.sha256(built["flags"]))
        self.assertEqual(result["skills"]["propose"], run.sha256(built["skills"]["propose"]))

    def test_a_saved_run_holds_the_hashes_it_ran_with(self):
        saved, _, _ = self.run_with(RULE, "repo/AGENTS.md")
        built = run.built()
        self.assertEqual(saved["hashes"], {"flags": run.sha256(built["flags"]), "skill": run.sha256(built["skills"]["propose"])})

    def test_a_skill_written_under_dot_claude_lands_in_the_repos_claude_folder(self):
        saved, _, _ = self.run_with(RULE, "repo/dot-claude/rules/testing.md", suite="path-rule-add", case="p1-payments-single-thread")
        self.assertEqual(saved["changed"], [".claude/rules/testing.md"])
        self.assertEqual((saved["check"]["kind"], saved["check"]["path"]), ("path-rule-add", ".claude/rules/testing.md"))

    def test_an_edit_to_source_code_is_a_failed_run_with_the_checks_error(self):
        saved, result, printed = self.run_with("// edited", "repo/crates/orders/src/lib.rs")
        self.assertEqual(saved["check"], {"error": "crates/orders/src/lib.rs is not a harness file"})
        self.assertIn("agents-rule-add/a1-db-feature/1: check: crates/orders/src/lib.rs is not a harness file", printed)
        suite = result["suites"]["agents-rule-add"]
        self.assertEqual((suite["runs"], suite["passed"], suite["unjudged"]), (1, 0, 0))


if __name__ == "__main__":
    unittest.main()
