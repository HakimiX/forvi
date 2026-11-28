# Forvi — Roadmap

**Status:** Phases 1–7 complete; `v0.3.1` released (dashboard usability, pinned values) · Design: [`architecture.md`](architecture.md) · Test criteria: [`testing.md`](testing.md)

Each phase ends with working code, passing quality gates (testing §9) and focused local commits. Scope is PRD v1.1; nothing beyond it is pulled forward.

## 1. Progress tracker

Legend: ☐ todo · ◐ in progress · ☑ done · ⊘ blocked

| Phase | Goal | Status |
| --- | --- | --- |
| 0 | Research, design, independent review and consolidation | ☑ |
| 1 | Foundation: crate, model, exec, Git, config | ☑ |
| 2 | Env, PostgreSQL, ports, attribution, rules | ☑ |
| 3 | Docker, report, CLI and JSON | ☑ |
| 4 | TUI | ☑ |
| 5 | E2E, hardening, benchmarks, release | ☑ |
| 6 | OrbStack and Colima engines (`v0.2.0`) | ☑ |
| 7 | Dashboard usability from end-user testing (`v0.3.0`) | ☑ |

## 2. Tasks

Size: S ≤ ½ day · M ≈ 1 day · L ≈ 2 days. Acceptance criteria refer to testing.md.

### Phase 0 — Design ☑

| ID | Task | Status |
| --- | --- | --- |
| 0.1 | Research and experiments (E1–E10) | ☑ |
| 0.2 | Architecture, testing and roadmap documents | ☑ |
| 0.3 | Independent review (X1–X10) | ☑ |
| 0.4 | Product decisions and consolidation of the review into the PRD and specs (resolution log: review §10) | ☑ |

### Phase 1 — Foundation

| ID | Task | Dep | Size | Accept | Status |
| --- | --- | --- | --- | --- | --- |
| 1.1 | Cargo package, toolchain pin, release profile, MIT licence, `deny.toml`, `#![deny(unsafe_code)]` | — | S | Builds with `--locked` |☑ |
| 1.2 | CI workflow (testing §9) | 1.1 | S | Workflow runs the gates on GitHub runners | ☑ green on GitHub runners |
| 1.3 | `model.rs` (§5) | 1.1 | M | `ResourceId` strings and `CanonPath` unit tests |☑ |
| 1.4 | `exec.rs`: resolution, runner, allowlist, caps | 1.1 | M | exec unit cases and `it_exec` |☑ |
| 1.5 | `bounded.rs` and the abandoned counter | 1.1 | S | bounded unit case |☑ |
| 1.6 | `probe.rs`: `Probe`, `SystemProbe`, `FakeProbe` | 1.3–1.5 | S | `FakeProbe` scripts outputs, errors and hangs |☑ |
| 1.7 | `collectors/git.rs` | 1.6 | M | Git unit cases, P1, P2, `it_git` |☑ |
| 1.8 | `config.rs`: schema, validation, globs, patterns | 1.3 | L | Config and glob unit cases |☑ |
| 1.9 | `init` and `examples/forvi.toml` | 1.8 | S | `init` unit cases; the example parses cleanly |☑ |

### Phase 2 — Env, PostgreSQL, ports, rules

| ID | Task | Dep | Size | Accept | Status |
| --- | --- | --- | --- | --- | --- |
| 2.1 | `collectors/env.rs`: safe open, identity, multi-file parser | 1.8 | M | Dotenv and env-file unit cases, `it_env` |☑ |
| 2.2 | `collectors/postgres.rs` | 1.3 | M | URL unit cases (all X9 rows), P3, P4 |☑ |
| 2.3 | `sys/macos.rs`: cwd, name, start time | 1.1 | S | `EPERM` (PID 1), `ESRCH`, own PID |☑ |
| 2.4 | `collectors/netstat.rs`, `collectors/lsof.rs`, process resolution | 1.6, 2.3 | M | netstat and lsof unit cases, netstat contract |☑ |
| 2.5 | `rules/resolve.rs` and `rules/attribution.rs` (root index, path classes, ownership, confirmation set) | 1.7, 2.1, 2.4 | L | Resolution and attribution unit cases, P8 |☑ |
| 2.6 | `rules/worktrees.rs`, `ports.rs`, `database.rs`, `orphans.rs` (processes), env sharing | 2.5 | L | Per-code cases, P7 |☑ |
| 2.7 | `scan.rs`: bounded collectors, confirmation step, deadline | 2.1–2.6 | M | Deadline tests in `scan.rs`, `tests/it.rs` (X3, X5) |☑ |

