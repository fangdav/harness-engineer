"""Tests for the harness's pure parts: the run matrix, grading by planted token, the synthetic
gate, the real-session metrics and the decision rule. No model, server or database is used.

Run: python3 -I evals/condenser/test_ablation.py
"""
import contextlib
import filecmp
import io
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import ablation  # noqa: E402
import make_cases  # noqa: E402


def memory(text, source="engine"):
    return {"name": "a-memory", "description": "about the repo", "body": text, "source": source}


def run(arm, case, memories, failed=False):
    return {"arm": arm, "case": case, "rep": 1, "failed": failed, "report": None, "memories": memories}


EXPECTED = {slug: ablation.read_json(os.path.join(HERE, "cases", slug, "expected.json"))
            for slug in sorted(os.listdir(os.path.join(HERE, "cases")))}


def perfect_runs():
    """Every arm files exactly the lessons it can see."""
    return [run(arm, slug, [memory(l["token"]) for l in case["lessons"] if arm in l["arms"]])
            for arm in ablation.ARMS for slug, case in EXPECTED.items()]


class Matrix(unittest.TestCase):
    def test_sizes_match_the_registered_study(self):
        six, eight = [f"c{i}" for i in range(6)], [f"s{i}" for i in range(8)]
        self.assertEqual(len(ablation.matrix("synthetic", six)), 36)
        self.assertEqual(len(ablation.matrix("dev", eight)), 96)
        self.assertEqual(len(ablation.matrix("holdout", eight)), 48)

    def test_order_is_shuffled_but_the_same_every_time(self):
        cases = [f"c{i}" for i in range(6)]
        first = ablation.matrix("synthetic", cases)
        self.assertEqual(first, ablation.matrix("synthetic", list(reversed(cases))))
        self.assertNotEqual(first, sorted(first))
        self.assertEqual(sorted(first), [(a, c, 1) for a in sorted(ablation.ARMS) for c in cases])
        self.assertEqual({rep for _, _, rep in ablation.matrix("dev", cases)}, {1, 2})

    def test_dry_run_prints_the_matrix_marks_finished_runs_and_calls_nothing(self):
        with tempfile.TemporaryDirectory() as tmp:
            old_local, ablation.LOCAL = ablation.LOCAL, tmp
            old_sh, ablation.sh = ablation.sh, lambda *a, **k: self.fail("a dry run must not start any program")
            try:
                done = ablation.matrix("synthetic", EXPECTED)[0]
                ablation.write_json(ablation.result_path("synthetic", *done), run(done[0], done[1], []))
                out = io.StringIO()
                with contextlib.redirect_stdout(out):
                    ablation.main(["run", "synthetic", "--dry-run", "--max-runs", "1"])
            finally:
                ablation.LOCAL, ablation.sh = old_local, old_sh
        lines = out.getvalue().splitlines()
        self.assertEqual(len(lines), 37)
        self.assertTrue(lines[0].startswith(f"{done[0]} {done[1]} r1 done"), lines[0])
        self.assertEqual(sum(" pending" in l for l in lines[:36]), 35)
        self.assertEqual(lines[36], "synthetic: 36 runs, 1 done, 35 pending (seed 20261202); no model was called")


