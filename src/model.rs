//! Domain types shared by collectors, rules, the report and the UIs.
//!
//! Secrets have no representation here: raw env values never leave the
//! parsers, which reduce them to the typed values below.

use std::collections::BTreeMap;
use std::fmt;
use std::net::IpAddr;
use std::path::PathBuf;

use serde::Serialize;

/// Display identity of a worktree: its canonical path relative to the parent
/// of the primary worktree (for example `app`, `app.auth`,
/// `app/.claude/worktrees/x`), or the absolute path when that is impossible.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(transparent)]
pub struct WorktreeId(pub String);

impl fmt::Display for WorktreeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Coarse, secret-free classification of an I/O failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ErrKind {
    NotFound,
    PermissionDenied,
    Timeout,
    TooLarge,
    Other,
}

impl ErrKind {
    pub fn from_io(err: &std::io::Error) -> Self {
        use std::io::ErrorKind as K;
        match err.kind() {
            K::NotFound => Self::NotFound,
            K::PermissionDenied => Self::PermissionDenied,
            K::TimedOut | K::WouldBlock => Self::Timeout,
            _ => Self::Other,
        }
    }
}

/// State of a worktree directory on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", tag = "state", content = "error")]
pub enum DiskState {
    Present,
    Missing,
    Inaccessible(ErrKind),
}

/// A non-bare worktree registered with Git.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Worktree {
    pub id: WorktreeId,
    /// Canonical path when present; the path recorded by Git otherwise.
    pub path: PathBuf,
    pub primary: bool,
    pub head: Option<String>,
    pub branch: Option<String>,
    pub detached: bool,
    pub locked: Option<String>,
    pub prunable: Option<String>,
    pub disk: DiskState,
    /// The `exclude` glob that matched, if any.
    pub excluded: Option<String>,
}

impl Worktree {
    pub fn is_live(&self) -> bool {
        self.disk == DiskState::Present && self.prunable.is_none()
    }
}

/// Classification of a path observed at runtime (process cwd, Compose
/// working directory). Deleted paths are never canonicalised through their
/// ancestors, so they can never be attributed to a live ancestor worktree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", tag = "state", content = "path")]
pub enum PathObs {
    Live(PathBuf),
    Deleted(PathBuf),
    Inaccessible(ErrKind),
}

impl PathObs {
    /// Classify an absolute observed path. A deleted path cannot be
    /// canonicalised, so only macOS's fixed system aliases (`/tmp`, `/var`,
    /// `/etc` → `/private/...`) are resolved: tools such as Compose record
    /// paths as the shell saw them. User symlinks are not followed, because
    /// they may have been retargeted since the path was recorded.
    pub fn classify(path: &std::path::Path) -> Self {
        match std::fs::canonicalize(path) {
            Ok(p) => Self::Live(p),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Self::Deleted(crate::paths::resolve_system_aliases(path))
            }
            Err(e) => Self::Inaccessible(ErrKind::from_io(&e)),
        }
    }
}

/// Where an observed value came from.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Source {
    /// Env file name relative to the worktree, e.g. `.env`.
    pub file: String,
    pub line: u32,
    pub key: String,
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} in {}:{}", self.key, self.file, self.line)
    }
}

/// Why a value could not be verified. Never carries input text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Unverifiable {
    Interpolation,
    UnterminatedQuote,
    MalformedValue,
    InvalidPort,
    UnsupportedScheme,
    SocketHost,
    MultiHost,
    NonLoopbackHost,
    MissingDatabase,
    AmbiguousUserinfo,
    Fragment,
    EncodedHost,
    QueryOverride,
    InvalidEncoding,
    InvalidName,
    FileTooLarge,
    NotRegularFile,
    OutsideWorktree,
    Unreadable,
}

