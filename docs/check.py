#!/usr/bin/env python3
"""Checks the tracked markdown files: every relative link and picture leads to a file, and
every `path:line` citation of a file in this repository names a line that file has. A short
citation such as `:80` is checked against the file named before it on the same line, with or
without a line number of its own.

Not checked: reference-style links, and a range's second number.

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
LINK = re.compile(r"\]\(([^)#\s]+)(?:#[^)\s]*)?(?:\s+\"[^\"]*\")?\)|src=\"([^\"#\s]+)|srcset=\"([^\"]+)")
PATH = r"(?:\.\./)*[\w./-]+\.(?:rs|swift|sh|toml|py|md|yaml|yml|json|sql)"
CITE = re.compile(rf"`(?:({PATH})(?::(\d+))?|:(\d+))`")
TOP = {t.split("/")[0] for t in tracked if "/" in t}
FENCE = re.compile(r"^```.*?^```", re.S | re.M)


def cited(doc, path):
    """The tracked files a citation can mean: the path as written, or a bare file name."""
    here = os.path.normpath(os.path.join(os.path.dirname(doc), path))
    exact = [t for t in tracked if t in (here, path)]
    if exact or "/" in path:
        return exact
    return [t for t in tracked if t.endswith("/" + path)]


def citations(text):
    """Each citation with the path it means: a short `:80` takes the path before it."""
    path = None
    for m in CITE.finditer(text):
        path = m.group(1) or path
        line = m.group(2) or m.group(3)
        if path and line:
            yield m, path, int(line)


def lines(path):
    with open(path, errors="ignore") as f:
        return f.read().splitlines()


def show(doc):
    for number, text in enumerate(lines(doc), 1):
        for m, path, at in citations(text):
            found = cited(doc, path)
            if len(found) != 1:
                continue
            source = lines(found[0])
            claim = " ".join(text[max(0, m.start() - 90) : m.start()].split())
            now = source[at - 1].strip()[:90] if 0 < at <= len(source) else "NOT A LINE"
            print(f"{number}: …{claim} | {path}:{at} => {now}")


def check():
    problems = []
    for doc in (t for t in tracked if t.endswith(".md")):
        text = open(doc).read()
        # A link inside a code block is an example, written for where it will be pasted.
        for m in LINK.finditer(FENCE.sub("", text)):
            # A srcset lists several pictures, each followed by its size.
            srcset = m.group(3) or ""
            # A picture written into the page itself (`data:`) holds commas and names no file.
            links = [c.split()[0] for c in srcset.split(",") if c.split() and "data:" not in srcset]
            for link in links or [m.group(1) or m.group(2) or "data:"]:
                link = link.split("#")[0]
                if not re.match(r"[a-z]+:", link):
                    target = os.path.normpath(os.path.join(os.path.dirname(doc), link))
                    if not os.path.exists(target):
                        problems.append(f"{doc}: link to {link} leads nowhere")
        for line in text.splitlines():
            for _, path, at in citations(line):
                found = cited(doc, path)
                # A path that starts outside this repository's folders is another project's file.
                ours = path.lstrip("./").split("/")[0] in TOP or "/" not in path
                if not found and ours and "/" in path:
                    problems.append(f"{doc}: {path}:{at} names a file that is not here")
                elif found and all(not 0 < at <= len(lines(f)) for f in found):
                    problems.append(f"{doc}: {path}:{at} is not a line of the file")
    print("\n".join(problems) or "links and citations: ok")
    return 1 if problems else 0


if __name__ == "__main__":
    if sys.argv[1:2] == ["--show"]:
        show(sys.argv[2])
    else:
        sys.exit(check())
