<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/banner-dark.svg">
    <img src="docs/assets/banner-light.svg" alt="forvi — Know which worktree owns what." width="530">
  </picture>
</p>

<p align="center">
  <strong>Detect problems in development environments with multiple worktrees and AI agents.</strong><br>
  A fast, read-only check that every Git worktree has its own ports, database and Docker Compose stack.
</p>

<p align="center">
  <a href="https://github.com/HakimiX/forvi/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/HakimiX/forvi/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/HakimiX/forvi/releases"><img alt="Release" src="https://img.shields.io/github/v/release/HakimiX/forvi?include_prereleases&sort=semver"></a>
  <img alt="Rust 1.88+" src="https://img.shields.io/badge/rust-1.88%2B-orange?logo=rust">
  <img alt="macOS on Apple Silicon" src="https://img.shields.io/badge/macOS-Apple%20Silicon-lightgrey?logo=apple">
  <a href="LICENSE"><img alt="MIT licence" src="https://img.shields.io/badge/license-MIT-blue"></a>
</p>

<p align="center">
  <a href="#quickstart">Quickstart</a> ·
  <a href="#what-forvi-catches">What it catches</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="docs/rules.md">Rules</a> ·
  <a href="docs/configuration.md">Configuration</a> ·
  <a href="docs/benchmarks.md">Benchmarks</a>
</p>

<p align="center">
  <img src="docs/assets/tui.svg" alt="The Forvi dashboard: three worktrees, two errors (a port held by another worktree and a shared database) and two leftovers from a deleted agent worktree; the Details pane shows the selected worktree, then the evidence for each finding" width="880">
</p>
<p align="center"><sub>A real session, recorded from <a href="scripts/demo.sh"><code>scripts/demo.sh</code></a> with <a href="scripts/render_terminal.py"><code>scripts/render_terminal.py</code></a>.</sub></p>

---

Imagine three branches running simultaneously. One accidentally points to another branch’s database, another has taken over a port, and an old container is still running. Forvi makes those relationships visible.

