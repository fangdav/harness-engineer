# AGENTS.md

acme-shop-notifier: sends order notifications for acme-shop. Go 1.23.

- Every outbound message goes through `internal/send`; nothing else opens a connection.
- Templates are in `templates/`; keep them plain text.
- Run `go vet ./...` and `go test ./...` before finishing.
- Work on a branch and open a pull request against `main`.
