//! Compose project duplicates, mismatches, ownership and orphaned containers.

use std::collections::{BTreeMap, BTreeSet};

use super::Ctx;
use super::attribution::Owner;
use super::ports::distinct;
use crate::model::{
    Code, Confidence, Container, Evidence, Finding, PathObs, Resource, ResourceId, ResourceState,
    Val, WorktreeId,
};

fn compose_evidence(c: &Container) -> Evidence {
    let compose = c.compose.as_ref().expect("compose container");
    Evidence::Compose {
        container: c.name.clone(),
        project: compose.project.clone(),
        working_dir: compose.working_dir.clone(),
        running: c.running,
    }
}

pub fn check(ctx: &mut Ctx<'_>) {
    let shared = &ctx.snap.config.shared_compose_projects;

    // Projects resolved as primary by several worktrees.
    let mut primaries: BTreeMap<String, Vec<(WorktreeId, Evidence)>> = BTreeMap::new();
    for (w, c) in &ctx.res.claims {
        if let Some((p, source)) = &c.compose_primary {
            primaries
                .entry(p.clone())
                .or_default()
                .push((w.clone(), source.evidence(w, "compose_project")));
        }
    }
    // Projects whose containers run under several live worktrees.
    let mut runtime: BTreeMap<String, BTreeSet<WorktreeId>> = BTreeMap::new();
    let mut by_project: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, c) in ctx.snap.containers.iter().enumerate() {
        let Some(compose) = &c.compose else { continue };
        by_project
            .entry(compose.project.clone())
            .or_default()
            .push(i);
        if let (Owner::Worktree { id, strong: true }, Some(PathObs::Live(_))) =
            (&ctx.attr.containers[i], &compose.working_dir)
        {
            runtime
                .entry(compose.project.clone())
                .or_default()
                .insert(id.clone());
        }
    }

    let mut duplicated: BTreeSet<String> = BTreeSet::new();
    let projects: BTreeSet<String> = primaries.keys().chain(by_project.keys()).cloned().collect();
    for project in &projects {
        let rid = ResourceId::ComposeProject(project.clone());
        let config_ids: Vec<WorktreeId> = primaries
            .get(project)
            .map(|v| distinct(v.iter().map(|(w, _)| w)))
            .unwrap_or_default();
        let runtime_ids: Vec<WorktreeId> = runtime
            .get(project)
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default();
        if shared.contains(project) {
            if !config_ids.is_empty() || !runtime_ids.is_empty() {
                let mut f = Finding::new(Code::SharedResource, Confidence::Confirmed);
                f.worktree_ids = distinct(config_ids.iter().chain(&runtime_ids));
                f.resource = Some(rid.clone());
                f.observed = Some(Val::ComposeProject {
                    name: project.clone(),
                });
                f.suggestion = "declared shared; no single owner is expected".into();
                ctx.push(f);
                ctx.resource(Resource {
                    id: rid,
                    state: ResourceState::Shared,
                    owner: None,
                    confidence: Confidence::Confirmed,
                    detail: project.clone(),
                });
            }
            duplicated.insert(project.clone());
            continue;
        }
        if config_ids.len() >= 2 || runtime_ids.len() >= 2 {
            duplicated.insert(project.clone());
            let runtime_dup = runtime_ids.len() >= 2;
            let mut f = Finding::new(Code::ComposeDuplicate, Confidence::Confirmed);
            f.worktree_ids = distinct(config_ids.iter().chain(&runtime_ids));
            f.resource = Some(rid.clone());
            f.observed = Some(Val::ComposeProject {
                name: project.clone(),
            });
            if config_ids.len() >= 2 {
                f.evidence
                    .extend(primaries[project].iter().map(|(_, e)| e.clone()));
            }
            if runtime_dup {
                for &i in &by_project[project] {
                    f.evidence.push(compose_evidence(&ctx.snap.containers[i]));
                }
            }
            f.suggestion = "give each worktree its own COMPOSE_PROJECT_NAME (Compose may be using `name:` from the compose file)".into();
            ctx.push(f);
            ctx.resource(Resource {
                id: rid,
                state: ResourceState::Conflicting,
                owner: None,
                confidence: Confidence::Confirmed,
                detail: project.clone(),
            });
        } else if let Some(owner) = config_ids.first().or(runtime_ids.first()) {
            ctx.resource(Resource {
                id: rid,
                state: ResourceState::Owned,
                owner: Some(owner.clone()),
                confidence: Confidence::Inferred,
                detail: project.clone(),
            });
        }
    }

    // Per-container checks.
    let mut mismatches: BTreeMap<(WorktreeId, String), Finding> = BTreeMap::new();
    for (i, c) in ctx.snap.containers.iter().enumerate() {
        let Some(compose) = &c.compose else { continue };
        let project = &compose.project;
        if duplicated.contains(project) {
            // The project finding explains it; still show where it runs.
            if let Owner::Worktree { id, strong } = &ctx.attr.containers[i] {
                ctx.resource(Resource {
                    id: ResourceId::Container(c.name.clone()),
                    state: if shared.contains(project) {
                        ResourceState::Shared
                    } else {
                        ResourceState::Conflicting
                    },
                    owner: Some(id.clone()),
                    confidence: if *strong {
                        Confidence::Confirmed
                    } else {
                        Confidence::Inferred
                    },
                    detail: format!(
                        "{project} ({})",
                        if c.running { "running" } else { "stopped" }
                    ),
                });
            }
            continue;
        }
        let claimants = ctx.res.project_claimants(project);
        let rid = ResourceId::Container(c.name.clone());
        match &ctx.attr.containers[i] {
            Owner::Worktree { id: v, strong } => {
                if *strong {
                    let foreign: Vec<WorktreeId> = ctx
                        .res
                        .primary_owners(project)
                        .into_iter()
                        .filter(|w| w != v)
                        .collect();
                    if !foreign.is_empty() {
                        let entry = mismatches.entry((v.clone(), project.clone())).or_insert_with(|| {
                            let mut f = Finding::new(Code::ComposeProjectMismatch, Confidence::Confirmed);
                            f.worktree_ids = std::iter::once(v.clone()).chain(foreign.iter().cloned()).collect();
                            f.resource = Some(ResourceId::ComposeProject(project.clone()));
                            f.expected = ctx.res.get(v).and_then(|cl| cl.compose_primary.as_ref()).map(|(p, _)| Val::ComposeProject { name: p.clone() });
                            f.observed = Some(Val::ComposeProject { name: project.clone() });
                            f.suggestion = format!("worktree {v} is running another worktree's Compose project; set its own COMPOSE_PROJECT_NAME");
                            f
                        });
                        entry.evidence.push(compose_evidence(c));
                    }
                }
                ctx.resource(Resource {
                    id: rid,
                    state: ResourceState::Owned,
                    owner: Some(v.clone()),
                    confidence: if *strong {
                        Confidence::Confirmed
                    } else {
                        Confidence::Inferred
                    },
                    detail: format!(
                        "{project} ({})",
                        if c.running { "running" } else { "stopped" }
                    ),
                });
            }
            Owner::Orphan(assoc) => {
                let mut f = Finding::new(Code::OrphanContainer, Confidence::Inferred);
                f.worktree_ids = claimants;
                f.resource = Some(rid.clone());
                f.observed = Some(Val::Text {
                    text: format!(
                        "Compose working directory {} no longer exists",
                        assoc.path.display()
                    ),
                });
                f.evidence = vec![
                    compose_evidence(c),
                    Evidence::Association {
                        path: assoc.path.clone(),
                        reason: assoc.reason.clone(),
                    },
                ];
                f.suggestion = "verify the retired stack before removing it manually".into();
                ctx.push(f);
                ctx.resource(Resource {
                    id: rid,
                    state: ResourceState::Orphaned,
                    owner: None,
                    confidence: Confidence::Inferred,
                    detail: assoc.reason.clone(),
                });
            }
            Owner::Ambiguous(ids) => {
                let mut f = Finding::new(Code::ComposeOwnerSuspected, Confidence::Inferred);
                f.worktree_ids = ids.clone();
                f.resource = Some(rid.clone());
                f.observed = Some(Val::Text {
                    text: "project matches several worktrees and has no working-directory label"
                        .into(),
                });
                f.evidence = vec![compose_evidence(c)];
                f.suggestion =
                    "make the worktrees' project names and extra_projects patterns distinct".into();
                ctx.push(f);
                ctx.resource(Resource {
                    id: rid,
                    state: ResourceState::Unknown,
                    owner: None,
                    confidence: Confidence::Unknown,
                    detail: project.clone(),
                });
            }
            Owner::Unknown(why) => {
                if claimants.is_empty() {
                    if compose.working_dir.is_none() && ctx.stale_pin_projects.contains(project) {
                        let mut f = Finding::new(Code::OrphanSuspected, Confidence::Inferred);
                        f.resource = Some(rid.clone());
                        f.observed = Some(Val::ComposeProject {
                            name: project.clone(),
                        });
                        f.evidence = vec![compose_evidence(c)];
                        f.suggestion = "the project belongs to a stale pin; verify the stack before removing it manually".into();
                        ctx.push(f);
                    }
                    continue; // unrelated stack
                }
                let code = match compose.working_dir {
                    Some(PathObs::Inaccessible(_)) => Code::ComposeOwnerUnknown,
                    _ => Code::ComposeOwnerSuspected,
                };
                let mut f = Finding::new(code, Confidence::Unknown);
                f.worktree_ids = claimants;
                f.resource = Some(rid.clone());
                f.observed = Some(Val::Text {
                    text: (*why).to_owned(),
                });
                f.evidence = vec![compose_evidence(c)];
                f.suggestion = "check where this stack was started from".into();
                ctx.push(f);
                ctx.resource(Resource {
                    id: rid,
                    state: ResourceState::Unknown,
                    owner: None,
                    confidence: Confidence::Unknown,
                    detail: project.clone(),
                });
            }
        }
    }
    for f in mismatches.into_values() {
        ctx.push(f);
    }
}
