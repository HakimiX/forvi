# Forvi — Independent Architecture Review

**Status:** Step 4 of the design process · **Date:** 2026-11-26 · **Reviewed:** the PRD v1.0 (now [`prd.md`](prd.md) v1.1), [`technical-research.md`](technical-research.md), [`architecture.md`](architecture.md), [`testing.md`](testing.md), [`roadmap.md`](roadmap.md)

**Verdict: conditional GO.** Implementation can start on the foundation tasks that don't depend on the configuration model. Configuration, model, attribution and rule work must wait until the specifications are amended for C1 and H1–H4. See §8.

This review doesn't change the specifications. It records findings, evidence and recommended amendments for the specification owner.

## 1. Method and evidence standard

- Every claim is labelled **[measured]** (reproduced in this review on this host), **[research]** (taken from `technical-research.md` and not re-measured), **[docs]** (from vendor documentation or source) or **[assumption]**.
- Host: Apple Silicon (arm64), macOS 26.4 (25E246), rustc 1.99.0, Git 2.56.1, Docker Desktop with Engine 29.5.2 (API 1.54, minimum 1.40). This is the same host class as the research, not the PRD's M4 reference host.
- The experiments (X1–X10) are in the appendix. Each uses disposable fixtures in a temporary directory and leaves nothing running. None touches the repository.
- **Real environment observations.** This host runs a real multi-project, agent-heavy development setup: about 40 Compose containers, agent checkouts under a tool-specific directory, and short-lived Node dev servers. Several findings come from what that environment actually looks like, not from synthetic fixtures. Project names are left out on purpose.

## 2. Summary of findings

| ID | Severity | Finding | Fix before |
| --- | --- | --- | --- |
| C1 | **Critical** | Static per-worktree configuration doesn't fit ephemeral agent worktrees. It is also the root cause of H4, M5 and part of H3. | Phase 1 (config and model) |
| H1 | High | netstat reports the PID that **bound** the socket, even after that process has exited. The planned `ESRCH` → "race" → `partial` mapping turns this into a permanent exit 2, and PID reuse can produce false ownership. | Phase 2 (ports) |
| H2 | High | "Deepest existing ancestor" canonicalisation misattributes processes and containers from deleted nested worktrees to the **primary** worktree. | Phase 2 (attribution) |
| H3 | High | Running several Compose projects from one worktree is normal (test, e2e and restore stacks). The planned `COMPOSE_PROJECT_MISMATCH` rule raises errors for all of them. | Phase 3 (compose rules) |
| H4 | High | Orphan detection almost never fires for removed worktrees, and orphaned **processes** aren't detected at all, although X2 and X3 show it is cheap. | Phase 2/3 |
| M1 | Medium | The "rightmost `@`" rule for PostgreSQL URLs silently picks one driver's interpretation. libpq disagrees. | Phase 2 |
| M2 | Medium | The Docker collector only runs when `compose_project` is declared, so the plain `docker run` stacks Worktrunk documents always show unknown owners. | Phase 3 |
| M3 | Medium | `thread::scope` can't enforce the PRD's 5 s deadline against blocking filesystem calls or Unix-socket connects. | Phase 2 (scan) |
| M4 | Medium | `git` and `docker` are resolved through an inherited `PATH`, which can contain repository directories (direnv `PATH_add bin`, `node_modules/.bin`). That breaks "never execute repository content". | Phase 1 (exec) |
| M5 | Medium | Exit code 2 means both "broken invocation" and "Docker is stopped / worktree unconfigured", so agents will see it constantly. | Product decision before Phase 3 |
| M6 | Medium | PSC-2 and PSC-3 semantics need tightening: excluded worktrees must stay visible to attribution, and env-file sharing should be detected by file identity (device + inode), not by path. | Phase 2 |
| L1–L9 | Low | Parser details, schema drift, rule-code redundancy, test-harness overreach, benchmark realism, release distribution (§3.4). | Various |

## 3. Findings

### C1 — Static per-worktree configuration defeats the target workflow (Critical)

**Problem.** The PRD and the architecture need one `[[worktrees]]` block per worktree, with a path, ports, database and Compose project. AI coding agents create and delete worktrees within minutes or hours. Under the current rules:

1. Every new worktree triggers `WORKTREE_UNCONFIGURED`, which makes the scan `incomplete` (exit 2) until someone edits `.forvi.toml` in the primary worktree. In an active agent repository Forvi will almost never exit 0. That is risk R3, rated H/H and still unmitigated.
2. Excluding agent worktrees (PSC-2, approved) hides the very worktrees most likely to cause conflicts.
3. Orphan detection depends on configured paths that have gone stale (H4). Agents never configure their worktrees, so their leftovers are never orphans.
4. Every worktree needs its own hand-maintained expected values, even though they already exist in that worktree's env files. Worktrunk derives them (`hash_port`), and agent tools copy or generate `.env` files.

**Evidence.**
- [measured] On this host, agent checkouts live under a tool-managed directory. Compose project names carry generated hash suffixes, and Node dev-server listeners were replaced by new PIDs within about a minute and then disappeared (X1).
- [research] Claude Code nests worktrees under `.claude/worktrees/` by default. The architecture's own nested-root example uses that path.

**Recommendation: an invariant-based configuration with optional pins.** The parts that stay the same across worktrees are *key names and rules*, not values. Configure those once, read each worktree's values from its own env files, and check *invariants*:

```toml
version = 1
env_files = [".env", ".env.local"]                 # PSC-1: later files win
exclude   = [".claude/worktrees/scratch-*"]        # PSC-2: no expectations, still attributed (M6)
worktree_roots = ["../app.*"]                      # optional orphan evidence for sibling layouts (H4)

[[ports]]
name = "web"
env = "PORT"
default = 3000          # what the app uses when PORT is unset; catches two worktrees both on the default

[database]
env = "DATABASE_URL"

[compose]
extra_projects = ["{project}-*"]                   # H3: test/e2e stacks of the same worktree

[[pin]]                                            # optional static expectation, the current model
path = "."
ports = { web = 3000 }
database = { port = 5432, name = "app_main" }
```

