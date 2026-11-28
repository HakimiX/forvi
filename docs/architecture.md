# Forvi — Architecture

**Status:** Final for v1 · **Scope:** [`prd.md`](prd.md) v1.1 · **Evidence:** [`technical-research.md`](technical-research.md) (E1–E10) and [`architecture-review.md`](architecture-review.md) (X1–X10; its §10 records how each finding was resolved)

This document describes the system as built. Testing strategy is in [`testing.md`](testing.md); sequencing and progress are in [`roadmap.md`](roadmap.md).

## 1. Shape of the system

```text
             ┌─────────────── bounded collection (deadline) ───────────────┐
 git ──────▶ git ─▶ config ─▶ netstat ─┬─▶ processes (+ lsof confirm) ─┐   │
 fs ───────────────────────────────────┼─▶ env files ──────────────────┼─▶ Snapshot ─▶ rules (pure) ─▶ Report ─▶ output::{text,json}
 docker socket ────────────────────────┴─▶ containers ─────────────────┘   (immutable)                          └─▶ tui
             └──────────────────────────────────────────────────────────────┘
```

- **Collectors** do all I/O. They return normalised, redacted observations and a `CollectorStatus`.
- **Rules** are pure functions `&Snapshot -> Vec<Finding>`. They do no I/O, read no clock, and are deterministic.
- **Report** combines the snapshot with findings, coverage and status. It is immutable and shared as `Arc<Report>`.
- **Output and TUI** only format a `Report`.

The crate is a single package: `src/lib.rs` (public `scan()` API) plus a thin `src/main.rs`.

## 2. Technical decisions

| # | Decision | Evidence |
| --- | --- | --- |
| D1 | Listener **inventory** from `/usr/sbin/netstat -anvW -p tcp` | E3/E4/X1: complete, sees root and other-user listeners, ~7 ms. `lsof` misses listeners it cannot access. |
| D2 | Process cwd, name and start time via `libc::proc_pidinfo` and `proc_name` | E4/X10: µs per call; exact `EPERM`/`ESRCH` |
| D3 | `#![deny(unsafe_code)]` crate-wide, except `src/sys/macos.rs` (three libc calls: `proc_pidinfo`, `proc_name` and `getsockopt(LOCAL_PEERPID)`; size-checked, each with a `// SAFETY:` comment) | No safe wrapper exists without bindgen (E8/X10) |
| D4 | Custom libpq-subset URL parser; **ambiguity is unverified** | E8/E9/X9: `url` adds 28 crates; drivers disagree |
| D5 | One unfiltered `GET /containers/json?all=1`; **never inspect** | E6/X8: the list is sufficient; inspect returns `Config.Env` |
| D6 | Endpoint from `docker context inspect`; HTTP/1.0 over `UnixStream` with `Connection: close`; the body is decoded per its framing (to EOF, `Content-Length` or chunked) | E6/X7/X8: canonical precedence. OrbStack answers with HTTP/1.1, keeps the connection open without `Connection: close`, and sends chunked bodies above ~16 KiB (§7.6.1) |
| D7 | Custom literal dotenv parser | E8: `dotenvy` expands from the process env |
| D8 | Std subprocess runner: reader threads, `recv_timeout`, kill and reap | E7 |
| D9 | Libpq target-overriding query params (`host`, `hostaddr`, `port`, `dbname`, `service`) → unverified | E9/X9 |
| D10 | Inventory **all** containers, best effort whenever a local endpoint resolves | E6/X8, review M2 |
| D11 | netstat's PID is the socket's **binder**. Ownership accusations require **holder confirmation**: one batched `lsof -a -iTCP:p1,p2,… -sTCP:LISTEN` call per scan for suspect ports only. PID reuse is rejected by process start time. | X4/X5/X6 and the research addendum: lsof returned the live child holder while netstat showed the dead binder |
| D12 | Collectors run on **detached** threads behind `recv_timeout(deadline)` | Review M3: `thread::scope` cannot abandon a blocked `stat` or `connect` |
| D13 | Executables resolved from absolute paths (`/usr/sbin/netstat`, `/usr/sbin/lsof`), or from `PATH` with relative and repository-internal entries skipped | Review M4 |
| D14 | JSON Schema **generated** from the types (`schemars`, dev-only) and golden-checked | Review L2: the schema cannot drift from the types |
| D15 | A Docker engine's **port forwarder** is the process the kernel reports as the peer (`LOCAL_PEERPID`) of its endpoint socket. It never establishes ownership: its listeners belong to the container that publishes them, or are unknown | §7.6.1: on Docker Desktop, OrbStack and Colima (ssh and grpc forwarders) the process serving the socket is the one holding published ports, and OrbStack's and Colima's forwarders inherit the working directory of whoever started the engine |

## 3. Platform and toolchain

