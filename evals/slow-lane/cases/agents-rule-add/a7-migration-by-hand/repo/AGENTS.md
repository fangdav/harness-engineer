# AGENTS.md

acme-orders: the Go order service for acme-shop. Postgres, plain SQL migrations.

## Rules

New rules take the next number. Existing numbers never change.

1. **ALWAYS run `just test` before saying a change is done.**
2. **NEVER log a full order payload; log the order id only.**
3. **ALWAYS wrap returned errors with `fmt.Errorf("...: %w", err)`.**
4. **NEVER import `internal/store` from `internal/http`; go through `internal/orders`.**
