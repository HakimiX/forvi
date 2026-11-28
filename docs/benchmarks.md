# Forvi — Benchmarks

**Status:** Measured on the PRD's reference hardware (Apple M4, 16 GB) for `0.1.0-rc.1`, 2026-11-28; Docker engines compared on the development host for `0.2.0`. Every target is met.

## Hosts

| Host | Hardware | OS | Load during the run | Docker |
| --- | --- | --- | --- | --- |
| **A** (reference) | Mac mini, Apple M4, 16 GB | macOS 27.2.1 | load average ≈ 1.1, 53 TCP listeners | not installed |
| **B** (reference) | Mac mini, Apple M4, 16 GB | macOS 27.2.1 | **heavily loaded** by unrelated work: load average 27–33, 12 unrelated running containers | Docker Desktop, Engine 29.5.3 |
| C (development) | Apple M5 Max, 128 GB | macOS 26.4 | 85 TCP listeners, ~40 unrelated containers | Docker Desktop, Engine 29.5.2 |

The binary is the stripped release build of `0.1.0-rc.1` (2,500,400 bytes, Rust 1.99.0, no LTO). On macOS 27 Forvi reads listeners through the nettop fallback (architecture §7.5), so hosts A and B also measure that path.

## Method

- `scripts/bench.sh` creates disposable worktrees. Each one has three `nc -lk` listeners, which gives 30 resolved ports in total. `FORVI_BIN` measures a prebuilt binary on hosts without Rust.
- It measures `forvi doctor --json` over 30 warm runs, after 5 warm-up runs. It uses hyperfine when installed; otherwise a Perl `Time::HiRes` loop (used on A and B).
- `FORVI_BENCH_DOCKER=1` adds 30 `forvi-bench-*` containers (10 Compose projects × 3 services, `network_mode: none`) and enables Compose checks. They are removed on exit.
- `cargo bench --bench rules` evaluates the rules on a synthetic snapshot: 100 worktrees, about 1,200 resources, 200 measured iterations.
- Peak RSS comes from `/usr/bin/time -l`, which reports the maximum over Forvi and the children it reaps.

Reproduce:

```sh
scripts/bench.sh                         # no Compose checks
FORVI_BENCH_DOCKER=1 scripts/bench.sh    # + 30 containers
cargo bench --bench rules
```

## Results on the reference hardware

| Metric (PRD §9) | Target | Measured | Host | |
| --- | --- | --- | --- | --- |
| `forvi --help`, warm | p95 ≤ 50 ms | p50 4.3 ms, p95 5.1 ms | A | ✅ |
| Scan: 10 worktrees, 30 ports, no Compose checks | p95 ≤ 500 ms | p50 22.5 ms, p95 22.9 ms | A | ✅ |
| Same, with Docker installed (container list still collected) | p95 ≤ 500 ms | p50 68.9 ms, p95 88.4 ms | B (loaded) | ✅ |
| Scan: same + 30 containers, warm engine | p95 ≤ 1.5 s | p50 130 ms, p95 205 ms | B (loaded) | ✅ |
| Rule evaluation: 100 worktrees, ~1,200 resources | p95 ≤ 20 ms | p50 2.8 ms, p95 2.8–3.0 ms (3 runs) | A | ✅ |
| TUI input while scanning | UI thread never blocks | Structural: scans run on a worker thread; `update()` performs no I/O | — | ✅ |
| Peak RSS, tool only | ≤ 40 MiB | 5.1 MiB (no `docker` CLI installed) | A | ✅ |
| Stripped arm64 binary | ≤ 12 MiB | 2.50 MB | — | ✅ |
| Subprocesses per scan | — | git 1, netstat 1, nettop 0–1 (fallback), docker 2 when installed from `0.2.0` (1 before), lsof 0–1 (only for suspect ports) | — | — |

Two runs of the host-A scan agreed within 0.1 ms. Cold-start runs were not measured separately: the macOS page cache cannot be purged without root.

**RSS note.** On host B the reading is 27.3 MiB, because the `docker` CLI (a Go binary) is one of the reaped children. Host A has no `docker`, so its 5.1 MiB bounds Forvi itself.

## Development host (C)

| Metric | Measured |
| --- | --- |
| `forvi --help` | p50 5.9 ms, p95 8.7 ms |
| Scan, no Compose checks | p50 103 ms, p95 107 ms |
| Scan + 30 containers | p50 180 ms, p95 208 ms |
| Rule evaluation | p50 2.8 ms, p95 2.9 ms |

The Docker collector dominates scan time. It runs best effort even without Compose checks (architecture D10): `docker context inspect` takes about 18 ms, and the container list about 70–90 ms with this host's containers. Git (about 6 ms) and listener collection (about 10 ms) run before it or in parallel with it.

## Docker engines (development host C, `0.2.0`)

`FORVI_BENCH_DOCKER=1 DOCKER_CONTEXT=<context> scripts/bench.sh` on 2026-11-28 at commit `6b2baa1` (the `0.2.0` code before the version bump), with all three engines running at once (99 TCP listeners on the host; Docker Desktop also ran 17 unrelated containers). Same workload as above: 10 worktrees, 30 listeners and 30 containers on the engine under test, 30 runs with hyperfine.

| Engine | Scan p50 | Scan p95 |
| --- | --- | --- |
| Docker Desktop 4.75 (Engine 29.5.2) | 191 ms | 243 ms |
| OrbStack 2.2.5 (Engine 29.8.2) | 107 ms | 119 ms |
| Colima 0.10.3, `ssh` forwarder (Engine 29.5.2) | 106 ms | 112 ms |
| No Compose checks (Docker Desktop context) | 145 ms | 156 ms |

Every engine stays far inside the 1.5 s target. `0.1.0` could not scan OrbStack at all: OrbStack kept the connection open, so every scan waited for the 5 s deadline and reported Docker unavailable (architecture §7.6.1). From `0.2.0` each scan also runs `docker context ls` (about 13 ms on this host) to find other running engines.

**RSS.** `/usr/bin/time -l` reported 45–47 MiB here, but that is the `docker` CLI child: `docker context inspect` alone peaks at 47.3 MiB on this host. With no `docker` on `PATH`, Forvi itself peaks at 5.3 MiB for both `0.1.0` and `0.2.0`.

## Decisions

- **LTO (roadmap 5.4) is not adopted.** `lto = true` with `codegen-units = 1` shrank the binary from 2.48 MB to 1.90 MB (−24 %). Scan latency was unchanged within noise (p50 99 ms against 104 ms), because the workload is bound by I/O and subprocesses. Both builds are well inside the 12 MiB budget, so build time wins.
- **No optimisation work is needed.** The worst reference result, 205 ms on a heavily loaded host, still leaves 7× headroom against the 1.5 s target.
