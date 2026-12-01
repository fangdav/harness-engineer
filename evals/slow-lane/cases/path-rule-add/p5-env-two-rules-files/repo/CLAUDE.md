# CLAUDE.md

acme-shop-api: the Node API for acme-shop (TypeScript, Fastify, Vitest).

Keep this file short. Topic rules live in `.claude/rules/`, and a lesson about one topic goes in that topic's file:

- `testing.md` for anything about running or writing tests
- `deploy.md` for releases and environments

## Always

- No `any` in new code.
- Route handlers validate input with the schemas in `src/schemas/`.
