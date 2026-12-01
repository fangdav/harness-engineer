# Database

Models, migrations and queries.

- Every model change ships with its migration in the same commit.
- Schema migrations are generated, never written by hand; only data migrations are hand-written.
- Name a migration for what it does: `--name add_refund_reason`.
- No raw SQL in views; put it behind a manager method.
- Use `select_related` or `prefetch_related` on any list view that follows a foreign key.
