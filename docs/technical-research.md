# Forvi — Technical Research

**Status:** Complete · **Date:** 2026-11-26 · **Inputs:** product requirements (PRD) · **Extended by:** [`architecture-review.md`](architecture-review.md) experiments X1–X10

This document records evidence. Decisions built on it live in [`architecture.md`](architecture.md); each decision there cites the experiment IDs (E1–E10) below.

## 1. Environment

| Item | Value |
| --- | --- |
| Host | Apple M5 Max, 128 GB, macOS 26.4 (25E246) — **not** the PRD's M4/16 GB reference host |
| Toolchain | rustc/cargo 1.99.0 (Homebrew, no rustup) |
| Git | 2.56.1 (Homebrew); Apple CLT ships 2.50.1 |
| lsof | 4.91 (system) |
| Docker | Desktop, Engine 29.5.2, API 1.54 (min 1.40), Compose v5.1.3, context `desktop-linux` |

All prototypes were disposable and lived outside the repository. Absolute timings are from a faster machine than the target. Ratios between approaches carry over; absolute numbers must be re-measured on the reference host (risk R6).

## 2. Prior art

| Tool / approach | What it does | Relevance |
| --- | --- | --- |
| Worktrunk (`wt`) | Creates and manages worktrees. Derives per-branch ports with `{{ branch \| hash_port }}` (10000–19999). Stores derived values with `wt config state vars`. Its DB example uses **plain `docker run --name … -p …`, not Compose**. Recommends direnv (`.envrc`) or mise (`mise.toml`) for per-worktree env. Offers `wt list --format=json`. | Complementary. Two consequences: (a) Docker-published listeners from non-Compose containers must still be recognised (E6). (b) Env values often live outside `.env` (PSC-1). |
| Clash and similar | Predicts *merge* conflicts between parallel worktrees | Different problem (files, not runtime) |
| Agent worktree guides (Augment, Upsun, php[architect], jsmanifest, 2026) | Describe exactly Forvi's failure modes: shared DB, port collisions, stale containers. Each recommends per-worktree `.env.local` or containers. | Confirms the need. No existing verification tool was found. |
| `lsof`, `netstat`, `ss` | General socket inventory | Raw data sources (E3, E4) |

**Conclusion:** no existing tool verifies cross-worktree runtime isolation. The product gap in the PRD is real.

## 3. Experiments

### E1 — Git worktree inventory

Setup: a temporary repository with linked, detached, locked, missing (deleted dir), locked+missing worktrees, a path containing a space, a path containing a newline, and a bare clone with a linked worktree.

Findings:
- `git worktree list --porcelain -z`: attributes are NUL-terminated and records end with an extra NUL. The first record is always the main worktree, or the bare repository (`bare` attribute). Linked worktrees follow, sorted by path.
- Attributes seen: `worktree <path>`, `HEAD <oid>`, `branch refs/heads/<name>`, `detached`, `bare`, `locked[ <reason>]`, `prunable[ <reason>]`. A newline inside a path survives intact with `-z`.
- **A locked worktree whose directory is gone is *not* marked `prunable`.** Forvi must `stat` each path itself to tell present from missing from inaccessible.
- The command works from any linked worktree, so no separate `rev-parse` call is needed to find the primary worktree.
- ~5.7 ms per call (20 runs).
- **An inherited `GIT_DIR` breaks discovery** (`fatal: not a git repository: '/nonexistent'`). Git hooks and agent harnesses commonly export `GIT_DIR`, `GIT_WORK_TREE` and `GIT_INDEX_FILE`, so child processes must run with a scrubbed environment.
- `-z` for `worktree list` requires Git ≥ 2.36. Apple CLT 2.50.1 satisfies this.

### E2 — Path identity

- Git records worktree paths as real paths: a worktree created through `/tmp/...` is listed as `/private/tmp/...`.
- `realpath(3)` (and therefore `std::fs::canonicalize`) returns the **on-disk case** on case-insensitive APFS: `…/GIT/REPO` → `…/git/repo`. Byte comparison after canonicalisation is therefore sound for existing paths.
- Compose's `com.docker.compose.project.working_dir` label records the path *as Compose was invoked*. It can be non-canonical (symlinks, `/tmp`), so it must be canonicalised before matching.
- A missing path cannot be canonicalised. Resolve its deepest existing ancestor and append the remaining components lexically.

### E3 — `lsof` (the PRD's proposed port probe)

