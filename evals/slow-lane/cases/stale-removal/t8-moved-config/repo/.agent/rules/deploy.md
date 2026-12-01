# Deploy

## Before you change anything

- Before changing a timeout, read `config/timeouts.toml`: every service's limits are listed there, and two services share one.
- Roll out to staging first; production follows a day later.

## Rollback

- `just rollback <service>` returns a service to its previous image.
