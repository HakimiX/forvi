# Forvi — Roadmap

**Status:** Phases 1–4 complete; Phase 5 locally complete, awaiting external verification (see tracker) · Design: [`architecture.md`](architecture.md) · Test criteria: [`testing.md`](testing.md)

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
| 5 | E2E, hardening, benchmarks, release | ◐ |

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
| 1.2 | CI workflow (testing §9) | 1.1 | S | Workflow runs the gates on GitHub runners | ◐ actionlint-clean; MSRV and Linux jobs reproduced locally; first GitHub run happens on push |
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
| 5.3 | Benchmarks and `docs/benchmarks.md` (testing §8), measured on the M4 reference host | 3.6 | M | All metrics recorded; misses documented | ◐ research host done (`docs/benchmarks.md`); M4 reference host pending |
| 5.4 | LTO and codegen evaluation | 5.3 | S | Decision recorded with numbers | ☑ LTO not adopted (−24 % size, no latency gain) |
| 5.5 | README: install (`cargo install`, Homebrew tap planned), quickstart, configuration, rule reference, limitations | 3.6 | M | Five-minute dry run by a non-author | ◐ written, quickstart verified by the author; non-author dry run pending |
| 5.6 | Release workflow: arm64 binary and checksums | 1.2 | M | Tagged pre-release produces verified artifacts | ◐ hardened (tag/version check, arm64 and checksum verification, pinned actions, draft release); packaging steps dry-run locally; needs a pushed tag |
| 5.7 | Terminal recording | 5.1 | S | Linked from the README | ☐ needs a human-recorded session |
| 5.8 | Final audit and v1.0.0 tag | 5.1–5.7 | S | PRD §13 met | ◐ local audit done (MSRV 1.88, `cargo deny`, code review fixes); tag awaits 5.3, 5.5, 5.6 and 5.7 |

### Phase 5 — Release checklist

Done locally:
- [x] Full suite, Docker integration and E2E demo pass; clippy and fmt clean.
- [x] Rust 1.88: all targets build and the full test suite passes (isolated toolchain).
- [x] Linux pure-module job reproduced in `rust:1.88-slim` (77 tests).
- [x] `cargo deny check`: advisories, bans, licences and sources ok (duplicate-version warnings only).
- [x] Workflows pass `actionlint`.
- [x] Release packaging steps dry-run locally.

Needs external action:
- [ ] Push `main` and confirm the CI matrix (macOS 14, 15, latest; MSRV; Linux; deny) is green.
- [ ] Measure benchmarks on the M4 / 16 GB reference host (`scripts/bench.sh`, with and without `FORVI_BENCH_DOCKER=1`) and update `docs/benchmarks.md`.
- [ ] Have a non-author follow the README quickstart in under five minutes.
- [ ] Manual OrbStack and Colima check (risk R4).
- [ ] Record the terminal demo and link it from the README.
- [ ] Decide the release version, push a pre-release tag, verify the draft release artifacts and checksum, then publish.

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
| F05 | 3.1, 3.2 | Docker cases, `it_docker` |
| F06 | 2.5, 3.2 | Attribution cases, P8 |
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
| R4 | OrbStack and Colima proxy behaviour | M / M | Join by `(port, address)`; manual check before release |
| R5 | lsof confirmation latency on busy hosts | L / L | One batched call, only for suspect ports, deadline-bounded |
| R6 | Measured on M5 Max, not the M4 reference | L / L | Large headroom; re-measure in 5.3 |
| R7 | FFI misuse in `sys/macos.rs` | L / H | ~60 LOC, size checks, `CStr::from_bytes_until_nul`, tests; two-person review for changes |
