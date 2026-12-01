# Database

- Migrations are plain SQL files in `db/migrations/`, numbered in order.
- Run `scripts/lint_sql.sh` on every changed migration, and never edit a migration that has already been applied.
- Every table has `created_at` and `updated_at`.
- Add an index in the same migration as the column it covers.
