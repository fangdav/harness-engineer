# A lighter laptop binary — 2026-12-02

## Attention

- Not reviewed: no second reviewer has read this change yet.
- The new binary is built but **not installed**. The daemon on this laptop still runs the old one, so the thread count below is expected, not measured.
- Linux now links OpenSSL for the CLI (`native-tls`). The server build is unaffected. CI on `ubuntu-latest` is the check; see Follow-ups.
- The server is also built with `opt-level = "z"` now. Its speed under that setting has not been measured.

## What changed

- [Cargo.toml](../../../Cargo.toml): a `[profile.release]` section (`opt-level = "z"`, `lto = "fat"`, `codegen-units = 1`, `strip = true`). The workspace `tokio` and `reqwest` entries no longer pick features; each crate picks its own.
- [crates/harness-cli/Cargo.toml](../../../crates/harness-cli/Cargo.toml): `tokio` with `rt`, `macros`, `time` only (tests add `net`); `reqwest` with `native-tls`, so TLS comes from macOS's `Security.framework`.
- [crates/harness-server/Cargo.toml](../../../crates/harness-server/Cargo.toml): keeps `tokio` `full` and `reqwest` `rustls`, as before.
- [crates/harness-cli/src/main.rs](../../../crates/harness-cli/src/main.rs): `#[tokio::main(flavor = "current_thread")]`.

## Where it runs

Teammate machines (the `harness` binary). The release profile also applies to the server image at its next deploy.

## Decisions

| Decision | Why | Evidence | Result |
|---|---|---|---|
| Measure before cutting | "Lightweight" could mean size, memory, CPU or dependencies | `bash footprint.sh` (scratch): CLI 9.93 MB; daemon 2.9 MB and 0.0% CPU over 30 s of `top`, 15 threads; menu-bar app 22 MB, 0.0% CPU; `status --json` 0.03 s | Size, threads and dependencies were the outliers; speed and idle CPU were already fine |
| `opt-level = "z"` with fat LTO, one codegen unit, strip | Largest size cut that changes no behaviour | Six builds of the CLI: 9.92, 7.98 (strip), 6.33 (+LTO), 4.60 (`s`), 3.84 (`z`), 3.36 MB (+`panic = "abort"`) | 3.84 MB before the dependency cuts |
| No `panic = "abort"` | It saves 0.5 MB but one panicking request would end the whole server, and the hook's panic handling would need re-proving | same table | Rejected |
| `native-tls` for the CLI, `rustls` stays on the server | The laptop app is macOS only; the system already ships TLS. The server image has no OpenSSL | `otool -L target/release/harness` lists `Security.framework`; `cargo tree -p harness-cli -i aws-lc-sys` matches nothing | 3.84 → 2.69 MB; 186 → 177 crates |
| Single-thread runtime for the CLI | Production code uses only `tokio::time::sleep` and `timeout`; the daemon wakes once per 30 s (`crates/harness-cli/src/commands/daemon.rs:21`). All CLI tests already run on `#[tokio::test]`'s single-thread runtime | `cargo test --workspace`: all suites pass | Expected to drop the daemon from 15 threads to a handful (not measured until installed) |
| Leave the menu-bar app alone | 22 MB is the floor for a SwiftUI `MenuBarExtra`; its binary is 0.49 MB and it idles at 0.0% CPU. Going lower means rewriting the panel in AppKit | `top -l 6 -s 5` | No change |

## Verification performed

- `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace && cargo sqlx prepare --workspace --check`: all pass (272 CLI tests, 117 core tests, every server suite).
- `ls -l target/release/harness`: 2.69 MB (was 9.92 MB).
- New binary against the live server, read-only: `harness doctor` passes `server` and `key`; `harness search "check profile" --project acme-shop` exits 0 with results over HTTPS, through the local proxy; `harness status --json` 0.02–0.03 s, peak 8.0 MB (was 9.4 MB); `harness hook session-start` exits 0.

Not run:

- The daemon's thread count and memory under the new binary (needs the install).
- The server under `opt-level = "z"` (needs a deploy).
- A Linux build of the CLI with `native-tls` (CI).

## Follow-ups

- Install the new binary (`cargo install --path crates/harness-cli`), restart the daemon, and record its thread count and memory here.
- Check the CI run for this commit; if `openssl-sys` fails to build on Linux, make `native-tls` a macOS-only dependency.
- At the next server deploy, compare image size and a search round-trip before and after.

## Correction — 2026-12-02, later

- The Linux build of the CLI with `native-tls` is now run: CI run 46791669154 on `ubuntu-latest` passed `cargo fmt --check`, `cargo clippy` and `cargo test --workspace` for commit `b07079d`. The second follow-up is closed.

## Correction — 2026-12-01 20:50 PT: installed and deployed

- Installed with `cargo install --path crates/harness-cli --locked` and restarted the daemon with `launchctl kickstart -k`. Measured 45 s later, past one pass:

  | Daemon | Before | After |
  |---|---|---|
  | Threads (`ps -M`) | 15 | 1 |
  | Memory (`top`, private) | 2.9 MB | 2.0 MB |
  | CPU over 15 s of `top` | 0.0% | 0.0% |
  | Idle wake-ups per sample | 4 | 0 |
  | Installed binary | 9.93 MB | 2.69 MB |

  `harness status` afterwards: daemon running, queue 0, the same run history.
- Server deployed with the size profile (`ship exit: 0`, `healthz 200`). Eight searches from this laptop took 1.6–2.2 s before and 1.5–1.8 s after. A bare `/healthz` takes 1.2–1.3 s from here, so the network path dominates and this cannot show a small change in server speed either way. It does show no large slowdown. The image size was not compared.
- A1–A7 were re-run in full on this build and passed; see the Correction of the same time in [2026-12-01-thin-server-and-install.md](2026-12-01-thin-server-and-install.md).

The first and third follow-ups are closed, except the image-size comparison.
- Correction to the thread count: 1 thread is the idle daemon before it has made a network call. After a pass that called the server it shows 2 (`ps -M`), measured twice. Still down from 15.
- The lighter daemon filed a lesson from a real three-prompt session that evening; see the Correction of 21:56 PT in [2026-12-02-laptop-app-fast-lane.md](2026-12-02-laptop-app-fast-lane.md).
