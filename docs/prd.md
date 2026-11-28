# Forvi — Product Requirements

**Version:** 1.1 · **Status:** Approved · **License:** MIT · **CLI:** `forvi`

Version 1.1 incorporates the independent architecture review ([`architecture-review.md`](architecture-review.md)) and the resulting product decisions. Technical design lives in [`architecture.md`](architecture.md).

## 1. Product vision

Forvi is a fast, read-only terminal tool that verifies isolation between Git worktrees. It answers three questions:
- Which worktree owns a resource?
- Is the resource correctly configured?
- What is conflicting or left behind?

Several developers and AI coding agents can run independent branches on the same machine. A copied `.env`, a reused database, an occupied port or a stale Docker container can silently break isolation. Forvi makes those failures visible before they corrupt development state.

**Target users:** developers, platform engineers and autonomous coding agents using Git worktrees and local development stacks.

**Differentiation:** Forvi complements tools such as Worktrunk, which create and manage isolated environments. It verifies their actual configuration and observable runtime state; it is not another worktree manager. **Creating a worktree never requires editing Forvi's configuration.**

## 2. Scope and product principles

- **Local-first.** One Git repository, all its registered worktrees, one local machine and its local Docker engine.
- **Read-only.** Never modify Git, files, containers, processes or databases. The only write is an explicitly requested configuration initialisation.
- **Evidence-first.**
  - Distinguish expected configuration, observed configuration and runtime evidence.
  - Never claim isolation beyond what was inspected, and never present unverified isolation as verified.
  - Unknown ownership stays unknown; it is never assigned to a guessed worktree.
- **Fast by default.** No daemon, network service, database, runtime dependency on Node or Python, or LLM calls.
- **v1 platform: macOS on Apple Silicon**, with Docker Desktop, OrbStack or Colima as the local engine. Intel macOS binaries are deferred until they can be tested properly. OS probes stay behind a small boundary for later Linux support.
- **v1 resources:** host TCP listening ports and their processes, local PostgreSQL connection targets, Docker containers and Compose project identities. Docker is optional when no Compose resources are configured.

**Out of scope for v1** (these may be evaluated after v1, not designed in advance):
- automatic remediation, worktree creation, generic application health checks;
- SQL queries;
- remote Docker engines, distributed inventory, Kubernetes;
- UDP, container-internal network discovery;
- arbitrary shell evaluation, secret-manager integrations, MCP servers;
- Windows, Linux and Intel macOS support;
- direct Worktrunk integration and templated expectations.

## 3. User experience

| Command | Behaviour |
| --- | --- |
| `forvi` | Open the interactive dashboard in a terminal; otherwise run a text diagnostic |
| `forvi init` | Write a documented starter config in the primary worktree root; refuse to overwrite |
| `forvi doctor` | Run one complete diagnostic and print a readable report |
| `forvi doctor --json` | Emit the same report as a versioned JSON document |
| `forvi doctor --strict` | Treat warnings as failures; combinable with `--json` |
| `forvi tui` | Open the dashboard explicitly; fail clearly without a TTY |

- **Global options:** `--config PATH`, `--repo PATH`, `--help`, `--version`.
- The default scope is the repository containing the current working directory; `--repo` overrides it.
- `doctor` never prompts interactively.

### Example diagnostic

```text
Forvi | 3 worktrees | 2 errors | 2 warnings | complete

ERROR   PORT_WRONG_OWNER     app.auth
        Expected: port 3001 (PORT, .env:2)
        Observed: PID 8421 node, cwd=/dev/app.payments (holder confirmed)
        Action: check the payments dev-server port configuration

ERROR   DB_CROSS_WORKTREE    app.auth
        Expected: a database not used by another worktree
        Observed: localhost:5434/payments (.env:4), also used by app.payments
        Action: correct DATABASE_URL before starting the app

WARN    ORPHAN_PROCESS       listener 127.0.0.1:3005
        Evidence: PID 7710 cwd /dev/app/.claude/worktrees/agent-3 (deleted)
        Action: verify and stop the leftover process manually

WARN    ORPHAN_CONTAINER     app-agent-3-db-1
        Evidence: Compose working directory /dev/app/.claude/worktrees/agent-3 no longer exists
        Action: verify the retired stack before removing it manually
```

## 4. Configuration contract

