# Design

Conventions for any human-facing surface (a dashboard, desktop or menubar app, PR descriptions, or reports the engineer writes). AGENTS.md is the executive summary; this file holds the detail for design.

## Philosophy

The person looking at harness-engineer's output is a developer deciding whether to trust an autonomous agent that changes their other agents' environment. Every surface exists to answer three questions without ambiguity: **what changed, why (the evidence), and how to undo it.** Anything that doesn't serve those questions is secondary.

## Principles

1. **Evidence before claims.** Show the sessions and signals behind a change before the change itself, because trust comes from seeing why.
2. **One-click undo is visible, not buried.** Reversibility only builds trust if the user can see it.
3. **Plain language over jargon.** Say "3 agents hit the same schema mistake this week", not "signal cluster #14", because the reader is busy and may not know the internals.
4. **Quiet by default.** Batch low-risk updates into digests and interrupt only for decisions, because constant notifications get ignored.
5. **The same content in every channel.** A PR description, a markdown report and a UI card show the same fields in the same order, so users learn one format.

## Tokens

Every colour, text style, distance and icon name of the menu-bar app (`docs/plans/04-menubar-ui/spec.md`) is in one file: `menubar/Sources/HarnessMenuBar/Tokens.swift`. No view names a colour, font, distance or icon directly. The one exception is `Color.clear`, which draws nothing and is used once to measure the panel's height.

The tokens are system colours, system text styles and SF Symbols only. The system swaps them for dark mode and increased contrast, so light and dark share one table. They do not grow with a text-size setting: ✅ on 2026-12-07 the panel drew the same pixels at `.dynamicTypeSize(.large)` and `.accessibility5` (macOS 26.7). A person who needs larger text uses the display's scaling or zoom.

## Functional Invariants

These overlap with the proposed product principles in `architecture.md`, so they are **proposed, not yet adopted** (rule 7).

- Every engineer action shown to the user includes its provenance and its undo path.
- Failures are shown, never hidden. An engineer run that errored says so, with the reason.
- Private memories never appear on a surface another teammate can see.
- Destructive or high-risk actions always require explicit confirmation.