class Synthetic(unittest.TestCase):
    def test_a_lesson_is_found_by_its_token_in_any_field_of_a_filed_memory(self):
        self.assertTrue(ablation.found("amber-tally-41", [memory("Set LEDGER_PROFILE to Amber-Tally-41.")]))
        self.assertTrue(ablation.found("amber-tally-41", [{"name": "ledger-profile-amber-tally-41", "description": "", "body": "", "source": "engine"}]))
        self.assertFalse(ablation.found("amber-tally-41", [memory("Set LEDGER_PROFILE to amber-tally-4.")]))
        self.assertFalse(ablation.found("amber-tally-41", [memory("amber-tally-41", source="import")]), "a seed is not a filed memory")
        self.assertFalse(ablation.found("amber-tally-41", []))

    def test_arms_that_file_what_they_can_see_pass_the_gate(self):
        graded = ablation.grade_synthetic(perfect_runs(), EXPECTED)
        self.assertEqual(graded["a0"]["recall_by_kind"]["L-talk"], {"found": 6, "planted": 6})
        self.assertEqual(graded["a0"]["recall_by_kind"]["L-ok-far"], {"found": 0, "planted": 6})
        self.assertEqual((graded["a0"]["visible_found"], graded["a0"]["visible_planted"]), (10, 10))
        self.assertEqual((graded["a4"]["visible_found"], graded["a4"]["visible_planted"]), (28, 28))
        self.assertEqual((graded["a5"]["visible_found"], graded["a5"]["visible_planted"]), (30, 30))
        self.assertEqual((graded["a3"]["seeded_runs"], graded["a3"]["seeded_talk_filed_again"]), (2, 2))
        gate = ablation.synthetic_gate(graded, 6)
        self.assertEqual({arm: v["pass"] for arm, v in gate.items()}, {arm: True for arm in ablation.ARMS})

    def test_a_seeded_lesson_is_not_one_to_find_and_no_session_asks_for_more_than_the_cap(self):
        seeded, plain = "checkout-coupons", "ledger-settlement"
        tokens = {slug: {l["kind"]: l["token"] for l in EXPECTED[slug]["lessons"]} for slug in (seeded, plain)}
        # a0 on a seeded session: only L-error is left to find, and filing L-talk again earns nothing.
        graded = ablation.grade_synthetic([run("a0", seeded, [memory(tokens[seeded]["L-talk"])])], EXPECTED)
        self.assertEqual((graded["a0"]["visible_found"], graded["a0"]["visible_planted"]), (0, 1))
        self.assertEqual(graded["a0"]["seeded_talk_filed_again"], 1)
        # a5 sees six lessons and may file five: five found is the whole session.
        five = [memory(t) for kind, t in tokens[plain].items() if kind != "L-ok-far"]
        graded = ablation.grade_synthetic([run("a5", plain, five)], EXPECTED)
        self.assertEqual((graded["a5"]["visible_found"], graded["a5"]["visible_planted"]), (5, 5))
        graded = ablation.grade_synthetic([run("a5", plain, five[:3])], EXPECTED)
        self.assertEqual((graded["a5"]["visible_found"], graded["a5"]["visible_planted"]), (3, 5))

    def test_the_gate_fails_an_arm_that_finds_too_little_or_has_runs_missing(self):
        runs = [r for r in perfect_runs() if not (r["arm"] == "a2" and r["case"] == "notify-email")]
        for r in runs:
            if r["arm"] == "a4":
                r["memories"] = r["memories"][:3]
            if r["arm"] == "a3":
                r["memories"] = r["memories"][:2] if r["case"] in ("notify-email", "search-index", "inventory-sync") else r["memories"]
        gate = ablation.synthetic_gate(ablation.grade_synthetic(runs, EXPECTED), 6)
        self.assertEqual(gate["a4"], {"pass": False, "reasons": ["found 16 of 28 visible lessons"]})
        self.assertEqual(gate["a3"], {"pass": True, "reasons": []}, "13 of 16 is over the 80% line")
        self.assertEqual(gate["a2"], {"pass": False, "reasons": ["5 of 6 runs"]})
        self.assertTrue(gate["a5"]["pass"])
        nothing = [run(arm, slug, [], failed=True) for arm in ablation.ARMS for slug in EXPECTED]
        graded = ablation.grade_synthetic(nothing, EXPECTED)
        self.assertEqual(graded["a1"]["failures"], 6)
        self.assertEqual(ablation.synthetic_gate(graded, 6)["a1"],
                         {"pass": False, "reasons": ["found 0 of 16 visible lessons"]})

    def test_the_gate_fails_a0_when_it_finds_a_lesson_only_other_arms_can_see(self):
        runs = perfect_runs()
        leak = next(r for r in runs if r["arm"] == "a0" and r["case"] == "ledger-settlement")
        leak["memories"].append(memory("the checkpoint store is frost-lantern-12"))
        gate = ablation.synthetic_gate(ablation.grade_synthetic(runs, EXPECTED), 6)
        self.assertEqual(gate["a0"], {"pass": False, "reasons": ["a0 found 1 lessons it cannot see"]})

    def test_the_committed_cases_are_what_make_cases_writes(self):
        with tempfile.TemporaryDirectory() as tmp:
            with contextlib.redirect_stdout(io.StringIO()):
                make_cases.main(tmp)
            for slug in EXPECTED:
                for name in ("transcript.jsonl", "expected.json"):
                    self.assertTrue(filecmp.cmp(os.path.join(tmp, slug, name), os.path.join(HERE, "cases", slug, name), shallow=False), f"{slug}/{name}: run make_cases.py")
            self.assertEqual(sorted(os.listdir(tmp)), sorted(EXPECTED))