Invariants, which need no per-worktree entries:

| Invariant | Rule codes (PRD names kept) |
| --- | --- |
| No two worktrees resolve to the same non-shared port, DB target or Compose project | `PORT_DUPLICATE`, `DB_CROSS_WORKTREE` / `DB_DUPLICATE`, `COMPOSE_DUPLICATE` |
| A listener on worktree A's resolved port is owned by A, or no owner is known | `PORT_WRONG_OWNER`, `PORT_OWNER_SUSPECTED`, `PORT_OWNER_UNKNOWN` |
| A container whose `working_dir` is under A carries one of A's projects | `COMPOSE_PROJECT_MISMATCH` |
| A pinned value equals the observed value | `PORT_CONFIG_MISMATCH`, `DB_TARGET_MISMATCH` (pins only) |
| Leftovers have repository evidence and no live worktree | `ORPHAN_*` (H4) |

**Trade-offs.**
- *Lost:* without a pin, a worktree whose value is unique but "wrong" isn't flagged. It is harmless for isolation unless it collides with a resource outside every worktree. Pins keep that check for anyone who wants it.
- *Gained:* zero edits per worktree, and `WORKTREE_UNCONFIGURED` disappears (every worktree is checked automatically). `init` becomes a static template, with no worktree enumeration, ID sanitisation or deduplication. A whole class of config-versus-Git path-matching code goes away.
- *Trust:* unchanged. The configuration still comes only from the primary worktree, and feature-worktree env files were already read under the current design.
- *Open question for product:* a worktree with no env file and no `default` gives `CONFIG_VALUE_UNVERIFIED`. One option is to make it a warning without `incomplete` when no runtime resource is attributed to that worktree (it is idle). The current PRD treats it as incomplete.

This sits inside the mandate of PSC-4 ("minimise static configuration without Worktrunk"). It changes `config.rs`, `model.rs`, `init` and the rule inputs, all Phase 1 deliverables, so it must be decided before Phase 1 starts. Post-v1 Worktrunk integration then becomes "another source of resolved values", with no extra concept.

### H1 — The netstat PID is the binder, not the holder (High)

**Evidence.**
- [measured] X4: a parent binds, forks, and the child (with a different cwd) accepts connections. netstat keeps reporting the **parent's** PID.
- [measured] X5: the binder exits and its forked child keeps the listening socket. netstat still reports the **dead** binder's PID with an empty name (`:35229`), so `proc_pidinfo` returns `ESRCH`.
- [measured] X6: a targeted `lsof -nP -iTCP:<port> -sTCP:LISTEN -Fpc` returns the real holder (the child PID) in about 80 ms.

**Consequences under the current design.**
- Architecture §6.5 step 3 maps `ESRCH` → `Exited` → "race" → ports coverage `partial` → status `incomplete` → exit 2. Daemonising servers and supervisor handoffs (binder exits, child serves) make that **permanent**, not transient.
- The dead binder's PID can be **reused** by an unrelated process. Its cwd would then be attributed to the listener, which can produce a false `PORT_WRONG_OWNER` error.
- The confidence model treats netstat's PID as "the socket's last PID". X4 shows that accepting connections does not update it, so it effectively behaves as the creator PID. Limitation L1 and risk R2 understate this.

**Recommendation.**
1. Keep netstat as the **completeness** source. It sees root and other-user listeners that lsof misses (re-verified in X1: 60 listeners from netstat versus 51 from lsof as non-root, including PIDs 1, 483 and 976 owned by root and `_networkd`).
2. Classify `ESRCH` on a netstat PID as `BinderExited`, meaning "owner unknown", **not** a race. If the PID also vanished between two netstat samples, re-run netstat once (about 7 ms, X1) before calling it a race.
3. **Confirm before accusing.** Before emitting an error-level ownership finding, or when the netstat PID is dead, run one targeted `lsof -iTCP:<port> -sTCP:LISTEN` for that port. It returns the real same-user holder(s). Bound it (for example ≤ 4 calls per scan, only for relevant ports) and treat its exit status 1 as "no same-user holder", never as an error. The PRD's lsof only fails as a *complete* inventory; it is the right *targeted* confirmation tool.
4. Reject PID reuse cheaply: read `pbi_start_tvsec/usec` (`PROC_PIDTBSDINFO`). If the process started after the scan's netstat call began, the PID isn't the binder (X10: about 27 µs per call).

Cost: about 30 LOC in `ports.rs` plus one extra `proc_pidinfo` flavour in `sys/macos.rs`. It also gives the PRD's "strong evidence" requirement for `PORT_WRONG_OWNER` a concrete meaning: the cwd of a *confirmed holder*.

### H2 — Missing observed paths are attributed to an ancestor worktree (High)

**Evidence.**
- [measured] X2: `proc_pidinfo(PROC_PIDVNODEPATHINFO)` keeps returning a process's original cwd path after that directory is deleted.
- [measured] X3: a real repository with a nested worktree `.claude/worktrees/agent-1` runs a listener from that worktree, then `git worktree remove --force` removes it. The listener keeps running, and its cwd still reads `…/x3-repo/.claude/worktrees/agent-1` (missing). The architecture's rule (E2, §6.2: "missing paths canonicalised through their deepest existing ancestor"), applied to observed paths, resolves it to `…/x3-repo/.claude/worktrees`, which the root index places under the **primary worktree**.

**Consequences.** A dev server left behind by a deleted agent worktree is attributed to `main`:
- on `main`'s expected port, it looks *correctly owned*: a misleading all-clear;
- on another worktree's port, it raises `PORT_WRONG_OWNER` blaming `main`;
- Compose `working_dir` labels for removed nested worktrees are misattributed the same way, either confirming ownership or raising `COMPOSE_PROJECT_MISMATCH` against `main`.

