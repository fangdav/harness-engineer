<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/logo-dark.svg">
    <img src="docs/brand/logo.svg" alt="Harness Engineer" width="420">
  </picture>
</p>

A background app for each teammate's laptop, plus one thin shared server.
Together they give a repository's coding agents (Claude Code and Codex) a shared long-term memory, and they keep improving what those agents read about the repository from what happened in real sessions.

It was built as the final project for Stanford CS 329M (Autumn 2026), Team 6.
The report is [`docs/report/6.harness-engineer.pdf`](docs/report/6.harness-engineer.pdf).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/plans/04-menubar-ui/panel-dark.png">
  <img src="docs/plans/04-menubar-ui/panel.png" alt="The menu-bar panel: the daemon is running, three tiles for the queue, today's runs and their cost, the last run, the nightly run's verdict on a merged change, and one proposal waiting for review, above the Pause and Quit buttons" width="360">
</picture>

<sub>The panel as the app's tests draw it, from invented data.</sub>

## What it does

| Step | When | What happens |
|---|---|---|
| **Capture** | During a session | Small hooks note that a Claude Code session happened. The transcript is never sent to the shared server. |
| **Adapt** (fast lane) | About 10 minutes after a session ends | The laptop condenses the transcript and runs Claude Code on it without a window (`claude -p`, on your own subscription), which files the session's lessons as shared memories or replaces ones that are no longer true. The shortened transcript goes to the same model provider the session itself used, and nowhere else; lines that look like a secret are taken out first. |
| **Recall** | At the start of every session | The agent gets a short, ranked block of team memories, and five tools (over MCP, the protocol agents call tools through) to search, read, write, update and archive them. |
| **Optimize** (slow lane) | Nightly | Friction seen in two or more sessions within 14 days becomes a pull request on the repository's instruction files. Instructions that merged code made stale get a pull request that removes them. |
| **Check** | At least 14 days after a merge, once 10 sessions have run since | The nightly run compares how often the failure behind that change came back before and after, and opens a revert when the change did not help. |

The menu-bar app shows all of it at a glance: whether the daemon is running, the queue, today's runs and cost, what the last nightly run decided, and the pull requests waiting for a person.
A person merges every pull request, unless a repository opts a low-risk kind in to being merged by the agent (`[slow_lane] auto_merge` in its committed `.harness/config.toml`; an empty list by default).

## What we found

- A later session repeated a planted failure in **0 of 30** runs when it had the lesson (10 runs with a shared memory, 10 with a rule in the instruction file, 10 with both), against **6 of 10** without it.
- The skills behind the nightly step passed **72 of 72** held-out runs on their second attempt (68 of 72 on the first). One held-out case was replaced after the first attempt, so the second is not a clean held-out result.
- In 320 of our own sessions the nightly step's rules for spotting a repeated failure almost never fired, so the benefit on a real repository is not yet shown. How many repeats those rules miss is not known.

The report gives the method, the limits of each number and what we would do next.
The runners and result files are in [`evals/`](evals/).

## Layout

| Path | What is there |
|---|---|
| `crates/harness-core` | Shared types and pure logic: the transcript condenser, the secret scanner, ranking, the before-and-after verdict |
| `crates/harness-server` | The shared server (axum, MCP, Postgres with pgvector). It asks an embedding service for vectors, makes no language-model calls and holds no transcripts |
| `crates/harness-cli` | The `harness` command: setup, hooks, the daemon, the nightly run, `status` and `proposals` |
| `menubar/` | The menu-bar app (Swift and SwiftUI, no dependencies). It draws what `harness status --json` and `harness proposals --json` print, and its Pause button runs `harness pause` or `harness resume` |
| `skills/slow-lane/` | The two skills the nightly run gives its engine |
| `evals/` | Synthetic eval cases, runners, and dated results |
| `docs/plans/` | One spec per sub-project with its decision log, the plans, and the change logs |
| `docs/report/` | The final report (LaTeX and PDF) |

## Build and test

You need Rust (the version in `rust-toolchain.toml`), Docker for the test database, Python 3 for the docs check, and, for the menu-bar app, macOS 13 or newer with Swift.
Apple's Command Line Tools are enough to build the app; its tests need Xcode, which brings XCTest.

```sh
docker compose up -d db            # Postgres with pgvector on port 5433
cp .env.example .env               # DATABASE_URL for the tests, which make their own databases
export SQLX_OFFLINE=true           # check queries against the committed .sqlx cache, as CI does

cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --workspace
cargo sqlx prepare --workspace --check   # the .sqlx cache matches the queries; needs sqlx-cli and a migrated database (below)
swift test --package-path menubar
python3 docs/check.py                    # links and path:line citations in the docs
```

