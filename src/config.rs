//! Repository-wide configuration (PRD §4): how worktrees obtain their
//! resources, plus optional per-worktree pins.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;
use toml::Spanned;

use crate::collectors::postgres::is_loopback;
use crate::model::DbTarget;
use crate::paths::{canonicalize_declared, lexical_normalize};

pub const FILE_NAME: &str = ".forvi.toml";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    /// Canonical directory containing the configuration file.
    pub dir: PathBuf,
    pub env_files: Vec<String>,
    pub exclude: Vec<Glob>,
    pub worktree_roots: Vec<Glob>,
    pub ports: Vec<PortSpec>,
    /// Env key holding the database URL.
    pub database: Option<String>,
    pub compose: Option<ComposeSpec>,
    pub shared_ports: BTreeSet<u16>,
    pub shared_databases: BTreeSet<DbTarget>,
    pub shared_compose_projects: BTreeSet<String>,
    pub pins: Vec<Pin>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortSpec {
    pub name: String,
    pub env: Option<String>,
    pub bind: Option<IpAddr>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposeSpec {
    pub extra_projects: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    /// Canonical declared path.
    pub path: PathBuf,
    pub ports: BTreeMap<String, u16>,
    pub database: Option<DbTarget>,
    pub compose_project: Option<String>,
}

impl Config {
    /// Compose checks (and a required Docker collector) are enabled.
    pub fn compose_enabled(&self) -> bool {
        self.compose.is_some() || self.pins.iter().any(|p| p.compose_project.is_some())
    }

    pub fn pin_for(&self, path: &Path) -> Option<&Pin> {
        self.pins.iter().find(|p| p.path == path)
    }

    pub fn declares_env_keys(&self) -> bool {
        self.database.is_some()
            || self.ports.iter().any(|p| p.env.is_some())
            || self.compose.is_some()
    }
}

/// One validation problem, with a 1-based location when known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    pub line: usize,
    pub column: usize,
    pub message: String,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("no configuration found at {0}")]
    NotFound(PathBuf),
    #[error("cannot read {path}: {kind:?}")]
    Read {
        path: PathBuf,
        kind: crate::model::ErrKind,
    },
    #[error("invalid configuration {path}")]
    Invalid { path: PathBuf, issues: Vec<Issue> },
}

// ---------- raw schema ----------