| Measurement | Result |
| --- | --- |
| `lsof -nP -iTCP -sTCP:LISTEN -F…` | ~75 ms per call |
| Batched cwd lookup `lsof -a -d cwd -p …` | ~49 ms per call |
| Listeners visible as non-root | **53 of 59** system listeners |
| Exit status | `1` for "no match" **and** for "some PIDs missing" |
| Address family (`-F n`) | `*:47002` for both an IPv4 wildcard and an IPv6 dual-stack wildcard |

The six missing listeners belonged to `launchd` (root, socket-activated `sshd`), Tailscale (root system extension) and `symptomsd` (`_networkd`). **An expected port held by another user's process would be reported as idle.** That is a false success, and F10 forbids it. The ambiguous exit status also prevents telling "no matches" apart from errors without parsing stderr.

### E4 — `netstat -anvW` plus in-process `proc_pidinfo`

Prototype: one call to `/usr/sbin/netstat -anvW -p tcp`, column positions taken from the header, then `proc_pidinfo(PROC_PIDVNODEPATHINFO)` and `proc_name` from the `libc` crate for each listener PID.

| Measurement | Result |
| --- | --- |
| End-to-end, 60 listeners (netstat + parse + cwd + name) | **8.4–12.4 ms** (about 14× faster than E3) |
| Visibility | All listeners system-wide, including root-owned, each with the PID of the process that **bound** the socket. The review's X4/X5 showed this PID survives forks and the binder's exit, so it is not necessarily the current holder. |
| Address family | `tcp4`, `tcp6` (`IPV6_V6ONLY`) and `tcp46` (dual-stack) all distinguished |
| cwd/name for other users' processes | `EPERM` (errno 1); an exited PID gives `ESRCH` (errno 3) |
| Format hazards | Process names are truncated to 16 characters and may contain spaces (`Code Helper (Plu:6037`). Without `-W`, IPv6 addresses are truncated. Column sets vary between macOS releases. |

The first six columns (`Proto Recv-Q Send-Q Local Foreign (state)`) are the classic BSD format and safe to split on whitespace. The PID is read as the `:<digits>` suffix of the token that sits a header-derived number of columns from the end. If that parse fails, Forvi keeps the socket inventory and degrades only attribution.

### E5 — Listener coexistence on one port (macOS 26.4)

| Pair of listeners on the same port | Result |
| --- | --- |
| `127.0.0.1` + `::1`, no `SO_REUSEADDR` | both succeed |
| `0.0.0.0` + `127.0.0.1`, no reuse | second fails (`EADDRINUSE`) |
| `0.0.0.0` + `127.0.0.1`, both `SO_REUSEADDR` (Node and Python default) | both succeed; the specific bind silently wins for loopback clients |
| `::` dual-stack + `127.0.0.1`, reuse | both succeed |
| `0.0.0.0` + `::` with `IPV6_V6ONLY` | both succeed |

The default `IPV6_V6ONLY` is 0, and `localhost` resolves to `::1` first. Several processes on one port is a realistic and silent hijack. This confirms the PRD rule that ports are "exclusive regardless of bind address": every listener on an expected port must be reported, not only the first.

### E6 — Docker Engine access

Setup: a disposable Compose project (`forvi-exp-a`) with one running service publishing `127.0.0.1:47101` and `47102`, and one exited service publishing `47103`. It was torn down after the experiment.

| Measurement | Result |
| --- | --- |
| HTTP/1.0 `GET` over `UnixStream` | Works. The response is not chunked; read to EOF. `/_ping` takes 3.5 ms. |
| `GET /v1.41/containers/json?all=1&filters=…` | **69 ms** average (20 runs), 83 KB for this host's containers |
| `docker ps -a --format '{{json .}}'` | 125 ms per call. The `Labels` field is a lossy `k=v,k=v` string; `Ports` is human-formatted text. |
| `docker context inspect` | ~18 ms |
| API version range | Engine 29.5.2 reports `MinAPIVersion` 1.40 and `ApiVersion` 1.54; `/v1.24` returns 400 |
| `/var/run/docker.sock` | **Absent** on this host (a Docker Desktop setting). The active endpoint is `unix://$HOME/.docker/run/docker.sock`, found through context `desktop-linux`. |

The list response already contains `Labels`, `State`, `Names` and structured `Ports`, so no per-container inspect is needed. Inspect would also return `Config.Env`, which the PRD prohibits requesting.

