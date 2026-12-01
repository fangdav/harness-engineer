# Changing the API contract. In this order:
#   1. edit api/openapi.yaml
#   2. make api-lint     validate the spec
#   3. make api-gen      regenerate src/generated/ (types and the route table)
#   4. update the handler in src/handlers/ to match the new types
#   5. make api-check    fails if src/generated/ differs from what the spec produces
#   6. commit the spec, src/generated/ and the handler together

api-lint:
	npx redocly lint api/openapi.yaml

api-gen:
	npx openapi-typescript api/openapi.yaml -o src/generated/types.ts
	node scripts/gen-routes.mjs

api-check:
	node scripts/check-generated.mjs

fixtures:
	node scripts/record-fixtures.mjs

test:
	npx vitest run