def label(arm, rep, useful, fact):
    return {"arm": arm, "rep": rep, "name": f"m-{arm}-{rep}-{fact}", "useful": useful, "fact": fact}


class Real(unittest.TestCase):
    def test_recall_precision_and_duplicates_follow_the_registered_definitions(self):
        labels = {
            # Gold facts are 1 and 2. a0 covers one of two; a5 covers both, files a duplicate and a useless one.
            "s1": [label("a0", 1, True, 1),
                   label("a5", 1, True, 1), label("a5", 1, True, 1), label("a5", 1, True, 2), label("a5", 1, False, 3)],
            # No useful memory at all: left out of recall and counted.
            "s2": [label("a0", 1, False, 1)],
        }
        got = ablation.grade_real("holdout", labels)
        self.assertEqual((got["sessions"], got["sessions_without_gold"], got["noise_band"]), (2, 1, None))
        self.assertEqual(got["arms"]["a0"], {"recall": 0.5, "precision": 0.5, "duplicates": 0.0, "filed": 1.0})
        self.assertEqual(got["arms"]["a5"], {"recall": 1.0, "precision": 0.75, "duplicates": 0.5, "filed": 2.0})
        self.assertEqual(got["arms"]["a1"], {"recall": 0.0, "precision": None, "duplicates": 0.0, "filed": 0.0})

    def test_dev_averages_two_repeats_and_measures_the_noise_between_them(self):
        labels = {"s1": [label("a0", 1, True, 1), label("a0", 1, True, 2), label("a0", 2, True, 1)]}
        got = ablation.grade_real("dev", labels)
        self.assertEqual(got["arms"]["a0"]["recall"], 0.75)
        # a0 differs by 0.5 between its repeats; the other five arms file nothing both times.
        self.assertAlmostEqual(got["noise_band"], 0.5 / 6)

    def test_sessions_are_selected_by_the_registered_rule(self):
        def candidates(n):
            return [{"path": f"/t/{i}.jsonl", "user_prompts": 5, "a5_bytes": 1000} for i in range(n)]
        pm = candidates(10)
        pm[1]["user_prompts"] = 2
        pm[2]["a5_bytes"] = 600_001
        with mock.patch.object(ablation, "REPOS", ["pear-shop", "fig-notes"]):
            chosen = ablation.select_sessions({"pear-shop": pm, "fig-notes": candidates(3)})
        self.assertEqual([c["path"] for c in chosen if c["repo"] == "pear-shop"],
                         [f"/t/{i}.jsonl" for i in (0, 3, 4, 5, 6, 7, 8, 9)])
        self.assertEqual([(c["id"], c["split"]) for c in chosen][:3], [("p01", "dev"), ("p02", "holdout"), ("p03", "dev")])
        self.assertEqual([(c["id"], c["split"]) for c in chosen][8:], [("f01", "dev"), ("f02", "holdout"), ("f03", "dev")])


