//! Pure diagnostic rules over an immutable [`Snapshot`]. No I/O, no clock.

pub mod attribution;
mod compose;
mod database;
mod ports;
pub mod resolve;
mod worktrees;

use std::collections::BTreeSet;

use crate::model::{Finding, Resource, WorktreeId};
use crate::snapshot::Snapshot;

use attribution::Attribution;
use resolve::Resolution;

/// Output of rule evaluation.
#[derive(Clone, Debug)]
pub struct Evaluation {
    pub findings: Vec<Finding>,
    pub resources: Vec<Resource>,
    pub active: BTreeSet<WorktreeId>,
    /// An active worktree has unverified values (makes the scan incomplete).
    pub unverified_active: bool,
    pub resolution: Resolution,
}

pub(crate) struct Ctx<'a> {
    snap: &'a Snapshot,
    res: &'a Resolution,
    attr: &'a Attribution,
    active: &'a BTreeSet<WorktreeId>,
    stale_pin_projects: BTreeSet<String>,
    findings: Vec<Finding>,
    resources: Vec<Resource>,
    unverified_active: bool,
}

impl Ctx<'_> {
    fn push(&mut self, f: Finding) {
        self.findings.push(f);
    }
    fn push_unverified(&mut self, f: Finding, worktree: &WorktreeId) {
        self.unverified_active |= self.active.contains(worktree);
        self.findings.push(f);
    }
    fn resource(&mut self, r: Resource) {
        self.resources.push(r);
    }
}

pub fn evaluate(snap: &Snapshot) -> Evaluation {
    let res = resolve::resolve(snap);
    let attr = attribution::attribute(snap, &res);
    let active: BTreeSet<WorktreeId> = snap
        .worktrees
        .iter()
        .filter(|w| attr.is_active(snap, &w.id))
        .map(|w| w.id.clone())
        .collect();
    let stale_pin_projects = snap
        .config
        .pins
        .iter()
        .filter(|p| !snap.worktrees.iter().any(|w| w.path == p.path))
        .filter_map(|p| p.compose_project.clone())
        .collect();
    let mut ctx = Ctx {
        snap,
        res: &res,
        attr: &attr,
        active: &active,
        stale_pin_projects,
        findings: res.findings.clone(),
        resources: Vec::new(),
        unverified_active: false,
    };
    worktrees::check(&mut ctx);
    ports::check(&mut ctx);
    database::check(&mut ctx);
    compose::check(&mut ctx);
    let Ctx {
        mut findings,
        mut resources,
        unverified_active,
        ..
    } = ctx;

    // Root-cause suppression (architecture §8.4) happens where findings are
    // created: each check skips resources already explained by a root cause.
    for f in &mut findings {
        let mut seen = BTreeSet::new();
        f.worktree_ids.retain(|w| seen.insert(w.clone()));
    }
    findings.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then(a.code.cmp(&b.code))
            .then_with(|| a.worktree_ids.first().cmp(&b.worktree_ids.first()))
            .then_with(|| a.resource.cmp(&b.resource))
            .then_with(|| a.key().cmp(&b.key()))
    });
    findings.dedup_by(|a, b| a == b);
    resources.sort_by(|a, b| a.id.cmp(&b.id));
    resources.dedup_by(|a, b| a.id == b.id);
    Evaluation {
        findings,
        resources,
        active,
        unverified_active,
        resolution: res,
    }
}

#[cfg(test)]
mod tests;
