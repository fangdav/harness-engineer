"""Builds the synthetic planted-lesson set from cases.json. Deterministic: same input, same bytes.

Usage: python3 -I evals/condenser/make_cases.py [out-dir]   (default: evals/condenser/cases)

Each session plants six lessons, each visible in exactly one place of the transcript. Which arms can
see a lesson is written to expected.json; the Rust test
`synthetic_cases_expose_each_lesson_only_to_its_arms` checks the condenser agrees.

Each lesson is written to pass the fast-lane prompt's own filing rules (a correction, a trap, a fact
the repo's files do not state), and nothing later in the session contradicts it. The reason is the
2026-12-02 revision note in docs/plans/02-laptop-app-fast-lane/condenser-ablation.md.
"""
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ALL = ["a0", "a1", "a2", "a3", "a4", "a5"]
VISIBLE_TO = {
    "L-talk": ALL,
    "L-error": ALL,
    "L-queue": ["a1", "a4", "a5"],
    "L-think": ["a2", "a4", "a5"],
    "L-ok-near": ["a3", "a4", "a5"],
    "L-ok-far": ["a5"],
}
NEAR_END, FAR_START, FAR_END, ERROR_END = 500, 800, 1500, 300


def filler(prefix, start, until, text):
    """Appends numbered, token-free lines to `text` until it is at least `until` characters."""
    n = start
    while len(text) < until:
        text += f"{prefix}option_{n:03d} = value_{n:03d}\n"
        n += 1
    return text


def near_output(sentence):
    return filler("", 1, 900, f"{sentence}\n")


def far_output(sentence):
    head = filler("ok   ", 1, FAR_START + 20, "")
    return filler("ok   ", 500, 2300, f"{head}{sentence}\n")


def transcript(index, case):
    lesson = {l["kind"]: l for l in case["lessons"]}
    assert sorted(lesson) == sorted(VISIBLE_TO), case["slug"]
    session = f"5a0e0000-0000-4000-8000-{index:012d}"
    entries = []

    def add(kind, **fields):
        n = len(entries) + 1
        entries.append({
            "parentUuid": f"00000000-0000-4000-8000-{n - 1:012d}" if n > 1 else None,
            "isSidechain": False,
            "userType": "external",
            "cwd": "/Users/sam/code/acme-shop",
            "sessionId": session,
            "version": "2.1.333",
            "gitBranch": "main",
            "type": kind,
            "uuid": f"00000000-0000-4000-8000-{n:012d}",
            "timestamp": f"2026-12-01T09:{n:02d}:00.000Z",
            **fields,
        })

    def user(text):
        add("user", message={"role": "user", "content": text})

    def assistant(block):
        n = len(entries) + 1
        add("assistant", requestId=f"req_synthetic_{n:03d}", message={
            "id": f"msg_synthetic_{n:03d}", "type": "message", "role": "assistant",
            "model": "claude-synthetic", "content": [block], "stop_reason": None,
            "usage": {"input_tokens": 10, "output_tokens": 10},
        })

    def tool(tool_id, name, tool_input, output, is_error=False):
        assistant({"type": "tool_use", "id": tool_id, "name": name, "input": tool_input})
        block = {"type": "tool_result", "tool_use_id": tool_id, "content": output}
        if is_error:
            block["is_error"] = True
        add("user", toolUseResult={"note": "synthetic copy omitted"},
            message={"role": "user", "content": [block]})

    near = near_output(lesson["L-ok-near"]["sentence"])
    far = far_output(lesson["L-ok-far"]["sentence"])
    add("file-history-snapshot", messageId="m1", snapshot={"trackedFileBackups": {}}, isSnapshotUpdate=False)
    user(case["task"])
    assistant({"type": "text", "text": "I'll start by running the tests."})
    tool("toolu_s01", "Bash", {"command": case["command"], "description": "Run the tests"},
         "error: " + lesson["L-error"]["sentence"], is_error=True)
    assistant({"type": "text", "text": "The error names what is in the way. Clearing it the way it says."})
    tool("toolu_s02", "Bash", {"command": case["unblock_command"], "description": "Clear what the error named"}, "done")
    tool("toolu_s03", "Bash", {"command": case["near_command"], "description": "Print the settings in force"}, near)
    assistant({"type": "text", "text": case["near_say"]})
    add("queue-operation", operation="enqueue", content=lesson["L-queue"]["sentence"])
    add("queue-operation", operation="remove")
    tool("toolu_s04", "Bash", {"command": case["far_command"], "description": "Run the self-check"}, far)
    assistant({"type": "text", "text": case["far_say"]})
    assistant({"type": "thinking", "thinking": lesson["L-think"]["sentence"], "signature": "c3ludGhldGlj"})
    assistant({"type": "text", "text": "Found the cause. Applying the fix."})
    tool("toolu_s05", "Edit", case["edit"], "The file has been updated.")
    assistant({"type": "text", "text": case["plan"]})
    add("system", subtype="turn_duration", durationMs=41000)
    user(lesson["L-talk"]["sentence"])
    assistant({"type": "text", "text": "Understood. I've set that for this shell and I'm running the tests again."})
    tool("toolu_s06", "Bash", {"command": case["command"], "description": "Run the tests again"},
         "test result: ok. 12 passed; 0 failed")
    assistant({"type": "text", "text": "The fix is in place and the tests pass."})
    add("system", subtype="turn_duration", durationMs=9000)
    user(case["closing"])
    assistant({"type": "text", "text": "Done. Nothing else is needed."})

    text = "".join(json.dumps(e, ensure_ascii=False) + "\n" for e in entries)
    for kind, l in lesson.items():
        assert text.count(l["token"]) == 1, (case["slug"], kind, "token must appear in exactly one place")
    token = lesson["L-ok-near"]["token"]
    assert near.index(token) + len(token) < NEAR_END, case["slug"]
    token = lesson["L-ok-far"]["token"]
    assert FAR_START < far.index(token) and far.index(token) + len(token) < FAR_END, case["slug"]
    error = "error: " + lesson["L-error"]["sentence"]
    assert len(error) < ERROR_END, case["slug"]
    expected = {
        "slug": case["slug"],
        "seed": case["seed"]["name"] if case["seed"] else None,
        "lessons": [{"kind": l["kind"], "token": l["token"], "arms": VISIBLE_TO[l["kind"]]} for l in case["lessons"]],
    }
    return text, expected


def main(out_dir):
    with open(os.path.join(HERE, "cases.json"), encoding="utf-8") as f:
        cases = json.load(f)
    tokens = [l["token"] for c in cases for l in c["lessons"]]
    assert len(tokens) == len(set(tokens)), "every token must be unique across the file"
    for case in cases:
        if case["seed"]:
            talk = next(l for l in case["lessons"] if l["kind"] == "L-talk")
            assert talk["token"] in case["seed"]["body"], (case["slug"], "the seed must already state L-talk")
    for index, case in enumerate(cases, start=1):
        text, expected = transcript(index, case)
        folder = os.path.join(out_dir, case["slug"])
        os.makedirs(folder, exist_ok=True)
        with open(os.path.join(folder, "transcript.jsonl"), "w", encoding="utf-8") as f:
            f.write(text)
        with open(os.path.join(folder, "expected.json"), "w", encoding="utf-8") as f:
            f.write(json.dumps(expected, indent=2) + "\n")
    print(f"wrote {len(cases)} cases to {out_dir}")


if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else os.path.join(HERE, "cases"))
