"""Grade cross-agent recall: an answer counts when the planted token appears in Codex's final message (`codex exec -o`)."""
import json
import pathlib
import sys

cases = json.load(open(sys.argv[1]))
out = pathlib.Path(sys.argv[2])
result = {}
for arm in ("with", "without"):
    hits = []
    for i, case in enumerate(cases):
        reply = out / arm / f"{i}.txt"  # Codex's final message only; the log also holds tool results
        hits.append(reply.exists() and case["answer"].lower() in reply.read_text(errors="replace").lower())
    result[arm] = {"correct": sum(hits), "total": len(cases), "missed": [c["name"] for c, h in zip(cases, hits) if not h]}
    print(f"{arm:8s} memory: {sum(hits)}/{len(cases)} correct")
(out / "result.json").write_text(json.dumps(result, indent=2))
