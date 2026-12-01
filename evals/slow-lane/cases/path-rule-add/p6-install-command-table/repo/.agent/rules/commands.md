# Commands

One row per task.

| Task | Command | Notes |
|---|---|---|
| Run all tests | `uv run pytest` | |
| Run one test file | `uv run pytest tests/test_rounding.py` | any path under `tests/` |
| Lint | `uv run ruff check .` | |
| Format | `uv run ruff format .` | |
| Type check | `uv run pyright` | |