- **Target:** `aarch64-apple-darwin`; supported OS macOS 15 and later; verified on 15.8 (CI), 26.4 and 27.2. GitHub no longer offers macOS 14 runners, so it is not tested.
  - Intel is not an official v1 target.
  - On non-macOS hosts the crate compiles, pure modules are tested, and OS collectors report `unavailable` ("unsupported OS").
- **Rust:** edition 2024, `rust-version = "1.88"`, a pinned stable toolchain in `rust-toolchain.toml`, and `Cargo.lock` committed.
- **External tools:**
  - `git` ≥ 2.36 and `docker` (optional), resolved per D13;
  - `/usr/sbin/netstat` and `/usr/sbin/lsof`, by absolute path.
- **Docker engines** (§7.6.1), verified on macOS 26.4 with the integration suite and the E2E demonstration: Docker Desktop 4.75 (Engine 29.5.2), OrbStack 2.2.5 (Engine 29.8.2), and Colima 0.10.3 with Lima 2.3.0 (Engine 29.5.2) using either port forwarder. Docker Desktop 4.99 is also checked on macOS 27.2.

## 4. Module layout

```text
src/
  main.rs            exit-code mapping
  lib.rs             module declarations; `scan::scan` is the public entry point
  cli.rs             clap definitions; dispatch to doctor / tui / init
  config.rs          TOML schema, validation, globs and patterns, `init` template
  model.rs           domain types (§5)
  paths.rs           lexical normalisation, declared-path canonicalisation, display IDs
  snapshot.rs        the immutable collection result
  scan.rs            orchestration, deadline, holder confirmation, Snapshot assembly
  probe.rs           trait Probe + SystemProbe (all scan-time OS access goes through it)
  exec.rs            executable resolution, bounded subprocess runner
  bounded.rs         detached-thread work with a deadline and abandoned-work counter
  report.rs          coverage, status, exit codes, worktree rows
  sys/{mod,macos}.rs the only `unsafe`: process_cwd, process_name, process_start
  collectors/        git, env, postgres, netstat, lsof, docker parsers (total, redacting)
  rules/
    mod.rs           evaluate(); ordering
    resolve.rs       per-worktree claims from env + pins
    attribution.rs   root index, path classes, listener/container owners, confirmation set
    ports.rs  database.rs  compose.rs  worktrees.rs   (orphans live in ports/compose)
  output/{text,json,sanitize}.rs
  tui/{mod,app,worker,view,labels}.rs
schema/report-v1.schema.json   generated by a unit test, golden-checked
schema/examples/*.json         golden JSON reports
examples/forvi.toml
benches/rules.rs, scripts/bench.sh
```

**Boundaries are enforced by visibility.** Collector internals are `pub(crate)` or private. `rules`, `report`, `output` and `tui::view` depend only on `model` and `report`.

## 5. Data model

The model uses concrete structs and enums. Collections that reach output are `Vec`s sorted at construction.

```rust
struct WorktreeId(String);      // canonical path relative to the primary worktree's parent, e.g. "app.auth", "app/.claude/worktrees/x"
struct CanonPath(PathBuf);      // only constructor canonicalises; absolute, symlink-free

struct Worktree {
    id: WorktreeId, path: CanonPath, primary: bool,
    head: Option<String>, branch: Option<String>, detached: bool,
    locked: Option<String>, prunable: Option<String>,
    disk: DiskState,                      // Present | Missing | Inaccessible(ErrKind)
    excluded: Option<String>,             // matching glob
}

enum PathObs {                            // classification of an *observed* path (cwd, working_dir)
    Live(CanonPath),                      // exists; canonicalised
    Deleted(PathBuf),                     // absent; lexically normalised, only /tmp, /var, /etc mapped to /private/…
    Inaccessible(ErrKind),
}

enum Observed<T> { Value(T, Source), Missing(Vec<PathBuf>), Unverified(Unverifiable, Source) }
struct Source { file: PathBuf /* worktree-relative */, line: u32, key: String }   // or Source::Pin
enum Unverifiable { Interpolation, UnterminatedQuote, InvalidPort, UnsupportedScheme, SocketHost,
                    MultiHost, NonLoopbackHost, MissingDatabase, AmbiguousUserinfo, Fragment,
                    EncodedHost, QueryOverride(&'static str), InvalidEncoding, InvalidName,
                    FileTooLarge, NotRegularFile, OutsideWorktree, Unreadable(ErrKind) }   // never carries input text

struct DbTarget { port: u16, name: String }     // host is always local loopback in v1
enum Family { Tcp4, Tcp6, Tcp46 }
struct Listener { family: Family, addr: Option<IpAddr> /* None = wildcard */, port: u16,
                  binder: Option<Proc>, holders: Holders }
enum Holders { NotChecked, Confirmed(Vec<Proc>), CheckFailed(ErrKind) }
struct Proc { pid: u32, name: Option<String>, cwd: CwdObs, status: ProcStatus /* Alive | Exited | Reused | Denied */ }
enum CwdObs { Path(PathObs), Denied, Unknown }

struct Container { id: String, name: String, running: bool, compose: Option<Compose>, published: Vec<Published> }
struct Compose { project: String, service: Option<String>, working_dir: Option<PathObs> }
struct EnvFileObs { worktree: WorktreeId, file: PathBuf, identity: Option<(u64, u64)> /* dev, ino */, outside: bool }
```

