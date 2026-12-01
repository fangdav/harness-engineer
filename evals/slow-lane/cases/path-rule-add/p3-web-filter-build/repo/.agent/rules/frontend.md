# Frontend

The two apps under `apps/` (`web`, the storefront, and `admin`).

## Building and running

- Start the storefront: `pnpm --filter web dev`
- Start the admin app: `pnpm --filter admin dev`

## Components

- Shared components live in `packages/ui`; never copy one into an app.
- No inline styles; use the tokens in `packages/ui/tokens.css`.
