---
name: reindex-locally
description: Runs a full reindex against the local containers. Use when asked to try the indexer end to end on a laptop.
---

# Reindex locally

1. Run `just db-up` and wait for the health check.
2. Run `just seed` to load the sample catalog.
3. Run `just reindex` and read the document count it prints.
