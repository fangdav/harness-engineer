# Agent notes: acme-shop-inventory

A Go service that tracks stock levels.

- Keep packages small; one responsibility each.
- Errors are wrapped with `fmt.Errorf("...: %w", err)`.
- Never commit credentials.