#[derive(Deserialize)]
struct VersionOnly {
    version: Option<Spanned<toml::Value>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    #[allow(dead_code)]
    version: toml::Value,
    env_files: Option<Vec<Spanned<String>>>,
    #[serde(default)]
    exclude: Vec<Spanned<String>>,
    #[serde(default)]
    worktree_roots: Vec<Spanned<String>>,
    #[serde(default)]
    ports: Vec<RawPort>,
    database: Option<RawDb>,
    compose: Option<RawCompose>,
    #[serde(default)]
    shared_ports: Vec<Spanned<i64>>,
    #[serde(default)]
    shared_databases: Vec<Spanned<RawTarget>>,
    #[serde(default)]
    shared_compose_projects: Vec<Spanned<String>>,
    #[serde(default)]
    pin: Vec<RawPin>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPort {
    name: Spanned<String>,
    env: Option<Spanned<String>>,
    bind: Option<Spanned<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDb {
    env: Spanned<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCompose {
    #[serde(default)]
    extra_projects: Vec<Spanned<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTarget {
    host: String,
    port: Option<i64>,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPin {
    path: Spanned<String>,
    #[serde(default)]
    ports: BTreeMap<String, Spanned<i64>>,
    database: Option<Spanned<RawTarget>>,
    compose_project: Option<Spanned<String>>,
}

// ---------- loading ----------

pub fn load(path: &Path) -> Result<Config, ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(ConfigError::NotFound(path.to_path_buf()));
        }
        Err(e) => {
            return Err(ConfigError::Read {
                path: path.to_path_buf(),
                kind: crate::model::ErrKind::from_io(&e),
            });
        }
    };
    let dir = path
        .parent()
        .map(|d| {
            if d.as_os_str().is_empty() {
                Path::new(".")
            } else {
                d
            }
        })
        .and_then(|d| std::fs::canonicalize(d).ok())
        .unwrap_or_else(|| PathBuf::from("/"));
    parse(&text, &dir).map_err(|issues| ConfigError::Invalid {
        path: path.to_path_buf(),
        issues,
    })
}

/// Parse and validate configuration text. `dir` is the canonical directory
/// relative paths resolve from.
pub fn parse(text: &str, dir: &Path) -> Result<Config, Vec<Issue>> {
    let mut v = Validator {
        text,
        issues: Vec::new(),
    };
    match toml::from_str::<VersionOnly>(text) {
        Err(e) => return Err(vec![v.toml_issue(&e)]),
        Ok(VersionOnly { version: None }) => {
            return Err(vec![Issue {
                line: 1,
                column: 1,
                message: "missing `version = 1`".into(),
            }]);
        }
        Ok(VersionOnly { version: Some(ver) }) => {
            if ver.get_ref().as_integer() != Some(1) {
                let (line, column) = v.location(ver.span().start);
                return Err(vec![Issue {
                    line,
                    column,
                    message: "unsupported configuration version (this Forvi supports version = 1)"
                        .into(),
                }]);
            }
        }
    }
    let raw: RawConfig = toml::from_str(text).map_err(|e| vec![v.toml_issue(&e)])?;

    let env_files = match raw.env_files {
        None => vec![".env".to_owned()],
        Some(list) => {
            if list.is_empty() {
                v.issue(0, "`env_files` must not be empty");
            }
            list.into_iter()
                .filter_map(|f| v.rel_path(f, "env_files"))
                .collect()
        }
    };
    let exclude = raw
        .exclude
        .into_iter()
        .filter_map(|g| v.glob(g, dir))
        .collect();
    let worktree_roots = raw
        .worktree_roots
        .into_iter()
        .filter_map(|g| v.glob(g, dir))
        .collect();

    let mut ports = Vec::new();
    let mut names = BTreeSet::new();
    for p in raw.ports {
        let span = p.name.span().start;
        let name = p.name.into_inner();
        if name.is_empty() || !names.insert(name.clone()) {
            v.issue(
                span,
                format!("port name `{name}` must be non-empty and unique"),
            );
        }
        let env = p.env.and_then(|e| v.env_key(e));
        let bind = p.bind.and_then(|b| {
            let span = b.span().start;
            b.into_inner()
                .parse::<IpAddr>()
                .map_err(|_| v.issue(span, "`bind` must be an IP address"))
                .ok()
        });
        ports.push(PortSpec { name, env, bind });
    }
    let database = raw.database.and_then(|d| v.env_key(d.env));
    let compose = raw.compose.map(|c| ComposeSpec {
        extra_projects: c
            .extra_projects
            .into_iter()
            .filter_map(|p| v.pattern(p))
            .collect(),
    });
    let shared_ports = raw
        .shared_ports
        .into_iter()
        .filter_map(|p| v.port(p))
        .collect();
    let shared_databases = raw
        .shared_databases
        .into_iter()
        .filter_map(|t| v.target(t))
        .collect();
    let shared_compose_projects = raw
        .shared_compose_projects
        .into_iter()
        .filter_map(|p| v.project(p))
        .collect();

    let mut pins: Vec<Pin> = Vec::new();
    for pin in raw.pin {
        let span = pin.path.span().start;
        let raw_path = pin.path.into_inner();
        if raw_path.is_empty() {
            v.issue(span, "pin `path` must not be empty");
            continue;
        }
        let path = canonicalize_declared(&dir.join(&raw_path));
        if pins.iter().any(|p| p.path == path) {
            v.issue(span, format!("duplicate pin for path `{raw_path}`"));
        }
        let mut pin_ports = BTreeMap::new();
        for (name, port) in pin.ports {
            if !names.contains(&name) {
                v.issue(
                    port.span().start,
                    format!("pin port `{name}` is not declared in [[ports]]"),
                );
            }
            if let Some(p) = v.port(port) {
                pin_ports.insert(name, p);
            }
        }
        let database = pin.database.and_then(|t| v.target(t));
        let compose_project = pin.compose_project.and_then(|p| v.project(p));
        pins.push(Pin {
            path,
            ports: pin_ports,
            database,
            compose_project,
        });
    }

    if !v.issues.is_empty() {
        return Err(v.issues);
    }
    Ok(Config {
        dir: dir.to_path_buf(),
        env_files,
        exclude,
        worktree_roots,
        ports,
        database,
        compose,
        shared_ports,
        shared_databases,
        shared_compose_projects,
        pins,
    })
}

struct Validator<'a> {
    text: &'a str,
    issues: Vec<Issue>,
}

impl Validator<'_> {
    fn location(&self, offset: usize) -> (usize, usize) {
        let before = &self.text[..offset.min(self.text.len())];
        let line = before.matches('\n').count() + 1;
        let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
        (line, column)
    }

