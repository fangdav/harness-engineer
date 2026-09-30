# 04 — Menu-bar UI

**Status:** Outline. Goals and constraints only, with no design yet. · **Date:** 2026-09-30 · **Depends on:** 02 (03 for proposals) · **Architecture:** `../00-architecture/spec.md`

## 1. Goal

Give each teammate a **small macOS menu-bar app** to see what the harness engineer is doing and act on it, without reading logs or markdown reports:

- **Status:** queue depth, runs today, last error, paused or running.
- **Review:** "3 agents hit the same schema trap this week. Review the proposed fix?" The card shows the evidence (sessions, signals), the proposed change, and **Approve** (open or merge the PR) or **Reject** (close it with a reason, which becomes rejection memory for 03).
- **Control:** pause and resume, and open the latest digest.

## 2. Decided and known constraints

- **Built with Tauri 2** (Rust-native). 📄 Tray icon, launch at login via a LaunchAgent, notifications and a signed updater are first-party plugins (research §3a).
- **It wraps the existing daemon.** No logic moves into the UI, which talks to the daemon and the server.
- 📄 **Distribution needs Apple notarization**, which requires the $99/yr Apple Developer Program. Without it, macOS shows an "unverified developer" warning.
- **UI principles are in `.agent/rules/design.md`:** evidence before claims, visible undo, plain language, quiet by default. Its functional invariants are still *proposed*, pending the product-principles negotiation (rule 7).

## 3. When to build it

When the volume of 03's proposals makes reviewing PRs and digests by hand tedious. Not before (rule 13).

## 4. Open questions

1. Approve means merge the PR, or only mark it ready for human merge?
2. Does the UI show team-wide activity or only the local teammate's?
3. Notifications: which events interrupt, versus a daily digest.
4. An Apple Developer account: whose, and when.
