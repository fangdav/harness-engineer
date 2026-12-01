#!/bin/sh
# Adding a supplier takes four steps. This script is only the first.
#
#   1. ./scripts/new-supplier.sh <slug>      scaffolds suppliers/<slug>/ with a parser and a test
#   2. add the slug to suppliers/registry.toml (the tests refuse a supplier that is not listed)
#   3. npm run gen:types                     regenerates types/suppliers.d.ts from the registry
#   4. npm test -- suppliers/<slug>
set -eu
slug="$1"
mkdir -p "suppliers/$slug"
cp templates/parser.ts "suppliers/$slug/parser.ts"
cp templates/parser.test.ts "suppliers/$slug/parser.test.ts"
