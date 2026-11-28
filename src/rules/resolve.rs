//! Per-worktree claims from env values and pins (architecture §8.1).

use std::net::IpAddr;

use crate::config::{Config, expand_pattern};
use crate::model::{
    Code, Confidence, DbTarget, Evidence, Finding, Observed, Source, Unverifiable, Val, WorktreeId,
};
use crate::snapshot::Snapshot;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClaimSource {
    Pin,
    Env(Source),
}

impl ClaimSource {
    pub fn evidence(&self, worktree: &WorktreeId, field: &str) -> Evidence {
        match self {
            Self::Pin => Evidence::Pin {
                worktree: worktree.clone(),
                field: field.to_owned(),
            },
            Self::Env(source) => Evidence::EnvValue {
                worktree: worktree.clone(),
                source: source.clone(),
            },
        }
    }
}

#[derive(Clone, Debug)]
pub struct PortClaim {
    pub worktree: WorktreeId,
    pub spec: String,
    pub port: u16,
    pub bind: Option<IpAddr>,
    pub source: ClaimSource,
}

/// A declared value that could not be verified.
#[derive(Clone, Debug)]
pub struct Unresolved {
    pub worktree: WorktreeId,
    pub key: String,
    /// `None` means the key is absent from every env file.
    pub reason: Option<Unverifiable>,
    pub source: Option<Source>,
}

#[derive(Clone, Debug, Default)]
pub struct WorktreeClaims {
    pub ports: Vec<PortClaim>,
    pub database: Option<(DbTarget, ClaimSource)>,
    /// The env-observed database target (used for cross-worktree checks).
    pub db_env: Option<(DbTarget, Source)>,
    pub db_pin: Option<DbTarget>,
    pub compose_primary: Option<(String, ClaimSource)>,
    /// Expanded `extra_projects` patterns.
    pub compose_patterns: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Resolution {
    pub claims: Vec<(WorktreeId, WorktreeClaims)>,
    pub unresolved: Vec<Unresolved>,
    /// Worktrees with no env file at all (one finding instead of per key).
    pub no_env_files: Vec<WorktreeId>,
    pub findings: Vec<Finding>,
}

impl Resolution {
    pub fn get(&self, id: &WorktreeId) -> Option<&WorktreeClaims> {
        self.claims.iter().find(|(w, _)| w == id).map(|(_, c)| c)
    }

    /// Worktrees whose primary project or patterns include `project`.
    pub fn project_claimants(&self, project: &str) -> Vec<WorktreeId> {
        self.claims
            .iter()
            .filter(|(_, c)| {
                c.compose_primary
                    .as_ref()
                    .is_some_and(|(p, _)| p == project)
                    || c.compose_patterns
                        .iter()
                        .any(|pat| crate::config::wildcard(pat, project))
            })
            .map(|(w, _)| w.clone())
            .collect()
    }