impl Unverifiable {
    pub fn describe(self) -> &'static str {
        match self {
            Self::Interpolation => "uses variable interpolation, which Forvi does not expand",
            Self::UnterminatedQuote => "follows an unterminated quote or multiline value",
            Self::MalformedValue => "is malformed",
            Self::InvalidPort => "is not a port number between 1 and 65535",
            Self::UnsupportedScheme => "is not a postgres:// or postgresql:// URL",
            Self::SocketHost => "targets a Unix socket, which is not supported",
            Self::MultiHost => "lists several hosts, which is not supported",
            Self::NonLoopbackHost => "targets a non-loopback host",
            Self::MissingDatabase => "names no database",
            Self::AmbiguousUserinfo => {
                "contains several '@' characters, which drivers interpret differently"
            }
            Self::Fragment => "contains '#', which drivers interpret differently",
            Self::EncodedHost => "uses a percent-encoded host",
            Self::QueryOverride => "has query parameters that override the target",
            Self::InvalidEncoding => "has invalid percent-encoding",
            Self::InvalidName => "is not a valid Compose project name",
            Self::FileTooLarge => "comes from an env file larger than 256 KiB",
            Self::NotRegularFile => "comes from an env file that is not a regular file",
            Self::OutsideWorktree => "may come from an env file outside the worktree",
            Self::Unreadable => "comes from an env file that could not be read",
        }
    }
}

/// A value read from a worktree's env files.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum Observed<T> {
    Value {
        value: T,
        source: Source,
    },
    Missing,
    Unverified {
        reason: Unverifiable,
        source: Option<Source>,
    },
}

impl<T> Observed<T> {
    pub fn value(&self) -> Option<&T> {
        match self {
            Self::Value { value, .. } => Some(value),
            _ => None,
        }
    }
}

/// A normalised local PostgreSQL target. The host is always loopback in v1.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, serde::Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct DbTarget {
    pub port: u16,
    pub name: String,
}

impl fmt::Display for DbTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "localhost:{}/{}", self.port, self.name)
    }
}