Developers and AI coding agents increasingly work on several branches of one repository at once, each in its own worktree. A copied `.env`, a reused database or a dev server started in the wrong directory silently breaks the isolation between them, and the symptoms look like ordinary bugs. Tools such as [Worktrunk](https://worktrunk.dev/tips-patterns/#per-worktree-services) already document separate ports and databases per worktree. Forvi verifies that the isolation is configured correctly and explains each discrepancy with evidence.

## What Forvi catches

| Situation | Finding |
| --- | --- |
| A dev server started in `app.payments` holds the port `app.auth` expects | `PORT_WRONG_OWNER`, with the holder's PID and working directory |
| `app.auth`'s `.env` was copied from payments and points at its database | `DB_CROSS_WORKTREE`, without ever connecting to PostgreSQL |
| Two worktrees resolve the same port or Compose project | `PORT_DUPLICATE`, `COMPOSE_DUPLICATE` |
| An agent's worktree was deleted, but its server and containers keep running | `ORPHAN_PROCESS`, `ORPHAN_CONTAINER` |
| Worktrees share one `.env` through a symlink or hardlink | `ENV_FILE_SHARED` |
| A probe failed or timed out | `COLLECTOR_UNAVAILABLE` and exit code 3, never a false all-clear |

The [rule reference](docs/rules.md) lists all 22 codes.

## Features

- **Zero per-worktree setup.** One `.forvi.toml` says *which* env keys hold ports, the database URL and the Compose project. The values come from each worktree's own env files, so new worktrees are checked automatically.
- **Evidence, not guesses.** Each finding shows what was expected, what was observed, where each value came from and how confident Forvi is. Unknown ownership stays unknown.
- **Read-only and safe.** Forvi never modifies Git, files, containers or processes, and never connects to a database. It runs no repository scripts, and keeps credentials out of every output.
- **For people and agents.** Use the live terminal dashboard, readable text, or versioned JSON with stable exit codes for CI and coding agents.
- **Fast and small.** A full scan takes 23 ms on an Apple M4, or under 100 ms with Docker installed, from a 2.5 MB native binary with no runtime dependencies.

## Install

**Requirements:** macOS 15 or later on Apple Silicon, and Git 2.36 or later. Docker (Desktop, OrbStack or Colima) is optional; Forvi needs it only for Compose checks.

**Release binary.** Download `forvi-v<version>-aarch64-apple-darwin.tar.gz` and its `.sha256` file from [Releases](https://github.com/HakimiX/forvi/releases), then:

```sh
shasum -a 256 -c forvi-*-aarch64-apple-darwin.tar.gz.sha256
tar xzf forvi-*-aarch64-apple-darwin.tar.gz
mkdir -p ~/.local/bin && install -m 755 forvi-*-aarch64-apple-darwin/forvi ~/.local/bin/
```

If `~/.local/bin` is not on your `PATH` yet, add it with `echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.zshrc` and open a new terminal. The binary is not notarised. If you downloaded it with a browser and macOS blocks it, clear the quarantine flag: `xattr -d com.apple.quarantine ~/.local/bin/forvi`.

**From source** (Rust 1.88 or later):

```sh
cargo install --git https://github.com/HakimiX/forvi --locked
```

## Quickstart

```sh
cd ~/dev/app        # any worktree of your repository
forvi init          # writes a commented .forvi.toml in the primary worktree
```

Forvi reads this one file from the primary worktree and applies it to every worktree; committing it is optional. Uncomment what your worktrees use. A typical setup reads the port and database URL from each worktree's own `.env`:

```toml
version = 1
env_files = [".env", ".env.local"]

[[ports]]
name = "web"
env = "PORT"

[database]
env = "DATABASE_URL"

# [compose]          # only if every .env also sets COMPOSE_PROJECT_NAME
```

Each worktree keeps its own values, for example `app.auth/.env`:

```sh
PORT=3101
DATABASE_URL=postgres://app:secret@localhost:5432/app_auth
COMPOSE_PROJECT_NAME=app-auth   # needed only with [compose]
```

Then check every worktree at once:

```sh
forvi doctor        # readable report
forvi               # live dashboard: click or ↑↓/jk to select, Tab or 1–3 for panes, ⏎ inspect, / filter, ? help
```

<details>
<summary><strong>Example report</strong>: the environment from <code>scripts/demo.sh</code></summary>

```text
Forvi | 3 worktrees | 2 errors | 2 warnings | 0 unverified | complete

ERROR   PORT_WRONG_OWNER         shop.auth, shop.payments  listener:127.0.0.1:3101
        Expected: owned by shop.auth
        Observed: owned by shop.payments
        Evidence: PORT in .env:1 (shop.auth)
        Evidence: listener 127.0.0.1:3101 Tcp4, bound by PID 40316 nc cwd=/private/tmp/forvi-demo/shop.payments
        Evidence: holder PID 40316 nc cwd=/private/tmp/forvi-demo/shop.payments (confirmed)
        Confidence: Inferred
        Action: another worktree's process holds port 3101; stop it or fix that worktree's port

ERROR   DB_CROSS_WORKTREE        shop.auth, shop.payments  db:local:5432/shop_payments
        Expected: a database not used by another worktree
        Observed: localhost:5432/shop_payments
        Evidence: DATABASE_URL in .env:2 (shop.auth)
        Evidence: DATABASE_URL in .env:2 (shop.payments)
        Confidence: Confirmed
        Action: point each worktree's database URL at its own database before starting the app

WARN    ORPHAN_CONTAINER         container:shop-agent-3-db-1
        Observed: Compose working directory /private/tmp/forvi-demo/shop/.claude/worktrees/agent-3 no longer exists
        Evidence: container shop-agent-3-db-1 (project shop-agent-3, working dir /private/tmp/forvi-demo/shop/.claude/worktrees/agent-3 (deleted), running)
        Evidence: repository evidence: was inside worktree shop
        Confidence: Inferred
        Action: verify the retired stack before removing it manually

WARN    ORPHAN_PROCESS           listener:127.0.0.1:3103
        Observed: working directory /private/tmp/forvi-demo/shop/.claude/worktrees/agent-3 no longer exists
        Evidence: listener 127.0.0.1:3103 Tcp4, bound by PID 40317 nc cwd=/private/tmp/forvi-demo/shop/.claude/worktrees/agent-3 (deleted)
        Evidence: repository evidence: was inside worktree shop
        Confidence: Inferred
        Action: verify the leftover process and stop it manually

INFO    PORT_IDLE                shop  port:3100
INFO    PORT_IDLE                shop.payments  port:3102

Coverage: git complete · config complete · env complete · ports complete — via nettop: netstat truncated some rows · docker complete
```

The database password in each `.env` (`s3cret`) appears nowhere in the output.
</details>

To try Forvi without touching your own repositories, clone this repository and run `scripts/demo.sh up`, then `cd /tmp/forvi-demo/shop && forvi`, then `scripts/demo.sh down`.

## Examples

**Gate an agent or CI job.** Exit codes are stable: `0` clean, `1` errors, `2` invalid configuration, `3` incomplete scan.

```sh
forvi doctor --json --strict > forvi-report.json   # warnings fail too
```

**Check before starting a dev server**, so a worktree never starts on another one's port or database:

```sh
forvi doctor --strict && npm run dev
```

**Parallel agent worktrees.** Claude Code and similar tools create worktrees under `.claude/worktrees/`. They are checked like any other worktree. Exclude scratch ones from expectations while keeping their resources attributed:

```toml
exclude = [".claude/worktrees/scratch-*"]
```

**Intentionally shared services.** Declare a shared Redis or database so it is not reported as a conflict:

```toml
shared_ports = [6379]
shared_databases = [{ host = "localhost", port = 5432, name = "shared" }]
```

The [configuration reference](docs/configuration.md) covers pins, secondary Compose stacks, `worktree_roots` and validation.

## How it works

```mermaid
flowchart LR
    G[git worktree list] --> S
    E[each worktree's env files] --> S
    N[listening sockets<br/>netstat or nettop, lsof] --> S
    D[Docker containers<br/>local socket only] --> S
    S[(immutable snapshot)] --> R[pure rules] --> P[report]
    P --> T[TUI]
    P --> X[text]
    P --> J[JSON]
```

1. **Collect.** Collectors run concurrently under one 5-second deadline. Each reports its coverage as `complete`, `partial` or `unavailable`.
2. **Attribute.** Forvi attributes resources only with evidence: a listener's confirmed holder process and its working directory, or Compose labels corroborated by paths. It never guesses from names. A Docker engine's port forwarder (Docker Desktop, OrbStack or Colima) is never assigned to a branch, even when the engine was started from inside a worktree.
3. **Evaluate.** Pure rules turn the snapshot into findings, with one finding per root cause and deterministic ordering.
4. **Report.** The TUI, text and JSON outputs all render the same report.

Forvi is written in Rust with seven direct dependencies. All `unsafe` code is confined to one small module for macOS process APIs. The [architecture](docs/architecture.md) covers the data model, the security boundaries and the decisions behind each component.

## Performance

Measured on an Apple M4 Mac mini with 16 GB (macOS 27.2) with `scripts/bench.sh`: 10 worktrees, 30 resolved ports, 30 warm runs.

| | Target | Measured p95 |
| --- | --- | --- |
| Startup | 50 ms | 5.1 ms |
| Full scan, no Compose checks | 500 ms | 22.9 ms |
| Full scan + 30 containers (loaded host) | 1.5 s | 205 ms |
| Rule evaluation, 100 worktrees / ~1,200 resources | 20 ms | 3.0 ms |
| Peak memory | 40 MiB | 5.1 MiB |

The binary is 2.5 MB. The [benchmarks](docs/benchmarks.md) give hosts, load and methodology.

## Platform support and limitations

- **macOS 15 or later on Apple Silicon.** Verified on macOS 15.8 (CI), 26.4 and 27.2. Linux and Intel Macs are not supported in v0.1; their OS probes report "unsupported OS".
- **Docker:** verified with Docker Desktop, OrbStack and Colima (both port forwarders), using the engine of the current Docker context. Another running local engine is named in the coverage notes; its containers are not checked, and the ports it forwards are never attributed to a worktree.
- **Your processes only.** Holder confirmation sees processes of the invoking user. Other users' sockets and launchd-activated listeners stay unknown, never guessed.
- **Files, not runtime environments.** Forvi checks the declared env files, not what a running process loaded from its shell, direnv or a process manager. A clean report means no conflict was found within completed checks.
- **Local TCP resources only:** TCP listeners, PostgreSQL TCP URLs and Docker Compose. Schema-level database isolation and Podman labels are not modelled.

The [full list](docs/architecture.md#14-known-limitations) explains each limitation.

## Documentation

| | |
| --- | --- |
| [Configuration](docs/configuration.md) | `.forvi.toml`, env files, resources, validation |
| [Rules and output](docs/rules.md) | Rule codes, evidence, coverage, exit codes, JSON schema |
| [Architecture](docs/architecture.md) | Design, data model, security, limitations |
| [Testing](docs/testing.md) | Strategy, property tests, release gates |
| [Benchmarks](docs/benchmarks.md) | Reference measurements and how to reproduce them |
| [Roadmap](docs/roadmap.md) | Progress, risks and what comes next |

## Contributing

Bug reports with `forvi doctor --json` output are especially useful; remove anything you consider private first. See [CONTRIBUTING.md](CONTRIBUTING.md) for the development setup and quality gates, and [SECURITY.md](SECURITY.md) to report a vulnerability.

## License

[MIT](LICENSE)