    pub fn primary_owners(&self, project: &str) -> Vec<WorktreeId> {
        self.claims
            .iter()
            .filter(|(_, c)| {
                c.compose_primary
                    .as_ref()
                    .is_some_and(|(p, _)| p == project)
            })
            .map(|(w, _)| w.clone())
            .collect()
    }
}

pub fn resolve(snap: &Snapshot) -> Resolution {
    let cfg: &Config = &snap.config;
    let mut out = Resolution::default();
    for wt in &snap.worktrees {
        if wt.excluded.is_some() || !wt.is_live() {
            continue;
        }
        let Some(env) = snap.env.get(&wt.id) else {
            continue;
        };
        let pin = cfg.pin_for(&wt.path);
        let mut claims = WorktreeClaims::default();
        let mut unresolved = Vec::new();
        let mut note = |key: &str, obs_reason: Option<Unverifiable>, source: Option<Source>| {
            unresolved.push(Unresolved {
                worktree: wt.id.clone(),
                key: key.to_owned(),
                reason: obs_reason,
                source,
            });
        };

        for spec in &cfg.ports {
            let pinned = pin.and_then(|p| p.ports.get(&spec.name)).copied();
            let observed = env.ports.get(&spec.name);
            let env_value = observed.and_then(|o| match o {
                Observed::Value { value, source } => Some((*value, source.clone())),
                _ => None,
            });
            if let (Some(key), Some(obs)) = (&spec.env, observed) {
                match obs {
                    // A pin supplies the value, as it does for Compose.
                    Observed::Missing if pinned.is_some() => {}
                    Observed::Missing => note(key, None, None),
                    Observed::Unverified { reason, source } => {
                        note(key, Some(*reason), source.clone())
                    }
                    Observed::Value { .. } => {}
                }
            }
            if let (Some(p), Some((e, source))) = (pinned, &env_value)
                && p != *e
            {
                let mut f = Finding::new(Code::PortConfigMismatch, Confidence::Confirmed);
                f.worktree_ids = vec![wt.id.clone()];
                f.resource = Some(crate::model::ResourceId::Port(p));
                f.expected = Some(Val::Port { port: p });
                f.observed = Some(Val::Port { port: *e });
                f.evidence = vec![
                    Evidence::Pin {
                        worktree: wt.id.clone(),
                        field: format!("ports.{}", spec.name),
                    },
                    Evidence::EnvValue {
                        worktree: wt.id.clone(),
                        source: source.clone(),
                    },
                ];
                f.suggestion = format!(
                    "set {} to {p} in {}, or update the pin",
                    source.key, source.file
                );
                out.findings.push(f);
            }
            let claim = match (pinned, env_value) {
                (Some(p), _) => Some((p, ClaimSource::Pin)),
                (None, Some((e, source))) => Some((e, ClaimSource::Env(source))),
                (None, None) => None,
            };
            if let Some((port, source)) = claim {
                claims.ports.push(PortClaim {
                    worktree: wt.id.clone(),
                    spec: spec.name.clone(),
                    port,
                    bind: spec.bind,
                    source,
                });
            }
        }

        if let Some(key) = &cfg.database {
            let pinned = pin.and_then(|p| p.database.clone());
            match &env.database {
                Some(Observed::Value { value, source }) => {
                    claims.db_env = Some((value.clone(), source.clone()))
                }
                Some(Observed::Missing) | None if pinned.is_none() => note(key, None, None),
                Some(Observed::Unverified { reason, source }) => {
                    note(key, Some(*reason), source.clone())
                }
                Some(Observed::Missing) | None => {}
            }
            claims.db_pin = pinned.clone();
            claims.database = match (pinned, &claims.db_env) {
                (Some(p), _) => Some((p, ClaimSource::Pin)),
                (None, Some((t, s))) => Some((t.clone(), ClaimSource::Env(s.clone()))),
                (None, None) => None,
            };
        } else if let Some(p) = pin.and_then(|p| p.database.clone()) {
            claims.db_pin = Some(p.clone());
            claims.database = Some((p, ClaimSource::Pin));
        }

        let pinned_project = pin.and_then(|p| p.compose_project.clone());
        let env_project = env.compose_project.as_ref();
        if cfg.compose_enabled() {
            match env_project {
                Some(Observed::Missing) | None if pinned_project.is_none() => {
                    note(crate::collectors::env::COMPOSE_KEY, None, None)
                }
                Some(Observed::Unverified { reason, source }) => note(
                    crate::collectors::env::COMPOSE_KEY,
                    Some(*reason),
                    source.clone(),
                ),
                _ => {}
            }
        }
        let env_value = env_project.and_then(|o| match o {
            Observed::Value { value, source } => Some((value.clone(), source.clone())),
            _ => None,
        });
        if let (Some(p), Some((e, source))) = (&pinned_project, &env_value)
            && p != e
        {
            let mut f = Finding::new(Code::ComposeProjectMismatch, Confidence::Confirmed);
            f.worktree_ids = vec![wt.id.clone()];
            f.resource = Some(crate::model::ResourceId::ComposeProject(p.clone()));
            f.expected = Some(Val::ComposeProject { name: p.clone() });
            f.observed = Some(Val::ComposeProject { name: e.clone() });
            f.evidence = vec![
                Evidence::Pin {
                    worktree: wt.id.clone(),
                    field: "compose_project".into(),
                },
                Evidence::EnvValue {
                    worktree: wt.id.clone(),
                    source: source.clone(),
                },
            ];
            f.suggestion = format!(
                "set COMPOSE_PROJECT_NAME to {p} in {}, or update the pin",
                source.file
            );
            out.findings.push(f);
        }
        claims.compose_primary = match (pinned_project, env_value) {
            (Some(p), _) => Some((p, ClaimSource::Pin)),
            (None, Some((e, s))) => Some((e, ClaimSource::Env(s))),
            (None, None) => None,
        };
        if let Some(spec) = &cfg.compose {
            let primary = claims.compose_primary.as_ref().map(|(p, _)| p.as_str());
            claims.compose_patterns = spec
                .extra_projects
                .iter()
                .filter_map(|pat| expand_pattern(pat, primary))
                .collect();
        }

        if cfg.declares_env_keys() && !env.any_file_present() {
            // Pins may supply every value; then no file is needed.
            if !unresolved.is_empty() {
                out.no_env_files.push(wt.id.clone());
            }
        } else {
            out.unresolved.extend(unresolved);
        }
        out.claims.push((wt.id.clone(), claims));
    }
    out
}