One trusted, **repository-wide** TOML configuration describes *how* worktrees obtain their resources: which env keys hold ports, the database URL and the Compose project. **Values come from each worktree's own env files.** Optional per-worktree **pins** add static expectations where wanted.

```toml
version = 1
env_files = [".env", ".env.local"]       # read in order; later files override earlier ones
exclude = [".claude/worktrees/scratch-*"]  # worktrees without expectations (still attributed)
worktree_roots = ["../app.*"]            # optional: where this repo's worktrees live, for orphan evidence
shared_ports = [6379]                    # top-level keys must precede the first [table]
shared_databases = [{ host = "localhost", port = 5432, name = "shared" }]
shared_compose_projects = ["infra"]

[[ports]]
name = "web"
env = "PORT"
bind = "127.0.0.1"                       # optional

[database]
env = "DATABASE_URL"

[compose]
extra_projects = ["{project}-*"]         # secondary stacks a worktree may own besides its primary project

[[pin]]                                  # optional static expectations for one worktree
path = "."
ports = { web = 3000 }
database = { host = "localhost", port = 5432, name = "app_main" }
compose_project = "app-main"
```

### Location and trust

- The default `.forvi.toml` is read from the primary non-bare worktree. A bare repository requires `--config`.
- Never read or merge configs from feature worktrees.
- Relative paths and globs resolve from the configuration directory.
- `init` writes to the primary worktree when invoked there, and otherwise directs the user to it.

### Worktrees

- Every non-bare registered worktree is checked automatically.
- Worktree identity is its canonical path. Its display ID is that path relative to the primary worktree's parent directory.
- `exclude` globs remove expectations and invariant checks from matching worktrees. Excluded worktrees stay in the report and in ownership attribution, so their resources are never misattributed.
- A pin whose path is not a registered worktree is reported as stale and serves as orphan evidence.

### Env files

- `env_files` defaults to `[".env"]` and is read in order; later files override earlier ones. This is Forvi's documented model, not any framework's. A running process may still override files with its own environment (§5, rule 6).
- Only declared keys and the optional `COMPOSE_PROJECT_NAME` are read. The invoking shell's variables are never inherited.
- Literal dotenv syntax only, with no expansion or command execution. Missing keys, interpolation and malformed values are reported as unverified, never guessed.
- Env files must resolve inside their worktree. An env file shared with another worktree, or resolving outside its worktree (symlink or hardlink), is reported as `ENV_FILE_SHARED`. Values that would require reading outside the worktree stay unverified.
- **Unverified values in idle worktrees.** When a worktree has no attributed active resources (listeners or running containers), unverified or missing values produce warnings without making the scan incomplete. When a worktree is active, the same values make the scan incomplete.

### Resources

- **Ports**
  - Exclusive across worktrees regardless of bind address.
  - `bind` narrows the expected listener (default: any host address). IPv4 and IPv6 wildcard and loopback bindings are treated explicitly; dual-stack behaviour is never assumed without evidence.
  - `env` may be omitted for a port verified only through pins.
- **PostgreSQL**
  - Supports `postgres://` and `postgresql://` TCP URLs with one host, a database name and an optional port (default 5432).
  - No socket, multi-host or container-network URLs in v1.
  - Loopback names and addresses normalise to one local identity. Database-name case is preserved, the URL path is decoded safely, and credentials are ignored.
  - Non-loopback hosts, ambiguous URLs (several `@`, a fragment, an encoded host) and query parameters that override the target are unverified. DNS is never resolved.
- **Compose**
  - A worktree's primary project comes from its pin or its env `COMPOSE_PROJECT_NAME`.
  - `extra_projects` patterns (`{project}` expands to the primary project) name secondary stacks the worktree may own.
- **Shared resources**
  - Resources are exclusive unless declared shared.
  - Shared declarations suppress duplicate-claim errors only for exact matching targets. They do not suppress unrelated mismatches.
  - Shared resources have no single expected runtime owner.

### Validation

- Validate schema version, unknown keys, types, port ranges, glob syntax, env key names, Compose project names and duplicate pin paths.
- Conflicting resource expectations are diagnostic findings, not parse failures.
- An absent config produces actionable setup guidance, never a healthy result.
- `init` writes a static, documented template. It never guesses a resource's intended assignment or copies credentials.

## 5. Functional requirements

