# Forvi — Benchmarks

**Status:** Research-host baseline. The M4 reference host still needs to be measured (roadmap 5.3).

## Environment

| Item | Value |
| --- | --- |
| Host | Apple M5 Max, 128 GB, macOS 26.4. **Not** the PRD's M4 / 16 GB reference host. |
| Toolchain | rustc 1.99.0, release profile (`strip = true`, no LTO) |
| Tools | Git 2.56.1; Docker Desktop, Engine 29.5.2 |
| Background load | 85 TCP listeners, about 170 established sockets, about 40 unrelated containers |

## Method

- `scripts/bench.sh` builds the release binary and creates disposable worktrees. Each worktree has three `nc -lk` listeners, which gives 30 resolved ports in total.
- It measures `forvi doctor --json` over 30 warm runs, after 5 warm-up runs.
- It uses hyperfine when installed; otherwise a Perl `Time::HiRes` loop.
- `FORVI_BENCH_DOCKER=1` adds 30 `forvi-bench-*` containers (10 Compose projects × 3 services, `network_mode: none`) and enables Compose checks.
- `cargo bench --bench rules` evaluates the rules on a synthetic snapshot: 100 worktrees, about 1,200 resources, 200 measured iterations.

## Results

| Metric (PRD §9) | Target | Measured | |
| --- | --- | --- | --- |
| `forvi --help`, warm | p95 ≤ 50 ms | p50 5.9 ms, p95 8.7 ms | ✅ |
| Scan: 10 worktrees, 30 ports, no Compose checks | p95 ≤ 500 ms | p50 103 ms, p95 107 ms | ✅ |
| Scan: same + 30 containers, warm engine | p95 ≤ 1.5 s | p50 180 ms, p95 208 ms | ✅ |
| Rule evaluation: 100 worktrees, ~1,200 resources | p95 ≤ 20 ms | p50 2.8 ms, p95 2.9 ms | ✅ |
| TUI input while scanning | UI thread never blocks | Structural: scans run on a worker thread; `update()` performs no I/O | ✅ |
| Peak RSS, tool only | ≤ 40 MiB | ≤ 7.4 MiB (see note) | ✅ |
| Stripped arm64 binary | ≤ 12 MiB | 2.48 MB | ✅ |
| Subprocesses per scan | — | git 1, netstat 1, docker 1 when installed, lsof 0–1 (only for suspect ports) | — |

**RSS note.** `/usr/bin/time -l` reports the maximum over Forvi and the children it reaps. With the `docker` CLI (a Go binary of about 28 MiB) on `PATH`, the reading is 28 MiB. With `docker` absent, the maximum of Forvi and `git` is 7.4 MiB, which bounds Forvi itself.

**Where the time goes.**
- The Docker collector dominates. It runs best effort even without Compose checks (architecture D10): `docker context inspect` takes about 18 ms, and the container list about 70–90 ms with this host's containers.
- Git (about 6 ms) and netstat with process resolution (about 10 ms) run before and in parallel with it.

## Decisions

- **LTO (roadmap 5.4) is not adopted.** `lto = true` with `codegen-units = 1` shrank the binary from 2.48 MB to 1.90 MB (−24 %). Scan latency was unchanged within noise (p50 99 ms against 104 ms), because the workload is bound by I/O and subprocesses. Both builds are well inside the 12 MiB budget, so build time wins.
- **No optimisation work is needed** before the reference-host measurement. Every target has at least 2.4× headroom on this host.