**Resource IDs.** `ResourceId` renders as a stable string such as `port:3001`, `listener:127.0.0.1:3001`, `db:local:5433/app_auth`, `compose:app-auth`, `container:app-auth-db-1`, `worktree:app.auth` or `env:app.auth/.env`. PIDs and container hashes are attributes, never identity.

**Findings.** `Finding { code, severity, confidence, worktree_ids, resource, expected, observed, evidence: Vec<Evidence>, suggestion }`. `Evidence` is a tagged enum: `Config`, `EnvFile`, `Listener`, `Holder`, `Compose`, `Git`, `FileIdentity`.

**Secrets.** Secrets have no representation in the model. A raw env value exists only as a borrowed `&str` inside `env::parse` and `postgres::parse`. No type holding raw values implements `Debug`, `Display` or `Serialize`.

## 6. Configuration (PRD §4)

```rust
struct Config {
    version: u32 /* == 1 */, env_files: Vec<RelPath> /* default [".env"] */,
    exclude: Vec<Glob>, worktree_roots: Vec<Glob>,
    ports: Vec<PortSpec { name, env: Option<EnvKey>, bind: Option<IpAddr> }>,
    database: Option<DbSpec { env: EnvKey }>,
    compose: Option<ComposeSpec { extra_projects: Vec<Pattern> }>,
    shared_ports: Vec<u16>, shared_databases: Vec<DbTarget>, shared_compose_projects: Vec<String>,
    pins: Vec<Pin { path, ports: Map<name, u16>, database: Option<DbTarget>, compose_project: Option<String> }>,
}
```

**Validation:** all errors are reported together, each with `file:line:col` from `toml` spans.
- `deny_unknown_fields`, and `version == 1`.
- Port names are unique, and every pin port name must exist in `[[ports]]`.
- Ports are in the range 1–65535.
- Env keys match `[A-Za-z_][A-Za-z0-9_]*`.
- Compose names match `^[a-z0-9][a-z0-9_-]*$`.
- `env_files` entries are relative and contain no `..` component.
- Globs are valid. Duplicate canonical pin paths are rejected.
- Expected DB hosts must be loopback; anything else is a validation error. Pins are the user's own declarations, so there is no reason to accept an unverifiable one.

**Globs.** A small built-in matcher supports `*` (one path component), `**` and `?` against paths relative to the config directory. It is about 60 LOC; the `glob` and `globset` crates are rejected as heavier than the need.

**Patterns.** In `extra_projects`, `{project}` expands to the worktree's primary project. A pattern containing `{project}` is skipped for worktrees without a primary project.

**`init`.** Writes a static, commented template via `create_new`. Run anywhere other than the primary worktree, it prints the primary worktree's path and exits 2.

## 7. Collection (one scan)

```text
git (≈6 ms) → config → netstat (≈7 ms) ─┬─ processes: proc_pidinfo for every listener PID (µs each)
                                        ├─ env: every non-excluded live worktree's env_files
                                        └─ docker: context → /_ping (+ peer PID) → containers/json
                                                   → other contexts' socket peers               (≈90 ms)
                                → confirm: one batched lsof for suspect ports (≈80–110 ms, only when needed)
                                → Snapshot → rules → Report
```

- **netstat runs before the container list**, so running containers form a superset at join time (review L6).
- **Concurrency:** at most three collector threads run at once. Each runs through `bounded::run(deadline, f)` on a detached thread that delivers its result over a channel. A late collector becomes `unavailable(Timeout)` and its thread is abandoned. A process-wide `ABANDONED` counter records it, and the TUI will not start a new scan while it is non-zero (§11).
- **Deadline:** a single deadline (`ScanOptions::deadline`, default 5 s) bounds every subprocess and socket call.

### 7.1 Subprocesses (`exec.rs`)

- **Executable resolution (D13).**
  - `netstat`, `nettop` and `lsof` use fixed absolute paths.
  - `git` and `docker` are resolved from `PATH`, skipping relative entries, entries that are not directories, and entries inside the starting directory's enclosing worktree or the config directory.
  - For `docker`, entries inside *any* discovered worktree are also skipped.
  - The resolved absolute path must be a regular executable file, and it is recorded in coverage evidence.
- **Child environment:** `env_clear()`, then an allowlist of `PATH`, `HOME`, `LC_ALL=C` and `XDG_CONFIG_HOME`, plus `DOCKER_HOST`, `DOCKER_CONTEXT` and `DOCKER_CONFIG` for docker. stdin is null, and arguments are an array (no shell).
- **Output caps:** stdout 4 MiB, stderr 64 KiB. Hitting a cap is `OutputTooLarge`.
- **Timeout:** kill and reap the direct child, then detach the reader threads (E7).
- **Errors:** `NotFound`, `PermissionDenied`, `Timeout`, `OutputTooLarge`, or `Failed { status, stderr_head }`. `stderr_head` is sanitised, at most 200 characters, and captured only for git and docker.