| ID | Required capability | Acceptance criteria |
| --- | --- | --- |
| F01 | Git discovery | Discover primary, linked, detached, locked and missing/prunable worktrees with `git worktree list --porcelain -z`. Preserve paths with spaces and newlines. Exclude bare entries from resource checks. Show the branch or detached commit. |
| F02 | Configuration verification | Resolve every worktree's values from its env files and pins. Validate the schema. Identify stale pins, excluded worktrees and shared env files. A missing worktree is not assumed deleted if it is locked or inaccessible. |
| F03 | Port verification | Detect duplicate resolved ports, pin mismatches, unexpected listeners on resolved ports and listeners attributed to another worktree. List PID, process name, bind and ownership evidence when available. Idle resolved ports are informational, not failures. |
| F04 | Database isolation | Compare resolved PostgreSQL targets across worktrees and against pins. Identify duplicate exclusive targets, cross-worktree targets and pin mismatches. Report the endpoint only: never username, password, query parameters or raw URL. Never connect to PostgreSQL. |
| F05 | Docker isolation | Inspect local containers, including stopped ones. Compare Compose project labels, working-directory labels and published TCP ports against resolved expectations. Detect duplicate project claims, mismatches and orphaned containers supported by repository/path evidence. Several projects per worktree are normal. A stopped valid stack is not an error. |
| F06 | Evidence-based attribution | Attribute resources from Compose labels plus corroborating paths or unique project assignments, or from a listener's confirmed holder process and its canonical, existing cwd under exactly one worktree. Use the deepest matching root for nested paths. Prefer Docker publishing metadata for Docker-owned listeners; never assign a Docker engine's port-forwarding process (Docker Desktop, OrbStack, Colima) to a branch. Conflicting or missing evidence stays ambiguous or unknown. |
| F07 | Actionable findings | Every finding includes a stable rule code, severity, affected worktree/resource, expected and observed values where applicable, evidence, confidence and a concise manual remediation suggestion. No executable remediation. |
| F08 | Machine interface | Versioned JSON with worktrees, resources, findings and collector coverage. Deterministic ordering and exit codes. No ANSI, progress output or secrets on stdout. |
| F09 | Interactive TUI | Display worktrees, resources, severity totals, findings and evidence details. Navigate, filter and refresh without blocking input. Clearly distinguish stale, idle, unknown, shared, excluded and conflicting resources. |
| F10 | Graceful degradation | Missing Docker, permissions, disappearing processes, invalid relevant env values and timed-out probes never crash and never pass for successful verification. Return partial findings with explicit coverage gaps. |
| F11 | Leftover detection | Report listening processes and containers whose working directory belonged to a worktree that no longer exists, when supported by repository evidence (§5, rule 4). |

### Ownership and completeness rules

1. **An expected assignment alone is a claim, not proof.** A unique matching Compose project without a corroborating path establishes only inferred ownership.
2. **A process cwd is evidence of probable ownership, not proof of the app's runtime environment.**
   - The process that *bound* a socket may have exited or handed the socket to another process.
   - Before accusing a worktree, confirm the current holder(s). A reused PID is never treated as the binder.
   - Never inspect or dump process environment variables.
3. **One resource per published port.** If a Docker publishing record matches a host listener, represent it once. Never infer ownership from container or process name substrings.
4. **Orphans need repository evidence.** Report an orphan only when its association with this repository is supported, and its owner is absent. Supporting evidence includes: a deleted working directory under the primary worktree, a stale pin, a prunable worktree or a declared `worktree_roots` glob. A missing directory alone is insufficient. Unrelated Docker stacks are ignored; inaccessible paths remain unknown. A deleted path is never attributed to a live ancestor worktree.
5. **Inventory is a point-in-time observation.** Revalidate evidence where needed. Unresolved races are incomplete coverage.
6. **Env inspection verifies the declared files, not what a running process loaded.** A healthy report means no conflicts were found within completed checks, not guaranteed runtime isolation.
7. **Docker engine state.**
   - A confirmed stopped local engine (socket absent or refusing connections) has no running containers. The scan can still be complete.
   - An unreachable, inaccessible, remote, timed-out or otherwise unverified engine is a coverage gap, never an all-clear.

## 6. Diagnostic contract

