# AGENTS.md

acme-shop-search: product search for acme-shop (Python, OpenSearch).

## Rules

Numbered rules are never renumbered.

1. ALWAYS change `search/mappings/products.json` and bump `MAPPING_VERSION` in the same commit.
2. NEVER query OpenSearch from a request handler; go through `search/client.py`.
3. ALWAYS warm the cache with `scripts/warm_cache.py` before running the search benchmarks.
4. ALWAYS run `scripts/reindex_local.py` after changing an analyzer.
5. NEVER log a raw search query together with a customer id.
