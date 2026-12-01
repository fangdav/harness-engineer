#!/usr/bin/env bash
set -euo pipefail
for f in db/migrations/*.sql; do psql "$LOYALTY_DB" -f "$f"; done
