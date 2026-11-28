# Changelog

All notable changes are recorded here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/). Before 1.0, minor versions may change the configuration or JSON schema; such changes will be called out here.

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

[0.1.0]: https://github.com/HakimiX/forvi/releases/tag/v0.1.0
[0.1.0-rc.1]: https://github.com/HakimiX/forvi/releases/tag/v0.1.0-rc.1
