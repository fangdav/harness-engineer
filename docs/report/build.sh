#!/bin/bash
# Builds the report with tectonic and checks it: no overfull boxes, no undefined citations, and
# the page limits of the course (the body ends by page 10; at most 15 pages in all).
# Usage: bash docs/report/build.sh [folder for the build files]   (needs tectonic and poppler)
set -uo pipefail
R=$(cd "$(dirname "$0")" && pwd)
S=${1:-$(mktemp -d)}
mkdir -p "$S"
cd "$R" || exit 1
tectonic --outdir "$S" --keep-logs --keep-intermediates report.tex 2>&1 | grep -i "error\|overfull\|undefined\|multiply" | head -20
cd "$S" || exit 1
[ -f report.pdf ] || { echo "no pdf"; exit 1; }
n=$(pdfinfo report.pdf | awk '/Pages/ {print $2}')
echo "pages: $n"
echo "overfull boxes in the log: $(grep -c 'Overfull' report.log)"
echo "undefined references or citations: $(grep -c 'undefined' report.log)"
echo "reference entries: $(grep -c '\\bibitem' report.bbl)"
rp=$(for p in $(seq 1 "$n"); do pdftotext -f "$p" -l "$p" report.pdf - | grep -qx "References" && echo "$p" && break; done)
before=$(pdftotext -f "$rp" -l "$rp" -layout report.pdf - | cut -c1-72 | awk '/^References/ {exit} NF {c++} END {print c+0}')
echo "references start on page $rp after $before line(s) in the left column (the running head is 1)"
if { [ "$rp" -le 10 ] || { [ "$rp" -eq 11 ] && [ "$before" -le 1 ]; }; } && [ "$n" -le 15 ]; then
  cp report.pdf "$R/6.harness-engineer.pdf"
  echo "PAGE LIMITS OK: copied to docs/report/6.harness-engineer.pdf"
else
  echo "PAGE LIMITS BROKEN: the PDF in docs/report was not replaced"
  exit 1
fi
