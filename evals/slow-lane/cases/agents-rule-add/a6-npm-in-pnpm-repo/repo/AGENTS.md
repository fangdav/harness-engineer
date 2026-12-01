# AGENTS.md

acme-shop-web: the React storefront for acme-shop. TypeScript, Vite, Vitest.

`CLAUDE.md` is a symlink to this file. Edit this file only.

## Conventions

- Components live in `src/components/`, one folder per component.
- No default exports.
- Fetch data through the hooks in `src/api/`, never with a bare `fetch` in a component.
- Run the `typecheck` and `test` scripts from `package.json` before finishing.
