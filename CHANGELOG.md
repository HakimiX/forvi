# Changelog

All notable changes are recorded here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/). Before 1.0, minor versions may change the configuration or JSON schema; such changes will be called out here.

## [0.2.0] — 2026-11-28

OrbStack and Colima support, verified alongside Docker Desktop. No configuration or JSON schema changes (`schema_version` stays 1).

### Fixed

- **OrbStack scans no longer stall.** OrbStack answers HTTP/1.0 requests with HTTP/1.1 and keeps the connection open, so every scan waited for the 5-second deadline and reported Docker as unavailable. Forvi now sends `Connection: close` and decodes chunked and `Content-Length` bodies; a body that ends early is still an error, never a shorter container list.
- **Engine port forwarders are never attributed to a worktree.** OrbStack Helper, Colima's ssh mux and Lima's hostagent take the working directory of whoever started the engine. Starting an engine inside a worktree made that worktree appear to own forwarded ports that no container published (for example a host-networked container), producing a false `PORT_WRONG_OWNER`, `PORT_OWNER_SUSPECTED` or `ORPHAN_PROCESS`. Such listeners are now `PORT_OWNER_UNKNOWN`, with the forwarder as the stated reason.

### Added

- Engine forwarders are identified by the kernel-reported peer PID (`LOCAL_PEERPID`) of each local Docker endpoint socket, with no name or path heuristics. Published ports still join their container by `(port, address)` on every engine.
- Other running local engines are detected from `docker context ls` and named in the Docker coverage notes. Their containers are not inspected, and the ports they forward are never attributed. Their sockets receive no request.
- Clearer Docker coverage notes when the selected context no longer exists (Colima deletes its context when it stops) and when the socket accepts but the engine does not answer (Colima while its VM's engine is down). Both remain coverage gaps, never "engine stopped".
- `scripts/it-engines.sh` runs the Docker integration suite and the E2E demonstration against each given Docker context. The suites follow `DOCKER_CONTEXT`/`DOCKER_HOST` and print the engine under test.

### Changed

- Each scan with the `docker` CLI installed runs `docker context ls` in addition to `docker context inspect` (about 13 ms).

## [0.1.0] — 2026-11-28

First release.

### Added

- `forvi doctor` with text and versioned JSON output (`schema_version` 1), `--strict` mode and stable exit codes (0 clean, 1 errors, 2 invalid, 3 incomplete).
- `forvi` / `forvi tui`: a live dashboard that refreshes every 5 seconds without blocking input.
- `forvi init`: a commented starter configuration.
- Checks for ports, PostgreSQL targets and Docker Compose projects across every worktree: 22 rule codes, from `PORT_WRONG_OWNER` and `DB_CROSS_WORKTREE` to `ORPHAN_PROCESS` and `ORPHAN_CONTAINER`.
- Evidence-based attribution: holder confirmation with `lsof`, PID-reuse detection, Compose labels corroborated by paths, and repository evidence for leftovers.
- Explicit coverage per collector. A failed or timed-out probe makes the scan incomplete, never clean.
- Listener collection reads the PID column of both the macOS 15 (`pid`) and macOS 26+ (`process:pid`) netstat layouts.
- On macOS 27, listener collection falls back to `nettop`, because netstat prints no socket table there for processes like Forvi. The fallback also handles IPv6 addresses that netstat truncates.
- macOS arm64 release binaries with SHA-256 checksums.

## [0.1.0-rc.1] — 2026-11-28

Release candidate; identical to 0.1.0 apart from the version.

[0.2.0]: https://github.com/HakimiX/forvi/releases/tag/v0.2.0
[0.1.0]: https://github.com/HakimiX/forvi/releases/tag/v0.1.0
[0.1.0-rc.1]: https://github.com/HakimiX/forvi/releases/tag/v0.1.0-rc.1