**Recommendation.** Use different path rules for *declared* and *observed* paths:
- Declared config paths may still resolve through their deepest existing ancestor, which is needed to recognise stale entries.
- For observed paths (process cwd, Compose `working_dir`), `stat` the path first. If it doesn't exist, the observation is `Deleted(lexical path)`. It may match **only** stale or prunable roots exactly or by prefix, never a live ancestor root. It feeds orphan evidence (H4), not ownership.
- Add a unit test and an `it_ports` case reproducing X3.

### H3 — Several Compose projects per worktree are normal (High)

**Evidence.** [measured] This host's Docker inventory (X8) includes, from the same `working_dir`:
- a primary project `<app>`;
- hash-suffixed test projects (`<app>-test-<hash>`);
- restore projects (`<app>-restore-<hash>`).

These were all started with `docker compose -p …` from one checkout. Agent orchestrators add their own hashed project names.

**Problem.** Architecture §7.3 makes it an **error** when a container under A carries any project other than A's single expected `compose_project`. Every legitimate secondary stack becomes `COMPOSE_PROJECT_MISMATCH`. With static config, the hashed projects can't even be declared.

**Recommendation.**
- Let each worktree own a *set* of projects: its resolved primary project plus patterns (`extra_projects = ["{project}-*"]` or explicit globs).
- A project outside that set whose containers sit under A becomes an `INFO`/evidence row, not an error.
- Keep errors for real isolation failures:
  - the same project name is resolved by two worktrees (`COMPOSE_DUPLICATE`);
  - A's resolved project has containers whose `working_dir` is under B (`COMPOSE_PROJECT_MISMATCH`, which is what `docker compose -f ../B/compose.yaml` produces, because Compose uses the first file's directory as the project directory [docs]).

### H4 — Orphan detection misses the main case, and orphaned processes aren't covered (High)

The README promises "resources whose worktree no longer exists".

**Problems.**
- `ORPHAN_CONTAINER` requires a stale *configured* path or a *prunable* Git entry. `git worktree remove`, the normal path and the one agents use, erases both the Git entry and (by C1) any reason to have configured the worktree (X3 output: the inventory shows only `main`). The headline scenario produces no finding.
- Processes left running from deleted worktrees (X2, X3) are a very common agent leftover. No rule exists for them.
- §6.5 resolves cwd only for PIDs on "relevant ports". A leftover dev server on an undeclared port is never examined.

**Evidence.** [measured] X10: resolving cwd and start time costs about 27 µs per PID with `libc`. All of this host's 60 listeners cost under 2 ms. The relevant-ports optimisation saves nothing measurable and causes false negatives.

