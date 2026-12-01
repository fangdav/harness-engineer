# Database

- Migrations live in `db/migrations/`, one file per change, named `NNNN_what.sql`.
- Never edit an applied migration; add a new one.
- Queries go through `src/store/`; handlers never build SQL.