/// Identity of one env file, used to detect sharing across worktrees.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct FileId {
    pub dev: u64,
    pub ino: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum EnvFileState {
    Absent,
    Read {
        id: FileId,
    },
    /// Resolves outside the worktree; never read.
    Outside {
        id: Option<FileId>,
    },
    Rejected {
        reason: Unverifiable,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct EnvFileObs {
    pub file: String,
    #[serde(flatten)]
    pub state: EnvFileState,
}

/// Everything read from one worktree's env files.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct WorktreeEnv {
    pub files: Vec<EnvFileObs>,
    /// Keyed by `[[ports]]` name.
    pub ports: BTreeMap<String, Observed<u16>>,
    pub database: Option<Observed<DbTarget>>,
    pub compose_project: Option<Observed<String>>,
}

impl WorktreeEnv {
    pub fn any_file_present(&self) -> bool {
        self.files
            .iter()
            .any(|f| !matches!(f.state, EnvFileState::Absent))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Family {
    Tcp4,
    Tcp6,
    Tcp46,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ProcStatus {
    Alive,
    /// The process no longer exists.
    Exited,
    /// The PID now belongs to a process started after the observation.
    Reused,
    /// The process belongs to another user.
    Denied,
    /// The process could not be queried.
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Proc {
    pub pid: u32,
    pub name: Option<String>,
    pub status: ProcStatus,
    pub cwd: Option<PathObs>,
}

/// A process serving a local Docker endpoint socket, identified by the
/// kernel-reported peer PID of a connection to it. Every observed engine
/// (Docker Desktop, OrbStack, Colima with either port forwarder) forwards
/// published container ports from this same process, and its working
/// directory is wherever the engine happened to be started, so it never
/// establishes ownership (architecture D15).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineProxy {
    pub pid: u32,
    /// `true` for the engine whose containers were inventoried.
    pub inspected: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", tag = "state", content = "detail")]
pub enum Holders {
    NotChecked,
    Confirmed(Vec<Proc>),
    CheckFailed(ErrKind),
}

/// A TCP listening socket. `binder` is the process that bound the socket,
/// which may have exited or handed the socket to other processes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Listener {
    pub family: Family,
    /// `None` is a wildcard bind.
    pub addr: Option<IpAddr>,
    pub port: u16,
    pub binder: Option<Proc>,
    pub holders: Holders,
}

impl Listener {
    pub fn addr_label(&self) -> String {
        match self.addr {
            None => "*".to_owned(),
            Some(IpAddr::V6(a)) => format!("[{a}]"),
            Some(IpAddr::V4(a)) => a.to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Published {
    /// `None` is a wildcard publish (`0.0.0.0`, `::` or empty).
    pub addr: Option<IpAddr>,
    pub port: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ComposeLabels {
    pub project: String,
    pub service: Option<String>,
    pub working_dir: Option<PathObs>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Container {
    pub id: String,
    pub name: String,
    pub running: bool,
    pub compose: Option<ComposeLabels>,
    /// Published TCP ports of running containers.
    pub published: Vec<Published>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum CoverageState {
    Complete,
    Partial,
    Unavailable,
    NotApplicable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct CollectorStatus {
    pub state: CoverageState,
    pub required: bool,
    /// Fixed, secret-free explanations.
    pub notes: Vec<String>,
}

impl CollectorStatus {
    pub fn new(state: CoverageState, required: bool) -> Self {
        Self {
            state,
            required,
            notes: Vec::new(),
        }
    }
    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }
    pub fn is_gap(&self) -> bool {
        self.required
            && matches!(
                self.state,
                CoverageState::Partial | CoverageState::Unavailable
            )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Coverage {
    pub git: CollectorStatus,
    pub config: CollectorStatus,
    pub env: CollectorStatus,
    pub ports: CollectorStatus,
    pub docker: CollectorStatus,
}

impl Coverage {
    pub fn all(&self) -> [(&'static str, &CollectorStatus); 5] {
        [
            ("git", &self.git),
            ("config", &self.config),
            ("env", &self.env),
            ("ports", &self.ports),
            ("docker", &self.docker),
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

impl Severity {
    pub fn label(self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warning => "WARN",
            Self::Info => "INFO",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    Confirmed,
    Inferred,
    Unknown,
}

macro_rules! codes {
    ($($variant:ident = $name:literal : $sev:ident),+ $(,)?) => {
        /// Stable rule codes (PRD §6).
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
        #[cfg_attr(test, derive(schemars::JsonSchema))]
        pub enum Code { $(#[serde(rename = $name)] $variant),+ }

        impl Code {
            pub const ALL: &'static [Code] = &[$(Code::$variant),+];
            pub fn as_str(self) -> &'static str { match self { $(Code::$variant => $name),+ } }
            pub fn severity(self) -> Severity { match self { $(Code::$variant => Severity::$sev),+ } }
        }
    };
}

codes! {
    PortDuplicate = "PORT_DUPLICATE": Error,
    PortConfigMismatch = "PORT_CONFIG_MISMATCH": Error,
    PortWrongOwner = "PORT_WRONG_OWNER": Error,
    DbDuplicate = "DB_DUPLICATE": Error,
    DbCrossWorktree = "DB_CROSS_WORKTREE": Error,
    DbTargetMismatch = "DB_TARGET_MISMATCH": Error,
    ComposeDuplicate = "COMPOSE_DUPLICATE": Error,
    ComposeProjectMismatch = "COMPOSE_PROJECT_MISMATCH": Error,
    WorktreeStale = "WORKTREE_STALE": Warning,
    PortOwnerUnknown = "PORT_OWNER_UNKNOWN": Warning,
    PortOwnerSuspected = "PORT_OWNER_SUSPECTED": Warning,
    ComposeOwnerUnknown = "COMPOSE_OWNER_UNKNOWN": Warning,
    ComposeOwnerSuspected = "COMPOSE_OWNER_SUSPECTED": Warning,
    OrphanContainer = "ORPHAN_CONTAINER": Warning,
    OrphanSuspected = "ORPHAN_SUSPECTED": Warning,
    OrphanProcess = "ORPHAN_PROCESS": Warning,
    EnvFileShared = "ENV_FILE_SHARED": Warning,
    ConfigValueUnverified = "CONFIG_VALUE_UNVERIFIED": Warning,
    CollectorUnavailable = "COLLECTOR_UNAVAILABLE": Warning,
    PortIdle = "PORT_IDLE": Info,
    WorktreeLocked = "WORKTREE_LOCKED": Info,
    SharedResource = "SHARED_RESOURCE": Info,
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.as_str())
    }
}

/// Stable resource identity. PIDs and container hashes are attributes, never
/// identity, because they change across restarts.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ResourceId {
    Port(u16),
    Listener { addr: String, port: u16 },
    Database(DbTarget),
    ComposeProject(String),
    Container(String),
    Worktree(WorktreeId),
    EnvFile { worktree: WorktreeId, file: String },
    Collector(&'static str),
}

impl fmt::Display for ResourceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Port(p) => write!(f, "port:{p}"),
            Self::Listener { addr, port } => write!(f, "listener:{addr}:{port}"),
            Self::Database(t) => write!(f, "db:local:{}/{}", t.port, t.name),
            Self::ComposeProject(p) => write!(f, "compose:{p}"),
            Self::Container(n) => write!(f, "container:{n}"),
            Self::Worktree(w) => write!(f, "worktree:{w}"),
            Self::EnvFile { worktree, file } => write!(f, "env:{worktree}/{file}"),
            Self::Collector(c) => write!(f, "collector:{c}"),
        }
    }
}

impl Serialize for ResourceId {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

#[cfg(test)]
impl schemars::JsonSchema for ResourceId {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "ResourceId".into()
    }
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({ "type": "string", "pattern": "^[a-z]+:.+$" })
    }
}

/// Expected or observed value of a finding.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Val {
    Port { port: u16 },
    Database { port: u16, name: String },
    ComposeProject { name: String },
    Owner { worktree: Option<WorktreeId> },
    Unverified { reason: Unverifiable },
    Text { text: String },
}

impl fmt::Display for Val {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Port { port } => write!(f, "port {port}"),
            Self::Database { port, name } => write!(f, "localhost:{port}/{name}"),
            Self::ComposeProject { name } => write!(f, "project {name}"),
            Self::Owner { worktree: Some(w) } => write!(f, "owned by {w}"),
            Self::Owner { worktree: None } => f.write_str("owner unknown"),
            Self::Unverified { reason } => write!(f, "value {}", reason.describe()),
            Self::Text { text } => f.write_str(text),
        }
    }
}

/// Structured evidence attached to a finding.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum Evidence {
    Pin {
        worktree: WorktreeId,
        field: String,
    },
    EnvValue {
        worktree: WorktreeId,
        source: Source,
    },
    Listener {
        family: Family,
        addr: String,
        port: u16,
        binder: Option<Proc>,
    },
    Holder {
        process: Proc,
        confirmed: bool,
    },
    Compose {
        container: String,
        project: String,
        working_dir: Option<PathObs>,
        running: bool,
    },
    Git {
        path: PathBuf,
        state: String,
    },
    EnvFile {
        worktree: WorktreeId,
        file: String,
        state: EnvFileState,
    },
    Association {
        path: PathBuf,
        reason: String,
    },
    Collector {
        name: String,
        state: CoverageState,
        notes: Vec<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Finding {
    pub code: Code,
    pub severity: Severity,
    pub confidence: Confidence,
    pub worktree_ids: Vec<WorktreeId>,
    pub resource: Option<ResourceId>,
    pub expected: Option<Val>,
    pub observed: Option<Val>,
    pub evidence: Vec<Evidence>,
    pub suggestion: String,
}

impl Finding {
    pub fn new(code: Code, confidence: Confidence) -> Self {
        Self {
            code,
            severity: code.severity(),
            confidence,
            worktree_ids: Vec::new(),
            resource: None,
            expected: None,
            observed: None,
            evidence: Vec::new(),
            suggestion: String::new(),
        }
    }

    /// Stable key used for TUI selection and as the final sort tie-breaker.
    /// It covers the observed value and configuration evidence (not volatile
    /// PIDs or container states), so findings that share a
    /// code, worktree and resource (several unverified keys in one worktree,
    /// several stale pins) stay distinct.
    pub fn key(&self) -> String {
        format!(
            "{}|{}|{}|{}",
            self.code,
            self.worktree_ids
                .first()
                .map(|w| w.0.as_str())
                .unwrap_or(""),
            self.resource
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default(),
            serde_json::to_string(&(
                &self.observed,
                self.evidence
                    .iter()
                    .filter(|e| matches!(e, Evidence::EnvValue { .. } | Evidence::Pin { .. }))
                    .collect::<Vec<_>>()
            ))
            .unwrap_or_default()
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ResourceState {
    Owned,
    Conflicting,
    Unknown,
    Shared,
    Idle,
    Orphaned,
    Unverified,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Resource {
    pub id: ResourceId,
    pub state: ResourceState,
    pub owner: Option<WorktreeId>,
    pub confidence: Confidence,
    /// Short human description (sanitised at render time).
    pub detail: String,
}
