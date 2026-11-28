# Rules and output

Every finding has a stable code, a severity, the affected worktrees and resource, the expected and observed values, the evidence, a confidence level and a manual suggestion. Forvi never fixes anything itself.

## Rule reference

| Code | Severity | Meaning |
| --- | --- | --- |
| `PORT_DUPLICATE` | error | Two or more claims on one non-shared port |
| `PORT_CONFIG_MISMATCH` | error | A worktree's env value contradicts its pin |
| `PORT_WRONG_OWNER` | error | A worktree's port is held by another worktree's confirmed process or Compose stack |
| `DB_DUPLICATE` | error | Two worktrees pin the same non-shared database |
| `DB_CROSS_WORKTREE` | error | A worktree's database URL targets another worktree's database |
| `DB_TARGET_MISMATCH` | error | A worktree's database URL contradicts its pin |
| `COMPOSE_DUPLICATE` | error | Two worktrees resolve the same Compose project, or one project runs from two worktrees |
| `COMPOSE_PROJECT_MISMATCH` | error | A Compose project contradicts its pin, or a worktree runs another worktree's project |
| `PORT_OWNER_SUSPECTED` | warning | As `PORT_WRONG_OWNER`, but the evidence is weak, ambiguous or unconfirmed |
| `PORT_OWNER_UNKNOWN` | warning | A worktree's port is held by a listener whose owner is unknown |
| `COMPOSE_OWNER_SUSPECTED` | warning | A container of a claimed project runs from outside every worktree, or matches several |
| `COMPOSE_OWNER_UNKNOWN` | warning | A container's working directory is inaccessible |
| `ORPHAN_CONTAINER` | warning | A container's Compose working directory was deleted, and repository evidence links it to this repository |
| `ORPHAN_SUSPECTED` | warning | A container without a working directory matches a stale pin's project |
| `ORPHAN_PROCESS` | warning | A listening process runs from a deleted directory of this repository |
| `ENV_FILE_SHARED` | warning | Worktrees share an env file, or one resolves outside its worktree |
| `CONFIG_VALUE_UNVERIFIED` | warning | An env value is missing, interpolated, malformed or cannot be verified |
| `WORKTREE_STALE` | warning | A pin points at an unregistered path, or a worktree is prunable |
| `COLLECTOR_UNAVAILABLE` | warning | A required probe failed, timed out or was not permitted |
| `PORT_IDLE` | info | Nothing listens on a worktree's port; this is not a failure |
| `WORKTREE_LOCKED` | info | A worktree is locked |
| `SHARED_RESOURCE` | info | A declared shared resource is in use |

One root cause produces one finding: a `PORT_DUPLICATE`, for example, suppresses the ownership and idle findings for that port.

## Ownership and evidence

- **`PORT_WRONG_OWNER` needs strong evidence.** Either a corroborated Compose identity, or confirmed holder processes whose working directory lies under another worktree. Weaker evidence produces `PORT_OWNER_SUSPECTED`.
- **A process working directory is evidence of probable ownership, not proof of the app's runtime environment.** Before accusing a worktree, Forvi confirms the current holders of the socket with `lsof`, and detects reused PIDs by process start time.
- **Docker publishing metadata wins** for Docker-owned listeners. A Docker engine's port forwarder (the process serving its socket: Docker Desktop's backend, OrbStack Helper, Colima's ssh mux or Lima hostagent) is never assigned to a branch; a listener it holds without a publishing container is unknown.
- **Leftovers need repository evidence.** Forvi reports an orphan only when the deleted directory was under the primary worktree, matched a stale pin or `worktree_roots`, or belonged to a prunable worktree. Unrelated stacks are ignored.
- **Confidence** is `confirmed`, `inferred` or `unknown`. `confirmed` refers to the specific observation, not to overall isolation.

## Coverage

Each collector (git, config, env, ports, docker) reports `complete`, `partial`, `unavailable` or `not_applicable`. The scan is **incomplete** when a required collector is not complete, or when an active worktree has unverified values. A port with no listener is not a coverage gap when the listener probe completed. A note such as `via nettop: netstat printed no table` records which source supplied the listeners; it does not lower coverage.

Docker is required only when `[compose]` is configured. A confirmed stopped local engine has no running containers, so the scan can still be complete. An unreachable, remote or timed-out engine is a coverage gap, never an all-clear.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Complete scan, no errors (warnings allowed unless `--strict`) |
| 1 | Complete scan with errors, or warnings in strict mode |
| 2 | Invalid invocation or configuration, or fatal failure |
| 3 | Incomplete scan; the findings found so far are still reported |

When several apply, the precedence is 2 > 3 > 1 > 0.

## JSON

`forvi doctor --json` prints one versioned document: `schema_version`, `status` (`pass`, `fail`, `incomplete` or `error`), `checks`, `coverage`, `worktrees`, `resources` and `findings`.

- `checks` lists what `.forvi.toml` asks Forvi to verify (`ports` names, `database`, `compose`). When all are empty, nothing was verified, whatever the status says; the text report and dashboard say so.
- `resources` includes every listening socket attributed to a live worktree, declared or not, with `confidence` `confirmed` (holder verified) or `inferred` (from the process's working directory).

- The JSON Schema is generated from the Rust types: [`schema/report-v1.schema.json`](../schema/report-v1.schema.json). Examples: [`schema/examples`](../schema/examples).
- Findings are ordered by severity, code, worktree ID and resource ID. Resource IDs are stable strings such as `port:3000`, `listener:127.0.0.1:3101`, `db:local:5432/app_main` and `container:app-agent-3-db-1`.
- Timestamps are volatile; everything else is deterministic for the same state.
- stdout never contains ANSI codes, progress output, credentials, query parameters or raw URLs.

A CI or agent gate is one line:

```sh
forvi doctor --json --strict > forvi-report.json || echo "isolation check failed: $?"
```