The sqlx check is the one step that needs more: `cargo install sqlx-cli --version ^0.9 --no-default-features --features rustls,postgres`, then `sqlx migrate run` once, with `DATABASE_URL` from `.env` exported.

All fixtures and eval cases are synthetic. No real session transcript or memory is in this repository.

## Run it

The laptop needs [Claude Code](https://claude.com/claude-code) installed and signed in: the daemon runs it to file lessons.
The server comes first: `harness setup` checks your key against it before it writes anything, so you need a running server and a key from its admin (both further down). Setup asks for the key at a prompt, which keeps it out of your shell history.
The daemon is installed as a LaunchAgent, so on anything but macOS you start `harness daemon` yourself. Lessons are filed from Claude Code sessions only; Codex sessions read and write the shared memories.

```sh
cargo install --path crates/harness-cli      # installs `harness`
harness setup --server https://your-server   # the server's bare address; stores your key, registers MCP and hooks with Claude Code and Codex, installs the daemon
harness init --project your-project          # in each repository; commit .harness/config.toml
harness doctor                               # in a new terminal, so it sees the key setup added to ~/.zshrc or ~/.bashrc

sh menubar/bundle.sh                         # builds ~/Applications/Harness.app
open ~/Applications/Harness.app
```

Day to day there is nothing to run: sessions are captured by the hooks and the daemon files their lessons. These are for looking and for stepping in (each has `--help`):

```sh
harness status                               # the daemon, the queue, today's runs and cost, the last nightly run
harness search "how do we deploy"            # search team memory from the terminal
harness get a-memory-name                    # read one memory in full
harness pause                                # start nothing new until `harness resume`
harness import ./memories --project your-project --dry-run   # bring in a folder of markdown memory files (each with frontmatter giving a name, a description and a type); drop --dry-run to send
```

Codex asks you to approve its new hook once, in its `/hooks`.
The nightly step is off until you name the checkouts (local clones; pull requests go to their `origin`) it may open pull requests on, in `~/.config/harness/config.toml`, and it needs the GitHub CLI signed in (`gh auth login`):

```toml
[slow_lane]
repos = ["/path/to/a/checkout"]
```

The server runs from `deploy/` (Docker Compose and Caddy) against any Postgres with pgvector.
`deploy/ship.sh` builds the image, sends it to one AWS machine, applies the migrations and restarts the server; its first lines name the four variables it needs (the machine, the domain, a bucket, and a file holding `DATABASE_URL` and `VOYAGE_API_KEY`).
It assumes AWS CLI profiles named `operator` (for S3) and `fleet` (for Systems Manager), or others named in `HARNESS_S3_PROFILE` and `HARNESS_SSM_PROFILE`, an arm64 machine with Docker that AWS Systems Manager can reach, an S3 bucket, and a domain pointing at the machine with ports 80 and 443 open.
`VOYAGE_API_KEY` is a [Voyage AI](https://www.voyageai.com) key for the embeddings; without one the server still runs and search is keyword-only.
Its design is in [`docs/plans/01-thin-server-and-install/spec.md`](docs/plans/01-thin-server-and-install/spec.md).

To try it on one laptop with no AWS, run the server from the checkout against the test database (plain `http` is accepted for `localhost` only):

```sh
docker compose up -d db
cargo install --path crates/harness-cli              # installs `harness`
export SQLX_OFFLINE=true DATABASE_URL=postgres://harness:harness@localhost:5433/harness
cargo build -p harness-server
server=target/debug/harness-server
$server admin migrate
$server admin add-user you
$server admin add-project demo
$server admin add-member demo you
$server admin add-key you                            # prints the key once
PORT=8080 $server serve                              # leave it running
```

Then, in a second terminal, `harness setup --server http://localhost:8080` asks for that key, and `harness init --project demo` goes in a repository.

To add a teammate, run the server's admin commands on the server machine, in the folder that holds its `compose.yaml` (`deploy/ship.sh` puts it in `/opt/harness`).
They talk to the database directly and are not reachable over the network:

```sh
admin() { docker compose run --rm server harness-server admin "$@"; }
admin add-user alice                    # also joins the team-wide project, _team
admin add-project your-project          # once per project
admin add-member your-project alice
admin add-key alice                     # prints the key once; give it to alice for `harness setup`
admin list                              # users, projects and key ids (never the keys)
admin revoke-key <key id>               # a leaked or retired key stops working at once
```

## Where to read more

- The whole design and its decisions: [`docs/plans/00-architecture/spec.md`](docs/plans/00-architecture/spec.md)
- The roadmap and the state of each sub-project: [`docs/plans/README.md`](docs/plans/README.md)
- How agents work in this repository: [`AGENTS.md`](AGENTS.md)