    fn issue(&mut self, offset: usize, message: impl Into<String>) {
        let (line, column) = self.location(offset);
        self.issues.push(Issue {
            line,
            column,
            message: message.into(),
        });
    }

    fn toml_issue(&self, e: &toml::de::Error) -> Issue {
        let (line, column) = e.span().map(|s| self.location(s.start)).unwrap_or((1, 1));
        Issue {
            line,
            column,
            message: e.message().trim().to_owned(),
        }
    }

    fn rel_path(&mut self, s: Spanned<String>, field: &str) -> Option<String> {
        let span = s.span().start;
        let value = s.into_inner();
        let p = Path::new(&value);
        let ok = !value.is_empty()
            && p.is_relative()
            && p.components()
                .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
        if ok {
            Some(value)
        } else {
            self.issue(
                span,
                format!("`{field}` entries must be relative paths without `..`"),
            );
            None
        }
    }

    fn env_key(&mut self, s: Spanned<String>) -> Option<String> {
        let span = s.span().start;
        let key = s.into_inner();
        let mut chars = key.chars();
        let ok = matches!(chars.next(), Some(c) if c == '_' || c.is_ascii_alphabetic())
            && chars.all(|c| c == '_' || c.is_ascii_alphanumeric());
        if ok {
            Some(key)
        } else {
            self.issue(
                span,
                format!("`{key}` is not a valid environment variable name"),
            );
            None
        }
    }

    fn port(&mut self, p: Spanned<i64>) -> Option<u16> {
        let span = p.span().start;
        match u16::try_from(*p.get_ref()) {
            Ok(port) if port > 0 => Some(port),
            _ => {
                self.issue(span, "ports must be between 1 and 65535");
                None
            }
        }
    }

    fn project(&mut self, p: Spanned<String>) -> Option<String> {
        let span = p.span().start;
        let name = p.into_inner();
        if valid_project(&name) {
            Some(name)
        } else {
            self.issue(
                span,
                format!("`{name}` is not a valid Compose project name ([a-z0-9][a-z0-9_-]*)"),
            );
            None
        }
    }

    fn pattern(&mut self, p: Spanned<String>) -> Option<String> {
        let span = p.span().start;
        let pat = p.into_inner();
        let probe = pat.replace("{project}", "x");
        let ok = !probe.is_empty()
            && probe
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-*?".contains(c));
        if ok {
            Some(pat)
        } else {
            self.issue(span, format!("`{pat}` is not a valid project pattern"));
            None
        }
    }

