#!/usr/bin/env bash
set -euo pipefail
version="$(date -u +%Y%m%d%H%M%S)"
name="$1"
touch "migrations/${version}_${name}.up.sql" "migrations/${version}_${name}.down.sql"
printf '%s %s\n' "$version" "$name" >> migrations/manifest.txt
