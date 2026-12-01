.PHONY: schema-lint schema-bundle schema-diff

schema-lint:
	node tools/lint.mjs schemas

schema-bundle:
	node tools/bundle.mjs schemas build/schema.bundle.json

schema-diff:
	node tools/diff.mjs build/schema.bundle.json $(ENV)