- Exited containers report `Ports: []`. Docker Desktop adds a vendor label (`desktop.docker.io/ports/<p>/tcp`), but other engines do not.
- `com.docker.compose.project.config_files` is a **comma-separated list**.
- Publishing on both `0.0.0.0` and `::` produces one host listener, `tcp46 *.47102`, owned by `com.docker.backend`. Listener-to-container joins must use `(port, compatible address)`, never the proxy process name. This generalises to OrbStack and Colima, whose proxies are different processes (`limactl` listeners were observed on this host).
- Worktrunk's documented DB pattern uses non-Compose containers. Filtering the list to Compose-labelled containers would leave their Desktop-proxied listeners unattributed. **List all containers, keep Compose fields when present.**

### E7 — Deadline-aware subprocess runner (std only)

Design under test: piped stdout and stderr, one reader thread per pipe with a byte cap (`take`), an `mpsc::recv_timeout` deadline, then kill and reap.

| Case | Result |
| --- | --- |
| `echo hi` | exit 0 in 5 ms |
| `sleep 10`, 200 ms deadline | timed out at 206 ms, child reaped |
| `sh -c 'sleep 10 & exit 0'` (a grandchild holds the pipe) | timed out at 202 ms. A reader thread blocks until the grandchild exits, unless the group is killed or the reader is detached. |
| `yes`, 1 MiB cap | the cap is hit and the child dies from `SIGPIPE`. It surfaces as a signal exit, not success, so it must be classified as `OutputTooLarge`. |
| Leftover processes | none (with process-group kill) |

`git worktree list`, `netstat` and `docker context inspect` do not spawn long-lived grandchildren. Killing the direct child and detaching the reader threads is enough, and it keeps the default terminal `SIGINT` behaviour without `unsafe` `killpg`.

### E8 — Dependency weight, binary size, startup

Prototype binary: `clap` (derive), `serde`, `serde_json`, `toml`, `ratatui` (no default features, plus `crossterm`), `crossterm`, `thiserror`, `libc`.

