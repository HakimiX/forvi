# Forvi — Testing Strategy

**Status:** Final for v1 · Applies to [`roadmap.md`](roadmap.md) · Names refer to [`architecture.md`](architecture.md)

## 1. Principles

- **Pure first.** Parsers, resolution, attribution, rules, report and TUI state are pure, and most behaviour is tested without the OS. The OS layer is thin and covered by integration tests against real, disposable resources.
- **One seam.** `trait Probe` is the only injection point. Tests implement it directly (for example, a probe whose netstat call hangs past the deadline); no mocking frameworks are used.
- **Hermetic by default.**
  - `cargo test` never touches the user's repositories, services, containers or env files.
  - The Docker and E2E suites are opt-in (`FORVI_IT_DOCKER=1`, `FORVI_E2E=1`).
  - They create and remove only resources prefixed `forvi-it-<pid>-`, and assert that prefix before any removal.
- **Secret canaries.** Every credential fixture contains a unique canary. Every output-producing test asserts that the canary is absent from stdout, stderr, JSON, text, TUI buffers, `Debug` output and errors.
- **Review regressions are permanent.** Each review scenario (X3, X5, H3, hardlink, `PATH` hijack, blocking filesystem) has a named test.

## 2. Layers

| Layer | Location | Default CI | Tooling |
| --- | --- | --- | --- |
| Unit and scenario | `#[cfg(test)]` modules; rule scenarios in `src/rules/tests.rs` | yes | std |
| Property | `tests/prop.rs` | yes, 1,000 cases (`PROPTEST_CASES=10000` before release) | `proptest` |
| Golden | `tests/golden/` (text, TUI) and `schema/examples/` (JSON) | yes | plain files; `FORVI_BLESS=1` rewrites them |
| Schema | unit test in `output/json.rs` | yes | `schemars` (dev-only) regenerates and compares `schema/report-v1.schema.json` |
| Deadline | unit tests in `scan.rs` (a probe that blocks past the deadline) | yes | std |
| Integration (Git, env, ports, CLI, X3, X5, `PATH` hijack) | `tests/it.rs` | yes (macOS) | `tempfile`, real `git`, `nc -lk`, `perl` |
| Integration (Docker) | `tests/it_docker.rs` | opt-in (`FORVI_IT_DOCKER=1`) | The current context's engine, or `DOCKER_CONTEXT`; `scripts/it-engines.sh` runs each engine in turn (§6.1); `forvi-it-<pid>-*` projects |
| E2E demonstration | `tests/e2e_demo.rs` | opt-in (`FORVI_E2E=1`), release gate | PRD §11 |
| Performance | `benches/rules.rs` (`harness = false`), `scripts/bench.sh` | rules bench reported, not gated | std timing, hyperfine or Perl, `/usr/bin/time -l` |

**Golden files instead of `insta`.** A 20-line comparison helper with a bless variable avoids a dependency, so `insta` is not used.

## 3. Required unit cases