**Recommendation.**
1. Resolve cwd for **every** listener PID (still one netstat call).
2. Orphan evidence, strongest first:
   - an observed `Deleted` path (H2) equal to or under a stale or prunable root;
   - a `Deleted` path under the **primary worktree** (the nested layout, zero config);
   - a `Deleted` path matching a declared `worktree_roots` glob (sibling layouts such as Worktrunk's `../repo.branch`).
3. Add `ORPHAN_PROCESS` (warning; the PRD codes are a minimum) alongside `ORPHAN_CONTAINER`. A missing directory *outside* those roots stays ignored, as PRD rule 4 requires.

### M1 — PostgreSQL URL ambiguity: keep the custom parser and refuse to guess (Medium)

**Evidence.** [measured] X9 feeds the same URLs to libpq 18 (via psycopg 3.3.9, `PQconninfoParse`) and to node-postgres's `pg-connection-string`:

| URL fragment | libpq | node-postgres | Architecture §6.4 |
| --- | --- | --- | --- |
| `u:p@ss@localhost:5434/app_pay` | host **`ss@localhost`** | host `localhost` | rightmost `@` → `localhost` (picks node's reading) |
| `u:p/ss@localhost:5434/app_pay` | host `u`, port `p` | error | split at the first `/` → unverified (fine) |
| `u:p#ss@localhost:5434/app_pay` | host `localhost` (no fragment) | error | cut at `#` → host `u`, unverified (fine but for the wrong reason) |
| `?dbname=app_pay` | db **overridden** | ignored | unverified (correct) |
| `?port=5434` / `?host=/tmp` | overridden | overridden | unverified (correct) |
| `%2Ftmp` host | Unix socket `/tmp` | Unix socket `/tmp` | treated as a hostname → `NonLoopbackHost` (honest but imprecise) |

**Recommendation.**
- Keep D4. No crate models driver divergence. `url` adds 28 crates [measured: 78 → 106 unique crates], and 9 even with the no-IDNA backend pinned (`idna_adapter = "=1.0.0"`), and it would still need the libpq overlay.
- Make every ambiguity **unverified** instead of resolving it:
  - more than one `@` in the authority (`AmbiguousUserinfo`);
  - any `#`;
  - a percent-encoded host (`EncodedHost`).
- Document that `?options=-csearch_path=…` and Prisma-style `?schema=` isolation aren't modelled, so two worktrees sharing a database with different schemas look duplicated. Users can declare that database as shared.

### M2 — Docker inventory is gated on Compose declarations (Medium)

D10 rightly inventories all containers so that plain `docker run` listeners (Worktrunk's documented DB pattern) can be joined. Yet §6.6 makes the whole collector `not_applicable` unless a `compose_project` is declared. In exactly those Worktrunk-style setups, every Docker-proxied DB port is owned by `com.docker.backend` (cwd `~/Library/Containers/com.docker.docker/Data`, X10) and becomes `PORT_OWNER_UNKNOWN`.

**Recommendation.** Run the Docker collector as **best effort** whenever a local Unix endpoint resolves (`docker context inspect` about 18 ms, `/_ping` 3.5 ms; [measured] X7 and X8). It is *required*, so its failure counts towards incompleteness, only when Compose resources are declared. Otherwise it is optional, and failure only downgrades the join. Show container names in evidence, never use them for ownership.

### M3 — The deadline isn't enforceable with `thread::scope` (Medium)

`thread::scope` joins every thread before returning. Several syscalls on the scan path can block outside any subprocess deadline:
- `canonicalize`, `stat` and `read` on iCloud-evicted files, which are common when repositories live under `~/Documents` with "Optimise Mac Storage", or on network volumes;
- `UnixStream::connect`, which has no timeout in std.

The test plan's deadline check uses a `FakeProbe` that hangs, which a cooperative fake can satisfy without proving anything about real blocking calls [assumption: the iCloud and network cases weren't reproduced here].

**Recommendation.** Run each collector on a detached `std::thread::spawn` thread that returns results over a channel. The orchestrator waits with `recv_timeout(deadline)` and marks late collectors `unavailable (Timeout)`. In the TUI worker, never start a second scan while an abandoned collector thread is still alive (track a counter). This is about the same amount of code as `thread::scope`.

Parallelism itself is a minor gain: about 15 ms out of about 110 ms on the research host. Running collectors sequentially would also meet every target, but the detached-thread design gives parallelism and a real deadline together.

### M4 — `PATH` lookup can execute repository content (Medium)

The PRD says Forvi must "never execute repo scripts". The architecture resolves `git` and `docker` through the inherited `PATH`. direnv's `PATH_add bin`, `npm run` (which prepends `node_modules/.bin`) and agent harnesses routinely put **repository directories** on `PATH`, and repositories do ship `bin/docker`-style wrappers.

**Recommendation.** Resolve executables once per scan, skipping relative `PATH` entries and any entry inside a discovered worktree or the config directory. Record the resolved absolute paths in coverage evidence. About 25 LOC.

### M5 — Exit code 2 is overloaded (Medium, needs product decision)

Exit 2 means "invalid invocation, configuration or fatal error" **and** "incomplete scan". Combined with "Docker engine not running → required collector unavailable" and unverified env values, agents will receive exit 2 for routine states and can't tell them from a broken tool without parsing JSON.

**Options.**
- (a) Keep exit 2 but document that agents must branch on JSON `status`.
- (b) Add exit 3 for `incomplete`. Recommended: cheap, and it can only be done before v1 freezes the contract.
- (c) Also treat a cleanly stopped engine (socket absent, or `ECONNREFUSED`) as "no running containers": the port join is complete, and only orphan inventory is partial.

The PRD's exit table is a product contract, so this is listed in §6.

### M6 — Exclusion and env-sharing semantics (Medium)

- **PSC-2.** An excluded worktree must still be in the attribution root index and in the report, as `excluded` with the pattern that matched. Otherwise its listeners become "unknown", or, for nested layouts, are attributed to the primary worktree: the same failure as H2. Exclusion means "no expectations or invariants for this worktree". It never means invisible.
- **PSC-3.** Detect sharing by **file identity** (`(st_dev, st_ino)` of the opened file) across all worktrees' env files, not only by canonical path. That catches symlinks into another worktree, symlinks to one shared external file, and hardlinks, with one comparison. It is simpler than the `OutsideWorktree { inside }` path reasoning and fixes a false negative (hardlinks). A dedicated `ENV_FILE_SHARED` code is appropriate. Reading a symlink target outside the worktree stays forbidden by PRD §10; report those as shared-external and unverified.
- **PSC-1.** Precedence must be explicit and documented as Forvi's model, not any framework's. Next.js, Vite and Rails each layer differently, and *process environment overrides files* in nearly all of them. That residual blind spot is limitation L2.

### Low findings

| ID | Finding | Recommendation |
| --- | --- | --- |
| L1 | [measured] netstat's process name can contain spaces (`Code Helper (Plu…`) or be empty when the binder has exited (`:35229`). The 16-character truncation is confirmed. | Parse PID only, as the `:<digits>` suffix of the token at the header-derived offset from the right; take names from `proc_name`. Add fixtures for empty and spaced names. Capture real `netstat -anvW` fixtures from macOS 14 and 15 before Phase 2; only 26.4 is verified (R1). |
| L2 | The JSON Schema is hand-written, with a `jsonschema` dev-dependency to validate it. | Prefer generating it (`schemars`) and golden-checking the committed file, so the schema can't drift from the types. Either is acceptable; drift is the risk. |
| L3 | Rule codes encode confidence twice: `*_UNKNOWN` / `*_SUSPECTED` / `ORPHAN_SUSPECTED`, plus a `confidence` field. | Stable codes are forever after v1. Consider merging pairs and relying on `confidence` before the schema is published. Product call. |
| L4 | The architecture lint (grep for `use` paths) and the p95 TUI input-latency harness cost effort for little assurance. | Use module visibility (`pub(crate)`, private submodules). Replace the latency harness with the structural rule "the UI thread never blocks" plus a test that `update()` performs no I/O. |
| L5 | The benchmark fixture (30 `nc` listeners) doesn't represent busy hosts. | Add a run with ≥ 2,000 established sockets (netstat output size), and cold-engine Docker runs. Record subprocess counts including targeted `lsof` (H1). |
| L6 | Order of collection. A container started between the Docker list and netstat leaves a listener with no container match. | Take netstat **before** the container list, so running containers are a superset at join time. Within a parallel design, start Docker last. Residual skew stays a documented race. |
| L7 | The child-environment allowlist drops `XDG_CONFIG_HOME`, so Git ignores `safe.directory` set in a custom XDG config and can produce a spurious "dubious ownership" fatal error. | Add `XDG_CONFIG_HOME` to the Git allowlist. |
| L8 | Release distribution. Browser-downloaded unsigned binaries are blocked by Gatekeeper. Intel CI: `macos-15-intel` is the last x86_64 hosted runner and retires around August 2027, and macOS 26 is the last Intel release [docs]. | Ship through a Homebrew tap and `cargo install`, and document `curl` installs. Cross-compile x86_64 and run one smoke job on `macos-15-intel` while it exists. Notarisation can follow v1. |
| L9 | Intra-file `${VAR}` interpolation is marked unverified, which is correct (plain Node `dotenv` doesn't expand; Next.js and python-dotenv do) but common. | Keep it unverified in v1, with a precise reason in output. Revisit an opt-in `expand = "braced"` mode, which would resolve only from the declared files and never from the process environment, after user feedback. |

## 4. Topic assessments

### 4.1 Resource discovery and attribution

| Area | Assessment |
| --- | --- |
| Git (F01) | **Sound.** One `--porcelain -z` call, `stat` per path, `GIT_*` scrubbing, `core.fsmonitor=false`. X3 re-confirmed that `worktree remove` leaves no trace, which drives H4. |
| Listener inventory | **Sound source, unsound PID semantics** (H1). netstat is the only unprivileged complete source. There is no libxo/JSON mode on macOS netstat ([measured] `--libxo: illegal option`). `sysctl pcblist_n` is private ABI. The text format is the pragmatic choice. |
| Process attribution | **Needs H1 and H2.** cwd is useful evidence. [measured] On this host, the one long-lived `node` listener was a desktop app's backend with cwd `/`, correctly "unknown". |
| Docker attribution | **Sound** join by `(port, compatible address)` and never by process name. **Needs H3 and M2.** |
| Env and DB | **Sound** boundary design (secrets reduced inside the parser). **Needs M1 and M6.** |

### 4.2 False positives, false negatives and misleading all-clears

| Scenario | Current design | After recommendations |
| --- | --- | --- |
| Agent worktree created, nothing configured | exit 2 forever | checked automatically (C1) |
| Server left running from a deleted nested worktree, on `main`'s port | **reported as owned by `main` (false all-clear)** | `ORPHAN_PROCESS` (H2, H4) |
| Same, on another worktree's port | **false `PORT_WRONG_OWNER` blaming `main`** | `ORPHAN_PROCESS` |
| Daemonising server (binder exited) on an expected port | permanent `partial`, exit 2 | real holder via targeted lsof (H1) |
| PID reused after the binder exited | possible false error | rejected by start time (H1) |
| `<app>-test-<hash>` stack in the same worktree | **false error** | info (H3) |
| `docker run` DB on an expected port, no Compose declared | `PORT_OWNER_UNKNOWN` | joined to the container (M2) |
| Password with a raw `@` in `DATABASE_URL` | reports node's reading as fact | unverified (M1) |
| Hardlinked `.env` across worktrees | not detected | `ENV_FILE_SHARED` (M6) |
| App loads env from shell, direnv or mise | verifies `.env` (L2) | unchanged; documented limitation |
| `localhost` and `127.0.0.1` reaching different servers | merged (L3 in architecture) | unchanged; documented limitation |

### 4.3 Native macOS APIs and `unsafe`

- [measured] X10: a prototype `sys/macos.rs` needs about 30 lines of logic using `libc` 0.2.191 only, with no bindgen. `proc_pidinfo` covers `PROC_PIDVNODEPATHINFO` and `PROC_PIDTBSDINFO`; `proc_name` gives the name. `EPERM` (PID 1) and `ESRCH` (dead PID) map cleanly.
- `libc` represents `vip_path` as `[[c_char; 32]; 32]`. The safe wrapper must reinterpret that as `MAXPATHLEN` bytes and use `CStr::from_bytes_until_nul`, and it must check `n == size_of::<T>()` before `assume_init`. Put both in the review checklist (R8).
- **Agree with D2 and D3.** An isolated, size-checked FFI module beats `libproc` (bindgen, `pidcwd` unimplemented on macOS) and `sysinfo` (a large tree for two syscalls). Add `start_time(pid)` for H1.

### 4.4 Docker socket access

- **Endpoint (agree with D6).** [measured] X7: `docker context inspect` honours `DOCKER_HOST` over `DOCKER_CONTEXT` (`tcp://`, `ssh://` and `unix:///nonexistent` are all reported verbatim), resolves the Desktop context without `HOME`, and confirms `/var/run/docker.sock` is absent on this host.
- **Transport (agree with D6).** [measured] X8: `HTTP/1.0` gets a close-delimited body with no chunking and no `Content-Length` (88 ms for 40 containers, 81 KB). `HTTP/1.1` gets `Transfer-Encoding: chunked` plus keep-alive, which hung for a 5 s read timeout. HTTP/1.0 is the simpler and correct choice. A truncated body must be detected as a JSON parse failure, not as success.
- **Data minimisation (agree with D5).** The list response includes `Command`, `Mounts` and every label. Commands can contain secrets, so the filtering visitor must drop them during deserialisation, as planned. Never call inspect, which returns `Config.Env`.
- **Security.** Socket access is root-equivalent, but Forvi sends only constant `GET` request lines with no user-controlled path segment. All response data is untrusted, size-capped and sanitised. That is acceptable.
- **Compatibility.** OrbStack and Colima are reached through contexts. Podman Compose uses different labels (`io.podman.compose.*`), which are out of scope; document it. Containers using host networking publish no `Ports` and show as unknown; document it.

### 4.5 Races and stale snapshots

The PRD's point-in-time model and "revalidate or report incomplete" rule are right. Specific races and their handling:
- PID exit or reuse between netstat and `proc_pidinfo`: H1.
- Git list then `stat`: handled.
- Env file rewritten during read: editors rename atomically, and a single read is acceptable.
- Container start between list and netstat: L6.

The TUI design (one scan in flight, coalesced requests, stale marker, selection by stable key) is sound. With targeted lsof added, bound the confirmations per scan so 5 s auto-refresh stays cheap.

### 4.6 Rust architecture, dependencies and performance

- **Agree:**
  - one crate with a library plus a thin binary;
  - pure rules over an immutable snapshot;
  - no async runtime;
  - `clap`, `serde`, `toml`, `ratatui` (no default features) and `thiserror`;
  - a custom dotenv parser ([measured] `dotenvy` 0.15.7 `parse.rs:265` calls `env::var` during substitution, which violates the PRD);
  - the exec runner from E7.
- [measured] The proposed set resolves to **78** unique normal-dependency crates (`toml` now resolves to 1.2.3, `ratatui` to 0.30.2, `clap` to 4.6). That is fine. **Don't** add `url`.
- **Performance** is not a risk: netstat takes about 7 ms [measured], Git about 6 ms [research], Docker about 90 ms [measured], and cwd lookups are µs [measured]. The targets (0.5 s and 1.5 s) leave large headroom even on an M4. Optimise nothing before Phase 5 measurements.
- **Memory** is trivially within 40 MiB. Don't add arena or zero-copy work beyond borrowing from one read buffer, which is already planned.

### 4.7 Tests, benchmarks and release readiness

- **Strong:** pure-first layering, secret canaries, prefix-guarded Docker cleanup, the live netstat contract test, and property tests for parser totality.
- **Add:**
  - the X3 nested-deletion scenario;
  - the X5 binder-exit scenario;
  - the H3 multi-project scenario;
  - a hardlinked env file;
  - the `PATH`-hijack check (M4);
  - a real blocking-filesystem deadline test, using a FIFO opened for reading, which blocks without iCloud, to prove M3.
- **Trim:** the architecture grep lint and the latency harness (L4). Coverage percentages stay reported, not gated.
- **Release:** L8.

## 5. Decisions this review agrees with

| Decision | Why it holds |
| --- | --- |
| D1 netstat over lsof for inventory | Re-measured: complete, about 7 ms, sees root listeners. lsof keeps a narrower role (H1). |
| D2 and D3 isolated `libc` FFI | Prototype confirmed. Minimal and auditable (§4.3). |
| D4 custom libpq-subset parser | Driver semantics diverge (X9). No crate models this. `url`'s weight is confirmed. |
| D5 no inspect | `Config.Env` exposure. The list response is enough. |
| D6 context inspect plus HTTP/1.0 | Precedence and framing verified (X7, X8). |
| D7 custom dotenv | `dotenvy` substitution from the process environment verified. |
| D8 std exec runner | Simple and adequate (keep process-group kill out unless needed). |
| D9 query overrides are unverified | libpq honours `host`, `port` and `dbname`; node-postgres ignores `dbname`. Unverified is the only honest outcome. |
| D10 inventory all containers | Needed for `docker run` stacks; extend with M2. |
| Evidence-first coverage model, redaction at the parse boundary, deterministic ordering | Correct foundations for scripts and agents. |
| Bind semantics ("exclusive regardless of bind") | E5 is consistent with how `SO_REUSEADDR` defaults behave. |

## 6. Decisions requiring product input

| # | Decision | Recommendation |
| --- | --- | --- |
| P1 | Adopt the invariant-based config with optional pins (C1) | Adopt for v1 |
| P2 | Distinct exit code for `incomplete` (M5) | Add exit 3 |
| P3 | Stopped Docker engine: incomplete, or "no containers"? (M5c) | Port join complete; orphan inventory partial |
| P4 | Missing env values in idle worktrees: incomplete or warning? (C1) | Warning when no runtime resource is attributed |
| P5 | New codes `ORPHAN_PROCESS`, `ENV_FILE_SHARED`; merge confidence-duplicate codes? (H4, M6, L3) | Add both; decide merging before publishing schema v1 |
| P6 | Ship Intel binaries? (L8) | Cross-compile; drop when the runner retires |

## 7. Effort and complexity

**Is 4–5 weeks and about 4,000 LOC realistic?** Yes, for one experienced engineer. The estimate isn't inflated, and no radically smaller design gives equal quality. The simpler design moves effort from per-worktree configuration plumbing to the correctness fixes above. It does not delete large amounts of code.

| Module | Revised estimate (LOC) | Change vs plan |
| --- | --- | --- |
| `cli`, `main` | 150 | — |
| `config` (repo-level rules, pins, static `init` template) | 300 | smaller (C1 removes per-worktree path matching and `init` enumeration) |
| `model` | 300 | — |
| `exec` (+ safe executable resolution) | 180 | +M4 |
| `git` | 150 | — |
| `env` (multi-file, file identity) | 250 | +PSC-1, PSC-3 |
| `postgres` | 150 | — |
| `ports` (netstat, all-PID resolution, targeted confirmation) | 300 | +H1, H4 |
| `sys/macos` | 60 | +start time |
| `docker` | 350 | — |
| `rules` + attribution | 650 | redistributed (fewer mismatch rules, plus orphan and identity rules) |
| `report`, `output`, `sanitize` | 400 | — |
| `tui` | 650 | — |
| **Total** | **≈ 3,900** | about the same as the plan |

**Where effort can actually be saved (about 3–5 days):**
- static `init`, with no worktree enumeration (C1);
- no architecture grep lint, no latency harness (L4);
- a generated JSON Schema (L2);
- sequential or detached collectors with no extra orchestration layer (M3);
- a TUI limited to the PRD §7 three-pane layout, with no extra views.

**Schedule fallback if needed:** release `doctor` and `--json` first (Phases 1–3 + 5), then the TUI as 1.0. The README lists the TUI in the first release, so that is a product call, not a recommendation.

**Overengineering check.** The design is mostly proportionate. The real complexity risk is the rule surface: 21+ codes with suppression interactions. Keep rules as small functions over maps, as planned, and resist adding rules beyond those listed here.

## 8. Unresolved risks

| Risk | Status |
| --- | --- |
| netstat `-v` column layout on macOS 14 and 15 (R1) | Unverified here. Capture fixtures before Phase 2. |
| Last-PID semantics for socket-activated listeners (launchd, systemfd) | Reported unknown. Targeted lsof helps only for same-user holders. |
| Env actually loaded by the running process (shell, direnv, mise, process managers) | Out of reach without reading process environments, which the PRD forbids. Documented limitation. |
| Driver-specific DB URL semantics beyond libpq and node-postgres (Prisma, JDBC, Rails) | Ambiguity → unverified (M1). Some valid URLs will be unverified. |
| OrbStack, Colima and Podman port-proxy behaviour | Unverified. Manual check before release (R4). |
| Agent tools that use full clones instead of worktrees | Outside Forvi's scope; document. |
| Performance on the M4 reference host | Very likely fine (large headroom), but unmeasured (R6). |

## 9. Verdict

**Conditional GO.**

- **Start now** (unaffected by C1–H4): 1.1 crate and tooling, 1.2 CI, 1.4 exec (with M4), 1.6 Git collector, 2.2 PostgreSQL parser (with M1), 2.3 `sys/macos.rs` (with start time), and the pure netstat parser part of 2.4 (with L1 fixtures).
- **Block until the specifications are amended:**
  - 1.3 model, 1.7 config, 1.8 `init` (C1, P1);
  - 2.5 attribution (H1, H2);
  - 2.7–2.9 rules and scan (H1, H4, M3);
  - 3.2–3.3 Docker attribution and Compose rules (H3, M2);
  - 3.4 exit codes (M5, P2–P3).
- **Ship gate:** every High finding fixed and covered by the tests in §4.7, and every §6 decision recorded.

The core technical choices (netstat, isolated FFI, raw HTTP/1.0 to Docker, custom parsers, std threads, pure rules) are well-founded and verified. The weaknesses are in the *product model* (static per-worktree config) and in *attribution edge cases* that are routine in agent workflows. All are fixable before implementation at modest cost.

## Appendix — Experiments

All commands run unprivileged on macOS. `$T` is a fresh temporary directory. Port numbers are arbitrary free ports.

**X1 — netstat inventory, visibility, timing, libxo**
```sh
/usr/sbin/netstat -anvW -p tcp | head -2                       # header: … process:pid state options gencnt flags flags1 usecnt rtncnt fltrs
/usr/sbin/netstat -anvW -p tcp | awk '/LISTEN/{print $1,$4,$(NF-8)}' | sort -u | wc -l   # 60
/usr/sbin/lsof -nP -iTCP -sTCP:LISTEN -Fn | grep '^n' | sort -u | wc -l                # 51
time (for i in $(seq 10); do /usr/sbin/netstat -anvW -p tcp >/dev/null; done)          # 0.071 s total ≈ 7 ms
/usr/sbin/netstat --libxo json -an                                                     # illegal option
```
Root and `_networkd` listeners (PIDs 1, 483, 976) appear with PIDs in netstat. Names contain spaces and are cut to 16 characters. Short-lived Node listener PIDs changed within about a minute.

**X2 — cwd of a process whose directory was deleted**
```sh
mkdir $T/wt; (cd $T/wt && exec python3 -c 'import socket,time;s=socket.socket();s.bind(("127.0.0.1",47311));s.listen();time.sleep(30)') &
rm -rf $T/wt; ./cwd $!        # proc_pidinfo(PROC_PIDVNODEPATHINFO) still returns $T/wt
```
`cwd` is a 25-line C program that calls `proc_pidinfo(PROC_PIDVNODEPATHINFO)`, `PROC_PIDTBSDINFO` and `proc_name`, and prints the path, start time or errno.

**X3 — deleted nested worktree is attributed to the primary worktree**
```sh
git init -b main $T/r && cd $T/r && git commit --allow-empty -m init
git worktree add .claude/worktrees/agent-1 -b agent-1
(cd .claude/worktrees/agent-1 && exec python3 -c '…listen on 47312…') &
git worktree remove --force .claude/worktrees/agent-1
git worktree list --porcelain -z | tr '\0' '|'   # only main remains
# cwd still reports …/.claude/worktrees/agent-1 (missing); its deepest existing ancestor is …/.claude/worktrees ⊂ primary worktree
```

**X4 — netstat PID across fork():** a parent binds in A, forks, and the child `chdir`s to B and `accept`s. netstat shows the parent PID before and after the accept, and after the child is killed.

**X5 — binder exits, child holds the socket:** netstat shows `:<dead binder pid>` with an empty name, and `proc_pidinfo` returns `ESRCH`.

**X6 — targeted confirmation:** in the X5 state, `lsof -nP -iTCP:<port> -sTCP:LISTEN -Fpc` returns `p<child pid>` in about 80 ms.

**X7 — Docker endpoint precedence**
```sh
docker context inspect --format '{{json .Endpoints.docker.Host}}'                                  # unix://$HOME/.docker/run/docker.sock
DOCKER_HOST=tcp://10.0.0.1:2375 docker context inspect --format '{{json .Endpoints.docker.Host}}'  # "tcp://10.0.0.1:2375"
DOCKER_HOST=tcp://10.0.0.1:2375 DOCKER_CONTEXT=desktop-linux docker context inspect …             # DOCKER_HOST wins
env -i PATH=/usr/bin:/bin:/usr/local/bin docker context inspect …                                  # still resolves the Desktop context
```

**X8 — Docker framing and inventory:** a raw Python Unix-socket client sends `GET /v1.41/containers/json?all=1`:
- with `HTTP/1.0`: 200, no `Content-Length` or `Transfer-Encoding`, EOF-delimited, 88 ms, 81 KB, 40 containers;
- with `HTTP/1.1`: chunked plus keep-alive, so reading to EOF hits the 5 s timeout;
- `/_ping`: 3.5 ms with `Api-Version: 1.54`.

The inventory shows several Compose projects sharing one `working_dir` (H3) and the label `com.docker.compose.project.environment_file`.

**X9 — PostgreSQL URL semantics:** `psycopg 3.3.9` (libpq 18.0.6) `conninfo_to_dict` compared with `pg-connection-string@2` `parse` on the URLs in the M1 table. Both were installed into a throwaway venv and `node_modules`.

**X10 — Rust FFI prototype and dependency weight**
- `libc` 0.2.191 `proc_pidinfo` for cwd and start time: 8 lookups in 218 µs; `EPERM` and `ESRCH` mapped.
- Dependency weight: the proposed set gives 78 unique normal crates; adding `url` gives 106; pinning `idna_adapter = "=1.0.0"` gives 87.
- `dotenvy` 0.15.7 `src/parse.rs:265`: `env::var(substitution_name)`.

## 10. Resolution log

**Consolidated:** 2026-11-26, into [`prd.md`](prd.md) v1.1, [`architecture.md`](architecture.md), [`testing.md`](testing.md) and [`roadmap.md`](roadmap.md).

### Product decisions (§6)

| # | Decision |
| --- | --- |
| P1 | **Adopted.** Repository-wide configuration with optional per-worktree pins. New worktrees need no config edits. `WORKTREE_UNCONFIGURED` is removed. |
| P2 | **Adopted.** Exit 3 means incomplete. Precedence is 2 > 3 > 1 > 0. |
| P3 | **Adopted, with one refinement.** A confirmed stopped local engine (`ENOENT` or `ECONNREFUSED`) means no running containers, and Docker coverage stays complete with an `engine_stopped` note. Unreachable, inaccessible, remote or timed-out engines are coverage gaps. |
| P4 | **Adopted.** Unverified values in idle worktrees are warnings. In active worktrees they make the scan incomplete. The text header always shows the unverified count. |
| P5 | **`ORPHAN_PROCESS` and `ENV_FILE_SHARED` adopted** (hardlink and symlink detection by `(dev, ino)`). **Merging the confidence-duplicate codes is declined:** the PRD names stay, because `SUSPECTED` (contradictory evidence) and `UNKNOWN` (no evidence) lead to different user actions. |
| P6 | **Intel deferred.** v1 ships arm64 only; Intel binaries return once they can be properly tested. |
| — | Direct Worktrunk integration is deferred to after v1. PSC-1, PSC-2 and PSC-3 are retained (multi-file env, `exclude`, shared env detection). |

### Findings

| ID | Resolution | Where |
| --- | --- | --- |
| C1 | **Resolved by P1.** Values come from each worktree's env files; pins are optional. `default` port values are **deferred**: under the idle/active model, a missing value in an idle worktree already warns. Defaults would add duplicate noise between idle worktrees for little gain. | PRD §4; architecture §6, §8.1 |
| H1 | **Resolved.** The netstat PID is treated as the binder. A start time later than the netstat spawn time marks a reused PID, whose cwd is never read. `ESRCH` means the binder exited, which is not a race. Accusations need holder confirmation through one batched `lsof` call for suspect ports (≤ 32 ports, deadline-bounded). An lsof exit of 1 means "no same-user holders". If confirmation fails, an accusation downgrades to a warning. Verified: a batched `lsof -iTCP:p1,p2,…` returned the live child holder while netstat showed the dead binder (~110 ms). | Architecture D11, §7.5, §8.3 |
| H2 | **Resolved.** Observed paths are classified as `Live`, `Deleted` or `Inaccessible`. A deleted path is never canonicalised through its ancestors and never owned; it only feeds orphan association. | Architecture §5, §8.2 |
| H3 | **Resolved.** A worktree owns its primary project plus `extra_projects` patterns. A path-corroborated container of a secondary project produces no finding. Errors remain for primary-project collisions, for one project running under several worktrees, and for another worktree's primary project. | PRD §4; architecture §8.4 |
| H4 | **Resolved.** The cwd is resolved for every listener PID. `ORPHAN_PROCESS` is added. Association covers stale pins, prunable or missing worktrees, live roots (the nested layout) and `worktree_roots` globs. | PRD F11; architecture §8.2, §8.4 |
| M1 | **Resolved.** Multiple `@`, any `#` and an encoded host are unverified. Schema-level isolation is documented as limitation L6. | Architecture §7.4, L6 |
| M2 | **Resolved.** The Docker collector runs best effort whenever a local endpoint resolves, and is required only when Compose checks are enabled. | Architecture D10, §7.6 |
| M3 | **Resolved.** Collectors run on detached threads behind `recv_timeout`, with an abandoned-thread counter. The TUI won't start a new scan while a collector is blocked. A FIFO-based test proves this. | Architecture D12, §7, §11; testing `it_deadline` |
| M4 | **Resolved.** `netstat` and `lsof` use absolute paths. `git` and `docker` are resolved from `PATH`, skipping relative entries and entries inside the repository or the config directory, and the resolved path is recorded. | Architecture D13, §7.1 |
| M5 | **Resolved by P2 and P3.** | PRD §6 |
| M6 | **Resolved.** Excluded worktrees stay in the report and the root index. Env sharing is detected by file identity. The multi-file precedence is documented as Forvi's own model. | PRD §4; architecture §7.3 |
| L1 | **Resolved.** Only the PID is parsed from netstat; names come from `proc_name`. Fixtures cover empty and spaced names. Fixtures from macOS 14 and 15 come from the CI contract test (R1). | Architecture §7.5 |
| L2 | **Resolved.** The schema is generated with dev-only `schemars` and golden-checked; `jsonschema` is dropped. | Architecture D14 |
| L3 | **Declined** (P5). | — |
| L4 | **Resolved.** The grep lint and latency harness are removed. Boundaries are enforced by visibility, and the "UI thread never blocks" rule is structural. | Architecture §4, §11 |
| L5 | **Resolved.** A busy-host benchmark (≥ 2,000 sockets) is added, and subprocess counts include lsof. | Testing §8 |
| L6 | **Resolved.** netstat runs before the container list. | Architecture §7 |
| L7 | **Resolved.** `XDG_CONFIG_HOME` is allowlisted. | Architecture §7.1 |
| L8 | **Partly deferred** (P6). Distribution is `cargo install` plus checksummed arm64 binaries. A Homebrew tap and notarisation come after v1. | Roadmap 5.5, 5.6 |
| L9 | **Kept as proposed.** Interpolation stays unverified with a precise reason. Opt-in expansion is deferred until there is user feedback. | Architecture §7.3 |

No implementation-blocking issues remain.