    fn target(&mut self, t: Spanned<RawTarget>) -> Option<DbTarget> {
        let span = t.span().start;
        let t = t.into_inner();
        if !is_loopback(&t.host) {
            self.issue(
                span,
                "database host must be a loopback address (localhost, 127.0.0.1 or ::1)",
            );
            return None;
        }
        let port = match t.port {
            None => 5432,
            Some(p) => match u16::try_from(p) {
                Ok(p) if p > 0 => p,
                _ => {
                    self.issue(span, "database port must be between 1 and 65535");
                    return None;
                }
            },
        };
        if t.name.is_empty() {
            self.issue(span, "database name must not be empty");
            return None;
        }
        Some(DbTarget { port, name: t.name })
    }

    fn glob(&mut self, g: Spanned<String>, dir: &Path) -> Option<Glob> {
        let span = g.span().start;
        let raw = g.into_inner();
        match Glob::new(&raw, dir) {
            Some(glob) => Some(glob),
            None => {
                self.issue(
                    span,
                    format!("`{raw}` is not a supported glob (use *, ** and ?)"),
                );
                None
            }
        }
    }
}

/// Compose project name rule from the Compose specification.
pub fn valid_project(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

// ---------- globs and patterns ----------

/// A path glob anchored at the configuration directory. `*` and `?` match
/// within one component; `**` matches any number of components.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Glob {
    pub raw: String,
    components: Vec<String>,
}

