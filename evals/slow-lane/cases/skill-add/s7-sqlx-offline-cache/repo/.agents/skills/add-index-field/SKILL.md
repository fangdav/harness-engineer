---
name: add-index-field
description: Adds a new field to the search documents the indexer writes. Use when asked to index another product attribute.
---

# Add an index field

1. Add the column to the `SELECT` in `src/catalog.rs`.
2. Add the field to `SearchDoc` in `src/doc.rs`.
3. Add it to the mapping in `mapping/products.json`.
4. Add a test in `tests/doc.rs` that the field is filled from a sample row.