| Severity | Codes |
| --- | --- |
| Error | `PORT_DUPLICATE`, `PORT_CONFIG_MISMATCH`, `PORT_WRONG_OWNER`, `DB_DUPLICATE`, `DB_CROSS_WORKTREE`, `DB_TARGET_MISMATCH`, `COMPOSE_DUPLICATE`, `COMPOSE_PROJECT_MISMATCH` |
| Warning | `WORKTREE_STALE`, `PORT_OWNER_UNKNOWN`, `PORT_OWNER_SUSPECTED`, `COMPOSE_OWNER_UNKNOWN`, `COMPOSE_OWNER_SUSPECTED`, `ORPHAN_CONTAINER`, `ORPHAN_SUSPECTED`, `ORPHAN_PROCESS`, `ENV_FILE_SHARED`, `CONFIG_VALUE_UNVERIFIED`, `COLLECTOR_UNAVAILABLE` |
| Info | `PORT_IDLE`, `WORKTREE_LOCKED`, `SHARED_RESOURCE` |

- **`PORT_WRONG_OWNER` needs strong contradictory evidence**: a corroborated Compose identity, or confirmed holder process(es) whose cwd lies under another worktree. Weaker evidence produces a warning.
- **One root cause, one finding.** Avoid redundant findings for the same root cause.
- **Confidence values:** `confirmed`, `inferred`, `unknown`. `confirmed` refers to the specific observation, not overall isolation.
- **Coverage.**
  - Each collector reports `complete`, `partial`, `unavailable` or `not_applicable`.
  - The overall scan is incomplete when a required collector is not complete, or when an *active* worktree has unresolved values.
  - A port that is not listening is not a coverage gap when the listener probe completed.

**JSON schema v1.**
- Top level: `schema_version`, `status` (`pass`, `fail`, `incomplete` or `error`), `coverage`, `worktrees`, `resources`, `findings`.
- Findings: `code`, `severity`, `confidence`, `worktree_ids`, `resource`, `expected`, `observed`, `evidence`, `suggestion`.
- Use structured evidence types, stable resource identifiers and deterministic ordering (severity, code, worktree ID, resource ID).
- Timestamps are explicitly volatile.
- The schema and examples are published in the repository.

| Exit | Meaning |
| --- | --- |
| 0 | Complete scan; no errors (warnings allowed unless strict) |
| 1 | Complete scan with diagnostic errors, or warnings in strict mode |
| 2 | Invalid invocation or configuration, or fatal failure |
| 3 | Incomplete scan. Findings remain available. |

Precedence: 2 > 3 > 1 > 0.

## 7. Terminal UI

```text
 FORVI                   3 worktrees · 2 errors · 1 warning · complete
 Worktree        Ports       Database        Compose      State
 app             3000        app_main        app-main     OK
 app.auth        3001        payments        app-auth     ERROR
 app.payments    3002        payments        app-pay      OK
 ─────────────────────────────────────────────────────────────
 Findings [2 errors / 1 warning]
 > DB_CROSS_WORKTREE  app.auth
   PORT_WRONG_OWNER   app.auth
   ORPHAN_CONTAINER   app-old-feature-db-1
 ─────────────────────────────────────────────────────────────
 Evidence: .env:4 · also used by app.payments
 Action: correct DATABASE_URL in the auth worktree.
 ↑↓/jk navigate   Tab switch pane   / filter   r refresh   ? help   q quit
```

**Presentation**
- Native terminal styling. Status labels are readable on their own, not conveyed by colour alone.
- Handles resize; provides a help overlay and a last-scan timestamp.

**Refresh lifecycle**
- Initial load shows a responsive loading state.
- Refresh on demand, and automatically every 5 seconds while active. Never overlap scans.
- Keep the previous snapshot visible, marked stale, during a refresh.
- Preserve selection by stable ID, not by row index.

**Terminal restoration:** on normal exit, Ctrl-C, and handled errors and panics.

## 8. Technology and architecture

- **Language and build:** Rust, stable toolchain, native release binary, single Cargo package with a reusable library and a thin CLI binary.
- **Data flow:** collectors → immutable snapshot → pure rules → report → CLI/TUI. Rules perform no I/O.
- **Code style:** typed domain values, explicit errors, bounded concurrency, minimal justified dependencies. `unsafe` is isolated to one documented OS-interface module.

Module structure, dependency choices and collection strategy are specified in [`architecture.md`](architecture.md).

## 9. Performance requirements

These are release targets, not measured results. Establish a baseline before optimising, and report misses before release.

