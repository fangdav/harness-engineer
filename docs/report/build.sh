#!/bin/bash
# Builds the report with tectonic and replaces docs/report/6.harness-engineer.pdf only when every
# check passes: the build worked, no overfull boxes, no undefined citations, and the course's
# page limits (the body ends by page 10; at most 15 pages in all).
# Usage: bash docs/report/build.sh [folder for the build files]   (needs tectonic and poppler)
set -uo pipefail
R=$(cd "$(dirname "$0")" && pwd)
S=${1:-$(mktemp -d)}
stop() { echo "NOT REPLACED: $1"; exit 1; }
mkdir -p "$S" && rm -f "$S/report.pdf" "$S/report.log" "$S/report.bbl" || stop "cannot use $S"
cd "$R" || stop "no report folder"
tectonic --outdir "$S" --keep-logs --keep-intermediates report.tex >"$S/tectonic.out" 2>&1 \
  || { tail -5 "$S/tectonic.out"; stop "tectonic failed"; }
cd "$S" || stop "no build folder"
[ -s report.pdf ] && [ -s report.log ] || stop "tectonic wrote no PDF or no log"
n=$(pdfinfo report.pdf | awk '/^Pages/ {print $2}')
[[ "$n" =~ ^[0-9]+$ ]] || stop "could not count the pages"
over=$(grep -c 'Overfull' report.log)
undefined=$(grep -ci 'undefined' report.log)
echo "pages: $n; overfull boxes: $over; undefined references or citations: $undefined; reference entries: $(grep -c '\\bibitem' report.bbl)"
[ "$over" -eq 0 ] || stop "overfull boxes"
[ "$undefined" -eq 0 ] || stop "undefined references or citations"
rp=""
for p in $(seq 1 "$n"); do
  if pdftotext -f "$p" -l "$p" report.pdf - | grep -qx "References"; then rp=$p; break; fi
done
[ -n "$rp" ] || stop "could not find the References heading"
page=$(pdftotext -f "$rp" -l "$rp" -layout report.pdf -) || stop "could not read page $rp"
echo "$page" | grep -q "References" || stop "could not read page $rp"
before=$(echo "$page" | cut -c1-72 | awk '/^References/ {exit} NF {c++} END {print c+0}')
echo "references start on page $rp after $before line(s) in the left column (the running head is 1)"
{ [ "$rp" -le 10 ] || { [ "$rp" -eq 11 ] && [ "$before" -le 1 ]; }; } || stop "PAGE LIMITS BROKEN: the body runs past page 10"
[ "$n" -le 15 ] || stop "PAGE LIMITS BROKEN: more than 15 pages"
cp report.pdf "$R/6.harness-engineer.pdf" || stop "could not copy the PDF"
echo "PAGE LIMITS OK: copied to docs/report/6.harness-engineer.pdf"