class Decision(unittest.TestCase):
    SIZE = {"a0": 100, "a1": 110, "a2": 130, "a3": 200, "a4": 240, "a5": 400}

    def decide(self, recall, precision=None, noise=0.0):
        precision = precision or {arm: 0.8 for arm in recall}
        return ablation.decide(recall, precision, self.SIZE, noise)

    def test_the_cheapest_arm_within_five_percent_of_the_best_wins(self):
        recall = {"a0": 0.50, "a1": 0.57, "a2": 0.58, "a3": 0.60, "a4": 0.59, "a5": 0.60}
        self.assertEqual(self.decide(recall), (["a1", "a2", "a3", "a4", "a5"], "a1"))
        recall["a1"] = 0.56
        self.assertEqual(self.decide(recall), (["a2", "a3", "a4", "a5"], "a2"))

    def test_a_noise_band_wider_than_five_percent_widens_the_margin(self):
        recall = {"a0": 0.50, "a1": 0.52, "a2": 0.58, "a3": 0.60, "a4": 0.59, "a5": 0.60}
        self.assertEqual(self.decide(recall, noise=0.10)[1], "a0")
        self.assertEqual(self.decide(recall, noise=0.09)[1], "a1")

    def test_an_arm_more_than_five_points_less_precise_than_a0_does_not_qualify(self):
        recall = {arm: 0.6 for arm in self.SIZE}
        precision = {"a0": 0.80, "a1": 0.74, "a2": 0.75, "a3": 0.9, "a4": 0.9, "a5": None}
        self.assertEqual(self.decide(recall, precision), (["a0", "a2", "a3", "a4"], "a0"))
        recall["a0"] = 0.1
        self.assertEqual(self.decide(recall, precision), (["a2", "a3", "a4"], "a2"))

    def test_no_recall_at_all_decides_nothing(self):
        self.assertEqual(self.decide({arm: None for arm in self.SIZE}), ([], None))


class Report(unittest.TestCase):
    def test_a_report_with_one_empty_synthetic_run_fails_the_gate_and_names_no_default(self):
        with tempfile.TemporaryDirectory() as tmp:
            old_local, ablation.LOCAL = ablation.LOCAL, os.path.join(tmp, "local")
            old_sh, ablation.sh = ablation.sh, lambda *a, **k: type("Done", (), {"stdout": "9.9.9 (fake)\n"})()
            try:
                arm, case, rep = ablation.matrix("synthetic", EXPECTED)[0]
                ablation.write_json(ablation.result_path("synthetic", arm, case, rep), run(arm, case, []))
                with contextlib.redirect_stdout(io.StringIO()):
                    ablation.main(["report", "--out-dir", tmp])
            finally:
                ablation.LOCAL, ablation.sh = old_local, old_sh
            written = sorted(f for f in os.listdir(tmp) if f.endswith(("md", "json")))
            self.assertEqual(len(written), 2)
            result = ablation.read_json(os.path.join(tmp, written[0]))
            with open(os.path.join(tmp, written[1]), encoding="utf-8") as f:
                text = f.read()
        self.assertEqual(result["decision"], {"chosen": None, "qualifying": [], "why_not": "dev or holdout is not complete", "gate_set_aside": True})
        self.assertFalse(result["synthetic"]["gate"][arm]["pass"])
        self.assertIn("1 of 6 runs", result["synthetic"]["gate"][arm]["reasons"])
        self.assertIn("**Not decided: dev or holdout is not complete.**", text)
        self.assertIn("The synthetic gate failed. By the 2026-12-07 amendment", text)
        self.assertIn(f"| {arm} | 1 | 0 |", text)


if __name__ == "__main__":
    unittest.main()
