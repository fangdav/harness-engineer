---
name: release-notes
description: Writes the release notes for a tagged version of acme-shop. Use when cutting a release or when asked for a changelog entry.
---

# Release notes

1. List the merged pull requests since the last tag: `just merged-since-tag`.
2. Group them under Added, Changed and Fixed.
3. Write the entry at the top of `CHANGELOG.md`, newest first.
4. Run `just changelog-check` before committing.