impl Glob {
    pub fn new(raw: &str, dir: &Path) -> Option<Self> {
        if raw.is_empty() || raw.contains(['[', ']', '{', '}']) {
            return None;
        }
        let abs = lexical_normalize(&canonicalize_declared(dir).join(raw.trim_end_matches('/')));
        let components = abs
            .components()
            .filter_map(|c| match c {
                Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect();
        Some(Self {
            raw: raw.to_owned(),
            components,
        })
    }

    pub fn matches(&self, path: &Path) -> bool {
        let parts: Vec<String> = path
            .components()
            .filter_map(|c| match c {
                Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect();
        let pat: Vec<&str> = self.components.iter().map(String::as_str).collect();
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        match_components(&pat, &parts)
    }

    /// True when the glob matches `path` or one of its ancestors.
    pub fn matches_ancestor(&self, path: &Path) -> bool {
        path.ancestors().any(|a| self.matches(a))
    }
}

fn match_components(pat: &[&str], path: &[&str]) -> bool {
    match pat.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|i| match_components(rest, &path[i..])),
        Some((p, rest)) => match path.split_first() {
            Some((c, tail)) => wildcard(p, c) && match_components(rest, tail),
            None => false,
        },
    }
}

/// `*` and `?` wildcard match within one string.
pub fn wildcard(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti, mut star, mut mark) = (0, 0, None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// Expand an `extra_projects` pattern for a worktree's primary project.
/// Patterns using `{project}` are skipped when there is no primary project.
pub fn expand_pattern(pattern: &str, primary: Option<&str>) -> Option<String> {
    if pattern.contains("{project}") {
        primary.map(|p| pattern.replace("{project}", p))
    } else {
        Some(pattern.to_owned())
    }
}

pub const INIT_TEMPLATE: &str = r#"# Forvi configuration — https://github.com/HakimiX/forvi
# One file for the whole repository. Values come from each worktree's own
# env files; creating a worktree never requires editing this file.
version = 1

# Env files read in each worktree, in order. Later files override earlier ones.
env_files = [".env", ".env.local"]

# Worktrees without expectations (still shown and attributed), e.g. scratch agents.
# exclude = [".claude/worktrees/scratch-*"]

# Where this repository's worktrees live, used as evidence for leftovers.
# worktree_roots = ["../app.*"]

# Resources intentionally shared by several worktrees. Keep these top-level
# keys above the first [table] below.
# shared_ports = [6379]
# shared_databases = [{ host = "localhost", port = 5432, name = "shared" }]
# shared_compose_projects = ["infra"]

# Ports each worktree reads from its env files. Ports are exclusive across
# worktrees regardless of bind address.
# [[ports]]
# name = "web"
# env = "PORT"
# bind = "127.0.0.1"   # optional

# The env key holding the PostgreSQL URL. Forvi never connects to the database.
# [database]
# env = "DATABASE_URL"

# Enable Compose checks. The primary project comes from COMPOSE_PROJECT_NAME
# (or a pin); extra_projects names secondary stacks a worktree may own.
# [compose]
# extra_projects = ["{project}-*"]

# Optional static expectations for one worktree.
# [[pin]]
# path = "."
# ports = { web = 3000 }
# database = { host = "localhost", port = 5432, name = "app_main" }
# compose_project = "app-main"
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        std::fs::canonicalize(std::env::temp_dir()).unwrap()
    }

    #[test]
    fn full_example_parses() {
        let text =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/forvi.toml"))
                .unwrap();
        let c = parse(&text, &dir()).unwrap();
        assert_eq!(c.env_files, [".env", ".env.local"]);
        assert_eq!(c.ports[0].env.as_deref(), Some("PORT"));
        assert!(c.compose_enabled());
        assert_eq!(c.pins.len(), 1);
    }

    #[test]
    fn init_template_parses_and_defaults() {
        let c = parse(INIT_TEMPLATE, &dir()).unwrap();
        assert!(c.ports.is_empty() && !c.compose_enabled());
        let minimal = parse("version = 1", &dir()).unwrap();
        assert_eq!(minimal.env_files, [".env"]);
    }

    #[test]
    fn version_errors() {
        assert!(
            parse("", &dir()).unwrap_err()[0]
                .message
                .contains("version")
        );
        let e = parse("version = 2", &dir()).unwrap_err();
        assert!(e[0].message.contains("unsupported"));
        assert_eq!((e[0].line, e[0].column), (1, 11));
    }

    #[test]
    fn unknown_key_has_location() {
        let e = parse("version = 1\nportz = 3\n", &dir()).unwrap_err();
        assert_eq!(e[0].line, 2);
        assert!(e[0].message.contains("portz"));
    }

    #[test]
    fn all_issues_reported_together() {
        let text = r#"
version = 1
env_files = ["../x"]
exclude = ["[bad"]
shared_ports = [0]
[[ports]]
name = "web"
env = "1PORT"
bind = "nope"
[[ports]]
name = "web"
[compose]
extra_projects = ["Bad"]
[[pin]]
path = "."
ports = { api = 70000 }
database = { host = "db.example", name = "x" }
compose_project = "UPPER"
[[pin]]
path = "./"
"#;
        let e = parse(text, &dir()).unwrap_err();
        let joined: Vec<&str> = e.iter().map(|i| i.message.as_str()).collect();
        assert!(e.len() >= 10, "{joined:#?}");
        assert!(e.iter().all(|i| i.line > 1));
    }

    #[test]
    fn globs() {
        let d = Path::new("/w/app");
        let g = Glob::new("../app.*", d).unwrap();
        assert!(g.matches(Path::new("/w/app.auth")));
        assert!(!g.matches(Path::new("/w/other")));
        assert!(g.matches_ancestor(Path::new("/w/app.auth/src")));
        let g = Glob::new(".claude/worktrees/scratch-?", d).unwrap();
        assert!(g.matches(Path::new("/w/app/.claude/worktrees/scratch-1")));
        assert!(!g.matches(Path::new("/w/app/.claude/worktrees/scratch-12")));
        let g = Glob::new("**/tmp", d).unwrap();
        assert!(g.matches(Path::new("/w/app/a/b/tmp")));
        assert!(g.matches(Path::new("/w/app/tmp")));
        assert!(Glob::new("{a,b}", d).is_none());
    }

    #[test]
    fn patterns() {
        assert!(wildcard("app-*", "app-test-1a2b"));
        assert!(!wildcard("app-*", "other"));
        assert!(wildcard("a?c", "abc"));
        assert_eq!(
            expand_pattern("{project}-*", Some("app")),
            Some("app-*".into())
        );
        assert_eq!(expand_pattern("{project}-*", None), None);
        assert_eq!(expand_pattern("infra-*", None), Some("infra-*".into()));
    }
}
