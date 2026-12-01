# AGENTS.md

acme-shop-warehouse: talks to the warehouse partner for acme-shop. Go 1.23.

Read `.agent/rules/integrations.md` before touching anything under `services/`.

- Stock counts are `int32`; a negative count is an error.
- Run `go test ./...` before finishing.
