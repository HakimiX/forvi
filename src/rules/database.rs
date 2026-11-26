//! Database target duplicates, cross-worktree use and pin mismatches.

use std::collections::{BTreeMap, BTreeSet};

use super::Ctx;
use super::ports::distinct;
use crate::model::{
    Code, Confidence, DbTarget, Evidence, Finding, Resource, ResourceId, ResourceState, Val,
    WorktreeId,
};

pub fn check(ctx: &mut Ctx<'_>) {
    let shared = &ctx.snap.config.shared_databases;
    let mut pinned: BTreeMap<&DbTarget, Vec<&WorktreeId>> = BTreeMap::new();
    let mut users: BTreeMap<&DbTarget, BTreeSet<&WorktreeId>> = BTreeMap::new();
    let mut evidence: BTreeMap<&DbTarget, Vec<Evidence>> = BTreeMap::new();
    for (w, c) in &ctx.res.claims {
        if let Some(p) = &c.db_pin {
            pinned.entry(p).or_default().push(w);
            users.entry(p).or_default().insert(w);
            evidence.entry(p).or_default().push(Evidence::Pin {
                worktree: w.clone(),
                field: "database".into(),
            });
        }
        if let Some((t, source)) = &c.db_env {
            users.entry(t).or_default().insert(w);
            evidence.entry(t).or_default().push(Evidence::EnvValue {
                worktree: w.clone(),
                source: source.clone(),
            });
        }
    }

    let mut in_cross: BTreeSet<&WorktreeId> = BTreeSet::new();
    for (target, ws) in &users {
        let rid = ResourceId::Database((*target).clone());
        let observed = Some(Val::Database {
            port: target.port,
            name: target.name.clone(),
        });
        let ids = distinct(ws.iter().copied());
        if shared.contains(*target) {
            let mut f = Finding::new(Code::SharedResource, Confidence::Confirmed);
            f.worktree_ids = ids;
            f.resource = Some(rid.clone());
            f.observed = observed;
            f.suggestion = "declared shared; no single owner is expected".into();
            ctx.push(f);
            ctx.resource(Resource {
                id: rid,
                state: ResourceState::Shared,
                owner: None,
                confidence: Confidence::Confirmed,
                detail: target.to_string(),
            });
            continue;
        }
        let pins = pinned.get(target).map(Vec::len).unwrap_or(0);
        if pins >= 2 {
            let mut f = Finding::new(Code::DbDuplicate, Confidence::Confirmed);
            f.worktree_ids = distinct(pinned[target].iter().copied());
            f.resource = Some(rid.clone());
            f.observed = observed;
            f.evidence = evidence.get(target).cloned().unwrap_or_default();
            f.suggestion = "pin a different database for each worktree".into();
            ctx.push(f);
            ctx.resource(Resource {
                id: rid,
                state: ResourceState::Conflicting,
                owner: None,
                confidence: Confidence::Confirmed,
                detail: target.to_string(),
            });
            continue;
        }
        if ws.len() >= 2 {
            in_cross.extend(ws.iter().copied());
            let mut f = Finding::new(Code::DbCrossWorktree, Confidence::Confirmed);
            f.worktree_ids = ids;
            f.resource = Some(rid.clone());
            f.expected = Some(Val::Text {
                text: "a database not used by another worktree".into(),
            });
            f.observed = observed;
            f.evidence = evidence.get(target).cloned().unwrap_or_default();
            f.suggestion =
                "point each worktree's database URL at its own database before starting the app"
                    .into();
            ctx.push(f);
            ctx.resource(Resource {
                id: rid,
                state: ResourceState::Conflicting,
                owner: None,
                confidence: Confidence::Confirmed,
                detail: target.to_string(),
            });
            continue;
        }
        ctx.resource(Resource {
            id: rid,
            state: ResourceState::Owned,
            owner: ws.iter().next().map(|w| (*w).clone()),
            confidence: Confidence::Inferred,
            detail: target.to_string(),
        });
    }

    for (w, c) in &ctx.res.claims {
        if let (Some(pin), Some((env, source))) = (&c.db_pin, &c.db_env)
            && pin != env
            && !in_cross.contains(w)
        {
            let mut f = Finding::new(Code::DbTargetMismatch, Confidence::Confirmed);
            f.worktree_ids = vec![w.clone()];
            f.resource = Some(ResourceId::Database(pin.clone()));
            f.expected = Some(Val::Database {
                port: pin.port,
                name: pin.name.clone(),
            });
            f.observed = Some(Val::Database {
                port: env.port,
                name: env.name.clone(),
            });
            f.evidence = vec![
                Evidence::Pin {
                    worktree: w.clone(),
                    field: "database".into(),
                },
                Evidence::EnvValue {
                    worktree: w.clone(),
                    source: source.clone(),
                },
            ];
            f.suggestion = format!(
                "correct {} in {}, or update the pin",
                source.key, source.file
            );
            ctx.push(f);
        }
    }
}