| Measurement | Result |
| --- | --- |
| Unique normal-dependency crates | 84 (92 with ratatui's default features) |
| Stripped release binary (arm64) | **0.97 MB** (target ≤ 12 MiB) |
| `--help` | ~8 ms average, including loop overhead (target p95 ≤ 50 ms) |
| Adding `url` 2.x | **+28 crates** (`idna` and the ICU normaliser stack) |

Rejected dependencies:
- **`libproc` 0.15**: build-depends on `bindgen` (needs libclang at build time), and `pidcwd` returns "not implemented for macos".
- `libc` covers `proc_pidinfo`, `proc_name` and `proc_vnodepathinfo`, but **not** `socket_fdinfo`. Per-process socket enumeration through FFI would need hand-written kernel struct layouts.
- **`dotenvy` 0.15.7**: substitutes `$VAR` from the process environment (`parse.rs:265`, `env::var`). That violates the PRD rule "never inherit the invoking shell's application variables".
- **`bollard`**: needs the tokio/hyper async stack, which the PRD rules out as an unnecessary runtime.
- **`sysinfo`**: large tree; only one syscall is needed from it.

### E9 — PostgreSQL URL semantics (desk research, libpq documentation)

- libpq URIs take the form `postgresql://[userinfo@][host[:port][,…]][/dbname][?params]`.
- **Query parameters `host`, `hostaddr`, `port`, `dbname` and `service` override the URI target**. Ignoring query parameters, as the PRD's wording suggests, would verify the wrong target. Treat these as unverified.
- An empty host means a Unix socket. An empty dbname defaults to the user name. A comma means multiple hosts. All three are unverifiable in v1.
- Passwords containing an unencoded `@` or `/` make the split ambiguous. Use the rightmost `@` inside the authority. If parsing fails, return a reason enum that never contains input text.
- `localhost`, `127.0.0.0/8`, `::1` and `::ffff:127.0.0.1` are loopback. Per E5, `localhost` (`::1`) and `127.0.0.1` can reach *different* servers. The PRD's single "local" identity hides that; recorded as limitation L3.

### E10 — Compose project-name semantics (Compose specification)

- Precedence: `-p` > `COMPOSE_PROJECT_NAME` (shell, then `.env` in the project directory) > top-level `name:` > directory basename.
- Valid names match `^[a-z0-9][a-z0-9_-]*$`.
- Forvi reads only `.env` and does not parse YAML, so `name:` in `compose.yaml` is unobserved. Runtime labels are the authoritative observation.
- Two worktrees with the same directory basename (`~/wt/a/app`, `~/wt/b/app`) default to the same project name. This is an isolation failure Forvi detects through runtime labels when `compose_project` is declared.

## 4. Alternatives and trade-offs

| Concern | Options evaluated | Choice | Evidence |
| --- | --- | --- | --- |
| Listener inventory | `lsof`; `netstat -anvW`; libproc FFI socket walk; `sysctl net.inet.tcp.pcblist_n` | **`netstat -anvW`** | E3 shows lsof misses listeners and has an ambiguous exit status. E4 shows netstat is complete and 14× faster. A libproc socket walk sees no more than lsof and needs hand-written struct layouts. `pcblist_n` structs are private XNU ABI. |
| Process cwd/name | `lsof -d cwd`; `libc::proc_pidinfo`; `sysinfo`; `libproc` | **`libc::proc_pidinfo` / `proc_name`** in one audited `unsafe` module | E3, E4, E8. Gives exact errno (`EPERM` vs `ESRCH`) and µs cost; avoids ~50 ms per call and a heavy dependency. |
| Docker inventory | `docker` CLI; `bollard`; hand-written HTTP/1.0 over `UnixStream` | **HTTP/1.0 over `UnixStream`**, one list call | E6, E8. Structured data, never requests env, ~55 ms faster per scan than the CLI, no async runtime. |
| Docker endpoint | reimplement the context store; `docker context inspect` | **`docker context inspect`** | The CLI is the public, canonical interface. It honours `DOCKER_HOST`, `DOCKER_CONTEXT` and `DOCKER_CONFIG` precedence. 18 ms, off the critical path. |
| dotenv | `dotenvy`; custom parser | **Custom literal parser** (~150 LOC) | E8: dotenvy expands from the process env. The PRD requires no expansion and an explicit "unsupported" outcome. |
| URL parsing | `url`; custom | **Custom libpq-subset parser** | E8: `url` adds 28 crates. E9: libpq-specific semantics (query overrides) are needed anyway. |
| Subprocess timeout | `wait-timeout`; polling `try_wait`; reader threads + `recv_timeout` | **Reader threads + `recv_timeout`** | E7. Std only, no polling, bounded output. |
| TUI | raw `crossterm`; `ratatui` | **`ratatui`** (no default features) | The de facto standard; includes a panic-safe terminal restore and `TestBackend` for golden tests. Its cost (E8) is acceptable. |
| CLI parsing | `lexopt`; `clap` | **`clap`** (derive, trimmed features) | Help, version and usage-error UX for free. Startup cost is negligible (E8). |
| Async runtime | tokio; std threads | **std threads (`thread::scope`)** | At most three I/O-bound collectors per scan. |

## 5. Conclusions

1. The PRD's product requirements are feasible on macOS without privileges. Expected full-scan latency on this host is about 100 ms with Docker and about 20 ms without it, well within the 0.5 s and 1.5 s targets.
2. Three proposed technical choices fail validation and are replaced: `lsof`, `url`, and batched Docker inspect. The PRD's "no `unsafe` in first-party code" guidance is narrowed to "no `unsafe` outside one audited `sys` module". [`architecture.md` §2](architecture.md#2-technical-decisions) lists each decision.
3. Requirement gaps found during research (libpq query overrides, locked+missing worktrees, `GIT_DIR` leakage, non-Compose published containers, coexisting binds) are folded into the architecture as concrete rules.
4. Product-scope questions (multiple env files, ephemeral agent worktrees) were resolved through the independent review. The decisions are recorded in [`architecture-review.md` §10](architecture-review.md#10-resolution-log).

### Addendum — holder confirmation (consolidation)

A binder forked a child into `/tmp` and exited, while the child kept the socket. netstat reported `:<dead pid>` with an empty name. One batched `lsof -nP -a -iTCP:p1,p2,p3,p4 -sTCP:LISTEN -FpcPn` call returned all live holders, including the child, in about 110 ms (including shell overhead). With no match, lsof exits 1 with empty stderr. This underpins architecture D11.

## Appendix — Reproducing the experiments

Each command below reproduces one experiment on macOS without privileges. Use only disposable fixtures.

```sh
git worktree list --porcelain -z | tr '\0' '|'                         # E1
/usr/sbin/lsof -nP -iTCP -sTCP:LISTEN -FpcnT0 | tr '\0' ' '            # E3
/usr/sbin/netstat -anvW -p tcp | grep LISTEN                           # E4
curl -s --unix-socket ~/.docker/run/docker.sock http://d/version       # E6 (API range)
curl -s --unix-socket ~/.docker/run/docker.sock \
  'http://d/v1.41/containers/json?all=1'                               # E6 (inventory)
docker context inspect --format '{{json .Endpoints.docker}}'           # E6 (endpoint)
```

To compare visibility (E3 vs E4), diff the port sets from `lsof -Fn` and `netstat -anvW`. E5 is reproduced by binding sockets with the listed address/option combinations.