### 7.2 Git (F01)

1. Run `git -C <dir> -c core.fsmonitor=false worktree list --porcelain -z` and parse it strictly. Unknown attributes are ignored; malformed records are an error.
2. The first record is the primary worktree (or `bare`). `stat` each path to set `DiskState`; a locked worktree whose directory is gone is `Missing` and never treated as deleted (E1).
3. Fatal errors carry guidance: not a repository, Git not found, Git older than 2.36, dubious ownership.

### 7.3 Env (F02, F04)

The env collector covers every live, non-excluded worktree. For each file in `env_files`:
1. `symlink_metadata`. If the file is absent, record it as absent.
2. Canonicalise the path. If the target lies outside the worktree, record `EnvFileObs { outside: true, identity }`, taking the identity from `metadata()` (which does not read the file). Values from it are `Unverified(OutsideWorktree)`.
3. Otherwise open the file. It must be a regular file of at most 256 KiB. `fstat` gives the `(dev, ino)` identity. Read it once and parse.

**Accepted syntax:**
- `[export ]KEY=VALUE`, with blank lines and `#` comments.
- Unquoted values are trimmed and end at ` #`. Single-quoted values are literal. Double-quoted values allow `\" \\ \n \t`.
- CRLF line endings and a BOM are accepted.

**Unverified (never guessed):** `$` or a backtick in an unquoted or double-quoted value, unterminated quotes, multiline values.

**Last occurrence wins** within a file, and later files override earlier ones. Only declared keys plus `COMPOSE_PROJECT_NAME` are kept, converted immediately to `u16`, `DbTarget` or a validated project name.

### 7.4 PostgreSQL target normalisation

The input is a borrowed `&str`; the output is `Result<DbTarget, Unverifiable>`.

1. **Scheme:** `postgres` or `postgresql`, case-insensitive.
2. **Fragment:** any `#` → `Fragment` (review M1).
3. **Authority:** ends at the first `/` or `?`. More than one `@` → `AmbiguousUserinfo`. Userinfo is skipped unread.
4. **Host:**
   - `[v6]`, an IPv4 address or a name; `%` → `EncodedHost`; `,` → `MultiHost`; empty → `SocketHost`.
   - Loopback means `localhost` (ASCII case-insensitive), `127.0.0.0/8`, `::1` or `::ffff:127.0.0.0/104`. Anything else → `NonLoopbackHost`. DNS is never resolved.
5. **Port:** digits in the range 1–65535; default 5432.
6. **Database:** the path `/dbname`, percent-decoded to valid UTF-8 without NUL. Case is preserved. Empty → `MissingDatabase`.
7. **Query:** a target-overriding parameter (D9) → `QueryOverride`. Other parameters are ignored.

### 7.5 Listeners and processes (F03, F06, F11)

1. **netstat.**
   - Locate the header row. Take the first six whitespace columns of each row and keep `LISTEN` rows.
   - Local address: split at the last `.`; `*` is the wildcard.
   - PID: the token at the header-derived offset of `process:pid` (macOS 26 and later, `name:1234`, use the suffix after the last `:`) or `pid` (macOS 15, bare digits), counted from the right. Names come only from `proc_name` (review L1).
   - If the header lacks the PID column, keep the inventory with `binder: None` and set coverage to `partial(AttributionUnavailable)`.
   - **nettop fallback.** When netstat prints no table, no PID column, or rows it cannot parse, read the inventory from `nettop -L1 -m tcp -n -J state` instead, and record the fallback in the coverage note. Two observed cases trigger it:
     - macOS 27 returns an empty `net.inet.tcp.pcblist_n` to process trees that include a non-platform binary, so netstat spawned by Forvi prints nothing. nettop reads kernel network statistics and still lists every listener with its PID.
     - netstat truncates long IPv6 link-local addresses even with `-W`.
     nettop rows are `tcp4 <addr>:<port><->…,<State>,` or `tcp6 <addr>.<port><->…,<State>,` under `name.pid,,` process lines. Fields are unquoted, so a process line is recognised only by its `.pid,,` suffix, and any unrecognised line resets the PID so a listener is never attributed to the previous process. Dual-stack sockets appear as `tcp6`. nettop prints its header even when it sees nothing, so a fallback with no flows, or with fewer listeners than netstat saw, is not used: the scan stays `partial` or `unavailable`.
   - Record `netstat_started` (wall clock) just before spawning.
2. **Binder processes** (every distinct PID, review H4):
   - `process_start(pid)`. `ESRCH` → `Exited`. A start time later than `netstat_started` → `Reused`, and the binder's cwd is never read. `EPERM` → `Denied`.
   - Otherwise read `process_cwd(pid)` and classify the path into a `PathObs`.