### Phase 3 — Docker, report, CLI

| ID | Task | Dep | Size | Accept | Status |
| --- | --- | --- | --- | --- | --- |
| 3.1 | `collectors/docker.rs` | 1.6 | L | Docker unit cases, P1 |☑ |
| 3.2 | Docker join, container ownership, `rules/compose.rs`, container orphans | 2.5, 3.1 | M | Compose cases including H3 |☑ |
| 3.3 | `report.rs`: coverage, status, exit codes, ordering | 2.7, 3.2 | M | Report matrix, P5 |☑ |
| 3.4 | `output/sanitize.rs`, `output/text.rs` | 3.3 | M | Text golden files, P6 |☑ |
| 3.5 | `output/json.rs`, generated schema, examples | 3.3 | M | JSON golden files, schema test |☑ |
| 3.6 | `cli.rs`, `main.rs` | 3.4, 3.5, 1.9 | S | `it_cli` |☑ |
| 3.7 | `it_docker` | 3.2, 3.6 | M | Passes on Docker Desktop |☑ |

### Phase 4 — TUI

| ID | Task | Dep | Size | Accept | Status |
| --- | --- | --- | --- | --- | --- |
| 4.1 | `tui/app.rs` state machine | 3.3 | M | TUI state cases |☑ |
| 4.2 | `tui/worker.rs` | 2.7 | S | No overlap; respects the abandoned counter |☑ |
| 4.3 | `tui/view.rs` | 4.1 | L | TUI golden files |☑ |
| 4.4 | Event loop, terminal restore, `tui` and no-argument dispatch | 4.2, 4.3 | S | Restore after quit, Ctrl-C and panic (`script(1)` check); `it_cli` TTY cases |☑ |

### Phase 5 — Hardening and release

| ID | Task | Dep | Size | Accept | Status |
| --- | --- | --- | --- | --- | --- |
| 5.1 | `tests/e2e_demo.rs` | 3.7, 4.4 | L | Six steps pass | ☑ all six steps pass on Docker Desktop (research host) |
| 5.2 | Canary sweep; property tests at 10k cases | 5.1 | S | Zero hits | ☑ canary assertions in it, e2e and prop; P1–P6 pass at 10k cases |
| 5.3 | Benchmarks and `docs/benchmarks.md` (testing §8), measured on the M4 reference host | 3.6 | M | All metrics recorded; misses documented | ☑ two M4 / 16 GB Mac minis (macOS 27.2); every target met |
| 5.4 | LTO and codegen evaluation | 5.3 | S | Decision recorded with numbers | ☑ LTO not adopted (−24 % size, no latency gain) |
| 5.5 | README: install, quickstart, examples, architecture, performance, limitations | 3.6 | M | Five-minute dry run by a non-author | ☑ an agent that had seen only the README went from install to understanding a real failure in 37 s (estimated ~3 min for a person); its friction notes are fixed |
| 5.6 | Release workflow: arm64 binary and checksums | 1.2 | M | Tagged pre-release produces verified artifacts | ☑ `v0.1.0-rc.1` produced verified artifacts |
| 5.7 | Terminal recording | 5.1 | S | Linked from the README | ☑ animated SVG recorded from `scripts/demo.sh` with `scripts/render_terminal.py` |
| 5.8 | Final audit and `v0.1.0` | 5.1–5.7 | S | PRD §13 met | ☑ `v0.1.0-rc.1` and `v0.1.0` released from green CI |

Release plan: `v0.1.0-rc.1` exercises the pipeline as a GitHub pre-release; `v0.1.0` is the first stable release. A 1.0 release, which commits to the configuration and JSON contracts, waits for real-world feedback.

### Phase 5 — Release checklist

