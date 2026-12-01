# API

- Every route is versioned under `/v1`.
- Errors are JSON: `{"error": "..."}` with a matching status code.
- Paginate any list that can pass 100 rows.
