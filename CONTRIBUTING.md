# Contributing to Forvi

Thanks for helping. Forvi aims to be a small, trustworthy tool, so changes are judged by correctness and evidence first, then scope.

## Before you start

- **Bugs:** open an issue with the command you ran, the exit code, your macOS version, your Docker engine (Docker Desktop, OrbStack or Colima) and its version, and `forvi doctor --json` output if possible. Remove anything you consider private first.
- **Features:** open an issue to discuss first. Out of scope for v0.1 are automatic remediation, SQL queries, remote Docker engines, Linux and Windows support (see [the architecture](docs/architecture.md)).
- **Security issues:** do not open a public issue. Follow [SECURITY.md](SECURITY.md).

## Development

Requirements: macOS on Apple Silicon, Rust (the pinned toolchain in `rust-toolchain.toml` installs automatically with rustup), and Git. Docker is needed only for the Docker suites.

```sh
cargo build
cargo run -- doctor                   # run against the current repository
scripts/demo.sh up                    # a disposable environment with real findings
```

## Quality gates

Every change must pass the same gates as CI:

```sh
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --locked
cargo deny check
FORVI_IT_DOCKER=1 cargo test --locked --test it_docker   # Docker integration
FORVI_E2E=1 cargo test --locked --test e2e_demo         # end-to-end demonstration
scripts/it-engines.sh desktop-linux orbstack colima     # both suites on each running engine
```

- Golden files for text, TUI and JSON Schema output are regenerated with `FORVI_BLESS=1 cargo test`. Review the diff before committing.
- The minimum supported Rust version is 1.88. Do not use newer language or library features.

## Design rules

These come from the [architecture](docs/architecture.md). Please keep them intact:

- **Read-only.** Forvi never modifies Git, files, containers, processes or databases.
- **Evidence first.** Never report unverified isolation as verified, and never assign unknown ownership to a guessed worktree. A failed probe is a coverage gap, never an all-clear.
- **Pure rules.** Collectors do all I/O; rules work on an immutable snapshot.
- **No secrets in output.** Values are redacted where they are collected. Tests use canary strings to prove it.
- **Minimal dependencies.** Add one only with a justification in architecture §13.
- **`unsafe` stays in `src/sys/macos.rs`.**

## Pull requests

Keep pull requests focused, with tests for changed behaviour and documentation updated to describe the system as it now is. Write commit messages in the imperative mood with a short summary line.