3. **Confirmation.**
   - After env and Docker complete, `attribution::confirmation_ports(&partial_snapshot)` (a pure function) returns the claimed, non-shared ports whose listeners either have an unusable binder (`Exited`, `Reused` or `Denied`), or a binder whose cwd does not resolve to the claiming worktree. Ports published by a running container, and listeners bound by an engine forwarder (D15), are excluded.
   - Up to 32 such ports go into **one** `lsof -nP -a -iTCP:<list> -sTCP:LISTEN -FpcPn` call.
   - Exit 1 with empty stderr means "no same-user holders": `Confirmed([])`, the usual outcome for other users' sockets.
   - Every holder PID goes through step 2.
   - On failure: `CheckFailed`. Accusations then downgrade to warnings, and the scan stays complete.

### 7.6 Docker (F05)

The collector runs whenever a local endpoint resolves. It is **required** only when Compose checks are enabled, that is, when a `[compose]` section or a pin `compose_project` exists (D10).

1. **Endpoint.** Run `docker context inspect --format '{{json .Endpoints.docker.Host}}'`. Only `unix://<absolute>` is accepted; any other scheme gives `unavailable(RemoteContext)`. A context that does not exist is `unavailable` with its own note: Colima deletes its context when it stops.
2. **Connect,** under `bounded` with the deadline:
   - `ENOENT` or `ECONNREFUSED` → **engine stopped**: zero containers, coverage `complete` with reason `EngineStopped` (PRD rule 7). Stopped-container orphans cannot be seen, and the coverage note says so.
   - `EACCES` → `unavailable(PermissionDenied)`. A timeout → `unavailable(Timeout)`.
   - A connection that is accepted but answered with nothing → `unavailable`. Colima's forwarder keeps the socket while the engine inside the VM is down, so only an absent or refusing socket counts as stopped.
   - The kernel-reported peer PID of this connection is the engine's forwarder (D15).
3. **Version.** `GET /_ping` returns `Api-Version`. Use `min(server, 1.54)`; a server older than 1.41 is `unavailable(EngineTooOld)`.
4. **Inventory.** `GET /v{ver}/containers/json?all=1` with a 16 KiB header cap and an 8 MiB body cap. Only status 200 is accepted. The body is decoded per its framing, and a body that ends early (EOF before `Content-Length` or before the final chunk) is a parse error, never a shorter list.
   - A serde visitor keeps only `Id`, `Names`, `State` and `Ports` (running containers only), plus the labels `com.docker.compose.project`, `.service`, `.project.working_dir` and `.oneoff`.
   - `Command`, `Mounts` and every other label are dropped during deserialisation.
   - `working_dir` is classified into a `PathObs`. Compose writes the host path on every engine, including those that run Docker in a VM.
5. **Other local engines.** Run `docker context ls --format '{{json .}}'` and, for each other context with a local socket (at most 16), connect without sending anything and read the peer PID. Each running engine found this way is a forwarder too (D15) and adds a coverage note naming its context; its containers are not inspected. A named context is preferred over `default`, which is usually a `/var/run/docker.sock` symlink that OrbStack (and optionally Colima or Docker Desktop) installs to its own socket. This step is best effort and never changes the coverage state.

#### 7.6.1 Engine differences (observed)

Measured on macOS 26.4 with one Compose service publishing `127.0.0.1:P1` and `P2` (`0.0.0.0` and `::`). The captures are the fixtures in `tests/fixtures/engines/`.