| Metric | Target on Apple M4, 16 GB RAM |
| --- | --- |
| `forvi --help` / startup (warm) | p95 ≤ 50 ms |
| Full scan, 10 worktrees, 30 resolved ports, no Docker checks | p95 ≤ 500 ms |
| Full scan, same workload + 30 local containers, warm Docker engine | p95 ≤ 1.5 s |
| Pure rule evaluation, 100 worktrees / 1,000 resources | p95 ≤ 20 ms |
| TUI input response while scanning | The UI thread never blocks on collection |
| Peak process RSS on a normal workload | ≤ 40 MiB (tool only, excluding child processes) |
| Stripped macOS arm64 release binary | ≤ 12 MiB |
| Overall scan deadline | 5 s by default; return explicit partial results on timeout |

**Measurement method**
- Measure release builds with documented OS and tool versions, workload and hardware.
- Use at least 30 warmed runs for latency, and report cold-start runs separately.
- Record p50/p95, peak RSS, binary size and subprocess counts.
- Run functional checks in CI. Publish repeatable performance results from a stable host.

## 10. Security and reliability

- All diagnostics run without root, mutation, SQL, external network calls or telemetry.
- Never execute repo scripts, dotenv contents, Compose interpolation or arbitrary commands from config.
- Invoke system tools by absolute path, with argument arrays rather than shells.
  - Never resolve executables from relative `PATH` entries, or from entries inside a worktree or the configuration directory.
  - Restrict Docker to verified local Unix-socket endpoints. Never request privilege escalation.
- Resolve env files within their worktree. Reject non-regular files and oversized inputs. Bound subprocess output, parsing resources and execution time. Treat filesystem and process data as untrusted.
- Secrets never enter reports, errors, logs, debug output, panic messages, fixtures or terminal rendering. Redact at collection boundaries. Sanitise untrusted terminal control characters and bound displayed text.
- CI runs `cargo fmt`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test --locked`, a dependency and licence audit, and release builds. Document the MSRV and supported macOS versions.

## 11. Testing and release acceptance

Testing strategy and measurable acceptance criteria are in [`testing.md`](testing.md).

**Required end-to-end demonstration**

1. **Clean baseline.** Three worktrees with unique ports, database targets and Compose projects in their env files, with local stacks running → clean report, exit 0.
2. **Cross-worktree database.** Point auth's `DATABASE_URL` at payments' database → `DB_CROSS_WORKTREE`, exit 1, without database access.
3. **Port conflicts.** Run a listener from another worktree on auth's port → `PORT_WRONG_OWNER` with confirmed-holder evidence. Give two worktrees the same port → `PORT_DUPLICATE`.
4. **Compose and leftovers.**
   - Reuse another worktree's Compose project → mismatch.
   - Remove a nested agent worktree while its listener and container keep running → `ORPHAN_PROCESS` and `ORPHAN_CONTAINER`.
   - Unrelated containers are ignored.
5. **Recovery.** Correct everything and remove the leftovers manually → clean result again.
6. **Collector failure.** An unavailable required collector → partial JSON, explicit unknowns, exit 3.

No credentials appear in any output.

## 12. Implementation plan

Phases, tasks, acceptance criteria and progress are tracked in [`roadmap.md`](roadmap.md). Each phase ends with working code, tests, passing quality gates and small reviewable commits. Do not advance scope beyond v1 to compensate for an unfinished requirement.

## 13. Definition of done

All F01–F11 requirements and diagnostic contracts pass acceptance tests. Every release performance target is measured, and any deviation is explicitly documented.

The public repository includes:
- MIT licence, concise README, quickstart and example configuration;
- architecture notes, limitations and JSON schema;
- reproducible benchmark instructions and results;
- automated CI;
- macOS arm64 release binaries with checksums;
- a short terminal demo recording.

No placeholder features, unverified health claims or sensitive data.

A developer should be able to install the binary, configure a repository with three worktrees and understand a real isolation failure in under five minutes. Success is a useful, small, trustworthy tool — not a large framework.

## References

- [Git worktree documentation](https://git-scm.com/docs/git-worktree)
- [Worktrunk per-worktree service patterns](https://worktrunk.dev/tips-patterns/#per-worktree-services)
- [Docker Compose container labels](https://docs.docker.com/reference/compose-file/container-spec/#labels)
- [Docker Compose application model](https://docs.docker.com/compose/intro/compose-application-model/)
- [Ratatui](https://ratatui.rs/)