| Area | Cases |
| --- | --- |
| Git porcelain | Main, linked, detached, bare, locked with and without reason, prunable, locked+missing, a path with a space, a path with a newline, non-ASCII, a missing final NUL, an unknown attribute, malformed records, empty input |
| Config | Every validation error, reported together with line and column. Unknown keys. `version` ≠ 1. Pin ports referencing an undeclared name. Duplicate pin paths through different spellings. Invalid globs. Non-loopback pin DB. Absent config → guidance. Bare repository without `--config`. |
| Globs | `*`, `**`, `?`, anchoring, trailing slash, components with dots |
| `init` | Template parses with zero issues. Refuses to overwrite. Refuses outside the primary worktree. |
| Dotenv | Every accepted form. `export`. Inline and quoted `#`. Escapes. Duplicate keys (last wins, line recorded). Multi-file precedence. `$` and backtick → `Interpolation`. Unterminated quotes. CRLF. BOM. Undeclared keys dropped. Size cap. |
| Env files | Absent. FIFO and directory (`NotRegularFile`). Symlink inside the worktree. Symlink into another worktree and to an external file (`outside`, identity captured, contents never read). Hardlinks across worktrees (same identity). |
| PostgreSQL URL | Both schemes, any case. Default port. IPv6. All loopback forms. Non-loopback. Multi-host. Empty host. Empty database. Percent-decoding, including invalid UTF-8 and `%00`. Case preservation. **Every X9 row**: `p@ss@`, `p/ss@`, `p#ss@`, `?dbname=`, `?port=`, `?host=`, `%2Ftmp`. Ignored `sslmode`. |
| netstat | macOS 26.4 fixture. Header-derived PID. Names with spaces. Empty name with a dead binder (`:35229`). `tcp4`, `tcp6` and `tcp46`. Wildcard, IPv4, IPv6 and `%scope` addresses. Unknown header → `binder: None` plus `partial`. Garbage lines. |
| lsof `-F` | Several holders, several ports. Exit 1 with empty stderr → `Confirmed([])`. Other failures → `CheckFailed`. |
| Docker | Endpoint schemes. HTTP status and header parsing. Non-200. Truncated body → parse error. `Content-Length` mismatch and incomplete chunked bodies → parse error; a real OrbStack chunked reply decodes. Context list (real `docker context ls` capture): remote, broken, relative and excess contexts skipped. Engine proxies from socket peer PIDs, deduplicated, named context preferred over `default`. Accepted-but-silent socket → unavailable, never stopped. Missing context → unavailable with its own note. Caps. Version clamp and reject. Extra fields, labels, `Command` and `Mounts` dropped. Missing `working_dir`. Exited container (no published ports). Connect errors `ENOENT`/`ECONNREFUSED` → engine stopped; `EACCES` → unavailable. |
| exec | Success. Non-zero exit. Timeout kill and reap. A grandchild holding a pipe. Output cap. Allowlisted environment. **Executable resolution skips relative entries, entries inside a worktree and entries inside the config directory** (a fake `git` placed in the repository's `bin/` is never selected). |
| bounded | A closure that blocks forever returns `Timeout` by the deadline, and the abandoned counter increments, then decrements when the closure eventually finishes |
| Resolution | Pin versus env for each resource. Missing keys, with and without a pin. No env files at all → one finding. Excluded worktrees make no claims. |
| Attribution | Deepest live root. **X3: a deleted nested worktree path is never attributed to the primary worktree.** Deleted-path association order. Docker join (wildcard and specific; `tcp46` versus `0.0.0.0` plus `::`). Holder confirmation outcomes. **Engine forwarders (D15)**, from real captures of Docker Desktop, OrbStack and Colima (ssh and grpc): published ports join their container whatever the forwarder's cwd; an unjoined forwarder listener is unknown (inspected or other engine), never owned, never an orphan, never sent to lsof; a control case without engine identity shows the misattribution. **X5: a dead binder is never owned.** **A reused PID's cwd is never read.** Strong versus weak ownership. Names never used. |
| Rules | Each code: positive, negative and every suppression. **H3: secondary projects in one worktree produce no error.** Runtime `COMPOSE_DUPLICATE`. Shared resources. Bind semantics. Idle versus active worktrees for `CONFIG_VALUE_UNVERIFIED`. |
| Report | Status and exit matrix across collector states × activity × findings × strict, including precedence 2 > 3 > 1 > 0, engine-stopped coverage (complete), and the JSON error document. |
| Sanitize | C0, C1, DEL, bidi overrides, truncation, wide characters, empty input |
| TUI state | Navigation, panes, filter, coalesced refresh, auto-refresh timing, abandoned-collector block, stable-key selection when rows reorder or disappear, stale marker, help, quit |

## 4. Property tests

| ID | Property |
| --- | --- |
| P1 | For arbitrary bytes, every parser (Git, dotenv, PostgreSQL, netstat, lsof, HTTP, Docker JSON, config) is total: no panic, `Ok` or a typed error. |
| P2 | Git round-trip: a generated inventory serialised to porcelain `-z` parses back to an equal value. |
| P3 | Secret safety: for `scheme://user:PASS@host:port/db?params`, where PASS and the parameter values contain a canary, the canary appears in no parse result, `Debug` output or rendered report (text, JSON or TUI). |
| P4 | Normalisation: loopback spellings with equal port and database produce equal targets. Changing the port or database produces unequal ones. |
| P5 | Determinism: permuting every input collection of a generated `Snapshot` leaves the serialised report byte-identical. |
| P6 | Sanitisation output contains no control or bidi characters and stays within its width budget. |
| P7 | Marking any resource shared never adds an error finding. |
| P8 | Attribution never assigns ownership from a `Deleted`, `Denied`, `Exited` or `Reused` observation. |

## 5. Golden tests

- **Text and JSON reports** for these scenarios:
  - clean, and each error class;
  - an orphan process and an orphan container;
  - a shared env file;
  - incomplete (active unverified, required Docker unavailable);
  - engine stopped (complete);
  - a fatal error with `--json`.

  `generated_at` is redacted.
- **TUI** via `TestBackend` at 80×24 and 120×40: loading, populated, selected evidence, filtered, help, stale-refreshing, and a 40×10 resize.
- **Published examples:** `schema/examples/*.json` are the golden JSON files themselves.

## 6. Integration tests (hermetic, macOS)

| Suite | Setup | Assertions |
| --- | --- | --- |
| `it_git` | A temporary repository with detached, locked, missing and nested (`.claude/worktrees/x`) worktrees, paths with a space and a newline, and a bare clone. A bogus `GIT_DIR` is set in the test environment. | Inventory matches. Locked+missing is not stale. Discovery is unaffected by `GIT_DIR`. |
| `it_env` | Symlinks, a hardlink across two worktrees, a FIFO, an oversized file | Expected `Unverifiable` reasons and identities; a FIFO never blocks the scan |
| `it_ports` | `/usr/bin/nc -l` and Python-free std listeners started with `current_dir` in each worktree; the bind pairs from E5; **X3** (`git worktree remove --force` while the listener runs); **X5** (the binder forks and exits; the child keeps the socket) | Every listener found. Deepest-root attribution. X3 → `ORPHAN_PROCESS`, never owned by the primary. X5 → the holder is confirmed through lsof and its owner resolved. |
| `it_exec` | `sleep`, a grandchild holding a pipe, `yes`, a fake `git` placed in a repository-internal `PATH` entry | Timing bounds within ±100 ms; no leftover processes; the fake is never executed |
| Deadline (`scan.rs` tests) | A probe whose netstat call blocks for 30 s, ignoring its deadline, with an 800 ms scan deadline. (A FIFO env file is rejected by the regular-file check before any blocking `open`, so it cannot exercise the deadline.) | The scan returns `ports: unavailable` and `incomplete` in under 1.5 s; the abandoned counter is non-zero |
| `it_cli` | The built binary (`CARGO_BIN_EXE_forvi`) against an `it_git`-style fixture | Exit codes 0, 1, 2 and 3. `forvi` without a TTY runs doctor. `forvi tui` without a TTY fails. `init`. stdout is JSON-only. No ANSI when not a TTY. |
| `it_docker` (opt-in) | Prefixed Compose projects: running and exited services; published `127.0.0.1` and wildcard ports; a plain `docker run` container; **two projects from one worktree (H3)**; a container started from a since-deleted nested worktree | Canonical labels. Single resource per published port. Exited stack is not an error. H3 raises no error. Orphan detected. Unrelated containers ignored. `DOCKER_HOST=tcp://…` → unavailable. `DOCKER_HOST=unix:///nonexistent` → engine stopped (complete). A host-networked container's forwarded port → `PORT_OWNER_UNKNOWN` naming the forwarder (skipped on engines that do not forward it, such as Docker Desktop without host networking). |

Ports are allocated by binding port 0, never hard-coded.

### 6.1 Docker engines

The Docker suites use whichever engine the `docker` CLI uses: the current context, or `DOCKER_CONTEXT` / `DOCKER_HOST`, which Forvi honours too. Each suite prints the engine it reached.

```sh
scripts/it-engines.sh desktop-linux orbstack colima   # one engine at a time; each must be running
DOCKER_CONTEXT=colima FORVI_IT_DOCKER=1 FORVI_E2E=1 cargo test --test it_docker --test e2e_demo
```

Verified for `0.2.0` on macOS 26.4 (Apple M5 Max), with the other engines running alongside:

| Engine | `it_docker` | E2E | Forwarded host-network port |
| --- | --- | --- | --- |
| Docker Desktop 4.75 (Engine 29.5.2) | pass | pass | skipped: not forwarded |
| OrbStack 2.2.5 (Engine 29.8.2) | pass | pass | pass |
| Colima 0.10.3, Lima 2.3.0, `ssh` forwarder (Engine 29.5.2) | pass | pass | pass |
| Colima 0.10.3, Lima 2.3.0, `grpc` forwarder (Engine 29.5.2) | pass | pass | pass |

OrbStack's chunked replies above ~16 KiB are covered by a captured fixture and a manual run with 40 containers (architecture §7.6.1). Docker Desktop 4.99 on macOS 27.2 (nettop listener path) was checked with the release binary and one published Compose port.

## 7. End-to-end demonstration (release gate)

`tests/e2e_demo.rs` automates PRD §11 steps 1–6 with three sibling worktrees and a nested agent worktree:
- Steps 1 and 5 assert `pass` and exit 0.
- Step 2 asserts `DB_CROSS_WORKTREE` and exit 1.
- Step 3 asserts `PORT_WRONG_OWNER` with `Holder` evidence, and separately `PORT_DUPLICATE`.
- Step 4 asserts `COMPOSE_PROJECT_MISMATCH`, `ORPHAN_PROCESS` and `ORPHAN_CONTAINER`, and that the prefixed unrelated project produces no finding.
- Step 6 sets `DOCKER_HOST=unix:///<socket path with EACCES>`, then a remote `tcp://` context, and asserts `incomplete`, exit 3 and partial JSON.

The canary is absent throughout.

## 8. Performance

Results are recorded in `docs/benchmarks.md` with hardware, OS, tool versions and workload.

| Metric | Method | Acceptance |
| --- | --- | --- |
| Startup | `hyperfine --warmup 5 --runs 30 'forvi --help'`; cold runs reported separately | p95 ≤ 50 ms |
| Scan without Docker | `scripts/bench.sh`: 10 worktrees, 30 listeners | p95 ≤ 500 ms |
| Scan with Docker | The same with 30 prefixed containers, warm engine | p95 ≤ 1.5 s |
| Busy host | The same with ≥ 2,000 established loopback sockets | Reported |
| Rules | `benches/rules.rs`: 100 worktrees, 1,000 resources, 200 measured iterations | p95 ≤ 20 ms |
| TUI | Structural: `update()` performs no I/O, and collection runs on the worker | — |
| Peak RSS | `/usr/bin/time -l` on the Docker workload; it reports the largest of Forvi and its reaped children, so also measure with no `docker` on `PATH` to isolate Forvi | ≤ 40 MiB (Forvi itself) |
| Binary | `stat -f %z` on the stripped arm64 binary | ≤ 12 MiB |
| Subprocesses | `Probe` call counter | git 1, netstat 1, nettop ≤ 1, docker ≤ 2 (`context inspect`, `context ls`), lsof ≤ 1 |
| Deadline | `scan.rs` deadline tests (blocked netstat probe) | Partial results returned ≤ deadline + 0.7 s (asserted) |

## 9. Quality gates

```sh
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --locked
cargo deny check
cargo build --release --locked
```

- **CI:** `macos-15` and `macos-latest` (both arm64; GitHub retired `macos-14`), an MSRV job (1.88), and `ubuntu-latest` for the pure modules.
- **Coverage:** `cargo llvm-cov` is reported; ≥ 90 % lines is expected for parsers, rules, report and output, but not gated.
