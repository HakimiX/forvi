//! Port claims, runtime ownership and orphaned listening processes.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;

use super::Ctx;
use super::attribution::Owner;
use super::resolve::PortClaim;
use crate::model::{
    Code, Confidence, CoverageState, Evidence, Finding, Holders, Listener, PathObs, Proc, Resource,
    ResourceId, ResourceState, Val, WorktreeId,
};

pub fn check(ctx: &mut Ctx<'_>) {
    let mut claims: BTreeMap<u16, Vec<&PortClaim>> = BTreeMap::new();
    for (_, c) in &ctx.res.claims {
        for p in &c.ports {
            claims.entry(p.port).or_default().push(p);
        }
    }
    let probe_complete = ctx.snap.coverage.ports.state == CoverageState::Complete;

    for (&port, cs) in &claims {
        let ids = distinct(cs.iter().map(|c| &c.worktree));
        let rid = ResourceId::Port(port);
        if ctx.snap.config.shared_ports.contains(&port) {
            let mut f = Finding::new(Code::SharedResource, Confidence::Confirmed);
            f.worktree_ids = ids.clone();
            f.resource = Some(rid.clone());
            f.observed = Some(Val::Port { port });
            f.suggestion = "declared shared; no single owner is expected".into();
            ctx.push(f);
            ctx.resource(Resource {
                id: rid,
                state: ResourceState::Shared,
                owner: None,
                confidence: Confidence::Confirmed,
                detail: format!("shared port {port}"),
            });
            continue;
        }
        if cs.len() >= 2 {
            let mut f = Finding::new(Code::PortDuplicate, Confidence::Confirmed);
            f.worktree_ids = ids;
            f.resource = Some(rid.clone());
            f.observed = Some(Val::Port { port });
            f.evidence = cs
                .iter()
                .map(|c| c.source.evidence(&c.worktree, &format!("ports.{}", c.spec)))
                .collect();
            f.suggestion = "give each worktree (and each port entry) its own port".into();
            ctx.push(f);
            ctx.resource(Resource {
                id: rid,
                state: ResourceState::Conflicting,
                owner: None,
                confidence: Confidence::Confirmed,
                detail: format!("port {port} claimed {} times", cs.len()),
            });
            continue;
        }
        let claim = cs[0];
        let mut own_present = false;
        let mut emitted = false;
        let mut state = ResourceState::Idle;
        for (i, l) in ctx
            .snap
            .listeners
            .iter()
            .enumerate()
            .filter(|(_, l)| l.port == port)
        {
            let owner = &ctx.attr.listeners[i];
            let code = match owner {
                Owner::Worktree { id, .. } if *id == claim.worktree => {
                    if bind_compatible(claim.bind, l.addr) {
                        own_present = true;
                        state = ResourceState::Owned;
                    }
                    continue;
                }
                Owner::Orphan(_) => continue, // reported as ORPHAN_PROCESS
                Owner::Worktree { strong: true, .. } => Code::PortWrongOwner,
                Owner::Worktree { strong: false, .. } | Owner::Ambiguous(_) => {
                    Code::PortOwnerSuspected
                }
                Owner::Unknown(_) => Code::PortOwnerUnknown,
            };
            emitted = true;
            state = if code == Code::PortOwnerUnknown {
                ResourceState::Unknown
            } else {
                ResourceState::Conflicting
            };
            ctx.push(ownership_finding(ctx, code, claim, l, i, owner));
        }
        if !own_present && !emitted && probe_complete {
            let mut f = Finding::new(Code::PortIdle, Confidence::Confirmed);
            f.worktree_ids = vec![claim.worktree.clone()];
            f.resource = Some(rid.clone());
            f.expected = Some(Val::Port { port });
            f.evidence = vec![
                claim
                    .source
                    .evidence(&claim.worktree, &format!("ports.{}", claim.spec)),
            ];
            f.suggestion = "nothing is listening; this is expected while the app is stopped".into();
            ctx.push(f);
        }
        ctx.resource(Resource {
            id: rid,
            state,
            owner: Some(claim.worktree.clone()),
            confidence: Confidence::Inferred,
            detail: format!("{} ({})", claim.spec, port),
        });
    }

    // Leftover listening processes, on any port.
    for (i, l) in ctx.snap.listeners.iter().enumerate() {
        let Owner::Orphan(assoc) = &ctx.attr.listeners[i] else {
            continue;
        };
        if ctx.attr.joined[i].is_some() {
            continue; // the container finding covers it
        }
        let claimants: Vec<WorktreeId> = claims
            .get(&l.port)
            .filter(|_| !ctx.snap.config.shared_ports.contains(&l.port))
            .map(|cs| distinct(cs.iter().map(|c| &c.worktree)))
            .unwrap_or_default();
        let rid = ResourceId::Listener {
            addr: l.addr_label(),
            port: l.port,
        };
        let mut f = Finding::new(Code::OrphanProcess, Confidence::Inferred);
        f.worktree_ids = claimants;
        f.resource = Some(rid.clone());
        f.observed = Some(Val::Text {
            text: format!(
                "working directory {} no longer exists",
                assoc.path.display()
            ),
        });
        f.evidence = listener_evidence(l);
        f.evidence.push(Evidence::Association {
            path: assoc.path.clone(),
            reason: assoc.reason.clone(),
        });
        f.suggestion = "verify the leftover process and stop it manually".into();
        ctx.push(f);
        ctx.resource(Resource {
            id: rid,
            state: ResourceState::Orphaned,
            owner: None,
            confidence: Confidence::Inferred,
            detail: assoc.reason.clone(),
        });
    }

    // Every listener attributed to a live worktree, declared or not, so a
    // worktree's running servers are visible even without a port claim.
    for (i, l) in ctx.snap.listeners.iter().enumerate() {
        let Owner::Worktree { id, strong } = &ctx.attr.listeners[i] else {
            continue;
        };
        let detail = match (ctx.attr.joined[i], process(l)) {
            (Some(ci), _) => format!("container {}", ctx.snap.containers[ci].name),
            (None, Some(p)) => {
                format!("{} (PID {})", p.name.as_deref().unwrap_or("process"), p.pid)
            }
            (None, None) => "process unknown".into(),
        };
        ctx.resource(Resource {
            id: ResourceId::Listener {
                addr: l.addr_label(),
                port: l.port,
            },
            state: ResourceState::Owned,
            owner: Some(id.clone()),
            confidence: if *strong {
                Confidence::Confirmed
            } else {
                Confidence::Inferred
            },
            detail,
        });
    }
}

