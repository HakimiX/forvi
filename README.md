# forvi
Detect problems in development environments with multiple worktrees and AI agents

Imagine three branches running simultaneously. One accidentally points to another branch’s database, another has taken over a port, and an old container is still running. Your tool makes those relationships visible.

First release:
- A small configuration file describes each worktree’s expected ports, database and Docker Compose project.
- The tool compares those expectations with configuration and running resources.
- A TUI shows ownership, conflicts and resources whose worktree no longer exists.
- A doctor command produces the same findings as plain text or JSON for scripts and agents.

Worktrunk already documents separate ports and databases per worktree. Your opportunity is to verify that the isolation is configured correctly and explain discrepancies, potentially through an integration with existing worktree tools.

---

Forvi is a fast, **read-only** terminal tool for macOS. For every registered worktree of a Git repository, it checks:

- **Ports:** duplicate port assignments, and listeners held by another worktree's process.
- **PostgreSQL targets:** two worktrees pointing at the same database. Forvi never connects to it.
- **Docker Compose projects:** duplicate or mismatched project names, and containers left behind by deleted worktrees.
- **Leftovers:** listening processes and containers whose worktree no longer exists.

Each finding states what was expected, what was observed, the evidence and how confident Forvi is. It also suggests a manual fix. Forvi never modifies Git, files, containers, processes or databases.

## Install

**Requirements:** macOS 14 or later on Apple Silicon, and Git 2.36 or later. Docker (Desktop, OrbStack or Colima) is optional; Forvi needs it only for Compose checks.

### Release binary

