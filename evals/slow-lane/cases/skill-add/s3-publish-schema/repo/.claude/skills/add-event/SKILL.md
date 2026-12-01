---
name: add-event
description: Adds a new event schema to acme-shop-events. Use when a service needs to publish an event that has no schema yet.
---

# Add an event

1. Create `schemas/<event>/v1.json` from `templates/event.json`.
2. Add an example payload beside it as `example.json`.
3. Run `make schema-lint`.