Done locally:
- [x] Full suite (123 tests in the default run, the Docker suites opt-in), Docker integration and E2E demo pass; clippy, fmt and `cargo deny` clean.
- [x] Rust 1.88: all targets build and the library tests pass (isolated toolchain); Linux pure-module job reproduced in `rust:1.88-slim`.
- [x] Workflows pass `actionlint`; release packaging and checksum verification reproduced locally.
- [x] Reference benchmarks on Apple M4 / 16 GB (`docs/benchmarks.md`).
- [x] Clean-environment install: release tarball (checksum, install, quickstart) with an empty `HOME`, and `cargo install --git` with an empty `CARGO_HOME`.
- [x] Real terminal recording, banner and social preview (`docs/assets/`).
- [x] Repository audit: no secrets in the tree or history; machine-specific paths removed from fixtures.
- [x] Fixed before release: netstat prints no table on macOS 27 (nettop fallback), truncated IPv6 rows, symlinked deleted paths missing orphan containers, truncated TUI database column.

Needs external action:
- [x] Commit authorship set to the project identity before the first push.
- [x] `main` pushed; CI green on macOS 15, macos-latest, MSRV 1.88, Linux and cargo-deny. CI's netstat contract step caught the macOS 15 `pid` column layout, now supported. GitHub retired macOS 14 runners, so macOS 15 is the minimum.
- [x] Repository description and topics set.
- [x] `v0.1.0-rc.1` tagged; the draft pre-release was downloaded, its checksum verified, and the binary scanned the demo locally and on macOS 27.2 before it was published.
- [x] Quickstart dry run by an agent that had seen only the README (a stand-in; a human dry run is still welcome).
- [x] `0.1.0`: version bump, changelog, `docs/releases/v0.1.0.md`, tag and publish.
- [ ] Upload the social preview (GitHub web UI only: Settings → General → Social preview).
- [ ] Make the repository public; the README badges resolve once it is.
- [x] OrbStack and Colima check (risk R4): done in Phase 6.

Repository metadata:
- Description: `Detect problems in development environments with multiple worktrees and AI agents: ports, databases and Docker Compose stacks.`
- Topics: `git`, `git-worktree`, `worktree`, `developer-tools`, `cli`, `tui`, `rust`, `macos`, `docker`, `docker-compose`, `orbstack`, `colima`, `postgresql`, `ai-agents`, `coding-agents`
- Social preview: `docs/assets/social-preview.png`

After the first release: Homebrew tap, Worktrunk integration, Intel macOS and Linux probes.

### Phase 6 — Docker engines (`v0.2.0`)

| ID | Task | Accept | Status |
| --- | --- | --- | --- |
| 6.1 | Measure each engine: contexts and sockets, published-port forwarder process and its cwd, listener rows, HTTP framing, stopped and unreachable states | Architecture §7.6.1 filled from observations; fixtures captured | ☑ Docker Desktop 4.75, OrbStack 2.2.5, Colima 0.10.3 (ssh and grpc forwarders) on macOS 26.4 |
| 6.2 | Reproduce engine-specific failures with `0.1.0` | Failing scans recorded | ☑ `PORT_WRONG_OWNER` against the worktree Colima was started from (selected engine and other engine); OrbStack scans hit the 5 s deadline, Docker unavailable |
| 6.3 | Identify engine forwarders by socket peer PID; never attribute them (D15) | Fixture scenarios for four engine configurations, with a control case | ☑ |
| 6.4 | Read HTTP/1.1 replies: `Connection: close`, chunked and `Content-Length` framing | Real OrbStack chunked capture decodes; truncation is an error | ☑ |
| 6.5 | Engine states: accepted-but-silent socket is unavailable; missing context has its own note | Scripted-probe tests matching real Colima behaviour | ☑ |
| 6.6 | Other running local engines: coverage note, forwarders protected | Scripted-probe test with the captured context list | ☑ |
| 6.7 | Per-engine suites: `scripts/it-engines.sh`, engine banner, forwarded host-network port case | `it_docker` and E2E pass on each engine | ☑ all three engines |
| 6.8 | Per-engine benchmarks | Recorded in benchmarks.md | ☑ development host C |
| 6.9 | Docs, changelog, release notes, version `0.2.0` | All gates green locally | ☑ |
| 6.10 | Push, tag `v0.2.0`, publish the release | CI green; verified artifacts | ☑ CI green on all five jobs; the draft's checksum, architecture, version and a scan were verified before it was published |