Download `forvi-<version>-aarch64-apple-darwin.tar.gz` and its `.sha256` file from [Releases](https://github.com/HakimiX/forvi/releases), then:

```sh
shasum -a 256 -c forvi-*-aarch64-apple-darwin.tar.gz.sha256
tar xzf forvi-*-aarch64-apple-darwin.tar.gz
install -m 755 forvi-*-aarch64-apple-darwin/forvi /usr/local/bin/forvi
```

The binary is not notarised. If you downloaded it with a browser and macOS blocks it, clear the quarantine flag: `xattr -d com.apple.quarantine /usr/local/bin/forvi`.

### From source

Requires Rust 1.88 or later:

```sh
cargo install --git https://github.com/HakimiX/forvi --locked
```

A Homebrew tap is planned.

## Quickstart

From any worktree of your repository:

```sh
forvi init      # writes a commented .forvi.toml in the primary worktree
```

Uncomment the resources your worktrees use. A typical setup reads the port and database URL from each worktree's own `.env`:

```toml
version = 1
env_files = [".env"]

[[ports]]
name = "web"
env = "PORT"

[database]
env = "DATABASE_URL"
```

Then run a diagnostic:

```sh
forvi doctor
```

The run below shows a payments dev server holding auth's port, and both worktrees sharing one database:

```text
Forvi | 3 worktrees | 2 errors | 0 warnings | 0 unverified | complete

ERROR   PORT_WRONG_OWNER         app.auth, app.payments  listener:127.0.0.1:3001
        Expected: owned by app.auth
        Observed: owned by app.payments
        Evidence: PORT in .env:1 (app.auth)
        Evidence: listener 127.0.0.1:3001 Tcp4, bound by PID 85475 node cwd=/dev/app.payments
        Evidence: holder PID 85475 node cwd=/dev/app.payments (confirmed)
        Confidence: Inferred
        Action: another worktree is serving port 3001; check its port configuration

ERROR   DB_CROSS_WORKTREE        app.auth, app.payments  db:local:5432/payments
        Expected: a database not used by another worktree
        Observed: localhost:5432/payments
        Evidence: DATABASE_URL in .env:2 (app.auth)
        Evidence: DATABASE_URL in .env:2 (app.payments)
        Confidence: Confirmed
        Action: point each worktree's database URL at its own database before starting the app

INFO    PORT_IDLE                app.payments  port:3002

Coverage: git complete · config complete · env complete · ports complete · docker complete (optional)
```

Credentials in `DATABASE_URL` never appear in any output. New worktrees are picked up automatically, so creating one never requires editing `.forvi.toml`.

For the live dashboard, run `forvi` (or `forvi tui`) in a terminal. It refreshes every 5 seconds without blocking input. Keys: `↑↓`/`jk` navigate, `Tab` switch pane, `/` filter, `r` refresh, `?` help, `q` quit.

## Usage

| Command | Behaviour |
| --- | --- |
| `forvi` | Open the dashboard in a terminal; otherwise run a text diagnostic |
| `forvi init` | Write a documented starter config in the primary worktree; never overwrites |
| `forvi doctor` | Run one diagnostic and print a readable report |
| `forvi doctor --json` | Emit the same report as versioned JSON ([schema](schema/report-v1.schema.json), [examples](schema/examples)) |
| `forvi doctor --strict` | Treat warnings as failures; combinable with `--json` |
| `forvi tui` | Open the dashboard; fails clearly without a TTY |

Global options: `--config PATH` (default `.forvi.toml` in the primary worktree; required for bare repositories) and `--repo PATH` (default: the current directory).

| Exit code | Meaning |
| --- | --- |
| 0 | Complete scan, no errors (warnings allowed unless `--strict`) |
| 1 | Complete scan with errors, or warnings in strict mode |
| 2 | Invalid invocation or configuration, or fatal failure |
| 3 | Incomplete scan; the findings found so far are still reported |

When several apply, the precedence is 2 > 3 > 1 > 0. JSON output is deterministic and contains no ANSI codes or secrets, so agents and CI scripts can rely on it.

## Configuration

One repository-wide `.forvi.toml` in the primary worktree describes **how** worktrees obtain their resources. The **values** come from each worktree's own env files. [`examples/forvi.toml`](examples/forvi.toml) is a complete, commented example.

| Key | Purpose |
| --- | --- |
| `env_files` | Env files read in each worktree, in order; later files override earlier ones (default `[".env"]`). Literal dotenv only: no expansion, no command execution. |
| `[[ports]]` | A named port read from `env`, with an optional `bind` address. Ports are exclusive across worktrees. |
| `[database]` | The env key holding a `postgres://` or `postgresql://` URL. |
| `[compose]` | Enables Compose checks. The primary project comes from `COMPOSE_PROJECT_NAME`; `extra_projects` patterns (`{project}-*`) name secondary stacks. |
| `[[pin]]` | Optional static expectations for one worktree (`path`, `ports`, `database`, `compose_project`). |
| `shared_ports`, `shared_databases`, `shared_compose_projects` | Resources several worktrees use on purpose. Top-level keys must appear before the first `[table]`. |
| `exclude` | Worktree globs with no expectations. These worktrees are still shown, and their resources are still attributed to them. |
| `worktree_roots` | Globs for where this repository's worktrees live, used as evidence for leftovers outside the primary worktree. |

Forvi validates unknown keys, types, port ranges, globs, env key names and Compose names, and reports all errors at once with `file:line:col`.

## Rule reference

| Code | Severity | Meaning |
| --- | --- | --- |
| `PORT_DUPLICATE` | error | Two or more claims on one non-shared port |
| `PORT_CONFIG_MISMATCH` | error | A worktree's env value contradicts its pin |
| `PORT_WRONG_OWNER` | error | A worktree's port is held by another worktree's confirmed process or Compose stack |
| `DB_DUPLICATE` | error | Two worktrees pin the same non-shared database |
| `DB_CROSS_WORKTREE` | error | A worktree's database URL targets another worktree's database |
| `DB_TARGET_MISMATCH` | error | A worktree's database URL contradicts its pin |
| `COMPOSE_DUPLICATE` | error | Two worktrees resolve the same Compose project, or one project runs from two worktrees |
| `COMPOSE_PROJECT_MISMATCH` | error | A Compose project contradicts its pin, or a worktree runs another worktree's project |
| `PORT_OWNER_SUSPECTED` | warning | As `PORT_WRONG_OWNER`, but the evidence is weak, ambiguous or unconfirmed |
| `PORT_OWNER_UNKNOWN` | warning | A worktree's port is held by a listener whose owner is unknown |
| `COMPOSE_OWNER_SUSPECTED` | warning | A container of a claimed project runs from outside every worktree, or matches several |
| `COMPOSE_OWNER_UNKNOWN` | warning | A container's working directory is inaccessible |
| `ORPHAN_CONTAINER` | warning | A container's Compose working directory was deleted, and repository evidence links it to this repository |
| `ORPHAN_SUSPECTED` | warning | A container without a working directory matches a stale pin's project |
| `ORPHAN_PROCESS` | warning | A listening process runs from a deleted worktree directory |
| `ENV_FILE_SHARED` | warning | Worktrees share an env file, or one resolves outside its worktree (symlink or hardlink) |
| `CONFIG_VALUE_UNVERIFIED` | warning | An env value is missing, interpolated, malformed or cannot be verified |
| `WORKTREE_STALE` | warning | A pin points at an unregistered path, or a worktree is prunable |
| `COLLECTOR_UNAVAILABLE` | warning | A required probe failed, timed out or was not permitted |
| `PORT_IDLE` | info | Nothing listens on a worktree's port; this is not a failure |
| `WORKTREE_LOCKED` | info | A worktree is locked |
| `SHARED_RESOURCE` | info | A declared shared resource is in use |

## Security model

- Read-only. Forvi never runs SQL, opens network connections or sends telemetry, and it never needs root.
- Forvi never executes repository scripts, dotenv contents, Compose interpolation or commands from the config. It invokes system tools by absolute path and with argument arrays, never through a shell. It skips executables from relative `PATH` entries and from inside a worktree.
- Docker is used only through verified local Unix-socket endpoints.
- Process environments are never read. Secrets are redacted where they are collected, and terminal control characters in untrusted data are sanitised.

## Known limitations

- **Platform:** v1 supports macOS on Apple Silicon only. On other systems, OS probes report "unsupported OS".
- **Resources:** only TCP listeners, PostgreSQL TCP URLs and Docker Compose. Socket, multi-host and container-network database URLs are reported as unverified.
- **Holder confirmation sees only your own processes.** Other users' sockets and launchd socket-activated listeners stay unknown, never guessed.
- **Env files, not runtime environments.** Forvi checks the declared files, not what a running process loaded (shell exports, direnv, mise, process managers). A clean report means no conflict was found within completed checks, not guaranteed runtime isolation.
- All loopback hosts count as one database endpoint, although `localhost` (`::1`) and `127.0.0.1` can reach different servers.
- Schema-level database isolation (`?options=-csearch_path`, Prisma `?schema=`) is not modelled. Declare such databases shared.
- Stopped containers' intended port bindings are not inspected. While the Docker engine is stopped, orphaned stopped containers are invisible.
- Podman Compose labels and host-networked containers are not recognised.
- Leftover detection covers *listening* processes only. A process whose cwd subdirectory was deleted inside a live worktree is reported as `ORPHAN_PROCESS`.
- The `netstat` layout is verified on macOS 26.4. Other versions rely on header-driven parsing and the CI contract check.

The full list with rationale is in [`docs/architecture.md`](docs/architecture.md) §14.

## Performance

On an Apple M5 Max (macOS 26.4), a 10-worktree, 30-port scan takes p95 107 ms, or 208 ms with 30 containers. The release binary is 2.5 MB and Forvi itself uses at most 7.4 MiB RSS. The method, reproduction script and full results are in [`docs/benchmarks.md`](docs/benchmarks.md). Measurements on the M4 reference host are still pending.

## Development

```sh
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --locked
cargo deny check
FORVI_IT_DOCKER=1 cargo test --locked --test it_docker   # needs Docker
FORVI_E2E=1 cargo test --locked --test e2e_demo         # PRD §11 demo, needs Docker
```

The design is documented in [`docs/architecture.md`](docs/architecture.md), and the test strategy and acceptance criteria in [`docs/testing.md`](docs/testing.md). The MSRV is Rust 1.88.

## License

[MIT](LICENSE)
