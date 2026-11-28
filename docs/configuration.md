# Configuration

Forvi reads one repository-wide `.forvi.toml` from the **primary worktree**. It describes *how* worktrees get their resources: which env keys hold ports, the database URL and the Compose project. The *values* come from each worktree's own env files, so creating a worktree never requires editing the configuration.

`forvi init` writes a commented starter file. [`examples/forvi.toml`](../examples/forvi.toml) is a complete example.

## Example

```toml
version = 1
env_files = [".env", ".env.local"]          # read in order; later files override earlier ones
exclude = [".claude/worktrees/scratch-*"]   # worktrees without expectations (still attributed)
worktree_roots = ["../app.*"]               # where this repo's worktrees live, for leftover evidence
shared_ports = [6379]                       # top-level keys must precede the first [table]
shared_databases = [{ host = "localhost", port = 5432, name = "shared" }]
shared_compose_projects = ["infra"]

[[ports]]
name = "web"
env = "PORT"
bind = "127.0.0.1"                          # optional

[database]
env = "DATABASE_URL"

[compose]
extra_projects = ["{project}-*"]            # secondary stacks a worktree may own

[[pin]]                                     # optional static expectations for one worktree
path = "."
ports = { web = 3000 }
database = { host = "localhost", port = 5432, name = "app_main" }
compose_project = "app-main"
```

## Keys

| Key | Type | Meaning |
| --- | --- | --- |
| `version` | `1` | Schema version. Required. |
| `env_files` | list of relative paths | Env files read in each worktree, in order. Later files override earlier ones. Default `[".env"]`. |
| `exclude` | list of globs | Worktrees that get no expectations or invariant checks. They stay in the report and in ownership attribution, so their resources are never misattributed. |
| `worktree_roots` | list of globs | Where this repository's worktrees live. Used as evidence that a deleted directory belonged to this repository. |
| `shared_ports` | list of ports | Ports several worktrees use on purpose. |
| `shared_databases` | list of `{ host, port, name }` | Databases several worktrees use on purpose. |
| `shared_compose_projects` | list of names | Compose projects several worktrees use on purpose. |
| `[[ports]]` | `name`, `env`, `bind` | A named port read from env key `env`. `bind` narrows the expected listener address; the default is any host address. `env` may be omitted for a port set only by pins. |
| `[database]` | `env` | The env key holding a PostgreSQL URL. |
| `[compose]` | `extra_projects` | Enables Compose checks. `extra_projects` patterns name secondary stacks a worktree may own; `{project}` expands to its primary project. |
| `[[pin]]` | `path`, `ports`, `database`, `compose_project` | Static expectations for one worktree. A pin whose path is not a registered worktree is reported as stale. |

Globs support `*` (one path component), `**` and `?`, relative to the configuration directory.

## Location and trust

- The default `.forvi.toml` is read from the primary non-bare worktree. A bare repository needs `--config`.
- Configurations in feature worktrees are never read or merged.
- Relative paths and globs resolve from the configuration directory.

## Env files

- Literal dotenv syntax only: `KEY=value`, optional `export`, single or double quotes, comments. There is no expansion and no command execution.
- Only declared keys and `COMPOSE_PROJECT_NAME` are read. The invoking shell's variables are never inherited.
- Missing keys, interpolation (`${...}`) and malformed values are reported as `CONFIG_VALUE_UNVERIFIED`, never guessed.
- Env files must resolve inside their worktree. A file shared with another worktree, or resolving outside it through a symlink or hardlink, is reported as `ENV_FILE_SHARED`.
- **Idle worktrees.** In a worktree with no attributed listeners or running containers, unverified values are warnings and do not make the scan incomplete. In an active worktree they make it incomplete.

This is Forvi's documented model, not any framework's. A running process may still override files with its own environment.

## Resources

**Ports** are exclusive across worktrees regardless of bind address. IPv4 and IPv6 wildcard and loopback bindings are handled explicitly; dual-stack behaviour is never assumed without evidence.

**PostgreSQL** targets come from `postgres://` or `postgresql://` TCP URLs with one host, a database name and an optional port (default 5432).
- Loopback names and addresses count as one local endpoint. Database-name case is preserved, and credentials are ignored.
- Non-loopback hosts, socket and multi-host URLs, ambiguous URLs and query parameters that override the target are reported as unverified. DNS is never resolved, and Forvi never connects.

**Compose.** A worktree's primary project comes from its pin or from `COMPOSE_PROJECT_NAME` in its env files. Several projects per worktree are normal; declare them with `extra_projects`.

**Shared resources** suppress duplicate-claim errors only for exactly matching targets. They do not hide unrelated mismatches, and they have no single expected owner.

## Validation

Forvi rejects unknown keys and wrong types, and validates the schema version, port ranges, glob syntax, env key names (`[A-Za-z_][A-Za-z0-9_]*`), Compose names (`[a-z0-9][a-z0-9_-]*`) and duplicate pin paths. Expected database hosts must be loopback. It reports every error at once, each with `file:line:col`.

Conflicting expectations, such as two worktrees resolving the same port, are findings, not parse errors.