### Phase 7 — Dashboard usability (`v0.3.0`)

| ID | Task | Accept | Status |
| --- | --- | --- | --- |
| 7.1 | End-user test of the published `v0.2.0` in a realistic multi-worktree environment | Problems recorded with reproductions | ☑ fresh `HOME` install from the release; lab with Compose Postgres, dev servers and an agent worktree |
| 7.2 | Report what each worktree runs and what the configuration checks | `checks` and attributed listeners in JSON; no "complete" reading as verified with nothing configured | ☑ |
| 7.3 | Mouse, three focusable panes, worktree inspector, empty and setup states | TUI state, click-mapping, size-sweep and golden tests | ☑ |
| 7.4 | Docs, changelog, release notes, version `0.3.0` | All gates green locally | ☑ |
| 7.5 | Push, tag `v0.3.0`, publish the release | CI green; verified artifacts | ☑ CI green on all five jobs; the draft's checksum, architecture, version, a scan and a dashboard click were verified before it was published |
| 7.6 | `v0.3.1`: a pin satisfies a missing port or database value | Regression test; a fully pinned checkout scans complete | ☑ CI green on all five jobs; the draft's checksum, architecture, version and a complete Applepop scan were verified before it was published |

## 3. Critical path and estimate

`1.1 → 1.6 → 1.7 → 2.5 → 2.6 → 2.7 → 3.3 → 3.6 → 4.4 → 5.1 → 5.8`

The total is about 4 weeks for one engineer and about 3,900 production LOC (review §7), with tests about 1.5× that.

## 4. Requirement traceability

| Req | Tasks | Primary tests |
| --- | --- | --- |
| F01 | 1.7 | Git cases, P2, `it_git` |
| F02 | 1.8, 2.1, 2.5 | Config, env and resolution cases |
| F03 | 2.4–2.6 | netstat and lsof cases, `it_ports`, port rules |
| F04 | 2.1, 2.2, 2.6 | URL cases, P3, P4, DB rules |
| F05 | 3.1, 3.2, 6.1–6.7 | Docker cases, `it_docker` on each engine |
| F06 | 2.5, 3.2, 6.3 | Attribution cases, engine forwarder scenarios, P8 |
| F07 | 2.6, 3.2 | Per-code cases, text golden files |
| F08 | 3.3, 3.5 | JSON golden files, schema, P5 |
| F09 | 4.1–4.4 | TUI state and golden files |
| F10 | 1.4, 1.5, 2.7, 3.3 | exec, bounded, `scan.rs` deadline tests, report matrix |
| F11 | 2.5, 2.6, 3.2 | X3, X5 and orphan container cases |

## 5. Risk register

| ID | Risk | L / I | Mitigation |
| --- | --- | --- | --- |
| R1 | `netstat -v` layout or availability differs across macOS versions | M / M | Header-driven parsing; inventory survives PID parse failure; nettop fallback when netstat prints no table (observed on macOS 27.2) or truncated rows; contract test on every CI runner |
| R2 | Socket-activated listeners (launchd) and other users' sockets | H / L | Reported unknown, never guessed (architecture L1) |
| R3 | Users expect framework env semantics beyond ordered files | M / M | Documented model (PRD §4) and limitation L2 |
| R4 | OrbStack and Colima proxy behaviour | — | **Closed in Phase 6.** Measured on real installations (architecture §7.6.1). Two defects found and fixed: forwarders inheriting the starting directory were attributed to worktrees, and OrbStack's HTTP/1.1 replies stalled every scan. Forwarders are identified by socket peer PID (D15); per-engine suites run with `scripts/it-engines.sh`. Residual: Colima on macOS 27 is untested (no engine-free host was available) |
| R5 | lsof confirmation latency on busy hosts | L / L | One batched call, only for suspect ports, deadline-bounded |
| R6 | Measured on M5 Max, not the M4 reference | L / L | Large headroom; re-measure in 5.3 |
| R7 | FFI misuse in `sys/macos.rs` | L / H | ~60 LOC, size checks, `CStr::from_bytes_until_nul`, tests; two-person review for changes |