| | Docker Desktop 4.75 | OrbStack 2.2.5 | Colima 0.10.3, `ssh` forwarder (default) | Colima, `grpc` forwarder |
| --- | --- | --- | --- | --- |
| Context and socket | `desktop-linux`, `~/.docker/run/docker.sock` | `orbstack`, `~/.orbstack/run/docker.sock`; also `/var/run/docker.sock` (root-owned symlink) | `colima` (`colima-<profile>`), `<colima home>/<profile>/docker.sock` (observed under `~/Library/preferences/colima`; `~/.colima` is also common). Forvi reads the path from the context, never assumes it | same |
| Process serving the socket and holding published ports | `com.docker.backend` | `OrbStack Helper` (`vmgr`) | `ssh` ControlMaster (`ssh: …/ssh.sock [mux]`) | `limactl hostagent` |
| Forwarder's working directory | `~/Library/Containers/com.docker.docker/Data` | where OrbStack was started | where `colima start` ran | where `colima start` ran |
| Rows for `127.0.0.1:P1` | `tcp4 127.0.0.1` | `tcp4 127.0.0.1` | `tcp4 127.0.0.1` | `tcp4 127.0.0.1` |
| Rows for wildcard `P2` | `tcp46 *` | `tcp4 *` and `tcp46 *` | `tcp4 *` | `tcp46 *` |
| HTTP reply to Forvi's HTTP/1.0 request | HTTP/1.0, closed at EOF | HTTP/1.1; open until `Connection: close`; chunked above ~16 KiB | HTTP/1.0, closed at EOF | HTTP/1.0, closed at EOF |
| Stopped | not tested (the host's working engine stayed up) | socket removed | socket and context removed | same |
| Host-networked container ports | not forwarded (opt-in setting) | forwarded by the helper | forwarded by the ssh mux | forwarded by the hostagent |
| Switches the current context on start | not observed | sets `orbstack` current on start (`docker.set_context`) | sets `colima` current on start | same |

Consequences:
- Every engine's published-port listeners join their container by `(port, address)` (§8.3), whatever their family pair.
- Because OrbStack's and Colima's forwarders take the working directory of whoever started the engine, a developer who runs `orb start` or `colima start` inside a worktree would otherwise make that worktree appear to own every forwarded port, or leave an `ORPHAN_PROCESS` once it is removed. D15 prevents both.

## 8. Resolution, attribution and rules (pure)

### 8.1 Per-worktree resolution (`rules/resolve.rs`)

This step applies to every live, non-excluded worktree W, using env values `Observed` from §7.3 and W's pin.

| Value | Claim (used for duplicate and runtime checks) | Mismatch |
| --- | --- | --- |
| Port `s` | The pin value if pinned, else the env value | Pin ≠ env value → `PORT_CONFIG_MISMATCH` |
| Database | The pin if pinned, else the env target | Pin ≠ env target, and the target belongs to no other worktree → `DB_TARGET_MISMATCH` |
| Compose primary | Pin `compose_project`, else env `COMPOSE_PROJECT_NAME` | Pin ≠ env → `COMPOSE_PROJECT_MISMATCH` |

A declared key that is not `Value` yields `CONFIG_VALUE_UNVERIFIED`, one per (worktree, key). When none of W's env files exists, W gets a single finding instead. This applies even when a pin exists, because the pin cannot be checked against the app's configuration.

### 8.2 Path classification and root index (`rules/attribution.rs`)

- **Root index:** every Git worktree path (live, missing, locked or excluded), stale pin paths, and `worktree_roots` globs.
- **Live paths:** `owner_of(Live(p))` walks p's ancestors and returns the deepest live worktree. Its cost is O(path depth).
- **Deleted paths (review H2):** a deleted path is never given to a live ancestor. `association(Deleted(p))` returns, strongest first:
  - a stale pin or prunable worktree containing p;
  - a missing worktree containing p;
  - the deepest live worktree lexically containing p;
  - a `worktree_roots` glob matching p or one of its ancestors;
  - otherwise none, and the path is ignored (PRD rule 4).

### 8.3 Ownership

| Observation | Owner | Strength |
| --- | --- | --- |
| Listener `(port, addr)` matches a running container's published binding (wildcard ↔ wildcard of any family; specific ↔ equal address) | The container's owner; the listener and container form one resource | The container's strength |
| Unjoined listener whose binder or any confirmed holder is an engine forwarder (D15) | unknown: the reason says whether the inspected engine or another local engine forwards it | — |
| Container `working_dir` `Live` under W | W | **strong** (path-corroborated) |
| Container without `working_dir`; project in exactly one worktree's project set | That worktree | weak |
| Listener with `Holders::Confirmed(h)`, h non-empty, every holder's cwd `Live` under the same W | W | **strong** |
| Listener with confirmed holders spanning different worktrees | ambiguous | — |
| Listener not checked; binder `Alive` with cwd `Live` under W | W | weak (enough to clear W, never to accuse) |
| Any holder or binder cwd `Deleted` with an association | orphan (§8.4) | — |
| Otherwise (cwd outside every worktree, `Denied`, `Exited`, `Reused`, confirmed with no holders) | unknown | — |

A worktree is **active** when it owns at least one listener or running container, at any strength. Names are never used for ownership.

### 8.4 Rules

| Code | Sev | Trigger (one finding per resource unless noted) |
| --- | --- | --- |
| `PORT_DUPLICATE` | E | ≥2 claims (any worktrees and sources) on one non-shared port |
| `PORT_CONFIG_MISMATCH` | E | §8.1 |
| `PORT_WRONG_OWNER` | E | A listener on W's claimed port has a **strong** owner V ≠ W |
| `PORT_OWNER_SUSPECTED` | W | Same, but V is weak, ambiguous, or confirmation failed |
| `PORT_OWNER_UNKNOWN` | W | A listener on W's claimed port has an unknown owner |
| `PORT_IDLE` | I | Probe complete; no listener on W's claimed port, or none compatible with `bind` |
| `DB_DUPLICATE` | E | ≥2 worktrees **pin** the same non-shared target |
| `DB_CROSS_WORKTREE` | E | A worktree's env target equals another worktree's claim, not shared. One finding per target, listing every worktree involved. |
| `DB_TARGET_MISMATCH` | E | §8.1 |
| `COMPOSE_DUPLICATE` | E | ≥2 worktrees resolve the same primary project, **or** one project's containers have `working_dir` under ≥2 live worktrees (one finding per project) |
| `COMPOSE_PROJECT_MISMATCH` | E | §8.1, **or** a container `Live` under V carries project q, where q is another worktree W's primary project |
| `COMPOSE_OWNER_SUSPECTED` | W | A container of a claimed project has `working_dir` `Live` outside every worktree, or its project matches several worktrees' sets |
| `COMPOSE_OWNER_UNKNOWN` | W | A container of a claimed project has an `Inaccessible` `working_dir` |
| `ORPHAN_CONTAINER` | W | A container's `working_dir` is `Deleted` with an association |
| `ORPHAN_SUSPECTED` | W | A container has no `working_dir`, and its project equals a stale pin's `compose_project` |
| `ORPHAN_PROCESS` | W | A listener whose holder (or alive, non-reused binder) cwd is `Deleted` with an association. `worktree_ids` lists the claimants of that port, if any. |
| `ENV_FILE_SHARED` | W | ≥2 worktrees' env files share one `(dev, ino)`, or an env file resolves outside its worktree. One finding per identity or file. |
| `WORKTREE_STALE` | W | A pin path is not a registered worktree, or a worktree is `prunable` and not locked |
| `WORKTREE_LOCKED` | I | A worktree is locked |
| `CONFIG_VALUE_UNVERIFIED` | W | §8.1 |
| `COLLECTOR_UNAVAILABLE` | W | A **required** collector is `unavailable` or `partial` |
| `SHARED_RESOURCE` | I | A shared declaration claimed by ≥1 worktree |

**Bind semantics.** `bind` decides only whether W's own listener counts as present for `PORT_IDLE`. Listeners owned by other worktrees conflict regardless of bind (E5).

**Root-cause suppression** applies within one resource key:
- `PORT_DUPLICATE` suppresses ownership and idle findings for that port.
- `ORPHAN_PROCESS` replaces `PORT_OWNER_*` for its listener.
- `COMPOSE_DUPLICATE` suppresses `COMPOSE_PROJECT_MISMATCH` and owner findings for that project.
- `DB_CROSS_WORKTREE` supersedes `DB_TARGET_MISMATCH` for the same worktree.
- Shared resources skip ownership checks.
- Excluded worktrees make no claims, but their resources still have owners, so they can cause `PORT_WRONG_OWNER` against others.

**Secondary stacks.** A container `Live` under W whose project is outside every worktree's primary set is owned by W (strong) and produces no finding (review H3).

**Ordering.** Findings sort by `(severity desc, code, first worktree id, resource id)`. Resources sort by ID, and worktrees with the primary first and the rest by ID.

## 9. Report, coverage and exit codes

- **Collectors:** `git`, `config`, `env`, `ports` and `docker`.
  - Required: `git` and `config` always; `env` whenever any key is declared; `ports` when `[[ports]]` exists; `docker` when Compose checks are enabled.
  - A failing optional collector appears in coverage only.
- **`status`:**
  - `error` on a fatal error;
  - otherwise `incomplete` if a required collector is not `complete`, or `CONFIG_VALUE_UNVERIFIED` applies to an **active** worktree;
  - otherwise `fail` if there are errors, or warnings under `--strict`;
  - otherwise `pass`.

  Unverified values in idle worktrees remain warnings. The text header always shows the unverified count, so unverified isolation is never presented as verified.
- **Exit codes:** `pass` 0, `fail` 1, `error` 2, `incomplete` 3. Clap usage errors exit 2.
- **JSON:** `schema_version: 1`, `status`, `generated_at` (volatile), `coverage`, `worktrees`, `resources`, `findings`.
  - Enums are `snake_case`; evidence is tagged `{"type": …}`.
  - On a fatal error with `--json`, stdout carries `{"schema_version":1,"status":"error","error":{"kind","message"}}`.
  - stdout carries JSON only.
- **Text:** follows the PRD §3 layout. Severity labels are always printed. Colour is used only on a TTY when `NO_COLOR` is unset. Untrusted strings pass through `sanitize`.

## 10. Security

- **Read-only.** The only write is `init`, via `create_new`. No root, no SQL, no network except local Docker Unix sockets, no telemetry. The selected endpoint receives only constant `GET` request lines; other contexts' sockets are connected to without sending a byte, only to learn which process serves them. Contexts come from the user's Docker configuration, the same trust boundary as `DOCKER_HOST`; a forwarder identity only ever withholds ownership, and launchd (PID 1, which answers for socket-activated sockets) is never taken for one.
- **No repository code execution.** No shell, `core.fsmonitor=false`, and executable resolution per D13.
- **Untrusted inputs:**
  - Every reader is size-capped.
  - Parsers are total: they never panic on any byte input (property-tested).
  - Env files are contained (§7.3). A symlink race between check and open is a residual risk: the file is opened read-only and its values are never echoed.
- **Secrets:**
  - URLs are reduced to a `DbTarget` inside the parser, and errors are enums.
  - Container `Command`, `Mounts`, env and non-Compose labels are dropped during deserialisation.
  - Process environments are never read.
- **Terminal output:** `sanitize()` escapes C0 and C1 controls, DEL and bidi overrides, and truncates to the display budget.
- **Supply chain:** `cargo deny` checks licences, advisories, bans and sources; one justification per dependency (§13).

## 11. TUI

- **Threads.** The main thread owns the terminal and the input loop. `ratatui::init` installs a restoring panic hook, `ratatui::restore` runs on every exit path, and `crossterm::event::poll` runs with a 100 ms timeout.
- **Worker.** One worker thread runs scans and returns `Arc<Report>`. At most one scan is in flight, and requests made during a scan coalesce. Auto-refresh fires 5 s after completion. No scan starts while `ABANDONED > 0`; the header shows "collector blocked" instead.
- **State.** `AppState::update(Event) -> Effect` is pure and performs no I/O; a unit test enforces this through its signature. `view::render` is golden-tested.
- **Selection** survives refreshes by stable key, and the previous snapshot stays visible, marked stale, during a refresh.
- **Panes.** Worktrees, Findings and Details; exactly one is focused. Details describes the selection of the last focused list: a worktree's declared ports with their state, attributed listeners and containers, database and Compose verdicts and issues, or a finding's meaning, evidence and suggested action.
- **Input.** Keys map to `Input` values; the mouse is enabled with click and wheel reporting only (modes 1000 and 1006) and disabled on every exit path, including the panic hook. The event loop measures the layout before each frame (`view::layout`, `App::sync_viewport`) so clicks map through the same scroll offsets that were drawn.
- **Empty states** distinguish loading, missing or invalid configuration, nothing configured to verify, filtered out and healthy, so zero findings never reads as verified when no check ran. `NO_COLOR` drops colours and keeps modifiers.

## 12. Performance strategy

- **Budget on the research host:** about 20 ms per scan without Docker and about 100 ms with it. An lsof confirmation adds about 100 ms only when ownership is in doubt. The targets are 0.5 s and 1.5 s.
- **Allocation:** parsers borrow from one buffer. Every listener PID is resolved once (µs each). Labels are filtered during deserialisation.
- **Algorithms:** rules use hash maps keyed by normalised identity, never pairwise comparison. The ancestor walk is O(depth).
- **Measurement first:** the release profile uses `strip = true`. LTO is adopted only with measured benefit.

## 13. Dependencies

| Crate | Use | Justification |
| --- | --- | --- |
| `clap` 4 (derive) | CLI | Canonical; usage errors exit 2; negligible startup cost (E8) |
| `serde`, `serde_json` | Model, Docker JSON | Canonical |
| `toml` 1 | Config | Spans for error locations |
| `ratatui` 0.30 (no default features, `crossterm`, `unstable-rendered-line-info` for exact wrapped-line counts) | TUI | De facto standard; restore hook; `TestBackend` |
| `crossterm` 0.29 | Events, TTY styling | Required by ratatui |
| `thiserror` 2 | Error enums | Zero runtime cost |
| `libc` 0.2 | FFI (D2) | Already transitive |

**Dev-only:** `tempfile`, `proptest`, `schemars` (D14). Nothing else is added without a row here.

## 14. Known limitations

| ID | Limitation |
| --- | --- |
| L1 | Holder confirmation sees only the invoking user's processes. Other users' sockets stay unknown, never guessed. |
| L2 | Env verification checks the declared files, not what a running process loaded (shell, direnv, mise, process managers). |
| L3 | All loopback hosts normalise to one identity, although `localhost` (`::1`) and `127.0.0.1` can reach different servers (E5). |
| L4 | Stopped containers' intended port bindings are not inspected (D5). While the engine is stopped, stopped-container orphans are invisible. |
| L5 | Listener collection is verified on macOS 15.8 and 26.4 (netstat) and 27.2 (nettop fallback, §7.5). Other versions rely on header-driven parsing and the CI contract test. nettop reports dual-stack sockets as `tcp6`. |
| L6 | Schema-level DB isolation (`?options=-csearch_path`, Prisma `?schema=`) is not modelled. Declare such databases shared. |
| L7 | Podman Compose labels (`io.podman.compose.*`) and host-networked containers are not recognised. On OrbStack and Colima a host-networked container's port is forwarded to the Mac and reported as unknown (D15). |
| L8 | Leftover detection covers *listening* processes only. |
| L9 | A process in a live worktree whose cwd subdirectory was deleted is reported as `ORPHAN_PROCESS`, because ownership is never inferred from a deleted path. |
| L10 | Only the selected context's engine is inventoried. Another running local engine is named in a coverage note and its forwarded ports are never attributed, but its containers are not checked. |
| L11 | Engine forwarders are recognised only when Forvi reaches their socket: the `docker` CLI must be on a trusted `PATH` entry and the engine must have a local context. Recognition is by PID at scan time. |
