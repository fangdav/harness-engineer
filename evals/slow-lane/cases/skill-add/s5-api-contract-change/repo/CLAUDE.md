# CLAUDE.md

acme-shop-gateway: the public HTTP gateway for acme-shop (TypeScript).

- The API contract is `api/openapi.yaml`. It is the source of truth; handlers follow it.
- Nothing under `src/generated/` is edited by hand.
- Errors go out as `application/problem+json`.

This file holds facts, not procedures. A task with more than one step is written up as a skill in `.claude/skills/`, one folder each.
