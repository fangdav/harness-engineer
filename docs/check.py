#!/usr/bin/env python3
"""Checks the tracked markdown files: every relative link leads to a file, and every
`path:line` citation of a file in this repository names a line that file has.

It cannot tell whether the cited line still says what the sentence claims; `--show FILE`
prints each cited line of one file beside its claim, for a person to read.

Run from anywhere: python3 docs/check.py [--show docs/plans/04-menubar-ui/spec.md]
"""
import os
import re
import subprocess
import sys

root = subprocess.check_output(["git", "rev-parse", "--show-toplevel"], text=True).strip()
os.chdir(root)
tracked = subprocess.check_output(["git", "ls-files"], text=True).split()
LINK = re.compile(r"\]\(([^)#\s]+)(?:#[^)]*)?\)")
CITE = re.compile(r"`((?:\.\./)*[\w./-]+\.(?:rs|swift|sh|toml|py|md|yaml|yml|json|sql)):(\d+)`")
FENCE = re.compile(r"^```.*?^```", re.S | re.M)


def cited(doc, path):
    """The tracked files a citation can mean: the path as written, or its file name."""
    here = os.path.normpath(os.path.join(os.path.dirname(doc), path))
    exact = [t for t in tracked if t in (here, path)]
    return exact or [t for t in tracked if t.endswith("/" + path.split("/")[-1])]


def lines(path):
    with open(path, errors="ignore") as f:
        return f.read().split("\n")


def show(doc):
    for number, text in enumerate(lines(doc), 1):
        for m in CITE.finditer(text):
            found = cited(doc, m.group(1))
            if len(found) != 1:
                continue
            source, at = lines(found[0]), int(m.group(2))
            claim = " ".join(text[max(0, m.start() - 90) : m.start()].split())
            now = source[at - 1].strip()[:90] if at <= len(source) else "PAST THE END"
            print(f"{number}: …{claim} | {m.group(1)}:{at} => {now}")


def check():
    problems = []
    for doc in (t for t in tracked if t.endswith(".md")):
        text = open(doc).read()
        # A link inside a code block is an example, written for where it will be pasted.
        for m in LINK.finditer(FENCE.sub("", text)):
            if not re.match(r"[a-z]+:", m.group(1)):
                target = os.path.normpath(os.path.join(os.path.dirname(doc), m.group(1)))
                if not os.path.exists(target):
                    problems.append(f"{doc}: link to {m.group(1)} leads nowhere")
        for m in CITE.finditer(text):
            # A file name this repository does not have is another project's file.
            found = cited(doc, m.group(1))
            if found and all(int(m.group(2)) > len(lines(f)) for f in found):
                problems.append(f"{doc}: {m.group(1)}:{m.group(2)} is past the end of the file")
    print("\n".join(problems) or "links and citations: ok")
    return 1 if problems else 0


if __name__ == "__main__":
    if sys.argv[1:2] == ["--show"]:
        show(sys.argv[2])
    else:
        sys.exit(check())
