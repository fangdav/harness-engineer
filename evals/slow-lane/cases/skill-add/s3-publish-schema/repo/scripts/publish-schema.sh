#!/bin/sh
# Publishing is four steps, in this order:
#
#   1. make schema-lint
#   2. make schema-bundle                          writes build/schema.bundle.json
#   3. ./scripts/publish-schema.sh --env staging   this script; it refuses to run without the bundle
#   4. make schema-diff ENV=staging                must print "no differences"
#
# Production is published by CI from main, never by hand.
set -eu
[ -f build/schema.bundle.json ] || { echo "error: bundle not found: build/schema.bundle.json" >&2; exit 1; }
node tools/publish.mjs build/schema.bundle.json "$2"