fn ownership_finding(
    ctx: &Ctx<'_>,
    code: Code,
    claim: &PortClaim,
    l: &Listener,
    index: usize,
    owner: &Owner,
) -> Finding {
    let confidence = match (code, ctx.attr.joined[index]) {
        (Code::PortWrongOwner, Some(_)) => Confidence::Confirmed,
        (Code::PortWrongOwner, None) => Confidence::Inferred,
        (Code::PortOwnerSuspected, _) => Confidence::Inferred,
        _ => Confidence::Unknown,
    };
    let mut f = Finding::new(code, confidence);
    f.worktree_ids = vec![claim.worktree.clone()];
    let observed_owner = match owner {
        Owner::Worktree { id, .. } => {
            f.worktree_ids.push(id.clone());
            Some(id.clone())
        }
        Owner::Ambiguous(ids) => {
            f.worktree_ids.extend(ids.iter().cloned());
            None
        }
        _ => None,
    };
    f.resource = Some(ResourceId::Listener {
        addr: l.addr_label(),
        port: l.port,
    });
    f.expected = Some(Val::Owner {
        worktree: Some(claim.worktree.clone()),
    });
    f.observed = Some(match owner {
        Owner::Unknown(why) => Val::Text {
            text: (*why).to_owned(),
        },
        Owner::Ambiguous(_) => Val::Text {
            text: "holders belong to different worktrees".into(),
        },
        _ => Val::Owner {
            worktree: observed_owner,
        },
    });
    f.evidence.push(
        claim
            .source
            .evidence(&claim.worktree, &format!("ports.{}", claim.spec)),
    );
    if let Some(ci) = ctx.attr.joined[index] {
        let c = &ctx.snap.containers[ci];
        if let Some(compose) = &c.compose {
            f.evidence.push(Evidence::Compose {
                container: c.name.clone(),
                project: compose.project.clone(),
                working_dir: compose.working_dir.clone(),
                running: c.running,
            });
        }
    } else {
        f.evidence.extend(listener_evidence(l));
    }
    f.suggestion = match code {
        Code::PortWrongOwner => format!(
            "another worktree's process holds port {}; stop it or fix that worktree's port",
            l.port
        ),
        Code::PortOwnerSuspected => {
            format!("check which worktree's process is serving port {}", l.port)
        }
        _ => match process(l) {
            Some(
                p @ Proc {
                    cwd: Some(PathObs::Live(cwd)),
                    ..
                },
            ) => format!(
                "port {} is held by {} (PID {}) running from {}, outside this repository's worktrees; stop it or give this worktree another port",
                l.port,
                p.name.as_deref().unwrap_or("a process"),
                p.pid,
                cwd.display()
            ),
            _ => format!(
                "identify the process on port {} (it may belong to another user or a system service)",
                l.port
            ),
        },
    };
    f
}

/// The process serving a listener: a confirmed holder, else the binder.
fn process(l: &Listener) -> Option<&Proc> {
    match &l.holders {
        Holders::Confirmed(procs) if !procs.is_empty() => procs.first(),
        _ => l.binder.as_ref(),
    }
}

pub fn listener_evidence(l: &Listener) -> Vec<Evidence> {
    let mut ev = vec![Evidence::Listener {
        family: l.family,
        addr: l.addr_label(),
        port: l.port,
        binder: l.binder.clone(),
    }];
    if let Holders::Confirmed(procs) = &l.holders {
        ev.extend(procs.iter().map(|p| Evidence::Holder {
            process: p.clone(),
            confirmed: true,
        }));
    }
    ev
}

fn bind_compatible(expected: Option<IpAddr>, actual: Option<IpAddr>) -> bool {
    match expected {
        None => true,
        Some(e) if e.is_unspecified() => actual.is_none(),
        Some(e) => actual == Some(e) || actual.is_none(),
    }
}

pub fn distinct<'a>(ids: impl Iterator<Item = &'a WorktreeId>) -> Vec<WorktreeId> {
    ids.collect::<BTreeSet<_>>().into_iter().cloned().collect()
}
