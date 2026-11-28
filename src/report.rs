//! Report assembly: coverage, status and exit codes (architecture §9).

use serde::Serialize;

use crate::model::{
    Code, CollectorStatus, Coverage, DiskState, Finding, Resource, Severity, WorktreeId,
};
use crate::rules::{self, resolve::ClaimSource};
use crate::snapshot::Snapshot;

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pass,
    Fail,
    Incomplete,
    Error,
}

impl Status {
    pub fn exit_code(self) -> i32 {
        match self {
            Self::Pass => 0,
            Self::Fail => 1,
            Self::Error => 2,
            Self::Incomplete => 3,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Pass => "complete",
            Self::Fail => "complete",
            Self::Incomplete => "incomplete",
            Self::Error => "error",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Summary {
    pub worktrees: usize,
    pub errors: usize,
    pub warnings: usize,
    pub infos: usize,
    /// Number of `CONFIG_VALUE_UNVERIFIED` findings.
    pub unverified: usize,
}

/// What the configuration asks Forvi to verify. With nothing declared, a
/// clean report proves nothing about isolation.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Checks {
    /// Names of the declared `[[ports]]` entries.
    pub ports: Vec<String>,
    pub database: bool,
    pub compose: bool,
}

impl Checks {
    pub fn from_config(c: &crate::config::Config) -> Self {
        Self {
            ports: c.ports.iter().map(|p| p.name.clone()).collect(),
            database: c.database.is_some() || c.pins.iter().any(|p| p.database.is_some()),
            compose: c.compose_enabled(),
        }
    }

    pub fn any(&self) -> bool {
        !self.ports.is_empty() || self.database || self.compose
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct PortValue {
    pub name: String,
    pub port: u16,
    /// `pin` or `env`.
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct WorktreeRow {
    pub id: WorktreeId,
    pub path: std::path::PathBuf,
    pub primary: bool,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub detached: bool,
    pub locked: bool,
    pub prunable: bool,
    pub disk: DiskState,
    pub excluded: Option<String>,
    pub active: bool,
    pub ports: Vec<PortValue>,
    pub database: Option<String>,
    pub compose_project: Option<String>,
    /// Worst severity among findings naming this worktree.
    pub worst: Option<Severity>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Report {
    pub schema_version: u32,
    pub status: Status,
    /// Unix seconds. Volatile: excluded from determinism guarantees.
    pub generated_at: u64,
    pub strict: bool,
    pub summary: Summary,
    pub checks: Checks,
    pub coverage: Coverage,
    pub worktrees: Vec<WorktreeRow>,
    pub resources: Vec<Resource>,
    pub findings: Vec<Finding>,
}

impl Report {
    pub fn exit_code(&self) -> i32 {
        self.status.exit_code()
    }
}

pub fn status(
    coverage: &Coverage,
    unverified_active: bool,
    findings: &[Finding],
    strict: bool,
) -> Status {
    let gap = coverage
        .all()
        .iter()
        .any(|(_, s): &(&str, &CollectorStatus)| s.is_gap());
    if gap || unverified_active {
        return Status::Incomplete;
    }
    let errors = findings.iter().any(|f| f.severity == Severity::Error);
    let warnings = findings.iter().any(|f| f.severity == Severity::Warning);
    if errors || (strict && warnings) {
        Status::Fail
    } else {
        Status::Pass
    }
}

pub fn build(snap: &Snapshot, strict: bool, generated_at: u64) -> Report {
    let eval = rules::evaluate(snap);
    let status = status(
        &snap.coverage,
        eval.unverified_active,
        &eval.findings,
        strict,
    );
    let count = |s| eval.findings.iter().filter(|f| f.severity == s).count();
    let summary = Summary {
        worktrees: snap.worktrees.len(),
        errors: count(Severity::Error),
        warnings: count(Severity::Warning),
        infos: count(Severity::Info),
        unverified: eval
            .findings
            .iter()
            .filter(|f| f.code == Code::ConfigValueUnverified)
            .count(),
    };
    let worktrees = snap
        .worktrees
        .iter()
        .map(|w| {
            let claims = eval.resolution.get(&w.id);
            let worst = eval
                .findings
                .iter()
                .filter(|f| f.worktree_ids.contains(&w.id) && f.severity > Severity::Info)
                .map(|f| f.severity)
                .max();
            WorktreeRow {
                id: w.id.clone(),
                path: w.path.clone(),
                primary: w.primary,
                branch: w.branch.clone(),
                head: w.head.as_ref().map(|h| h.chars().take(12).collect()),
                detached: w.detached,
                locked: w.locked.is_some(),
                prunable: w.prunable.is_some(),
                disk: w.disk,
                excluded: w.excluded.clone(),
                active: eval.active.contains(&w.id),
                ports: claims
                    .map(|c| {
                        c.ports
                            .iter()
                            .map(|p| PortValue {
                                name: p.spec.clone(),
                                port: p.port,
                                source: match p.source {
                                    ClaimSource::Pin => "pin".into(),
                                    ClaimSource::Env(_) => "env".into(),
                                },
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                database: claims
                    .and_then(|c| c.database.as_ref())
                    .map(|(t, _)| t.to_string()),
                compose_project: claims
                    .and_then(|c| c.compose_primary.as_ref())
                    .map(|(p, _)| p.clone()),
                worst,
            }
        })
        .collect();
    Report {
        schema_version: SCHEMA_VERSION,
        status,
        generated_at,
        strict,
        summary,
        checks: Checks::from_config(&snap.config),
        coverage: snap.coverage.clone(),
        worktrees,
        resources: eval.resources,
        findings: eval.findings,
    }
}
