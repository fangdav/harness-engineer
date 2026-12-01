---
name: add-rate-limit
description: Adds a rate limit to one gateway route. Use when asked to throttle or rate-limit an endpoint.
---

# Add a rate limit

1. Find the route's operation id in `api/openapi.yaml`.
2. Add an entry for that operation id to `config/limits.yaml` (requests per minute, burst).
3. Add a test in `test/limits.test.ts` that the limit is enforced at burst + 1.
4. Run `make test`.
